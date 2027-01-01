//! Clean Up Branches (this app's own): finds branches that are done, here
//! and on the server, and deletes the picked ones. Left alone, old local
//! ones get pushed again. A branch is done when merging it into a long-lived
//! one (main, develop) would change nothing: also after a squash or a rebase.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use crate::branch::{self, LocalBranch};
use crate::run::{self, GitError};
use crate::undo::UndoRecord;

/// Never offered, and shown first in the sidebar, in this order.
const LONG_LIVED: [&str; 8] = ["main", "master", "trunk", "develop", "development", "dev", "staging", "production"];

/// The place of a long-lived branch among them. None for all others.
pub fn long_lived(name: &str) -> Option<usize> {
    LONG_LIVED.iter().position(|n| *n == name)
}

/// A branch that can go, by its name here and on the remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub name: String,
    /// The commit it is at here, when it can go here.
    pub local: Option<String>,
    /// The commit it is at on the server as last fetched, when it can go there.
    pub remote: Option<String>,
    /// The long-lived branch that has all of it. None: nobody has, but it
    /// was deleted on the server, and `own` commits are only here.
    pub into: Option<String>,
    pub own: usize,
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

/// The branches that are done, by name. `default`: the base branch's name;
/// `keep`: names that stay (open pull requests). One that is checked out in
/// any worktree stays too, and so does its copy on the server.
pub fn look(root: &Path, remote: Option<&str>, default: &str, keep: &HashSet<String>) -> Vec<Done> {
    let prefix = remote.map(|r| format!("refs/remotes/{r}/"));
    let mut args = vec!["for-each-ref", "--format=%(refname)%1f%(objectname)%1f%(upstream:track)%1f%(worktreepath)%1f%(symref)", "refs/heads"];
    args.extend(prefix.as_deref());
    let listed = run::text(root, &args);
    let stays = |name: &str| name == default || long_lived(name).is_some();

    let mut targets = vec![];
    let mut found: BTreeMap<&str, Sides> = BTreeMap::new();
    let mut in_use: HashSet<&str> = HashSet::new();
    for l in listed.lines() {
        let f: Vec<&str> = l.split('\u{1f}').collect();
        let [full, sha, track, worktree, symref] = f[..] else { continue };
        if !symref.is_empty() {
            continue; // origin/HEAD
        }
        let (name, on_remote) = match (full.strip_prefix("refs/heads/"), prefix.as_deref().and_then(|p| full.strip_prefix(p))) {
            (Some(n), _) => (n, false),
            (_, Some(n)) => (n, true),
            _ => continue,
        };
        if stays(name) {
            let shown = if on_remote { format!("{}/{name}", remote.unwrap_or_default()) } else { name.to_string() };
            targets.push(Target { shown, sha: sha.into(), tree: line(root, &["rev-parse", &format!("{sha}^{{tree}}")]), on_remote });
            continue;
        }
        if !worktree.is_empty() {
            in_use.insert(name);
        }
        let entry = found.entry(name).or_default();
        if on_remote { entry.1 = Some(sha) } else { entry.0 = Some((sha, track.contains("gone"))) }
    }
    // A target at the same commit as one on the server answers the same.
    let server: HashSet<String> = targets.iter().filter(|t| t.on_remote).map(|t| t.sha.clone()).collect();
    targets.retain(|t| t.on_remote || !server.contains(&t.sha));
    // The default branch first: it is the one to name.
    targets.sort_by_key(|t| (t.shown != default && !t.shown.ends_with(&format!("/{default}")), !t.on_remote));

    // One question per target for the plain merges; the rest one by one.
    let merged: Vec<HashSet<String>> = targets
        .iter()
        .map(|t| run::text(root, &["for-each-ref", "--format=%(objectname)", "--merged", &t.sha, "refs/heads", "refs/remotes"]).lines().map(str::to_string).collect())
        .collect();
    let mut known: HashMap<(String, bool), Option<String>> = HashMap::new();
    // What is deleted on the server has to be in a branch of the server.
    let mut into = |sha: &str, server: bool| {
        known
            .entry((sha.to_string(), server))
            .or_insert_with(|| {
                let may = || targets.iter().enumerate().filter(|(_, t)| !server || t.on_remote);
                may().find(|(i, _)| merged[*i].contains(sha)).or_else(|| may().find(|(_, t)| adds_nothing(root, sha, t))).map(|(_, t)| t.shown.clone())
            })
            .clone()
    };

    let mut out = vec![];
    for (name, (here, there)) in found {
        if in_use.contains(name) || keep.contains(name) {
            continue;
        }
        let local = here.and_then(|(sha, _)| into(sha, false).map(|i| (sha, i)));
        // Work goes on here: the server's copy is wanted.
        let busy = here.is_some() && local.is_none();
        let server = there.filter(|_| !busy).and_then(|sha| into(sha, true).map(|i| (sha, i)));
        match (&local, &server) {
            (None, None) => {
                if let Some((sha, true)) = here {
                    let mut args = vec!["rev-list", "--count", sha, "--not"];
                    args.extend(targets.iter().map(|t| t.sha.as_str()));
                    let own = line(root, &args).parse().unwrap_or(1);
                    out.push(Done { name: name.into(), local: Some(sha.into()), remote: None, into: None, own });
                }
            }
            _ => out.push(Done {
                name: name.into(),
                local: local.as_ref().map(|l| l.0.to_string()),
                remote: server.as_ref().map(|s| s.0.to_string()),
                into: local.or(server).map(|x| x.1),
                own: 0,
            }),
        }
    }
    out
}

/// Deletes `picked` here and, with `server`, on that remote; each only while
/// it is still at the commit that was looked at. Goes on after a failure.
/// The undo is for a single local branch; git's output in the command log
/// has the commit of every one.
pub fn delete(root: &Path, picked: &[Done], here: bool, server: Option<&str>) -> (Option<UndoRecord>, Option<GitError>) {
    let infos: HashMap<String, LocalBranch> = branch::local_branches(root);
    let mut failed: Vec<GitError> = vec![];
    let mut undo = vec![];
    for d in picked.iter().filter(|_| here) {
        let Some(sha) = &d.local else { continue };
        let Some(info) = infos.get(&d.name) else { continue };
        match crate::host::merge::delete_merged_local(root, &d.name, sha, info) {
            Ok(u) => undo.push(u),
            Err(e) => failed.push(e),
        }
    }
    let there: Vec<(&str, &str)> = picked.iter().filter_map(|d| Some((d.name.as_str(), d.remote.as_deref()?))).collect();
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
            std::fs::write(self.work().join(file), file).unwrap();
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
        fn look(&self, keep: &[&str]) -> Vec<(String, bool, bool, Option<String>, usize)> {
            let keep = keep.iter().map(|s| s.to_string()).collect();
            look(&self.work(), Some("origin"), "main", &keep).into_iter().map(|d| (d.name, d.local.is_some(), d.remote.is_some(), d.into, d.own)).collect()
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
        let all = look(&r.work(), Some("origin"), "main", &HashSet::new());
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
}
