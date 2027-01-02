//! Workspace.swift, WorkspaceTree.swift, RepoScan.swift and WorktreeLink
//! (SessionRestore.swift): a saved set of repositories shown as a tree beside
//! the repository in one tab, made by scanning a folder or adding
//! repositories one by one.
//!
//! The Mac keeps the workspaces as JSON in its settings; here they are a text
//! file, `$XDG_CONFIG_HOME/git-cowork/workspaces`, one block per workspace:
//!
//! ```text
//! [workspace 6F1C…]
//! name = Acme
//! scan_root = /home/me/acme
//! scan_depth = 2
//! last_repo = /home/me/acme/shop
//! repo = /home/me/acme/shop
//! removed = /home/me/acme/old
//! toggled = /home/me/acme/shop
//! ```

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::git::natural_cmp;

// ------------------------------------------------------------------ Workspace

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    /// Repository folders (main worktrees), in the order they were added.
    pub repos: Vec<String>,
    /// The folder it was made from, for scanning again.
    pub scan_root: Option<String>,
    /// How many folder levels below `scan_root` the scan looked.
    pub scan_depth: Option<usize>,
    /// The repository shown last, opened first next time.
    pub last_repo: Option<String>,
    /// Repositories removed by hand: scanning again doesn't bring them back.
    pub removed: Vec<String>,
    /// Tree nodes whose open/closed state differs from the default (folders
    /// open, repositories closed); the Mac's workspaceCollapsed(id) key.
    pub toggled: Vec<String>,
    /// This app's own: its color.
    pub color: crate::tab_groups::Color,
    /// Only in files of before 2027: what its repositories commit as and
    /// sign in with. It is in the git config now
    /// (`identity::move_into_exceptions`).
    pub user_name: String,
    pub user_email: String,
    /// Accounts as "user@host", one per server.
    pub accounts: Vec<String>,
}

impl Workspace {
    pub fn new(name: &str, repos: &[String]) -> Self {
        let mut ws = Workspace { id: new_id(), name: name.to_string(), ..Default::default() };
        ws.append(repos);
        ws
    }

    /// From a scan of `root` with only `picked` in it. The others count as
    /// removed by hand, so scanning again brings only new ones.
    pub fn from_scan(name: &str, root: &str, depth: usize, found: &[String], picked: &[String]) -> Self {
        let removed = found.iter().filter(|r| !picked.contains(r)).cloned().collect();
        Workspace { scan_root: Some(root.to_string()), scan_depth: Some(depth), removed, ..Self::new(name, picked) }
    }

    /// Adds the repositories not already in it, keeping their order. Picked
    /// by hand, so one removed earlier is welcome again. Returns how many were new.
    pub fn add(&mut self, paths: &[String]) -> usize {
        self.removed.retain(|r| !paths.contains(r));
        self.append(paths)
    }

    /// Adds what a scan found, except repositories removed by hand.
    pub fn add_scanned(&mut self, paths: &[String]) -> usize {
        let keep: Vec<String> = paths.iter().filter(|p| !self.removed.contains(p)).cloned().collect();
        self.append(&keep)
    }

    pub fn remove(&mut self, path: &str) {
        if !self.repos.iter().any(|r| r == path) {
            return;
        }
        self.repos.retain(|r| r != path);
        if self.last_repo.as_deref() == Some(path) {
            self.last_repo = None;
        }
        self.removed.push(path.to_string());
    }

    fn append(&mut self, paths: &[String]) -> usize {
        let mut added = 0;
        for p in paths {
            if !self.repos.contains(p) {
                self.repos.push(p.clone());
                added += 1;
            }
        }
        added
    }

    /// The repository to show when the workspace opens: the last one shown, else the first.
    pub fn start_repo(&self) -> Option<&str> {
        match &self.last_repo {
            Some(l) if self.repos.contains(l) => Some(l),
            _ => self.repos.first().map(|s| s.as_str()),
        }
    }

    pub fn toggle(&mut self, id: &str) {
        if let Some(i) = self.toggled.iter().position(|t| t == id) {
            self.toggled.remove(i);
        } else {
            self.toggled.push(id.to_string());
        }
    }
}

