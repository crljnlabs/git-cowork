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

/// What a push sent where: the local branch of its refspec and
/// `remote/branch` it went to; None for a plain `git push` (its upstream).
/// Both forms the app runs: `push [-u] [--force-with-lease]
/// [--end-of-options] REMOTE refs/heads/A:refs/heads/B`.
pub fn push_refspec(args: &[String]) -> Option<(String, String)> {
    let [.., remote, spec] = args else { return None };
    if remote.starts_with('-') || remote == "push" {
        return None;
    }
    let (src, dest) = spec.split_once(':')?;
    let local = src.strip_prefix("refs/heads/").unwrap_or(src);
    Some((local.to_string(), format!("{remote}/{}", dest.strip_prefix("refs/heads/").unwrap_or(dest))))
}

/// A commit the server's branch has and the pushed one doesn't.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerCommit {
    pub sha: String,
    pub subject: String,
    pub author: String,
    pub merge: bool,
    /// One of the branch's own commits, changed and pushed elsewhere:
    /// same author, author time and subject, committed later than ours.
    pub newer_of_ours: bool,
}

/// What the server's branch has that the pushed one doesn't.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PushCheck {
    /// Nothing (or the branch isn't there): a plain push goes through.
    Clear,
    /// Only older versions of the branch's own commits, as a rebase or an
    /// amend leaves them: a force push loses nothing. `sha`: the server's
    /// branch as checked, which the force push insists on.
    OnlyOlder { sha: String },
    /// Commits that aren't the branch's (oldest first), and how many older
    /// versions of its own besides.
    Theirs { sha: String, theirs: Vec<ServerCommit>, older: usize },
}

/// Compares `branch` with `target` (a remote-tracking branch, as last
/// fetched). A commit there is an older version of one of the branch's
/// when author, author time and subject match one of the branch's own
/// and it was committed no later: what a rebase or an amend leaves. (Not
/// by patch: a rebase that had to resolve a conflict changes it. The
/// commit time tells a rewrite here from one pushed from elsewhere, whose
/// copy is the newer.)
pub fn push_check(root: &Path, branch: &str, target: &str) -> PushCheck {
    let local = format!("refs/heads/{branch}");
    let remote = format!("refs/remotes/{target}");
    let Some(sha) = crate::branch_changes::sha(root, &remote) else { return PushCheck::Clear };
    // Author email, author time and subject (the key, \x1f between),
    // then commit time, sha, author and parents (\x1e between).
    let commits = |range: String| -> Vec<(String, i64, String, String, bool)> {
        run::text(root, &["log", "--reverse", "--format=%ae%x1f%at%x1f%s%x1e%ct%x1e%H%x1e%an%x1e%P", &range, "--"])
            .lines()
            .filter_map(|l| {
                let mut f = l.split('\x1e');
                let key = f.next()?.to_string();
                let time = f.next()?.trim().parse().unwrap_or(i64::MAX);
                let sha = f.next()?.to_string();
                let author = f.next()?.to_string();
                let merge = f.next().is_some_and(|p| p.split_whitespace().count() > 1);
                Some((key, time, sha, author, merge))
            })
            .collect()
    };
    let theirs = commits(format!("{local}..{remote}"));
    if theirs.is_empty() {
        return PushCheck::Clear;
    }
    let mut ours: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for (key, time, ..) in commits(format!("{remote}..{local}")) {
        let newest = ours.entry(key).or_insert(i64::MIN);
        *newest = (*newest).max(time);
    }
    let mut older = 0;
    let mut foreign = vec![];
    for (key, time, sha, author, merge) in theirs {
        match ours.get(&key) {
            Some(mine) if *mine >= time => older += 1,
            mine => {
                let subject = key.splitn(3, '\x1f').nth(2).unwrap_or_default().to_string();
                foreign.push(ServerCommit { sha, subject, author, merge, newer_of_ours: mine.is_some() });
            }
        }
    }
    if foreign.is_empty() { PushCheck::OnlyOlder { sha } } else { PushCheck::Theirs { sha, theirs: foreign, older } }
}

