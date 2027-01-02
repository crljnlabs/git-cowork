//! Reads what the history view needs from a repository with the `git` CLI.
//! Prototype quality: synchronous, no error UI.

use crate::i18n::{tr, trf};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::status::{Area, FileChange, FileStatus, WorkingStatus};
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
#[derive(Clone, Debug, Default)]
pub struct Badge {
    pub name: String,
    pub local: bool,
    pub remote: bool,
    pub tag: bool,
    pub head: bool,
    /// Checked out in a linked worktree, not the main one
    /// (GraphBadge.inWorktree).
    pub worktree: bool,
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
    /// First line of the body (Commit.bodyPreview), may be empty.
    pub body: String,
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
    /// Sections that belong together (this app's own).
    Group { key: &'static str, title: &'static str, collapsed: bool },
    /// `highlight`: the count is shown as an accent badge (reviews waiting for me).
    Section { key: &'static str, title: &'static str, icon: &'static str, count: usize, collapsed: bool, highlight: bool },
    /// A folder of branch names; `remote` is set on a remote's own row.
    /// `id` is SidebarBuilder's ("folder:local/feature", "remote:origin",
    /// "folder:remote:origin/claude"); a `collapsed` one hides its rows.
    Folder { name: String, depth: usize, remote: Option<String>, id: String, collapsed: bool },
    /// `full` is the ref's short name: "feature/x" or "origin/feature/x".
    Branch { name: String, full: String, depth: usize, current: bool, remote: bool, ahead: usize },
    Worktree { branch: String, folder: Option<String>, current: bool, dirty: usize, ahead: usize, path: PathBuf },
    /// A submodule of this repository (this app's own).
    Submodule(crate::submodule::Submodule),
    /// In a submodule: the repository it belongs to, to go back up.
    Superproject { name: String, path: PathBuf },
    Stash { index: usize, label: String },
    Tag { name: String },
    Note(&'static str),
    /// `key` says where it goes: "board", "reviews".
    Link { title: &'static str, icon: &'static str, key: &'static str },
    /// A team member; `me` marks my own row.
    Person { member: crate::cowork::models::TeamMember, me: bool },
    /// One of my open tasks.
    Task(crate::cowork::models::CoworkTask),
    /// `waiting`: I'm a reviewer and haven't answered yet.
    Review { review: crate::cowork::models::ReviewRequest, waiting: bool },
    /// An open pull request and the CI of its head (SidebarPullRow).
    Pull { pull: crate::host::HostPull, ci: Option<crate::host::CIState> },
    /// A note that isn't fixed text (the host's error, say).
    Message(String),
}

/// The sidebar's sections, for Collapse All.
pub const SIDEBAR_SECTIONS: [&str; 10] = ["local", "remote", "worktrees", "pulls", "tasks", "reviews", "team", "submodules", "stashes", "tags"];

/// What the sidebar shows of the remote's host (HostStatus for SidebarBuilder).
#[derive(Clone, Debug)]
pub struct SidebarHost {
    pub state: SidebarHostState,
    pub pulls: Vec<crate::host::HostPull>,
    /// CI of each pull request's head commit.
    pub ci: HashMap<String, crate::host::CIState>,
    /// GitLab says "merge requests".
    pub gitlab: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SidebarHostState {
    Loading,
    Ready,
    SignedOut,
    Failed(String),
}

impl SidebarHost {
    fn row(&self, pull: &crate::host::HostPull) -> SidebarRow {
        SidebarRow::Pull { pull: pull.clone(), ci: self.ci.get(&pull.head_sha).copied() }
    }

    /// SidebarBuilder.pullRows.
    fn rows(&self) -> Vec<SidebarRow> {
        match &self.state {
            SidebarHostState::SignedOut => vec![SidebarRow::Link { title: tr("Sign In to See Them…"), icon: "circle-user", key: "signIn" }],
            SidebarHostState::Loading => vec![SidebarRow::Note(tr("Loading…"))],
            SidebarHostState::Failed(m) => vec![SidebarRow::Message(m.clone())],
            SidebarHostState::Ready if self.pulls.is_empty() => {
                vec![SidebarRow::Note(if self.gitlab { tr("No open merge requests") } else { tr("No open pull requests") })]
            }
            SidebarHostState::Ready => self.pulls.iter().map(|p| self.row(p)).collect(),
        }
    }
}

/// RepoModel.commitLimit: the history starts with this many commits…
pub const FIRST_COMMITS: usize = 2000;
/// …and loadMoreCommits adds this many when the table nears its end.
pub const MORE_COMMITS: usize = 3000;

/// Default: no repository, for a workspace tab that shows only its tree.
#[derive(Default)]
pub struct Repo {
    pub name: String,
    pub path: PathBuf,
    pub head_branch: String,
    pub head_id: String,
    /// Working copy of this worktree: files, upstream, ahead/behind.
    pub status: WorkingStatus,
    pub commits: Vec<Commit>,
    /// RepoModel.hasMoreCommits: the log stopped at the limit.
    pub has_more: bool,
    pub graph: Graph,
    pub on_head: HashSet<String>,
    pub locals: Vec<String>,
    pub remotes: Vec<String>,
    pub remote_names: Vec<String>,
    /// Each remote's fetch URL, from `git remote -v`.
    pub remote_urls: Vec<(String, String)>,
    /// Tag names, newest version first (SidebarItems.sortedTags).
    pub tags: Vec<String>,
    pub stashes: Vec<crate::stash::Stash>,
    pub worktrees: Vec<Worktree>,
    /// Local branches with target and upstream.
    pub branches: std::collections::HashMap<String, crate::branch::LocalBranch>,
    /// Its submodules, sorted by path.
    pub submodules: Vec<crate::submodule::Submodule>,
    /// The repository this one is a submodule of.
    pub superproject: Option<PathBuf>,
    /// Branches the user marked as main branches (cleanup::mark).
    pub main_branches: Vec<String>,
}

/// One entry of `git worktree list --porcelain` (Parsers.parseWorktrees),
/// plus its number of changed files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub is_bare: bool,
    pub is_locked: bool,
    pub is_prunable: bool,
    /// The first entry.
    pub is_main: bool,
    pub changes: usize,
    /// WorktreeInfo: commits to push and to pull on its branch.
    pub ahead: usize,
    pub behind: usize,
    /// Files with conflicts.
    pub conflicts: usize,
    /// A rebase, merge, cherry-pick or revert stopped in it.
    pub in_progress: Option<crate::status::InProgress>,
}

impl Worktree {
    /// The branch it has: the one checked out, or the one a stopped rebase
    /// is rebuilding (git keeps that for it too).
    pub fn branch_name(&self) -> Option<&str> {
        self.branch.as_deref().or_else(|| self.in_progress.as_ref()?.branch.as_deref())
    }

    /// Whether `branch` is this worktree's (see branch_name): no other
    /// worktree can check it out.
    pub fn holds(&self, branch: &str) -> bool {
        self.branch_name() == Some(branch)
    }

    /// sidebarFolderName: the folder to show next to the branch, shortened:
    /// "repo-fix-login" → "fix-login", ".codex/worktrees/fix/repo" → "fix".
    /// None for the main worktree (its name is the window's).
    pub fn folder_name(&self, repo_name: &str) -> Option<String> {
        if self.is_main {
            return None;
        }
        let mut name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if repo_name.is_empty() {
            return Some(name);
        }
        if name == repo_name {
            if let Some(parent) = self.path.parent().and_then(|p| p.file_name()) {
                name = parent.to_string_lossy().into_owned();
            }
        } else if let Some(rest) = name.strip_prefix(&format!("{repo_name}-")) {
            name = rest.to_string();
        }
        Some(name)
    }

    /// sidebarFolderLabel: `folder_name`, but None when it only repeats the
    /// branch name.
    pub fn folder_label(&self, repo_name: &str) -> Option<String> {
        let name = self.folder_name(repo_name)?;
        let Some(branch) = self.branch_name() else { return Some(name) };
        let letters = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
        let a = letters(&name);
        let b = letters(branch.rsplit('/').next().unwrap_or(branch));
        if a.is_empty() || b.contains(&a) || a.contains(&b) { None } else { Some(name) }
    }

    /// SidebarWorktreeRow.branchLabel: the branch, or "detached abc1234".
    /// A stopped rebase shows the branch it rebuilds.
    pub fn branch_label(&self) -> String {
        match (self.branch_name(), &self.head) {
            (Some(b), _) => b.to_string(),
            (None, Some(h)) => format!("detached {}", &h[..h.len().min(7)]),
            (None, None) => "detached".into(),
        }
    }
}

pub fn parse_worktrees(output: &str) -> Vec<Worktree> {
    let mut out: Vec<Worktree> = Vec::new();
    let mut cur: Option<Worktree> = None;
    let flush = |cur: &mut Option<Worktree>, out: &mut Vec<Worktree>| {
        if let Some(mut w) = cur.take() {
            w.is_main = out.is_empty();
            out.push(w);
        }
    };
    for line in output.split('\n') {
        if line.is_empty() {
            flush(&mut cur, &mut out);
        } else if let Some(p) = line.strip_prefix("worktree ") {
            flush(&mut cur, &mut out);
            cur = Some(Worktree { path: PathBuf::from(p), ..Default::default() });
        } else if let Some(w) = cur.as_mut() {
            if let Some(h) = line.strip_prefix("HEAD ") {
                w.head = Some(h.to_string());
            } else if let Some(b) = line.strip_prefix("branch ") {
                w.branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_string());
            } else if line == "bare" {
                w.is_bare = true;
            } else if line.starts_with("locked") {
                w.is_locked = true;
            } else if line.starts_with("prunable") {
                w.is_prunable = true;
            }
        }
    }
    flush(&mut cur, &mut out);
    out
}

#[derive(Clone, Debug)]
pub struct Details {
    pub body: String,
    pub files: Vec<FileChange>,
    /// AuthorBlock's "committed by %@, %@": name, email and stamp.
    pub committer: Option<(String, String, String)>,
}

/// Every git call goes through run.rs (the Mac's -c overrides and environment).
fn git(dir: &Path, args: &[&str]) -> String {
    crate::run::text(dir, args)
}

impl Repo {
    pub fn load(path: &Path, limit: usize) -> Repo {
        let top = git(path, &["rev-parse", "--show-toplevel"]);
        let path = if top.trim().is_empty() { path.to_path_buf() } else { PathBuf::from(top.trim()) };
        let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let limit_arg = format!("--max-count={limit}");

        // Every read below is independent of the others, so they run at once,
        // as RepoModel.refreshOnce does with async let, and as few as the Mac
        // makes: one for-each-ref for all refs, `remote -v` for the remotes,
        // HEAD from git status. Each git call is a process: a few ms on
        // Linux, ~50 ms on Windows.
        // Other worktrees on a detached HEAD: a stopped rebase keeps its new
        // commits only there. --ignore-missing: a HEAD whose commit is gone
        // must not empty the whole history.
        let detached = crate::status::detached_heads(&path);
        let (p, la) = (path.as_path(), limit_arg.as_str());
        let (remote_v, status, log, on_head_out, refs_out, stashes, worktree_out, (sub_read, superproject), main_branches) =
            std::thread::scope(|s| {
                // Nothing to run without a .gitmodules file or a .git file.
                let subs = s.spawn(|| (crate::submodule::read(p), crate::submodule::superproject(p)));
                let remote_v = s.spawn(|| git(p, &["remote", "-v"]));
                // Upstream and ahead/behind come from git status, like the
                // Mac's status bar ("No upstream" when there is none).
                let status = s.spawn(|| WorkingStatus::load(p));
                let log = s.spawn(|| {
                    let mut args = vec!["log", "--date-order", "--ignore-missing", "--branches", "--remotes", "--tags", "HEAD"];
                    args.extend(detached.iter().map(String::as_str));
                    args.extend([la, "--date=format-local:%d.%m.%Y, %H:%M|%e %b %y", "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%ad%x1f%s%x1f%D%x1f%b%x1e"]);
                    git(p, &args)
                });
                let on_head = s.spawn(|| git(p, &["rev-list", la, "HEAD"]));
                let refs = s.spawn(|| {
                    git(
                        p,
                        &[
                            "for-each-ref",
                            "--format=%(refname)%1f%(refname:short)%1f%(objectname)%1f%(upstream:short)%1f%(upstream:track)",
                            "refs/heads",
                            "refs/remotes",
                            "refs/tags",
                        ],
                    )
                });
                let stashes = s.spawn(|| crate::stash::load(p));
                let main_branches = s.spawn(|| crate::cleanup::marked(p));
                let worktrees = s.spawn(|| git(p, &["worktree", "list", "--porcelain"]));
                let j = |h: std::thread::ScopedJoinHandle<'_, String>| h.join().expect("git reader");
                (
                    j(remote_v),
                    status.join().expect("status reader"),
                    j(log),
                    j(on_head),
                    j(refs),
                    stashes.join().expect("stash reader"),
                    j(worktrees),
                    subs.join().expect("submodule reader"),
                    main_branches.join().expect("config reader"),
                )
            });
        // What `rev-parse --abbrev-ref HEAD` and `rev-parse HEAD` said: the
        // branch, or "HEAD" when detached; both empty before the first
        // commit (they fail then).
        let (head_branch, head_id) = match &status.head_oid {
            Some(oid) => (status.branch.clone().unwrap_or_else(|| "HEAD".to_string()), oid.clone()),
            None => (String::new(), String::new()),
        };
        let mut remote_names: Vec<String> = Vec::new();
        for name in remote_v.lines().filter_map(|l| l.split_once('\t').map(|(n, _)| n)) {
            if !remote_names.iter().any(|n| n == name) {
                remote_names.push(name.to_string());
            }
        }
        let remote_urls: Vec<(String, String)> = remote_v
            .lines()
            .filter_map(|l| l.strip_suffix(" (fetch)")?.split_once('\t').map(|(n, u)| (n.to_string(), u.to_string())))
            .collect();
        // refs/heads, refs/remotes, refs/tags: sorted by refname, so each
        // group in the order its own for-each-ref had.
        let (mut locals_short, mut remotes_short, mut tags_short) = (Vec::new(), Vec::new(), Vec::new());
        let mut branches = HashMap::new();
        for line in refs_out.lines() {
            let f: Vec<&str> = line.split('\u{1f}').collect();
            if f.len() != 5 {
                continue;
            }
            if f[0].starts_with("refs/heads/") {
                locals_short.push(f[1].to_string());
                let (name, b) = crate::branch::local_branch(&f[1..]);
                branches.insert(name, b);
            } else if f[0].starts_with("refs/remotes/") {
                remotes_short.push(f[1].to_string());
            } else if f[0].starts_with("refs/tags/") {
                tags_short.push(f[1].to_string());
            }
        }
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
                body: f.get(8).and_then(|b| b.lines().map(str::trim).find(|l| !l.is_empty())).unwrap_or("").to_string(),
                refs,
                badges,
            });
        }
        let graph = graph::layout(&commits);

