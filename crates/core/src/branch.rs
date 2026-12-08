//! Checkout, merge, rebase, cherry-pick, revert, reset and deleting
//! branches (RepoActions.swift "Branches" / "Commits", RepoUndo.swift).
//! Actions that move HEAD return the undo record for Edit > Undo.

use crate::i18n::{tr, trf};
use std::collections::HashMap;
use std::path::Path;

use crate::log;
use crate::names;
use crate::run::{self, GitError};
use crate::status::WorkingStatus;
use crate::undo::{HeadState, ResetMode, UndoAction, UndoRecord, change_keys};

/// A local branch: where it points and what it follows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalBranch {
    pub target: String,
    /// "origin/main"
    pub upstream: Option<String>,
    /// The upstream was deleted on the server.
    pub upstream_gone: bool,
    /// Commits not on the upstream yet, and the other way round.
    pub ahead: usize,
    pub behind: usize,
}

/// "[ahead 2, behind 1]" → (2, 1); "[gone]" or "" → (0, 0).
fn track_counts(track: &str) -> (usize, usize) {
    let count = |word: &str| {
        track.split([',', '[', ']']).map(str::trim).find_map(|p| p.strip_prefix(word)).and_then(|n| n.trim().parse().ok()).unwrap_or(0)
    };
    (count("ahead "), count("behind "))
}

/// name -> LocalBranch, from one for-each-ref.
pub fn local_branches(root: &Path) -> HashMap<String, LocalBranch> {
    run::text(root, &["for-each-ref", "--format=%(refname:short)%1f%(objectname)%1f%(upstream:short)%1f%(upstream:track)", "refs/heads"])
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\u{1f}').collect();
            (f.len() == 4).then(|| {
                (
                    f[0].to_string(),
                    LocalBranch {
                        target: f[1].to_string(),
                        upstream: (!f[2].is_empty()).then(|| f[2].to_string()),
                        upstream_gone: f[3].contains("gone"),
                        ahead: track_counts(f[3]).0,
                        behind: track_counts(f[3]).1,
                    },
                )
            })
        })
        .collect()
}

fn perform(root: &Path, args: &[&str]) -> Result<(), GitError> {
    log::run(root, args, None).map(|_| ())
}

/// Where HEAD is right now, read from git.
pub fn current_head(root: &Path) -> HeadState {
    let line = |args: &[&str]| Some(run::text(root, args).trim().to_string()).filter(|s| !s.is_empty());
    HeadState { sha: line(&["rev-parse", "-q", "--verify", "HEAD"]), branch: line(&["symbolic-ref", "-q", "--short", "HEAD"]) }
}

/// performUndoable: runs `args`, then the record that takes it back.
pub fn perform_undoable(root: &Path, action: UndoAction, args: &[&str]) -> Result<Option<UndoRecord>, GitError> {
    let before = current_head(root);
    perform(root, args)?;
    let after = WorkingStatus::load(root);
    Ok(UndoRecord::new(action, before, HeadState::of(&after), change_keys(&after)))
}

pub fn checkout_local(root: &Path, name: &str) -> Result<Option<UndoRecord>, GitError> {
    perform_undoable(root, UndoAction::Checkout, &["switch", "--end-of-options", name])
}

/// A remote branch: its local branch if there is one, else a new tracking one.
pub fn checkout_remote(root: &Path, remote_ref: &str, local: &str, local_exists: bool) -> Result<Option<UndoRecord>, GitError> {
    if local_exists {
        checkout_local(root, local)
    } else {
        perform_undoable(root, UndoAction::Checkout, &["switch", "--track", "-c", local, "--end-of-options", remote_ref])
    }
}

/// A tag or a commit, detached.
pub fn checkout_detached(root: &Path, target: &str) -> Result<Option<UndoRecord>, GitError> {
    perform_undoable(root, UndoAction::Checkout, &["switch", "--detach", "--end-of-options", target])
}

pub fn merge(root: &Path, name: &str) -> Result<(), GitError> {
    perform(root, &["merge", "--autostash", "--no-edit", name])
}

pub fn rebase(root: &Path, onto: &str) -> Result<(), GitError> {
    perform(root, &["rebase", "--autostash", onto])
}

/// A merge commit is picked against its first parent (`-m 1`).
pub fn cherry_pick(root: &Path, sha: &str, is_merge: bool) -> Result<(), GitError> {
    if is_merge { perform(root, &["cherry-pick", "-m", "1", sha]) } else { perform(root, &["cherry-pick", sha]) }
}

pub fn revert(root: &Path, sha: &str, is_merge: bool) -> Result<(), GitError> {
    if is_merge { perform(root, &["revert", "--no-edit", "-m", "1", sha]) } else { perform(root, &["revert", "--no-edit", sha]) }
}

