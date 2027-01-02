//! Repo tabs (RepoTabBar.swift, RepoWindow.swift): every window holds tabs,
//! each showing a repository or the welcome screen. The strip sits on top,
//! above the toolbar, like the Mac's title row: one tab per repository, ×
//! on the selected or hovered tab, middle-click closes, "+" opens a new tab,
//! drag a tab onto another to move it there. Tabs can be put in named,
//! colored groups (git-cowork #58, `tab_groups`): a label before each group,
//! dragging moves tabs in and out.

use git_cowork_core::i18n::{tr, trf};
use std::cell::RefCell;
use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::git::Repo;
use git_cowork_core::session::TabTarget;
use git_cowork_core::tab_groups::{self, Group};
use gpui_kit::base::input::{Input, InputEvent, InputState};

use super::welcome::WelcomeView;
use super::{HistoryView, Start, icon, text};
use crate::theme::{self, Palette, alpha};

/// What a tab asks of its window.
pub enum TabEvent {
    /// Open this folder in a tab (the one showing it comes to the front).
    OpenInTab(PathBuf),
    /// Show this repository in the asking tab instead (a submodule, or the
    /// repository it belongs to).
    OpenHere(PathBuf),
    /// A welcome tab loaded a repository: show it here (a clone sheet: in a new tab).
    Loaded(RefCell<Option<Repo>>),
    /// The clone sheet over a repository was cancelled.
    Dismiss,
    /// "Clone Repository…" from a repository's menu: the sheet over this tab.
    ShowClone,
    /// "New Repository…" from a repository's menu: the sheet over this tab.
    ShowNewRepo,
    /// Picked in a workspace tab's tree: show it in this tab.
    ShowInWorkspace(PathBuf),
    /// Open the workspace (its tab comes to the front, or a new one).
    OpenWorkspace(String),
    /// The sheet for a workspace; None: a new one with these repositories.
    EditWorkspace(Option<String>, Vec<String>),
    /// A workspace was made, renamed or deleted: labels and lists change.
    WorkspacesChanged,
    /// This tab's worktree was removed elsewhere: show this main worktree
    /// (RepoWindow.openHere for a gone folder, git-cowork PR #55).
    LeaveVanished(PathBuf),
    /// A notification of this tab was clicked: this tab and its window to
    /// the front.
    Reveal,
}

actions!(tabs, [NewTab, CloseTab, NextTab, PreviousTab, ScanFolder, CloneRepository, NewRepository, ShowProjects, NewWorkspace]);

/// File › Open Workspace › a workspace (the menu bar and the ⋮ menu).
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = tabs, no_json)]
pub struct OpenWorkspaceById {
    pub id: String,
}

/// The search button's width with its gap, before the tabs.
const SEARCH_BUTTON: f32 = ROW_INSET + TAB_HEIGHT;
/// The ⋮ button's width with its gap, in the tab row of Linux and Windows.
const APP_BUTTON: f32 = TAB_HEIGHT + 6.;

/// Linux and Windows have no menu bar: the ⋮ button at the end of the tab
/// row has the app's items. GIT_COWORK_APP_BUTTON=1 shows it on a Mac too,
/// to see it there; =open also opens its menu at launch (screenshots).
fn app_button_shown() -> bool {
    !cfg!(target_os = "macos") || std::env::var_os("GIT_COWORK_APP_BUTTON").is_some()
}

pub fn bind_tab_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-p"), ShowProjects, Some("Tabs")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-n"), NewWorkspace, Some("Tabs")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-t"), NewTab, Some("Tabs")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-w"), CloseTab, Some("Tabs")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-tab"), NextTab, Some("Tabs")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-pagedown"), NextTab, Some("Tabs")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-tab"), PreviousTab, Some("Tabs")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-pageup"), PreviousTab, Some("Tabs")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-o"), ScanFolder, Some("Tabs")),
        // Clone Repository… (⇧⌘O) from any tab; the welcome screen has its own.
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-o"), CloneRepository, Some("Tabs")),
        // New Repository… (⌘N, this app's own) likewise.
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-n"), NewRepository, Some("Tabs")),
    ]);
}

/// The strip's height and a tab's (RepoTabStrip.height / tabHeight), measured on 01.
/// On macOS the strip is the title row, as high as AppKit's title bar.
pub const STRIP: f32 = if cfg!(target_os = "macos") { super::frame::MAC_TITLE_ROW } else { 28. };
/// Padding before the first tab.
pub(super) const ROW_INSET: f32 = 8.;
const TAB_HEIGHT: f32 = 24.;
const TAB_MIN: f32 = 72.;
const TAB_MAX: f32 = 220.;
const SPACING: f32 = 2.;
/// TabGroupLabel: its height, longest width, the square of a group without a name.
const LABEL_HEIGHT: f32 = 20.;
const LABEL_MAX: f32 = 140.;
const LABEL_DOT: f32 = 10.;

/// What the id of a workspace's own tab group starts with; the workspace's follows.
const WORKSPACE_GROUP: &str = "workspace-";

/// The workspace a repository is in; a linked worktree is where its repository is.
fn workspace_of(repo: &std::path::Path) -> Option<git_cowork_core::workspace::Workspace> {
    use git_cowork_core::workspace as ws;
    ws::sorted(ws::load()).into_iter().find(|w| holds(w, repo))
}

fn holds(w: &git_cowork_core::workspace::Workspace, repo: &std::path::Path) -> bool {
    use git_cowork_core::workspace as ws;
    let path = ws::real(&repo.to_string_lossy());
    let main = ws::main_worktree_of(&path);
    w.repos.iter().any(|r| *r == path || Some(r) == main.as_ref())
}

enum Content {
    Welcome(Entity<WelcomeView>),
    Repo(Entity<HistoryView>),
    /// A tab from the last session, loaded once it is selected (UnloadedTab).
    Unloaded(PathBuf),
}

struct Tab {
    /// Which tab this is: a plain and a workspace tab may show the same folder.
    id: u64,
    content: Content,
    /// A workspace tab: its tree, kept while the repository beside it changes.
    workspace: Option<Entity<super::workspace::WorkspaceState>>,
    /// The id of the tab group it is in.
    group: Option<String>,
    _subs: Vec<Subscription>,
}

static NEXT_TAB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Tab {
    fn new(
        content: Content,
        workspace: Option<Entity<super::workspace::WorkspaceState>>,
        subs: Vec<Subscription>,
    ) -> Self {
        Tab {
            id: NEXT_TAB.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            content,
            workspace,
            group: None,
            _subs: subs,
        }
    }

    /// What the session keeps of this tab; None for a welcome tab.
    fn target(&self, cx: &App) -> Option<TabTarget> {
        let workspace = self.workspace.as_ref().map(|w| w.read(cx)).filter(|w| w.workspace.is_some()).map(|w| w.id.clone());
        let t = TabTarget { path: self.path(cx), workspace };
        (!t.is_empty()).then_some(t)
    }

    /// The folder a repository tab shows; None for a welcome tab.
    fn path(&self, cx: &App) -> Option<PathBuf> {
        match &self.content {
            Content::Repo(v) => Some(v.read(cx)).filter(|v| !v.choosing()).map(|v| v.repo_path()),
            // A workspace tab waiting to show only its tree has no folder.
            Content::Unloaded(p) => Some(p.clone()).filter(|p| !p.as_os_str().is_empty()),
            Content::Welcome(_) => None,
        }
    }
}

/// Every window's tabs, for saving the session.
struct OpenWindows(Vec<WeakEntity<TabsView>>);
impl Global for OpenWindows {}

fn all_tabs(cx: &App) -> Vec<Entity<TabsView>> {
    cx.try_global::<OpenWindows>().map(|o| o.0.iter().filter_map(|w| w.upgrade()).collect()).unwrap_or_default()
}

/// Fetched in the background: every list and tree reads its status again.
pub(super) fn reload_projects(cx: &mut App) {
    for w in all_tabs(cx) {
        w.update(cx, |w, cx| w.reload_workspaces(cx));
    }
}

/// Every repository tab that has loaded, in every window (LiveRepos.models).
pub(super) fn open_history_views(cx: &App) -> Vec<Entity<HistoryView>> {
    all_tabs(cx)
        .iter()
        .flat_map(|t| t.read(cx).tabs.iter().filter_map(|tab| if let Content::Repo(v) = &tab.content { Some(v.clone()) } else { None }).collect::<Vec<_>>())
        .collect()
}

/// The folders of all tabs, loaded or not (OpenSession.openTargets).
pub(super) fn open_tab_paths(cx: &App) -> Vec<PathBuf> {
    all_tabs(cx).iter().flat_map(|t| t.read(cx).tabs.iter().filter_map(|tab| tab.path(cx)).collect::<Vec<_>>()).collect()
}

/// What the menu bar's icon can bring to the front.
#[cfg(target_os = "macos")]
#[derive(Clone, Debug, PartialEq)]
pub enum FromMenuBar {
    Projects,
    Repo(PathBuf),
    Workspace(String),
}

#[cfg(target_os = "macos")]
pub fn show_from_menu_bar(what: FromMenuBar, cx: &mut App) {
    let Some(tabs) = all_tabs(cx).into_iter().next_back() else { return };
    cx.with_window(tabs.entity_id(), |window, cx| {
        window.activate_window();
        tabs.update(cx, |t, cx| match what {
            FromMenuBar::Projects if t.projects.is_some() => {}
            FromMenuBar::Projects => t.show_projects(window, cx),
            FromMenuBar::Repo(path) => t.open_in_tab(path, None, window, cx),
            FromMenuBar::Workspace(id) => t.open_workspace(id, None, window, cx),
        });
    });
}

/// The overview's repositories: the workspaces' first, then the recent ones.
#[cfg(target_os = "macos")]
pub fn project_paths() -> Vec<String> {
    use git_cowork_core::workspace as ws;
    let recent = super::pickers::visible_recents();
    let mut seen = std::collections::HashSet::new();
    ws::sorted(ws::load()).into_iter().flat_map(|w| w.repos).chain(recent.iter().map(|p| ws::real(&p.to_string_lossy()))).filter(|p| seen.insert(p.clone())).collect()
}

/// A tab being dragged (its index), with what the pointer shows.
#[derive(Clone)]
struct DraggedTab {
    from: usize,
    label: SharedString,
}

impl Render for DraggedTab {
    /// Nothing: the strip draws the dragged tab itself, in the row.
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// RepoTabBar.Drag: a tab being dragged follows the pointer and the others
/// step aside (TabReorder), easing over 0.2 s like the Mac's .snappy.
#[derive(Clone)]
struct TabDrag {
    from: usize,
    /// Pointer x minus the tab's leading edge when the drag started.
    grab: f32,
    /// Each tab's leading x in the row when the drag started.
    slots: Vec<f32>,
    /// Pointer x in the row.
    x: f32,
    to: usize,
    /// The group it lands in if let go now (TabGroups.drop).
    group: Option<String>,
    /// The slot before `to`, and when `to` changed: the others ease between them.
    prev_to: usize,
    changed: std::time::Instant,
}

/// A group being dragged by its label (its id).
#[derive(Clone)]
struct DraggedGroup {
    id: String,
}

impl Render for DraggedGroup {
    /// Nothing: the strip draws the dragged group itself, in the row.
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A group dragged by its label: it follows the pointer with its tabs, and
/// the other tabs and groups step aside by its width, easing like a tab
/// (Chrome; the Mac app can't drag groups). It lands between them, never
/// inside another group.
#[derive(Clone)]
struct GroupDrag {
    id: String,
    /// Its unit (tab_groups::units).
    from: usize,
    /// Pointer x minus the label's leading edge when the drag started.
    grab: f32,
    /// Each unit's leading x and width with spacing, when the drag started.
    units: Vec<(f32, f32)>,
    /// Pointer x in the row.
    x: f32,
    to: usize,
    prev_to: usize,
    changed: std::time::Instant,
}

/// TabGroupEditor: name, colors, Ungroup and Close Group, under a group's label.
struct GroupEditor {
    id: String,
    at: Point<Pixels>,
    name: Entity<InputState>,
    _sub: Subscription,
}

const STEP_ASIDE: f32 = 0.2;

/// Under a tab (or a group's tabs) lifted by a drag.
fn lifted_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0., 0., 0., 0.18),
        offset: point(px(0.), px(1.)),
        blur_radius: px(4.),
        spread_radius: px(0.),
        inset: false,
    }]
}
/// Seconds the tabs take to widen once the mouse leaves the row.
const WIDEN: f32 = 0.18;

/// Linux, as in Chrome: while the mouse is over the tab row, closing a tab
/// or collapsing a group doesn't widen the others, so the next tab slides
/// under the mouse instead of everything moving; they take the room once
/// the mouse leaves the row. Narrower (a new tab, a group opened, a
/// smaller window) at once, or the row would overflow.
#[derive(Default)]
struct WidthHold {
    /// The tab width kept while the mouse is over the row.
    held: Option<f32>,
    /// The mouse left the row: the tabs widen from this width since then.
    widen: Option<(f32, std::time::Instant)>,
}

