//! Reads, writes and syncs the shared tasks/reviews on `refs/cowork/main`
//! (CoworkRepo.swift, and `apply` from CoworkEdit.swift).
//!
//! Writes go through a temporary index and git plumbing (hash-object,
//! update-index, write-tree, commit-tree, update-ref), so the working tree,
//! the real index and HEAD are never touched. Everything here blocks; run
//! it off the UI thread.

use super::codec;
use super::edit::CoworkWrite;
use super::merge;
use super::models::{CoworkSnapshot, TeamMember, paths};
use super::text::{split_omitting, trim_ws_nl};
use super::{Changes, Files};
use crate::run::{self, Output};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// A cowork operation that failed, with git's own message where there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoworkError(pub String);

impl std::fmt::Display for CoworkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CoworkError {}

/// stdout without surrounding whitespace (Swift `GitOutput.line`).
fn line(o: &Output) -> String {
    trim_ws_nl(&o.text()).to_string()
}

/// git's own error text, or the output, or the command and exit code.
fn message(o: &Output, what: &str) -> String {
    let err = trim_ws_nl(&o.stderr);
    if !err.is_empty() {
        return err.to_string();
    }
    let out = line(o);
    if out.is_empty() { format!("git {what} exited with code {}", o.code) } else { out }
}

fn check(o: Output, what: &str) -> Result<Output, CoworkError> {
    if o.ok() { Ok(o) } else { Err(CoworkError(message(&o, what))) }
}

/// Removes the temporary index (and a lock git may have left) on every exit path.
struct TempIndex(PathBuf);

impl TempIndex {
    fn new() -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let name = format!("git-cowork-index-{}-{}-{nanos}", std::process::id(), N.fetch_add(1, Ordering::SeqCst));
        TempIndex(std::env::temp_dir().join(name))
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let mut lock = self.0.clone().into_os_string();
        lock.push(".lock");
        let _ = std::fs::remove_file(lock);
    }
}

#[derive(Debug, Clone)]
pub struct CoworkRepo {
    pub root: PathBuf,
    /// Who commits are written as. Empty email: git's own identity.
    pub me: TeamMember,
}

impl CoworkRepo {
    pub fn new(root: impl Into<PathBuf>, me: TeamMember) -> Self {
        Self { root: root.into(), me }
    }

    /// `git config user.email` / `user.name` as a team member.
    pub fn identity(root: &Path) -> TeamMember {
        let email = trim_ws_nl(&run::text(root, &["config", "user.email"])).to_string();
        let name = trim_ws_nl(&run::text(root, &["config", "user.name"])).to_string();
        let handle = split_omitting(&email, '@', usize::MAX).first().copied().unwrap_or("").to_string();
        TeamMember { handle, name: if name.is_empty() { email.clone() } else { name }, email }
    }

    fn git(&self, args: &[&str]) -> Output {
        run::execute(&self.root, args, None)
    }

    fn git_with(&self, args: &[&str], input: Option<&[u8]>, env: &[(&str, &str)]) -> Output {
        run::execute_env(&self.root, args, input, env)
    }

    // MARK: Reading

    /// Commit sha of a revision, or None if it doesn't exist.
    pub fn sha(&self, rev: &str) -> Option<String> {
        let r = self.git(&["rev-parse", "--verify", "-q", &format!("{rev}^{{commit}}")]);
        let l = line(&r);
        (r.ok() && !l.is_empty()).then_some(l)
    }

    /// Tip of the local cowork ref.
    pub fn tip(&self) -> Option<String> {
        self.sha(paths::REF)
    }

    /// path -> blob sha for every file in a commit's tree.
    pub fn list_tree(&self, commit: &str) -> HashMap<String, String> {
        let r = self.git(&["ls-tree", "-r", "-z", "--full-tree", commit]);
        let mut result = HashMap::new();
        if !r.ok() {
            return result;
        }
        for entry in r.text().split('\0').filter(|e| !e.is_empty()) {
            // "<mode> blob <sha>\t<path>"
            let Some((meta, path)) = entry.split_once('\t') else { continue };
            let meta: Vec<&str> = meta.split(' ').filter(|m| !m.is_empty()).collect();
            if meta.len() == 3 && meta[1] == "blob" {
                result.insert(path.to_string(), meta[2].to_string());
            }
        }
        result
    }

