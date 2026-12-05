//! Reads what the history view needs from a repository with the `git` CLI.
//! Prototype quality: synchronous, no error UI.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::graph::{self, Graph};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefKind {
    Local,
    Remote,
    Tag,
}

#[derive(Clone, Debug)]
pub struct RefLabel {
    pub name: String,
    pub kind: RefKind,
}

/// One badge in the branch column: a local branch and its remote twin on the
/// same commit share a badge, like in the Mac app.
#[derive(Clone, Debug)]
pub struct Badge {
    pub name: String,
    pub local: bool,
    pub remote: bool,
    pub tag: bool,
    pub head: bool,
}

#[derive(Clone, Debug)]
pub struct Commit {
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub time: i64,
    pub stamp: String,
    pub short_date: String,
    pub subject: String,
    pub refs: Vec<RefLabel>,
    pub badges: Vec<Badge>,
}

impl Commit {
    pub fn short(&self) -> &str {
        &self.id[..7.min(self.id.len())]
    }
}

#[derive(Clone, Debug)]
pub enum SidebarRow {
    Section { key: &'static str, title: &'static str, icon: &'static str, count: usize, collapsed: bool },
    Folder { name: String, depth: usize },
    Branch { name: String, depth: usize, current: bool, remote: bool, ahead: usize },
    Worktree { branch: String, folder: Option<String>, current: bool, dirty: usize, ahead: usize },
    Note(&'static str),
    Link { title: &'static str, icon: &'static str },
}

pub struct Repo {
    pub name: String,
    pub path: PathBuf,
    pub head_branch: String,
    pub head_id: String,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub commits: Vec<Commit>,
    pub graph: Graph,
    pub on_head: HashSet<String>,
    pub locals: Vec<String>,
    pub remotes: Vec<String>,
    pub remote_names: Vec<String>,
    pub tags: usize,
    pub stashes: usize,
    /// Path, branch and number of uncommitted files.
    pub worktrees: Vec<(PathBuf, String, usize)>,
}

#[derive(Clone, Debug)]
pub struct FileChange {
    pub status: char,
    pub path: String,
}

#[derive(Clone, Debug)]
pub struct Details {
    pub body: String,
    pub files: Vec<FileChange>,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
        _ => String::new(),
    }
}

impl Repo {
    pub fn load(path: &Path, limit: usize) -> Repo {
        let top = git(path, &["rev-parse", "--show-toplevel"]);
        let path = if top.trim().is_empty() { path.to_path_buf() } else { PathBuf::from(top.trim()) };
        let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let head_branch = git(&path, &["rev-parse", "--abbrev-ref", "HEAD"]).trim().to_string();
        let head_id = git(&path, &["rev-parse", "HEAD"]).trim().to_string();
        let remote_names: Vec<String> = git(&path, &["remote"]).lines().map(str::to_string).collect();

        // The upstream, or else the same branch on the first remote (like
        // the Mac's push target).
        let upstream = {
            let u = git(&path, &["rev-parse", "--abbrev-ref", "@{upstream}"]);
            let u = u.trim().to_string();
            if !u.is_empty() {
                Some(u)
            } else {
                remote_names.first().map(|r| format!("{r}/{head_branch}")).filter(|cand| {
                    !git(&path, &["rev-parse", "--verify", "--quiet", &format!("refs/remotes/{cand}")]).trim().is_empty()
                })
            }
        };
        let (ahead, behind) = if let Some(up) = &upstream {
            let range = format!("HEAD...{up}");
            let c = git(&path, &["rev-list", "--left-right", "--count", &range]);
            let mut it = c.split_whitespace().map(|n| n.parse().unwrap_or(0));
            (it.next().unwrap_or(0), it.next().unwrap_or(0))
        } else {
            (0, 0)
        };

        let limit_arg = format!("--max-count={limit}");
        let log = git(
            &path,
            &[
                "log",
                "--date-order",
                "--branches",
                "--remotes",
                "--tags",
                "HEAD",
                &limit_arg,
                "--date=format-local:%d.%m.%Y, %H:%M|%e %b %y",
                "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%ad%x1f%s%x1f%D%x1e",
            ],
        );
        let mut commits: Vec<Commit> = Vec::new();
        for rec in log.split('\x1e') {
            let rec = rec.trim_start_matches('\n');
            if rec.is_empty() {
                continue;
            }
            let f: Vec<&str> = rec.split('\x1f').collect();
            if f.len() < 8 {
                continue;
            }
            let (stamp, short_date) = f[5].split_once('|').unwrap_or((f[5], f[5]));
            let refs = parse_refs(f[7], &remote_names);
            let badges = badges(&refs, &head_branch, &remote_names);
            commits.push(Commit {
                id: f[0].to_string(),
                parents: f[1].split_whitespace().map(str::to_string).collect(),
                author: f[2].to_string(),
                email: f[3].to_string(),
                time: f[4].parse().unwrap_or(0),
                stamp: stamp.trim().to_string(),
                short_date: short_date.trim().to_string(),
                subject: f[6].to_string(),
                refs,
                badges,
            });
        }
        let graph = graph::layout(&commits);

        let on_head: HashSet<String> =
            git(&path, &["rev-list", &limit_arg, "HEAD"]).lines().map(str::to_string).collect();

        let locals: Vec<String> =
            git(&path, &["for-each-ref", "--format=%(refname:short)", "refs/heads"]).lines().map(str::to_string).collect();
        let remotes: Vec<String> = git(&path, &["for-each-ref", "--format=%(refname:short)", "refs/remotes"])
            .lines()
            .filter(|r| !r.ends_with("/HEAD") && r.contains('/'))
            .map(str::to_string)
            .collect();
        let tags = git(&path, &["for-each-ref", "--format=x", "refs/tags"]).lines().count();
        let stashes = git(&path, &["stash", "list"]).lines().count();

        let mut worktrees = Vec::new();
        let mut current_path: Option<PathBuf> = None;
        for line in git(&path, &["worktree", "list", "--porcelain"]).lines() {
            if let Some(p) = line.strip_prefix("worktree ") {
                current_path = Some(PathBuf::from(p));
            } else if let Some(b) = line.strip_prefix("branch refs/heads/") {
                if let Some(p) = current_path.take() {
                    worktrees.push((p, b.to_string(), 0));
                }
            } else if line == "detached" {
                if let Some(p) = current_path.take() {
                    worktrees.push((p, "(detached)".into(), 0));
                }
            }
        }

        for wt in &mut worktrees {
            wt.2 = git(&wt.0, &["status", "--porcelain"]).lines().count();
        }

        Repo {
            name,
            path,
            head_branch,
            head_id,
            upstream,
            ahead,
            behind,
            commits,
            graph,
            on_head,
            locals,
            remotes,
            remote_names,
            tags,
            stashes,
            worktrees,
        }
    }