impl WidthHold {
    /// The tab width now, for the width that fits; true while it eases.
    fn width(&mut self, in_strip: bool, fit: f32, now: std::time::Instant) -> (f32, bool) {
        if in_strip {
            // Back over the row while they widen: held where they are.
            let shown = self.held.or_else(|| self.eased(fit, now)).unwrap_or(fit);
            self.held = Some(shown.min(fit));
            self.widen = None;
            return (shown.min(fit), false);
        }
        if let Some(from) = self.held.take()
            && from < fit
        {
            self.widen = Some((from, now));
        }
        match self.eased(fit, now) {
            Some(w) => (w, true),
            None => {
                self.widen = None;
                (fit, false)
            }
        }
    }

    /// The width on the way to `fit`, None once there.
    fn eased(&self, fit: f32, now: std::time::Instant) -> Option<f32> {
        let (from, since) = self.widen?;
        let t = (now.saturating_duration_since(since).as_secs_f32() / WIDEN).min(1.);
        (t < 1. && from < fit).then(|| from + (fit - from) * (1. - (1. - t).powi(3)))
    }
}

pub struct TabsView {
    tabs: Vec<Tab>,
    active: usize,
    force_dark: Option<bool>,
    hovered: Option<usize>,
    /// "Clone Repository…" or "New Repository…" from a repository tab: the
    /// sheet over the window.
    clone: Option<(Entity<WelcomeView>, Subscription)>,
    /// Close Tab / Close Other Tabs, for the tab at this index.
    menu: Option<(usize, Point<Pixels>)>,
    /// The ⋮ menu is open.
    app_menu: bool,
    /// Scan Folder…: the sheet over the window.
    scan: Option<(Entity<super::scan::ScanSheet>, Subscription)>,
    /// New or Edit Workspace…: the sheet over the window.
    edit: Option<(Entity<super::workspace_sheet::WorkspaceSheet>, Subscription)>,
    /// The project overview (⌘P) over the window.
    projects: Option<(Entity<super::dashboard::Dashboard>, Subscription)>,
    title: String,
    /// Left button went down on this tab at this x: where a drag starts.
    press: Option<(usize, f32)>,
    drag: Option<TabDrag>,
    /// Left button went down on this group's label at this x: where a group drag starts.
    group_press: Option<(String, f32)>,
    group_drag: Option<GroupDrag>,
    /// Tab width plus spacing, as last laid out.
    stride: f32,
    /// The mouse is over the tab row (or drags a tab).
    in_strip: bool,
    hold: WidthHold,
    /// Each tab's leading x in the row, as last laid out (labels take room too).
    slots: Vec<f32>,
    /// Each unit's (tab_groups::units) leading x and width with spacing, as last laid out.
    units: Vec<(f32, f32)>,
    /// This window's tab groups (a group belongs to one window).
    groups: Vec<Group>,
    /// The open group editor.
    editor: Option<GroupEditor>,
}

impl TabsView {
    /// The repository from the command line, among `others` (the saved tabs
    /// to reopen, in order; the repository's own folder among them is its place).
    pub fn with_repo(
        repo: Repo,
        others: Vec<TabTarget>,
        groups: Vec<tab_groups::Saved>,
        force_dark: Option<bool>,
        start: Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut v = Self::empty(force_dark);
        Self::register(window, cx);
        // --demo clone:URL: the clone sheet with URL typed in (snapshots).
        if let Some(url) = start.demo.as_deref().and_then(|d| d.strip_prefix("clone:")).map(str::to_string) {
            cx.defer_in(window, move |this, window, cx| this.show_clone_with(url, window, cx));
        }
        let here = Some(git_cowork_core::session::real(&repo.path));
        let tab = v.repo_tab(repo, start, None, window, cx);
        let mut tab = Some(tab);
        for t in git_cowork_core::session::one_per_folder(&others) {
            if t.path == here {
                if let Some(tab) = tab.take() {
                    v.active = v.tabs.len();
                    v.tabs.push(tab);
                    match t.workspace {
                        Some(id) => v.give_tree(v.active, &id, cx),
                        None => v.adopt(v.active, cx),
                    }
                }
            } else if let Some(t) = v.unloaded_tab(t, cx) {
                v.tabs.push(t);
            }
        }
        if let Some(t) = tab {
            v.active = v.tabs.len();
            v.tabs.push(t);
            v.adopt(v.active, cx);
        }
        v.restore_groups(&groups, cx);
        v.save_session(cx);
        v
    }

    pub fn with_welcome(force_dark: Option<bool>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut v = Self::empty(force_dark);
        Self::register(window, cx);
        let tab = v.welcome_tab(window, cx);
        v.tabs.push(tab);
        v
    }

    /// The last session's tabs; the selected one loads now, the others when picked.
    pub fn restore(
        session: git_cowork_core::session::Session,
        groups: Vec<tab_groups::Saved>,
        force_dark: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut v = Self::empty(force_dark);
        Self::register(window, cx);
        let mut active = 0;
        let same = |t: &TabTarget| session.selected.as_ref().is_some_and(|s| if s.path.is_some() { s.path == t.path } else { s == t });
        for t in git_cowork_core::session::one_per_folder(&session.tabs) {
            if same(&t) {
                active = v.tabs.len();
            }
            if let Some(tab) = v.unloaded_tab(t, cx) {
                v.tabs.push(tab);
            }
        }
        if v.tabs.is_empty() {
            let tab = v.welcome_tab(window, cx);
            v.tabs.push(tab);
        }
        v.restore_groups(&groups, cx);
        v.select(active.min(v.tabs.len() - 1), window, cx);
        v
    }

    /// The last session's groups, for the tabs reopened from it (by what they show).
    fn restore_groups(&mut self, saved: &[tab_groups::Saved], cx: &App) {
        let real = |t: &TabTarget| TabTarget {
            path: t.path.as_deref().map(git_cowork_core::session::real),
            workspace: t.workspace.clone(),
        };
        let (groups, members) = tab_groups::restored(saved);
        for tab in &mut self.tabs {
            let Some(target) = tab.target(cx).map(|t| real(&t)) else {
                continue;
            };
            tab.group = members
                .iter()
                .find(|(t, _)| real(t) == target)
                .map(|(_, g)| g.clone());
        }
        self.groups = groups;
        self.tidy_groups();
    }

    /// A tab from the session that loads once selected (UnloadedTab). A
    /// workspace tab without a folder starts at the workspace's start
    /// repository; None when there is nothing left to show.
    fn unloaded_tab(&mut self, t: TabTarget, cx: &mut Context<Self>) -> Option<Tab> {
        let Some(id) = t.workspace.or_else(|| t.path.as_deref().and_then(workspace_of).map(|w| w.id)) else {
            return t.path.map(|p| Tab::new(Content::Unloaded(p), None, vec![]));
        };
        let saved = git_cowork_core::workspace::load().into_iter().find(|w| w.id == id);
        let path = match (t.path, &saved) {
            (Some(p), _) => p,
            // Nothing to show beside the tree: it loads as the chooser.
            (None, Some(w)) => w.start_repo().filter(|r| git_cowork_core::workspace::exists(r)).map(PathBuf::from).unwrap_or_default(),
            (None, None) => return None,
        };
        // A deleted workspace: the repository alone.
        if saved.is_none() {
            return Some(Tab::new(Content::Unloaded(path), None, vec![]));
        }
        let current = (!path.as_os_str().is_empty()).then(|| git_cowork_core::workspace::real(&path.to_string_lossy()));
        let state = cx.new(|_| super::workspace::WorkspaceState::new(id, current));
        Some(Tab::new(Content::Unloaded(path), Some(state), vec![]))
    }

    fn empty(force_dark: Option<bool>) -> Self {
        Self {
            tabs: vec![],
            active: 0,
            force_dark,
            hovered: None,
            clone: None,
            menu: None,
            app_menu: std::env::var("GIT_COWORK_APP_BUTTON").as_deref() == Ok("open"),
            scan: None,
            edit: None,
            projects: None,
            title: String::new(),
            press: None,
            drag: None,
            group_press: None,
            group_drag: None,
            stride: 0.,
            in_strip: false,
            hold: WidthHold::default(),
            slots: vec![],
            units: vec![],
            groups: vec![],
            editor: None,
        }
    }

    /// Saves every window's repository tabs, this window's first (OpenSession.save).
    fn save_session(&self, cx: &mut Context<Self>) {
        // Saved whatever the setting says (OpenSession.save); only reopening asks it.
        let me = cx.entity_id();
        let mut session = git_cowork_core::session::Session::default();
        let mut groups: Vec<tab_groups::Saved> = vec![];
        let mut add = |tabs: &TabsView, cx: &App, front: bool| {
            let mut targets = vec![];
            let mut row = vec![];
            for (ix, t) in tabs.tabs.iter().enumerate() {
                let Some(target) = t.target(cx) else { continue };
                if session.tabs.contains(&target) {
                    continue;
                }
                if front && ix == tabs.active {
                    session.selected = Some(target.clone());
                }
                session.tabs.push(target.clone());
                targets.push(target);
                row.push(t.group.clone());
            }
            groups.extend(tab_groups::saved(&targets, &row, &tabs.groups));
        };
        add(self, cx, true);
        let others: Vec<Entity<TabsView>> = cx
            .try_global::<OpenWindows>()
            .map(|o| {
                o.0.iter()
                    .filter_map(|w| w.upgrade())
                    .filter(|e| e.entity_id() != me)
                    .collect()
            })
            .unwrap_or_default();
        for other in others {
            add(other.read(cx), cx, false);
        }
        if let Err(e) = git_cowork_core::session::save(&session) {
            eprintln!("could not save the open tabs: {e}");
        }
        // Kept with the tabs when closing the last window, as session::save does.
        if !session.tabs.is_empty()
            && let Err(e) = tab_groups::save(&groups)
        {
            eprintln!("could not save the tab groups: {e}");
        }
    }

    fn register(window: &mut Window, cx: &mut Context<Self>) {
        // A text field that went away with its panel leaves the keyboard to
        // nobody, and no shortcut would work until the next click.
        cx.on_focus_lost(window, |this, window, cx| {
            if this.projects.is_none() && this.scan.is_none() && this.edit.is_none() && this.clone.is_none() {
                this.focus_active(window, cx);
            }
        })
        .detach();
        let me = cx.weak_entity();
        if !cx.has_global::<OpenWindows>() {
            cx.set_global(OpenWindows(vec![]));
        }
        let list = &mut cx.global_mut::<OpenWindows>().0;
        list.retain(|w| w.upgrade().is_some());
        list.push(me);
    }

    fn repo_tab(&mut self, repo: Repo, start: Start, workspace: Option<Entity<super::workspace::WorkspaceState>>, window: &mut Window, cx: &mut Context<Self>) -> Tab {
        super::remember(&repo);
        let force_dark = self.force_dark;
        let ws = workspace.clone();
        let view = cx.new(|cx| {
            let mut v = HistoryView::new(repo, force_dark, start, window, cx);
            v.set_workspace(ws, cx);
            v
        });
        let mut subs = vec![cx.subscribe_in(&view, window, Self::on_tab_event), cx.observe(&view, |_, _, cx| cx.notify())];
        if let Some(w) = &workspace {
            subs.push(cx.observe(w, |_, _, cx| cx.notify()));
        }
        Tab::new(Content::Repo(view), workspace, subs)
    }

    fn welcome_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Tab {
        let force_dark = self.force_dark;
        let view = cx.new(|cx| WelcomeView::new(force_dark, window, cx));
        let subs = vec![cx.subscribe_in(&view, window, Self::on_tab_event)];
        Tab::new(Content::Welcome(view), None, subs)
    }

