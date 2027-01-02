//! Clean Up Branches (this app's own): finds branches that are merged, here
//! and on the server, and deletes the picked ones with their worktrees. Left
//! alone, old local ones get pushed again.
//!
//! The rules, as the user set them:
//! - Merged means: in a long-lived branch (main, develop, one marked as
//!   such), also after a squash or a rebase, or merged into any other branch.
//! - A branch without a commit of its own was just made: not listed.
//! - Ticked at first, except release branches and those that others were
//!   merged into: someone may still want them.
//! - Not merged, but deleted on the server: apart from the others, unticked.
//! - Never: long-lived ones, what is checked out here, a worktree with
//!   something to lose, open pull requests.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::branch::{self, LocalBranch};
use crate::i18n::trf;
use crate::run::{self, GitError};
use crate::undo::UndoRecord;
use crate::worktree_removal::RemovalPlan;

/// Never offered, and shown first in the sidebar, in this order.
const LONG_LIVED: [&str; 8] = ["main", "master", "trunk", "develop", "development", "dev", "staging", "production"];

/// Where a repository keeps the ones the user marked, one value each.
const MARKED: &str = "cowork.mainBranch";

/// The place of a long-lived branch among them. None for all others.
pub fn long_lived(name: &str) -> Option<usize> {
    LONG_LIVED.iter().position(|n| *n == name)
}

/// The same, with the ones `marked` by the user after the known names.
pub fn main_position(name: &str, marked: &[String]) -> Option<usize> {
    long_lived(name).or_else(|| marked.iter().position(|m| m == name).map(|i| LONG_LIVED.len() + i))
}

/// The branches marked as main branches in this repository.
pub fn marked(root: &Path) -> Vec<String> {
    run::text(root, &["config", "--local", "--get-all", MARKED]).lines().filter(|l| !l.is_empty()).map(str::to_string).collect()
}

/// Marks a branch as a main branch, or takes that back.
pub fn mark(root: &Path, name: &str, main: bool) -> Result<(), GitError> {
    if main {
        return if marked(root).iter().any(|m| m == name) { Ok(()) } else { crate::log::run(root, &["config", "--local", "--add", MARKED, name], None).map(|_| ()) };
    }
    let pattern = format!("^{}$", name.chars().map(|c| if c.is_alphanumeric() || "/_-".contains(c) { c.to_string() } else { format!("[{c}]") }).collect::<String>());
    crate::log::run(root, &["config", "--local", "--unset-all", MARKED, &pattern], None).map(|_| ())
}

/// release/1.0 and the like: kept by many teams after they are merged.
fn is_release(name: &str) -> bool {
    name == "release" || ["release/", "releases/", "release-"].iter().any(|p| name.starts_with(p))
}

/// A branch that can go, by its name here and on the remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub name: String,
    /// The commit it is at here, when it can go here.
    pub local: Option<String>,
    /// The commit it is at on the server as last fetched, when it can go there.
    pub remote: Option<String>,
    /// The branch that has all of it. None: nobody has, but it was deleted
    /// on the server, and `own` commits are only here.
    pub into: Option<String>,
    pub own: usize,
    /// The linked worktree that has it checked out. Nothing in it gets
    /// lost, and it goes with the branch.
    pub worktree: Option<PathBuf>,
    /// Ticked at first.
    pub pick: bool,
}

struct Target {
    shown: String,
    sha: String,
    tree: String,
    on_remote: bool,
}

/// A branch's commit here (and whether its upstream is gone) and on the server.
type Sides<'a> = (Option<(&'a str, bool)>, Option<&'a str>);

fn line(root: &Path, args: &[&str]) -> String {
    run::text(root, args).trim().to_string()
}

/// Merging `tip` into `target` leaves it as it is. Not logged: one per
/// branch would push everything else out of the command log.
fn adds_nothing(root: &Path, tip: &str, target: &Target) -> bool {
    let o = run::execute_unlogged(root, &["merge-tree", "--write-tree", "--no-messages", &target.sha, tip], None, &[]);
    o.ok() && o.text().trim() == target.tree
}