        let on_head: HashSet<String> = on_head_out.lines().map(str::to_string).collect();

        let locals: Vec<String> = locals_short;
        let remotes: Vec<String> = remotes_short
            .iter()
            .filter(|r| !r.ends_with("/HEAD") && r.contains('/'))
            .cloned()
            .collect();
        let mut tags: Vec<String> = tags_short;
        tags.sort_by(|a, b| natural_cmp(b, a));

        let mut worktrees = parse_worktrees(&worktree_out);
        // In a submodule git names its git data (.git/modules/x, which has
        // core.worktree) as the main worktree, not the folder: that is this
        // checkout, or the history showed a second, phantom WIP row.
        if superproject.is_some() && !worktrees.iter().any(|w| w.path == path) {
            if let Some(main) = worktrees.iter_mut().find(|w| w.is_main && crate::submodule::is_git_dir(&w.path)) {
                main.path = path.clone();
            }
        }
        for wt in worktrees.iter_mut().filter(|w| !w.is_bare && !w.is_prunable) {
            wt.in_progress = crate::status::InProgress::read(&wt.path);
        }
        mark_worktree_badges(&mut commits, &worktrees);
        // RepoModel.name: the main checkout's folder, in a linked worktree too.
        let name = worktrees.iter().find(|w| w.is_main && !w.is_bare).and_then(|w| w.path.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or(name);
        // RepoModel.refreshWorktreeInfo: the other worktrees' changes, ahead
        // and behind, several at once and without -uall (an untracked folder
        // counts once, as on the Mac; only this worktree lists every file).
        let others: Vec<String> = worktrees
            .iter()
            .filter(|w| w.path != path && !w.is_bare && !w.is_prunable)
            .map(|w| w.path.to_string_lossy().into_owned())
            .collect();
        let infos = crate::workspace::each(&others, crate::workspace::status_of);
        for wt in &mut worktrees {
            (wt.changes, wt.ahead, wt.behind, wt.conflicts) = if wt.path == path {
                (status.change_count(), status.ahead, status.behind, status.conflicted.len())
            } else {
                infos.get(wt.path.to_string_lossy().as_ref()).map(|i| (i.changes, i.ahead, i.behind, i.conflicts)).unwrap_or((0, 0, 0, 0))
            };
        }

        let has_more = commits.len() >= limit;
        let submodules = crate::submodule::list(&path, sub_read, &status);
        Repo {
            has_more,
            name,
            path,
            head_branch,
            head_id,
            status,
            commits,
            graph,
            on_head,
            locals,
            remotes,
            remote_names,
            remote_urls,
            tags,
            stashes,
            worktrees,
            branches,
            submodules,
            superproject,
            main_branches,
        }
    }