    /// RepoWindow.body: a tab with neither a workspace (deleted, here or in
    /// another window) nor a repository is the welcome screen.
    fn retire_gone_choosers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gone: Vec<usize> = (0..self.tabs.len())
            .filter(|&ix| {
                let t = &self.tabs[ix];
                let choosing = match &t.content {
                    Content::Repo(v) => v.read(cx).choosing(),
                    Content::Unloaded(p) => p.as_os_str().is_empty(),
                    Content::Welcome(_) => false,
                };
                choosing && t.workspace.as_ref().is_some_and(|w| w.read(cx).workspace.is_none())
            })
            .collect();
        if gone.is_empty() {
            return;
        }
        for ix in gone {
            let tab = self.welcome_tab(window, cx);
            self.replace_tab(ix, tab);
            if ix == self.active {
                self.focus_active(window, cx);
            }
        }
        self.save_session(cx);
    }

    /// A workspace tab with only its tree ("Choose a repository").
    fn chooser_tab(&mut self, ws: Entity<super::workspace::WorkspaceState>, window: &mut Window, cx: &mut Context<Self>) -> Tab {
        let force_dark = self.force_dark;
        let w = ws.clone();
        let view = cx.new(|cx| HistoryView::chooser(w, force_dark, window, cx));
        let subs = vec![cx.subscribe_in(&view, window, Self::on_tab_event), cx.observe(&view, |_, _, cx| cx.notify()), cx.observe(&ws, |_, _, cx| cx.notify())];
        Tab::new(Content::Repo(view), Some(ws), subs)
    }

    fn index_of(&self, id: EntityId) -> Option<usize> {
        self.tabs.iter().position(|t| match &t.content {
            Content::Welcome(v) => v.entity_id() == id,
            Content::Repo(v) => v.entity_id() == id,
            Content::Unloaded(_) => false,
        })
    }

    fn on_tab_event<V: 'static>(&mut self, source: &Entity<V>, e: &TabEvent, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.index_of(source.entity_id());
        match e {
            TabEvent::OpenInTab(path) => {
                let except = from.map(|ix| self.tabs[ix].id);
                self.open_in_tab(path.clone(), except, window, cx)
            }
            TabEvent::OpenHere(path) => {
                if let Some(ix) = from {
                    self.open_here(ix, path.clone(), window, cx);
                }
            }
            TabEvent::Reveal => {
                if let Some(ix) = from {
                    self.select(ix, window, cx);
                }
                window.activate_window();
            }
            TabEvent::Loaded(repo) => {
                let Some(repo) = repo.borrow_mut().take() else { return };
                let from_clone = self.clone.as_ref().is_some_and(|(c, _)| c.entity_id() == source.entity_id());
                if from_clone {
                    self.clone = None;
                }
                match from {
                    // A welcome tab becomes the repository.
                    Some(ix) if !from_clone => {
                        // Open already: that tab comes to the front instead.
                        if let Some(other) = self.tab_showing(&repo.path, None, cx) {
                            self.select(other, window, cx);
                            self.close(ix, window, cx);
                            return;
                        }
                        let ws = workspace_of(&repo.path);
                        let tab = self.repo_tab(repo, Start::default(), None, window, cx);
                        let at = self.put_tab(Some(ix), tab, ws, cx);
                        self.select(at, window, cx);
                    }
                    _ => self.add_repo_tab(repo, None, window, cx),
                }
            }
            TabEvent::Dismiss => {
                self.clone = None;
                self.focus_active(window, cx);
                cx.notify();
            }
            TabEvent::ShowClone => self.show_clone(window, cx),
            TabEvent::ShowNewRepo => self.show_new_repo(window, cx),
            TabEvent::ShowInWorkspace(path) => {
                if let Some(ix) = from {
                    // One tab per repository: the one it has comes to the front.
                    if let Some(other) = self.tab_showing(path, Some(self.tabs[ix].id), cx) {
                        if let Some(ws) = self.tabs[ix].workspace.clone() {
                            ws.update(cx, |w, _| w.pending = None);
                            let id = ws.read(cx).id.clone();
                            self.give_tree(other, &id, cx);
                        }
                        self.select(other, window, cx);
                        return;
                    }
                    self.show_in_workspace(ix, path.clone(), window, cx);
                }
            }
            TabEvent::OpenWorkspace(id) => self.open_workspace(id.clone(), from, window, cx),
            TabEvent::EditWorkspace(id, repos) => self.edit_workspace(id.clone(), repos.clone(), window, cx),
            TabEvent::WorkspacesChanged => self.workspaces_changed(cx),
            TabEvent::LeaveVanished(main) => {
                let Some(ix) = from else { return };
                let except = Some(self.tabs[ix].id);
                match self.tab_showing(main, except, cx) {
                    // Open elsewhere: that tab comes to the front unless this
                    // one is in the background; this one closes either way.
                    Some(other) => {
                        if ix == self.active {
                            self.select(other, window, cx);
                        }
                        self.close(ix, window, cx);
                        self.save_session(cx);
                    }
                    // A workspace tab switches itself, like a click in its tree.
                    None if self.tabs[ix].workspace.is_some() => self.show_in_workspace(ix, main.clone(), window, cx),
                    None => {
                        if let Content::Repo(v) = &self.tabs[ix].content {
                            let main = main.clone();
                            v.update(cx, |v, cx| v.open_worktree_here(main, cx));
                        }
                    }
                }
            }
        }
    }

    /// File › Scan Folder…: pick a folder, then the sheet (RepoWindow.chooseScanFolder).
    fn choose_scan_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick = super::scan::pick_folders(cx, tr("Scan"), false);
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = pick.await else { return };
            let Some(folder) = paths.into_iter().next() else { return };
            this.update_in(cx, |this, window, cx| this.start_scan(folder, window, cx)).ok();
        })
        .detach();
    }

    fn start_scan(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let force_dark = self.force_dark;
        let sheet = cx.new(|cx| super::scan::ScanSheet::new(folder.to_string_lossy().into_owned(), force_dark, window, cx));
        let sub = cx.subscribe_in(&sheet, window, |this, _, e: &super::scan::ScanEvent, window, cx| {
            this.scan = None;
            match e {
                super::scan::ScanEvent::Open(id) => {
                    let active = this.active;
                    this.open_workspace(id.clone(), Some(active), window, cx);
                    this.workspaces_changed(cx);
                }
                super::scan::ScanEvent::Cancel => this.focus_active(window, cx),
            }
            cx.notify();
        });
        self.scan = Some((sheet, sub));
        cx.notify();
    }

    /// New or Edit Workspace…: the sheet, over whatever is shown.
    fn edit_workspace(&mut self, id: Option<String>, repos: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        use super::workspace_sheet::{WorkspaceEvent, WorkspaceSheet};
        let force_dark = self.force_dark;
        let sheet = cx.new(|cx| WorkspaceSheet::new(id, repos, force_dark, window, cx));
        let sub = cx.subscribe_in(&sheet, window, |this, _, e: &WorkspaceEvent, window, cx| {
            this.edit = None;
            this.focus_active(window, cx);
            // Cancelled after an error it may be saved all the same.
            let (WorkspaceEvent::Saved | WorkspaceEvent::Cancel) = e;
            this.workspaces_changed(cx);
            cx.notify();
        });
        self.edit = Some((sheet, sub));
        cx.notify();
    }

    /// Projects (⌘P): over the tab, and again to close. The start page has
    /// them already: there the search gets the focus.
    fn show_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use super::dashboard::{Dashboard, DashboardEvent};
        // One sheet at a time.
        if self.scan.is_some() || self.clone.is_some() || self.edit.is_some() {
            return;
        }
        if self.projects.take().is_some() {
            self.focus_active(window, cx);
            cx.notify();
            return;
        }
        if let Some(Content::Welcome(v)) = self.tabs.get(self.active).map(|t| &t.content) {
            v.update(cx, |v, cx| v.focus_projects(window, cx));
            return;
        }
        let force_dark = self.force_dark;
        let view = cx.new(|cx| Dashboard::new(true, force_dark, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, e: &DashboardEvent, window, cx| {
            if let DashboardEvent::WorkspacesChanged = e {
                this.workspaces_changed(cx);
                return;
            }
            this.projects = None;
            this.focus_active(window, cx);
            match e {
                DashboardEvent::Open(path) => this.open_in_tab(path.clone(), None, window, cx),
                DashboardEvent::OpenWorkspace(id) => this.open_workspace(id.clone(), None, window, cx),
                DashboardEvent::EditWorkspace(id, repos) => this.edit_workspace(id.clone(), repos.clone(), window, cx),
                DashboardEvent::WorkspacesChanged | DashboardEvent::Close => {}
            }
            cx.notify();
        });
        self.projects = Some((view, sub));
        cx.notify();
    }

    /// Lists and trees show the workspaces as saved now, in every window.
    fn workspaces_changed(&mut self, cx: &mut Context<Self>) {
        crate::app_menu::refresh(cx);
        let windows: Vec<Entity<TabsView>> = cx.try_global::<OpenWindows>().map(|o| o.0.iter().filter_map(|w| w.upgrade()).collect()).unwrap_or_default();
        for w in windows {
            if w.entity_id() == cx.entity_id() {
                self.reload_workspaces(cx);
            } else {
                w.update(cx, |w, cx| w.reload_workspaces(cx));
            }
        }
    }

    fn reload_workspaces(&mut self, cx: &mut Context<Self>) {
        self.follow_workspaces(cx);
        // Their tab groups are called and colored like them.
        for w in git_cowork_core::workspace::load() {
            if let Some(g) = self.groups.iter_mut().find(|g| g.id.strip_prefix(WORKSPACE_GROUP) == Some(w.id.as_str())) {
                (g.title, g.color) = (w.name, w.color);
            }
        }
        for (ix, t) in self.tabs.iter().enumerate() {
            if let Content::Welcome(v) = &t.content {
                v.update(cx, |v, cx| v.reload_workspaces(cx));
            }
            if let Some(w) = &t.workspace {
                // The others read their badges once they are selected.
                w.update(cx, |w, cx| if ix == self.active { w.reload(cx) } else { w.reread(cx) });
            }
        }
        if let Some((d, _)) = &self.projects {
            d.update(cx, |d, cx| d.reload(cx));
        }
        cx.notify();
    }

    /// RepoWindow.showInWorkspace: the tab's repository changes, the tree stays.
    fn show_in_workspace(&mut self, ix: usize, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.tabs.get(ix).and_then(|t| t.workspace.clone()) else { return };
        cx.spawn_in(window, async move |this, cx| {
            let p = path.clone();
            let repo = cx.background_executor().spawn(async move { Repo::load(&p, git_cowork_core::git::FIRST_COMMITS) }).await;
            this.update_in(cx, |this, window, cx| {
                // Still the same tab, and still wanting this folder.
                let Some(ix) = this.tabs.iter().position(|t| t.workspace.as_ref().is_some_and(|w| w.entity_id() == ws.entity_id())) else { return };
                if ws.read(cx).pending.as_deref() != Some(path.to_string_lossy().as_ref()) {
                    return;
                }
                ws.update(cx, |w, cx| {
                    w.current = w.pending.take();
                    w.reload(cx);
                });
                let tab = this.repo_tab(repo, Start { select_wip: true, ..Default::default() }, Some(ws.clone()), window, cx);
                this.replace_tab(ix, tab);
                if ix == this.active {
                    this.focus_active(window, cx);
                }
                this.save_session(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens a workspace (this app's own; the Mac has one tab for all of it):
    /// each of its repositories gets a tab with the tree beside it, in the
    /// workspace's tab group. One that is open already keeps its tab. They
    /// load once they are selected. The first goes into `from` if that is an
    /// empty tab.
    pub fn open_workspace(&mut self, id: String, from: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        use git_cowork_core::workspace as ws;
        let open = self.tabs.iter().position(|t| t.workspace.as_ref().is_some_and(|w| w.read(cx).id == id));
        let Some(w) = ws::load().into_iter().find(|w| w.id == id) else {
            if let Some(ix) = open {
                self.select(ix, window, cx);
            }
            return;
        };
        let mut from = from.filter(|ix| matches!(self.tabs.get(*ix).map(|t| &t.content), Some(Content::Welcome(_))));
        let there: Vec<String> = w.repos.iter().filter(|r| ws::exists(r)).cloned().collect();
        // The one shown last, else the first.
        let Some(front) = w.start_repo().map(str::to_string).filter(|r| there.contains(r)).or_else(|| there.first().cloned()) else {
            // Only the tree ("Choose a repository"), to pick or add one.
            let at = open.unwrap_or_else(|| {
                let state = cx.new(|_| super::workspace::WorkspaceState::new(id, None));
                let tab = self.chooser_tab(state, window, cx);
                self.put_tab(from, tab, Some(w), cx)
            });
            self.select(at, window, cx);
            return;
        };
        let mut last: Option<u64> = None;
        for r in &there {
            let path = PathBuf::from(r);
            if let Some(ix) = self.tab_showing(&path, None, cx) {
                self.give_tree(ix, &id, cx);
                continue;
            }
            let state = cx.new(|_| super::workspace::WorkspaceState::new(id.clone(), Some(r.clone())));
            let mut tab = Tab::new(Content::Unloaded(path), Some(state), vec![]);
            let at = match last.and_then(|l| self.tabs.iter().position(|t| t.id == l)) {
                Some(before) => {
                    tab.group = self.tabs[before].group.clone();
                    self.tabs.insert(before + 1, tab);
                    before + 1
                }
                None => self.put_tab(from.take(), tab, Some(w.clone()), cx),
            };
            last = Some(self.tabs[at].id);
        }
        self.gather(&w, cx);
        if let Some(ix) = self.tab_showing(std::path::Path::new(&front), None, cx) {
            self.select(ix, window, cx);
        }
    }

    /// Shows the workspace's tree beside a repository's tab that has none.
    fn give_tree(&mut self, ix: usize, id: &str, cx: &mut Context<Self>) {
        let current = self.tabs[ix].path(cx).map(|p| git_cowork_core::workspace::real(&p.to_string_lossy()));
        let tab = &mut self.tabs[ix];
        if tab.workspace.is_some() || current.is_none() {
            return;
        }
        let state = cx.new(|_| super::workspace::WorkspaceState::new(id.to_string(), current));
        if let Content::Repo(v) = &tab.content {
            v.update(cx, |v, cx| v.set_workspace(Some(state.clone()), cx));
            tab._subs.push(cx.observe(&state, |_, _, cx| cx.notify()));
        }
        tab.workspace = Some(state);
    }

    /// The workspace's list beside a tab whose repository is in one.
    fn adopt(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(w) = self.tabs[ix].path(cx).and_then(|p| workspace_of(&p)) {
            self.give_tree(ix, &w.id, cx);
        }
    }

    /// A repository was added to a workspace, taken out or moved to another
    /// one: its tab changes its list and its group along with it. Comes
    /// before the lists are read again: they still know what was in them.
    fn follow_workspaces(&mut self, cx: &mut Context<Self>) {
        let all = git_cowork_core::workspace::load();
        let active = self.tabs.get(self.active).map(|t| t.id);
        let mut joined = vec![];
        for id in self.tabs.iter().map(|t| t.id).collect::<Vec<_>>() {
            let Some(mut ix) = self.tabs.iter().position(|t| t.id == id) else { continue };
            let Some(path) = self.tabs[ix].path(cx).filter(|p| !p.as_os_str().is_empty()) else { continue };
            if let Some(old) = self.tabs[ix].workspace.as_ref().and_then(|w| w.read(cx).workspace.clone()) {
                // Deleted as a whole, or a submodule shown in its tab: stays.
                let out = all.iter().find(|w| w.id == old.id).is_some_and(|new| holds(&old, &path) && !holds(new, &path));
                if !out {
                    continue;
                }
                if self.tabs[ix].group.as_deref().and_then(|g| g.strip_prefix(WORKSPACE_GROUP)) == Some(old.id.as_str()) {
                    let to = tab_groups::index_leaving_group(ix, &self.group_row());
                    let mut tab = self.tabs.remove(ix);
                    tab.group = None;
                    self.tabs.insert(to, tab);
                    ix = to;
                }
                self.tabs[ix].workspace = None;
                if let Content::Repo(v) = &self.tabs[ix].content {
                    v.update(cx, |v, cx| v.set_workspace(None, cx));
                }
            }
            self.adopt(ix, cx);
            if self.tabs[ix].group.is_none()
                && let Some(w) = workspace_of(&path).filter(|w| !joined.contains(w))
            {
                joined.push(w);
            }
        }
        if let Some(ix) = active.and_then(|id| self.tabs.iter().position(|t| t.id == id)) {
            self.active = ix;
        }
        for w in joined {
            self.gather(&w, cx);
        }
        self.tidy_groups();
    }

    /// Brings the workspace's tabs that are in no group into its own, made
    /// if there is none. Returns the group's id.
    fn gather(&mut self, w: &git_cowork_core::workspace::Workspace, cx: &App) -> String {
        let id = format!("{WORKSPACE_GROUP}{}", w.id);
        let active = self.tabs.get(self.active).map(|t| t.id);
        // By id: moving one shifts the others.
        let mates: Vec<u64> = self.tabs.iter().filter(|t| t.group.is_none() && t.path(cx).is_some_and(|p| holds(w, &p))).map(|t| t.id).collect();
        for mate in mates {
            let Some(ix) = self.tabs.iter().position(|t| t.id == mate) else { continue };
            let mut mate = self.tabs.remove(ix);
            let to = tab_groups::place(&self.group_row(), ix, Some(&id));
            mate.group = Some(id.clone());
            self.tabs.insert(to, mate);
        }
        if let Some(ix) = self.tabs.iter().position(|t| Some(t.id) == active) {
            self.active = ix;
        }
        if !self.groups.iter().any(|g| g.id == id) && self.tabs.iter().any(|t| t.group.as_ref() == Some(&id)) {
            self.groups.push(Group { id: id.clone(), title: w.name.clone(), color: w.color, collapsed: false });
        }
        id
    }

    /// Puts a tab next to the selected one, or in the place of the empty tab
    /// `replace`, into the tab group of its workspace, made if there is none
    /// (this app's own). Beside a tab in a group the user made it joins that
    /// one instead, as every new tab does. Returns where it is; the caller
    /// selects it.
    fn put_tab(&mut self, replace: Option<usize>, mut tab: Tab, ws: Option<git_cowork_core::workspace::Workspace>, cx: &mut Context<Self>) -> usize {
        let tree = ws.as_ref().map(|w| w.id.clone());
        let (at, beside) = match replace {
            Some(ix) => {
                let old = self.tabs.remove(ix);
                tab.id = old.id;
                (ix, old.group)
            }
            None => {
                let at = (self.active + 1).min(self.tabs.len());
                (at, tab_groups::group_for_new_tab(at, &self.group_row()))
            }
        };
        tab.group = match beside.clone().filter(|g| !g.starts_with(WORKSPACE_GROUP)) {
            Some(own) => Some(own),
            None => ws.map(|w| {
                let id = format!("{WORKSPACE_GROUP}{}", w.id);
                if !self.groups.iter().any(|g| g.id == id) {
                    // Its tabs that are open already come along.
                    self.gather(&w, cx);
                    if !self.groups.iter().any(|g| g.id == id) {
                        self.groups.push(Group { id: id.clone(), title: w.name, color: w.color, collapsed: false });
                    }
                }
                id
            }),
        };
        let at = if tab.group == beside { at } else { tab_groups::place(&self.group_row(), at, tab.group.as_deref()) };
        self.tabs.insert(at, tab);
        // However it was opened: the list can be shown beside it.
        if let Some(id) = tree {
            self.give_tree(at, &id, cx);
        }
        self.tidy_groups();
        at
    }

    /// Puts `tab` in the place of the tab at `ix`, which it continues.
    fn replace_tab(&mut self, ix: usize, mut tab: Tab) {
        tab.id = self.tabs[ix].id;
        tab.group = self.tabs[ix].group.take();
        self.tabs[ix] = tab;
    }

    /// Puts a new tab at `at`: it joins the group of the tab on its left
    /// (TabGroups.groupForNewTab), so a tab opened next to a grouped tab is
    /// in that group too. Not in a workspace's: an empty tab is none of its
    /// repositories, so it goes behind them.
    fn insert_tab(&mut self, at: usize, mut tab: Tab) -> usize {
        tab.group = tab_groups::group_for_new_tab(at, &self.group_row()).filter(|g| !g.starts_with(WORKSPACE_GROUP));
        let at = if tab.group.is_none() { tab_groups::place(&self.group_row(), at, None) } else { at };
        self.tabs.insert(at, tab);
        at
    }

    /// The group of each tab, in order.
    fn group_row(&self) -> Vec<Option<String>> {
        self.tabs.iter().map(|t| t.group.clone()).collect()
    }

    /// The groups that show only their label.
    fn collapsed(&self) -> Vec<String> {
        self.groups.iter().filter(|g| g.collapsed).map(|g| g.id.clone()).collect()
    }

    /// Whether tab `ix` is hidden in a collapsed group.
    fn hidden(&self, ix: usize) -> bool {
        tab_groups::hidden(&self.group_row(), &self.collapsed(), ix)
    }

    /// Shows the tabs of `ix`'s group again, if it was collapsed.
    fn expand_group_of(&mut self, ix: usize) -> bool {
        let Some(id) = self.tabs.get(ix).and_then(|t| t.group.clone()) else { return false };
        match self.groups.iter_mut().find(|g| g.id == id && g.collapsed) {
            Some(g) => {
                g.collapsed = false;
                true
            }
            None => false,
        }
    }

    /// The next tab from `ix` in `step`'s direction that isn't hidden.
    fn next_shown(&self, ix: usize, step: isize) -> usize {
        let n = self.tabs.len() as isize;
        let mut i = ix as isize;
        for _ in 0..n {
            i = (i + step).rem_euclid(n);
            if !self.hidden(i as usize) {
                return i as usize;
            }
        }
        ix
    }

    /// Clicking a group's label (Chrome; the Mac opens the editor there):
    /// collapsed, only the label shows. The selected tab can't hide: the
    /// nearest tab outside the group, right first, is selected instead;
    /// with none outside, the group stays open.
    fn toggle_group(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gi) = self.groups.iter().position(|g| g.id == id) else { return };
        if self.groups[gi].collapsed {
            self.groups[gi].collapsed = false;
        } else {
            let inside = |t: &Tab| t.group.as_deref() == Some(id);
            if self.tabs.get(self.active).is_some_and(inside) {
                let others = |range: Box<dyn Iterator<Item = usize>>| {
                    range.into_iter().find(|&i| !inside(&self.tabs[i]) && !self.hidden(i))
                };
                let right = others(Box::new(self.active + 1..self.tabs.len()));
                let left = others(Box::new((0..self.active).rev()));
                let Some(to) = right.or(left) else { return };
                self.groups[gi].collapsed = true;
                self.editor = None;
                self.select(to, window, cx);
            } else {
                self.groups[gi].collapsed = true;
            }
        }
        self.editor = None;
        self.groups_changed(cx);
    }

    /// Keeps every group in one piece and forgets groups without tabs.
    fn tidy_groups(&mut self) {
        let row = tab_groups::contiguous(&self.group_row());
        for (tab, group) in self.tabs.iter_mut().zip(row) {
            tab.group = group;
        }
        let used: Vec<String> = self.tabs.iter().filter_map(|t| t.group.clone()).collect();
        self.groups.retain(|g| used.contains(&g.id));
        if self.editor.as_ref().is_some_and(|e| !used.contains(&e.id)) {
            self.editor = None;
        }
    }

    /// A submodule or the repository above it in tab `ix`: a new view for
    /// it, with its own tasks, remotes and watcher (open_worktree_here keeps
    /// those, as worktrees share them). A workspace tab keeps its tree.
    fn open_here(&mut self, ix: usize, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        if let Some(ws) = tab.workspace.clone() {
            ws.update(cx, |w, _| w.pending = Some(path.to_string_lossy().into_owned()));
            self.show_in_workspace(ix, path, window, cx);
            return;
        }
        let id = tab.id;
        cx.spawn_in(window, async move |this, cx| {
            let repo = cx.background_executor().spawn(async move { Repo::load(&path, git_cowork_core::git::FIRST_COMMITS) }).await;
            this.update_in(cx, |this, window, cx| {
                let Some(ix) = this.tabs.iter().position(|t| t.id == id) else { return };
                let tab = this.repo_tab(repo, Start { select_wip: true, ..Default::default() }, None, window, cx);
                this.replace_tab(ix, tab);
                if ix == this.active {
                    this.focus_active(window, cx);
                }
                this.save_session(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// RepoWindow.openTab: another tab already showing `path` (of either
    /// kind) comes to the front, otherwise a new one next to this opens it.
    /// `except` is the asking tab, which never counts.
    fn open_in_tab(&mut self, path: PathBuf, except: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tab_showing(&path, except, cx) {
            self.select(ix, window, cx);
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let repo = cx.background_executor().spawn(async move { Repo::load(&path, git_cowork_core::git::FIRST_COMMITS) }).await;
            this.update_in(cx, |this, window, cx| this.add_repo_tab(repo, except, window, cx)).ok();
        })
        .detach();
    }

    /// RepoWindow.dropDestination → open: the first folder (or the first
    /// item), resolved to its repository; "Not a git repository" otherwise.
    fn drop_folder(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        // The clone sheet over the tab takes it itself.
        if self.clone.is_some() {
            return;
        }
        let Some(Content::Repo(view)) = self.tabs.get(self.active).map(|t| &t.content) else { return };
        let view = view.clone();
        let list = paths.paths();
        let Some(chosen) = list.iter().find(|p| p.is_dir()).or(list.first()).cloned() else { return };
        cx.spawn_in(window, async move |this, cx| {
            let p = chosen.clone();
            let top = cx.background_executor().spawn(async move { git_cowork_core::run::text(&p, &["rev-parse", "--show-toplevel"]).trim().to_string() }).await;
            this.update_in(cx, |this, window, cx| {
                if top.is_empty() {
                    view.update(cx, |v, cx| v.inform(tr("Not a git repository").into(), chosen.display().to_string(), cx));
                } else {
                    this.open_in_tab(PathBuf::from(top), None, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// OpenSession.window(showing:except:).
    fn tab_showing(&self, path: &std::path::Path, except: Option<u64>, cx: &App) -> Option<usize> {
        let want = git_cowork_core::session::real(path);
        self.tabs.iter().position(|t| Some(t.id) != except && t.path(cx).is_some_and(|p| git_cowork_core::session::real(&p) == want))
    }

    fn add_repo_tab(&mut self, repo: Repo, except: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tab_showing(&repo.path.clone(), except, cx) {
            self.select(ix, window, cx);
            return;
        }
        let ws = workspace_of(&repo.path);
        let tab = self.repo_tab(
            repo,
            Start {
                select_wip: true,
                ..Default::default()
            },
            None,
            window,
            cx,
        );
        let at = self.put_tab(None, tab, ws, cx);
        self.select(at, window, cx);
    }

    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.welcome_tab(window, cx);
        let at = (self.active + 1).min(self.tabs.len());
        let at = self.insert_tab(at, tab);
        self.select(at, window, cx);
    }

    /// The clone sheet with `url` typed in (--demo clone:URL, snapshots).
    fn show_clone_with(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        self.show_clone(window, cx);
        if let Some((v, _)) = &self.clone {
            v.update(cx, |v, cx| v.set_clone_url(url, window, cx));
        }
    }

    fn show_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let force_dark = self.force_dark;
        let view = cx.new(|cx| {
            let mut v = WelcomeView::new(force_dark, window, cx);
            v.only_clone(window, cx);
            v
        });
        let sub = cx.subscribe_in(&view, window, Self::on_tab_event);
        self.clone = Some((view, sub));
        cx.notify();
    }

    /// New Repository… from a repository tab: the sheet over the window.
    fn show_new_repo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let force_dark = self.force_dark;
        let view = cx.new(|cx| {
            let mut v = WelcomeView::new(force_dark, window, cx);
            v.only_new_repo(window, cx);
            v
        });
        let sub = cx.subscribe_in(&view, window, Self::on_tab_event);
        self.clone = Some((view, sub));
        cx.notify();
    }

    fn select(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        // A tab in a collapsed group comes to the front with its group open.
        if self.expand_group_of(ix) {
            self.save_session(cx);
        }
        self.active = ix;
        self.menu = None;
        if let Content::Unloaded(path) = &self.tabs[ix].content {
            self.load(self.tabs[ix].id, path.clone(), window, cx);
        }
        // Worktrees and badges are read again when the tab comes to the front.
        if let Some(w) = self.tabs[ix].workspace.clone() {
            w.update(cx, |w, cx| w.reload(cx));
        }
        self.focus_active(window, cx);
        self.save_session(cx);
        cx.notify();
    }

    /// Loads a tab from the last session in the background; a folder that
    /// is no repository anymore turns into a welcome tab.
    fn load(&mut self, id: u64, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if path.as_os_str().is_empty() {
            let Some(ix) = self.tabs.iter().position(|t| t.id == id) else { return };
            let tab = match self.tabs[ix].workspace.clone() {
                Some(ws) => self.chooser_tab(ws, window, cx),
                None => self.welcome_tab(window, cx),
            };
            self.replace_tab(ix, tab);
            cx.notify();
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let p = path.clone();
            let repo = cx
                .background_executor()
                .spawn(async move {
                    let top = git_cowork_core::run::text(&p, &["rev-parse", "--show-toplevel"]);
                    (!top.trim().is_empty()).then(|| Repo::load(&p, git_cowork_core::git::FIRST_COMMITS))
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                // Still that tab, and still waiting.
                let Some(ix) = this.tabs.iter().position(|t| t.id == id && matches!(&t.content, Content::Unloaded(p) if *p == path)) else { return };
                let ws = this.tabs[ix].workspace.clone();
                let tab = match repo {
                    Some(repo) => this.repo_tab(repo, Start::default(), ws, window, cx),
                    // The workspace stays: another repository can be picked in its tree.
                    None => match ws.filter(|w| w.read(cx).workspace.is_some()) {
                        Some(ws) => {
                            ws.update(cx, |w, _| w.current = None);
                            this.chooser_tab(ws, window, cx)
                        }
                        None => this.welcome_tab(window, cx),
                    },
                };
                this.replace_tab(ix, tab);
                if ix == this.active {
                    this.focus_active(window, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The selected tab takes the keyboard, so its shortcuts work at once.
    fn focus_active(&self, window: &mut Window, cx: &mut App) {
        match self.tabs.get(self.active).map(|t| &t.content) {
            Some(Content::Repo(v)) => {
                let f = v.read(cx).focus_handle();
                window.focus(&f, cx);
            }
            Some(Content::Welcome(v)) => {
                let f = v.read(cx).focus_handle();
                window.focus(&f, cx);
            }
            Some(Content::Unloaded(_)) | None => {}
        }
    }

    fn close(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        self.menu = None;
        self.hovered = None;
        // Dropping the view ends its watcher, timers and syncs.
        self.tabs.remove(ix);
        if self.tabs.is_empty() {
            window.remove_window();
            return;
        }
        self.tidy_groups();
        if self.active > ix || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        let active = self.active;
        self.select(active, window, cx);
    }

    /// macOS's Window › Move Tab to New Window (GPUI can't drag a tab out of
    /// its window). The tab opens again there, so only what is saved comes
    /// along: the folder and the workspace.
    fn move_to_new_window(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() < 2 || ix >= self.tabs.len() {
            return;
        }
        let bounds = window.bounds().size;
        let size = (f32::from(bounds.width), f32::from(bounds.height));
        let force_dark = self.force_dark;
        match self.tabs[ix].target(cx) {
            Some(t) => {
                let session = git_cowork_core::session::Session {
                    tabs: vec![t.clone()],
                    selected: Some(t),
                };
                // It leaves its group: groups stay in their window.
                cx.defer(move |cx| open_session_window(session, vec![], force_dark, size, cx));
            }
            None => cx.defer(move |cx| open_welcome_window(force_dark, size, cx)),
        }
        self.close(ix, window, cx);
        self.save_session(cx);
    }

    fn close_others(&mut self, keep: usize, window: &mut Window, cx: &mut Context<Self>) {
        if keep >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(keep);
        self.tabs = vec![tab];
        self.tidy_groups();
        self.select(0, window, cx);
    }

    /// TabReorder.moved: the tab at `from` now sits at `to`, still selected if it was.
    fn move_tab(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let selected = self.active;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = git_cowork_core::tab_reorder::moved_index(selected, from, to);
        self.save_session(cx);
        cx.notify();
    }

    /// (name, detail, icon) like RepoTabLabel: the repository, then the linked worktree's folder.
    fn label(&self, tab: &Tab, cx: &App) -> (String, Option<String>, &'static str) {
        // Only its tree: the workspace's name. A repository's tab says its own
        // (this app's own; the Mac puts the workspace's first): the tab group
        // has the workspace's.
        if let Some(name) = tab.workspace.as_ref().filter(|_| tab.path(cx).is_none()).and_then(|w| w.read(cx).name().map(|n| n.to_string())) {
            return (name, None, "layers");
        }
        match &tab.content {
            Content::Welcome(_) => (tr("New Tab").into(), None, "square-dashed"),
            Content::Unloaded(p) => (p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), None, "folder"),
            Content::Repo(v) => {
                let (name, worktree) = v.read(cx).tab_label();
                let ic = if worktree.is_some() { "git-branch" } else { "folder" };
                (name, worktree, ic)
            }
        }
    }

    fn palette(&self, window: &Window) -> Palette {
        super::palette_for(self.force_dark, window)
    }

    /// Equal tab widths between 72 and 220, room kept for "+", dragging and
    /// the group labels (TabRowLayout).
    fn tab_width(&self, width: f32, labels: &[(String, f32)]) -> f32 {
        let n = (0..self.tabs.len()).filter(|&i| !self.hidden(i)).count().max(1) as f32;
        let label_room: f32 = labels.iter().map(|(_, w)| w + SPACING).sum();
        let free = width - 2. * ROW_INSET - TAB_HEIGHT - 40. - label_room - SPACING * (n + 1.);
        (free / n).clamp(TAB_MIN, TAB_MAX)
    }

    /// TabGroupLabel's width: the name on its color, at most 140; a square without a name.
    fn label_width(group: &Group, window: &Window) -> f32 {
        if group.title.is_empty() {
            LABEL_HEIGHT
        } else {
            (super::text_width(&group.title, 11., FontWeight::SEMIBOLD, window) + 16.)
                .min(LABEL_MAX)
        }
    }

    /// RepoTabBar.leadingEdge: the dragged tab's left edge, kept inside the row.
    fn leading_edge(d: &TabDrag) -> f32 {
        (d.x - d.grab)
            .max(0.)
            .min(d.slots.last().copied().unwrap_or(0.))
    }

    /// RepoTabBar.dragChanged: the slot it hovers over, and the group it
    /// would land in there (TabGroups.drop).
    fn drag_moved(&mut self, from: usize, x: f32, cx: &mut Context<Self>) {
        let x = x - ROW_INSET;
        let mut d = match &self.drag {
            Some(d) if d.from == from => d.clone(),
            _ => {
                let Some((ix, x0)) = self.press.filter(|(ix, _)| *ix == from) else {
                    return;
                };
                let (Some(&slot), Some(tab)) = (self.slots.get(ix), self.tabs.get(ix)) else {
                    return;
                };
                let now = std::time::Instant::now();
                TabDrag {
                    from,
                    grab: x0 - ROW_INSET - slot,
                    slots: self.slots.clone(),
                    x,
                    to: from,
                    group: tab.group.clone(),
                    prev_to: from,
                    changed: now,
                }
            }
        };
        d.x = x;
        // Hidden tabs (collapsed groups) are no place to land.
        let slots: Vec<f64> = d
            .slots
            .iter()
            .enumerate()
            .map(|(i, &s)| if self.hidden(i) { f64::INFINITY } else { s as f64 })
            .collect();
        let buffer = (self.stride - SPACING) as f64 / 4.;
        let (to, group) = tab_groups::drop(
            &self.group_row(),
            from,
            (d.x - d.grab) as f64,
            &slots,
            buffer,
        );
        if to != d.to {
            d.prev_to = d.to;
            d.to = to;
            d.changed = std::time::Instant::now();
        }
        d.group = group;
        self.drag = Some(d);
        cx.notify();
    }

    /// RepoTabBar.dragEnded: the tab lands where it hovers, wherever the pointer is let go.
    fn drag_dropped(&mut self, cx: &mut Context<Self>) {
        self.press = None;
        if let Some(d) = self.drag.take() {
            self.drop_tab(d.from, d.to, d.group, cx);
        }
        cx.notify();
    }

    /// The dragged group's leading edge, kept inside the row.
    fn group_edge(d: &GroupDrag) -> f32 {
        let width = d.units.get(d.from).map_or(0., |u| u.1);
        let end = d.units.last().map_or(0., |u| u.0 + u.1);
        (d.x - d.grab).max(0.).min((end - width).max(0.))
    }

    /// A group dragged by its label: the place it hovers over.
    fn group_drag_moved(&mut self, id: &str, x: f32, cx: &mut Context<Self>) {
        let x = x - ROW_INSET;
        let now = std::time::Instant::now();
        let mut d = match &self.group_drag {
            Some(d) if d.id == id => d.clone(),
            _ => {
                let Some(x0) = self.group_press.as_ref().filter(|(g, _)| g == id).map(|p| p.1) else {
                    return;
                };
                let row = self.group_row();
                let Some(from) = tab_groups::units(&row)
                    .iter()
                    .position(|&(first, _)| row[first].as_deref() == Some(id))
                else {
                    return;
                };
                let Some(&(start, _)) = self.units.get(from) else {
                    return;
                };
                self.editor = None;
                self.menu = None;
                GroupDrag {
                    id: id.to_string(),
                    from,
                    grab: x0 - ROW_INSET - start,
                    units: self.units.clone(),
                    x,
                    to: from,
                    prev_to: from,
                    changed: now,
                }
            }
        };
        d.x = x;
        let widths: Vec<f64> = d.units.iter().map(|u| u.1 as f64).collect();
        let to = tab_groups::group_target(&widths, d.from, Self::group_edge(&d) as f64);
        if to != d.to {
            d.prev_to = d.to;
            d.to = to;
            d.changed = now;
        }
        self.group_drag = Some(d);
        cx.notify();
    }

    /// The dragged group lands where it hovers, wherever the pointer is let go.
    fn group_drag_dropped(&mut self, cx: &mut Context<Self>) {
        self.group_press = None;
        if let Some(d) = self.group_drag.take() {
            let row = self.group_row();
            let units = tab_groups::units(&row);
            // Unless the row changed under the drag (a tab closed meanwhile).
            let same = units.len() == d.units.len()
                && units.get(d.from).is_some_and(|&(first, _)| row[first].as_deref() == Some(d.id.as_str()));
            if same && d.to != d.from {
                let order = tab_groups::group_moved(&units, d.from, d.to);
                let mut old: Vec<Option<Tab>> = std::mem::take(&mut self.tabs).into_iter().map(Some).collect();
                self.active = order.iter().position(|&i| i == self.active).unwrap_or(0);
                self.tabs = order.iter().filter_map(|&i| old[i].take()).collect();
                self.hovered = None;
                self.save_session(cx);
            }
        }
        cx.notify();
    }

    /// Where an item of unit `u` goes while a group is dragged: the group's
    /// own into `lifted`, leaving a gap of `width` in the row; the others
    /// step aside by the group's width.
    fn place_in_group_drag(
        row: Div,
        el: Stateful<Div>,
        width: f32,
        u: usize,
        d: &GroupDrag,
        eased: f32,
        lifted: &mut Vec<Stateful<Div>>,
    ) -> Div {
        if u == d.from {
            lifted.push(el);
            return row.child(div().flex_none().w(px(width)).h(px(TAB_HEIGHT)));
        }
        use git_cowork_core::tab_reorder::shift;
        let group_width = d.units.get(d.from).map_or(0., |x| x.1);
        let (a, b) = (shift(u, d.from, d.prev_to) as f32, shift(u, d.from, d.to) as f32);
        row.child(el.relative().left(px((a + (b - a) * eased) * group_width)))
    }

    /// RepoTabs.drop: the tab at `from` now sits at `to`, in `group`.
    fn drop_tab(&mut self, from: usize, to: usize, group: Option<String>, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(from) else {
            return;
        };
        tab.group = group;
        self.move_tab(from, to, cx);
        // Let go in a collapsed group: it opens, so the tab doesn't vanish.
        if let Some(g) = self.tabs.get(to).and_then(|t| t.group.clone()) {
            for group in self.groups.iter_mut().filter(|x| x.id == g) {
                group.collapsed = false;
            }
        }
        self.groups_changed(cx);
    }

    fn groups_changed(&mut self, cx: &mut Context<Self>) {
        self.tidy_groups();
        self.save_session(cx);
        cx.notify();
    }

    /// Add Tab to New Group: a group of just this tab, with its editor open to name it.
    fn add_to_new_group(
        &mut self,
        ix: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.get(ix).is_none_or(|t| t.group.is_some()) {
            return;
        }
        // A color no group has yet, in any window.
        let me = cx.entity_id();
        let mut used: Vec<tab_groups::Color> = self.groups.iter().map(|g| g.color).collect();
        for other in all_tabs(cx).into_iter().filter(|e| e.entity_id() != me) {
            used.extend(other.read(cx).groups.iter().map(|g| g.color));
        }
        static NEXT_GROUP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let id = format!(
            "{nanos:x}-{:x}",
            NEXT_GROUP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        self.groups.push(Group {
            id: id.clone(),
            title: String::new(),
            color: tab_groups::next_color(&used),
            collapsed: false,
        });
        self.tabs[ix].group = Some(id.clone());
        self.menu = None;
        self.groups_changed(cx);
        self.open_editor(id, at, window, cx);
    }

    /// Remove from Group: the tab moves past the group's last tab, so the group stays in one piece.
    fn remove_from_group(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        let to = tab_groups::index_leaving_group(ix, &self.group_row());
        self.menu = None;
        self.drop_tab(ix, to, None, cx);
    }

    fn rename_group(&mut self, id: &str, title: String, cx: &mut Context<Self>) {
        let Some(g) = self.groups.iter_mut().find(|g| g.id == id) else {
            return;
        };
        if g.title != title {
            g.title = title;
            self.groups_changed(cx);
        }
    }

    fn recolor_group(&mut self, id: &str, color: tab_groups::Color, cx: &mut Context<Self>) {
        let Some(g) = self.groups.iter_mut().find(|g| g.id == id) else {
            return;
        };
        g.color = color;
        self.groups_changed(cx);
    }

    /// Ungroup: the tabs stay where they are, in no group.
    fn ungroup(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        for t in self
            .tabs
            .iter_mut()
            .filter(|t| t.group.as_deref() == Some(id))
        {
            t.group = None;
        }
        self.editor = None;
        self.focus_active(window, cx);
        self.groups_changed(cx);
    }

    /// Close Group: closes the group's tabs.
    fn close_group(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        let ixs: Vec<usize> = (0..self.tabs.len())
            .filter(|&ix| self.tabs[ix].group.as_deref() == Some(id))
            .collect();
        // From the right, so the indexes still to close stay.
        for ix in ixs.into_iter().rev() {
            self.close(ix, window, cx);
        }
    }

    /// The group editor under the label (or the tab) at `at`.
    fn open_editor(
        &mut self,
        id: String,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self.groups.iter().find(|g| g.id == id) else {
            return;
        };
        let title = group.title.clone();
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("Name this group"))
                .default_value(title)
        });
        let gid = id.clone();
        let sub = cx.subscribe_in(
            &name,
            window,
            move |this, input, e: &InputEvent, window, cx| match e {
                InputEvent::Change => {
                    let title = input.read(cx).value().to_string();
                    this.rename_group(&gid, title, cx);
                }
                InputEvent::PressEnter { .. } => {
                    this.editor = None;
                    this.focus_active(window, cx);
                    cx.notify();
                }
                _ => {}
            },
        );
        name.update(cx, |s, cx| s.focus(window, cx));
        self.menu = None;
        self.editor = Some(GroupEditor {
            id,
            at: point(at.x - px(12.), at.y + px(14.)),
            name,
            _sub: sub,
        });
        cx.notify();
    }

    fn strip(
        &self,
        p: &Palette,
        tab_w: f32,
        labels: &[(String, f32)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (fill, hover_fill, selected_fill, border) = if p.dark {
            (
                theme::white(1., 0.04),
                theme::white(1., 0.07),
                theme::white(1., 0.10),
                theme::white(1., 0.16),
            )
        } else {
            (
                theme::white(0., 0.04),
                theme::white(0., 0.07),
                theme::white(0., 0.10),
                theme::white(0., 0.155),
            )
        };
        // How far the others have stepped aside: eased from the last slot to this one.
        let eased = self.drag.as_ref().map(|d| {
            let t = (d.changed.elapsed().as_secs_f32() / STEP_ASIDE).min(1.);
            if t < 1. {
                window.request_animation_frame();
            }
            1. - (1. - t).powi(3)
        });
        let row_groups = self.group_row();
        let mut lifted = None;
        let mut row = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(SPACING))
            .h_full()
            .px(px(ROW_INSET))
            .on_drag_move::<DraggedTab>(cx.listener(
                |this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                    let from = e.drag(cx).from;
                    this.drag_moved(from, f32::from(e.event.position.x), cx)
                },
            ))
            .on_drag_move::<DraggedGroup>(cx.listener(
                |this, e: &DragMoveEvent<DraggedGroup>, _, cx| {
                    let id = e.drag(cx).id.clone();
                    this.group_drag_moved(&id, f32::from(e.event.position.x), cx)
                },
            ));
        let group_eased = self.group_drag.as_ref().map(|d| {
            let t = (d.changed.elapsed().as_secs_f32() / STEP_ASIDE).min(1.);
            if t < 1. {
                window.request_animation_frame();
            }
            1. - (1. - t).powi(3)
        });
        // Each tab's unit (tab_groups::units): a dragged group moves as one.
        let mut unit_of_tab = vec![0; row_groups.len()];
        for (u, &(first, last)) in tab_groups::units(&row_groups).iter().enumerate() {
            for t in &mut unit_of_tab[first..=last] {
                *t = u;
            }
        }
        let mut lifted_group: Vec<Stateful<Div>> = vec![];
        let items = tab_groups::items(&row_groups);
        for (k, item) in items.iter().enumerate() {
            let ix = match item {
                tab_groups::Item::Tab(ix) => *ix,
                tab_groups::Item::Label(id) => {
                    // A label always comes right before its group's first tab.
                    let (Some(group), Some(tab_groups::Item::Tab(first))) =
                        (self.groups.iter().find(|g| g.id == *id), items.get(k + 1))
                    else {
                        continue;
                    };
                    let w = labels
                        .iter()
                        .find(|(g, _)| g == id)
                        .map_or(LABEL_HEIGHT, |(_, w)| *w);
                    let el = self.group_label(group, w, hover_fill, p, cx);
                    if let (Some(d), Some(e)) = (&self.group_drag, group_eased) {
                        row = Self::place_in_group_drag(row, el, w, unit_of_tab[*first], d, e, &mut lifted_group);
                        continue;
                    }
                    let alone = row_groups.iter().filter(|g| g.as_ref() == Some(id)).count() == 1;
                    row = match (&self.drag, eased) {
                        // It goes along with its group's only tab.
                        (Some(d), _) if d.from == *first && alone => row.child(
                            el.relative()
                                .left(px(Self::leading_edge(d) - d.slots[d.from])),
                        ),
                        (Some(d), Some(e)) => {
                            use git_cowork_core::tab_groups::label_shift;
                            let (a, b) = (
                                label_shift(*first, d.from, d.prev_to) as f32,
                                label_shift(*first, d.from, d.to) as f32,
                            );
                            row.child(el.relative().left(px((a + (b - a) * e) * self.stride)))
                        }
                        _ => row.child(el),
                    };
                    continue;
                }
            };
            if self.hidden(ix) {
                continue;
            }
            let tab = &self.tabs[ix];
            let (name, detail, ic) = self.label(tab, cx);
            let selected = ix == self.active;
            let hovered = self.hovered == Some(ix);
            // While dragged, the tab shows the group it would land in.
            let group_id = match &self.drag {
                Some(d) if d.from == ix => d.group.as_deref(),
                _ => tab.group.as_deref(),
            };
            let group_color = group_id
                .and_then(|id| self.groups.iter().find(|g| g.id == id))
                .map(|g| theme::tab_group(g.color));
            let drag = DraggedTab {
                from: ix,
                label: name.clone().into(),
            };
            let title = match &detail {
                Some(d) => format!("{name} · {d}"),
                None => name.clone(),
            };
            // A grouped tab is tinted with its group's color (RepoTab.fill).
            let (tab_fill, tab_border) = match group_color {
                Some(c) => (
                    alpha(
                        c,
                        if selected {
                            0.26
                        } else if hovered {
                            0.20
                        } else {
                            0.14
                        },
                    ),
                    alpha(c, 0.6),
                ),
                None => (
                    if selected {
                        selected_fill
                    } else if hovered {
                        hover_fill
                    } else {
                        fill
                    },
                    border,
                ),
            };
            let el = div()
                .id(("tab", ix))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .w(px(tab_w))
                .h(px(TAB_HEIGHT))
                .pl(px(8.))
                .pr(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(if selected {
                    tab_border
                } else {
                    alpha(tab_border, 0.)
                })
                .bg(tab_fill)
                .cursor_pointer()
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    let next = if *h {
                        Some(ix)
                    } else if this.hovered == Some(ix) {
                        None
                    } else {
                        this.hovered
                    };
                    if next != this.hovered {
                        this.hovered = next;
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        // A tab drag, not a window move (frame::title_bar).
                        window.prevent_default();
                        this.press = Some((ix, f32::from(ev.position.x)));
                        this.select(ix, window, cx)
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| this.close(ix, window, cx)),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        this.editor = None;
                        this.menu = Some((ix, ev.position));
                        cx.notify();
                    }),
                )
                .tooltip(super::help::help(title, p.dark))
                .on_drag(drag, |d: &DraggedTab, _, _, cx| cx.new(|_| d.clone()))
                .child(div().w(px(16.)).flex().justify_center().child(icon(
                    ic,
                    12.,
                    if selected { p.accent } else { p.secondary },
                )))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(4.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(
                            text(name, 13., if selected { p.text } else { p.secondary })
                                .when(selected, |d| d.font_weight(FontWeight::SEMIBOLD))
                                .flex_shrink_0()
                                .max_w_full()
                                .truncate(),
                        )
                        .when_some(detail, |d, s| {
                            d.child(text(s, 11., p.tertiary).min_w_0().truncate())
                        }),
                )
                .child(
                    div()
                        .id(("tab-close", ix))
                        .flex_none()
                        .size(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .when(!(selected || hovered), |d| d.invisible())
                        .hover(|s| {
                            s.bg(if p.dark {
                                theme::white(1., 0.10)
                            } else {
                                theme::white(0., 0.10)
                            })
                        })
                        .tooltip(super::help::help(tr("Close Tab"), p.dark))
                        .child(icon("x", 11., p.text))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close(ix, window, cx);
                            }),
                        ),
                )
                // The group's color along the bottom edge, as under a Chrome tab group.
                .when_some(group_color, |d, c| {
                    d.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left(px(6.))
                            .right(px(6.))
                            .h(px(2.))
                            .rounded_full()
                            .bg(c),
                    )
                });
            if let (Some(d), Some(e)) = (&self.group_drag, group_eased) {
                let el = if unit_of_tab[ix] == d.from { el.shadow(lifted_shadow()) } else { el };
                row = Self::place_in_group_drag(row, el, tab_w, unit_of_tab[ix], d, e, &mut lifted_group);
                continue;
            }
            match (&self.drag, eased) {
                // Its slot stays empty; the tab itself is drawn last, above the others.
                (Some(d), _) if d.from == ix => {
                    row = row.child(div().flex_none().w(px(tab_w)).h(px(TAB_HEIGHT)));
                    lifted = Some(
                        el.absolute()
                            .top(px((STRIP - TAB_HEIGHT) / 2.))
                            .left(px(ROW_INSET + Self::leading_edge(d)))
                            .shadow(lifted_shadow()),
                    );
                }
                (Some(d), Some(e)) => {
                    use git_cowork_core::tab_reorder::shift;
                    let (a, b) = (shift(ix, d.from, d.prev_to) as f32, shift(ix, d.from, d.to) as f32);
                    row = row.child(el.relative().left(px((a + (b - a) * e) * self.stride)));
                }
                _ => row = row.child(el),
            }
        }
        // The dragged group, drawn last, above the others; on the bar's own
        // color, so the tabs it passes over don't show through its gaps.
        let group_layer = self.group_drag.as_ref().filter(|_| !lifted_group.is_empty()).map(|d| {
            div()
                .absolute()
                .top(px((STRIP - TAB_HEIGHT) / 2.))
                .h(px(TAB_HEIGHT))
                .left(px(ROW_INSET + Self::group_edge(d)))
                .flex()
                .items_center()
                .gap(px(SPACING))
                .rounded(px(6.))
                .bg(p.toolbar)
                .children(lifted_group)
        });
        row.children(lifted).children(group_layer).child(
            div()
                .id("new-tab")
                .flex_none()
                .size(px(TAB_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(hover_fill))
                .tooltip(super::help::help(tr("New Tab"), p.dark))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(icon("plus", 14., p.text))
                .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx))),
        )
    }

    /// TabGroupLabel: the group's name on its color, or just the color while
    /// it has no name. A click opens the group's editor.
    fn group_label(
        &self,
        group: &Group,
        width: f32,
        hover_fill: Rgba,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let color = theme::tab_group(group.color);
        let id = group.id.clone();
        let count = self.tabs.iter().filter(|t| t.group.as_deref() == Some(group.id.as_str())).count();
        let mut help = if group.title.is_empty() { tr("Edit Group").to_string() } else { group.title.clone() };
        if group.collapsed {
            help = format!("{help} · {}", trf("%lld tabs", &[&count]));
        }
        let edit_id = group.id.clone();
        let press_id = group.id.clone();
        let drag = DraggedGroup { id: group.id.clone() };
        let el = div()
            .id(SharedString::from(format!("group-label-{}", group.id)))
            .flex_none()
            .w(px(width))
            .h(px(LABEL_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .tooltip(super::help::help(help, p.dark))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, _| {
                    // Not a window move (frame::title_bar): a drag moves the group.
                    window.prevent_default();
                    this.group_press = Some((press_id.clone(), f32::from(ev.position.x)));
                }),
            )
            // A click, not a drag (GPUI sends no click after one).
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.toggle_group(&id, window, cx)))
            .on_drag(drag, |d: &DraggedGroup, _, _, cx| cx.new(|_| d.clone()))
            // The editor on a right click (Chrome), where the Mac opens it on a click.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.open_editor(edit_id.clone(), ev.position, window, cx);
                }),
            );
        if group.title.is_empty() {
            el.hover(move |s| s.bg(hover_fill))
                .child(div().size(px(LABEL_DOT)).rounded(px(3.)).bg(color))
        } else {
            el.bg(color).px(px(8.)).child(
                text(group.title.clone(), 11., theme::tab_group_text(group.color))
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0()
                    .truncate(),
            )
        }
    }

    /// TabGroupEditor: name, colors, Ungroup and Close Group.
    fn group_editor(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let e = self.editor.as_ref()?;
        let group = self.groups.iter().find(|g| g.id == e.id)?;
        let accent = p.accent;
        let row_item = |id: &'static str, title: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .h(px(24.))
                .px(px(9.))
                .rounded(px(5.))
                .whitespace_nowrap()
                .text_color(p.text)
                .cursor_pointer()
                .hover(move |s| s.bg(accent).text_color(theme::white(1., 1.)))
                .child(div().text_size(px(13.)).child(title))
        };
        let swatches = tab_groups::Color::ALL
            .into_iter()
            .enumerate()
            .map(|(i, c)| {
                let gid = group.id.clone();
                div()
                    .id(("group-color", i))
                    .size(px(18.))
                    .rounded_full()
                    .bg(theme::tab_group(c))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .tooltip(super::help::help(color_title(c), p.dark))
                    .when(group.color == c, |d| {
                        d.child(icon("check", 10., theme::tab_group_text(c)))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.recolor_group(&gid, c, cx)))
            });
        let (ungroup_id, close_id) = (group.id.clone(), group.id.clone());
        let card = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .w(px(236.))
            .p(px(12.))
            .rounded(px(10.))
            .bg(p.menu)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .font_family(theme::FONT)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().text_size(px(13.)).text_color(p.text).child(Input::new(&e.name)))
            .child(div().flex().gap(px(4.)).children(swatches))
            .child(div().h(px(1.)).bg(p.separator))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        row_item("group-ungroup", tr("Ungroup")).on_click(cx.listener(
                            move |this, _, window, cx| this.ungroup(&ungroup_id, window, cx),
                        )),
                    )
                    .child(
                        row_item("group-close", tr("Close Group")).on_click(cx.listener(
                            move |this, _, window, cx| this.close_group(&close_id, window, cx),
                        )),
                    ),
            );
        let close = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.editor = None;
            this.focus_active(window, cx);
            cx.notify();
        };
        Some(
            div()
                .id("group-editor-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| close(this, window, cx)),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, window, cx| close(this, window, cx)),
                )
                .child(deferred(anchored().position(e.at).child(card)))
                .into_any_element(),
        )
    }

    fn tab_menu(
        &self,
        ix: usize,
        at: Point<Pixels>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let accent = p.accent;
        let item = |id: &'static str, title: &'static str, enabled: bool| {
            div()
                .id(id)
                .flex()
                .items_center()
                .h(px(24.))
                .px(px(9.))
                .rounded(px(5.))
                .whitespace_nowrap()
                .text_color(if enabled { p.text } else { p.tertiary })
                .when(enabled, |d| d.cursor_pointer().hover(move |s| s.bg(accent).text_color(theme::white(1., 1.))))
                .child(div().text_size(px(13.)).child(title))
        };
        let others = self.tabs.len() > 1;
        let grouped = self.tabs.get(ix).is_some_and(|t| t.group.is_some());
        let separator = || div().h(px(1.)).my(px(5.)).mx(px(9.)).bg(p.separator);
        let card = div()
            .flex()
            .flex_col()
            .min_w(px(160.))
            .p(px(5.))
            .rounded(px(10.))
            .bg(p.menu)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .font_family(theme::FONT)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                item("tab-menu-right", tr("New Tab to the Right"), true).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.select(ix, window, cx);
                        this.new_tab(window, cx);
                    },
                )),
            )
            .child(if grouped {
                item("tab-menu-group", tr("Remove from Group"), true)
                    .on_click(cx.listener(move |this, _, _, cx| this.remove_from_group(ix, cx)))
            } else {
                item("tab-menu-group", tr("Add Tab to New Group"), true).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.add_to_new_group(ix, at, window, cx)
                    }),
                )
            })
            .child(separator())
            .child(
                item("tab-menu-close", tr("Close Tab"), true)
                    .on_click(cx.listener(move |this, _, window, cx| this.close(ix, window, cx))),
            )
            .child(
                item("tab-menu-others", tr("Close Other Tabs"), others).when(others, |d| {
                    d.on_click(
                        cx.listener(move |this, _, window, cx| this.close_others(ix, window, cx)),
                    )
                }),
            )
            .child(separator())
            .child(
                item("tab-menu-window", tr("Move Tab to New Window"), others).when(others, |d| {
                    d.on_click(cx.listener(move |this, _, window, cx| {
                        this.move_to_new_window(ix, window, cx)
                    }))
                }),
            );
        div()
            .id("tab-menu-backdrop")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .child(deferred(anchored().position(at).child(card)))
            .into_any_element()
    }
}

