//! Merging a pull request on GitHub, and what is left to tidy up after it.
//! This app's own; the Mac app only opens the pull request's page.
//!
//! As in the rest of this module nothing here does networking: the builders
//! return requests and the parsers read what came back.

use std::path::{Path, PathBuf};

use serde_json::Map;

use super::api::{authorized, error_message, json_object, object, string, Request};
use super::pulls::api_url;
use crate::branch::LocalBranch;
use crate::git::Worktree;
use crate::i18n::{tr, trf};
use crate::remote_links::HostKind;
use crate::run::{self, GitError};
use crate::undo::UndoRecord;
use crate::worktree_removal::RemovalPlan;

/// How GitHub puts a pull request's commits onto its base.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

impl MergeMethod {
    pub const ALL: [MergeMethod; 3] = [MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase];

    /// GitHub's `merge_method`.
    pub fn key(self) -> &'static str {
        match self {
            MergeMethod::Merge => "merge",
            MergeMethod::Squash => "squash",
            MergeMethod::Rebase => "rebase",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            MergeMethod::Merge => tr("Merge commit"),
            MergeMethod::Squash => tr("Squash and merge"),
            MergeMethod::Rebase => tr("Rebase and merge"),
        }
    }

    pub fn explanation(self) -> &'static str {
        match self {
            MergeMethod::Merge => tr("All commits stay as they are, joined by a merge commit."),
            MergeMethod::Squash => tr("All commits become one new commit."),
            MergeMethod::Rebase => tr("The commits are added one by one, without a merge commit."),
        }
    }
}

/// What the repository allows (its settings on GitHub).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRules {
    pub methods: Vec<MergeMethod>,
    /// GitHub deletes the branch by itself once it is merged.
    pub deletes_branch: bool,
}

/// Whether GitHub would merge the pull request now (`mergeable_state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeState {
    Ready,
    /// Can be merged, but a check that isn't required failed or still runs.
    ChecksNotGreen,
    Conflicts,
    /// The base has newer commits and must be brought in first.
    Behind,
    /// A required review or check is missing.
    Blocked,
    Draft,
    /// GitHub is still working it out: ask again shortly.
    Checking,
    /// Merged already, here or by someone else.
    Merged,
    Closed,
}

impl MergeState {
    /// Blocked stays off here also for those who could override it: skipping
    /// a required review is a decision for GitHub's own page.
    pub fn can_merge(self) -> bool {
        matches!(self, MergeState::Ready | MergeState::ChecksNotGreen)
    }

