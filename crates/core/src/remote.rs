//! Fetch, pull and push (RepoActions.swift "Remote", PullMode.swift).

use std::path::Path;

use crate::failure::CatchUp;
use crate::log;
use crate::run::{self, GitError};

/// Pull ▾ variants. `--autostash`: uncommitted changes are put aside and
/// back instead of git refusing to pull.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullMode {
    Default,
    FfOnly,
    Rebase,
    Merge,
}

impl PullMode {
    pub const ALL: [PullMode; 4] = [PullMode::Default, PullMode::FfOnly, PullMode::Rebase, PullMode::Merge];

    pub fn title(self) -> &'static str {
        match self {
            PullMode::Default => "Pull",
            PullMode::FfOnly => "Pull (fast-forward only)",
            PullMode::Rebase => "Pull (rebase)",
            PullMode::Merge => "Pull (merge)",
        }
    }

    pub fn args(self) -> &'static [&'static str] {
        match self {
            PullMode::Default => &["pull", "--autostash"],
            PullMode::FfOnly => &["pull", "--ff-only", "--autostash"],
            PullMode::Rebase => &["pull", "--rebase", "--autostash"],
            PullMode::Merge => &["pull", "--no-rebase", "--autostash"],
        }
    }
}

pub const FETCH_ALL: &[&str] = &["fetch", "--all", "--prune"];

/// Runs one logged action.
pub fn perform(root: &Path, args: &[&str]) -> Result<(), GitError> {
    log::run(root, args, None).map(|_| ())
}

/// Whether the user set pull.rebase or pull.ff: then plain `git pull`
/// already does what they want.
pub fn has_pull_preference(root: &Path) -> bool {
    CatchUp::PULL_PREFERENCE_KEYS.iter().any(|k| !run::text(root, &["config", "--get", k]).trim().is_empty())
}

/// How HEAD compares with `target`; None when `target` doesn't exist
/// (typically deleted on the server).
pub fn catch_up_plan(root: &Path, target: &str) -> Option<CatchUp> {
    let range = format!("HEAD...{target}");
    let o = run::execute(root, &["rev-list", "--left-right", "--count", &range], None);
    if !o.ok() {
        return None;
    }
    CatchUp::from_rev_list(&o.text())
}

/// What the toolbar's plain Pull ends with, once fetched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PullResult {
    Done,
    /// The upstream is gone on the server.
    UpstreamGone,
    /// Both sides have new commits: ask merge or rebase.
    Diverged { ahead: usize, behind: usize },
}

/// RepoModel.pull(.default) with an upstream and no pull preference: fetch,
/// then fast-forward when only the upstream moved.
pub fn pull_catching_up(root: &Path) -> Result<PullResult, GitError> {
    perform(root, &["fetch"])?;
    catch_up(root, "@{upstream}")
}

/// RepoModel.catchUp(with:): brings the checked-out branch up to `target`
/// when only `target` moved; says so when both did or `target` is gone.
pub fn catch_up(root: &Path, target: &str) -> Result<PullResult, GitError> {
    match catch_up_plan(root, target) {
        None => Ok(PullResult::UpstreamGone),
        Some(CatchUp::UpToDate) | Some(CatchUp::AheadOnly) => Ok(PullResult::Done),
        Some(CatchUp::FastForward) => perform(root, &["merge", "--ff-only", "--autostash", target]).map(|_| PullResult::Done),
        Some(CatchUp::Diverged { ahead, behind }) => Ok(PullResult::Diverged { ahead, behind }),
    }
}

/// RepoModel.checkoutAndPull after the checkout: fetch just that branch
/// (offline, the last fetch still works), then catch up with it.
pub fn fetch_and_catch_up(root: &Path, remote: &str, branch: &str) -> Result<PullResult, GitError> {
    let _ = perform(root, &["fetch", "--end-of-options", remote, branch]);
    catch_up(root, &format!("{remote}/{branch}"))
}

pub fn merge_upstream(root: &Path) -> Result<(), GitError> {
    merge_with(root, "@{upstream}")
}

pub fn rebase_upstream(root: &Path) -> Result<(), GitError> {
    rebase_onto(root, "@{upstream}")
}

pub fn merge_with(root: &Path, target: &str) -> Result<(), GitError> {
    perform(root, &["merge", "--no-edit", "--autostash", target])
}

pub fn rebase_onto(root: &Path, target: &str) -> Result<(), GitError> {
    perform(root, &["rebase", "--autostash", target])
}

/// `git push`, optionally with lease.
pub fn push(root: &Path, force: bool) -> Result<(), GitError> {
    if force {
        perform(root, &["push", "--force-with-lease"])
    } else {
        perform(root, &["push"])
    }
}

/// Pushes `branch` to `remote` as `remote_branch` and tracks it.
pub fn push_to(root: &Path, branch: &str, remote: &str, remote_branch: &str) -> Result<(), GitError> {
    push_to_with(root, branch, remote, remote_branch, false)
}