    /// Reads many blobs in one `git cat-file --batch` call. Sizes are in bytes,
    /// so the output is parsed as bytes and each blob decoded on its own.
    pub fn read_blobs(&self, shas: &[String]) -> HashMap<String, String> {
        let mut result = HashMap::new();
        if shas.is_empty() {
            return result;
        }
        let input = format!("{}\n", shas.join("\n"));
        let r = self.git_with(&["cat-file", "--batch"], Some(input.as_bytes()), &[]);
        if !r.ok() {
            return result;
        }
        let data = &r.stdout;
        let mut i = 0;
        while i < data.len() {
            let Some(nl) = data[i..].iter().position(|&b| b == b'\n').map(|p| i + p) else { break };
            let header = String::from_utf8_lossy(&data[i..nl]).into_owned();
            let header: Vec<&str> = header.split(' ').filter(|h| !h.is_empty()).collect();
            i = nl + 1;
            // "<sha> missing" has two parts
            let Some(size) = (header.len() == 3).then(|| header[2].parse::<usize>().ok()).flatten() else { continue };
            let end = (i + size).min(data.len());
            result.insert(header[0].to_string(), String::from_utf8_lossy(&data[i..end]).into_owned());
            i = (end + 1).min(data.len()); // trailing newline
        }
        result
    }

    /// Every file at `commit` (path -> text).
    pub fn read_all(&self, commit: &str) -> Files {
        let tree = self.list_tree(commit);
        let shas: Vec<String> = tree.values().cloned().collect::<BTreeSet<_>>().into_iter().collect();
        let blobs = self.read_blobs(&shas);
        tree.into_iter().filter_map(|(path, sha)| blobs.get(&sha).map(|b| (path, b.clone()))).collect()
    }

    /// Everything on the local ref, decoded.
    pub fn snapshot(&self) -> CoworkSnapshot {
        match self.tip() {
            Some(tip) => codec::decode(&self.read_all(&tip)),
            None => CoworkSnapshot::default(),
        }
    }

    /// Current content of a few files at `commit` (missing files are left out).
    pub fn read_files(&self, paths: &[String], commit: Option<&str>) -> Files {
        let mut files = Files::new();
        let Some(commit) = commit else { return files };
        for path in paths {
            let r = self.git(&["cat-file", "blob", &format!("{commit}:{path}")]);
            if r.ok() {
                files.insert(path.clone(), r.text());
            }
        }
        files
    }

    // MARK: Writing

    /// The all-zero object id of this repository's hash ("0" x 40 for SHA-1,
    /// x 64 for SHA-256). The Mac writes 40 zeros, which SHA-256 repositories reject.
    fn zero_oid(&self) -> String {
        let format = line(&self.git(&["rev-parse", "--show-object-format"]));
        "0".repeat(if format == "sha256" { 64 } else { 40 })
    }