    /// Why not, or what to know before merging.
    pub fn note(self) -> Option<&'static str> {
        Some(match self {
            MergeState::Ready => return None,
            MergeState::ChecksNotGreen => tr("Not all checks have passed."),
            MergeState::Conflicts => tr("It has conflicts with the base branch. Resolve them on the branch and push first."),
            MergeState::Behind => tr("The base branch has newer commits. Update the branch and push first."),
            MergeState::Blocked => tr("GitHub doesn't allow it yet: a required review or check is missing."),
            MergeState::Draft => tr("It is still a draft. Mark it as ready for review on GitHub first."),
            MergeState::Checking => tr("GitHub is checking whether it can be merged…"),
            MergeState::Merged => tr("It is merged already."),
            MergeState::Closed => tr("It was closed without merging."),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeStatus {
    pub state: MergeState,
    /// The commit GitHub looked at; exactly this one gets merged.
    pub head_sha: String,
}

/// GET the repository: which ways to merge it allows. None off GitHub.
pub fn merge_rules_request(kind: HostKind, host: &str, path: &str, token: &str) -> Option<Request> {
    (kind == HostKind::Github).then_some(())?;
    api_url(kind, host, path, "").map(|url| authorized(url, kind, token))
}

/// None when the answer isn't a repository. GitHub leaves the settings out
/// for accounts that can't push: then every way is offered, and GitHub says
/// what it refuses.
pub fn parse_merge_rules(data: &[u8]) -> Option<MergeRules> {
    let o = json_object(data)?;
    string(&o, "full_name")?;
    let flag = |key: &str| o.get(key).and_then(|v| v.as_bool());
    let allowed = |m: &MergeMethod| {
        let key = match m {
            MergeMethod::Merge => "allow_merge_commit",
            MergeMethod::Squash => "allow_squash_merge",
            MergeMethod::Rebase => "allow_rebase_merge",
        };
        flag(key).unwrap_or(true)
    };
    Some(MergeRules { methods: MergeMethod::ALL.into_iter().filter(allowed).collect(), deletes_branch: flag("delete_branch_on_merge").unwrap_or(false) })
}

/// GET one pull request: only this answer says whether it can be merged.
pub fn merge_status_request(kind: HostKind, host: &str, path: &str, token: &str, number: i64) -> Option<Request> {
    (kind == HostKind::Github).then_some(())?;
    api_url(kind, host, path, &format!("/pulls/{number}")).map(|url| authorized(url, kind, token))
}

pub fn parse_merge_status(data: &[u8]) -> Option<MergeStatus> {
    let o = json_object(data)?;
    let head_sha = object(&o, "head").and_then(|h| string(h, "sha")).filter(|s| !s.is_empty())?.to_string();
    let flag = |key: &str| o.get(key).and_then(|v| v.as_bool());
    let state = if flag("merged") == Some(true) {
        MergeState::Merged
    } else if string(&o, "state") == Some("closed") {
        MergeState::Closed
    } else if flag("draft") == Some(true) {
        MergeState::Draft
    } else {
        match (string(&o, "mergeable_state").unwrap_or("unknown"), flag("mergeable")) {
            ("dirty", _) | (_, Some(false)) => MergeState::Conflicts,
            ("blocked", _) => MergeState::Blocked,
            ("behind", _) => MergeState::Behind,
            ("draft", _) => MergeState::Draft,
            ("unstable", _) => MergeState::ChecksNotGreen,
            ("clean" | "has_hooks", _) => MergeState::Ready,
            _ => MergeState::Checking,
        }
    };
    Some(MergeStatus { state, head_sha })
}

/// PUT the merge. `sha`: the head it was asked for; GitHub refuses when the
/// branch got other commits since. The commit's text is GitHub's default,
/// which the repository's settings choose.
pub fn merge_pull_request(kind: HostKind, host: &str, path: &str, token: &str, number: i64, sha: &str, method: MergeMethod) -> Option<Request> {
    if kind != HostKind::Github || sha.is_empty() {
        return None;
    }
    let url = api_url(kind, host, path, &format!("/pulls/{number}/merge"))?;
    let mut body = Map::new();
    body.insert("sha".into(), sha.into());
    body.insert("merge_method".into(), method.key().into());
    let mut r = authorized(url, kind, token).post_json(body);
    r.method = "PUT";
    // Merging a big pull request takes GitHub a while.
    r.timeout_secs = 60;
    Some(r)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeResult {
    Merged,
    /// The branch has other commits than the ones asked for.
    HeadMoved,
    SignedOut,
    /// The account or its token may not merge here.
    NotAllowed(String),
    Failed(String),
}

/// Merged only when GitHub says so in as many words.
pub fn parse_merged(status: u16, data: &[u8]) -> MergeResult {
    let message = || error_message(data).unwrap_or_else(|| format!("HTTP {status}"));
    match status {
        200..=299 => match json_object(data).and_then(|o| o.get("merged").and_then(|v| v.as_bool())) {
            Some(true) => MergeResult::Merged,
            _ => MergeResult::Failed(message()),
        },
        401 => MergeResult::SignedOut,
        403 | 404 => MergeResult::NotAllowed(message()),
        409 => MergeResult::HeadMoved,
        _ => MergeResult::Failed(message()),
    }
}

// ---------------------------------------------------------------- tidying up

/// A merged pull request, as far as tidying up needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedPull {
    pub number: i64,
    pub branch: String,
    pub base: String,
    /// The commit that was merged.
    pub head_sha: String,
    pub remote: String,
    /// GitHub deletes the branch on the server itself.
    pub host_deletes: bool,
    /// Open pull requests that build on the branch (their numbers).
    pub based_on_it: Vec<i64>,
    /// The repository's default branch: never offered, whatever was merged.
    pub default_branch: String,
}

/// One thing that can go, whether it is ticked at first, and what to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    pub suggested: bool,
    pub note: Option<String>,
}

/// What a merged pull request leaves behind. None: not there, or can't go.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Leftovers {
    /// The branch on the server, and where it was.
    pub remote: Option<Leftover>,
    pub remote_tip: String,
    /// The linked worktree that has the branch checked out, and how it goes.
    pub worktree: Option<Leftover>,
    pub worktree_path: PathBuf,
    pub plan: RemovalPlan,
    /// The branch here, and where it was.
    pub local: Option<Leftover>,
    pub local_tip: String,
    /// The main worktree has the branch checked out and leaves it first.
    pub leaves: Option<PathBuf>,
    /// Why the local branch stays although it is there.
    pub local_stays: Option<String>,
}

impl Leftovers {
    pub fn is_empty(&self) -> bool {
        self.remote.is_none() && self.worktree.is_none() && self.local.is_none()
    }