/// push_to, optionally with lease: a force push to a chosen branch.
pub fn push_to_with(root: &Path, branch: &str, remote: &str, remote_branch: &str, force: bool) -> Result<(), GitError> {
    let spec = format!("refs/heads/{branch}:refs/heads/{remote_branch}");
    let mut args = vec!["push", "-u"];
    if force {
        args.push("--force-with-lease");
    }
    args.extend(["--end-of-options", remote, spec.as_str()]);
    perform(root, &args)
}

/// Where a push went: `remote/branch` of its refspec, None for a plain
/// `git push` (its upstream).
pub fn push_destination(args: &[String]) -> Option<String> {
    let at = args.iter().position(|a| a == "--end-of-options")?;
    let remote = args.get(at + 1)?;
    let dest = args.get(at + 2)?.split_once(':')?.1;
    Some(format!("{remote}/{}", dest.strip_prefix("refs/heads/").unwrap_or(dest)))
}

/// Whether every commit `target` has and `branch` doesn't is an older
/// version of one of `branch`'s own: same author, author time and subject,
/// as a rebase or an amend leaves them, and committed no later than ours.
/// Then the server only has the commits from before the rewrite, and a
/// force push loses nothing. (Not by patch: a rebase that had to resolve
/// a conflict changes it. The commit time tells a rewrite here from one
/// pushed from elsewhere, whose copy is the newer.)
pub fn only_older_versions(root: &Path, branch: &str, target: &str) -> bool {
    let commits = |range: String| -> Vec<(String, i64)> {
        run::text(root, &["log", "--format=%ae%x1f%at%x1f%s%x1e%ct", &range])
            .lines()
            .filter_map(|l| l.rsplit_once('\x1e'))
            .map(|(key, time)| (key.to_string(), time.trim().parse().unwrap_or(i64::MAX)))
            .collect()
    };
    let theirs = commits(format!("{branch}..{target}"));
    if theirs.is_empty() {
        return false;
    }
    let mut ours: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for (key, time) in commits(format!("{target}..{branch}")) {
        let newest = ours.entry(key).or_insert(i64::MIN);
        *newest = (*newest).max(time);
    }
    theirs.iter().all(|(key, time)| ours.get(key).is_some_and(|ours| ours >= time))
}

/// The push sheet's suggestions from `remote_branches` ("origin/main"):
/// the branches on `remote` whose name contains `typed` (case ignored),
/// the `first` ones ahead, then those starting with it, else in the
/// list's order; at most `limit`.
pub fn push_suggestions(remote_branches: &[String], remote: &str, typed: &str, first: &[&str], limit: usize) -> Vec<String> {
    let prefix = format!("{remote}/");
    let q = typed.trim().to_lowercase();
    let mut names: Vec<&str> =
        remote_branches.iter().filter_map(|r| r.strip_prefix(&prefix)).filter(|n| *n != "HEAD" && n.to_lowercase().contains(&q)).collect();
    names.sort_by_key(|n| (first.iter().position(|f| f == n).unwrap_or(usize::MAX), !n.to_lowercase().starts_with(&q)));
    names.into_iter().take(limit).map(str::to_string).collect()
}

pub fn remote_names(root: &Path) -> Vec<String> {
    run::text(root, &["remote"]).lines().map(str::to_string).filter(|s| !s.is_empty()).collect()
}