/// A random id like the Mac's UUID strings, without a dependency.
pub fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for _ in 0..2 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        h.write_u32(std::process::id());
        out.push_str(&format!("{:016X}", h.finish()));
    }
    format!("{}-{}-{}-{}-{}", &out[0..8], &out[8..12], &out[12..16], &out[16..20], &out[20..32])
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n")
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some(o) => out.push(o),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Reads the workspaces file; unknown keys and broken blocks are skipped.
pub fn parse(text: &str) -> Vec<Workspace> {
    let mut all: Vec<Workspace> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end();
        if let Some(id) = line.strip_prefix("[workspace ").and_then(|r| r.strip_suffix(']')) {
            all.push(Workspace { id: id.trim().to_string(), ..Default::default() });
            continue;
        }
        let Some(ws) = all.last_mut() else { continue };
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), unescape(v.trim_start()));
        match k {
            "name" => ws.name = v,
            "scan_root" => ws.scan_root = Some(v),
            "scan_depth" => ws.scan_depth = v.parse().ok(),
            "last_repo" => ws.last_repo = Some(v),
            "repo" => {
                if !ws.repos.contains(&v) {
                    ws.repos.push(v)
                }
            }
            "removed" => ws.removed.push(v),
            "toggled" => ws.toggled.push(v),
            "color" => ws.color = crate::tab_groups::Color::parse(&v),
            "user_name" => ws.user_name = v,
            "user_email" => ws.user_email = v,
            "account" => ws.accounts.push(v),
            _ => {}
        }
    }
    all.retain(|w| !w.id.is_empty());
    all
}

pub fn serialize(all: &[Workspace]) -> String {
    let mut out = String::new();
    for ws in all {
        out.push_str(&format!("[workspace {}]\nname = {}\n", ws.id, escape(&ws.name)));
        if ws.color != Default::default() {
            out.push_str(&format!("color = {}\n", ws.color.name()));
        }
        for (key, value) in [("user_name", &ws.user_name), ("user_email", &ws.user_email)] {
            if !value.is_empty() {
                out.push_str(&format!("{key} = {}\n", escape(value)));
            }
        }
        if let Some(r) = &ws.scan_root {
            out.push_str(&format!("scan_root = {}\n", escape(r)));
        }
        if let Some(d) = ws.scan_depth {
            out.push_str(&format!("scan_depth = {d}\n"));
        }
        if let Some(l) = &ws.last_repo {
            out.push_str(&format!("last_repo = {}\n", escape(l)));
        }
        for (key, list) in [("repo", &ws.repos), ("removed", &ws.removed), ("toggled", &ws.toggled), ("account", &ws.accounts)] {
            for p in list {
                out.push_str(&format!("{key} = {}\n", escape(p)));
            }
        }
        out.push('\n');
    }
    out
}

pub fn path() -> Option<PathBuf> {
    Some(crate::dirs::config()?.join("workspaces"))
}

/// All saved workspaces, read from disk (several app processes may write it).
pub fn load() -> Vec<Workspace> {
    path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| parse(&t)).unwrap_or_default()
}

/// Reads the file again, applies `change` and writes it back, so a change
/// another process saved meanwhile stays (WorkspaceStore.update).
pub fn update<T>(change: impl FnOnce(&mut Vec<Workspace>) -> T) -> std::io::Result<T> {
    let mut all = load();
    let result = change(&mut all);
    let Some(file) = path() else { return Ok(result) };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, serialize(&all))?;
    std::fs::rename(tmp, &file)?;
    Ok(result)
}

/// By name, for menus and the welcome screen (WorkspaceStore.sorted).
pub fn sorted(mut all: Vec<Workspace>) -> Vec<Workspace> {
    all.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    all
}

// ------------------------------------------------------------------ WorkspaceTree

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Folder,
    Repo,
    Worktree,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// The folder's full path; unique within a tree.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub node: Node,
    pub depth: usize,
}

impl Row {
    pub fn id(&self) -> &str {
        &self.node.id
    }
    pub fn has_children(&self) -> bool {
        !self.node.children.is_empty()
    }
}

fn parent_of(p: &str) -> &str {
    match p.rfind('/') {
        Some(0) => "/",
        Some(i) => &p[..i],
        None => "",
    }
}