    /// A fresh working-copy status of this worktree (after stage, unstage).
    pub fn set_status(&mut self, status: WorkingStatus) {
        let n = status.change_count();
        if let Some(wt) = self.worktrees.iter_mut().find(|w| w.path == self.path) {
            (wt.changes, wt.ahead, wt.behind, wt.conflicts) = (n, status.ahead, status.behind, status.conflicted.len());
        }
        crate::submodule::restate(&mut self.submodules, &self.path, &status);
        self.status = status;
    }

    pub fn details(&self, id: &str, parent: Option<&str>) -> Details {
        details(&self.path, id, parent)
    }

    /// Branches that exist both here and on a remote: the local names and the
    /// full remote ones ("origin/main"). An upstream counts under any name.
    pub fn on_both_sides(&self) -> (HashSet<&str>, HashSet<&str>) {
        let remotes: HashSet<&str> = self.remotes.iter().map(String::as_str).collect();
        let (mut local, mut remote) = (HashSet::new(), HashSet::new());
        for name in &self.locals {
            let same = self.remote_names.iter().map(|r| format!("{r}/{name}"));
            for full in same.chain(self.branches.get(name).and_then(|b| b.upstream.clone())) {
                if let Some(full) = remotes.get(full.as_str()) {
                    local.insert(name.as_str());
                    remote.insert(*full);
                }
            }
        }
        (local, remote)
    }