pub use crate::names::split_remote;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_branches_on_the_remote() {
        let r: Vec<String> = ["origin/development", "origin/feat/analysis", "origin/main", "up/feat/x", "origin/fix/Analysis-2"].iter().map(|s| s.to_string()).collect();
        assert_eq!(push_suggestions(&r, "origin", "", &[], 10), ["development", "feat/analysis", "main", "fix/Analysis-2"]);
        assert_eq!(push_suggestions(&r, "origin", "", &["main"], 2), ["main", "development"]);
        // Starting with what was typed first, case ignored.
        assert_eq!(push_suggestions(&r, "origin", "ANA", &[], 10), ["feat/analysis", "fix/Analysis-2"]);
        assert_eq!(push_suggestions(&r, "origin", "fix", &[], 10), ["fix/Analysis-2"]);
        assert_eq!(push_suggestions(&r, "up", "", &[], 10), ["feat/x"]);
    }

    #[test]
    fn push_destination_from_the_refspec() {
        let a = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(push_destination(&a(&["push", "-u", "--force-with-lease", "--end-of-options", "origin", "refs/heads/a:refs/heads/feat/b"])).as_deref(), Some("origin/feat/b"));
        assert_eq!(push_destination(&a(&["push", "--force-with-lease"])), None);
    }

    /// A branch rebased onto a newer main: the server has only the old
    /// versions of its commits. Not when someone else pushed one more.
    #[test]
    fn a_rebased_branch_leaves_only_older_versions_on_the_server() {
        let base = std::env::temp_dir().join(format!("gc-rewrite-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (bare, a, b) = (base.join("bare.git"), base.join("a"), base.join("b"));
        std::fs::create_dir_all(&base).unwrap();
        let g = |dir: &Path, args: &[&str]| run::run(dir, args, None).unwrap();
        g(&base, &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        for d in [&a, &b] {
            g(&base, &["clone", "-q", bare.to_str().unwrap(), d.to_str().unwrap()]);
            for (k, v) in [("user.name", "T"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
                g(d, &["config", k, v]);
            }
        }
        let commit = |d: &Path, file: &str, text: &str, msg: &str| {
            std::fs::write(d.join(file), text).unwrap();
            g(d, &["add", "."]);
            g(d, &["commit", "-qm", msg]);
        };
        commit(&a, "x.txt", "1\n", "one");
        g(&a, &["push", "-q", "origin", "main"]);
        g(&a, &["switch", "-q", "-c", "feat"]);
        commit(&a, "f.txt", "f\n", "feat one");
        commit(&a, "f.txt", "f2\n", "feat two");
        g(&a, &["push", "-q", "-u", "origin", "feat"]);
        g(&a, &["switch", "-q", "main"]);
        commit(&a, "x.txt", "2\n", "main two");
        g(&a, &["push", "-q", "origin", "main"]);
        g(&a, &["switch", "-q", "feat"]);
        g(&a, &["rebase", "-q", "main"]);
        // The push is refused as the app sees it; the server has only the old two.
        let err = push_to_with(&a, "feat", "origin", "feat", false).unwrap_err();
        assert_eq!(crate::failure::GitFailure::classify(&err.message), crate::failure::GitFailure::PushRejected);
        assert!(err.message.contains("non-fast-forward"), "{}", err.message);
        assert_eq!(push_destination(&err.args).as_deref(), Some("origin/feat"));
        assert!(only_older_versions(&a, "feat", "origin/feat"));
        // Nothing to bring in: no.
        assert!(!only_older_versions(&a, "main", "origin/main"));
        // Someone adds a commit of their own on the server: no.
        g(&b, &["fetch", "-q"]);
        g(&b, &["switch", "-q", "feat"]);
        commit(&b, "g.txt", "g\n", "their commit");
        g(&b, &["push", "-q", "origin", "feat"]);
        g(&a, &["fetch", "-q"]);
        assert!(!only_older_versions(&a, "feat", "origin/feat"));
        // Someone amends "feat two" elsewhere (same author, time and
        // subject) and force-pushes it: theirs is committed later, the
        // newer version, so no.
        g(&b, &["reset", "-q", "--hard", "HEAD~1"]);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(b.join("f.txt"), "f3\n").unwrap();
        g(&b, &["commit", "-qa", "--amend", "--no-edit"]);
        g(&b, &["push", "-q", "--force", "origin", "feat"]);
        g(&a, &["fetch", "-q"]);
        assert!(!only_older_versions(&a, "feat", "origin/feat"));
        // Force Push forces: the server's feat is ours afterwards.
        push_to_with(&a, "feat", "origin", "feat", true).unwrap();
        let bare_feat = run::text(&bare, &["rev-parse", "refs/heads/feat"]);
        assert_eq!(bare_feat.trim(), run::text(&a, &["rev-parse", "feat"]).trim());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn pull_fast_forwards_from_a_bare_remote() {
        let base = std::env::temp_dir().join(format!("gc-remote-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (bare, a, b) = (base.join("bare.git"), base.join("a"), base.join("b"));
        std::fs::create_dir_all(&base).unwrap();
        let g = |dir: &Path, args: &[&str]| run::run(dir, args, None).unwrap();
        g(&base, &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        for d in [&a, &b] {
            g(&base, &["clone", "-q", bare.to_str().unwrap(), d.to_str().unwrap()]);
            g(d, &["config", "user.name", "T"]);
            g(d, &["config", "user.email", "t@example.com"]);
            g(d, &["config", "commit.gpgsign", "false"]);
        }
        std::fs::write(a.join("x.txt"), "1\n").unwrap();
        g(&a, &["add", "."]);
        g(&a, &["commit", "-qm", "one"]);
        push_to(&a, "main", "origin", "main").unwrap();
        g(&b, &["fetch", "-q"]);
        g(&b, &["checkout", "-q", "main"]);
        std::fs::write(a.join("x.txt"), "2\n").unwrap();
        g(&a, &["commit", "-qam", "two"]);
        push(&a, false).unwrap();
        assert_eq!(pull_catching_up(&b).unwrap(), PullResult::Done);
        // Git for Windows checks out with CRLF (core.autocrlf in its system config).
        assert_eq!(std::fs::read_to_string(b.join("x.txt")).unwrap().replace("\r\n", "\n"), "2\n");
        // Both sides move: diverged.
        std::fs::write(a.join("a.txt"), "a\n").unwrap();
        g(&a, &["add", "."]);
        g(&a, &["commit", "-qm", "a"]);
        push(&a, false).unwrap();
        std::fs::write(b.join("b.txt"), "b\n").unwrap();
        g(&b, &["add", "."]);
        g(&b, &["commit", "-qm", "b"]);
        assert_eq!(pull_catching_up(&b).unwrap(), PullResult::Diverged { ahead: 1, behind: 1 });
        rebase_upstream(&b).unwrap();
        assert!(b.join("a.txt").exists());
        assert!(log::entries().iter().any(|e| e.args.first().map(String::as_str) == Some("rebase")));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