pub fn reset(root: &Path, sha: &str, mode: ResetMode) -> Result<Option<UndoRecord>, GitError> {
    perform_undoable(root, UndoAction::Reset(mode), &["reset", mode.flag(), sha])
}

pub fn set_upstream(root: &Path, local: &str, remote: &str) -> Result<(), GitError> {
    let flag = format!("--set-upstream-to={remote}");
    perform(root, &["branch", &flag, "--end-of-options", local])
}

/// `branch -D`, and the record that brings it back.
pub fn delete_local(root: &Path, name: &str, info: &LocalBranch) -> Result<Option<UndoRecord>, GitError> {
    perform(root, &["branch", "-D", name])?;
    let head = current_head(root);
    Ok(UndoRecord::new(
        UndoAction::DeleteBranch { name: name.to_string(), sha: info.target.clone(), upstream: info.upstream.clone() },
        head.clone(),
        head,
        Default::default(),
    ))
}

/// LocalBranchRemoval (git-cowork PR #54): how a local branch can be
/// deleted from its menu. Git refuses to delete a branch any worktree has
/// checked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalBranchRemoval {
    /// Checked out in this tab: switch to another branch first.
    None,
    /// Not checked out anywhere: `git branch -D`.
    Delete,
    /// Checked out in a linked worktree: remove that worktree (and the branch with it).
    RemoveWorktree(std::path::PathBuf),
    /// Checked out in the main worktree, which can't be removed: it lets go
    /// of the branch (`switch --detach`, same commit, files untouched), then
    /// the branch is deleted.
    DetachMainWorktree(std::path::PathBuf),
}

/// `other`: the worktree other than this tab's that has the branch checked out.
pub fn local_branch_removal(is_head: bool, other: Option<&crate::git::Worktree>) -> LocalBranchRemoval {
    let Some(wt) = other else { return if is_head { LocalBranchRemoval::None } else { LocalBranchRemoval::Delete } };
    if !wt.is_main {
        return LocalBranchRemoval::RemoveWorktree(wt.path.clone());
    }
    // A bare main repository has no files and no branch checked out.
    if wt.is_bare { LocalBranchRemoval::None } else { LocalBranchRemoval::DetachMainWorktree(wt.path.clone()) }
}

/// RepoModel.confirmDeleteLocalBranch(detaching:): the main worktree at
/// `main` lets go of the branch first, then it is deleted.
/// Detaches only while the main worktree still has the branch checked out:
/// it may have switched since the menu was built (v0.10.2).
pub fn delete_local_detaching(root: &Path, main: &Path, name: &str, info: &LocalBranch) -> Result<Option<UndoRecord>, GitError> {
    if crate::run::text(main, &["symbolic-ref", "--quiet", "--short", "HEAD"]).trim() == name {
        perform(main, &["switch", "--detach"])?;
    }
    delete_local(root, name, info)
}

/// WorktreeCheckout's "Check Out Here" (git-cowork PR #57): the worktree
/// at `holder` lets go of `name` (`switch --detach`: same commit, files and
/// uncommitted changes untouched), so the branch can be checked out
/// elsewhere. Only while it still has the branch: it may have switched since
/// the question was asked.
pub fn let_go_of(holder: &Path, name: &str) -> Result<(), GitError> {
    if crate::run::text(holder, &["symbolic-ref", "--quiet", "--short", "HEAD"]).trim() == name {
        perform(holder, &["switch", "--detach"])?;
    }
    Ok(())
}

/// Deletes a branch on the server. Already gone there: clean up the stale
/// entry here (fetch --prune) and still report the failure.
pub fn delete_remote(root: &Path, remote: &str, branch: &str) -> Result<(), GitError> {
    let spec = format!("refs/heads/{branch}");
    let r = perform(root, &["push", remote, "--delete", &spec]);
    if let Err(e) = &r
        && crate::failure::GitFailure::classify(&e.message) == crate::failure::GitFailure::RemoteRefMissing
    {
        let _ = perform(root, &["fetch", "--prune", remote]);
    }
    r
}

/// How many commits exist only on `name`, said for a question about deleting it.
pub fn only_on_branch_message(root: &Path, name: &str) -> String {
    let refspec = format!("refs/heads/{name}");
    let exclude = format!("--exclude={name}");
    let n: usize = run::text(root, &["rev-list", "--count", &refspec, "--not", &exclude, "--branches", "--remotes"]).trim().parse().unwrap_or(0);
    match n {
        0 => tr("All its commits are also on other branches, so nothing is lost.").into(),
        1 => tr("1 commit exists only on this branch and goes away with it.").into(),
        n => trf("%lld commits exist only on this branch and go away with it.", &[&n]),
    }
}