fn last_component(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

/// The folder every repository lies in: their deepest shared parent.
pub fn base(repos: &[String]) -> String {
    let parents: Vec<Vec<&str>> = repos.iter().map(|r| parent_of(r).split('/').filter(|s| !s.is_empty()).collect()).collect();
    let Some(first) = parents.first() else { return "/".into() };
    let mut shared: Vec<&str> = first.clone();
    for parts in &parents[1..] {
        let n = shared.iter().zip(parts).take_while(|(a, b)| a == b).count();
        shared.truncate(n);
    }
    format!("/{}", shared.join("/"))
}

#[derive(Default)]
struct Trie {
    children: BTreeMap<String, Trie>,
    path: String,
    is_repo: bool,
    worktrees: Vec<String>,
}

impl Trie {
    fn child(&mut self, name: &str, path: &str) -> &mut Trie {
        self.children.entry(name.to_string()).or_insert_with(|| Trie { path: path.to_string(), ..Default::default() })
    }

    fn nodes(&self) -> Vec<Node> {
        let mut sorted: Vec<(&String, &Trie)> = self.children.iter().collect();
        sorted.sort_by(|a, b| natural_cmp(a.0, b.0));
        let made: Vec<Node> = sorted.into_iter().map(|(name, t)| t.node(name)).collect();
        // Folders first, like a project navigator.
        let (mut folders, rest): (Vec<Node>, Vec<Node>) = made.into_iter().partition(|n| n.kind == Kind::Folder);
        folders.extend(rest);
        folders
    }

    fn node(&self, name: &str) -> Node {
        if self.is_repo {
            let mut wts = self.worktrees.clone();
            wts.sort_by(|a, b| natural_cmp(a, b));
            let mut children: Vec<Node> = wts.into_iter().map(|w| Node { name: last_component(&w).to_string(), id: w, kind: Kind::Worktree, children: vec![] }).collect();
            children.extend(self.nodes());
            return Node { id: self.path.clone(), name: name.to_string(), kind: Kind::Repo, children };
        }
        // A folder holding just one folder or repository: one row for both.
        if self.children.len() == 1 {
            let (child_name, only) = self.children.iter().next().expect("one child");
            let mut merged = only.node(child_name);
            merged.name = format!("{name}/{}", merged.name);
            return merged;
        }
        Node { id: self.path.clone(), name: name.to_string(), kind: Kind::Folder, children: self.nodes() }
    }
}

/// `worktrees` maps a repository to its linked worktrees' folders.
pub fn build(repos: &[String], worktrees: &BTreeMap<String, Vec<String>>) -> Vec<Node> {
    // A folder that is in the workspace and also a linked worktree of a
    // repository in it shows once, below that repository.
    let linked: HashSet<&String> = repos.iter().flat_map(|r| worktrees.get(r).into_iter().flatten().filter(move |w| *w != r)).collect();
    let repos: Vec<String> = repos.iter().filter(|r| !linked.contains(r)).cloned().collect();
    let base = base(&repos);
    let mut root = Trie::default();
    for repo in &repos {
        let relative = if base == "/" { &repo[1.min(repo.len())..] } else { repo.get(base.len() + 1..).unwrap_or("") };
        let mut node = &mut root;
        let mut path = base.clone();
        for part in relative.split('/').filter(|s| !s.is_empty()) {
            path = if path == "/" { format!("/{part}") } else { format!("{path}/{part}") };
            node = node.child(part, &path);
        }
        node.is_repo = true;
        node.worktrees = worktrees.get(repo).map(|w| w.iter().filter(|x| *x != repo).cloned().collect()).unwrap_or_default();
    }
    root.nodes()
}

/// The rows a list shows: every node whose ancestors are all open.
pub fn rows(nodes: &[Node], collapsed: &HashSet<String>, depth: usize) -> Vec<Row> {
    let mut out = Vec::new();
    for node in nodes {
        out.push(Row { node: node.clone(), depth });
        if !node.children.is_empty() && !collapsed.contains(&node.id) {
            out.extend(rows(&node.children, collapsed, depth + 1));
        }
    }
    out
}

// ------------------------------------------------------------------ RepoScan

/// What Settings offers; 1 is the default.
pub const DEPTH_RANGE: std::ops::RangeInclusive<usize> = 1..=5;
pub const DEFAULT_DEPTH: usize = 1;

/// Folders full of downloaded code, never anyone's own repositories.
const SKIPPED: [&str; 4] = ["node_modules", "Pods", "Carthage", "DerivedData"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
}

/// Repository folders under `root`, in name order, folder by folder. Depth
/// counts folder levels below `root`: 1 looks at the folder itself and its
/// direct subfolders. A folder holding `.git` (a directory, or a file for a
/// linked worktree) is a repository; the scan doesn't look inside it.
/// Hidden folders, symlinks and dependency folders are skipped.
pub fn find(root: &str, depth: usize, list: &dyn Fn(&str) -> Option<Vec<Entry>>) -> Vec<String> {
    let max_level = depth.clamp(*DEPTH_RANGE.start(), *DEPTH_RANGE.end());
    let mut found = Vec::new();
    fn visit(dir: &str, level: usize, max: usize, list: &dyn Fn(&str) -> Option<Vec<Entry>>, found: &mut Vec<String>) {
        let Some(entries) = list(dir) else { return };
        if entries.iter().any(|e| e.name == ".git" && !e.is_symlink) {
            found.push(dir.to_string());
            return;
        }
        if level >= max {
            return;
        }
        let mut folders: Vec<&str> = entries
            .iter()
            .filter(|e| e.is_dir && !e.is_symlink && !e.name.starts_with('.') && !SKIPPED.contains(&e.name.as_str()))
            .map(|e| e.name.as_str())
            .collect();
        folders.sort_by(|a, b| natural_cmp(a, b));
        for name in folders {
            let child = if dir == "/" { format!("/{name}") } else { format!("{dir}/{name}") };
            visit(&child, level + 1, max, list, found);
        }
    }
    let start = if root.len() > 1 && root.ends_with('/') { &root[..root.len() - 1] } else { root };
    visit(start, 0, max_level, list, &mut found);
    found
}

/// `found` without the linked worktrees whose repository is in it too, or in
/// `known` (a workspace's repositories): the tree shows those below their
/// repository. A linked worktree whose repository is somewhere else stays.
pub fn without_linked_worktrees(found: &[String], known: &[String], main_worktree: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let repositories: HashSet<&String> = found.iter().chain(known).collect();
    found
        .iter()
        .filter(|folder| match main_worktree(folder) {
            Some(main) if main != **folder => !repositories.contains(&main),
            _ => true,
        })
        .cloned()
        .collect()
}

// ------------------------------------------------------------------ WorktreeLink

/// NSString.standardizingPath for absolute paths: drops "." and resolves "..".
fn standardize(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for s in p.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    format!("/{}", parts.join("/"))
}

fn join(dir: &str, rel: &str) -> String {
    if dir.ends_with('/') { format!("{dir}{rel}") } else { format!("{dir}/{rel}") }
}

/// A linked worktree's `.git` file ("gitdir: /path/main/.git/worktrees/name"):
/// the main worktree's folder, or None when `contents` isn't such a link. A
/// relative gitdir is resolved against `worktree`.
pub fn main_worktree(contents: &str, worktree: &str) -> Option<String> {
    let line = contents.lines().find(|l| l.starts_with("gitdir:"))?;
    let mut dir = line["gitdir:".len()..].trim().to_string();
    if !dir.starts_with('/') {
        dir = join(worktree, &dir);
    }
    let std = standardize(&dir);
    let parts: Vec<&str> = std.split('/').collect();
    let wt = parts.iter().rposition(|p| *p == "worktrees")?;
    if wt == 0 || parts[wt - 1] != ".git" {
        return None;
    }
    let main = parts[..wt - 1].join("/");
    Some(if main.is_empty() { "/".into() } else { main })
}

/// A linked worktree's folder from `.git/worktrees/<name>/gitdir`, which holds
/// the path of the worktree's `.git` file, absolute or relative to `admin_dir`.
pub fn worktree_folder(contents: &str, admin_dir: &str) -> Option<String> {
    let dir = contents.lines().next()?.trim();
    if dir.is_empty() {
        return None;
    }
    let dir = if dir.starts_with('/') { dir.to_string() } else { join(admin_dir, dir) };
    let dir = standardize(&dir);
    if last_component(&dir) != ".git" {
        return None;
    }
    Some(parent_of(&dir).to_string())
}

// ------------------------------------------------------------------ disk (WorkspaceDisk)

pub fn real(p: &str) -> String {
    std::fs::canonicalize(p).map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|_| p.to_string())
}

