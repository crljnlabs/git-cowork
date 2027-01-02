//! WorkspaceColumn.swift: the left column of a workspace tab, its
//! repositories as a tree (folders › repositories › linked worktrees).
//! Clicking a repository or worktree shows it in this tab; the column (and
//! its state) belongs to the tab and stays while the next repository loads.

use git_cowork_core::exceptions::{self, Place};
use git_cowork_core::i18n::{tr, trf};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::workspace::{self as ws, Kind, Workspace, WorktreeInfo};

use super::menu::{MenuItem, sections};
use super::{HistoryView, icon, text};
use crate::external;
use crate::theme::{Palette, metrics as m};

/// Width limits (RepoWindow.Layout).
pub const MIN_WIDTH: f32 = 200.;
pub const MAX_WIDTH: f32 = 420.;

pub fn width() -> f32 {
    git_cowork_core::settings::current().workspace_width.clamp(MIN_WIDTH, MAX_WIDTH)
}

pub fn visible() -> bool {
    git_cowork_core::settings::current().workspace_visible
}

/// What a workspace tab knows about its workspace.
pub struct WorkspaceState {
    pub id: String,
    /// As last read from the workspaces file; None once it was deleted.
    pub workspace: Option<Workspace>,
    /// The folder the tab shows, as a real path.
    pub current: Option<String>,
    /// Picked in the tree and loading: marked in the tree already.
    pub pending: Option<String>,
    /// The folder shown when the user closed the repository around it.
    closed_around: Option<String>,
    worktrees: BTreeMap<String, Vec<String>>,
    missing: HashSet<String>,
    /// Changes and commits to push/pull of every checkout, as of the last reload.
    status: HashMap<String, WorktreeInfo>,
    /// Each repository's branches with commits to push, the same way.
    unpushed: HashMap<String, Vec<(String, usize)>>,
    _task: Option<Task<()>>,
}

impl WorkspaceState {
    /// Its worktrees and badges are read once its tab is selected (`reload`).
    pub fn new(id: String, current: Option<String>) -> Self {
        let workspace = ws::load().into_iter().find(|w| w.id == id);
        Self { id, workspace, current, pending: None, closed_around: None, worktrees: BTreeMap::new(), missing: HashSet::new(), status: HashMap::new(), unpushed: HashMap::new(), _task: None }
    }

    /// Only the workspace as saved, for a tab in the background.
    pub fn reread(&mut self, cx: &mut Context<Self>) {
        self.workspace = ws::load().into_iter().find(|w| w.id == self.id);
        cx.notify();
    }

    pub fn name(&self) -> Option<&str> {
        self.workspace.as_ref().map(|w| w.name.as_str())
    }