    pub fn details(&self, id: &str) -> Details {
        details(&self.path, id)
    }

    /// The sidebar as flat rows. `collapsed` holds section keys.
    pub fn sidebar(&self, collapsed: &HashSet<&'static str>) -> Vec<SidebarRow> {
        let mut out = Vec::new();

        let section = |out: &mut Vec<SidebarRow>, key, title, icon, count| {
            let c = collapsed.contains(key);
            out.push(SidebarRow::Section { key, title, icon, count, collapsed: c });
            !c
        };

        if section(&mut out, "local", "Local", "laptop", self.locals.len()) {
            tree(&mut out, &self.locals, 0, |name| SidebarRow::Branch {
                name: name.leaf.clone(),
                depth: name.depth,
                current: name.full == self.head_branch,
                remote: false,
                ahead: if name.full == self.head_branch { self.ahead } else { 0 },
            });
        }
        if section(&mut out, "remote", "Remote", "cloud", self.remotes.len()) {
            for remote in &self.remote_names {
                out.push(SidebarRow::Folder { name: remote.clone(), depth: 0 });
                let prefix = format!("{remote}/");
                let names: Vec<String> =
                    self.remotes.iter().filter_map(|r| r.strip_prefix(&prefix).map(str::to_string)).collect();
                tree(&mut out, &names, 1, |name| SidebarRow::Branch {
                    name: name.leaf.clone(),
                    depth: name.depth,
                    current: false,
                    remote: true,
                    ahead: 0,
                });
            }
        }
        if section(&mut out, "worktrees", "Worktrees", "layers", self.worktrees.len()) {
            for (i, (path, branch, dirty)) in self.worktrees.iter().enumerate() {
                let folder =
                    (i > 0).then(|| path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
                let current = path == &self.path;
                out.push(SidebarRow::Worktree {
                    branch: branch.clone(),
                    folder,
                    current,
                    dirty: *dirty,
                    ahead: if current { self.ahead } else { 0 },
                });
            }
        }
        if section(&mut out, "tasks", "Tasks", "list-todo", 0) {
            out.push(SidebarRow::Note("Nothing assigned to you"));
            out.push(SidebarRow::Link { title: "All Tasks…", icon: "kanban" });
        }
        if section(&mut out, "reviews", "Reviews", "message-square-text", 0) {
            out.push(SidebarRow::Note("No open reviews"));
            out.push(SidebarRow::Link { title: "All Reviews…", icon: "list" });
        }
        section(&mut out, "stashes", "Stashes", "archive", self.stashes);
        section(&mut out, "tags", "Tags", "tag", self.tags);
        out
    }
}

pub struct TreeName {
    pub full: String,
    pub leaf: String,
    pub depth: usize,
}

/// Groups `a/b/c` names into folders, one level per path segment.
fn tree(out: &mut Vec<SidebarRow>, names: &[String], base: usize, leaf: impl Fn(&TreeName) -> SidebarRow) {
    // Folders first (sorted), then plain names, like the Mac sidebar.
    let mut folders: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut plain: Vec<String> = Vec::new();
    for n in names {
        match n.split_once('/') {
            Some((dir, rest)) => folders.entry(dir.to_string()).or_default().push(rest.to_string()),
            None => plain.push(n.clone()),
        }
    }
    fn walk(
        out: &mut Vec<SidebarRow>,
        folders: BTreeMap<String, Vec<String>>,
        plain: Vec<String>,
        prefix: &str,
        depth: usize,
        leaf: &dyn Fn(&TreeName) -> SidebarRow,
    ) {
        for (dir, rest) in folders {
            out.push(SidebarRow::Folder { name: dir.clone(), depth });
            let mut sub_f: BTreeMap<String, Vec<String>> = BTreeMap::new();
            let mut sub_p = Vec::new();
            for r in rest {
                match r.split_once('/') {
                    Some((d, x)) => sub_f.entry(d.to_string()).or_default().push(x.to_string()),
                    None => sub_p.push(r),
                }
            }
            walk(out, sub_f, sub_p, &format!("{prefix}{dir}/"), depth + 1, leaf);
        }
        let mut plain = plain;
        plain.sort();
        for p in plain {
            out.push(leaf(&TreeName { full: format!("{prefix}{p}"), leaf: p, depth }));
        }
    }
    walk(out, folders, plain, "", base, &leaf);
}

fn parse_refs(decor: &str, remotes: &[String]) -> Vec<RefLabel> {
    let mut out = Vec::new();
    for part in decor.split(", ").map(str::trim).filter(|s| !s.is_empty()) {
        if part == "HEAD" || part.ends_with("/HEAD") {
            continue;
        }
        if let Some(b) = part.strip_prefix("HEAD -> ") {
            out.push(RefLabel { name: b.to_string(), kind: RefKind::Local });
        } else if let Some(t) = part.strip_prefix("tag: ") {
            out.push(RefLabel { name: t.to_string(), kind: RefKind::Tag });
        } else if remotes.iter().any(|r| part.starts_with(&format!("{r}/"))) {
            out.push(RefLabel { name: part.to_string(), kind: RefKind::Remote });
        } else {
            out.push(RefLabel { name: part.to_string(), kind: RefKind::Local });
        }
    }
    out
}

fn badges(refs: &[RefLabel], head: &str, remotes: &[String]) -> Vec<Badge> {
    let mut out: Vec<Badge> = Vec::new();
    for r in refs.iter().filter(|r| r.kind == RefKind::Local) {
        out.push(Badge { name: r.name.clone(), local: true, remote: false, tag: false, head: r.name == head });
    }
    for r in refs.iter().filter(|r| r.kind == RefKind::Remote) {
        let short = remotes
            .iter()
            .find_map(|rm| r.name.strip_prefix(&format!("{rm}/")))
            .unwrap_or(&r.name)
            .to_string();
        if let Some(b) = out.iter_mut().find(|b| b.local && b.name == short) {
            b.remote = true;
        } else {
            out.push(Badge { name: r.name.clone(), local: false, remote: true, tag: false, head: false });
        }
    }
    for r in refs.iter().filter(|r| r.kind == RefKind::Tag) {
        out.push(Badge { name: r.name.clone(), local: false, remote: false, tag: true, head: false });
    }
    // The checked-out branch first.
    out.sort_by_key(|b| !b.head);
    out
}

/// Message body and changed files of one commit. Runs git; call it off the
/// UI thread.
pub fn details(path: &Path, id: &str) -> Details {
    let body = git(path, &["show", "-s", "--format=%b", id]).trim().to_string();
    let files = git(path, &["show", "--format=", "--name-status", "--first-parent", "-M", id])
        .lines()
        .filter_map(|l| {
            let mut parts = l.split('\t');
            let st = parts.next()?.chars().next()?;
            let path = parts.last()?.to_string();
            Some(FileChange { status: st, path })
        })
        .collect();
    Details { body, files }
}

/// "now", "5m ago", "3h ago", "2d ago", then a short date.
pub fn relative(time: i64, short_date: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let s = now - time;
    if s < 60 {
        "now".into()
    } else if s < 3600 {
        format!("{}m ago", s / 60)
    } else if s < 86_400 {
        format!("{}h ago", s / 3600)
    } else if s < 7 * 86_400 {
        format!("{}d ago", s / 86_400)
    } else {
        short_date.to_string()
    }
}

/// Same as `String.initials` in GitCoworkCore/Names.swift.
pub fn initials(name: &str) -> String {
    let letters: String = name
        .split(|c| c == ' ' || c == '.' || c == '-' || c == '_')
        .filter(|p| !p.is_empty())
        .take(2)
        .filter_map(|p| p.chars().next())
        .flat_map(|c| c.to_uppercase())
        .collect();
    if letters.is_empty() { "?".into() } else { letters }
}

/// Same as `String.stableHash` in GitCoworkCore/Names.swift (FNV-1a), so a
/// person gets the same color as in the Mac app.
pub fn stable_hash(s: &str) -> usize {
    let mut h: u32 = 2_166_136_261;
    for b in s.bytes() {
        h = (h ^ b as u32).wrapping_mul(16_777_619);
    }
    (h % 10_000) as usize
}