/// Fetches just `remote`'s `branch`, so a check sees the server as it is
/// now. False when the server couldn't be asked.
pub fn fetch_branch(root: &Path, remote: &str, branch: &str) -> bool {
    perform(root, &["fetch", "--end-of-options", remote, branch]).is_ok()
}

/// How a checked push ended.
#[derive(Debug)]
pub enum PushStep {
    Done,
    /// Not pushed: the server's branch has commits this one lacks, as
    /// fetched just now. The refusal, when git was asked and said no.
    Blocked(PushCheck, Option<GitError>),
}

/// Pushes `branch` to `remote`/`remote_branch` and tracks it. When the
/// server's branch has commits this one doesn't (known from the last
/// fetch, or git refuses for that), it fetches that branch and says what
/// they are instead of pushing. A plain push asks the server nothing more.
pub fn push_checked(root: &Path, branch: &str, remote: &str, remote_branch: &str) -> Result<PushStep, GitError> {
    let target = format!("{remote}/{remote_branch}");
    let tracking = format!("refs/remotes/{target}");
    let diverged = crate::branch_changes::sha(root, &tracking).is_some() && !crate::branch_changes::is_ancestor(root, &tracking, &format!("refs/heads/{branch}"));
    if diverged && fetch_branch(root, remote, remote_branch) {
        let check = push_check(root, branch, &target);
        if check != PushCheck::Clear {
            return Ok(PushStep::Blocked(check, None));
        }
    }
    match push_to_with(root, branch, remote, remote_branch, false) {
        Ok(()) => Ok(PushStep::Done),
        Err(e) if crate::failure::GitFailure::classify(&e.message) == crate::failure::GitFailure::PushRejected && fetch_branch(root, remote, remote_branch) => {
            match push_check(root, branch, &target) {
                PushCheck::Clear => Err(e),
                check => Ok(PushStep::Blocked(check, Some(e))),
            }
        }
        Err(e) => Err(e),
    }
}

/// Force push with a lease on exactly `expect`, the server's branch as
/// checked: refused when anything else is there by now.
pub fn force_push_over(root: &Path, branch: &str, remote: &str, remote_branch: &str, expect: &str) -> Result<(), GitError> {
    let spec = format!("refs/heads/{branch}:refs/heads/{remote_branch}");
    let lease = format!("--force-with-lease=refs/heads/{remote_branch}:{expect}");
    perform(root, &["push", "-u", &lease, "--end-of-options", remote, &spec])
}