/// Pulls a branch that isn't checked out here: fetch the remote branch
/// straight into it, which only works as a fast-forward.
pub fn pull_other(root: &Path, remote: &str, branch: &str, local: &str) -> Result<(), GitError> {
    let spec = format!("refs/heads/{branch}:refs/heads/{local}");
    perform(root, &["fetch", "--end-of-options", remote, &spec])
}

/// BranchLookup.pushArguments: to the upstream it tracks, else to
/// `fallback`, which becomes its upstream. Full refs, so a tag of the same
/// name can't make the push ambiguous.
pub fn push_arguments(branch: &str, upstream: Option<&str>, remotes: &[String], fallback: Option<&str>) -> Option<Vec<String>> {
    let local = format!("refs/heads/{branch}");
    if let Some(up) = upstream
        && let Some((r, b)) = names::split_remote(up, remotes)
        && remotes.iter().any(|x| x == r)
    {
        return Some(vec!["push".into(), r.into(), format!("{local}:refs/heads/{b}")]);
    }
    let fallback = fallback?;
    Some(vec!["push".into(), "-u".into(), fallback.into(), format!("{local}:{local}")])
}

pub fn push_args(root: &Path, args: &[String]) -> Result<(), GitError> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    perform(root, &a)
}

/// `worktree remove [--force] <path>`, run from the main worktree.
pub fn remove_worktree(main: &Path, path: &Path, force: bool) -> Result<(), GitError> {
    let p = path.to_string_lossy();
    if force { perform(main, &["worktree", "remove", "--force", &p]) } else { perform(main, &["worktree", "remove", &p]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_branch_removal_cases() {
        // LocalBranchRemovalTests (PR #54).
        let wt = |main: bool, bare: bool| crate::git::Worktree {
            path: if main { "/repo".into() } else { "/repo-feature".into() },
            head: Some("abc".into()),
            branch: Some("feature".into()),
            is_bare: bare,
            is_locked: false,
            is_prunable: false,
            is_main: main,
            changes: 0,
            ..Default::default()
        };
        assert_eq!(local_branch_removal(false, None), LocalBranchRemoval::Delete);
        assert_eq!(local_branch_removal(true, None), LocalBranchRemoval::None);
        assert_eq!(local_branch_removal(false, Some(&wt(false, false))), LocalBranchRemoval::RemoveWorktree("/repo-feature".into()));
        assert_eq!(local_branch_removal(false, Some(&wt(true, false))), LocalBranchRemoval::DetachMainWorktree("/repo".into()));
        assert_eq!(local_branch_removal(false, Some(&wt(true, true))), LocalBranchRemoval::None);
    }

    #[test]
    fn detaching_rechecks_the_main_worktree() {
        // RepoActions v0.10.2: the main worktree is only detached while it
        // still has the branch checked out.
        let dir = std::env::temp_dir().join(format!("gc-detach-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let main = dir.join("main");
        let wt = dir.join("wt");
        std::fs::create_dir_all(&main).unwrap();
        let g = |d: &Path, args: &[&str]| run::run(d, args, None).unwrap();
        g(&main, &["init", "-q", "-b", "main"]);
        g(&main, &["config", "user.name", "T"]);
        g(&main, &["config", "user.email", "t@example.com"]);
        g(&main, &["config", "commit.gpgsign", "false"]);
        std::fs::write(main.join("a"), "1").unwrap();
        g(&main, &["add", "."]);
        g(&main, &["commit", "-qm", "one"]);
        g(&main, &["branch", "gone"]);
        g(&main, &["branch", "other"]);
        g(&main, &["worktree", "add", "-q", wt.to_str().unwrap(), "other"]);
        let info = |b: &str| LocalBranch { target: run::text(&main, &["rev-parse", b]).trim().to_string(), ..Default::default() };

        // Checked out in main: detached, then deleted.
        g(&main, &["switch", "-q", "gone"]);
        delete_local_detaching(&wt, &main, "gone", &info("gone")).unwrap();
        assert_eq!(current_head(&main).branch, None);
        assert!(run::text(&main, &["branch", "--list", "gone"]).trim().is_empty());

        // Main switched to another branch since: it stays on that branch.
        g(&main, &["switch", "-q", "main"]);
        g(&main, &["branch", "late"]);
        delete_local_detaching(&wt, &main, "late", &info("late")).unwrap();
        assert_eq!(current_head(&main).branch.as_deref(), Some("main"));
        assert!(run::text(&main, &["branch", "--list", "late"]).trim().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_linked_worktree_lets_go_of_its_branch() {
        // GitActionsSelfTest step 12 (PR #57): Check Out Here takes the
        // branch from a linked worktree, which keeps its uncommitted change.
        let dir = std::env::temp_dir().join(format!("gc-let-go-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let main = dir.join("main");
        let wt = dir.join("wt");
        std::fs::create_dir_all(&main).unwrap();
        let g = |d: &Path, args: &[&str]| run::run(d, args, None).unwrap();
        g(&main, &["init", "-q", "-b", "main"]);
        g(&main, &["config", "user.name", "T"]);
        g(&main, &["config", "user.email", "t@example.com"]);
        g(&main, &["config", "commit.gpgsign", "false"]);
        std::fs::write(main.join("a"), "1").unwrap();
        g(&main, &["add", "."]);
        g(&main, &["commit", "-qm", "one"]);
        g(&main, &["worktree", "add", "-q", "-b", "development", wt.to_str().unwrap()]);
        std::fs::write(wt.join("a"), "unsaved").unwrap();

        assert!(checkout_local(&main, "development").is_err(), "git refuses while the worktree has it");
        let_go_of(&wt, "development").unwrap();
        assert_eq!(current_head(&wt).branch, None);
        assert_eq!(std::fs::read_to_string(wt.join("a")).unwrap(), "unsaved");
        checkout_local(&main, "development").unwrap();
        assert_eq!(current_head(&main).branch.as_deref(), Some("development"));

        // Not on the branch anymore: nothing to let go of, nothing changes.
        g(&wt, &["switch", "-q", "-c", "elsewhere"]);
        let_go_of(&wt, "development").unwrap();
        assert_eq!(current_head(&wt).branch.as_deref(), Some("elsewhere"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tracking_counts() {
        assert_eq!(super::track_counts("[ahead 2, behind 1]"), (2, 1));
        assert_eq!(super::track_counts("[behind 3]"), (0, 3));
        assert_eq!(super::track_counts("[gone]"), (0, 0));
        assert_eq!(super::track_counts(""), (0, 0));
    }

    #[test]
    fn push_arguments_follow_the_upstream() {
        let remotes = vec!["origin".to_string()];
        assert_eq!(
            push_arguments("fix", Some("origin/fix-2"), &remotes, Some("origin")).unwrap(),
            vec!["push", "origin", "refs/heads/fix:refs/heads/fix-2"]
        );
        assert_eq!(push_arguments("fix", None, &remotes, Some("origin")).unwrap(), vec!["push", "-u", "origin", "refs/heads/fix:refs/heads/fix"]);
        assert!(push_arguments("fix", None, &remotes, None).is_none());
    }

    #[test]
    fn checkout_reset_delete_and_undo() {
        let dir = std::env::temp_dir().join(format!("gc-branch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let g = |args: &[&str]| run::run(&dir, args, None).unwrap();
        g(&["init", "-q", "-b", "main"]);
        g(&["config", "user.name", "T"]);
        g(&["config", "user.email", "t@example.com"]);
        g(&["config", "commit.gpgsign", "false"]);
        std::fs::write(dir.join("a"), "1").unwrap();
        g(&["add", "."]);
        g(&["commit", "-qm", "one"]);
        g(&["branch", "dev"]);
        std::fs::write(dir.join("a"), "2").unwrap();
        g(&["commit", "-qam", "two"]);

        // Checkout and its undo.
        let rec = checkout_local(&dir, "dev").unwrap().unwrap();
        assert_eq!(current_head(&dir).branch.as_deref(), Some("dev"));
        crate::undo::undo(&dir, &rec).unwrap();
        assert_eq!(current_head(&dir).branch.as_deref(), Some("main"));

        // Soft reset back one commit, then undo.
        let two = current_head(&dir).sha.unwrap();
        let rec = reset(&dir, "HEAD~1", ResetMode::Soft).unwrap().unwrap();
        assert_ne!(current_head(&dir).sha.as_deref(), Some(two.as_str()));
        crate::undo::undo(&dir, &rec).unwrap();
        assert_eq!(current_head(&dir).sha.as_deref(), Some(two.as_str()));

        // Delete a branch and bring it back.
        let info = local_branches(&dir).remove("dev").unwrap();
        assert_eq!(only_on_branch_message(&dir, "dev"), "All its commits are also on other branches, so nothing is lost.");
        let rec = delete_local(&dir, "dev", &info).unwrap().unwrap();
        assert!(!local_branches(&dir).contains_key("dev"));
        crate::undo::undo(&dir, &rec).unwrap();
        assert_eq!(local_branches(&dir)["dev"].target, info.target);

        // Revert makes a new commit.
        revert(&dir, &two, false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a")).unwrap(), "1");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