impl TabsView {
    /// The magnifier before the tabs: every project, to search (⌘P).
    fn search_button(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let hover_fill = if p.dark { theme::white(1., 0.07) } else { theme::white(0., 0.07) };
        div()
            .id("search-projects")
            .flex_none()
            .size(px(TAB_HEIGHT))
            .ml(px(ROW_INSET))
            .my_auto()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(move |s| s.bg(hover_fill))
            .tooltip(super::help::help(git_cowork_core::shortcuts::labels(&format!("{} (Ctrl+P)", tr("Search projects"))), p.dark))
            // A click, not a window move (frame::title_bar).
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .when(self.projects.is_some(), |d| d.bg(hover_fill))
            .child(icon("search", 14., p.text))
            .on_click(cx.listener(|this, _, window, cx| this.show_projects(window, cx)))
    }

    /// The ⋮ button at the end of the tab row (Linux, Windows).
    fn app_button(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let hover_fill = if p.dark { theme::white(1., 0.07) } else { theme::white(0., 0.07) };
        let open = self.app_menu;
        div()
            .id("app-menu")
            .flex_none()
            .size(px(TAB_HEIGHT))
            .ml(px(2.))
            .mr(px(4.))
            .my_auto()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .when(open, |d| d.bg(hover_fill))
            .hover(move |s| s.bg(hover_fill))
            .tooltip(super::help::help(tr("Menu"), p.dark))
            // A click, not a window move (frame::title_bar).
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(icon("ellipsis-vertical", 14., p.text))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.app_menu = !this.app_menu;
                cx.notify();
            }))
    }

    /// The ⋮ menu: what the menu bar's app and File menus have on a Mac,
    /// apart from what the tab row and the repository menu already offer.
    fn app_menu_card(&self, at: Point<Pixels>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let accent = p.accent;
        let item = |id: SharedString, title: String| {
            div()
                .id(id)
                .flex()
                .items_center()
                .h(px(24.))
                .px(px(9.))
                .rounded(px(5.))
                .whitespace_nowrap()
                .text_color(p.text)
                .cursor_pointer()
                .hover(move |s| s.bg(accent).text_color(theme::white(1., 1.)))
                .child(div().text_size(px(13.)).child(title))
        };
        // Runs `action` as if its shortcut was pressed, then closes the menu.
        let run = |action: Box<dyn Action>| {
            cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.app_menu = false;
                window.dispatch_action(action.boxed_clone(), cx);
                cx.notify();
            })
        };
        let separator = || div().h(px(1.)).my(px(5.)).mx(px(9.)).bg(p.separator);
        let workspaces = git_cowork_core::workspace::sorted(git_cowork_core::workspace::load());
        let mut card = div()
            .flex()
            .flex_col()
            .min_w(px(200.))
            .p(px(5.))
            .rounded(px(10.))
            .bg(p.menu)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .font_family(theme::FONT)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(item("app-menu-scan".into(), tr("Scan Folder…").into()).on_click(run(Box::new(ScanFolder))));
        if !workspaces.is_empty() {
            card = card.child(separator()).child(
                div().h(px(22.)).px(px(9.)).flex().items_center().child(text(tr("Open Workspace"), 11., p.secondary)),
            );
            for w in workspaces {
                let id = SharedString::from(format!("app-menu-ws-{}", w.id));
                card = card.child(item(id, w.name.clone()).on_click(run(Box::new(OpenWorkspaceById { id: w.id.clone() }))));
            }
        }
        card = card
            .child(separator())
            .child(item("app-menu-settings".into(), tr("Settings…").into()).on_click(run(Box::new(super::OpenSettings))))
            .child(item("app-menu-updates".into(), tr("Check for Updates…").into()).on_click(run(Box::new(super::CheckForUpdates))))
            .child(separator())
            .child(item("app-menu-quit".into(), tr("Quit").into()).on_click(run(Box::new(crate::Quit))));
        div()
            .id("app-menu-backdrop")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.app_menu = false;
                cx.notify();
            }))
            .child(deferred(anchored().anchor(Anchor::TopRight).position(at).child(card)))
            .into_any_element()
    }
}