/// A folder's entries as RepoScan reads them; None when it can't be read.
pub fn list_dir(dir: &str) -> Option<Vec<Entry>> {
    let rd = std::fs::read_dir(dir).ok()?;
    Some(
        rd.filter_map(|e| e.ok())
            .map(|e| {
                let ft = e.file_type().ok();
                Entry { name: e.file_name().to_string_lossy().into_owned(), is_dir: ft.is_some_and(|t| t.is_dir()), is_symlink: ft.is_some_and(|t| t.is_symlink()) }
            })
            .collect(),
    )
}

/// The main worktree of the linked worktree in `folder`, from its `.git`
/// file without running git; None for a main worktree.
pub fn main_worktree_of(folder: &str) -> Option<String> {
    let contents = std::fs::read_to_string(Path::new(folder).join(".git")).ok()?;
    main_worktree(&contents, folder).map(|m| real(&m))
}

/// The repositories under `root`, as real paths, without linked worktrees
/// found next to their repository.
pub fn scan(root: &str, depth: usize) -> Vec<String> {
    let found: Vec<String> = find(&real(root), depth, &list_dir).into_iter().map(|p| real(&p)).collect();
    without_linked_worktrees(&found, &[], main_worktree_of)
}

/// A repository's linked worktrees that still exist, from
/// `.git/worktrees/*/gitdir` without running git.
pub fn linked_worktrees(repo: &str) -> Vec<String> {
    let admin = Path::new(repo).join(".git").join("worktrees");
    let Ok(rd) = std::fs::read_dir(&admin) else { return vec![] };
    let mut out: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let dir = e.path();
            let contents = std::fs::read_to_string(dir.join("gitdir")).ok()?;
            let folder = worktree_folder(&contents, &dir.to_string_lossy())?;
            Path::new(&folder).is_dir().then(|| real(&folder))
        })
        .collect();
    out.sort_by(|a, b| natural_cmp(a, b));
    out
}

// ------------------------------------------------------------------ status (WorkspaceDisk)

/// WorktreeInfo: the tree's badges, files not committed (each once) and
/// commits to push and pull.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub changes: usize,
    pub ahead: usize,
    pub behind: usize,
    /// The branch checked out; None when detached or not known.
    pub branch: Option<String>,
    /// The short commit of a detached HEAD; None on a branch.
    pub detached_at: Option<String>,
    /// Files with conflicts.
    pub conflicts: usize,
    /// A rebase or another operation stopped in it (status_of reads it).
    pub in_progress: Option<crate::status::InProgress>,
}

