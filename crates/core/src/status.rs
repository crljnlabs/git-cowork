//! Working-copy status and the actions on it: stage, unstage, discard, apply
//! one hunk, commit. Ported from Parsers.parseStatus (Parsers.swift),
//! WorkingStatus / FileChange (Models.swift), RepoActions.swift and
//! DiffLoader.swift.

use crate::diff::DiffDocument;
use crate::run::{self, GitError};
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Untracked,
    Conflicted,
    Unknown,
}

impl FileStatus {
    /// FileStatus.label (Theme.swift): the status icon's help text.
    pub fn label(self) -> &'static str {
        crate::i18n::tr(match self {
            FileStatus::Added => "Added",
            FileStatus::Copied => "Copied",
            FileStatus::Modified => "Modified",
            FileStatus::TypeChanged => "Type changed",
            FileStatus::Deleted => "Deleted",
            FileStatus::Renamed => "Renamed",
            FileStatus::Conflicted => "Conflicted",
            FileStatus::Untracked => "New file",
            FileStatus::Unknown => "Changed",
        })
    }

    pub fn from_code(c: u8) -> Self {
        match c {
            b'M' => Self::Modified,
            b'A' => Self::Added,
            b'D' => Self::Deleted,
            b'R' => Self::Renamed,
            b'C' => Self::Copied,
            b'T' => Self::TypeChanged,
            b'?' => Self::Untracked,
            b'U' => Self::Conflicted,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Area {
    Staged,
    Unstaged,
    Untracked,
    Conflicted,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileChange {
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub area: Area,
}

impl FileChange {
    pub fn file_name(&self) -> &str {
        self.path.trim_end_matches('/').rsplit('/').next().unwrap_or(&self.path)
    }
    pub fn directory(&self) -> &str {
        let p = self.path.trim_end_matches('/');
        p.rfind('/').map_or("", |i| &p[..i])
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkingStatus {
    /// None before the first commit.
    pub head_oid: Option<String>,
    /// None when detached.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub staged: Vec<FileChange>,
    pub unstaged: Vec<FileChange>,
    pub untracked: Vec<FileChange>,
    pub conflicted: Vec<FileChange>,
    /// A merge, rebase, cherry-pick or revert waiting to be finished.
    pub operation: Option<RepoOperation>,
    /// The submodules among the entries, by path: moved, changed inside.
    pub submodules: std::collections::BTreeMap<String, crate::submodule::SubFlags>,
}

/// RepoOperation (Models.swift): what `git status` alone doesn't say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoOperation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl RepoOperation {
    /// The Mac's rawValue, also its localization key.
    pub fn title(self) -> &'static str {
        match self {
            RepoOperation::Merge => "Merge",
            RepoOperation::Rebase => "Rebase",
            RepoOperation::CherryPick => "Cherry-pick",
            RepoOperation::Revert => "Revert",
        }
    }

    /// RepoActions.continueOperation: label and git arguments.
    pub fn continue_args(self) -> (&'static str, &'static [&'static str]) {
        match self {
            RepoOperation::Merge => ("Continue merge", &["commit", "--no-edit"]),
            RepoOperation::Rebase => ("Continue rebase", &["rebase", "--continue"]),
            RepoOperation::CherryPick => ("Continue cherry-pick", &["cherry-pick", "--continue"]),
            RepoOperation::Revert => ("Continue revert", &["revert", "--continue"]),
        }
    }

    /// RepoActions.abortOperation.
    pub fn abort_args(self) -> (&'static str, &'static [&'static str]) {
        match self {
            RepoOperation::Merge => ("Abort merge", &["merge", "--abort"]),
            RepoOperation::Rebase => ("Abort rebase", &["rebase", "--abort"]),
            RepoOperation::CherryPick => ("Abort cherry-pick", &["cherry-pick", "--abort"]),
            RepoOperation::Revert => ("Abort revert", &["revert", "--abort"]),
        }
    }

    /// RepoModel.detectOperation: the marker files in the worktree's git dir.
    pub fn detect(root: &Path) -> Option<RepoOperation> {
        let dir = git_dir(root)?;
        let exists = |name: &str| dir.join(name).exists();
        if exists("rebase-merge") || exists("rebase-apply") {
            Some(RepoOperation::Rebase)
        } else if exists("MERGE_HEAD") {
            Some(RepoOperation::Merge)
        } else if exists("CHERRY_PICK_HEAD") {
            Some(RepoOperation::CherryPick)
        } else if exists("REVERT_HEAD") {
            Some(RepoOperation::Revert)
        } else {
            None
        }
    }
}

/// What a worktree is in the middle of, read from its git dir like
/// RepoOperation::detect: the operation, the branch a rebase is rebuilding
/// and how far it got. During a rebase the worktree is on a detached HEAD,
/// so `git worktree list` names no branch, yet git keeps that branch for it:
/// no other worktree can check it out until the rebase ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InProgress {
    pub operation: RepoOperation,
    /// The branch being rebased (None for a rebase of a detached HEAD and
    /// for the other operations, which stay on their branch).
    pub branch: Option<String>,
    /// Rebase steps: the one stopped at, and all of them.
    pub step: Option<(usize, usize)>,
}

impl InProgress {
    pub fn read(root: &Path) -> Option<InProgress> {
        Self::read_dir(&git_dir(root)?)
    }

    /// From the worktree's git dir itself (rebase-merge for the merge
    /// backend, rebase-apply for `git am`-style rebases).
    pub fn read_dir(dir: &Path) -> Option<InProgress> {
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok().map(|s| s.trim().to_string());
        let number = |name: &str| read(name).and_then(|s| s.parse::<usize>().ok());
        for (folder, now, all) in [("rebase-merge", "msgnum", "end"), ("rebase-apply", "next", "last")] {
            if dir.join(folder).is_dir() {
                let branch = read(&format!("{folder}/head-name")).and_then(|h| h.strip_prefix("refs/heads/").map(str::to_string));
                let step = number(&format!("{folder}/{now}")).zip(number(&format!("{folder}/{all}"))).filter(|(_, all)| *all > 0);
                return Some(InProgress { operation: RepoOperation::Rebase, branch, step });
            }
        }
        let operation = [("MERGE_HEAD", RepoOperation::Merge), ("CHERRY_PICK_HEAD", RepoOperation::CherryPick), ("REVERT_HEAD", RepoOperation::Revert)]
            .into_iter()
            .find(|(f, _)| dir.join(f).exists())?
            .1;
        Some(InProgress { operation, branch: None, step: None })
    }
}

/// The repository's git dir shared by all worktrees: a linked worktree's
/// git dir names it in its `commondir` file.
pub fn common_dir(root: &Path) -> Option<std::path::PathBuf> {
    let dir = git_dir(root)?;
    Some(match std::fs::read_to_string(dir.join("commondir")) {
        Ok(text) => {
            let p = Path::new(text.trim());
            if p.is_absolute() { p.to_path_buf() } else { dir.join(p) }
        }
        Err(_) => dir,
    })
}

/// The commits of every worktree on a detached HEAD, read from the HEAD
/// files without running git. A stopped rebase writes its new commits only
/// there, so the history shows them with these.
pub fn detached_heads(root: &Path) -> Vec<String> {
    let Some(common) = common_dir(root) else { return Vec::new() };
    let mut dirs = vec![common.clone()];
    if let Ok(entries) = std::fs::read_dir(common.join("worktrees")) {
        dirs.extend(entries.flatten().map(|e| e.path()));
    }
    let mut out: Vec<String> = dirs
        .iter()
        .filter_map(|d| std::fs::read_to_string(d.join("HEAD")).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The worktree's own git dir without running git: `.git` itself, or the
/// `gitdir:` a linked worktree's `.git` file points to.
pub fn git_dir(root: &Path) -> Option<std::path::PathBuf> {
    let dot = root.join(".git");
    if dot.is_dir() {
        return Some(dot);
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let target = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
    let path = Path::new(target);
    Some(if path.is_absolute() { path.to_path_buf() } else { root.join(path) })
}

impl WorkingStatus {
    /// A file can be both staged and unstaged; counts unique paths.
    pub fn change_count(&self) -> usize {
        let all = self.staged.iter().chain(&self.unstaged).chain(&self.untracked).chain(&self.conflicted);
        all.map(|c| c.path.as_str()).collect::<HashSet<_>>().len()
    }

    pub fn is_clean(&self) -> bool {
        self.change_count() == 0
    }

    /// Unstaged list as the Changes panel shows it: modified, then new files.
    pub fn unstaged_and_untracked(&self) -> Vec<FileChange> {
        self.unstaged.iter().chain(&self.untracked).cloned().collect()
    }

    /// Output of `git status --porcelain=v2 -z --branch`.
    pub fn parse(output: &str) -> WorkingStatus {
        let mut st = WorkingStatus::default();
        let tokens: Vec<&str> = output.split('\0').collect();
        let mut i = 0;
        while i < tokens.len() {
            let t = tokens[i];
            i += 1;
            let Some(kind) = t.bytes().next() else { continue };
            match kind {
                b'#' => {
                    let parts: Vec<&str> = t.splitn(3, ' ').collect();
                    if parts.len() < 3 {
                        continue;
                    }
                    let value = parts[2];
                    match parts[1] {
                        "branch.oid" => st.head_oid = (value != "(initial)").then(|| value.to_string()),
                        "branch.head" => st.branch = (value != "(detached)").then(|| value.to_string()),
                        "branch.upstream" => st.upstream = Some(value.to_string()),
                        "branch.ab" => {
                            for v in value.split(' ') {
                                if let Some(n) = v.strip_prefix('+') {
                                    st.ahead = n.parse().unwrap_or(0);
                                }
                                if let Some(n) = v.strip_prefix('-') {
                                    st.behind = n.parse().unwrap_or(0);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                b'1' | b'2' => {
                    // 1 XY sub mH mI mW hH hI path
                    // 2 XY sub mH mI mW hH hI Xscore path \0 origPath
                    let n = if kind == b'1' { 9 } else { 10 };
                    let f: Vec<&str> = t.splitn(n, ' ').collect();
                    if f.len() != n {
                        continue;
                    }
                    let xy = f[1].as_bytes();
                    let path = f[n - 1].to_string();
                    if let Some(flags) = crate::submodule::parse_flags(f[2]) {
                        st.submodules.insert(path.clone(), flags);
                    }
                    let mut old_path = None;
                    if kind == b'2' && i < tokens.len() {
                        old_path = Some(tokens[i].to_string());
                        i += 1;
                    }
                    if xy.len() == 2 {
                        if xy[0] != b'.' {
                            st.staged.push(FileChange {
                                path: path.clone(),
                                old_path,
                                status: FileStatus::from_code(xy[0]),
                                area: Area::Staged,
                            });
                        }
                        if xy[1] != b'.' {
                            st.unstaged.push(FileChange {
                                path,
                                old_path: None,
                                status: FileStatus::from_code(xy[1]),
                                area: Area::Unstaged,
                            });
                        }
                    }
                }
                b'u' => {
                    // u XY sub m1 m2 m3 mW h1 h2 h3 path
                    let f: Vec<&str> = t.splitn(11, ' ').collect();
                    if f.len() == 11 {
                        if let Some(flags) = crate::submodule::parse_flags(f[2]) {
                            st.submodules.insert(f[10].to_string(), flags);
                        }
                        st.conflicted.push(FileChange {
                            path: f[10].to_string(),
                            old_path: None,
                            status: FileStatus::Conflicted,
                            area: Area::Conflicted,
                        });
                    }
                }
                b'?' => st.untracked.push(FileChange {
                    path: t.get(2..).unwrap_or("").to_string(),
                    old_path: None,
                    status: FileStatus::Untracked,
                    area: Area::Untracked,
                }),
                _ => {}
            }
        }
        st
    }

    pub fn load(root: &Path) -> WorkingStatus {
        let mut st = Self::parse(&run::text(root, &["--no-optional-locks", "status", "--porcelain=v2", "-z", "--branch", "-uall"]));
        st.operation = RepoOperation::detect(root);
        st
    }
}

/// Files per kind, each path counted once (ChangeCounts in Names.swift).
/// Working copy: untracked files count as added.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChangeCounts {
    pub modified: usize,
    pub added: usize,
    pub deleted: usize,
    pub renamed: usize,
    pub conflicted: usize,
}

impl ChangeCounts {
    pub fn new(changes: &[FileChange]) -> Self {
        let mut seen = HashSet::new();
        let mut c = ChangeCounts::default();
        for f in changes {
            if !seen.insert(f.path.as_str()) {
                continue;
            }
            match f.status {
                FileStatus::Added | FileStatus::Copied | FileStatus::Untracked => c.added += 1,
                FileStatus::Deleted => c.deleted += 1,
                FileStatus::Renamed => c.renamed += 1,
                FileStatus::Conflicted => c.conflicted += 1,
                FileStatus::Modified | FileStatus::TypeChanged | FileStatus::Unknown => c.modified += 1,
            }
        }
        c
    }

    pub fn total(&self) -> usize {
        self.modified + self.added + self.deleted + self.renamed + self.conflicted
    }

    /// Non-zero groups in the Mac's order (WIPCount.make).
    pub fn groups(&self) -> Vec<(FileStatus, usize)> {
        [
            (FileStatus::Conflicted, self.conflicted),
            (FileStatus::Modified, self.modified),
            (FileStatus::Added, self.added),
            (FileStatus::Deleted, self.deleted),
            (FileStatus::Renamed, self.renamed),
        ]
        .into_iter()
        .filter(|g| g.1 > 0)
        .collect()
    }
}

impl WorkingStatus {
    /// Everything, in the Changes panel's order.
    pub fn all(&self) -> Vec<FileChange> {
        self.conflicted.iter().chain(&self.staged).chain(&self.unstaged).chain(&self.untracked).cloned().collect()
    }
}

// MARK: diffs (DiffLoader.swift)

/// Flags for every diff: no external diff tool, no colors, fixed prefixes
/// whatever diff.noprefix / diff.mnemonicPrefix say.
const BASE_FLAGS: &[&str] = &["--no-ext-diff", "--no-color", "--src-prefix=a/", "--dst-prefix=b/"];
/// Config that would make `git diff` print something `git apply` can't take back.
const DIFF_CONFIG: &[&str] = &["-c", "diff.suppressBlankEmpty=false"];

fn read_diff(root: &Path, args: &[&str], ok_codes: &[i32]) -> Vec<u8> {
    let all: Vec<&str> = DIFF_CONFIG.iter().chain(args).copied().collect();
    let o = run::execute(root, &all, None);
    if ok_codes.contains(&o.code) { o.stdout } else { Vec::new() }
}

/// Diff of a working-copy file. Staged and unstaged diffs are what hunk
/// actions turn into patches, so they skip textconv (the patch must hold
/// the real file bytes, not converted text).
pub fn working_diff(root: &Path, change: &FileChange) -> DiffDocument {
    let mut flags: Vec<&str> = BASE_FLAGS.to_vec();
    flags.push("--no-textconv");
    let data = match change.area {
        Area::Staged => {
            let mut a = vec!["diff", "--cached", "-M"];
            a.extend(&flags);
            a.push("--");
            if let Some(old) = &change.old_path {
                a.push(old);
            }
            a.push(&change.path);
            read_diff(root, &a, &[0])
        }
        Area::Unstaged => {
            let mut a = vec!["diff", "--no-renames"];
            a.extend(&flags);
            a.extend(["--", change.path.as_str()]);
            read_diff(root, &a, &[0])
        }
        Area::Conflicted => {
            let mut a = vec!["diff"];
            a.extend(&flags);
            a.extend(["--", change.path.as_str()]);
            read_diff(root, &a, &[0])
        }
        Area::Untracked => {
            if change.path.ends_with('/') {
                Vec::new() // untracked folder
            } else {
                // --no-index exits 1 when the files differ.
                let mut a = vec!["diff", "--no-index"];
                a.extend(&flags);
                a.extend(["--", "/dev/null", change.path.as_str()]);
                read_diff(root, &a, &[0, 1])
            }
        }
    };
    let mut doc = DiffDocument::parse(data);
    doc.rebasing = change.area == Area::Conflicted && RepoOperation::detect(root) == Some(RepoOperation::Rebase);
    doc
}

/// Diff of one file of a commit against its first parent. Read-only, so
/// textconv drivers still apply.
pub fn commit_diff(root: &Path, id: &str, parent: Option<&str>, path: &str, old_path: Option<&str>) -> DiffDocument {
    let mut a: Vec<&str> = Vec::new();
    match parent {
        Some(p) => {
            a.extend(["diff", "-M"]);
            a.extend(BASE_FLAGS);
            a.extend([p, id, "--"]);
        }
        None => {
            a.extend(["show", "--format="]);
            a.extend(BASE_FLAGS);
            a.extend([id, "--"]);
        }
    }
    if let Some(o) = old_path {
        a.push(o);
    }
    a.push(path);
    DiffDocument::parse(read_diff(root, &a, &[0]))
}

// MARK: actions (RepoActions.swift)

pub fn stage(root: &Path, changes: &[FileChange]) -> Result<(), GitError> {
    if changes.is_empty() {
        return Ok(());
    }
    let mut a = vec!["add", "--"];
    a.extend(changes.iter().map(|c| c.path.as_str()));
    crate::log::run(root, &a, None).map(|_| ())
}

pub fn stage_all(root: &Path) -> Result<(), GitError> {
    crate::log::run(root, &["add", "-A"], None).map(|_| ())
}

/// Before the first commit there is no HEAD to restore from.
pub fn unstage(root: &Path, changes: &[FileChange], has_head: bool) -> Result<(), GitError> {
    let mut paths: Vec<&str> = changes.iter().map(|c| c.path.as_str()).collect();
    paths.extend(changes.iter().filter_map(|c| c.old_path.as_deref()));
    if paths.is_empty() {
        return Ok(());
    }
    let mut a = if has_head { vec!["restore", "--staged", "--"] } else { vec!["rm", "--cached", "-r", "-q", "--"] };
    a.extend(paths);
    crate::log::run(root, &a, None).map(|_| ())
}

pub fn unstage_all(root: &Path, has_head: bool) -> Result<(), GitError> {
    let a: &[&str] = if has_head { &["reset", "-q"] } else { &["rm", "--cached", "-r", "-q", "."] };
    crate::log::run(root, a, None).map(|_| ())
}

/// Discards working-copy changes (staged ones stay, like `git restore`).
/// Untracked files are deleted. The caller asks first.
pub fn discard(root: &Path, changes: &[FileChange]) -> Result<(), GitError> {
    let tracked: Vec<&str> = changes
        .iter()
        .filter(|c| c.area != Area::Untracked && c.area != Area::Conflicted)
        .map(|c| c.path.as_str())
        .collect();
    let untracked: Vec<&str> = changes.iter().filter(|c| c.area == Area::Untracked).map(|c| c.path.as_str()).collect();
    if !tracked.is_empty() {
        let mut a = vec!["restore", "--"];
        a.extend(tracked);
        crate::log::run(root, &a, None)?;
    }
    if !untracked.is_empty() {
        let mut a = vec!["clean", "-fdq", "--"];
        a.extend(untracked);
        crate::log::run(root, &a, None)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunkAction {
    Stage,
    Unstage,
    Discard,
}

/// Stages, unstages or discards one hunk of `doc`.
pub fn apply_hunk(root: &Path, doc: &DiffDocument, hunk: usize, action: HunkAction) -> Result<(), GitError> {
    let Some(patch) = doc.patch_for_hunk(hunk) else {
        return Err(GitError { args: vec!["apply".into()], message: "no such hunk".into() });
    };
    // --whitespace=nowarn also overrides apply.whitespace=fix, which would
    // otherwise rewrite the staged lines.
    let mut a = vec!["apply", "--whitespace=nowarn"];
    match action {
        HunkAction::Stage => a.push("--cached"),
        HunkAction::Unstage => a.extend(["--cached", "--reverse"]),
        HunkAction::Discard => a.push("--reverse"),
    }
    if !doc.hunks[hunk].has_context {
        a.push("--unidiff-zero"); // diff.context=0
    }
    a.push("-");
    crate::log::run(root, &a, Some(&patch)).map(|_| ())
}

/// Commits the staged changes. An empty message with amend keeps the old one.
pub fn commit(root: &Path, message: &str, amend: bool) -> Result<(), GitError> {
    let mut a = vec!["commit"];
    if amend {
        a.push("--amend");
    }
    if message.trim().is_empty() {
        a.push("--no-edit");
    } else {
        a.extend(["-m", message]);
    }
    crate::log::run(root, &a, None).map(|_| ())
}

/// The commit message as the Mac composer builds it from summary and
/// description fields.
pub fn message(summary: &str, details: &str) -> String {
    let (s, d) = (summary.trim(), details.trim());
    if d.is_empty() { s.to_string() } else { format!("{s}\n\n{d}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct TempRepo(PathBuf);
    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn sh(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@x", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {}", args.join(" "));
    }

    fn temp_repo() -> TempRepo {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("gc-status-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        sh(&dir, &["init", "-q", "-b", "main"]);
        sh(&dir, &["config", "user.name", "T"]);
        sh(&dir, &["config", "user.email", "t@x"]);
        sh(&dir, &["config", "commit.gpgsign", "false"]);
        TempRepo(dir)
    }

    /// A rebase stopped in a linked worktree, seen from the main checkout:
    /// the worktree's branch, its step, its conflict, and the new commit
    /// that so far exists only as that worktree's detached HEAD.
    #[test]
    fn a_rebase_stopped_in_another_worktree() {
        let r = temp_repo();
        let f = r.0.join("a.txt");
        std::fs::write(&f, "base\n").unwrap();
        sh(&r.0, &["add", "."]);
        sh(&r.0, &["commit", "-qm", "base"]);
        sh(&r.0, &["branch", "feature"]);
        std::fs::write(&f, "main\n").unwrap();
        sh(&r.0, &["commit", "-qam", "main"]);
        let wt = r.0.with_extension("rebase-wt");
        let _ = std::fs::remove_dir_all(&wt);
        sh(&r.0, &["worktree", "add", "-q", wt.to_str().unwrap(), "feature"]);
        std::fs::write(wt.join("c.txt"), "c\n").unwrap();
        sh(&wt, &["add", "."]);
        sh(&wt, &["commit", "-qm", "feature one"]);
        std::fs::write(wt.join("a.txt"), "feature\n").unwrap();
        sh(&wt, &["commit", "-qam", "feature two"]);
        assert_eq!(InProgress::read(&wt), None);
        // Stops at the second commit: the first is already rebuilt.
        let stopped = std::process::Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@x", "-c", "commit.gpgsign=false", "rebase", "main"])
            .current_dir(&wt)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap();
        assert!(!stopped.status.success());
        assert_eq!(InProgress::read(&wt), Some(InProgress { operation: RepoOperation::Rebase, branch: Some("feature".into()), step: Some((2, 2)) }));
        assert_eq!(InProgress::read(&r.0), None);

        let head = crate::run::text(&wt, &["rev-parse", "HEAD"]).trim().to_string();
        assert!(detached_heads(&r.0).contains(&head));
        assert_eq!(detached_heads(&r.0), detached_heads(&wt));

        let repo = crate::git::Repo::load(&r.0, 100);
        assert!(repo.commits.iter().any(|c| c.id == head), "the rebuilt commit is in the history");
        let w = repo.worktrees.iter().find(|w| !w.is_main).unwrap();
        assert_eq!((w.branch.as_deref(), w.branch_label().as_str(), w.conflicts), (None, "feature", 1));
        assert!(w.holds("feature") && !w.holds("main"));
        // The feature badge (still on the old tip) is a worktree's.
        assert!(repo.commits.iter().flat_map(|c| &c.badges).any(|b| b.name == "feature" && b.worktree));
        let _ = std::fs::remove_dir_all(&wt);
    }

    /// A conflicting merge, in the main checkout and in a linked worktree
    /// (whose `.git` is a file), then the same after `merge --abort`.
    #[test]
    fn detects_a_merge_in_progress() {
        let r = temp_repo();
        let f = r.0.join("a.txt");
        std::fs::write(&f, "base\n").unwrap();
        sh(&r.0, &["add", "."]);
        sh(&r.0, &["commit", "-qm", "base"]);
        sh(&r.0, &["checkout", "-qb", "other"]);
        std::fs::write(&f, "other\n").unwrap();
        sh(&r.0, &["commit", "-qam", "other"]);
        sh(&r.0, &["checkout", "-q", "main"]);
        std::fs::write(&f, "main\n").unwrap();
        sh(&r.0, &["commit", "-qam", "main"]);
        assert_eq!(WorkingStatus::load(&r.0).operation, None);
        let wt = r.0.with_extension("wt");
        let _ = std::fs::remove_dir_all(&wt);
        sh(&r.0, &["worktree", "add", "-q", "-b", "side", wt.to_str().unwrap(), "main"]);
        for dir in [r.0.as_path(), wt.as_path()] {
            let _ = std::process::Command::new("git").args(["-c", "user.name=T", "-c", "user.email=t@x", "merge", "other"]).current_dir(dir).output();
            let st = WorkingStatus::load(dir);
            assert_eq!(st.operation, Some(RepoOperation::Merge), "{}", dir.display());
            assert_eq!(st.conflicted.len(), 1);
        }
        // The other worktree's merge isn't this one's.
        sh(&r.0, &["merge", "--abort"]);
        assert_eq!(WorkingStatus::load(&r.0).operation, None);
        assert_eq!(WorkingStatus::load(&wt).operation, Some(RepoOperation::Merge));
        let _ = std::fs::remove_dir_all(&wt);
    }

    #[test]
    fn initial_commit_adds_a_readme_once() {
        let r = temp_repo();
        std::fs::write(r.0.join("notes.txt"), "x").unwrap();
        crate::undo::initial_commit(&r.0, "demo").unwrap();
        let st = WorkingStatus::load(&r.0);
        assert!(st.head_oid.is_some());
        assert_eq!(std::fs::read_to_string(r.0.join("README.md")).unwrap(), "# demo\n");
        assert_eq!(crate::run::text(&r.0, &["log", "--format=%s"]).trim(), "Initial commit");
        // Only the README went in.
        assert_eq!(crate::run::text(&r.0, &["ls-files"]).trim(), "README.md");

        let r = temp_repo();
        std::fs::write(r.0.join("README.md"), "mine\n").unwrap();
        crate::undo::initial_commit(&r.0, "demo").unwrap();
        assert_eq!(std::fs::read_to_string(r.0.join("README.md")).unwrap(), "mine\n");
    }

    #[test]
    fn parses_porcelain_v2() {
        let out = "# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
1 .M N... 100644 100644 100644 h1 h2 a.txt\0\
1 M. N... 100644 100644 100644 h1 h2 dir/b c.txt\0\
2 R. N... 100644 100644 100644 h1 h2 R100 new.txt\0old.txt\0\
u UU N... 100644 100644 100644 100644 h1 h2 h3 conflict.txt\0\
? notes.txt\0";
        let st = WorkingStatus::parse(out);
        assert_eq!(st.branch.as_deref(), Some("main"));
        assert_eq!(st.upstream.as_deref(), Some("origin/main"));
        assert_eq!((st.ahead, st.behind), (2, 1));
        assert_eq!(st.unstaged.len(), 1);
        assert_eq!(st.staged.len(), 2);
        assert_eq!(st.staged[0].path, "dir/b c.txt");
        assert_eq!(st.staged[1].old_path.as_deref(), Some("old.txt"));
        assert_eq!(st.staged[1].status, FileStatus::Renamed);
        assert_eq!(st.conflicted[0].path, "conflict.txt");
        assert_eq!(st.untracked[0].path, "notes.txt");
        assert_eq!(st.change_count(), 5);
    }

    #[test]
    fn detached_and_initial() {
        let st = WorkingStatus::parse("# branch.oid (initial)\0# branch.head (detached)\0");
        assert!(st.head_oid.is_none() && st.branch.is_none() && st.is_clean());
    }

    #[test]
    fn stage_unstage_discard_commit_roundtrip() {
        let r = temp_repo();
        std::fs::write(r.0.join("a.txt"), "one\n").unwrap();
        let st = WorkingStatus::load(&r.0);
        assert_eq!(st.untracked.len(), 1);
        assert!(st.head_oid.is_none());

        // Before the first commit, unstage uses rm --cached.
        stage(&r.0, &st.untracked).unwrap();
        let st = WorkingStatus::load(&r.0);
        assert_eq!(st.staged.len(), 1);
        unstage(&r.0, &st.staged, false).unwrap();
        assert_eq!(WorkingStatus::load(&r.0).untracked.len(), 1);

        stage_all(&r.0).unwrap();
        commit(&r.0, &message("first", ""), false).unwrap();
        let st = WorkingStatus::load(&r.0);
        assert!(st.is_clean() && st.head_oid.is_some());

        std::fs::write(r.0.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(r.0.join("b.txt"), "new\n").unwrap();
        let st = WorkingStatus::load(&r.0);
        assert_eq!(st.unstaged.len(), 1);
        let d = working_diff(&r.0, &st.unstaged[0]);
        assert_eq!(d.added, 1);
        let d = working_diff(&r.0, &st.untracked[0]);
        assert_eq!(d.added, 1);

        apply_hunk(&r.0, &working_diff(&r.0, &st.unstaged[0]), 0, HunkAction::Stage).unwrap();
        let st = WorkingStatus::load(&r.0);
        assert_eq!(st.staged.len(), 1);
        assert!(st.unstaged.is_empty());

        discard(&r.0, &st.untracked).unwrap();
        assert!(!r.0.join("b.txt").exists());

        commit(&r.0, &message("second", "with details"), false).unwrap();
        commit(&r.0, "", true).unwrap(); // amend keeps the message
        let log = run::text(&r.0, &["log", "--format=%B", "-1"]);
        assert_eq!(log.trim(), "second\n\nwith details");
        assert!(WorkingStatus::load(&r.0).is_clean());
    }

    #[test]
    fn failing_command_reports_git_message() {
        let r = temp_repo();
        let e = commit(&r.0, "nothing", false).unwrap_err();
        assert!(!e.message.is_empty());
    }
}