/// TabGroupColor.title, for the color buttons' help.
pub(super) fn color_title(c: tab_groups::Color) -> &'static str {
    use tab_groups::Color::*;
    tr(match c {
        Grey => "Grey",
        Blue => "Blue",
        Red => "Red",
        Yellow => "Yellow",
        Green => "Green",
        Pink => "Pink",
        Purple => "Purple",
        Cyan => "Cyan",
        Orange => "Orange",
    })
}

impl EventEmitter<TabEvent> for HistoryView {}
impl EventEmitter<TabEvent> for WelcomeView {}

impl Render for TabsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.retire_gone_choosers(window, cx);
        let p = self.palette(window);
        crate::theme::match_text_fields(&p, cx);
        super::help::menu_shown(
            window,
            cx.entity_id(),
            self.menu.is_some() || self.editor.is_some(),
        );
        // Only the shown tab's menus and sheets hide help tags.
        let shown = match self.tabs.get(self.active).map(|t| &t.content) {
            Some(Content::Welcome(v)) => Some(v.entity_id()),
            Some(Content::Repo(v)) => Some(v.entity_id()),
            _ => None,
        };
        super::help::keep_only(
            window,
            &[Some(cx.entity_id()), shown]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>(),
        );
        // Without the frame and the window buttons, where the desktop leaves them to us.
        let width = f32::from(window.viewport_size().width)
            - super::frame::horizontal_inset(window)
            - super::frame::buttons_width(window, cx)
            - SEARCH_BUTTON
            - if app_button_shown() { APP_BUTTON } else { 0. };
        // Each group's label takes its room before the group's first tab.
        let labels: Vec<(String, f32)> = self
            .groups
            .iter()
            .map(|g| (g.id.clone(), Self::label_width(g, window)))
            .collect();
        // A missed leave (let go of a dragged tab below the row): the
        // mouse is no longer over it.
        if self.in_strip
            && self.drag.is_none()
            && self.group_drag.is_none()
            && f32::from(window.mouse_position().y) > super::frame::top_inset(window) + STRIP
        {
            self.in_strip = false;
        }
        let fit = self.tab_width(width, &labels);
        let (tab_w, easing) = self.hold.width(self.in_strip, fit, std::time::Instant::now());
        if easing {
            window.request_animation_frame();
        }
        self.stride = tab_w + SPACING;
        let label_width = |id: &str| {
            labels
                .iter()
                .find(|(g, _)| g == id)
                .map_or(0., |(_, w)| *w as f64)
        };
        // Each unit's leading x and width (a group: its label and tabs).
        self.units = {
            let row = self.group_row();
            let collapsed = self.collapsed();
            let (mut x, mut units) = (0., Vec::<(f32, f32)>::new());
            for item in tab_groups::items(&row) {
                let (starts, w) = match item {
                    tab_groups::Item::Label(g) => (true, SPACING + label_width(&g) as f32),
                    tab_groups::Item::Tab(i) if tab_groups::hidden(&row, &collapsed, i) => (false, 0.),
                    tab_groups::Item::Tab(i) => (row[i].is_none(), SPACING + tab_w),
                };
                if starts || units.is_empty() {
                    units.push((x, 0.));
                }
                if let Some(u) = units.last_mut() {
                    u.1 += w;
                }
                x += w;
            }
            units
        };
        self.slots = tab_groups::slots_collapsed(
            &self.group_row(),
            &self.collapsed(),
            tab_w as f64,
            SPACING as f64,
            label_width,
        )
                .into_iter()
                .map(|x| x as f32)
                .collect();
        // Let go where nothing takes the drop: GPUI ended the drag without telling.
        if self.drag.is_some() && !cx.has_active_drag() {
            self.drag = None;
        }
        if self.group_drag.is_some() && !cx.has_active_drag() {
            self.group_drag = None;
        }
        // The window title follows the selected tab (RepoTabLabel.title).
        if let Some(tab) = self.tabs.get(self.active) {
            let (name, detail, _) = self.label(tab, cx);
            let title = match detail {
                Some(d) => format!("{name} · {d} — git-cowork"),
                None if matches!(tab.content, Content::Welcome(_)) => "git-cowork".into(),
                None => format!("{name} — git-cowork"),
            };
            if title != self.title {
                window.set_window_title(&title);
                self.title = title;
            }
        }
        let active = window.is_window_active();
        for (ix, tab) in self.tabs.iter().enumerate() {
            if let Content::Repo(v) = &tab.content {
                v.update(cx, |v, _| v.set_shown(ix == self.active, active));
            }
        }
        let content: AnyElement = match self.tabs.get(self.active).map(|t| &t.content) {
            Some(Content::Repo(v)) => v.clone().into_any_element(),
            Some(Content::Welcome(v)) => v.clone().into_any_element(),
            Some(Content::Unloaded(_)) | None => div().size_full().bg(p.content).into_any_element(),
        };
        let menu = self.menu.map(|(ix, at)| self.tab_menu(ix, at, &p, cx));
        // Under the ⋮ button, its right edge on the button's.
        let app_menu = self.app_menu.then(|| {
            let right = window.viewport_size().width - px(super::frame::right_end(window, cx) + 4.);
            let below = super::frame::top_inset(window) + crate::theme::metrics::TABBAR + 2.;
            self.app_menu_card(point(right, px(below)), &p, cx)
        });
        let editor = self.group_editor(&p, cx);
        let clone = self.clone.as_ref().map(|(v, _)| v.clone());
        let scan = self.scan.as_ref().map(|(v, _)| v.clone());
        let edit = self.edit.as_ref().map(|(v, _)| v.clone());
        let projects = self.projects.as_ref().map(|(v, _)| v.clone());
        let strip = super::frame::title_bar(
            div()
                .id("tab-strip")
                .flex_none()
                .flex()
                .h(px(STRIP))
                // GPUI reports a drag as leaving: the row stays held then.
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    if *h != this.in_strip && (*h || !cx.has_active_drag()) {
                        this.in_strip = *h;
                        cx.notify();
                    }
                }))
                // Out of the window at the top: no hover change comes.
                .on_mouse_exit(cx.listener(|this, _, _, cx| {
                    if this.in_strip && !cx.has_active_drag() {
                        this.in_strip = false;
                        cx.notify();
                    }
                }))
                .bg(p.toolbar)
                .children(super::frame::window_buttons(true, &p, window, cx))
                .child(self.search_button(&p, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.strip(&p, tab_w, &labels, window, cx)),
                )
                .children(app_button_shown().then(|| self.app_button(&p, cx)))
                .children(super::frame::window_buttons(false, &p, window, cx)),
            window,
        );
        let root = div()
            .id("tabs")
            .key_context("Tabs")
            .on_drop(cx.listener(|this, _: &DraggedTab, _, cx| this.drag_dropped(cx)))
            .on_drop(cx.listener(|this, _: &DraggedGroup, _, cx| this.group_drag_dropped(cx)))
            // Let go beyond the tabs, just above the title row or in the
            // frame's shadow: the tab lands all the same, as in
            // RepoTabBar.dragEnded (on_drop only sees a release over them).
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.drag.is_some() {
                        this.drag_dropped(cx);
                    }
                    if this.group_drag.is_some() {
                        this.group_drag_dropped(cx);
                    }
                }),
            )
            // RepoWindow: drop a folder anywhere; over a repository it opens
            // in a new tab (a welcome tab opens it itself).
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| this.drop_folder(paths, window, cx)))
            .drag_over::<ExternalPaths>({
                let accent = p.accent;
                move |s, _, _, _| s.border_2().border_color(accent)
            })
            .on_action(cx.listener(|this, _: &ShowProjects, window, cx| this.show_projects(window, cx)))
            .on_action(cx.listener(|this, _: &NewWorkspace, window, cx| {
                // Not over a workspace sheet with something typed in.
                if this.edit.is_none() {
                    this.projects = None;
                    this.edit_workspace(None, vec![], window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.new_tab(window, cx)))
            .on_action(cx.listener(|this, _: &ScanFolder, window, cx| this.choose_scan_folder(window, cx)))
            // The menu bar (Window, File › Open Workspace) and the ⋮ menu.
            .on_action(cx.listener(|this, a: &OpenWorkspaceById, window, cx| this.open_workspace(a.id.clone(), None, window, cx)))
            .on_action(|_: &crate::app_menu::Minimize, window, _| window.minimize_window())
            .on_action(|_: &crate::app_menu::Zoom, window, _| window.zoom_window())
            // File › Open Repository… on a welcome tab (a repository tab
            // takes it first and opens the folder next to itself).
            .on_action(cx.listener(|_, _: &super::OpenRepository, window, cx| {
                let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(tr("Open").into()) });
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(Ok(Some(paths))) = rx.await else { return };
                    let Some(path) = paths.into_iter().next() else { return };
                    this.update_in(cx, |this, window, cx| this.open_in_tab(path, None, window, cx)).ok();
                })
                .detach();
            }))
            .on_action(cx.listener(|this, _: &CloneRepository, window, cx| this.show_clone(window, cx)))
            .on_action(cx.listener(|this, _: &NewRepository, window, cx| this.show_new_repo(window, cx)))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| this.close(this.active, window, cx)))
            // Tabs in collapsed groups are skipped, as in Chrome.
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.select(this.next_shown(this.active, 1), window, cx)))
            .on_action(cx.listener(|this, _: &PreviousTab, window, cx| this.select(this.next_shown(this.active, -1), window, cx)))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .font_family(theme::FONT)
            // Text fields in overlays draw in the inherited color.
            .text_color(p.text)
            .bg(p.toolbar)
            .child(strip)
            .child(div().flex_1().min_h_0().child(content))
            .children(clone.map(|v| {
                div()
                    .id("clone-sheet")
                    .occlude()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .bg(alpha(theme::rgb(0., 0., 0.), 0.15))
                    .child(v)
            }))
            .children(scan)
            .children(projects.map(|v| {
                let card = div()
                    .id("projects-card")
                    .w(px(680.))
                    .max_w(relative(0.94))
                    .p(px(12.))
                    .rounded(px(12.))
                    .bg(p.content)
                    .border_1()
                    .border_color(p.separator)
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(v);
                div()
                    .id("projects-backdrop")
                    .occlude()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .justify_center()
                    .items_start()
                    .pt(relative(0.1))
                    .bg(alpha(theme::rgb(0., 0., 0.), 0.15))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        this.projects = None;
                        this.focus_active(window, cx);
                        cx.notify();
                    }))
                    .child(card)
            }))
            .children(edit)
            .children(menu)
            .children(app_menu)
            .children(editor);
        super::frame::frame(root.into_any_element(), &p, window)
    }
}