    /// Every folder of branches in the sidebar, by id; not the remotes.
    pub fn sidebar_folders(&self) -> Vec<String> {
        let rows = self.sidebar(&[], &HashSet::new(), &Default::default(), None);
        rows.into_iter().filter_map(|r| if let SidebarRow::Folder { id, remote: None, .. } = r { Some(id) } else { None }).collect()
    }

    /// The sidebar as flat rows. `collapsed` holds section and group keys,
    /// `folders` the ids of collapsed folders and remotes
    /// (SidebarBuilder.collapsed).
    pub fn sidebar(&self, collapsed: &[String], folders: &HashSet<String>, cowork: &crate::cowork::sidebar::SidebarCowork, host: Option<&SidebarHost>) -> Vec<SidebarRow> {
        let mut out = Vec::new();

        let section = |out: &mut Vec<SidebarRow>, key, title, icon, count: usize| {
            let c = collapsed.iter().any(|k| k == key);
            out.push(SidebarRow::Section { key, title, icon, count, collapsed: c, highlight: key == "reviews" && count > 0 });
            !c
        };
        let group = |out: &mut Vec<SidebarRow>, key, title| {
            let c = collapsed.iter().any(|k| k == key);
            out.push(SidebarRow::Group { key, title, collapsed: c });
            !c
        };

        if group(&mut out, "group:branches", tr("Branches")) {
            if section(&mut out, "local", tr("Local"), "laptop", self.locals.len()) {
                tree(&mut out, &self.locals, &self.main_branches, 0, "local", folders, |name| SidebarRow::Branch {
                    name: name.leaf.clone(),
                    full: name.full.clone(),
                    depth: name.depth,
                    current: name.full == self.head_branch,
                    remote: false,
                    ahead: if name.full == self.head_branch { self.status.ahead } else { 0 },
                });
            }
            if section(&mut out, "remote", tr("Remote"), "cloud", self.remotes.len()) {
                for remote in &self.remote_names {
                    let id = format!("remote:{remote}");
                    let closed = folders.contains(&id);
                    out.push(SidebarRow::Folder { name: remote.clone(), depth: 0, remote: Some(remote.clone()), id: id.clone(), collapsed: closed });
                    if closed {
                        continue;
                    }
                    let prefix = format!("{remote}/");
                    let names: Vec<String> =
                        self.remotes.iter().filter_map(|r| r.strip_prefix(&prefix).map(str::to_string)).collect();
                    tree(&mut out, &names, &self.main_branches, 1, &id, folders, |name| SidebarRow::Branch {
                        name: name.leaf.clone(),
                        full: format!("{prefix}{}", name.full),
                        depth: name.depth,
                        current: false,
                        remote: true,
                        ahead: 0,
                    });
                }
            }
            if section(&mut out, "worktrees", tr("Worktrees"), "layers", self.worktrees.iter().filter(|w| !w.is_bare).count()) {
                for wt in self.worktrees.iter().filter(|w| !w.is_bare) {
                    let current = wt.path == self.path;
                    out.push(SidebarRow::Worktree {
                        branch: wt.branch_label(),
                        folder: wt.folder_label(&self.name),
                        current,
                        dirty: wt.changes,
                        ahead: if current { self.status.ahead } else { 0 },
                        path: wt.path.clone(),
                    });
                }
            }
        }
        if group(&mut out, "group:team", tr("Teamwork")) {
            // Only for a remote on a host of known kind.
            if let Some(h) = host {
                // SidebarView: "Merge Requests" on GitLab.
                if section(&mut out, "pulls", if h.gitlab { tr("Merge Requests") } else { tr("Pull Requests") }, "git-pull-request", h.pulls.len()) {
                    out.extend(h.rows());
                }
            }
            if section(&mut out, "tasks", tr("Tasks"), "list-todo", cowork.tasks.len()) {
                out.extend(cowork.tasks.iter().cloned().map(SidebarRow::Task));
                if cowork.tasks.is_empty() {
                    out.push(SidebarRow::Note(tr("Nothing assigned to you")));
                }
                out.push(SidebarRow::Link { title: tr("All Tasks…"), icon: "kanban", key: "board" });
            }
            if section(&mut out, "reviews", tr("Reviews"), "message-square-text", cowork.waiting.len()) {
                out.extend(cowork.waiting.iter().map(|r| SidebarRow::Review { review: r.clone(), waiting: true }));
                out.extend(cowork.requested.iter().map(|r| SidebarRow::Review { review: r.clone(), waiting: false }));
                if cowork.waiting.is_empty() && cowork.requested.is_empty() {
                    out.push(SidebarRow::Note(tr("No open reviews")));
                }
                out.push(SidebarRow::Link { title: tr("All Reviews…"), icon: "list", key: "reviews" });
            }
            if section(&mut out, "team", tr("Team"), "users", cowork.people.len()) {
                out.extend(cowork.people.iter().map(|m| SidebarRow::Person { member: m.clone(), me: m.id() == cowork.me }));
                out.push(SidebarRow::Link { title: tr("Edit Team…"), icon: "pencil", key: "team" });
            }
        }
        if group(&mut out, "group:more", tr("More")) {
            // This app's own (the Mac has no submodules): always there, for its "+".
            if section(&mut out, "submodules", tr("Submodules"), "ship", self.submodules.len()) {
                out.extend(self.submodule_rows(|_| true));
            }
            if section(&mut out, "stashes", tr("Stashes"), "archive", self.stashes.len()) {
                for (index, s) in self.stashes.iter().enumerate() {
                    out.push(SidebarRow::Stash { index, label: s.message.clone() });
                }
            }
            if section(&mut out, "tags", tr("Tags"), "tag", self.tags.len()) {
                for t in &self.tags {
                    out.push(SidebarRow::Tag { name: t.clone() });
                }
            }
        }
        out
    }