/// What to know about a repository to say which of its branches are merged.
pub struct Names<'a> {
    pub remote: Option<&'a str>,
    /// The base branch's name.
    pub default: &'a str,
    /// Branches of open pull requests: they stay.
    pub asked: &'a HashSet<String>,
    /// What those go into: long-lived as well, for now.
    pub bases: &'a HashSet<String>,
}

/// Says where a commit was merged. Asks git once per question.
struct Finder<'a> {
    root: &'a Path,
    targets: Vec<Target>,
    /// For each target: the branches' commits that are in it as they are.
    merged: Vec<HashSet<String>>,
    /// For each target: its own line of commits, without what was merged in.
    lines: Vec<OnceCell<HashSet<String>>>,
    /// Merges outside the targets, by the commit they brought in.
    merges: OnceCell<HashMap<String, Vec<String>>>,
    /// refs/heads, and refs/remotes/<remote>/.
    places: Vec<String>,
    known: RefCell<HashMap<(String, bool), Option<String>>>,
}

impl<'a> Finder<'a> {
    fn new(root: &'a Path, mut targets: Vec<Target>, default: &str, places: Vec<String>) -> Self {
        // A target at the same commit as one on the server answers the same.
        let server: HashSet<String> = targets.iter().filter(|t| t.on_remote).map(|t| t.sha.clone()).collect();
        targets.retain(|t| t.on_remote || !server.contains(&t.sha));
        // The default branch first: it is the one to name.
        targets.sort_by_key(|t| (t.shown != default && !t.shown.ends_with(&format!("/{default}")), !t.on_remote));
        // One question per target for the plain merges; the rest one by one.
        let merged = targets
            .iter()
            .map(|t| run::text(root, &["for-each-ref", "--format=%(objectname)", "--merged", &t.sha, "refs/heads", "refs/remotes"]).lines().map(str::to_string).collect())
            .collect();
        let lines = targets.iter().map(|_| OnceCell::new()).collect();
        Finder { root, targets, merged, lines, merges: OnceCell::new(), places, known: RefCell::default() }
    }

    fn line_of(&self, i: usize) -> &HashSet<String> {
        self.lines[i].get_or_init(|| run::text(self.root, &["rev-list", "--first-parent", &self.targets[i].sha]).lines().map(str::to_string).collect())
    }

    /// The branch that has all of `sha`, which is where `name` is. What is
    /// deleted on the server has to be in a branch of the server.
    fn holder(&self, name: &str, sha: &str, server: bool) -> Option<String> {
        let key = (sha.to_string(), server);
        if let Some(k) = self.known.borrow().get(&key) {
            return k.clone();
        }
        let may = || self.targets.iter().enumerate().filter(|(_, t)| !server || t.on_remote);
        let found = may()
            .find(|(i, _)| self.merged[*i].contains(sha))
            .or_else(|| may().find(|(_, t)| adds_nothing(self.root, sha, t)))
            .map(|(_, t)| t.shown.clone())
            .or_else(|| self.any_holder(name, sha, server));
        self.known.borrow_mut().insert(key, found.clone());
        found
    }

    /// Merged into a branch that isn't long-lived. Only a real merge counts:
    /// a branch that was merely started from this one has its commits too.
    fn any_holder(&self, name: &str, sha: &str, server: bool) -> Option<String> {
        let outside = |args: &[&str]| {
            let mut all = args.to_vec();
            all.push("--not");
            all.extend(self.targets.iter().map(|t| t.sha.as_str()));
            run::text(self.root, &all)
        };
        let merges = self.merges.get_or_init(|| {
            let globs: Vec<String> = self.places.iter().map(|p| format!("--glob={}", p.trim_end_matches('/'))).collect();
            let mut args = vec!["rev-list", "--merges", "--parents"];
            args.extend(globs.iter().map(String::as_str));
            let mut by: HashMap<String, Vec<String>> = HashMap::new();
            for l in outside(&args).lines() {
                let mut c = l.split(' ');
                let Some(merge) = c.next() else { continue };
                for brought in c.skip(1) {
                    by.entry(brought.to_string()).or_default().push(merge.to_string());
                }
            }
            by
        });
        for merge in merges.get(sha)? {
            let contains = format!("--contains={merge}");
            let mut args = vec!["for-each-ref", "--format=%(refname)%1f%(objectname)%1f%(symref)", &contains];
            args.extend(self.places.iter().skip(server as usize).map(String::as_str));
            let mut nearest: Option<(usize, String)> = None;
            for l in run::text(self.root, &args).lines() {
                let f: Vec<&str> = l.split('\u{1f}').collect();
                let [full, at, ""] = f[..] else { continue };
                let (short, same) = match full.strip_prefix("refs/heads/") {
                    Some(n) => (n, n == name),
                    None => (full.trim_start_matches("refs/remotes/"), full.ends_with(&format!("/{name}"))),
                };
                if same {
                    continue;
                }
                // On its own line, and the one with the fewest commits
                // since: others may have started from it later.
                if let Some(since) = outside(&["rev-list", "--first-parent", at]).lines().position(|c| c == merge)
                    && nearest.as_ref().is_none_or(|(n, _)| since < *n)
                {
                    nearest = Some((since, short.to_string()));
                }
            }
            if let Some((_, short)) = nearest {
                return Some(short);
            }
        }
        None
    }