    /// Looks at the repository after a fetch that pruned. Ticked is only what
    /// is certainly in the merge: commits that came later, uncommitted
    /// changes and branches others build on start unticked and say why.
    pub fn look(root: &Path, pull: &MergedPull, worktrees: &[Worktree]) -> Leftovers {
        let mut out = Leftovers::default();
        if pull.branch == pull.default_branch || pull.branch == pull.base {
            return out;
        }

        if !pull.host_deletes
            && let Some(at) = tip(root, &format!("refs/remotes/{}/{}", pull.remote, pull.branch))
        {
            let note = if at != pull.head_sha {
                Some(tr("It has commits that came after the merge.").to_string())
            } else if !pull.based_on_it.is_empty() {
                let list = pull.based_on_it.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ");
                Some(trf("%@ builds on it and could be closed.", &[&list]))
            } else {
                None
            };
            out.remote = Some(Leftover { suggested: note.is_none(), note });
            out.remote_tip = at;
        }

        let Some(local) = tip(root, &format!("refs/heads/{}", pull.branch)) else { return out };
        let mut note = match commits_not_in(root, &local, &pull.head_sha) {
            Some(0) => None,
            Some(1) => Some(tr("1 commit here isn't in the pull request.").to_string()),
            Some(n) => Some(trf("%lld commits here aren't in the pull request.", &[&n])),
            None => Some(tr("Couldn't tell whether all its commits were merged.").to_string()),
        };
        let mut suggested = note.is_none();

        if let Some(wt) = worktrees.iter().find(|w| w.holds(&pull.branch)) {
            if wt.in_progress.is_some() {
                out.local_stays = Some(tr("A rebase or merge is still going on there.").into());
                return out;
            }
            if wt.is_main {
                out.leaves = Some(wt.path.clone());
                // They would come along to the base branch: not by default.
                if note.is_none() && !run::text(&wt.path, &["status", "--porcelain"]).trim().is_empty() {
                    note = Some(trf("It is checked out with uncommitted changes. They would come along to %@.", &[&pull.base]));
                    suggested = false;
                }
            } else if wt.is_locked {
                out.local_stays = Some(trf("The worktree %@ is locked.", &[&wt.path.display()]));
                return out;
            } else {
                out.plan = RemovalPlan::look(&wt.path, wt.changes > 0);
                let lost = if out.plan.changes { Some(tr("It has uncommitted changes. They would be lost.").to_string()) } else { out.plan.submodule_commits_message() };
                // The branch can only go once its worktree has gone.
                suggested &= lost.is_none();
                out.worktree = Some(Leftover { suggested, note: lost });
                out.worktree_path = wt.path.clone();
            }
        }
        out.local = Some(Leftover { suggested, note });
        out.local_tip = local;
        out
    }
}

/// The commit a full ref is at.
fn tip(root: &Path, full_ref: &str) -> Option<String> {
    Some(run::text(root, &["rev-parse", "--verify", "--quiet", &format!("{full_ref}^{{commit}}")]).trim().to_string()).filter(|s| !s.is_empty())
}

/// How many commits of `tip` `merged` doesn't have. None when git can't say
/// (the merged commit isn't here).
fn commits_not_in(root: &Path, tip: &str, merged: &str) -> Option<usize> {
    let o = run::execute(root, &["rev-list", "--count", tip, &format!("^{merged}")], None);
    o.ok().then(|| o.text().trim().parse().ok()).flatten()
}

/// Brings the merge here: fetches and prunes. When GitHub deleted the branch
/// right away and its last commit was never fetched, that commit comes from
/// the pull request, so the local branch can be compared with it.
pub fn fetch_merged(root: &Path, remote: &str, number: i64, head_sha: &str) -> Result<(), GitError> {
    crate::log::run(root, &["fetch", "--prune", remote], None)?;
    if !run::execute(root, &["cat-file", "-e", &format!("{head_sha}^{{commit}}")], None).ok() {
        let _ = crate::log::run(root, &["fetch", remote, &format!("refs/pull/{number}/head")], None);
    }
    Ok(())
}

/// Deletes the local branch, but only while it still is at `at`: something
/// may have been committed on it since it was looked at.
pub fn delete_merged_local(root: &Path, name: &str, at: &str, info: &LocalBranch) -> Result<Option<UndoRecord>, GitError> {
    if tip(root, &format!("refs/heads/{name}")).as_deref() != Some(at) {
        return Err(GitError { args: vec!["branch".into(), "-D".into(), name.into()], message: trf("%@ has changed since it was merged, so it wasn't deleted.", &[&name]) });
    }
    crate::branch::delete_local(root, name, info)
}

/// Deletes the branch on the server, but only while it still is at `sha`:
/// someone may have pushed since it was looked at.
pub fn delete_merged_remote(root: &Path, remote: &str, branch: &str, sha: &str) -> Result<(), GitError> {
    let lease = format!("--force-with-lease=refs/heads/{branch}:{sha}");
    crate::log::run(root, &["push", &lease, remote, &format!(":refs/heads/{branch}")], None).map(|_| ())
}

/// The main worktree leaves the merged branch: over to `base`, which then
/// catches up with the server where that is only a step forward. When
/// another worktree has `base`, it stays on its commit without a branch.
pub fn leave_branch(main: &Path, remote: &str, base: &str, base_is_free: bool) -> Result<(), GitError> {
    if !base_is_free {
        return crate::log::run(main, &["switch", "--detach"], None).map(|_| ());
    }
    let here = run::execute(main, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{base}")], None).ok();
    let upstream = format!("{remote}/{base}");
    if here {
        crate::log::run(main, &["switch", "--end-of-options", base], None)?;
        // Own commits on the base, or changed files in the way: it just
        // stays where it is, the next pull sorts that out.
        let _ = run::execute(main, &["merge", "--ff-only", "--quiet", &format!("refs/remotes/{upstream}")], None);
        Ok(())
    } else {
        crate::log::run(main, &["switch", "--track", "-c", base, &upstream], None).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::{InProgress, RepoOperation};

    const GH: HostKind = HostKind::Github;

    #[test]
    fn asks_and_merges_on_github_only() {
        assert_eq!(merge_rules_request(GH, "github.com", "o/r", "t").unwrap().url, "https://api.github.com/repos/o/r");
        assert_eq!(merge_status_request(GH, "github.com", "o/r", "t", 12).unwrap().url, "https://api.github.com/repos/o/r/pulls/12");
        let r = merge_pull_request(GH, "git.acme.com", "o/r", "t", 12, "abc", MergeMethod::Squash).unwrap();
        assert_eq!((r.method, r.url.as_str()), ("PUT", "https://git.acme.com/api/v3/repos/o/r/pulls/12/merge"));
        assert_eq!(serde_json::from_slice::<serde_json::Value>(r.body.as_deref().unwrap()).unwrap(), serde_json::json!({"sha": "abc", "merge_method": "squash"}));
        // Never without saying which commit is meant.
        assert_eq!(merge_pull_request(GH, "github.com", "o/r", "t", 12, "", MergeMethod::Merge), None);
        for other in [HostKind::Gitlab, HostKind::Gitea] {
            assert_eq!(merge_pull_request(other, "x.org", "o/r", "t", 1, "abc", MergeMethod::Merge), None);
            assert!(merge_rules_request(other, "x.org", "o/r", "t").is_none() && merge_status_request(other, "x.org", "o/r", "t", 1).is_none());
        }
        assert_eq!(merge_pull_request(GH, "github.com", "../user", "t", 1, "abc", MergeMethod::Merge), None);
    }

    #[test]
    fn reads_what_the_repository_allows() {
        let r = parse_merge_rules(br#"{"full_name":"o/r","allow_merge_commit":false,"allow_squash_merge":true,"allow_rebase_merge":true,"delete_branch_on_merge":true}"#).unwrap();
        assert_eq!(r, MergeRules { methods: vec![MergeMethod::Squash, MergeMethod::Rebase], deletes_branch: true });
        // Without the settings: everything, and GitHub decides.
        assert_eq!(parse_merge_rules(br#"{"full_name":"o/r"}"#).unwrap(), MergeRules { methods: MergeMethod::ALL.to_vec(), deletes_branch: false });
        assert_eq!(parse_merge_rules(br#"{"message":"Not Found"}"#), None);
    }

    #[test]
    fn reads_whether_it_can_be_merged() {
        let state = |json: &str| parse_merge_status(json.as_bytes()).map(|s| s.state);
        let open = |mergeable: &str, st: &str| state(&format!(r#"{{"state":"open","merged":false,"draft":false,"mergeable":{mergeable},"mergeable_state":"{st}","head":{{"sha":"abc"}}}}"#)).unwrap();
        assert_eq!(open("true", "clean"), MergeState::Ready);
        assert_eq!(open("true", "has_hooks"), MergeState::Ready);
        assert_eq!(open("true", "unstable"), MergeState::ChecksNotGreen);
        assert_eq!(open("false", "dirty"), MergeState::Conflicts);
        assert_eq!(open("true", "blocked"), MergeState::Blocked);
        assert_eq!(open("true", "behind"), MergeState::Behind);
        assert_eq!(open("null", "unknown"), MergeState::Checking);
        // A state added later isn't taken for a yes.
        assert_eq!(open("true", "something_new"), MergeState::Checking);
        // As crljnlabs/git-cowork#55 answered once merged.
        assert_eq!(state(r#"{"state":"closed","merged":true,"draft":false,"mergeable":null,"mergeable_state":"unknown","head":{"sha":"f52529d"}}"#), Some(MergeState::Merged));
        assert_eq!(state(r#"{"state":"closed","merged":false,"head":{"sha":"a"}}"#), Some(MergeState::Closed));
        assert_eq!(state(r#"{"state":"open","draft":true,"mergeable":true,"mergeable_state":"clean","head":{"sha":"a"}}"#), Some(MergeState::Draft));
        assert_eq!(state(r#"{"message":"Not Found"}"#), None);
        let can: Vec<_> = [MergeState::Ready, MergeState::ChecksNotGreen, MergeState::Conflicts, MergeState::Behind, MergeState::Blocked, MergeState::Draft, MergeState::Checking, MergeState::Merged, MergeState::Closed]
            .into_iter()
            .filter(|s| s.can_merge())
            .collect();
        assert_eq!(can, [MergeState::Ready, MergeState::ChecksNotGreen]);
    }

    #[test]
    fn merged_only_when_github_says_so() {
        assert_eq!(parse_merged(200, br#"{"sha":"d","merged":true,"message":"Pull Request successfully merged"}"#), MergeResult::Merged);
        assert_eq!(parse_merged(200, br#"{"merged":false,"message":"Later"}"#), MergeResult::Failed("Later".into()));
        assert_eq!(parse_merged(200, b""), MergeResult::Failed("HTTP 200".into()));
        assert_eq!(parse_merged(405, br#"{"message":"Pull Request is not mergeable"}"#), MergeResult::Failed("Pull Request is not mergeable".into()));
        assert_eq!(parse_merged(409, br#"{"message":"Head branch was modified. Review and try the merge again."}"#), MergeResult::HeadMoved);
        assert_eq!(parse_merged(403, br#"{"message":"Resource not accessible by personal access token"}"#), MergeResult::NotAllowed("Resource not accessible by personal access token".into()));
        assert_eq!(parse_merged(401, b""), MergeResult::SignedOut);
    }

    // ------------------------------------------------------------ tidying up

    /// A throwaway repository `main` with a bare remote `origin.git`, and the
    /// branch `feat` pushed there and merged into main on the server.
    struct Fixture {
        dir: PathBuf,
        main: PathBuf,
        head: String,
    }

    fn g(dir: &Path, args: &[&str]) -> String {
        let config = ["-c", "commit.gpgsign=false", "-c", "user.name=T", "-c", "user.email=t@example.com"];
        let all: Vec<&str> = config.iter().copied().chain(args.iter().copied()).collect();
        let o = run::execute(dir, &all, None);
        assert!(o.ok(), "git {}: {}", args.join(" "), o.stderr);
        o.text().trim().to_string()
    }

    fn commit(dir: &Path, file: &str) {
        std::fs::write(dir.join(file), file).unwrap();
        g(dir, &["add", file]);
        g(dir, &["commit", "-qm", file]);
    }

    impl Fixture {
        fn new(name: &str) -> Fixture {
            let dir = std::env::temp_dir().join(format!("gc-merged-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let dir = dir.canonicalize().unwrap();
            let (main, server) = (dir.join("main"), dir.join("server"));
            g(&dir, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
            g(&dir, &["init", "-q", "-b", "main", "main"]);
            g(&main, &["remote", "add", "origin", dir.join("origin.git").to_str().unwrap()]);
            commit(&main, "one");
            g(&main, &["switch", "-qc", "feat"]);
            commit(&main, "two");
            let head = g(&main, &["rev-parse", "HEAD"]);
            g(&main, &["push", "-q", "-u", "origin", "main", "feat"]);
            g(&main, &["switch", "-q", "main"]);
            // GitHub's part: a squash, so `feat` isn't an ancestor of main.
            g(&dir, &["clone", "-q", "origin.git", "server"]);
            g(&server, &["merge", "-q", "--squash", "origin/feat"]);
            g(&server, &["commit", "-qm", "feat (#1)"]);
            g(&server, &["push", "-q", "origin", "main"]);
            Fixture { dir, main, head }
        }

        fn pull(&self) -> MergedPull {
            MergedPull {
                number: 1,
                branch: "feat".into(),
                base: "main".into(),
                head_sha: self.head.clone(),
                remote: "origin".into(),
                host_deletes: false,
                based_on_it: vec![],
                default_branch: "main".into(),
            }
        }

        fn worktrees(&self) -> Vec<Worktree> {
            crate::git::Repo::load(&self.main, 50).worktrees
        }

        fn look(&self, pull: &MergedPull) -> Leftovers {
            fetch_merged(&self.main, "origin", 1, &self.head).unwrap();
            Leftovers::look(&self.main, pull, &self.worktrees())
        }

        fn has(&self, r: &str) -> bool {
            tip(&self.main, r).is_some()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn ticked() -> Option<Leftover> {
        Some(Leftover { suggested: true, note: None })
    }

    fn unticked(l: &Option<Leftover>) -> bool {
        l.as_ref().is_some_and(|l| !l.suggested && l.note.is_some())
    }

    #[test]
    fn suggests_both_branches_after_a_squash() {
        let f = Fixture::new("squash");
        let l = f.look(&f.pull());
        assert_eq!((&l.remote, &l.local, &l.worktree, &l.leaves), (&ticked(), &ticked(), &None, &None));

        delete_merged_remote(&f.main, "origin", "feat", &l.remote_tip).unwrap();
        let info = crate::git::Repo::load(&f.main, 50).branches["feat"].clone();
        let undo = delete_merged_local(&f.main, "feat", &l.local_tip, &info).unwrap();
        assert!(undo.is_some());
        assert!(!f.has("refs/heads/feat") && !f.has("refs/remotes/origin/feat"));
        assert_eq!(g(&f.dir.join("origin.git"), &["branch", "--list", "feat"]), "");
        assert!(f.look(&f.pull()).is_empty());
    }

    #[test]
    fn later_commits_start_unticked_and_survive() {
        let f = Fixture::new("later");
        let before = f.look(&f.pull());
        // One more commit here, another one on the server.
        g(&f.main, &["switch", "-q", "feat"]);
        commit(&f.main, "three");
        g(&f.main, &["switch", "-q", "main"]);
        let server = f.dir.join("server");
        g(&server, &["switch", "-q", "feat"]);
        commit(&server, "four");
        g(&server, &["push", "-q", "origin", "feat"]);

        // Looked at before, deleted after: neither goes.
        let info = crate::git::Repo::load(&f.main, 50).branches["feat"].clone();
        assert!(delete_merged_local(&f.main, "feat", &before.local_tip, &info).is_err());
        assert!(delete_merged_remote(&f.main, "origin", "feat", &before.remote_tip).is_err());
        assert!(f.has("refs/heads/feat"));
        assert_ne!(g(&f.dir.join("origin.git"), &["branch", "--list", "feat"]), "");

        let l = f.look(&f.pull());
        assert!(unticked(&l.remote) && unticked(&l.local));
    }

    #[test]
    fn a_worktree_goes_with_its_branch() {
        let f = Fixture::new("worktree");
        let wt = f.dir.join("wt");
        g(&f.main, &["worktree", "add", "-q", wt.to_str().unwrap(), "feat"]);
        let l = f.look(&f.pull());
        assert_eq!((&l.worktree, &l.local, &l.worktree_path), (&ticked(), &ticked(), &wt));
        assert!(!l.plan.force);

        // Uncommitted work: the folder and its branch start unticked.
        std::fs::write(wt.join("draft"), "x").unwrap();
        let l = f.look(&f.pull());
        assert!(unticked(&l.worktree) && l.local.as_ref().is_some_and(|l| !l.suggested));
        assert_eq!(l.remote, ticked());

        g(&f.main, &["worktree", "lock", wt.to_str().unwrap()]);
        let l = f.look(&f.pull());
        assert!(l.worktree.is_none() && l.local.is_none() && l.local_stays.is_some());

        let mut busy = f.worktrees();
        for w in &mut busy {
            w.is_locked = false;
            w.in_progress = (!w.is_main).then(|| InProgress { operation: RepoOperation::Rebase, branch: Some("feat".into()), step: None });
        }
        let l = Leftovers::look(&f.main, &f.pull(), &busy);
        assert!(l.worktree.is_none() && l.local.is_none() && l.local_stays.is_some());
    }

    #[test]
    fn the_main_worktree_moves_on_to_the_base() {
        let f = Fixture::new("leave");
        g(&f.main, &["switch", "-q", "feat"]);
        let l = f.look(&f.pull());
        assert_eq!((&l.leaves, &l.local), (&Some(f.main.clone()), &ticked()));
        std::fs::write(f.main.join("draft"), "x").unwrap();
        assert!(unticked(&f.look(&f.pull()).local), "changes would move over to main");
        std::fs::remove_file(f.main.join("draft")).unwrap();

        leave_branch(&f.main, "origin", "main", true).unwrap();
        assert_eq!(g(&f.main, &["branch", "--show-current"]), "main");
        assert_eq!(g(&f.main, &["rev-parse", "main"]), g(&f.main, &["rev-parse", "origin/main"]), "caught up");

        // The base only exists on the server.
        g(&f.main, &["switch", "-q", "feat"]);
        g(&f.main, &["branch", "-q", "-D", "main"]);
        leave_branch(&f.main, "origin", "main", true).unwrap();
        assert_eq!(g(&f.main, &["rev-parse", "--abbrev-ref", "main@{upstream}"]), "origin/main");

        // Another worktree has the base.
        g(&f.main, &["switch", "-q", "feat"]);
        g(&f.main, &["worktree", "add", "-q", f.dir.join("base").to_str().unwrap(), "main"]);
        leave_branch(&f.main, "origin", "main", false).unwrap();
        assert_eq!(g(&f.main, &["branch", "--show-current"]), "");
        assert_eq!(g(&f.main, &["rev-parse", "HEAD"]), f.head);
    }

    #[test]
    fn a_branch_github_deleted_or_others_need() {
        let f = Fixture::new("host");
        let l = f.look(&MergedPull { based_on_it: vec![7, 9], ..f.pull() });
        assert!(unticked(&l.remote) && l.remote.unwrap().note.unwrap().contains("#7, #9"));
        assert!(f.look(&MergedPull { host_deletes: true, ..f.pull() }).remote.is_none());
        // Never the default branch or the base itself.
        assert!(f.look(&MergedPull { default_branch: "feat".into(), ..f.pull() }).is_empty());
        assert!(f.look(&MergedPull { base: "feat".into(), ..f.pull() }).is_empty());
        // The merged commit isn't known here: nothing is claimed.
        let l = Leftovers::look(&f.main, &MergedPull { head_sha: "1".repeat(40), ..f.pull() }, &f.worktrees());
        assert!(unticked(&l.local) && unticked(&l.remote));

        g(&f.dir.join("origin.git"), &["branch", "-q", "-D", "feat"]);
        let l = f.look(&f.pull());
        assert_eq!((l.remote, l.local), (None, ticked()));
    }
}