/// Puts `commits` (oldest first) onto the checked-out branch, as git
/// cherry-pick does; stops at the first conflict.
pub fn take_over(root: &Path, commits: &[String]) -> Result<(), GitError> {
    let mut args = vec!["cherry-pick", "--end-of-options"];
    args.extend(commits.iter().map(String::as_str));
    perform(root, &args)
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
    fn what_a_push_sent_where() {
        let a = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(push_refspec(&a(&["push", "-u", "--force-with-lease", "--end-of-options", "origin", "refs/heads/a:refs/heads/feat/b"])), Some(("a".into(), "origin/feat/b".into())));
        // The sidebar's push of another branch.
        assert_eq!(push_refspec(&a(&["push", "origin", "refs/heads/x:refs/heads/y"])), Some(("x".into(), "origin/y".into())));
        assert_eq!(push_refspec(&a(&["push", "--force-with-lease"])), None);
        assert_eq!(push_refspec(&a(&["push"])), None);
    }

    /// A branch rebased onto a newer main: the server has only the old
    /// versions of its commits. The check fetches first, so a commit
    /// someone pushed meanwhile is never taken for an old version.
    #[test]
    fn a_push_after_a_rebase_is_checked_with_the_server() {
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
        let server = |r: &str| run::text(&bare, &["rev-parse", r]).trim().to_string();
        let here = |r: &str| run::text(&a, &["rev-parse", r]).trim().to_string();
        commit(&a, "x.txt", "1\n", "one");
        g(&a, &["push", "-q", "origin", "main"]);
        g(&a, &["switch", "-q", "-c", "feat"]);
        commit(&a, "f.txt", "f\n", "feat one");
        commit(&a, "f.txt", "f2\n", "feat two");
        // Only ahead: pushed as it is.
        assert!(matches!(push_checked(&a, "feat", "origin", "feat").unwrap(), PushStep::Done));
        let old_feat = server("refs/heads/feat");
        g(&a, &["switch", "-q", "main"]);
        commit(&a, "x.txt", "2\n", "main two");
        g(&a, &["push", "-q", "origin", "main"]);
        g(&a, &["switch", "-q", "feat"]);
        g(&a, &["rebase", "-q", "main"]);

        // Only the old versions there: not pushed, said so.
        match push_checked(&a, "feat", "origin", "feat").unwrap() {
            PushStep::Blocked(PushCheck::OnlyOlder { sha }, None) => assert_eq!(sha, old_feat),
            other => panic!("{other:?}"),
        }
        assert_eq!(server("refs/heads/feat"), old_feat);
        assert_eq!(push_check(&a, "main", "origin/main"), PushCheck::Clear);

        // Someone pushes a commit of their own, and this clone hasn't
        // fetched: the check fetches, so it is no old version.
        g(&b, &["fetch", "-q"]);
        g(&b, &["switch", "-q", "feat"]);
        commit(&b, "g.txt", "g\n", "their commit");
        g(&b, &["push", "-q", "origin", "feat"]);
        let theirs_sha = server("refs/heads/feat");
        match push_checked(&a, "feat", "origin", "feat").unwrap() {
            PushStep::Blocked(PushCheck::Theirs { sha, theirs, older }, None) => {
                assert_eq!(sha, theirs_sha);
                assert_eq!(older, 2);
                assert_eq!(theirs.len(), 1);
                assert_eq!((theirs[0].subject.as_str(), theirs[0].author.as_str(), theirs[0].merge, theirs[0].newer_of_ours), ("their commit", "T", false, false));
            }
            other => panic!("{other:?}"),
        }

        // Took over, the server has only old versions again; the force
        // push insists on the server's branch as checked.
        take_over(&a, &[theirs_sha.clone()]).unwrap();
        let PushCheck::OnlyOlder { sha } = push_check(&a, "feat", "origin/feat") else { panic!() };
        assert_eq!(sha, theirs_sha);
        let refused = force_push_over(&a, "feat", "origin", "feat", &old_feat).unwrap_err();
        assert_eq!(crate::failure::GitFailure::classify(&refused.message), crate::failure::GitFailure::StaleLease, "{}", refused.message);
        force_push_over(&a, "feat", "origin", "feat", &sha).unwrap();
        assert_eq!(server("refs/heads/feat"), here("feat"));

        // Someone amends "their commit" elsewhere (same author, time and
        // subject) and force-pushes it: theirs is the newer version.
        g(&b, &["fetch", "-q"]);
        g(&b, &["reset", "-q", "--hard", "origin/feat"]);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(b.join("g.txt"), "g2\n").unwrap();
        g(&b, &["commit", "-qa", "--amend", "--no-edit"]);
        g(&b, &["push", "-q", "--force", "origin", "feat"]);
        // (Up to date as last fetched, so git is asked and refuses.)
        match push_checked(&a, "feat", "origin", "feat").unwrap() {
            PushStep::Blocked(PushCheck::Theirs { theirs, older, .. }, Some(_)) => {
                assert_eq!(older, 0);
                assert!(theirs[0].newer_of_ours);
            }
            other => panic!("{other:?}"),
        }

        // Not rebased, just behind: git refuses ("fetch first"), and the
        // check says whose commit it is.
        g(&b, &["switch", "-q", "main"]);
        g(&b, &["pull", "-q"]);
        commit(&b, "y.txt", "y\n", "their main");
        g(&b, &["push", "-q", "origin", "main"]);
        g(&a, &["switch", "-q", "main"]);
        commit(&a, "z.txt", "z\n", "my main");
        match push_checked(&a, "main", "origin", "main").unwrap() {
            PushStep::Blocked(PushCheck::Theirs { theirs, older: 0, .. }, Some(e)) => {
                assert_eq!(crate::failure::GitFailure::classify(&e.message), crate::failure::GitFailure::PushRejected);
                assert_eq!(theirs[0].subject, "their main");
            }
            other => panic!("{other:?}"),
        }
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