    /// `sha` is a commit made on a long-lived branch itself, and neither ref
    /// of `name` ever had another: a branch nobody worked on yet.
    fn just_made(&self, name: &str, sha: &str) -> bool {
        let on_line = |i: usize| self.merged[i].contains(sha) && self.line_of(i).contains(sha);
        if !(0..self.targets.len()).any(on_line) {
            return false;
        }
        let worked = self.places.iter().any(|p| {
            let here = p == "refs/heads";
            let full = format!("{}/{name}", p.trim_end_matches('/'));
            let log = run::text(self.root, &["reflog", "show", "--format=%H%x1f%gs", &full, "--"]);
            if !here {
                return log.lines().filter_map(|l| l.split('\u{1f}').next()).collect::<HashSet<_>>().len() > 1;
            }
            log.lines().filter_map(|l| l.split_once('\u{1f}')).any(|(_, what)| {
                ["commit", "cherry-pick", "rebase", "am", "revert"].iter().any(|w| what.starts_with(w)) || (what.starts_with("merge") && !what.ends_with("Fast-forward"))
            })
        });
        !worked
    }

    /// Other branches were merged into it: it may be a main branch under a
    /// name of its own.
    fn is_shared(&self, sha: &str) -> bool {
        let Some(i) = (0..self.targets.len()).find(|i| self.merged[*i].contains(sha)) else { return false };
        let own = self.line_of(i);
        run::text(self.root, &["rev-list", "--first-parent", "--merges", "--parents", "--max-count=200", sha])
            .lines()
            .map(|l| l.split(' ').collect::<Vec<_>>())
            .filter(|c| !own.contains(c[0]))
            .any(|c| c.iter().skip(2).any(|brought| !own.contains(*brought)))
    }

    /// Commits of `sha` that no long-lived branch has.
    fn own(&self, sha: &str) -> usize {
        let mut args = vec!["rev-list", "--count", sha, "--not"];
        args.extend(self.targets.iter().map(|t| t.sha.as_str()));
        line(self.root, &args).parse().unwrap_or(1)
    }
}

/// The linked worktrees that may go: all but the main one, the one at `root`
/// and locked ones.
fn removable(root: &Path) -> HashSet<String> {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let here = real(root);
    let listed = run::text(root, &["worktree", "list", "--porcelain"]);
    listed
        .split("\n\n")
        .skip(1)
        .filter(|w| !w.lines().any(|l| l == "locked" || l.starts_with("locked ")))
        .filter_map(|w| w.lines().find_map(|l| l.strip_prefix("worktree ")))
        .filter(|p| real(Path::new(p)) != here)
        .map(str::to_string)
        .collect()
}

/// The branches and where they are, read once.
struct Listed {
    text: String,
    prefix: Option<String>,
    marked: Vec<String>,
}

impl Listed {
    fn read(root: &Path, names: &Names) -> Self {
        let prefix = names.remote.map(|r| format!("refs/remotes/{r}/"));
        let mut args = vec!["for-each-ref", "--format=%(refname)%1f%(objectname)%1f%(upstream:track)%1f%(worktreepath)%1f%(symref)", "refs/heads"];
        args.extend(prefix.as_deref());
        Listed { text: run::text(root, &args), prefix, marked: marked(root) }
    }