/// The new window's place: centered on the monitor of the window in front
/// (at launch the main one), at most the screen's size. On
/// Windows the size is the content's and the title bar comes on top, so a
/// window that wouldn't fit with it starts maximized (GNOME does that on
/// its own).
fn initial_bounds(window_size: (f32, f32), display: Option<DisplayId>, cx: &App) -> WindowBounds {
    // Never below the minimum: AppKit and the Linux desktops keep a window
    // from being dragged smaller, not from opening smaller (--window 600x400
    // opened at 600×400, the welcome page cut off on the left).
    let min = super::window_min_size();
    let wanted = size(px(window_size.0).max(min.width), px(window_size.1).max(min.height));
    let bounds = Bounds::centered(display, wanted, cx);
    if cfg!(windows)
        && let Some(screen) = display.and_then(|d| cx.find_display(d)).or_else(|| cx.primary_display()).map(|d| d.visible_bounds())
        && (wanted.width > screen.size.width || wanted.height + px(40.) > screen.size.height)
    {
        return WindowBounds::Maximized(bounds);
    }
    WindowBounds::Windowed(bounds)
}

/// A tab window. Its tab strip moves the window itself (`frame::title_bar`),
/// so AppKit must not: in the title row it would take a tab drag for a window
/// move as well, and the tab never moved (RepoTabBar.swift turns this off for
/// its strip with TabStripHostingView.mouseDownCanMoveWindow). It also stops
/// AppKit from zooming on a double click of its own and from holding back
/// clicks in the title row. Only macOS reads `app_owns_titlebar_drag`.
fn window_options(
    title: impl Into<SharedString>,
    window_size: (f32, f32),
    cx: &mut App,
) -> WindowOptions {
    let display_id = super::frame::front(cx).and_then(|(_, d)| d).map(|d| d.id());
    WindowOptions {
        window_bounds: Some(initial_bounds(window_size, display_id, cx)),
        display_id,
        titlebar: Some(super::frame::titlebar(title)),
        app_owns_titlebar_drag: true,
        window_decorations: super::frame::decorations(),
        app_id: Some("git-cowork".into()),
        window_min_size: Some(super::window_min_size()),
        ..Default::default()
    }
}