    /// Commits file changes (path -> new content; None removes) on top of `base`.
    /// Returns the new commit sha, or None when a single-parent commit would
    /// not change the tree (nothing to write).
    pub fn write_commit(
        &self,
        base: Option<&str>,
        parents: &[String],
        changes: &Changes,
        message: &str,
    ) -> Result<Option<String>, CoworkError> {
        let index = TempIndex::new();
        let index_path = index.0.to_string_lossy().into_owned();
        let env = [("GIT_INDEX_FILE", index_path.as_str())];

        let read_tree: Vec<&str> = match base {
            Some(b) => vec!["read-tree", b],
            None => vec!["read-tree", "--empty"],
        };
        check(self.git_with(&read_tree, None, &env), "read-tree")?;

        let mut index_info = String::new();
        let zero = self.zero_oid();
        // Changes is a BTreeMap, so paths are already sorted.
        for (path, content) in changes {
            match content {
                Some(content) => {
                    let r = check(self.git_with(&["hash-object", "-w", "--stdin"], Some(content.as_bytes()), &[]), "hash-object")?;
                    index_info.push_str(&format!("100644 {}\t{path}\n", line(&r)));
                }
                // mode 0 removes the path from the index
                None => index_info.push_str(&format!("0 {zero}\t{path}\n")),
            }
        }
        if !index_info.is_empty() {
            check(self.git_with(&["update-index", "--index-info"], Some(index_info.as_bytes()), &env), "update-index")?;
        }
        let tree = line(&check(self.git_with(&["write-tree"], None, &env), "write-tree")?);
        if parents.len() <= 1
            && let Some(base) = base
            && line(&self.git(&["rev-parse", &format!("{base}^{{tree}}")])) == tree
        {
            return Ok(None);
        }

        let mut args: Vec<&str> = vec!["commit-tree", &tree];
        for p in parents {
            args.extend(["-p", p.as_str()]);
        }
        args.extend(["-m", message]);
        // commit-tree needs an identity even if the repo has none configured.
        let me = &self.me;
        let commit_env: Vec<(&str, &str)> = if me.email.is_empty() {
            Vec::new()
        } else {
            vec![
                ("GIT_AUTHOR_NAME", me.name.as_str()),
                ("GIT_AUTHOR_EMAIL", me.email.as_str()),
                ("GIT_COMMITTER_NAME", me.name.as_str()),
                ("GIT_COMMITTER_EMAIL", me.email.as_str()),
            ]
        };
        Ok(Some(line(&check(self.git_with(&args, None, &commit_env), "commit-tree")?)))
    }

    /// Moves refs/cowork/main from `old` to `new`, failing if someone else moved it meanwhile.
    pub fn update_ref(&self, new: &str, old: Option<&str>) -> Result<(), CoworkError> {
        let zero = self.zero_oid();
        check(self.git(&["update-ref", "-m", "git-cowork", paths::REF, new, old.unwrap_or(&zero)]), "update-ref")?;
        Ok(())
    }

    pub fn try_update_ref(&self, new: &str, old: Option<&str>) -> bool {
        self.update_ref(new, old).is_ok()
    }

    /// Writes one commit on the local ref. `build` gets the current content of
    /// `paths` at the tip the commit is built on (re-read on every retry) and
    /// returns the changes, so an edit always applies to the latest stored
    /// file. Returns false if nothing needed writing.
    pub fn commit(&self, paths: &[String], message: &str, build: &dyn Fn(&Files) -> Changes) -> Result<bool, CoworkError> {
        for _attempt in 0..3 {
            let tip = self.tip();
            let changes = build(&self.read_files(paths, tip.as_deref()));
            if changes.is_empty() {
                return Ok(false);
            }
            let parents: Vec<String> = tip.iter().cloned().collect();
            let Some(commit) = self.write_commit(tip.as_deref(), &parents, &changes, message)? else {
                return Ok(false);
            };
            if self.try_update_ref(&commit, tip.as_deref()) {
                return Ok(true);
            }
            // Another writer moved the ref; rebuild on the new tip.
        }
        Err(CoworkError("Couldn't save: the cowork ref kept changing. Try again.".into()))
    }

    /// Writes one edit as a commit on the local ref. Returns false if nothing changed.
    pub fn apply(&self, w: &CoworkWrite) -> Result<bool, CoworkError> {
        self.commit(&w.paths, &w.message, &w.build)
    }

    // MARK: Sync