impl WorktreeInfo {
    pub fn from_status(st: &crate::status::WorkingStatus) -> Self {
        let detached_at = if st.branch.is_none() { st.head_oid.as_ref().map(|o| o.chars().take(7).collect()) } else { None };
        WorktreeInfo { changes: st.change_count(), ahead: st.ahead, behind: st.behind, branch: st.branch.clone(), detached_at, conflicts: st.conflicted.len(), in_progress: None }
    }
}

/// UnpushedBranch.find from `git for-each-ref --format=%(refname:short)%00%(upstream:short)%00%(upstream:track) refs/heads`:
/// the local branches with an upstream they are ahead of, by name. No
/// upstream, or a gone one, doesn't count.
pub fn parse_unpushed(out: &str) -> Vec<(String, usize)> {
    let mut found: Vec<(String, usize)> = out
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\0');
            let (name, upstream, track) = (parts.next()?, parts.next()?, parts.next().unwrap_or(""));
            if name.is_empty() || upstream.is_empty() || track.contains("gone") {
                return None;
            }
            let ahead = track.trim_matches(|c| c == '[' || c == ']').split(", ").find_map(|p| p.strip_prefix("ahead ")).and_then(|n| n.parse().ok())?;
            (ahead > 0).then(|| (name.to_string(), ahead))
        })
        .collect();
    found.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    found
}

/// Uncommitted changes and commits ahead/behind of a folder, from `git
/// status` (no network: ahead/behind as of the last fetch); None when git fails.
pub fn status_of(path: &str) -> Option<WorktreeInfo> {
    let out = crate::run::execute(Path::new(path), &["--no-optional-locks", "status", "--porcelain=v2", "-z", "--branch"], None);
    out.ok().then(|| WorktreeInfo { in_progress: crate::status::InProgress::read(Path::new(path)), ..WorktreeInfo::from_status(&crate::status::WorkingStatus::parse(&out.text())) })
}

/// A repository's local branches with commits to push.
pub fn unpushed_of(repo: &str) -> Option<Vec<(String, usize)>> {
    let out = crate::run::execute(Path::new(repo), &["for-each-ref", "--format=%(refname:short)%00%(upstream:short)%00%(upstream:track)", "refs/heads"], None);
    out.ok().then(|| parse_unpushed(&out.text()))
}

/// Runs `f` for each path, a few at a time (at most 6 gits at once, so a
/// large workspace doesn't start dozens); paths where it fails are left out.
pub fn each<T: Send>(paths: &[String], f: impl Fn(&str) -> Option<T> + Sync) -> std::collections::HashMap<String, T> {
    let queue = std::sync::Mutex::new(paths.iter());
    let out = std::sync::Mutex::new(std::collections::HashMap::new());
    std::thread::scope(|scope| {
        for _ in 0..paths.len().min(6) {
            scope.spawn(|| {
                loop {
                    let Some(p) = queue.lock().ok().and_then(|mut q| q.next().cloned()) else { break };
                    if let Some(v) = f(&p) {
                        if let Ok(mut o) = out.lock() {
                            o.insert(p, v);
                        }
                    }
                }
            });
        }
    });
    out.into_inner().unwrap_or_default()
}

pub fn exists(path: &str) -> bool {
    Path::new(path).is_dir()
}