    /// SidebarBuilder.totalCount: what "Viewing N" counts.
    pub fn sidebar_total(&self) -> usize {
        self.locals.len() + self.remotes.len() + self.tags.len() + self.worktrees.len() + self.submodules.len()
    }

    /// The Submodules section: the repository above (in a submodule), the
    /// submodules whose path or URL `keep` keeps, and Update Submodules
    /// while one of them isn't on its recorded commit.
    fn submodule_rows(&self, keep: impl Fn(&str) -> bool) -> Vec<SidebarRow> {
        let mut out = Vec::new();
        if let Some(top) = &self.superproject {
            let name = top.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if keep(&name) {
                out.push(SidebarRow::Superproject { name, path: top.clone() });
            }
        }
        let shown: Vec<&crate::submodule::Submodule> = self.submodules.iter().filter(|s| keep(&s.path) || keep(&s.url)).collect();
        if shown.iter().any(|s| s.needs_update()) {
            out.push(SidebarRow::Link { title: tr("Update Submodules"), icon: "refresh-cw", key: "submodulesUpdate" });
        }
        out.extend(shown.into_iter().cloned().map(SidebarRow::Submodule));
        out
    }

    /// SidebarBuilder.filtered: flat matches grouped by section, full names,
    /// no folders; headers can't collapse. Returns the rows and the number
    /// of matches (headers and notes don't count).
    pub fn sidebar_filtered(&self, query: &str, cowork: &crate::cowork::sidebar::SidebarCowork, host: Option<&SidebarHost>) -> (Vec<SidebarRow>, usize) {
        let q = query.to_lowercase();
        let m = |s: &str| s.to_lowercase().contains(&q);
        let by_name = |v: &[String]| {
            let mut v: Vec<String> = v.iter().filter(|n| m(n)).cloned().collect();
            v.sort_by_key(|n| n.to_lowercase());
            v
        };
        let branch = |name: &String, remote: bool| SidebarRow::Branch {
            name: name.clone(),
            full: name.clone(),
            depth: 0,
            current: !remote && *name == self.head_branch,
            remote,
            ahead: if !remote && *name == self.head_branch { self.status.ahead } else { 0 },
        };
        let repo_name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut groups: Vec<(&'static str, &'static str, &'static str, Vec<SidebarRow>)> = Vec::new();
        groups.push(("local", tr("Local"), "laptop", by_name(&self.locals).iter().map(|n| branch(n, false)).collect()));
        groups.push(("remote", tr("Remote"), "cloud", by_name(&self.remotes).iter().map(|n| branch(n, true)).collect()));
        groups.push((
            "worktrees",
            tr("Worktrees"),
            "layers",
            self.worktrees
                .iter()
                .filter(|w| !w.is_bare)
                .filter(|w| {
                    // Only what the row shows: every path shares words like the repo name.
                    let folder = (!w.is_main).then(|| w.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                    let short = folder.map(|f| f.strip_prefix(&format!("{repo_name}-")).map(str::to_string).unwrap_or(f));
                    m(w.branch_name().unwrap_or("")) || short.is_some_and(|f| m(&f))
                })
                .map(|wt| {
                    let current = wt.path == self.path;
                    SidebarRow::Worktree {
                        branch: wt.branch_label(),
                        folder: wt.folder_label(&self.name),
                        current,
                        dirty: wt.changes,
                        ahead: if current { self.status.ahead } else { 0 },
                        path: wt.path.clone(),
                    }
                })
                .collect(),
        ));
        groups.push((
            "submodules",
            tr("Submodules"),
            "ship",
            self.submodule_rows(m).into_iter().filter(|r| !matches!(r, SidebarRow::Link { .. })).collect(),
        ));
        if let Some(h) = host {
            let rows = h.pulls.iter().filter(|p| m(&p.title) || m(&p.branch) || m(&format!("#{}", p.number))).map(|p| h.row(p)).collect();
            groups.push(("pulls", if h.gitlab { tr("Merge Requests") } else { tr("Pull Requests") }, "git-pull-request", rows));
        }
        groups.push((
            "tasks",
            tr("Tasks"),
            "list-todo",
            cowork.tasks.iter().filter(|t| m(&t.title) || m(&t.id) || m(t.branch.as_deref().unwrap_or(""))).cloned().map(SidebarRow::Task).collect(),
        ));
        let review_rows = cowork
            .waiting
            .iter()
            .map(|r| (r, true))
            .chain(cowork.requested.iter().map(|r| (r, false)))
            .filter(|(r, _)| m(&r.branch) || m(&r.title))
            .map(|(r, waiting)| SidebarRow::Review { review: r.clone(), waiting })
            .collect();
        groups.push(("reviews", tr("Reviews"), "message-square-text", review_rows));
        groups.push((
            "stashes",
            tr("Stashes"),
            "archive",
            self.stashes.iter().enumerate().filter(|(_, s)| m(&s.message)).map(|(index, s)| SidebarRow::Stash { index, label: s.message.clone() }).collect(),
        ));
        groups.push(("tags", tr("Tags"), "tag", self.tags.iter().filter(|t| m(t)).map(|t| SidebarRow::Tag { name: t.clone() }).collect()));
        groups.push((
            "team",
            tr("Team"),
            "users",
            cowork
                .people
                .iter()
                .filter(|p| m(&p.name) || m(&p.handle) || m(&p.email))
                .map(|p| SidebarRow::Person { member: p.clone(), me: p.id() == cowork.me })
                .collect(),
        ));
        let mut out = Vec::new();
        let mut count = 0;
        for (key, title, icon, rows) in groups {
            if rows.is_empty() {
                continue;
            }
            count += rows.len();
            out.push(SidebarRow::Section { key, title, icon, count: rows.len(), collapsed: false, highlight: false });
            out.extend(rows);
        }
        if out.is_empty() {
            out.push(SidebarRow::Note(tr("No matches")));
        }
        (out, count)
    }
}

pub struct TreeName {
    pub full: String,
    pub leaf: String,
    pub depth: usize,
}

/// Groups `a/b/c` names into folders, one level per path segment. A folder's
/// id is "folder:" + `id_prefix` + its path (SidebarNode.build); the rows of
/// one in `collapsed` are left out. Long-lived branches (main, develop, the
/// ones `marked` so) come first (this app's own): the others start from them
/// and end in them.
fn tree(out: &mut Vec<SidebarRow>, names: &[String], marked: &[String], base: usize, id_prefix: &str, collapsed: &HashSet<String>, leaf: impl Fn(&TreeName) -> SidebarRow) {
    // Folders first (sorted), then plain names, like the Mac sidebar.
    let mut folders: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut plain: Vec<String> = Vec::new();
    for n in names {
        match n.split_once('/') {
            Some((dir, rest)) => folders.entry(dir.to_string()).or_default().push(rest.to_string()),
            None => plain.push(n.clone()),
        }
    }
    let (mut main, plain): (Vec<String>, Vec<String>) = plain.into_iter().partition(|n| crate::cleanup::main_position(n, marked).is_some());
    main.sort_by_key(|n| crate::cleanup::main_position(n, marked));
    for n in main {
        out.push(leaf(&TreeName { full: n.clone(), leaf: n, depth: base }));
    }
    #[allow(clippy::too_many_arguments)]
    fn walk(
        out: &mut Vec<SidebarRow>,
        folders: BTreeMap<String, Vec<String>>,
        plain: Vec<String>,
        prefix: &str,
        id_path: &str,
        collapsed: &HashSet<String>,
        depth: usize,
        leaf: &dyn Fn(&TreeName) -> SidebarRow,
    ) {
        for (dir, rest) in folders {
            let path = format!("{id_path}/{dir}");
            let id = format!("folder:{path}");
            let closed = collapsed.contains(&id);
            out.push(SidebarRow::Folder { name: dir.clone(), depth, remote: None, id, collapsed: closed });
            if closed {
                continue;
            }
            let mut sub_f: BTreeMap<String, Vec<String>> = BTreeMap::new();
            let mut sub_p = Vec::new();
            for r in rest {
                match r.split_once('/') {
                    Some((d, x)) => sub_f.entry(d.to_string()).or_default().push(x.to_string()),
                    None => sub_p.push(r),
                }
            }
            walk(out, sub_f, sub_p, &format!("{prefix}{dir}/"), &path, collapsed, depth + 1, leaf);
        }
        let mut plain = plain;
        plain.sort();
        for p in plain {
            out.push(leaf(&TreeName { full: format!("{prefix}{p}"), leaf: p, depth }));
        }
    }
    walk(out, folders, plain, "", id_prefix, collapsed, base, &leaf);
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

/// HistoryTable.worktreeBranches: a local branch checked out in a linked
/// worktree (not the main one) gets the worktree icon on its badge.
fn mark_worktree_badges(commits: &mut [Commit], worktrees: &[Worktree]) {
    let linked: HashSet<&str> = worktrees.iter().filter(|w| !w.is_main && !w.is_bare).filter_map(|w| w.branch_name()).collect();
    for b in commits.iter_mut().flat_map(|c| c.badges.iter_mut()) {
        b.worktree = b.local && linked.contains(b.name.as_str());
    }
}

fn badges(refs: &[RefLabel], head: &str, remotes: &[String]) -> Vec<Badge> {
    let mut out: Vec<Badge> = Vec::new();
    for r in refs.iter().filter(|r| r.kind == RefKind::Local) {
        out.push(Badge { name: r.name.clone(), local: true, head: r.name == head, ..Default::default() });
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
            out.push(Badge { name: r.name.clone(), remote: true, ..Default::default() });
        }
    }
    for r in refs.iter().filter(|r| r.kind == RefKind::Tag) {
        out.push(Badge { name: r.name.clone(), tag: true, ..Default::default() });
    }
    // The checked-out branch first.
    out.sort_by_key(|b| !b.head);
    out
}

/// Message body and changed files of one commit (against its first
/// parent, like RepoModel.changedFiles). Runs git; call it off the UI thread.
pub fn details(path: &Path, id: &str, parent: Option<&str>) -> Details {
    let head = git(path, &["show", "-s", "--date=format-local:%d.%m.%Y, %H:%M", "--format=%cn%x1f%ce%x1f%cd%x1f%b", id]);
    let mut f = head.splitn(4, '\x1f');
    let (name, email, stamp) = (f.next().unwrap_or("").to_string(), f.next().unwrap_or("").to_string(), f.next().unwrap_or("").to_string());
    let body = f.next().unwrap_or("").trim().to_string();
    let committer = (!name.is_empty() || !email.is_empty()).then_some((name, email, stamp));
    let mut args = vec!["diff-tree", "-r", "-z", "-M", "--name-status", "--no-commit-id"];
    match parent {
        Some(p) => args.extend([p, id]),
        None => args.extend(["--root", id]),
    }
    Details { body, files: parse_name_status(&git(path, &args)), committer }
}

/// `--name-status -z` output (Parsers.parseNameStatus).
pub fn parse_name_status(output: &str) -> Vec<FileChange> {
    let tokens: Vec<&str> = output.split('\0').filter(|t| !t.is_empty()).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let Some(c) = tokens[i].bytes().next() else { break };
        i += 1;
        if c == b'R' || c == b'C' {
            if i + 1 >= tokens.len() {
                break;
            }
            out.push(FileChange {
                path: tokens[i + 1].to_string(),
                old_path: Some(tokens[i].to_string()),
                status: FileStatus::from_code(c),
                area: Area::Staged,
            });
            i += 2;
        } else {
            if i >= tokens.len() {
                break;
            }
            out.push(FileChange { path: tokens[i].to_string(), old_path: None, status: FileStatus::from_code(c), area: Area::Staged });
            i += 1;
        }
    }
    out
}

/// "now", "5m ago", "3h ago", "2d ago", then a short date.
pub fn relative(time: i64, short_date: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let s = now - time;
    if s < 60 {
        tr("now").into()
    } else if s < 3600 {
        trf("%lldm ago", &[&(s / 60)])
    } else if s < 86_400 {
        trf("%lldh ago", &[&(s / 3600)])
    } else if s < 7 * 86_400 {
        trf("%lldd ago", &[&(s / 86_400)])
    } else {
        crate::i18n::short_date(short_date.trim())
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

/// Finder-like order (localizedStandardCompare): digit runs compare as
/// numbers, letters without case, so v0.10.0 sorts after v0.9.0.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n = String::new();
                while let Some(c) = x.peek().copied().filter(char::is_ascii_digit) {
                    n.push(c);
                    x.next();
                }
                let mut m = String::new();
                while let Some(d) = y.peek().copied().filter(char::is_ascii_digit) {
                    m.push(d);
                    y.next();
                }
                let (n, m) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
                let o = n.len().cmp(&m.len()).then_with(|| n.cmp(m));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

#[cfg(test)]
mod natural_tests {
    #[test]
    fn versions_sort_by_number() {
        let mut v = vec!["v0.9.0", "v0.10.1-beta", "v0.10.0", "v0.8.0"];
        v.sort_by(|a, b| super::natural_cmp(b, a));
        assert_eq!(v, ["v0.10.1-beta", "v0.10.0", "v0.9.0", "v0.8.0"]);
    }
}

#[cfg(test)]
mod worktree_label_tests {
    use super::{mark_worktree_badges, Badge, Commit, Worktree};

    fn wt(path: &str, branch: Option<&str>, main: bool) -> Worktree {
        Worktree { path: path.into(), branch: branch.map(str::to_string), head: Some("abcdef1234".into()), is_main: main, ..Default::default() }
    }

    #[test]
    fn badges_of_linked_worktrees_get_the_worktree_icon() {
        let badge = |name: &str, local: bool| Badge { name: name.into(), local, remote: !local, ..Default::default() };
        let mut commits = vec![Commit {
            id: "abc".into(),
            parents: vec![],
            author: String::new(),
            email: String::new(),
            time: 0,
            stamp: String::new(),
            short_date: String::new(),
            subject: String::new(),
            body: String::new(),
            refs: vec![],
            badges: vec![badge("main", true), badge("feature", true), badge("origin/fix", false), badge("other", true)],
        }];
        // The main worktree's branch has no icon; a remote badge never does.
        let worktrees = [wt("/w/app", Some("main"), true), wt("/w/app-feature", Some("feature"), false), wt("/w/app-fix", Some("origin/fix"), false), wt("/w/app-detached", None, false)];
        mark_worktree_badges(&mut commits, &worktrees);
        let marked: Vec<bool> = commits[0].badges.iter().map(|b| b.worktree).collect();
        assert_eq!(marked, [false, true, false, false]);
    }

    #[test]
    fn folder_names_and_labels() {
        assert_eq!(wt("/w/app", Some("main"), true).folder_name("app"), None);
        assert_eq!(wt("/w/app-fix-login", Some("claude/fix-login"), false).folder_name("app").as_deref(), Some("fix-login"));
        assert_eq!(wt("/h/.codex/worktrees/fix/app", Some("x"), false).folder_name("app").as_deref(), Some("fix"));
        // Only repeats the branch: no label.
        assert_eq!(wt("/w/app-fix-login", Some("claude/fix-login"), false).folder_label("app"), None);
        assert_eq!(wt("/w/app-CW-cd34-only", Some("CW-cd34-only-in-a"), false).folder_label("app"), None);
        assert_eq!(wt("/w/scratch", Some("feature/cache"), false).folder_label("app").as_deref(), Some("scratch"));
        assert_eq!(wt("/w/scratch", None, false).folder_label("app").as_deref(), Some("scratch"));
        assert_eq!(wt("/w/scratch", None, false).branch_label(), "detached abcdef1");
    }
}

#[cfg(test)]
mod place_tests {
    use super::Repo;

    #[test]
    fn a_branch_is_online_by_name_or_upstream() {
        let s = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let up = |u: &str| crate::branch::LocalBranch { upstream: Some(u.into()), ..Default::default() };
        let repo = Repo {
            locals: s(&["main", "mine", "renamed", "gone"]),
            remotes: s(&["origin/main", "origin/other", "origin/theirs"]),
            remote_names: s(&["origin"]),
            branches: [("renamed".to_string(), up("origin/other")), ("gone".to_string(), up("origin/gone"))].into(),
            ..Default::default()
        };
        let (local, remote) = repo.on_both_sides();
        assert_eq!(local, ["main", "renamed"].into());
        assert_eq!(remote, ["origin/main", "origin/other"].into());
    }
}

#[cfg(test)]
mod sidebar_tree_tests {
    use super::{tree, SidebarRow};
    use std::collections::HashSet;

    fn rows(names: &[&str], collapsed: &[&str]) -> Vec<String> {
        let names: Vec<String> = names.iter().map(|s| s.to_string()).collect();
        let collapsed: HashSet<String> = collapsed.iter().map(|s| s.to_string()).collect();
        let mut out = Vec::new();
        tree(&mut out, &names, &[], 0, "local", &collapsed, |n| SidebarRow::Note(if n.depth == 0 { "top" } else { "nested" }));
        out.iter()
            .map(|r| match r {
                SidebarRow::Folder { id, collapsed, .. } => format!("{id}{}", if *collapsed { " (closed)" } else { "" }),
                SidebarRow::Note(s) => s.to_string(),
                _ => unreachable!(),
            })
            .collect()
    }

    /// SidebarNode.build's ids: "folder:" + prefix + path.
    #[test]
    fn folders_have_the_mac_ids() {
        assert_eq!(rows(&["feature/a/x", "feature/b", "main"], &[]), ["top", "folder:local/feature", "folder:local/feature/a", "nested", "nested"]);
    }

    #[test]
    fn main_branches_come_first() {
        let names: Vec<String> = ["abc", "dev", "develop", "feature/main", "main", "work"].iter().map(|s| s.to_string()).collect();
        let mut out = Vec::new();
        let leaf = |n: &super::TreeName| SidebarRow::Tag { name: n.full.clone() };
        tree(&mut out, &names, &["work".to_string()], 0, "local", &HashSet::from(["folder:local/feature".to_string()]), leaf);
        let shown: Vec<&str> = out.iter().map(|r| match r { SidebarRow::Tag { name } | SidebarRow::Folder { name, .. } => name.as_str(), _ => "?" }).collect();
        assert_eq!(shown, ["main", "develop", "dev", "work", "feature", "abc"]);
    }

    /// SidebarBuilder.flatten: a collapsed folder keeps its row, not its children.
    #[test]
    fn a_collapsed_folder_hides_its_rows() {
        assert_eq!(rows(&["feature/a/x", "feature/b", "main"], &["folder:local/feature"]), ["top", "folder:local/feature (closed)"]);
        assert_eq!(rows(&["feature/a/x", "feature/b", "main"], &["folder:local/feature/a"]), ["top", "folder:local/feature", "folder:local/feature/a (closed)", "nested"]);
    }
}

#[cfg(test)]
mod load_tests {
    use super::*;
    use crate::run;

    /// What Repo::load read with one git call per value before it asked
    /// for all refs at once and took HEAD from git status.
    fn old_reads(p: &Path) -> (String, String, Vec<String>, Vec<String>, Vec<String>, Vec<String>, HashMap<String, crate::branch::LocalBranch>) {
        let t = |args: &[&str]| run::text(p, args);
        let names = |r: &str| t(&["for-each-ref", "--format=%(refname:short)", r]).lines().map(str::to_string).collect::<Vec<_>>();
        let remotes = names("refs/remotes").into_iter().filter(|r| !r.ends_with("/HEAD") && r.contains('/')).collect();
        let mut tags = names("refs/tags");
        tags.sort_by(|a, b| natural_cmp(b, a));
        (
            t(&["rev-parse", "--abbrev-ref", "HEAD"]).trim().to_string(),
            t(&["rev-parse", "HEAD"]).trim().to_string(),
            t(&["remote"]).lines().map(str::to_string).collect(),
            names("refs/heads"),
            remotes,
            tags,
            crate::branch::local_branches(p),
        )
    }

    fn check(p: &Path, what: &str) {
        let r = Repo::load(p, FIRST_COMMITS);
        let (head_branch, head_id, remote_names, locals, remotes, tags, branches) = old_reads(p);
        assert_eq!(r.head_branch, head_branch, "{what}: head_branch");
        assert_eq!(r.head_id, head_id, "{what}: head_id");
        assert_eq!(r.remote_names, remote_names, "{what}: remote_names");
        assert_eq!(r.locals, locals, "{what}: locals");
        assert_eq!(r.remotes, remotes, "{what}: remotes");
        assert_eq!(r.tags, tags, "{what}: tags");
        assert_eq!(r.branches, branches, "{what}: branches");
    }

    /// Same answers as the separate reads: an unborn branch, upstreams
    /// ahead and gone, a tag named like a branch (short name "heads/v1"),
    /// remote HEAD, two remotes, a detached HEAD.
    #[test]
    fn one_ref_read_gives_what_separate_reads_gave() {
        let base = std::env::temp_dir().join(format!("gc-load-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let g = |dir: &Path, args: &[&str]| run::run(dir, args, None).unwrap();
        let (bare, a) = (base.join("bare.git"), base.join("a"));
        g(&base, &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        g(&base, &["init", "-q", "-b", "main", a.to_str().unwrap()]);
        for (k, v) in [("user.name", "T"), ("user.email", "t@example.com"), ("commit.gpgsign", "false"), ("tag.gpgsign", "false")] {
            g(&a, &["config", k, v]);
        }
        check(&a, "unborn");
        std::fs::write(a.join("x.txt"), "1\n").unwrap();
        g(&a, &["add", "."]);
        g(&a, &["commit", "-qm", "one"]);
        g(&a, &["remote", "add", "origin", bare.to_str().unwrap()]);
        g(&a, &["remote", "add", "zz", bare.to_str().unwrap()]);
        g(&a, &["push", "-q", "-u", "origin", "main"]);
        g(&a, &["remote", "set-head", "origin", "main"]);
        g(&a, &["fetch", "-q", "zz"]);
        g(&a, &["branch", "v1"]);
        g(&a, &["tag", "v1"]);
        g(&a, &["tag", "v0.10.0"]);
        g(&a, &["tag", "v0.9.0"]);
        g(&a, &["branch", "gone", "--track", "origin/main"]);
        std::fs::write(a.join("x.txt"), "2\n").unwrap();
        g(&a, &["commit", "-qam", "two"]);
        check(&a, "ahead");
        g(&a, &["push", "-q", "origin", "main:tmp"]);
        g(&a, &["fetch", "-q", "origin"]);
        g(&a, &["branch", "-q", "--set-upstream-to", "origin/tmp", "gone"]);
        g(&a, &["push", "-q", "origin", "--delete", "tmp"]);
        g(&a, &["fetch", "-q", "--prune", "origin"]);
        check(&a, "upstream gone");
        g(&a, &["checkout", "-q", "--detach"]);
        check(&a, "detached");
        let _ = std::fs::remove_dir_all(&base);
    }
}