    /// Fetches the remote's cowork ref, merges it with ours, and pushes the
    /// result. Returns false if the remote kept moving (try again later).
    pub fn sync(&self, remote: &str) -> Result<bool, CoworkError> {
        for _ in 0..3 {
            let remote_ref = paths::remote_ref(remote);
            // --no-write-fetch-head: don't clobber the user's FETCH_HEAD.
            let refspec = format!("+{}:{remote_ref}", paths::REF);
            let fetch = self.git(&["fetch", "--no-tags", "--no-write-fetch-head", remote, &refspec]);
            let remote_missing = !fetch.ok() && fetch.stderr.contains("couldn't find remote ref");
            if !fetch.ok() && !remote_missing {
                return Err(CoworkError(message(&fetch, "fetch")));
            }

            let local = self.tip();
            let theirs = if remote_missing { None } else { self.sha(&remote_ref) };

            // A local write can move the ref while we fetch or merge; then
            // update-ref fails its old-value check and we simply go again.
            match (local, theirs) {
                (None, None) => return Ok(true),
                (None, Some(t)) => {
                    if self.try_update_ref(&t, None) {
                        return Ok(true);
                    }
                }
                (Some(l), None) => {
                    if self.push(&l, remote)? {
                        return Ok(true);
                    }
                }
                (Some(l), Some(t)) if l == t => return Ok(true),
                (Some(l), Some(t)) => {
                    if self.is_ancestor(&l, &t) {
                        if self.try_update_ref(&t, Some(&l)) {
                            return Ok(true);
                        }
                    } else if self.is_ancestor(&t, &l) {
                        if self.push(&l, remote)? {
                            return Ok(true);
                        }
                    } else {
                        let merged = self.merge(&l, &t)?;
                        if self.try_update_ref(&merged, Some(&l)) && self.push(&merged, remote)? {
                            return Ok(true);
                        }
                    }
                }
            }
        }
        Ok(false)
    }

    pub fn is_ancestor(&self, a: &str, b: &str) -> bool {
        self.git(&["merge-base", "--is-ancestor", a, b]).ok()
    }

    /// Pushes; returns false when the remote moved (caller fetches again).
    /// Errors for anything else, including a server that refuses the ref.
    pub fn push(&self, commit: &str, remote: &str) -> Result<bool, CoworkError> {
        // --no-verify: the cowork ref only holds task metadata; the user's
        // pre-push hooks (tests, lint) are for their branches.
        let refspec = format!("{commit}:{}", paths::REF);
        let r = self.git(&["push", "--porcelain", "--no-verify", remote, &refspec]);
        if r.ok() {
            return Ok(true);
        }
        // Porcelain: "!\t<src>:<dst>\t[rejected] (fetch first)" for a lost race,
        // "[remote rejected] (...)" when the server refuses.
        let lost_race = r.text().split('\n').any(|l| {
            l.starts_with('!')
                && l.contains("[rejected]")
                && (l.contains("non-fast-forward") || l.contains("fetch first") || l.contains("stale info"))
        });
        if lost_race { Ok(false) } else { Err(CoworkError(message(&r, "push"))) }
    }

    /// Three-way merge of two diverged cowork commits, file by file.
    pub fn merge(&self, local: &str, theirs: &str) -> Result<String, CoworkError> {
        let base = line(&self.git(&["merge-base", local, theirs]));
        let bt = if base.is_empty() { HashMap::new() } else { self.list_tree(&base) };
        let o = self.list_tree(local);
        let t = self.list_tree(theirs);

        let mut changes = Changes::new();
        let mut needed: BTreeSet<String> = BTreeSet::new();
        let mut conflicted: Vec<String> = Vec::new();
        let all: BTreeSet<&String> = o.keys().chain(t.keys()).chain(bt.keys()).collect();
        for path in all {
            let (bs, os, ts) = (bt.get(path), o.get(path), t.get(path));
            if os == ts || ts == bs {
                continue; // nothing new from them
            }
            if os == bs {
                // Only they changed it: take theirs below.
                changes.insert(path.clone(), None);
                needed.insert(ts.cloned().unwrap_or_default());
                continue;
            }
            conflicted.push(path.clone());
            needed.extend([bs, os, ts].into_iter().flatten().cloned());
        }
        let needed: Vec<String> = needed.into_iter().filter(|s| !s.is_empty()).collect();
        let blobs = self.read_blobs(&needed);
        let blob = |tree: &HashMap<String, String>, path: &str| tree.get(path).and_then(|s| blobs.get(s)).cloned();

        for (path, content) in changes.iter_mut() {
            *content = blob(&t, path); // None = they deleted it
        }
        for path in conflicted {
            let merged = merge::merge_file(
                &path,
                blob(&bt, &path).as_deref(),
                blob(&o, &path).as_deref(),
                blob(&t, &path).as_deref(),
            );
            changes.insert(path, merged);
        }
        let parents = [local.to_string(), theirs.to_string()];
        self.write_commit(Some(local), &parents, &changes, "Merge cowork changes")?
            .ok_or_else(|| CoworkError("Couldn't write the cowork merge".into()))
    }
}