    /// Reads the workspace, its repositories' worktrees and which folders are
    /// gone again (worktrees come and go; another window may have changed it).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self._task = Some(cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move {
                    let w = ws::load().into_iter().find(|w| w.id == id);
                    let repos = w.as_ref().map(|w| w.repos.clone()).unwrap_or_default();
                    let worktrees: BTreeMap<String, Vec<String>> = repos.iter().map(|r| (r.clone(), ws::linked_worktrees(r))).collect();
                    let missing: HashSet<String> = repos.iter().filter(|r| !ws::exists(r)).cloned().collect();
                    (w, worktrees, missing)
                })
                .await;
            let (repos, checkouts) = this
                .update(cx, |this, cx| {
                    (this.workspace, this.worktrees, this.missing) = read;
                    cx.notify();
                    let present: Vec<String> = this.workspace.as_ref().map(|w| w.repos.iter().filter(|r| !this.missing.contains(*r)).cloned().collect()).unwrap_or_default();
                    let checkouts: Vec<String> = present.iter().cloned().chain(present.iter().flat_map(|r| this.worktrees.get(r).cloned().unwrap_or_default())).collect();
                    (present, checkouts)
                })
                .unwrap_or_default();
            // WorkspaceDisk.status / unpushed: read-only gits, a few at a time.
            let (status, unpushed) = cx.background_executor().spawn(async move { (ws::each(&checkouts, ws::status_of), ws::each(&repos, ws::unpushed_of)) }).await;
            this.update(cx, |this, cx| {
                this.status = status;
                this.unpushed = unpushed;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Changes the saved workspace (read again first) and shows the result.
    pub fn update(&mut self, change: impl FnOnce(&mut Workspace), cx: &mut Context<Self>) {
        let id = self.id.clone();
        let saved = save_workspaces(
            |all| {
                let w = all.iter_mut().find(|w| w.id == id)?;
                change(w);
                Some(w.clone())
            },
            cx,
        )
        .map(|(w, follow)| {
            report(follow, cx);
            w
        });
        let before = self.workspace.as_ref().map(|w| w.repos.clone());
        match saved {
            Ok(w) => self.workspace = w,
            Err(e) => eprintln!("could not save the workspace: {e}"),
        }
        // Worktrees and badges only change with the repositories (not when a
        // node opens or the name changes).
        if self.workspace.as_ref().map(|w| w.repos.clone()) != before {
            self.reload(cx);
        }
        cx.notify();
    }

    fn tree(&self) -> Vec<ws::Node> {
        let repos = self.workspace.as_ref().map(|w| w.repos.as_slice()).unwrap_or(&[]);
        ws::build(repos, &self.worktrees)
    }

    /// Whether the folder shown here (or being opened) is a worktree below `node`.
    fn holds_current(&self, id: &str) -> bool {
        let current = self.pending.as_ref().or(self.current.as_ref());
        current.is_some_and(|c| c != id && self.worktrees.get(id).is_some_and(|w| w.contains(c)))
    }

    /// Opens or closes a node. A repository opened only because its worktree
    /// is shown closes too, until another worktree is picked.
    fn toggle(&mut self, id: String, cx: &mut Context<Self>) {
        let current = self.pending.clone().or(self.current.clone());
        if self.holds_current(&id) && self.closed_around != current {
            self.closed_around = current;
            self.update(|w| w.toggled.retain(|t| *t != id), cx);
        } else {
            self.update(|w| w.toggle(&id), cx);
        }
    }

    fn is_open(&self, node: &ws::Node) -> bool {
        // The repository of the worktree shown here opens by itself, so the current row shows.
        if self.holds_current(&node.id) && self.closed_around.as_ref() != self.pending.as_ref().or(self.current.as_ref()) {
            return true;
        }
        let toggled = self.workspace.as_ref().is_some_and(|w| w.toggled.contains(&node.id));
        (node.kind == Kind::Folder) != toggled
    }

    fn collapsed(&self, nodes: &[ws::Node], out: &mut HashSet<String>) {
        for n in nodes.iter().filter(|n| !n.children.is_empty()) {
            if !self.is_open(n) {
                out.insert(n.id.clone());
            }
            self.collapsed(&n.children, out);
        }
    }
}

/// WorkspaceBranchBadge (PR #45): the branch a repository or worktree has
/// checked out, or the commit of a detached HEAD, tinted on the current row
/// (Theme.Tint.chip 0.15, Radius.badge 4). Nothing while the status isn't known.
pub(super) fn branch_badge(ix: usize, info: &WorktreeInfo, current: bool, p: &Palette) -> Option<Stateful<Div>> {
    // A stopped rebase: the branch it rebuilds, and what is going on.
    let rebasing = info.in_progress.as_ref().and_then(|op| Some((op.operation, op.branch.clone()?)));
    let detached = info.branch.is_none() && rebasing.is_none();
    let name = info.branch.clone().or_else(|| rebasing.as_ref().map(|(_, b)| b.clone())).or_else(|| info.detached_at.clone())?;
    let tip = match &rebasing {
        Some((op, _)) if info.branch.is_none() => format!("{}: {name}", trf("%@ in progress", &[&tr(op.title())])),
        _ if detached => trf("Detached HEAD at %@", &[&name]),
        _ => trf("On branch %@", &[&name]),
    };
    let tint = if current { p.accent } else { p.secondary };
    Some(
        div()
            .id(("ws-branch", ix))
            .flex()
            .flex_shrink(1.)
            .min_w(px(24.))
            .items_center()
            .gap(px(3.))
            .px(px(5.))
            .py(px(1.))
            .rounded(px(4.))
            .bg(crate::theme::alpha(tint, 0.15))
            .tooltip(super::help::help(tip, p.dark))
            .child(icon(if detached { "circle-dot" } else { "git-branch" }, 9., p.secondary))
            .child(text(name, 11., p.secondary).min_w_0().truncate()),
    )
}

/// WorktreeBadges: uncommitted changes (orange), then ↑ ahead ↓ behind.
pub(super) fn badges(ix: usize, info: &WorktreeInfo, unpushed: Option<&Vec<(String, usize)>>, p: &Palette) -> Div {
    let ahead = unpushed.map(|b| b.iter().map(|(_, n)| n).sum()).unwrap_or(info.ahead);
    let mut lines: Vec<String> = vec![];
    match unpushed {
        Some(branches) => lines.extend(branches.iter().map(|(name, n)| if *n == 1 { trf("%@: 1 commit to push", &[&name]) } else { trf("%@: %lld commits to push", &[&name, &n]) })),
        None if info.ahead > 0 => lines.push(if info.ahead == 1 { tr("1 commit to push").into() } else { trf("%lld commits to push", &[&info.ahead]) }),
        None => {}
    }
    if info.behind > 0 {
        lines.push(if info.behind == 1 { tr("1 commit to pull").into() } else { trf("%lld commits to pull", &[&info.behind]) });
    }
    let mut row = div().flex().flex_none().items_center().gap(px(4.));
    if info.changes > 0 {
        let n = info.changes;
        row = row.child(
            div()
                .id(("ws-changes", ix))
                .min_w(px(16.))
                .h(px(16.))
                .px(px(4.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(crate::theme::alpha(p.modified, 0.18))
                .tooltip(super::help::help(if n == 1 { tr("1 uncommitted change").to_string() } else { trf("%lld uncommitted changes", &[&n]) }, p.dark))
                .child(text(n.to_string(), 10., p.readable_tint(p.modified)).font_weight(FontWeight::SEMIBOLD)),
        );
    }
    if ahead > 0 || info.behind > 0 {
        let mut label = String::new();
        if ahead > 0 {
            label.push_str(&format!("↑{ahead}"));
        }
        if info.behind > 0 {
            if !label.is_empty() {
                label.push(' ');
            }
            label.push_str(&format!("↓{}", info.behind));
        }
        row = row.child(div().id(("ws-ahead", ix)).tooltip(super::help::help(lines.join("\n"), p.dark)).child(text(label, 11., p.secondary)));
    }
    row
}

fn symbol(kind: Kind) -> &'static str {
    match kind {
        Kind::Folder => "folder",
        Kind::Repo => "book",
        Kind::Worktree => "git-branch",
    }
}

fn tilde(path: &str) -> String {
    git_cowork_core::dirs::tilde(path)
}

/// Changes the exceptions in the user's git config, one change at a time,
/// with the workspaces as they are saved then. Runs git: not for the UI's
/// thread, apart from single clicks.
pub(super) fn with_exceptions<T>(f: impl FnOnce(&Place, &[Workspace]) -> Result<T, String>) -> Result<T, String> {
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    f(&Place::user(), &ws::load())
}

/// Saves a change to the workspaces. What one sets for its repositories (an
/// exception in the git config) follows those that came or went, in the
/// background: the task says what went wrong.
pub(super) fn save_workspaces<T>(change: impl FnOnce(&mut Vec<Workspace>) -> T, cx: &mut App) -> std::io::Result<(T, Task<Option<String>>)> {
    let (value, moved) = ws::update(|all| {
        let who = |all: &[Workspace]| all.iter().map(|w| (w.id.clone(), w.repos.clone())).collect::<Vec<_>>();
        let old = who(all);
        let value = change(all);
        (value, old != who(all))
    })?;
    let follow = if moved { cx.background_executor().spawn(async { with_exceptions(exceptions::apply).err() }) } else { Task::ready(None) };
    Ok((value, follow))
}

/// At the start: the name, email and accounts of workspaces saved by an
/// older version move into the git config.
pub fn move_identities(cx: &mut App) {
    let old = |w: &Workspace| !(w.user_name.is_empty() && w.user_email.is_empty() && w.accounts.is_empty());
    if !ws::load().iter().any(old) {
        return;
    }
    let move_all = || with_exceptions(|place, _| ws::update(|all| git_cowork_core::identity::move_into_exceptions(place, all)).map_err(|e| e.to_string())?);
    cx.background_executor()
        .spawn(async move {
            if let Err(e) = move_all() {
                eprintln!("could not move the workspaces' identity: {e}");
            }
        })
        .detach();
}

/// For changes with no place to show what went wrong afterwards.
pub(super) fn report(follow: Task<Option<String>>, cx: &mut App) {
    cx.background_executor()
        .spawn(async move {
            if let Some(e) = follow.await {
                eprintln!("could not update the exceptions in the git config: {e}");
            }
        })
        .detach();
}

/// What deleting a workspace does, for the question before it.
pub(super) fn deletes_what(id: &str) -> String {
    let list = tr("Only the list goes. The repositories stay where they are, and open tabs keep showing theirs.");
    if !exceptions::of_workspace(&Place::user(), id).entries.is_empty() { format!("{list} {}", tr("The name, email and accounts it gave them go too.")) } else { list.into() }
}

impl HistoryView {
    /// The column is drawn: a workspace tab with the workspace still saved and shown.
    pub(super) fn workspace_shown(&self, cx: &App) -> bool {
        visible() && self.workspace.as_ref().is_some_and(|w| w.read(cx).workspace.is_some())
    }

    /// Picked in the tree: shown in this tab, and opened first next time.
    pub(super) fn show_in_workspace(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(state) = self.workspace.clone() else { return };
        let shown = state.read(cx);
        if shown.pending.as_deref().or(shown.current.as_deref()) == Some(path.as_str()) {
            return;
        }
        state.update(cx, |s, cx| {
            s.pending = Some(path.clone());
            if s.workspace.as_ref().is_some_and(|w| w.repos.contains(&path)) {
                let p = path.clone();
                s.update(move |w| w.last_repo = Some(p), cx);
            }
            cx.notify();
        });
        cx.emit(super::tabs::TabEvent::ShowInWorkspace(PathBuf::from(path)));
    }

    fn toggle_workspace_node(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(state) = &self.workspace {
            state.update(cx, |s, cx| s.toggle(id, cx));
        }
    }

    fn workspace_row_menu(&self, node: &ws::Node, gone: bool, current: bool) -> Vec<MenuItem> {
        let path = node.id.clone();
        let item = |title: &str, enabled: bool, f: Box<dyn FnOnce(&mut HistoryView, &mut Window, &mut Context<HistoryView>)>| {
            if enabled { MenuItem::new(title, f) } else { MenuItem::disabled(title) }
        };
        let mut open = vec![];
        let mut outside = vec![];
        if node.kind != Kind::Folder {
            let (a, b, c, d) = (path.clone(), path.clone(), path.clone(), path.clone());
            open.push(item(tr("Open"), !gone && !current, Box::new(move |this, _, cx| this.show_in_workspace(a, cx))));
            open.push(item(tr("Open in New Tab"), !gone && !current, Box::new(move |_, _, cx| cx.emit(super::tabs::TabEvent::OpenInTab(PathBuf::from(b))))));
            outside.push(item(
                tr("Open in Terminal"),
                !gone,
                Box::new(move |this, _, cx| {
                    if let Err(e) = external::open_terminal(std::path::Path::new(&c)) {
                        this.inform(tr("Couldn't open a terminal").into(), e, cx);
                    }
                }),
            ));
            outside.push(item(
                tr("Open in Editor"),
                !gone,
                Box::new(move |this, _, cx| {
                    let p = std::path::Path::new(&d);
                    if let Err(e) = external::open_editor(p, p) {
                        this.inform(tr("Couldn't open an editor").into(), e, cx);
                    }
                }),
            ));
        }
        let e = path.clone();
        outside.push(item(
            tr("Show in Files"),
            !gone,
            Box::new(move |_, _, _| {
                let _ = external::open(&e);
            }),
        ));
        let mut remove = vec![];
        if node.kind == Kind::Repo {
            let r = path.clone();
            remove.push(MenuItem::new(tr("Remove from Workspace"), move |this, _, cx| {
                if let Some(state) = &this.workspace {
                    state.update(cx, |s, cx| s.update(|w| w.remove(&r), cx));
                }
            }));
        }
        sections(vec![open, outside, remove])
    }

    /// The column header's ⋯ menu (WorkspaceMenu).
    fn workspace_menu(&self, w: &Workspace) -> Vec<MenuItem> {
        let mut first = vec![MenuItem::new(tr("Add Repository…"), |this, _, cx| this.add_to_workspace(cx))];
        if w.scan_root.is_some() {
            first.push(MenuItem::new(tr("Scan Folder Again"), |this, _, cx| this.rescan_workspace(cx)));
        }
        let id = w.id.clone();
        first.push(MenuItem::new(tr("Edit Workspace…"), move |_, _, cx| cx.emit(super::tabs::TabEvent::EditWorkspace(Some(id), vec![]))));
        if let Some(root) = w.scan_root.clone() {
            first.push(MenuItem::new(tr("Show in Files"), move |_, _, _| {
                let _ = external::open(&root);
            }));
        }
        let (id, name) = (w.id.clone(), w.name.clone());
        let delete = vec![MenuItem::new(tr("Delete Workspace…"), move |this, _, cx| this.confirm_delete_workspace(id, name, cx))];
        sections(vec![first, delete])
    }

    /// WorkspaceActions.addRepository: repositories, or folders whose
    /// repositories are added (Settings' scan depth).
    fn add_to_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.workspace.clone() else { return };
        let pick = super::scan::pick_folders(cx, tr("Add"), true);
        let depth = git_cowork_core::settings::current().scan_depth;
        cx.spawn(async move |this, cx| {
            let Some(chosen) = pick.await else { return };
            let known = state.read_with(cx, |s, _| s.workspace.as_ref().map(|w| w.repos.clone()).unwrap_or_default());
            let ch = chosen.clone();
            let (found, new) = cx
                .background_executor()
                .spawn(async move {
                    let mut found: Vec<String> = vec![];
                    for folder in &ch {
                        let top = git_cowork_core::run::text(folder, &["rev-parse", "--show-toplevel"]);
                        if top.trim().is_empty() {
                            found.extend(ws::scan(&folder.to_string_lossy(), depth));
                        } else {
                            found.push(ws::real(top.trim()));
                        }
                    }
                    let new = ws::without_linked_worktrees(&found, &known, ws::main_worktree_of);
                    (found, new)
                })
                .await;
            this.update(cx, |this, cx| {
                let mut added = 0;
                state.update(cx, |s, cx| s.update(|w| added = w.add(&new), cx));
                this.name_exceptions(new, cx);
                let chosen: Vec<String> = chosen.iter().map(|p| tilde(&p.to_string_lossy())).collect();
                if found.is_empty() {
                    this.inform(tr("No git repositories found").into(), chosen.join("\n"), cx);
                } else if added == 0 {
                    this.inform(tr("Already in this workspace").into(), found.iter().map(|f| tilde(f)).collect::<Vec<_>>().join("\n"), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Names those just added that are set up differently by hand: what the
    /// workspace sets doesn't count there.
    fn name_exceptions(&mut self, added: Vec<String>, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.as_ref().and_then(|s| s.read(cx).workspace.clone()) else { return };
        let added: Vec<String> = added.into_iter().filter(|r| w.repos.contains(r)).collect();
        cx.spawn(async move |this, cx| {
            let own = cx.background_executor().spawn(async move { git_cowork_core::identity::keep_their_own(&Place::user(), &w.id, &added) }).await;
            this.update(cx, |this, cx| {
                if let Some(note) = super::dashboard::kept_note(&own) {
                    this.inform(tr("Identity not changed").into(), note, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// WorkspaceActions.rescan: new repositories in the folder it was made
    /// from, but not the ones removed from it by hand.
    fn rescan_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.workspace.clone() else { return };
        let Some(w) = state.read(cx).workspace.clone() else { return };
        let Some(root) = w.scan_root.clone() else { return };
        let depth = w.scan_depth.unwrap_or(git_cowork_core::settings::current().scan_depth);
        cx.spawn(async move |this, cx| {
            let (r, known) = (root.clone(), w.repos.clone());
            let found = cx.background_executor().spawn(async move { ws::without_linked_worktrees(&ws::scan(&r, depth), &known, ws::main_worktree_of) }).await;
            this.update(cx, |this, cx| {
                let mut added = 0;
                state.update(cx, |s, cx| s.update(|w| added = w.add_scanned(&found), cx));
                this.name_exceptions(found, cx);
                let title = match added {
                    0 => tr("No new repositories found").to_string(),
                    1 => tr("Added 1 repository").to_string(),
                    n => trf("Added %lld repositories", &[&n]),
                };
                this.inform(title, tilde(&root), cx);
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn confirm_delete_workspace(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        self.ask(
            trf("Delete the workspace %@?", &[&name]),
            deletes_what(&id),
            tr("Delete Workspace"),
            move |this, _, cx| {
                match save_workspaces(|all| all.retain(|w| w.id != id), cx) {
                    Ok(((), follow)) => report(follow, cx),
                    Err(e) => this.inform(tr("Couldn't delete the workspace").into(), e.to_string(), cx),
                }
                if let Some(state) = &this.workspace {
                    state.update(cx, |s, cx| s.reload(cx));
                }
                cx.emit(super::tabs::TabEvent::WorkspacesChanged);
            },
            cx,
        );
    }

    pub(super) fn workspace_column(&self, width: f32, p: &Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = self.workspace.clone() else { return div().into_any_element() };
        let s = state.read(cx);
        let Some(w) = s.workspace.clone() else { return div().into_any_element() };
        let tree = s.tree();
        let mut collapsed = HashSet::new();
        s.collapsed(&tree, &mut collapsed);
        let rows = ws::rows(&tree, &collapsed, 0);
        let current = s.pending.clone().or_else(|| s.current.clone());
        let missing = s.missing.clone();
        // The repository shown here counts live, the others as of the last reload.
        let mut status = s.status.clone();
        let here = ws::real(&self.repo.path.to_string_lossy());
        status.insert(here, WorktreeInfo::from_status(&self.repo.status));
        let unpushed = s.unpushed.clone();
        let show_branch = git_cowork_core::settings::current().workspace_show_branch;
        let open_flags: Vec<bool> = rows.iter().map(|r| s.is_open(&r.node)).collect();

        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(m::PANEL_HEADER))
            .px(px(12.))
            .border_b_1()
            .border_color(p.separator)
            .child(icon("layers", 14., p.secondary))
            .child(
                div()
                    .id("workspace-name")
                    .min_w_0()
                    .flex_1()
                    .child(text(w.name.clone(), 13., p.text).font_weight(FontWeight::MEDIUM).truncate())
                    .tooltip(super::help::help(w.scan_root.as_deref().map(tilde).unwrap_or_else(|| w.name.clone()), p.dark)),
            )
            .child(text(w.repos.len().to_string(), 11., p.secondary).font_weight(FontWeight::SEMIBOLD))
            .child(
                div()
                    .id("workspace-actions")
                    .p(px(2.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .tooltip(super::help::help(tr("Workspace actions"), p.dark))
                    .child(icon("circle-ellipsis", 15., p.secondary))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        let Some(w) = this.workspace.as_ref().and_then(|s| s.read(cx).workspace.clone()) else { return };
                        let items = this.workspace_menu(&w);
                        this.open_menu(point(ev.position().x - px(10.), ev.position().y + px(10.)), items, cx);
                    })),
            );

        let mut list = div().id("workspace-list").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().py(px(6.));
        if w.repos.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .pt(px(40.))
                    .px(px(16.))
                    .child(icon("layers", 22., p.tertiary))
                    .child(text(tr("No repositories yet"), 13., p.secondary).font_weight(FontWeight::MEDIUM))
                    .child(text(tr("Add a repository, or a folder to look for repositories in."), 11., p.tertiary)),
            );
        }
        for (ix, row) in rows.into_iter().enumerate() {
            let node = row.node.clone();
            let gone = missing.contains(&node.id);
            let is_current = current.as_deref() == Some(node.id.as_str());
            let has_children = row.has_children();
            let open = open_flags[ix];
            let selectable = node.kind != Kind::Folder && !gone;
            let (click_id, toggle_id, menu_node) = (node.id.clone(), node.id.clone(), node.clone());
            let is_folder = node.kind == Kind::Folder;
            let chevron = div()
                .id(("ws-chevron", ix))
                .w(px(14.))
                .flex_none()
                .flex()
                .justify_center()
                .when(has_children, |d| {
                    d.cursor_pointer().child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., p.secondary)).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_workspace_node(toggle_id.clone(), cx);
                    }))
                });
            let tip = if gone { trf("%@ is gone", &[&node.id]) } else { tilde(&node.id) };
            let color = if is_current { p.accent } else { p.secondary };
            // The branch beside the name only where a readable part of it
            // fits; else the row's help says it.
            let info = status.get(&node.id).filter(|_| show_branch && !is_folder && !gone);
            let inner = width - 16. - 12. - 16. * row.depth as f32;
            let name_w = super::text_width(&node.name, 13., FontWeight::SEMIBOLD, window).min(inner * 0.7);
            let counts = info.map_or(0., |i| if i.changes > 0 { 24. } else { 0. } + if i.ahead + i.behind > 0 { 28. } else { 0. });
            let badge = info.filter(|_| inner - 28. - 30. - name_w - counts >= 52.).and_then(|i| branch_badge(ix, i, is_current, p));
            let tip = match info.and_then(|i| i.branch.as_ref()) {
                Some(b) if badge.is_none() => format!("{tip}\n{}", trf("On branch %@", &[b])),
                _ => tip,
            };
            list = list.child(
                div()
                    .id(("ws-row", ix))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(m::ROW))
                    .mx(px(8.))
                    .pl(px(4. + 16. * row.depth as f32))
                    .pr(px(8.))
                    .rounded(px(5.))
                    .when(is_current, |d| d.bg(p.selection))
                    .when(!is_current && (selectable || is_folder), |d| d.cursor_pointer().hover(|s| s.bg(p.hover)))
                    .tooltip(super::help::help(tip, p.dark))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_folder {
                            this.toggle_workspace_node(click_id.clone(), cx);
                        } else if selectable {
                            this.show_in_workspace(click_id.clone(), cx);
                        }
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        let items = this.workspace_row_menu(&menu_node, gone, is_current);
                        this.open_menu(ev.position, items, cx);
                    }))
                    .child(chevron)
                    .child(icon(if gone { "triangle-alert" } else { symbol(node.kind) }, 14., color))
                    .child(
                        // The name stays readable; a long branch name is cut first.
                        text(node.name.clone(), 13., if gone { p.tertiary } else if is_current { p.text } else { p.text })
                            .when(is_current, |t| t.font_weight(FontWeight::SEMIBOLD))
                            .flex_shrink_0()
                            .max_w(relative(0.7))
                            .min_w_0()
                            .truncate(),
                    )
                    .children(badge)
                    .child(div().flex_1())
                    .when(node.kind != Kind::Folder && !gone, |d| {
                        // A repository's ↑ counts every branch with commits to push.
                        let branches = if node.kind == Kind::Repo { unpushed.get(&node.id) } else { None };
                        d.children(status.get(&node.id).map(|info| badges(ix, info, branches, p)))
                    }),
            );
        }

        div().flex().flex_col().h_full().bg(p.sidebar).child(header).child(list).into_any_element()
    }
}
