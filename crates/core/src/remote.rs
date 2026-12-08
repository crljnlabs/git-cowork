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
    let spec = format!("refs/heads/{branch}:refs/heads/{remote_branch}");
    perform(root, &["push", "-u", "--end-of-options", remote, &spec])
}

pub fn remote_names(root: &Path) -> Vec<String> {
    run::text(root, &["remote"]).lines().map(str::to_string).filter(|s| !s.is_empty()).collect()
}

pub use crate::names::split_remote;

#[cfg(test)]
mod tests {
    use super::*;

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
