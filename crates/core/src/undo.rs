//! Edit > Undo for git actions. Port of Undo.swift plus
//! RepoActions.snapshotWorkingCopy and the discard that uses it.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::run::{self, GitError};
use crate::status::{Area, FileChange, FileStatus, WorkingStatus};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

impl ResetMode {
    pub fn flag(self) -> &'static str {
        match self {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        }
    }
}

/// Where HEAD points: the commit, and the branch when one is checked out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct HeadState {
    pub sha: Option<String>,
    pub branch: Option<String>,
}

impl HeadState {
    pub fn of(st: &WorkingStatus) -> HeadState {
        HeadState { sha: st.head_oid.clone(), branch: st.branch.clone() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoAction {
    Commit,
    Amend,
    Reset(ResetMode),
    Checkout,
    /// A local branch, with the commit it pointed at and its upstream.
    DeleteBranch { name: String, sha: String, upstream: Option<String> },
    /// Discarded working-copy changes of `paths`, saved first in a commit
    /// (`snapshot`) that no branch points at.
    Discard { snapshot: String, paths: Vec<String> },
}

/// One git action that Undo can take back, with what the repo looked like
/// before and after, so a later check can tell whether it moved on since.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoRecord {
    pub action: UndoAction,
    pub before: HeadState,
    pub after: HeadState,
    /// Working copy right after the action (change_keys).
    pub after_changes: HashSet<String>,
}

/// The parts of the repo an undo check looks at.
#[derive(Clone, Debug, Default)]
pub struct UndoContext {
    pub head: HeadState,
    /// name -> sha
    pub local_branches: HashMap<String, String>,
    /// origin/main
    pub remote_branches: HashSet<String>,
    pub changes: HashSet<String>,
    pub operation_in_progress: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoCheck {
    /// git commands to run in order.
    Ready(Vec<Vec<String>>),
    Blocked(String),
}

impl UndoCheck {
    pub fn commands(&self) -> Option<&Vec<Vec<String>>> {
        match self {
            UndoCheck::Ready(c) => Some(c),
            UndoCheck::Blocked(_) => None,
        }
    }
}

fn cmd(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

impl UndoRecord {
    /// None when the action left nothing that can be taken back safely.
    pub fn new(action: UndoAction, before: HeadState, after: HeadState, after_changes: HashSet<String>) -> Option<UndoRecord> {
        match action {
            UndoAction::Commit | UndoAction::Amend | UndoAction::Reset(_) => {
                if before.sha.is_none() || after.sha.is_none() || before.sha == after.sha || before.branch != after.branch {
                    return None;
                }
            }
            UndoAction::Checkout => {
                if before.sha.is_none() || before == after {
                    return None;
                }
            }
            UndoAction::DeleteBranch { .. } | UndoAction::Discard { .. } => {}
        }
        Some(UndoRecord { action, before, after, after_changes })
    }

    /// Menu title, e.g. "Undo Commit".
    pub fn title(&self) -> &'static str {
        match self.action {
            UndoAction::Commit => "Undo Commit",
            UndoAction::Amend => "Undo Amend",
            UndoAction::Reset(_) => "Undo Reset",
            UndoAction::Checkout => "Undo Checkout",
            UndoAction::DeleteBranch { .. } => "Undo Delete Branch",
            UndoAction::Discard { .. } => "Undo Discard",
        }
    }

    /// Whether the working copy (not the index) has a change at one of
    /// `paths` or inside one of them. `changes` holds "area:status:path".
    pub fn working_copy_touches(paths: &[String], changes: &HashSet<String>) -> bool {
        changes.iter().any(|key| {
            let parts: Vec<&str> = key.splitn(3, ':').collect();
            if parts.len() != 3 || parts[0] == "staged" {
                return false;
            }
            let path = parts[2];
            paths.iter().any(|p| {
                let dir = if p.ends_with('/') { p.clone() } else { format!("{p}/") };
                path == p || path.starts_with(&dir) || (p.ends_with('/') && format!("{path}/") == *p)
            })
        })
    }

    /// The git commands that take the action back, or why it can't be now.
    pub fn check(&self, repo: &UndoContext) -> UndoCheck {
        let blocked = |s: &str| UndoCheck::Blocked(s.to_string());
        match &self.action {
            UndoAction::DeleteBranch { name, sha, upstream } => {
                if repo.local_branches.contains_key(name) {
                    return UndoCheck::Blocked(format!("A branch named {name} exists again."));
                }
                let mut c = vec![cmd(&["branch", "--no-track", name, sha])];
                if let Some(u) = upstream.as_ref().filter(|u| repo.remote_branches.contains(*u)) {
                    c.push(vec!["branch".into(), format!("--set-upstream-to={u}"), name.clone()]);
                }
                return UndoCheck::Ready(c);
            }
            UndoAction::Discard { snapshot, paths } => {
                if repo.head != self.after {
                    return blocked("HEAD moved since.");
                }
                if repo.operation_in_progress {
                    return blocked("A merge, rebase, cherry-pick or revert is in progress.");
                }
                if Self::working_copy_touches(paths, &repo.changes) {
                    return blocked("Some of these files were changed again since. Undo would overwrite those changes.");
                }
                let mut c = vec!["restore".to_string(), format!("--source={snapshot}"), "--worktree".into(), "--".into()];
                c.extend(paths.iter().cloned());
                return UndoCheck::Ready(vec![c]);
            }
            _ => {}
        }
        if repo.head != self.after {
            return blocked("HEAD moved since.");
        }
        if repo.operation_in_progress {
            return blocked("A merge, rebase, cherry-pick or revert is in progress.");
        }
        let Some(old) = self.before.sha.clone() else { return blocked("Nothing to go back to.") };
        match &self.action {
            UndoAction::Commit | UndoAction::Amend => UndoCheck::Ready(vec![cmd(&["reset", "--soft", &old])]),
            UndoAction::Reset(mode) => {
                if *mode == ResetMode::Hard && repo.changes != self.after_changes {
                    return blocked("The working copy changed since the reset.");
                }
                UndoCheck::Ready(vec![cmd(&["reset", mode.flag(), &old])])
            }
            UndoAction::Checkout => match &self.before.branch {
                Some(b) => {
                    if !repo.local_branches.contains_key(b) {
                        return UndoCheck::Blocked(format!("{b} no longer exists."));
                    }
                    UndoCheck::Ready(vec![cmd(&["switch", b])])
                }
                None => UndoCheck::Ready(vec![cmd(&["switch", "--detach", &old])]),
            },
            UndoAction::DeleteBranch { .. } | UndoAction::Discard { .. } => blocked(""),
        }
    }

    /// Whether a recorded undo stays valid after the app ran `args`.
    pub fn survives(args: &[&str]) -> bool {
        match args.first() {
            None => true,
            Some(c) => ["add", "restore", "rm", "apply", "clean", "stash", "tag", "fetch", "checkout"].contains(c),
        }
    }
}

fn area_key(a: Area) -> &'static str {
    match a {
        Area::Staged => "staged",
        Area::Unstaged => "unstaged",
        Area::Untracked => "untracked",
        Area::Conflicted => "conflicted",
    }
}

fn status_code(s: FileStatus) -> char {
    match s {
        FileStatus::Modified => 'M',
        FileStatus::Added => 'A',
        FileStatus::Deleted => 'D',
        FileStatus::Renamed => 'R',
        FileStatus::Copied => 'C',
        FileStatus::TypeChanged => 'T',
        FileStatus::Untracked => '?',
        FileStatus::Conflicted => 'U',
        FileStatus::Unknown => 'X',
    }
}

/// Every change as "area:status:path" (WorkingStatus.changeKeys).
pub fn change_keys(st: &WorkingStatus) -> HashSet<String> {
    st.all().iter().map(|f| format!("{}:{}:{}", area_key(f.area), status_code(f.status), f.path)).collect()
}

/// Saves the working-copy version of `paths` in a commit no branch points
/// at, without touching the index or the files (a separate index file).
/// None if that fails; the discard then can't be undone.
pub fn snapshot_working_copy(root: &Path, paths: &[String], head: Option<&str>) -> Option<String> {
    if paths.is_empty() {
        return None;
    }
    let git_dir = run::text(root, &["rev-parse", "--absolute-git-dir"]);
    let git_dir = Path::new(git_dir.trim());
    let index = std::env::temp_dir().join(format!("git-cowork-{}-{}.index", std::process::id(), unique()));
    let real = git_dir.join("index");
    if real.exists() && std::fs::copy(&real, &index).is_err() {
        return None;
    }
    let result = (|| {
        let env = |args: &[&str]| {
            let mut c = run::command(root, args);
            // A fixed author: the snapshot is never shown, and git may not know the user yet.
            c.env("GIT_INDEX_FILE", &index)
                .env("GIT_AUTHOR_NAME", "git-cowork")
                .env("GIT_AUTHOR_EMAIL", "git-cowork@localhost")
                .env("GIT_COMMITTER_NAME", "git-cowork")
                .env("GIT_COMMITTER_EMAIL", "git-cowork@localhost");
            c.output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        };
        let mut add = vec!["add", "-A", "--"];
        add.extend(paths.iter().map(String::as_str));
        env(&add)?;
        let tree = env(&["write-tree"]).filter(|t| !t.is_empty())?;
        let mut commit = vec!["commit-tree", tree.as_str()];
        if let Some(h) = head {
            commit.extend(["-p", h]);
        }
        commit.extend(["-m", "git-cowork: discarded changes"]);
        env(&commit).filter(|s| !s.is_empty())
    })();
    let _ = std::fs::remove_file(&index);
    result
}

fn unique() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

/// RepoActions.discard after the user said yes: snapshot, restore/clean,
/// and the undo record (None if the snapshot failed).
pub fn discard_with_undo(root: &Path, changes: &[FileChange], st: &WorkingStatus) -> Result<Option<UndoRecord>, GitError> {
    let mut paths: Vec<String> = changes
        .iter()
        .filter(|c| c.area != Area::Untracked && c.area != Area::Conflicted)
        .map(|c| c.path.clone())
        .collect();
    paths.extend(changes.iter().filter(|c| c.area == Area::Untracked).map(|c| c.path.clone()));
    let head = HeadState::of(st);
    let snapshot = snapshot_working_copy(root, &paths, st.head_oid.as_deref());
    crate::status::discard(root, changes)?;
    Ok(snapshot.and_then(|s| UndoRecord::new(UndoAction::Discard { snapshot: s, paths }, head.clone(), head, HashSet::new())))
}

/// Runs the commands of a ready undo.
pub fn run_undo(root: &Path, commands: &[Vec<String>]) -> Result<(), GitError> {
    for c in commands {
        let args: Vec<&str> = c.iter().map(String::as_str).collect();
        crate::log::run(root, &args, None)?;
    }
    Ok(())
}

/// What `check` needs, read from the repo now (RepoUndo.context).
pub fn context(root: &Path) -> UndoContext {
    let st = WorkingStatus::load(root);
    let local_branches = run::text(root, &["for-each-ref", "--format=%(refname:short)%1f%(objectname)", "refs/heads"])
        .lines()
        .filter_map(|l| l.split_once('\u{1f}').map(|(n, s)| (n.to_string(), s.to_string())))
        .collect();
    let remote_branches = run::text(root, &["for-each-ref", "--format=%(refname:short)", "refs/remotes"]).lines().map(str::to_string).collect();
    let git_dir = run::text(root, &["rev-parse", "--absolute-git-dir"]);
    let git_dir = Path::new(git_dir.trim());
    let operation_in_progress = ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply"]
        .iter()
        .any(|f| git_dir.join(f).exists());
    UndoContext { head: HeadState::of(&st), local_branches, remote_branches, changes: change_keys(&st), operation_in_progress }
}

/// Checks the record against the repo as it is now and runs it.
pub fn undo(root: &Path, record: &UndoRecord) -> Result<(), GitError> {
    match record.check(&context(root)) {
        UndoCheck::Ready(c) => run_undo(root, &c),
        UndoCheck::Blocked(why) => Err(GitError { args: vec!["undo".into()], message: format!("Can't undo: {why}") }),
    }
}

/// Commit or amend, and the record that takes it back.
pub fn commit_with_undo(root: &Path, message: &str, amend: bool) -> Result<Option<UndoRecord>, GitError> {
    let before = HeadState::of(&WorkingStatus::load(root));
    crate::status::commit(root, message, amend)?;
    let after = WorkingStatus::load(root);
    let action = if amend { UndoAction::Amend } else { UndoAction::Commit };
    Ok(UndoRecord::new(action, before, HeadState::of(&after), change_keys(&after)))
}

/// RepoModel.makeInitialCommit, for a repository without commits: a
/// README.md with the repository's name if there's none, staged on its own,
/// then the first commit ("Initial commit"), undoable like any commit.
pub fn initial_commit(root: &Path, name: &str) -> Result<Option<UndoRecord>, GitError> {
    let readme = root.join("README.md");
    if !readme.exists() {
        // `try?` on the Mac: if it can't be written, staging says so.
        let _ = std::fs::write(&readme, format!("# {name}\n"));
    }
    crate::log::run(root, &["add", "--", "README.md"], None)?;
    commit_with_undo(root, "Initial commit", false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a() -> String {
        "a".repeat(40)
    }
    fn b() -> String {
        "b".repeat(40)
    }
    fn c() -> String {
        "c".repeat(40)
    }
    fn head(sha: Option<String>, branch: Option<&str>) -> HeadState {
        HeadState { sha, branch: branch.map(str::to_string) }
    }
    fn h(sha: String) -> HeadState {
        head(Some(sha), Some("main"))
    }
    fn ctx(head: HeadState) -> UndoContext {
        UndoContext { head, ..Default::default() }
    }
    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }
    fn rec(action: UndoAction, before: HeadState, after: HeadState) -> UndoRecord {
        UndoRecord::new(action, before, after, HashSet::new()).unwrap()
    }
    fn cmds(c: &[&[&str]]) -> UndoCheck {
        UndoCheck::Ready(c.iter().map(|x| cmd(x)).collect())
    }

    #[test]
    fn commit_undoes_with_soft_reset() {
        let r = rec(UndoAction::Commit, h(a()), h(b()));
        assert_eq!(r.title(), "Undo Commit");
        assert_eq!(r.check(&ctx(h(b()))), cmds(&[&["reset", "--soft", &a()]]));
    }

    #[test]
    fn amend_undoes_with_soft_reset() {
        let r = rec(UndoAction::Amend, h(a()), h(b()));
        assert_eq!(r.title(), "Undo Amend");
        assert_eq!(r.check(&ctx(h(b()))), cmds(&[&["reset", "--soft", &a()]]));
    }

    #[test]
    fn discard_applies_its_snapshot() {
        let r = rec(UndoAction::Discard { snapshot: c(), paths: vec!["x.txt".into(), "new.txt".into()] }, h(a()), h(a()));
        assert_eq!(r.title(), "Undo Discard");
        let src = format!("--source={}", c());
        assert_eq!(r.check(&ctx(h(a()))), cmds(&[&["restore", &src, "--worktree", "--", "x.txt", "new.txt"]]));
        assert!(r.check(&ctx(h(b()))).commands().is_none());
        assert!(r.check(&UndoContext { head: h(a()), operation_in_progress: true, ..Default::default() }).commands().is_none());
    }

    #[test]
    fn discard_refuses_once_its_files_changed_again() {
        let r = rec(UndoAction::Discard { snapshot: c(), paths: vec!["x.txt".into(), "new/".into()] }, h(a()), h(a()));
        let with = |ch: &[&str]| UndoContext { head: h(a()), changes: set(ch), ..Default::default() };
        assert!(r.check(&with(&["staged:M:x.txt", "unstaged:M:other.txt"])).commands().is_some());
        assert!(r.check(&with(&["unstaged:M:x.txt"])).commands().is_none());
        assert!(r.check(&with(&["untracked:?:new/a.txt"])).commands().is_none());
        assert!(r.check(&with(&["untracked:?:new/"])).commands().is_none());
        assert!(r.check(&with(&["unstaged:M:x.txt.bak", "untracked:?:newer.txt"])).commands().is_some());
    }

    #[test]
    fn first_commit_is_not_undoable() {
        assert!(UndoRecord::new(UndoAction::Commit, head(None, Some("main")), h(a()), HashSet::new()).is_none());
    }

    #[test]
    fn actions_that_did_not_move_head_are_not_recorded() {
        assert!(UndoRecord::new(UndoAction::Commit, h(a()), h(a()), HashSet::new()).is_none());
        assert!(UndoRecord::new(UndoAction::Reset(ResetMode::Hard), h(a()), h(a()), HashSet::new()).is_none());
        assert!(UndoRecord::new(UndoAction::Checkout, h(a()), h(a()), HashSet::new()).is_none());
    }

    #[test]
    fn commit_on_other_branch_is_not_recorded() {
        assert!(UndoRecord::new(UndoAction::Commit, head(Some(a()), Some("main")), head(Some(b()), Some("dev")), HashSet::new()).is_none());
    }

    #[test]
    fn blocked_once_head_moves() {
        let r = rec(UndoAction::Commit, h(a()), h(b()));
        assert!(r.check(&ctx(h(c()))).commands().is_none());
        assert!(r.check(&ctx(head(Some(b()), Some("dev")))).commands().is_none());
        assert!(r.check(&ctx(head(Some(b()), None))).commands().is_none());
    }

    #[test]
    fn blocked_during_merge_or_rebase() {
        let r = rec(UndoAction::Commit, h(a()), h(b()));
        assert!(r.check(&UndoContext { head: h(b()), operation_in_progress: true, ..Default::default() }).commands().is_none());
    }

    #[test]
    fn soft_and_mixed_reset_go_back_to_old_tip() {
        let soft = rec(UndoAction::Reset(ResetMode::Soft), h(b()), h(a()));
        let mixed = rec(UndoAction::Reset(ResetMode::Mixed), h(b()), h(a()));
        let cx = UndoContext { head: h(a()), changes: set(&["unstaged:M:x.txt"]), ..Default::default() };
        assert_eq!(soft.title(), "Undo Reset");
        assert_eq!(soft.check(&cx), cmds(&[&["reset", "--soft", &b()]]));
        assert_eq!(mixed.check(&cx), cmds(&[&["reset", "--mixed", &b()]]));
    }

    #[test]
    fn hard_reset_only_while_working_copy_is_untouched() {
        let left = set(&["untracked:?:notes.txt"]);
        let r = UndoRecord::new(UndoAction::Reset(ResetMode::Hard), h(b()), h(a()), left.clone()).unwrap();
        let with = |ch: HashSet<String>| UndoContext { head: h(a()), changes: ch, ..Default::default() };
        assert_eq!(r.check(&with(left.clone())), cmds(&[&["reset", "--hard", &b()]]));
        let mut more = left.clone();
        more.insert("unstaged:M:x.txt".into());
        assert!(r.check(&with(more)).commands().is_none());
        assert!(r.check(&with(HashSet::new())).commands().is_none());
    }

    #[test]
    fn checkout_switches_back_to_previous_branch() {
        let r = rec(UndoAction::Checkout, head(Some(a()), Some("main")), head(Some(b()), Some("dev")));
        assert_eq!(r.title(), "Undo Checkout");
        let both: HashMap<String, String> = [("main".to_string(), a()), ("dev".to_string(), b())].into();
        let cx = UndoContext { head: head(Some(b()), Some("dev")), local_branches: both, ..Default::default() };
        assert_eq!(r.check(&cx), cmds(&[&["switch", "main"]]));
        let dev: HashMap<String, String> = [("dev".to_string(), b())].into();
        let cx = UndoContext { head: head(Some(b()), Some("dev")), local_branches: dev, ..Default::default() };
        assert!(r.check(&cx).commands().is_none());
    }

    #[test]
    fn checkout_from_detached_goes_back_to_that_commit() {
        let r = rec(UndoAction::Checkout, head(Some(a()), None), head(Some(a()), Some("main")));
        assert_eq!(r.check(&ctx(head(Some(a()), Some("main")))), cmds(&[&["switch", "--detach", &a()]]));
    }

    #[test]
    fn deleted_branch_is_recreated_at_old_sha() {
        let r = rec(UndoAction::DeleteBranch { name: "dev".into(), sha: b(), upstream: Some("origin/dev".into()) }, h(a()), h(a()));
        assert_eq!(r.title(), "Undo Delete Branch");
        let cx = UndoContext { head: h(a()), remote_branches: set(&["origin/dev"]), ..Default::default() };
        assert_eq!(r.check(&cx), cmds(&[&["branch", "--no-track", "dev", &b()], &["branch", "--set-upstream-to=origin/dev", "dev"]]));
        assert_eq!(r.check(&ctx(h(a()))), cmds(&[&["branch", "--no-track", "dev", &b()]]));
        assert!(r.check(&ctx(h(c()))).commands().is_some());
    }

    #[test]
    fn deleted_branch_blocked_when_name_is_taken_again() {
        let r = rec(UndoAction::DeleteBranch { name: "dev".into(), sha: b(), upstream: None }, h(a()), h(a()));
        let cx = UndoContext { head: h(a()), local_branches: [("dev".to_string(), c())].into(), ..Default::default() };
        assert!(r.check(&cx).commands().is_none());
    }

    #[test]
    fn push_and_history_changes_drop_the_undo() {
        assert!(!UndoRecord::survives(&["push"]));
        assert!(!UndoRecord::survives(&["push", "origin", "--delete", "dev"]));
        assert!(!UndoRecord::survives(&["pull", "--rebase"]));
        assert!(!UndoRecord::survives(&["merge", "dev"]));
        assert!(!UndoRecord::survives(&["branch", "-m", "a", "b"]));
        assert!(UndoRecord::survives(&["add", "--", "x"]));
        assert!(UndoRecord::survives(&["fetch", "--all", "--prune"]));
        assert!(UndoRecord::survives(&["stash", "push"]));
    }

    #[test]
    fn change_keys_cover_every_area() {
        let f = |p: &str, s, a| FileChange { path: p.into(), old_path: None, status: s, area: a };
        let st = WorkingStatus {
            staged: vec![f("a", FileStatus::Modified, Area::Staged)],
            unstaged: vec![f("a", FileStatus::Modified, Area::Unstaged)],
            untracked: vec![f("n", FileStatus::Untracked, Area::Untracked)],
            ..Default::default()
        };
        assert_eq!(change_keys(&st), set(&["staged:M:a", "unstaged:M:a", "untracked:?:n"]));
    }

    #[test]
    fn discard_and_undo_in_a_temp_repo() {
        let dir = std::env::temp_dir().join(format!("gc-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let g = |args: &[&str]| run::run(&dir, args, None).unwrap();
        g(&["init", "-q", "-b", "main"]);
        g(&["config", "user.name", "T"]);
        g(&["config", "user.email", "t@example.com"]);
        g(&["config", "commit.gpgsign", "false"]);
        std::fs::write(dir.join("a.txt"), "1\n").unwrap();
        g(&["add", "."]);
        g(&["commit", "-qm", "init"]);
        std::fs::write(dir.join("a.txt"), "edited\n").unwrap();
        std::fs::write(dir.join("new.txt"), "new\n").unwrap();
        let st = WorkingStatus::load(&dir);
        let rec = discard_with_undo(&dir, &st.all(), &st).unwrap().expect("snapshot");
        // Git for Windows checks out with CRLF (core.autocrlf in its system config).
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap().replace("\r\n", "\n"), "1\n");
        assert!(!dir.join("new.txt").exists());
        // The index was not touched by the snapshot.
        assert!(WorkingStatus::load(&dir).is_clean());
        let cx = UndoContext { head: HeadState::of(&WorkingStatus::load(&dir)), changes: change_keys(&WorkingStatus::load(&dir)), ..Default::default() };
        let check = rec.check(&cx);
        run_undo(&dir, check.commands().unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap().replace("\r\n", "\n"), "edited\n");
        assert_eq!(std::fs::read_to_string(dir.join("new.txt")).unwrap().replace("\r\n", "\n"), "new\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