/// A window with one tab showing `repo`.
pub fn open_repo_window(
    repo: Repo,
    others: Vec<TabTarget>,
    groups: Vec<tab_groups::Saved>,
    force_dark: Option<bool>,
    start: Start,
    window_size: (f32, f32),
    cx: &mut App,
) {
    let title = format!("{} — git-cowork", repo.name);
    let options = window_options(title, window_size, cx);
    if let Err(e) = open_window(options, cx, move |window, cx| {
        cx.new(|cx| TabsView::with_repo(repo, others, groups, force_dark, start, window, cx))
    }) {
        eprintln!("could not open a window: {e}");
    }
}

/// A window with the last session's tabs (Settings › Reopen repositories at launch).
pub fn open_session_window(
    session: git_cowork_core::session::Session,
    groups: Vec<tab_groups::Saved>,
    force_dark: Option<bool>,
    window_size: (f32, f32),
    cx: &mut App,
) {
    let options = window_options("git-cowork", window_size, cx);
    if let Err(e) = open_window(options, cx, move |window, cx| {
        cx.new(|cx| TabsView::restore(session, groups, force_dark, window, cx))
    }) {
        eprintln!("could not open a window: {e}");
    }
}

/// A window with one welcome tab.
pub fn open_welcome_window(force_dark: Option<bool>, window_size: (f32, f32), cx: &mut App) {
    let options = window_options("git-cowork", window_size, cx);
    if let Err(e) = open_window(options, cx, move |window, cx| cx.new(|cx| TabsView::with_welcome(force_dark, window, cx))) {
        eprintln!("could not open a window: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::WidthHold;
    use std::time::{Duration, Instant};

    #[test]
    fn tabs_keep_their_width_until_the_mouse_leaves() {
        let mut h = WidthHold::default();
        let t0 = Instant::now();
        // Mouse over the row: a tab closes, the width that fits grows; held.
        assert_eq!(h.width(true, 120., t0), (120., false));
        assert_eq!(h.width(true, 150., t0), (120., false));
        // A new tab: narrower at once, and held at that.
        assert_eq!(h.width(true, 100., t0), (100., false));
        assert_eq!(h.width(true, 150., t0), (100., false));
        // The mouse leaves: eases from 100 to 150.
        assert_eq!(h.width(false, 150., t0), (100., true));
        let (mid, easing) = h.width(false, 150., t0 + Duration::from_millis(90));
        assert!(easing && mid > 100. && mid < 150., "{mid}");
        assert_eq!(h.width(false, 150., t0 + Duration::from_millis(200)), (150., false));
        assert_eq!(h.width(false, 160., t0 + Duration::from_millis(300)), (160., false));
        // Back over the row while easing: held where it is.
        let mut h = WidthHold::default();
        h.width(true, 100., t0);
        h.width(false, 150., t0);
        let (w, _) = h.width(true, 150., t0 + Duration::from_millis(90));
        assert!(w > 100. && w < 150., "{w}");
        assert_eq!(h.width(true, 150., t0 + Duration::from_millis(500)), (w, false));
        // Without the mouse: the width that fits, no easing.
        let mut h = WidthHold::default();
        assert_eq!(h.width(false, 120., t0), (120., false));
        assert_eq!(h.width(false, 80., t0), (80., false));
    }
}