    fn stays(&self, name: &str, names: &Names) -> bool {
        name == names.default || long_lived(name).is_some() || self.marked.iter().any(|m| m == name) || names.bases.contains(name)
    }

    fn places(&self) -> Vec<String> {
        std::iter::once("refs/heads".to_string()).chain(self.prefix.clone()).collect()
    }

    /// (name, on the server, commit, upstream, worktree) of every branch.
    fn rows(&self) -> impl Iterator<Item = (&str, bool, &str, &str, &str)> {
        self.text.lines().filter_map(|l| {
            let f: Vec<&str> = l.split('\u{1f}').collect();
            // origin/HEAD has a symref.
            let [full, sha, track, worktree, ""] = f[..] else { return None };
            match (full.strip_prefix("refs/heads/"), self.prefix.as_deref().and_then(|p| full.strip_prefix(p))) {
                (Some(n), _) => Some((n, false, sha, track, worktree)),
                (_, Some(n)) => Some((n, true, sha, track, worktree)),
                _ => None,
            }
        })
    }

    fn targets(&self, root: &Path, names: &Names) -> Vec<Target> {
        self.rows()
            .filter(|(name, ..)| self.stays(name, names))
            .map(|(name, on_remote, sha, ..)| Target {
                shown: if on_remote { format!("{}/{name}", names.remote.unwrap_or_default()) } else { name.to_string() },
                sha: sha.into(),
                tree: line(root, &["rev-parse", &format!("{sha}^{{tree}}")]),
                on_remote,
            })
            .collect()
    }
}

/// The branches that can go, by name: the merged ones, and those the server
/// deleted without anyone having their commits.
pub fn look(root: &Path, names: &Names) -> Vec<Done> {
    let listed = Listed::read(root, names);
    let finder = Finder::new(root, listed.targets(root, names), names.default, listed.places());
    let mut found: BTreeMap<&str, Sides> = BTreeMap::new();
    let mut checked_out: HashMap<&str, &str> = HashMap::new();
    for (name, on_remote, sha, track, worktree) in listed.rows().filter(|(name, ..)| !listed.stays(name, names)) {
        if !worktree.is_empty() {
            checked_out.insert(name, worktree);
        }
        let entry = found.entry(name).or_default();
        if on_remote { entry.1 = Some(sha) } else { entry.0 = Some((sha, track.contains("gone"))) }
    }
    let removable = if checked_out.is_empty() { HashSet::new() } else { removable(root) };

    let mut out = vec![];
    for (name, (here, there)) in found {
        let worktree = checked_out.get(name).copied();
        if names.asked.contains(name) || worktree.is_some_and(|w| !removable.contains(w)) {
            continue;
        }
        let local = here.and_then(|(sha, _)| finder.holder(name, sha, false).map(|i| (sha, i)));
        // Work goes on here: the server's copy is wanted.
        let busy = here.is_some() && local.is_none();
        let server = there.filter(|_| !busy).and_then(|sha| finder.holder(name, sha, true).map(|i| (sha, i)));
        let Some((sha, into)) = local.clone().or(server.clone()) else {
            if let Some((sha, true)) = here.filter(|_| worktree.is_none()) {
                out.push(Done { name: name.into(), local: Some(sha.into()), remote: None, into: None, own: finder.own(sha), worktree: None, pick: false });
            }
            continue;
        };
        if finder.just_made(name, sha) || worktree.is_some_and(|w| !RemovalPlan::look(Path::new(w), false).loses_nothing()) {
            continue;
        }
        out.push(Done {
            name: name.into(),
            pick: !is_release(name) && !finder.is_shared(sha),
            local: local.map(|l| l.0.to_string()),
            remote: server.map(|s| s.0.to_string()),
            into: Some(into),
            own: 0,
            worktree: worktree.map(PathBuf::from),
        });
    }
    out
}

/// One branch, for the question before it is deleted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standing {
    /// The commit it is at here.
    pub local: Option<String>,
    /// The commit its copy on the server is at, as last fetched.
    pub remote: Option<String>,
    /// The branch that has all of it, here and there.
    pub into: Option<String>,
    /// Commits no long-lived branch has.
    pub own: usize,
}