/// Natural order for callers outside this module.
pub fn cmp_names(a: &str, b: &str) -> Ordering {
    natural_cmp(a, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn color_and_identity_are_kept_and_older_files_still_read() {
        let ws = Workspace {
            id: "1".into(),
            name: "Work".into(),
            repos: s(&["/a"]),
            color: crate::tab_groups::Color::Red,
            user_name: "Sam = Doe".into(),
            user_email: "sam@work.example".into(),
            accounts: s(&["sam@github.com"]),
            ..Default::default()
        };
        assert_eq!(parse(&serialize(std::slice::from_ref(&ws))), [ws]);
        let old = parse("[workspace 1]\nname = Work\nrepo = /a\n");
        assert_eq!(old, [Workspace { id: "1".into(), name: "Work".into(), repos: s(&["/a"]), ..Default::default() }]);
        // Nothing set: the file reads as before.
        assert!(!serialize(&old).contains("color"));
    }

    // WorkspaceTests

    #[test]
    fn adds_each_repository_once() {
        let mut ws = Workspace::new("Acme", &s(&["/a", "/b", "/a"]));
        assert_eq!(ws.repos, s(&["/a", "/b"]));
        assert_eq!(ws.add(&s(&["/b", "/c"])), 1);
        assert_eq!(ws.repos, s(&["/a", "/b", "/c"]));
    }

    #[test]
    fn starts_with_the_last_repository_shown() {
        let mut ws = Workspace::new("Acme", &s(&["/a", "/b"]));
        assert_eq!(ws.start_repo(), Some("/a"));
        ws.last_repo = Some("/b".into());
        assert_eq!(ws.start_repo(), Some("/b"));
        ws.remove("/b");
        assert_eq!(ws.last_repo, None);
        assert_eq!(ws.start_repo(), Some("/a"));
        ws.last_repo = Some("/gone".into());
        assert_eq!(ws.start_repo(), Some("/a"));
    }

    #[test]
    fn a_scan_keeps_out_what_was_not_picked() {
        let mut ws = Workspace::from_scan("W", "/", 1, &s(&["/a", "/b"]), &s(&["/b"]));
        assert_eq!(ws.repos, s(&["/b"]));
        assert_eq!(ws.add_scanned(&s(&["/a", "/b", "/c"])), 1);
        assert_eq!(ws.repos, s(&["/b", "/c"]));
    }

    #[test]
    fn scanning_again_skips_removed_repositories() {
        let mut ws = Workspace::new("Acme", &s(&["/a", "/b"]));
        ws.remove("/b");
        assert_eq!(ws.removed, s(&["/b"]));
        assert_eq!(ws.add_scanned(&s(&["/a", "/b", "/c"])), 1);
        assert_eq!(ws.repos, s(&["/a", "/c"]));
        assert_eq!(ws.add(&s(&["/b"])), 1);
        assert_eq!(ws.repos, s(&["/a", "/c", "/b"]));
        assert!(ws.removed.is_empty());
        ws.remove("/gone");
        assert!(ws.removed.is_empty());
    }

    #[test]
    fn round_trips_as_text() {
        let mut ws = Workspace::new("Acme = \"x\"", &s(&["/a", "/b c"]));
        ws.scan_root = Some("/".into());
        ws.scan_depth = Some(2);
        ws.last_repo = Some("/a".into());
        ws.removed = s(&["/old"]);
        ws.toggled = s(&["/a"]);
        let other = Workspace::new("Second", &[]);
        let all = vec![ws, other];
        assert_eq!(parse(&serialize(&all)), all);
    }

    #[test]
    fn ids_differ() {
        assert_ne!(new_id(), new_id());
        assert_eq!(new_id().len(), 36);
    }

    /// WorkspaceTests.worktreeInfoFromStatus
    #[test]
    fn worktree_info_from_status() {
        let out = ["# branch.oid abc", "# branch.head main", "# branch.upstream origin/main", "# branch.ab +2 -1", "1 MM N... 100644 100644 100644 h1 h2 a.swift", "? new.txt", ""].join("\0");
        assert_eq!(WorktreeInfo::from_status(&crate::status::WorkingStatus::parse(&out)), WorktreeInfo { changes: 2, ahead: 2, behind: 1, branch: Some("main".into()), detached_at: None, conflicts: 0, in_progress: None });
        assert_eq!(
            WorktreeInfo::from_status(&crate::status::WorkingStatus::parse("# branch.oid abc\0# branch.head main\0")),
            WorktreeInfo { branch: Some("main".into()), ..Default::default() }
        );
    }

    /// WorkspaceTests.worktreeInfoBranch (PR #45): the branch, or the commit of a detached HEAD.
    #[test]
    fn worktree_info_branch() {
        let detached = WorktreeInfo::from_status(&crate::status::WorkingStatus::parse("# branch.oid 0123456789abcdef\0# branch.head (detached)\0"));
        assert_eq!(detached.branch, None);
        assert_eq!(detached.detached_at.as_deref(), Some("0123456"));
        let unborn = WorktreeInfo::from_status(&crate::status::WorkingStatus::parse("# branch.oid (initial)\0# branch.head main\0"));
        assert_eq!(unborn.branch.as_deref(), Some("main"));
        assert_eq!(unborn.detached_at, None);
    }

    /// WorkspaceTests.unpushedBranches
    #[test]
    fn unpushed_branches() {
        let out = "main\0origin/main\0[ahead 2]\nfeature/x\0origin/feature/x\0[ahead 3, behind 1]\nsynced\0origin/synced\0[behind 4]\nlocal\0\0\nold\0origin/old\0[gone]\n";
        assert_eq!(parse_unpushed(out), vec![("feature/x".to_string(), 3), ("main".to_string(), 2)]);
    }

    #[test]
    fn each_runs_every_path_once() {
        let paths: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        let got = each(&paths, |p| (p != "7").then(|| p.len()));
        assert_eq!(got.len(), 19);
        assert!(!got.contains_key("7"));
    }

    // RepoScanTests: a fake disk, folder path → entries. Names ending in "/"
    // are folders, "@" marks a symlink to a folder.
    fn disk(dir: &str) -> Option<Vec<Entry>> {
        let layout: &[(&str, &[&str])] = &[
            ("/w", &["b/", "a/", "notes.txt", ".hidden/", "node_modules/", "deep/", "link@", "wt/"]),
            ("/w/a", &[".git/", "src/"]),
            ("/w/a/src", &["inner/"]),
            ("/w/a/src/inner", &[".git/"]),
            ("/w/b", &[".git/"]),
            ("/w/.hidden", &[".git/"]),
            ("/w/node_modules", &[".git/"]),
            ("/w/link", &[".git/"]),
            ("/w/wt", &[".git"]),
            ("/w/deep", &["x/"]),
            ("/w/deep/x", &[".git/"]),
        ];
        let (_, names) = layout.iter().find(|(d, _)| *d == dir)?;
        Some(
            names
                .iter()
                .map(|n| {
                    if let Some(x) = n.strip_suffix('@') {
                        Entry { name: x.into(), is_dir: true, is_symlink: true }
                    } else if let Some(x) = n.strip_suffix('/') {
                        Entry { name: x.into(), is_dir: true, is_symlink: false }
                    } else {
                        Entry { name: n.to_string(), is_dir: false, is_symlink: false }
                    }
                })
                .collect(),
        )
    }

    #[test]
    fn depth_one_finds_direct_subfolders() {
        assert_eq!(find("/w", 1, &disk), s(&["/w/a", "/w/b", "/w/wt"]));
    }

    #[test]
    fn deeper_finds_more_but_never_inside_a_repository() {
        assert_eq!(find("/w/", 2, &disk), s(&["/w/a", "/w/b", "/w/deep/x", "/w/wt"]));
        assert_eq!(find("/w", 5, &disk), s(&["/w/a", "/w/b", "/w/deep/x", "/w/wt"]));
    }

    #[test]
    fn the_chosen_folder_can_be_a_repository() {
        assert_eq!(find("/w/b", 1, &disk), s(&["/w/b"]));
    }

    #[test]
    fn depth_is_kept_in_range() {
        assert_eq!(find("/w", 0, &disk), find("/w", 1, &disk));
        assert_eq!(find("/w", 99, &disk), find("/w", 5, &disk));
    }

    #[test]
    fn unreadable_folder_finds_nothing() {
        assert!(find("/nope", 3, &disk).is_empty());
    }

    #[test]
    fn leaves_out_worktrees_of_found_repositories() {
        let mains = |f: &str| match f {
            "/w/app-fix" => Some("/w/app".to_string()),
            "/w/lone" => Some("/elsewhere/main".to_string()),
            _ => None,
        };
        let found = s(&["/w/app", "/w/app-fix", "/w/lib", "/w/lone"]);
        assert_eq!(without_linked_worktrees(&found, &[], mains), s(&["/w/app", "/w/lib", "/w/lone"]));
        assert_eq!(without_linked_worktrees(&found, &s(&["/elsewhere/main"]), mains), s(&["/w/app", "/w/lib"]));
        assert_eq!(without_linked_worktrees(&s(&["/w/a-fix", "/w/b", "/w/a"]), &[], |f| (f == "/w/a-fix").then(|| "/w/a".to_string())), s(&["/w/b", "/w/a"]));
        assert_eq!(without_linked_worktrees(&found, &[], |_| None), found);
    }

    #[test]
    fn finds_repositories_on_disk() {
        let root = std::env::temp_dir().join(format!("scan-{}", new_id()));
        for d in ["one/.git", "group/two/.git", "plain/src"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let r = root.to_string_lossy().into_owned();
        assert_eq!(find(&r, 1, &list_dir), vec![format!("{r}/one")]);
        assert_eq!(find(&r, 2, &list_dir), vec![format!("{r}/group/two"), format!("{r}/one")]);
        std::fs::remove_dir_all(&root).ok();
    }

    // WorkspaceTreeTests

    #[test]
    fn base_is_the_shared_parent() {
        assert_eq!(base(&s(&["/w/a", "/w/b"])), "/w");
        assert_eq!(base(&s(&["/w/x/a", "/w/y/b"])), "/w");
        assert_eq!(base(&s(&["/w/a"])), "/w");
        assert_eq!(base(&s(&["/a", "/b"])), "/");
        assert_eq!(base(&[]), "/");
    }

    fn names(nodes: &[Node]) -> Vec<String> {
        nodes.iter().map(|n| n.name.clone()).collect()
    }

    fn ids(nodes: &[Node]) -> Vec<String> {
        nodes.iter().map(|n| n.id.clone()).collect()
    }

    #[test]
    fn folders_first_then_repositories_by_name() {
        let tree = build(&s(&["/w/zeta", "/w/apps/web", "/w/Alpha", "/w/apps/api", "/w/item10", "/w/item2"]), &BTreeMap::new());
        assert_eq!(names(&tree), s(&["apps", "Alpha", "item2", "item10", "zeta"]));
        assert_eq!(tree.iter().map(|n| n.kind).collect::<Vec<_>>(), vec![Kind::Folder, Kind::Repo, Kind::Repo, Kind::Repo, Kind::Repo]);
        assert_eq!(tree[0].id, "/w/apps");
        assert_eq!(ids(&tree[0].children), s(&["/w/apps/api", "/w/apps/web"]));
    }

    #[test]
    fn merges_folders_with_a_single_subfolder() {
        let tree = build(&s(&["/w/clients/acme/shop", "/w/clients/acme/admin", "/w/tools"]), &BTreeMap::new());
        assert_eq!(names(&tree), s(&["clients/acme", "tools"]));
        assert_eq!(tree[0].id, "/w/clients/acme");
        assert_eq!(names(&tree[0].children), s(&["admin", "shop"]));
    }

    #[test]
    fn worktrees_hang_below_their_repository() {
        let mut wts = BTreeMap::new();
        wts.insert("/w/app".to_string(), s(&["/w/app", "/wt/fix-2", "/wt/fix-10"]));
        let tree = build(&s(&["/w/app", "/w/lib"]), &wts);
        assert_eq!(names(&tree[0].children), s(&["fix-2", "fix-10"]));
        assert!(tree[0].children.iter().all(|c| c.kind == Kind::Worktree));
        assert!(tree[1].children.is_empty());
    }

    #[test]
    fn a_worktree_that_is_also_a_repository_shows_once() {
        let mut wts = BTreeMap::new();
        wts.insert("/w/app".to_string(), s(&["/w/app-fix"]));
        let tree = build(&s(&["/w/app", "/w/app-fix", "/w/lib"]), &wts);
        assert_eq!(ids(&tree), s(&["/w/app", "/w/lib"]));
        assert_eq!(ids(&tree[0].children), s(&["/w/app-fix"]));
        assert_eq!(tree[0].children[0].kind, Kind::Worktree);
        let row_ids: Vec<String> = rows(&tree, &HashSet::new(), 0).iter().map(|r| r.id().to_string()).collect();
        assert_eq!(row_ids, s(&["/w/app", "/w/app-fix", "/w/lib"]));
        assert_eq!(ids(&build(&s(&["/w/app-fix", "/w/lib"]), &BTreeMap::new())), s(&["/w/app-fix", "/w/lib"]));
    }

    #[test]
    fn a_repository_inside_another_keeps_both() {
        let tree = build(&s(&["/w/app", "/w/app/plugins/x"]), &BTreeMap::new());
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].kind, Kind::Repo);
        assert_eq!(names(&tree[0].children), s(&["plugins/x"]));
        assert_eq!(tree[0].children[0].kind, Kind::Repo);
    }

    #[test]
    fn rows_skip_what_is_collapsed() {
        let mut wts = BTreeMap::new();
        wts.insert("/w/lib".to_string(), s(&["/wt/lib-2"]));
        let tree = build(&s(&["/w/apps/api", "/w/apps/web", "/w/lib"]), &wts);
        let open = rows(&tree, &HashSet::new(), 0);
        assert_eq!(open.iter().map(|r| r.id()).collect::<Vec<_>>(), ["/w/apps", "/w/apps/api", "/w/apps/web", "/w/lib", "/wt/lib-2"]);
        assert_eq!(open.iter().map(|r| r.depth).collect::<Vec<_>>(), [0, 1, 1, 0, 1]);
        let collapsed: HashSet<String> = ["/w/apps".to_string(), "/w/lib".to_string()].into();
        let closed = rows(&tree, &collapsed, 0);
        assert_eq!(closed.iter().map(|r| r.id()).collect::<Vec<_>>(), ["/w/apps", "/w/lib"]);
        assert!(closed.iter().all(|r| r.has_children()));
    }

    #[test]
    fn reads_a_worktrees_folder() {
        assert_eq!(worktree_folder("/wt/fix/.git\n", "/w/app/.git/worktrees/fix"), Some("/wt/fix".into()));
        assert_eq!(worktree_folder("../../../../wt/fix/.git", "/w/app/.git/worktrees/fix"), Some("/w/wt/fix".into()));
        assert_eq!(worktree_folder("", "/x"), None);
        assert_eq!(worktree_folder("/no/git/file", "/x"), None);
    }

    // WorktreeLinkTests

    #[test]
    fn reads_the_main_repository() {
        assert_eq!(main_worktree("gitdir: /Users/me/git/app/.git/worktrees/fix-1\n", "/Users/me/git/app/.claude/worktrees/fix-1"), Some("/Users/me/git/app".into()));
    }

    #[test]
    fn resolves_relative_paths() {
        assert_eq!(main_worktree("gitdir: ../../app/.git/worktrees/x", "/w/wt/x"), Some("/w/app".into()));
    }

    #[test]
    fn ignores_other_files() {
        assert_eq!(main_worktree("gitdir: /x/modules/sub", "/y"), None);
        assert_eq!(main_worktree("", "/y"), None);
    }
}