/// Where `name` is and whether it is merged. `there`: what its copy is
/// called on the server. A long-lived branch is never offered there.
pub fn standing(root: &Path, names: &Names, name: &str, there: &str) -> Standing {
    let listed = Listed::read(root, names);
    let at = |n: &str, on_remote: bool| listed.rows().find(|r| r.0 == n && r.1 == on_remote).map(|r| r.2.to_string());
    let local = at(name, false);
    let remote = Some(there).filter(|n| !listed.stays(n, names)).and_then(|n| at(n, true));
    let finder = Finder::new(root, listed.targets(root, names).into_iter().filter(|t| t.shown != name).collect(), names.default, listed.places());
    let here = local.as_ref().map(|sha| finder.holder(name, sha, false));
    let server = remote.as_ref().map(|sha| finder.holder(there, sha, true));
    // Both, when there are both.
    let into = match (here, server) {
        (Some(a), Some(b)) => b.and(a),
        (a, b) => a.or(b).flatten(),
    };
    let own = local.as_ref().or(remote.as_ref()).map_or(0, |sha| finder.own(sha));
    Standing { local, remote, into, own }
}

/// Deletes `picked` here and, with `server`, on that remote; each only while
/// it is still at the commit that was looked at, and a worktree only while
/// nothing in it gets lost. Goes on after a failure. The undo is for a
/// single local branch; git's output in the command log has the commit of
/// every one.
pub fn delete(root: &Path, picked: &[Done], here: bool, server: Option<&str>) -> (Option<UndoRecord>, Option<GitError>) {
    let infos: HashMap<String, LocalBranch> = branch::local_branches(root);
    let mut failed: Vec<GitError> = vec![];
    let mut undo = vec![];
    // The server's copy of a branch whose worktree stayed stays as well.
    let mut stayed: HashSet<&str> = HashSet::new();
    for d in picked.iter().filter(|_| here) {
        let Some(sha) = &d.local else { continue };
        let Some(info) = infos.get(&d.name) else { continue };
        if let Some(tree) = &d.worktree {
            let plan = RemovalPlan::look(tree, false);
            let gone = if plan.loses_nothing() {
                branch::remove_worktree(root, tree, plan.force)
            } else {
                Err(GitError { args: vec!["worktree".into(), "remove".into(), tree.display().to_string()], message: trf("The worktree %@ has changes now, so it and its branch stay.", &[&tree.display()]) })
            };
            if let Err(e) = gone {
                failed.push(e);
                stayed.insert(&d.name);
                continue;
            }
        }
        match crate::host::merge::delete_merged_local(root, &d.name, sha, info) {
            Ok(u) => undo.push(u),
            Err(e) => failed.push(e),
        }
    }
    let there: Vec<(&str, &str)> = picked.iter().filter(|d| !stayed.contains(d.name.as_str())).filter_map(|d| Some((d.name.as_str(), d.remote.as_deref()?))).collect();
    if let Some(remote) = server.filter(|_| !there.is_empty()) {
        let mut args = vec!["push".to_string()];
        args.extend(there.iter().map(|(n, sha)| format!("--force-with-lease=refs/heads/{n}:{sha}")));
        args.push(remote.into());
        args.extend(there.iter().map(|(n, _)| format!(":refs/heads/{n}")));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        if let Err(e) = crate::log::run(root, &args, None) {
            failed.push(e);
        }
    }
    let undo = if undo.len() == 1 { undo.pop().flatten() } else { None };
    let message = failed.iter().map(|e| e.message.trim()).collect::<Vec<_>>().join("\n");
    (undo, failed.pop().map(|e| GitError { message, ..e }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Repos(PathBuf);

    impl Drop for Repos {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Repos {
        /// A server and a clone of it with main and develop.
        fn new(name: &str) -> Repos {
            let dir = std::env::temp_dir().join(format!("git-cowork-cleanup-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("work")).unwrap();
            let r = Repos(dir);
            run::execute(&r.0, &["init", "-q", "--bare", "-b", "main", "server.git"], None);
            r.git(&["init", "-q", "-b", "main"]);
            for (k, v) in [("user.name", "T"), ("user.email", "t@example.com"), ("commit.gpgsign", "false"), ("core.hooksPath", "/dev/null")] {
                r.git(&["config", k, v]);
            }
            r.git(&["remote", "add", "origin", "../server.git"]);
            r.commit("base");
            r.git(&["branch", "develop"]);
            r.git(&["push", "-q", "-u", "origin", "main", "develop"]);
            r
        }
        fn work(&self) -> PathBuf {
            self.0.join("work")
        }
        fn git(&self, args: &[&str]) -> String {
            let o = run::execute(&self.work(), args, None);
            assert!(o.ok(), "{args:?}: {}", o.stderr);
            o.text().trim().to_string()
        }
        fn commit(&self, file: &str) {
            std::fs::write(self.work().join(file.replace('/', "-")), file).unwrap();
            self.git(&["add", "."]);
            self.git(&["commit", "-q", "-m", file]);
        }
        /// A pushed branch off main with two commits.
        fn feature(&self, name: &str) {
            self.git(&["switch", "-q", "-c", name, "main"]);
            self.commit(&format!("{name}-1"));
            self.commit(&format!("{name}-2"));
            self.git(&["push", "-q", "-u", "origin", name]);
        }
        fn all(&self, asked: &[&str]) -> Vec<Done> {
            let asked = asked.iter().map(|s| s.to_string()).collect();
            look(&self.work(), &Names { remote: Some("origin"), default: "main", asked: &asked, bases: &HashSet::new() })
        }
        fn look(&self, asked: &[&str]) -> Vec<(String, bool, bool, Option<String>, usize)> {
            self.all(asked).into_iter().map(|d| (d.name, d.local.is_some(), d.remote.is_some(), d.into, d.own)).collect()
        }
        fn one(&self, name: &str) -> Option<Done> {
            self.all(&[]).into_iter().find(|d| d.name == name)
        }
        fn standing(&self, name: &str) -> Standing {
            standing(&self.work(), &Names { remote: Some("origin"), default: "main", asked: &HashSet::new(), bases: &HashSet::new() }, name, name)
        }
    }

    #[test]
    fn finds_what_is_merged_squashed_or_gone() {
        let r = Repos::new("find");
        for b in ["merged", "squashed", "open", "asked", "gone"] {
            r.feature(b);
        }
        r.git(&["switch", "-q", "develop"]);
        r.git(&["merge", "-q", "--no-ff", "-m", "m", "merged"]);
        r.git(&["merge", "-q", "--no-ff", "-m", "m", "asked"]);
        r.git(&["switch", "-q", "main"]);
        r.git(&["merge", "-q", "--squash", "squashed"]);
        r.git(&["commit", "-q", "-m", "squashed"]);
        r.git(&["push", "-q", "origin", "main", "develop"]);
        r.git(&["push", "-q", "origin", ":gone"]);
        let into = |s: &str| Some(s.to_string());
        assert_eq!(
            r.look(&["asked"]),
            [
                ("gone".to_string(), true, false, None, 2),
                ("merged".to_string(), true, true, into("origin/develop"), 0),
                ("squashed".to_string(), true, true, into("origin/main"), 0),
            ]
        );
        // Checked out: neither it nor its copy on the server.
        r.git(&["switch", "-q", "merged"]);
        assert!(!r.look(&[]).iter().any(|d| d.0 == "merged"));
        // New work here: the server's copy stays as well.
        r.commit("more");
        r.git(&["switch", "-q", "main"]);
        assert!(!r.look(&[]).iter().any(|d| d.0 == "merged"));
    }

    /// Merged only here: what is on the server may be the only copy there.
    #[test]
    fn the_servers_branch_waits_until_the_merge_is_pushed() {
        let r = Repos::new("unpushed");
        r.feature("f");
        r.git(&["switch", "-q", "main"]);
        r.git(&["merge", "-q", "--no-ff", "-m", "m", "f"]);
        assert_eq!(r.look(&[]), [("f".to_string(), true, false, Some("main".to_string()), 0)]);
    }

    #[test]
    fn reverted_work_is_not_done() {
        let r = Repos::new("reverted");
        r.feature("f");
        r.git(&["switch", "-q", "main"]);
        r.git(&["merge", "-q", "--squash", "f"]);
        r.git(&["commit", "-q", "-m", "squashed"]);
        r.git(&["revert", "--no-edit", "HEAD"]);
        assert_eq!(r.look(&[]), []);
    }

    #[test]
    fn deletes_only_what_was_looked_at() {
        let r = Repos::new("delete");
        for b in ["a", "b", "moved"] {
            r.feature(b);
        }
        r.git(&["switch", "-q", "main"]);
        for b in ["a", "b", "moved"] {
            r.git(&["merge", "-q", "--no-ff", "-m", "m", b]);
        }
        r.git(&["push", "-q", "origin", "main"]);
        let all = r.all(&[]);
        assert_eq!(all.len(), 3);
        // Someone goes on with one, here and on the server.
        r.git(&["switch", "-q", "moved"]);
        r.commit("later");
        r.git(&["push", "-q", "origin", "moved"]);
        r.git(&["switch", "-q", "main"]);
        // Only here first.
        let (undo, failed) = delete(&r.work(), &all[..1], true, None);
        assert!(undo.is_some() && failed.is_none());
        assert_eq!(r.git(&["ls-remote", "--heads", "origin", "a"]).lines().count(), 1);
        let (undo, failed) = delete(&r.work(), &all, true, Some("origin"));
        assert!(undo.is_none() || failed.is_some());
        assert!(failed.unwrap().message.contains("moved"));
        assert_eq!(r.git(&["for-each-ref", "--format=%(refname:short)", "refs/heads"]), "develop\nmain\nmoved");
        let server = r.git(&["ls-remote", "--heads", "origin"]);
        let left: Vec<&str> = server.lines().filter_map(|l| l.rsplit('/').next()).collect();
        assert_eq!(left, ["develop", "main", "moved"]);
    }

    /// Started and not worked on yet: nothing to clean up, although main
    /// has all of it. Worked on and merged without a merge commit: done.
    #[test]
    fn a_branch_without_commits_of_its_own_is_not_listed() {
        let r = Repos::new("new");
        r.git(&["branch", "fresh"]);
        r.git(&["push", "-q", "-u", "origin", "fresh"]);
        r.feature("forward");
        r.git(&["switch", "-q", "main"]);
        r.git(&["merge", "-q", "--ff-only", "forward"]);
        r.git(&["push", "-q", "origin", "main"]);
        assert_eq!(r.look(&[]), [("forward".to_string(), true, true, Some("origin/main".to_string()), 0)]);
        // main has moved on since: still without a commit of its own.
        r.commit("later");
        assert!(r.one("fresh").is_none());
    }

    #[test]
    fn merged_into_any_other_branch_counts_but_starting_from_it_does_not() {
        let r = Repos::new("between");
        r.feature("part");
        r.feature("base");
        r.git(&["switch", "-q", "-c", "stacked", "base"]);
        r.commit("on-top");
        r.git(&["switch", "-q", "-c", "big", "main"]);
        r.commit("big-1");
        r.git(&["merge", "-q", "--no-ff", "-m", "m", "part"]);
        // One that started from big later doesn't get named.
        r.git(&["switch", "-q", "-c", "a-later", "big"]);
        r.commit("later");
        r.git(&["switch", "-q", "main"]);
        // Only here so far: the server's copy waits.
        assert_eq!(r.look(&[]), [("part".to_string(), true, false, Some("big".to_string()), 0)]);
        r.git(&["push", "-q", "origin", "big"]);
        assert_eq!(r.look(&[]), [("part".to_string(), true, true, Some("big".to_string()), 0)]);
        assert!(r.one("part").unwrap().pick);
    }

    /// A main branch under a name of its own: marked it stays and counts as
    /// one; unmarked it is at least not ticked. Releases aren't either.
    #[test]
    fn main_branches_by_another_name() {
        let r = Repos::new("marked");
        r.git(&["switch", "-q", "-c", "entwicklung", "main"]);
        r.feature("f");
        r.feature("release/1.0");
        r.git(&["switch", "-q", "entwicklung"]);
        r.git(&["merge", "-q", "--no-ff", "-m", "m", "f"]);
        r.git(&["switch", "-q", "main"]);
        r.git(&["merge", "-q", "--no-ff", "-m", "m", "entwicklung"]);
        r.git(&["merge", "-q", "--no-ff", "-m", "m", "release/1.0"]);
        let picks: Vec<(String, bool)> = r.all(&[]).into_iter().map(|d| (d.name, d.pick)).collect();
        assert_eq!(picks, [("entwicklung".to_string(), false), ("f".to_string(), true), ("release/1.0".to_string(), false)]);
        mark(&r.work(), "entwicklung", true).unwrap();
        mark(&r.work(), "entwicklung", true).unwrap();
        mark(&r.work(), "a.b+c", true).unwrap();
        assert_eq!(marked(&r.work()), ["entwicklung", "a.b+c"]);
        assert!(r.one("entwicklung").is_none() && r.one("f").is_some());
        mark(&r.work(), "a.b+c", false).unwrap();
        mark(&r.work(), "entwicklung", false).unwrap();
        assert!(marked(&r.work()).is_empty() && r.one("entwicklung").is_some());
    }

    /// Main merged into the branch on the way: nothing unusual.
    #[test]
    fn catching_up_with_main_does_not_untick() {
        let r = Repos::new("caught-up");
        r.feature("f");
        r.git(&["switch", "-q", "main"]);
        r.commit("meanwhile");
        r.git(&["switch", "-q", "f"]);
        r.git(&["merge", "-q", "--no-ff", "-m", "main into f", "main"]);
        r.git(&["switch", "-q", "main"]);
        r.git(&["merge", "-q", "--no-ff", "-m", "m", "f"]);
        assert!(r.one("f").unwrap().pick);
    }

    #[test]
    fn a_worktree_goes_with_its_branch_while_nothing_is_lost() {
        let r = Repos::new("worktree");
        r.feature("f");
        r.feature("g");
        r.git(&["switch", "-q", "main"]);
        let (wt, other) = (r.0.join("wt"), r.0.join("other"));
        r.git(&["worktree", "add", "-q", wt.to_str().unwrap(), "f"]);
        r.git(&["worktree", "add", "-q", "-b", "fresh", other.to_str().unwrap()]);
        for b in ["f", "g"] {
            r.git(&["merge", "-q", "--no-ff", "-m", "m", b]);
        }
        let d = r.one("f").unwrap();
        assert!(d.pick && d.worktree.as_deref().is_some_and(|w| w.ends_with("wt")));
        assert!(r.one("fresh").is_none(), "a worktree nobody worked in yet stays");
        std::fs::write(wt.join("draft"), "x").unwrap();
        assert!(r.one("f").is_none());
        // Written after it was looked at: both stay.
        let (undo, failed) = delete(&r.work(), std::slice::from_ref(&d), true, None);
        assert!(undo.is_none() && failed.is_some() && wt.join("draft").exists());
        std::fs::remove_file(wt.join("draft")).unwrap();
        r.git(&["worktree", "lock", wt.to_str().unwrap()]);
        assert!(r.one("f").is_none());
        r.git(&["worktree", "unlock", wt.to_str().unwrap()]);
        let (undo, failed) = delete(&r.work(), &[d], true, None);
        assert!(undo.is_some() && failed.is_none() && !wt.exists());
        assert_eq!(r.git(&["for-each-ref", "--format=%(refname:short)", "refs/heads"]), "develop\nfresh\ng\nmain");
        // Seen from the worktree itself, its branch stays.
        r.git(&["worktree", "add", "-q", wt.to_str().unwrap(), "g"]);
        assert!(look(&wt, &Names { remote: None, default: "main", asked: &HashSet::new(), bases: &HashSet::new() }).is_empty());
    }

    #[test]
    fn says_how_a_single_branch_stands() {
        let r = Repos::new("standing");
        r.feature("f");
        let s = r.standing("f");
        assert!(s.local.is_some() && s.remote.is_some() && s.into.is_none());
        assert_eq!(s.own, 2);
        r.git(&["switch", "-q", "main"]);
        r.git(&["merge", "-q", "--no-ff", "-m", "m", "f"]);
        // Not pushed: on the server it may be the only copy.
        assert_eq!(r.standing("f").into, None);
        r.git(&["push", "-q", "origin", "main"]);
        assert_eq!(r.standing("f").into.as_deref(), Some("origin/main"));
        // A branch that tracks main must never take it along.
        let names = Names { remote: Some("origin"), default: "main", asked: &HashSet::new(), bases: &HashSet::new() };
        assert_eq!(standing(&r.work(), &names, "f", "main").remote, None);
    }
}
