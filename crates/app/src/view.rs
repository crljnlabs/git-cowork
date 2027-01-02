//! The history window: toolbar, tab row, sidebar, commit table with graph,
//! commit inspector and status bar. Layout and sizes follow the Mac app.

mod badge_list;
mod compare;
mod board;
mod help;
mod changes;
mod file_list;
mod cowork;
mod cowork_parts;
mod hub;
mod log_panel;
mod inbox;
mod links;
mod task_start;
mod watch;
pub mod frame;
pub mod auto_fetch;
pub mod cleanup_window;
mod dashboard;
pub mod rebase_sheet;
mod workspace_sheet;
pub mod welcome;
pub mod tabs;
pub mod settings_window;
mod reviews;
mod task_panel;
mod menu;
mod remote;
mod context;
mod pickers;
mod search;
mod sheets;
mod parts;
mod stash;
mod submodules;
mod removals;
pub mod workspace;
pub mod host;
pub mod scan;
pub mod updater;

use std::cell::RefCell;
use std::rc::Rc;
use git_cowork_core::i18n::{tr, trf};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use gpui_kit::prelude::*;
use gpui_kit::*;

use gpui_kit::base::input::Input;
use git_cowork_core::status::ChangeCounts;
use git_cowork_core::git::{self, Badge, Details, RefKind, Repo, SidebarRow};
use git_cowork_core::graph::{Anchor, GraphLine, Span};
use git_cowork_core::history::{HistoryRow, HistoryRows, WipInfo, WipSource};
use git_cowork_core::status::{Area, WorkingStatus};
use crate::theme::{self, Palette, alpha, blend, graph as g, metrics as m};
use changes::{Composer, DiffTarget, OpenDiff};

pub struct HistoryView {
    repo: Repo,
    /// Commits plus WIP rows; list rows index into this.
    rows: HistoryRows,
    /// Selected list row.
    selected: Option<usize>,
    /// The selection while the filter hides its row: the table shows none,
    /// the inspector keeps showing it, and it comes back when the filter
    /// does (HistoryTable.applySelection; model.selection stays).
    kept: Option<(SelKey, HistoryRow)>,
    details: Option<Details>,
    details_task: Option<Task<()>>,
    /// Compare (this app's own): two states and what differs between them.
    compare: Option<compare::CompareState>,
    /// A side marked for "Compare with …".
    compare_mark: Option<compare::Side>,
    hovered: Option<usize>,
    /// HistoryBadgeHover: the row whose badges are expanded, and one about
    /// to expand once the mouse has rested on them.
    badge_list: Option<usize>,
    badge_pending: Option<(usize, Task<()>)>,
    /// Sidebar folders and remotes the user collapsed, by SidebarBuilder id.
    collapsed_groups: HashSet<String>,
    scroll: UniformListScrollHandle,
    force_dark: Option<bool>,
    graph_width: f32,
    focus: FocusHandle,
    /// A file's diff, covering the history.
    open_diff: Option<OpenDiff>,
    composer: Composer,
    /// A git action is running.
    busy: bool,
    /// git's message from the last failed action.
    error: Option<String>,
    collapsed_files: HashSet<&'static str>,
    /// Folder rows closed in tree mode (FileTree ids, "dir:<scope>:<path>").
    collapsed_folders: HashSet<String>,
    hovered_file: Option<SharedString>,
    action_task: Option<Task<()>>,
    refresh_task: Option<Task<()>>,
    /// This tab's worktree vanished and the window was asked to leave it (once).
    left_vanished: bool,
    /// Runs once "Open Here" has loaded this worktree (and no other): what a
    /// pull there found, shown in it (merge or rebase acts on it).
    after_open: Option<(std::path::PathBuf, Box<dyn FnOnce(&mut HistoryView, &mut Context<HistoryView>)>)>,
    diff_task: Option<Task<()>>,
    /// Status of other worktrees, loaded when their WIP row is selected.
    wt_status: HashMap<std::path::PathBuf, WorkingStatus>,
    /// Commits on each submodule's server it hasn't checked out, by path
    /// (counted at the start and after fetches, not on every refresh).
    sub_newer: HashMap<String, usize>,
    sub_newer_task: Option<Task<()>>,
    /// BranchReviewBar: commits on HEAD that aren't on the base, and the base.
    review_ahead: Option<(usize, String)>,
    review_ahead_task: Option<Task<()>>,
    /// RepoModel.stashConflict: the stash (sha) whose pop or apply left
    /// conflicts; Changes offers to delete it once they're resolved.
    stash_conflict: Option<String>,
    wt_task: Option<Task<()>>,
    /// Contents of the selected stash, keyed by its sha.
    stash_contents: Option<(String, git_cowork_core::stash::StashContents)>,
    /// An open "Are you sure?" alert.
    confirm: Option<parts::Confirm>,
    /// What Ctrl+Z takes back (RepoModel.lastUndo).
    last_undo: Option<git_cowork_core::undo::UndoRecord>,
    /// RepoModel.afterIdentity: what runs once the identity sheet saved
    /// (the commit that was waiting). Replaced each time the sheet opens.
    after_identity: Option<parts::AlertAction>,
    /// RepoModel.commitLimit: how many commits a refresh loads.
    commit_limit: usize,
    /// HistoryTable.loadMoreRequestedAt.
    more_requested_at: usize,
    /// UndoHint: the record shown in "Committed · Undo", for 8 seconds
    /// after `last_undo` changes.
    undo_shown: Option<git_cowork_core::undo::UndoRecord>,
    undo_seen: Option<git_cowork_core::undo::UndoRecord>,
    undo_hide: Option<Task<()>>,
    /// CommitPanel: "copied" in place of the sha for a moment.
    sha_copied: bool,
    sha_copied_task: Option<Task<()>>,
    /// The optional history columns shown (HistoryColumn.hiddenColumns),
    /// read from the settings on each render.
    columns: HistoryColumns,
    /// The history's column widths, dragged in its header.
    col_w: ColWidths,
    /// Where the history table starts in the window and how wide it is, from
    /// the last layout, for dragging its column dividers.
    table_frame: (f32, f32),
    /// Where the Author or Date column being dragged started: its left edge
    /// moves as the message gives way, so the drag measures from here.
    col_anchor: Option<(Col, f32)>,
    /// Where the dividers sit in the last layout, for dragging them.
    divider_frame: DividerFrame,
    /// Saves dragged widths once the divider rests.
    _save_widths: Option<Task<()>>,
    _save_log_height: Option<Task<()>>,
    /// Width the inspector got in the last layout (for ViewThatFits-like choices).
    inspector_w: f32,
    /// What's running, for the status bar ("Fetch…").
    busy_label: Option<String>,
    /// An open pop-up menu.
    menu: Option<menu::Menu>,
    /// Which toolbar actions fit (the rest are in the » menu).
    toolbar_fit: Rc<RefCell<ToolbarFit>>,
    log_this_worktree_only: bool,
    /// Runs while a copy button for the log says "Copied".
    log_copied: Option<Task<()>>,
    /// What the last action logged (log::version before and after it).
    last_action: (u64, u64),
    log_scroll: ScrollHandle,
    /// The newest entry the log has shown: a newer one scrolls it down.
    log_seen: std::cell::Cell<u64>,
    /// An open sheet (SheetKind on the Mac).
    sheet: Option<sheets::Sheet>,
    /// Interactive Rebase…, over the tab.
    rebase: Option<(Entity<rebase_sheet::RebaseSheet>, Subscription)>,
    /// The "Filter commits" field.
    search: search::Search,
    /// Diff shown side by side (DiffMode.split).
    diff_split: bool,
    /// History, Board or Reviews (RepoModel.centerMode).
    center: CenterMode,
    /// Tasks and reviews on refs/cowork/main.
    cowork: cowork::Cowork,
    cowork_selection: Option<cowork::CoworkSelection>,
    board: board::BoardFilter,
    /// The text fields of the selected task.
    task_editor: Option<task_panel::TaskEditor>,
    review_editor: Option<reviews::ReviewEditor>,
    inbox: inbox::Inbox,
    watch: watch::Watch,
    auto_fetch: auto_fetch::AutoFetcher,
    review_filter: reviews::ReviewFilter,
    /// The list's filter was settled for this window (ReviewsView.settledFilter).
    review_filter_settled: bool,
    /// A workspace tab: the tree on the left (owned by the tab, kept across repositories).
    workspace: Option<Entity<workspace::WorkspaceState>>,
    _workspace_sub: Option<Subscription>,
    /// Pull requests and CI of the default remote's host (RepoModel.hostStatus).
    host: Option<Entity<host::HostStatus>>,
    _host_sub: Option<Subscription>,
    /// Redraws when a worktree removal starts or ends (any tab).
    _removals_sub: Subscription,
    /// Where the update panel is open (above the status bar's badge).
    update_panel_at: Option<Point<Pixels>>,
    _updater_sub: Subscription,
    /// The host's open pull requests and whether the app can create one,
    /// kept here for the menus, which are built without a context.
    host_menu: HostMenu,
    /// accounts::generation() when the host status last picked its account.
    accounts_seen: u64,
    /// What `git config --get-regexp RepoAccounts.configPattern` printed,
    /// for the status bar's account picker.
    account_config: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CenterMode {
    History,
    Board,
    Reviews,
}

/// RepoView.Layout: column widths, close to GitKraken's defaults.
mod layout {
    pub const SIDEBAR_MIN: f32 = 220.;
    pub const SIDEBAR_MAX: f32 = 440.;
    pub const CENTER_MIN: f32 = 480.;
    pub const INSPECTOR_MIN: f32 = 320.;
    pub const INSPECTOR_IDEAL: f32 = 440.;
    pub const INSPECTOR_MAX: f32 = 680.;
}

/// RepoView.minimumWidth with the sidebar shown, and RepoWindow's minimum
/// height. GPUI sets a window's minimum only when it opens, so it doesn't
/// shrink when the sidebar is hidden (the Mac's does).
pub fn window_min_size() -> Size<Pixels> {
    use layout::*;
    size(px(SIDEBAR_MIN + CENTER_MIN + INSPECTOR_MIN + 2.), px(500.))
}

/// Shows or hides a panel in every tab, and remembers it.
fn change_panels(change: impl FnOnce(&mut git_cowork_core::settings::Settings), cx: &mut App) {
    if let Err(e) = git_cowork_core::settings::update(change) {
        eprintln!("could not save the settings: {e}");
    }
    cx.refresh_windows();
}

/// Every panel around the history away, or all of them back.
/// The workspace list comes back only if it was there.
fn toggle_panels(s: &mut git_cowork_core::settings::Settings) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static HAD_WORKSPACE: AtomicBool = AtomicBool::new(false);
    let show = !(s.workspace_visible || s.sidebar_visible || s.inspector_visible || s.log_visible);
    if !show {
        HAD_WORKSPACE.store(s.workspace_visible, Ordering::Relaxed);
    }
    s.workspace_visible = show && HAD_WORKSPACE.load(Ordering::Relaxed);
    (s.sidebar_visible, s.inspector_visible) = (show, show);
    // The log only goes away with them: it is off by default.
    s.log_visible = false;
}

/// The workspace column, shown or hidden in every tab (Prefs.workspaceVisible).
fn toggle_workspace_column(cx: &mut App) {
    change_panels(|s| s.workspace_visible = !s.workspace_visible, cx);
}

/// The panel on the right comes back when something is picked to be shown in it.
fn show_inspector(cx: &mut App) {
    if !git_cowork_core::settings::current().inspector_visible {
        change_panels(|s| s.inspector_visible = true, cx);
    }
}

/// What the menus need from the host status.
#[derive(Default)]
struct HostMenu {
    pulls: Vec<git_cowork_core::host::HostPull>,
    can_create: bool,
    can_merge: bool,
}

impl HostMenu {
    fn of(s: &host::HostStatus) -> Self {
        HostMenu { pulls: s.pulls.clone(), can_create: s.can_create_pulls(), can_merge: s.can_merge_pulls() }
    }
}

/// HistoryCoworkInfo: what the message cell shows before the subject.
#[derive(Default)]
struct RowMarks {
    /// Id, title, status title, color.
    tasks: Vec<(String, String, &'static str, Rgba)>,
    /// Branch, icon, verdict title, color.
    review: Option<(String, &'static str, &'static str, Rgba)>,
    /// Number, title, color.
    pull: Option<(i64, String, Rgba)>,
    /// State, title.
    ci: Option<(git_cowork_core::host::CIState, &'static str)>,
}

impl RowMarks {
    fn is_empty(&self) -> bool {
        self.tasks.is_empty() && self.review.is_none() && self.pull.is_none() && self.ci.is_none()
    }

    /// The message cell's tooltip.
    fn tooltip(&self) -> String {
        let mut lines: Vec<String> = self.tasks.iter().map(|(id, title, status, _)| format!("{id}  {title} ({status})")).collect();
        if let Some((branch, _, title, _)) = &self.review {
            lines.push(trf("Review of %@: %@", &[&branch, &title]));
        }
        if let Some((n, title, _)) = &self.pull {
            lines.push(format!("#{n}  {title}"));
        }
        if let Some((_, title)) = self.ci {
            lines.push(trf("CI: %@", &[&title]));
        }
        lines.join("\n")
    }
}

/// Which panel a divider sizes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Panel {
    Workspace,
    Sidebar,
    Inspector,
}

/// What is dragged while a divider moves (ResizeDivider); draws nothing.
#[derive(Clone)]
pub struct DraggedDivider(Panel);

impl Render for DraggedDivider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A history column whose right-hand divider is dragged in the header.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Col {
    Refs,
    Graph,
    Message,
    Author,
    Date,
    /// Always the last column: it has no divider of its own.
    Sha,
}

/// What is dragged while a column divider moves; draws nothing.
#[derive(Clone)]
pub struct DraggedColumn(Col);

impl Render for DraggedColumn {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The history's column widths (HistoryColumn.width and minWidth). The
/// columns resize by dragging the dividers in the header, as the Mac's
/// NSTableView columns do (resizingMask .userResizingMask), and like there
/// the widths aren't saved, except that of the branches (this app's own).
/// The graph follows its lanes until it is dragged
/// (graphUserResized); the commit message takes the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ColWidths {
    refs: f32,
    graph: Option<f32>,
    author: f32,
    date: f32,
    sha: f32,
}

impl Default for ColWidths {
    fn default() -> Self {
        ColWidths { refs: g::BADGE_COLUMN, graph: None, author: g::AUTHOR_COLUMN, date: g::DATE_COLUMN, sha: g::SHA_COLUMN }
    }
}

/// HistoryColumn.minWidth.
mod col_min {
    pub const REFS: f32 = 60.;
    pub const GRAPH: f32 = 40.;
    /// Less than the Mac's 160: with every panel open that left the branches
    /// no room to grow.
    pub const MESSAGE: f32 = 80.;
    pub const OTHER: f32 = 50.;
}

/// `v` within lo...hi; lo wins when the range is empty (a narrow window).
fn fit(v: f32, lo: f32, hi: f32) -> f32 {
    v.min(hi).max(lo).round()
}

/// The divider at the right of `col` in the header: a hairline with a
/// wider grip, like the panels' dividers.
fn col_divider(id: &'static str, col: Col, p: &Palette) -> Div {
    div().relative().flex_none().w(px(1.)).h(px(18.)).bg(p.separator).child(
        div()
            .id(id)
            .absolute()
            .top(px(-6.))
            .left(px(-3.))
            .w(px(7.))
            .h(px(30.))
            .occlude()
            .cursor(CursorStyle::ResizeLeftRight)
            .on_drag(DraggedColumn(col), |d: &DraggedColumn, _, _, cx| cx.new(|_| d.clone())),
    )
}

/// The last layout: where the sidebar starts, the window's width, and the
/// range each divider may move in now (RepoView.fitted's ranges).
/// HistoryColumn.optional: which of Author, Date and SHA are shown.
#[derive(Clone, Copy, PartialEq, Eq)]
struct HistoryColumns {
    author: bool,
    date: bool,
    sha: bool,
}

impl HistoryColumns {
    const OPTIONAL: [(&'static str, &'static str); 3] = [("author", "Author"), ("date", "Date"), ("sha", "SHA")];

    fn current() -> Self {
        let hidden = git_cowork_core::settings::current().history_hidden_columns;
        let shown = |c: &str| !hidden.iter().any(|h| h == c);
        HistoryColumns { author: shown("author"), date: shown("date"), sha: shown("sha") }
    }
}

impl HistoryView {
    /// HistoryHeaderMenu: "Columns", then the optional columns, checked
    /// when shown; a choice is saved for every window (setColumn).
    fn open_column_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let cols = self.columns;
        let mut items = vec![menu::MenuItem::disabled(tr("Columns"))];
        for (key, title) in HistoryColumns::OPTIONAL {
            let visible = match key {
                "author" => cols.author,
                "date" => cols.date,
                _ => cols.sha,
            };
            items.push(
                menu::MenuItem::new(tr(title), move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
                    let _ = git_cowork_core::settings::update(|s| {
                        s.history_hidden_columns.retain(|c| c != key);
                        if visible {
                            s.history_hidden_columns.push(key.to_string());
                        }
                    });
                    this.columns = HistoryColumns::current();
                    cx.notify();
                })
                .checked(visible),
            );
        }
        self.open_menu(at, items, cx);
    }
}

#[derive(Default, Clone, Copy)]
struct DividerFrame {
    sidebar_left: f32,
    window_w: f32,
    sidebar: (f32, f32),
    inspector: (f32, f32),
}

/// ResizeDivider: the one-point line, with a wider invisible grip that
/// takes the drag.
fn divider(id: &'static str, panel: Panel, p: &Palette) -> Div {
    div().relative().w(px(1.)).h_full().flex_none().bg(p.panel_divider).child(
        div()
            .id(id)
            .absolute()
            .top_0()
            .left(px(-3.))
            .w(px(7.))
            .h_full()
            .occlude()
            .cursor(CursorStyle::ResizeLeftRight)
            .on_drag(DraggedDivider(panel), |d: &DraggedDivider, _, _, cx| cx.new(|_| d.clone())),
    )
}

/// RepoView.fitted: the center keeps its minimum; sidebar and inspector give
/// up room in proportion, down to their own minimums.
/// A hidden panel takes no room.
fn fitted(total: f32, sidebar: f32, inspector: f32, sidebar_visible: bool, inspector_visible: bool) -> (f32, f32) {
    use layout::*;
    let dividers = sidebar_visible as u8 as f32 + inspector_visible as u8 as f32;
    let room = (total - CENTER_MIN - dividers).max(0.);
    let mut s = if sidebar_visible { sidebar.clamp(SIDEBAR_MIN, SIDEBAR_MAX) } else { 0. };
    let mut i = if inspector_visible { inspector.clamp(INSPECTOR_MIN, INSPECTOR_MAX) } else { 0. };
    let excess = s + i - room;
    let give = if sidebar_visible { s - SIDEBAR_MIN } else { 0. } + if inspector_visible { i - INSPECTOR_MIN } else { 0. };
    if excess > 0. && give > 0. {
        let share = (excess / give).min(1.);
        if sidebar_visible {
            s -= (s - SIDEBAR_MIN) * share;
        }
        if inspector_visible {
            i -= (i - INSPECTOR_MIN) * share;
        }
    }
    (s, i)
}

/// What to show at start (for snapshots): --select N|wip, --diff PATH[:staged].
#[derive(Default, Clone)]
pub struct Start {
    pub select_commit: Option<usize>,
    pub select_wip: bool,
    /// Select the first other worktree's WIP row.
    pub select_worktree: bool,
    /// Select the newest stash's row.
    pub select_stash: bool,
    /// Open the "Discard All" alert (snapshots of the overlay).
    pub ask_discard: bool,
    /// For snapshots: pull-menu, push-menu, problem-push, fetch-log.
    pub demo: Option<String>,
    pub diff: Option<(String, bool)>,
    /// Show diffs side by side.
    pub split: bool,
}

actions!(
    history,
    [
        SelectPrev, SelectNext, ToggleAppearance, CloseDiff, Undo, Confirm, ToggleLog, Fetch, FocusSearch, Refresh, PullAction,
        PushAction, NewBranch, StashAction, PopStash, OpenTerminal, OpenEditor, OpenRepository, ShowHistory, ShowBoard,
        ShowReviews, NewTask, OpenSettings, SelectLeft, SelectRight, MoveTaskLeft, MoveTaskRight, FocusSidebarFilter,
        ToggleWorkspace, DiffCopy, DiffSelectAll, ShowUncommitted, RequestReview, ToggleSidebar, ToggleInspector, CheckForUpdates, RevealInFiles,
        TogglePanels, StageAll, UnstageAll, AddWorktree, RebaseFromHere, BranchPull, OpenOnHost,
        CollapseSidebar, CleanUpBranches
    ]
);

/// Rows for `repo`: its commits plus the WIP rows of this and other worktrees.
fn build_rows(repo: &Repo, search: Option<&search::Search>) -> HistoryRows {
    if let Some(v) = search.and_then(|s| s.visible(&repo.commits)) {
        return HistoryRows::filtered(&v, repo.commits.len(), 1);
    }
    let index: HashMap<&str, usize> = repo.commits.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
    let others = repo
        .worktrees
        .iter()
        .enumerate()
        // A stopped rebase shows too when nothing is left to resolve.
        .filter(|(_, w)| w.path != repo.path && !w.is_bare && (w.changes > 0 || w.in_progress.is_some()))
        .filter_map(|(i, w)| {
            let head = *index.get(w.head.as_deref()?)?;
            Some((i, w.branch_name().map(str::to_string), w.changes, head))
        })
        .collect();
    let stashes = repo
        .stashes
        .iter()
        .enumerate()
        .filter_map(|(i, s)| Some((i, s.branch().map(str::to_string), *index.get(s.parent.as_deref()?)?)))
        .collect();
    let src = WipSource { changes: repo.status.change_count(), in_progress: repo.status.operation.is_some(), head: index.get(repo.head_id.as_str()).copied(), others, stashes };
    HistoryRows::build(&repo.graph, &src)
}

/// A window with one tab showing `repo`.
pub fn open_repo_window(repo: Repo, others: Vec<git_cowork_core::session::TabTarget>, groups: Vec<git_cowork_core::tab_groups::Saved>, force_dark: Option<bool>, start: Start, window_size: (f32, f32), cx: &mut App) {
    tabs::open_repo_window(repo, others, groups, force_dark, start, window_size, cx);
}

/// Puts the repository's main checkout first in the recent list.
pub fn remember(repo: &Repo) {
    // Snapshots and tests set GIT_COWORK_NO_RECENT so throwaway repos stay out of the list.
    if std::env::var_os("GIT_COWORK_NO_RECENT").is_none() {
        let main = repo.worktrees.iter().find(|w| w.is_main).map(|w| w.path.clone()).unwrap_or_else(|| repo.path.clone());
        pickers::remember_repo(&main);
    }
}

/// Rounded square path: (x0, y0, x1, y1, corner radius, bezier handle).
fn rounded_square(b: &mut PathBuilder, at: &impl Fn(f32, f32) -> Point<Pixels>, (x0, y0, x1, y1, q, k): (f32, f32, f32, f32, f32, f32)) {
    b.move_to(at(x0 + q, y0));
    b.line_to(at(x1 - q, y0));
    b.cubic_bezier_to(at(x1, y0 + q), at(x1 - q + k, y0), at(x1, y0 + q - k));
    b.line_to(at(x1, y1 - q));
    b.cubic_bezier_to(at(x1 - q, y1), at(x1, y1 - q + k), at(x1 - q + k, y1));
    b.line_to(at(x0 + q, y1));
    b.cubic_bezier_to(at(x0, y1 - q), at(x0 + q - k, y1), at(x0, y1 - q + k));
    b.line_to(at(x0, y0 + q));
    b.cubic_bezier_to(at(x0 + q, y0), at(x0, y0 + q - k), at(x0 + q - k, y0));
    b.close();
}

fn graph_width(rows: &HistoryRows) -> f32 {
    (g::INSET + rows.max_lanes.max(1) as f32 * g::LANE + g::INSET).clamp(g::MIN_WIDTH, g::MAX_WIDTH)
}

/// Subject of a commit off the current branch: the label color with its
/// alpha set to `DIMMED`, not multiplied, like NSColor.withAlphaComponent
/// in HistoryCell.primaryText.
fn dimmed_text(p: &Palette) -> Rgba {
    Rgba { a: g::DIMMED, ..p.text }
}

/// A selection that survives a rebuild of the rows.
#[derive(Clone, PartialEq)]
enum SelKey {
    Wip,
    Stash(String),
    Worktree(std::path::PathBuf),
    Commit(String),
}

impl HistoryView {
    pub fn new(repo: Repo, force_dark: Option<bool>, start: Start, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rows = build_rows(&repo, None);
        let repo_path = repo.path.clone();
        let graph_width = graph_width(&rows);
        let head_commit = start
            .select_commit
            .filter(|&i| i < repo.commits.len())
            .or_else(|| repo.commits.iter().position(|c| c.id == repo.head_id));
        let other = rows.rows.iter().position(|r| matches!(r, HistoryRow::OtherWip(_)));
        let stash_row = rows.rows.iter().position(|r| matches!(r, HistoryRow::Stash(_)));
        let first = if start.select_wip {
            rows.wip_row()
        } else if start.select_worktree {
            other
        } else if start.select_stash {
            stash_row
        } else if start.select_commit.is_some() {
            None
        } else {
            // RepoModel.selection starts at .workingCopy: the working
            // copy's row when there are changes (HistoryTable.headRow),
            // else HEAD's commit.
            rows.wip_row()
        }.or_else(|| head_commit.and_then(|i| rows.row_of_commit(i)));
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let scroll = UniformListScrollHandle::new();
        if let Some(h) = first {
            scroll.scroll_to_item(h, ScrollStrategy::Center);
        }
        let composer = Composer::new(window, cx);
        let search = search::Search::new(window, cx);
        let mut view = HistoryView {
            repo,
            rows,
            selected: None,
            kept: None,
            details: None,
            details_task: None,
            compare: None,
            compare_mark: None,
            hovered: None,
            badge_list: None,
            badge_pending: None,
            collapsed_groups: HashSet::new(),
            scroll,
            force_dark,
            graph_width,
            focus,
            open_diff: None,
            composer,
            busy: false,
            error: None,
            collapsed_files: HashSet::new(),
            collapsed_folders: HashSet::new(),
            hovered_file: None,
            action_task: None,
            refresh_task: None,
            left_vanished: false,
            after_open: None,
            diff_task: None,
            wt_status: HashMap::new(),
            sub_newer: HashMap::new(),
            sub_newer_task: None,
            review_ahead: None,
            review_ahead_task: None,
            stash_conflict: None,
            wt_task: None,
            stash_contents: None,
            confirm: None,
            last_undo: None,
            after_identity: None,
            commit_limit: git_cowork_core::git::FIRST_COMMITS,
            more_requested_at: 0,
            undo_shown: None,
            undo_seen: None,
            undo_hide: None,
            sha_copied: false,
            sha_copied_task: None,
            columns: HistoryColumns::current(),
            col_w: ColWidths::default(),
            table_frame: (0., 0.),
            col_anchor: None,
            divider_frame: DividerFrame::default(),
            _save_widths: None,
            _save_log_height: None,
            inspector_w: layout::INSPECTOR_IDEAL,
            busy_label: None,
            menu: None,
            toolbar_fit: Default::default(),
            log_this_worktree_only: true,
            log_copied: None,
            last_action: (0, 0),
            log_scroll: ScrollHandle::new(),
            log_seen: Default::default(),
            sheet: None,
            rebase: None,
            search,
            diff_split: start.split,
            center: CenterMode::History,
            cowork: cowork::Cowork::new(repo_path),
            cowork_selection: None,
            board: board::BoardFilter::default(),
            task_editor: None,
            review_editor: None,
            inbox: Default::default(),
            watch: Default::default(),
            auto_fetch: Default::default(),
            review_filter: Default::default(),
            review_filter_settled: false,
            workspace: None,
            _workspace_sub: None,
            host: None,
            _host_sub: None,
            _removals_sub: cx.observe_global::<removals::WorktreeRemovals>(|_, cx| cx.notify()),
            update_panel_at: None,
            _updater_sub: {
                let u = updater::Updater::shared(cx);
                cx.observe(&u, |_, _, cx| cx.notify())
            },
            host_menu: HostMenu::default(),
            accounts_seen: crate::accounts::generation(),
            account_config: String::new(),
        };
        // A workspace tab without a repository (chooser) has nothing to watch.
        if !view.choosing() {
            view.start_cowork(window, cx);
            view.update_host_status(false, cx);
            view.count_review_ahead(cx);
            view.restart_watcher(cx);
            view.start_auto_fetch(cx);
            view.count_submodule_news(false, cx);
        }
        if let Some(h) = first {
            view.select(h, cx);
        }
        if start.ask_discard {
            let files = view.repo.status.unstaged_and_untracked();
            view.discard(files, cx);
        }
        match start.demo.as_deref() {
            Some(d) if d.starts_with("search:") => {
                let q = d["search:".len()..].to_string();
                view.search.input.update(cx, |s, cx| s.set_value(q, window, cx));
                view.search_changed(cx);
            }
            Some("branch-picker") => {
                let items = view.branch_menu();
                view.open_menu(point(px(300.), px(m::TABBAR + m::TOOLBAR - 4.)), items, cx);
            }
            Some(d) if d.starts_with("checkout:") => {
                // checkout:BRANCH: what checking it out does here, e.g. where
                // WorktreeCheckout sends it (git-cowork PR #61).
                let name = d["checkout:".len()..].to_string();
                view.checkout_local(name, window, cx);
            }
            // checkout-pull:REMOTE/BRANCH: a double-click on that remote
            // branch (checkoutAndPull), e.g. from a linked worktree.
            Some(d) if d.starts_with("checkout-pull:") => {
                let name = d["checkout-pull:".len()..].to_string();
                view.checkout_and_pull(name, window, cx);
            }
            Some("worktree-picker") => {
                let items = view.worktree_menu();
                view.open_menu(point(px(150.), px(m::TABBAR + m::TOOLBAR - 4.)), items, cx);
            }
            Some("repo-picker") => {
                let items = view.repository_menu();
                view.open_menu(point(px(40.), px(m::TABBAR + m::TOOLBAR - 4.)), items, cx);
            }
            // Check for Updates… from the repository menu.
            Some("update-check") => view.check_for_updates(cx),
            // The update panel, as a click on the badge opens it once the check found one.
            Some("update-panel") => {
                let at = point(window.viewport_size().width * 0.7, window.viewport_size().height - px(m::STATUSBAR + 4.));
                let check = updater::Updater::check(&updater::Updater::shared(cx), cx);
                cx.spawn(async move |this, cx| {
                    if check.await {
                        this.update(cx, |this, cx| {
                            this.update_panel_at = Some(at);
                            cx.notify();
                        })
                        .ok();
                    }
                })
                .detach();
            }
            Some(d) if d.starts_with("side-menu:") => {
                let name = d["side-menu:".len()..].to_string();
                let items = view.sidebar_local_menu(name);
                view.open_menu(point(px(150.), px(m::TOOLBAR + m::TABBAR + 120.)), items, cx);
            }
            Some(d) if d.starts_with("row-menu:") => {
                // row-menu:N[:sub] opens row N's menu (and its first submenu).
                let mut parts = d.split(':').skip(1);
                let ix: usize = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                let sub = parts.next().is_some();
                view.select(ix, cx);
                let items = view.row_menu(ix);
                let y = m::TOOLBAR + m::TABBAR + m::PANEL_HEADER + 1. + g::ROW * (ix as f32 + 0.6);
                view.open_menu(point(px(520.), px(y)), items, cx);
                if sub && let Some(menu) = view.menu.as_mut() {
                    menu.open_sub = menu.items.iter().position(|i| matches!(i, menu::MenuItem::Submenu { .. }));
                }
            }
            Some("pull-menu") => {
                let items = view.pull_menu();
                view.open_menu(point(px(620.), px(m::TABBAR + m::TOOLBAR - 4.)), items, cx);
            }
            Some("push-menu") => {
                let items = view.push_menu();
                view.open_menu(point(px(668.), px(m::TABBAR + m::TOOLBAR - 4.)), items, cx);
            }
            Some("problem-push") => {
                let e = git_cowork_core::run::GitError {
                    args: vec!["push".into()],
                    message: "To github.com:o/r.git\n ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs to 'github.com:o/r.git'\nhint: Updates were rejected because the remote contains work that you do not\nhint: have locally.".into(),
                };
                view.report(tr("Push"), e, cx);
                if let Some(c) = view.confirm.as_mut() {
                    c.show_details = true;
                }
            }
            Some("cleanup") => cleanup_window::open(&view, window, cx),
            Some(d) if d.starts_with("delete:") => view.ask_delete_branch(d["delete:".len()..].into(), window, cx),
            // The expanded badges of the first commit with several, and the menu of one.
            Some("badge-menu") => {
                if let Some((ix, i)) = view.repo.commits.iter().position(|c| c.badges.len() > 1).and_then(|i| Some((view.rows.row_of_commit(i)?, i))) {
                    view.badge_list = Some(ix);
                    let name = view.repo.commits[i].badges.last().map(|b| b.name.clone());
                    let items = view.commit_menu_for(i, name.as_deref());
                    view.open_menu(point(px(420.), px(180.)), items, cx);
                }
            }
            Some("sheet-branch") => view.open_sheet(sheets::SheetKind::NewBranch { from: "main".into(), label: "main".into() }, window, cx),
            Some("sheet-worktree") => view.open_sheet(sheets::SheetKind::AddWorktree { base: Some("main".into()) }, window, cx),
            Some("push-where") => view.ask_push_target("feat/analysis-authoring".into(), "origin/development".into(), "origin".into(), false, cx),
            // `push-where:BRANCH`: a long name stacks the buttons.
            Some(d) if d.starts_with("push-where:") => view.ask_push_target(d["push-where:".len()..].into(), "origin/development".into(), "origin".into(), false, cx),
            Some("sheet-push-other") => view.open_sheet(sheets::SheetKind::PushTarget { branch: "feat/analysis-authoring".into(), force: false, other: true }, window, cx),
            Some("sheet-push") => view.open_sheet(sheets::SheetKind::PushTarget { branch: "feature/login".into(), force: false, other: false }, window, cx),
            Some("sheet-stash") => view.open_sheet(sheets::SheetKind::Stash, window, cx),
            Some("sheet-tag") => {
                let sha = view.repo.head_id.clone();
                view.open_sheet(sheets::SheetKind::NewTag { sha }, window, cx)
            }
            Some("sheet-rename") => view.open_sheet(sheets::SheetKind::RenameBranch("claude/fix-login".into()), window, cx),
            Some("sheet-remote") => view.open_sheet(sheets::SheetKind::AddRemote { then_push: None }, window, cx),
            Some(d) if d.starts_with("board") => {
                view.center = CenterMode::Board;
                // board:CW-xxxx selects that task.
                if let Some(id) = d.strip_prefix("board:") {
                    view.cowork_selection = Some(cowork::CoworkSelection::Task(id.to_string()));
                }
            }
            // sheet-merge:N: Merge Pull Request #N, once the list is there.
            Some(d) if d.starts_with("sheet-merge:") => {
                let number = d["sheet-merge:".len()..].parse().unwrap_or(0);
                cx.spawn_in(window, async move |this, cx| {
                    for _ in 0..100 {
                        let opened = this.update_in(cx, |this, window, cx| {
                            let listed = this.host_menu.pulls.iter().any(|p| p.number == number);
                            if listed {
                                this.open_sheet(sheets::SheetKind::MergePull { number }, window, cx);
                            }
                            listed
                        });
                        if opened.unwrap_or(true) {
                            break;
                        }
                        cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                    }
                })
                .detach();
            }
            Some("team") => view.open_sheet(sheets::SheetKind::Team, window, cx),
            Some(d) if d == "settings" || d.starts_with("settings:") => {
                let dark = view.force_dark;
                // settings:git opens the Git tab.
                let tab = d.strip_prefix("settings:").and_then(settings_window::SettingsTab::named);
                cx.defer(move |cx| settings_window::open_settings_at(dark, tab, cx));
            }
            Some("inbox") => {
                let w = f32::from(window.viewport_size().width);
                view.inbox.open_at = Some(point(px(w - 690.), px(m::TOOLBAR - 2.)));
            }
            Some(d) if d.starts_with("request-review:") => {
                view.center = CenterMode::Reviews;
                view.request_review_sheet(d["request-review:".len()..].to_string(), window, cx);
            }
            Some(d) if d.starts_with("reviews") => {
                view.center = CenterMode::Reviews;
                // reviews:R-xxxx selects that review.
                if let Some(id) = d.strip_prefix("reviews:") {
                    view.cowork_selection = Some(cowork::CoworkSelection::Review(id.to_string()));
                }
            }
            Some(d) if d.starts_with("new-task") => {
                view.center = CenterMode::Board;
                view.new_task_sheet(git_cowork_core::cowork::models::TaskStatus::Todo, window, cx);
            }
            Some("fetch-log") => {
                change_panels(|s| s.log_visible = true, cx);
                view.fetch(window, cx);
            }
            _ => {}
        }
        if let Some((path, staged)) = start.diff {
            let st = &view.repo.status;
            let found = st.all().into_iter().find(|f| f.path == path && (f.area == Area::Staged) == staged);
            if let Some(f) = found {
                view.open_diff(DiffTarget::Working(f), cx);
            }
        }
        view
    }

    /// Contents of the stash whose row is selected, once loaded.
    fn selected_stash_contents(&self) -> Option<&git_cowork_core::stash::StashContents> {
        let HistoryRow::Stash(i) = self.rows.rows.get(self.selected?)? else { return None };
        let sha = &self.repo.stashes.get(*i)?.sha;
        self.stash_contents.as_ref().filter(|(s, _)| s == sha).map(|(_, c)| c)
    }

    fn sel_key(&self) -> Option<SelKey> {
        let Some(sel) = self.selected else { return self.kept.as_ref().map(|k| k.0.clone()) };
        Some(match self.rows.rows.get(sel)? {
            HistoryRow::Wip => SelKey::Wip,
            HistoryRow::OtherWip(w) => SelKey::Worktree(self.repo.worktrees.get(*w)?.path.clone()),
            HistoryRow::Stash(i) => SelKey::Stash(self.repo.stashes.get(*i)?.sha.clone()),
            HistoryRow::Commit(i) => SelKey::Commit(self.repo.commits[*i].id.clone()),
        })
    }

    fn row_of(&self, key: &SelKey) -> Option<usize> {
        self.rows.rows.iter().position(|r| match (r, key) {
            (HistoryRow::Wip, SelKey::Wip) => true,
            (HistoryRow::OtherWip(w), SelKey::Worktree(p)) => self.repo.worktrees.get(*w).is_some_and(|x| &x.path == p),
            (HistoryRow::Stash(i), SelKey::Stash(sha)) => self.repo.stashes.get(*i).is_some_and(|x| &x.sha == sha),
            (HistoryRow::Commit(i), SelKey::Commit(id)) => &self.repo.commits[*i].id == id,
            _ => false,
        })
    }

    /// The row `key` stands for in the repository, shown or not.
    fn row_in_repo(&self, key: &SelKey) -> Option<HistoryRow> {
        match key {
            SelKey::Wip => Some(HistoryRow::Wip),
            SelKey::Worktree(p) => self.repo.worktrees.iter().position(|w| &w.path == p).map(HistoryRow::OtherWip),
            SelKey::Stash(sha) => self.repo.stashes.iter().position(|s| &s.sha == sha).map(HistoryRow::Stash),
            SelKey::Commit(id) => self.repo.commits.iter().position(|c| &c.id == id).map(HistoryRow::Commit),
        }
    }

    /// While filtering, a selection the filter hides is kept (not shown in
    /// the table); returns whether it was.
    fn keep_hidden(&mut self, key: Option<SelKey>) -> bool {
        self.kept = key.filter(|_| self.search.filtering()).and_then(|k| self.row_in_repo(&k).map(|r| (k, r)));
        self.kept.is_some()
    }

    /// New rows for the current repo; keeps the selection on the same thing.
    fn rebuild_rows(&mut self) {
        let key = self.sel_key();
        self.rows = build_rows(&self.repo, Some(&self.search));
        // One lane while filtering (HistoryColumns.autoSizeGraphColumn).
        self.graph_width = graph_width(&self.rows);
        let head = self.repo.commits.iter().position(|c| c.id == self.repo.head_id).and_then(|i| self.rows.row_of_commit(i));
        let row = key.as_ref().and_then(|k| self.row_of(k));
        self.selected = match row {
            Some(r) => {
                self.kept = None;
                Some(r)
            }
            None if self.keep_hidden(key) => None,
            // A WIP that disappeared (all committed): select HEAD instead.
            None => head,
        };
        self.hovered = None;
        // Row numbers changed: an open badge list would show another commit.
        self.badge_list = None;
        self.badge_pending = None;
    }

    fn replace_repo(&mut self, repo: Repo, cx: &mut Context<Self>) {
        let key = self.sel_key();
        self.repo = repo;
        // Another worktree in this tab: the Mac makes a new RepoModel and so
        // a new CoworkStore(root:) for it (RepoWindow, RepoModel.init). The
        // cowork ref is shared by all worktrees, so what is loaded stays, but
        // git must run here: the old folder may be gone (Remove Worktree).
        if self.cowork.repo.root != self.repo.path {
            self.cowork.repo.root = self.repo.path.clone();
        }
        self.wt_status.clear();
        self.rows = build_rows(&self.repo, Some(&self.search));
        // One lane while filtering (HistoryColumns.autoSizeGraphColumn).
        self.graph_width = graph_width(&self.rows);
        self.hovered = None;
        self.badge_list = None;
        self.badge_pending = None;
        let head = self.repo.commits.iter().position(|c| c.id == self.repo.head_id).and_then(|i| self.rows.row_of_commit(i));
        let shown = key.as_ref().and_then(|k| self.row_of(k));
        let row = if shown.is_none() && self.keep_hidden(key) {
            None
        } else {
            self.kept = None;
            shown.or(head)
        };
        self.selected = None;
        if let Some(r) = row {
            self.select_row(r, false, cx);
        }
        // file: / change: again over the new history.
        if self.search.query.searches_history() {
            self.run_history_search(cx);
        }
        self.count_review_ahead(cx);
        // A fetch may have moved a compared branch.
        self.load_compare(cx);
        // Worktrees may have come or gone.
        self.restart_watcher(cx);
        self.update_host_status(false, cx);
        // Another worktree here (Open Here, ✕): the tree marks it.
        if let Some(state) = self.workspace.clone() {
            let real = git_cowork_core::workspace::real(&self.repo.path.to_string_lossy());
            state.update(cx, |s, cx| {
                if s.current.as_deref() != Some(real.as_str()) {
                    s.current = Some(real);
                    s.reload(cx);
                    cx.notify();
                }
            });
        }
    }

    /// A menu, sheet or alert is up: shortcuts that start git or open
    /// things wait.
    fn modal_open(&self) -> bool {
        self.menu.is_some() || self.sheet.is_some() || self.confirm.is_some()
    }

    /// Show Uncommitted Changes: History, the working copy selected, no diff.
    fn show_uncommitted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_center(CenterMode::History, window, cx);
        self.close_diff(cx);
        show_inspector(cx);
        if let Some(ix) = self.rows.rows.iter().position(|r| matches!(r, HistoryRow::Wip)) {
            self.select(ix, cx);
        }
    }

    /// When conflicts appear in this worktree (a rebase, merge, cherry-pick,
    /// revert or pull stopped), its working-copy row is selected, so the
    /// conflicted files are in front at once. `had`: conflicts before the
    /// refresh, `path`: the worktree it was started for. This app's own (the
    /// user asked for it); the Swift app left the selection where it was.
    /// Also when git solved them all like last time: it stopped to be checked.
    fn reveal_new_conflicts(&mut self, had: (bool, bool), path: &std::path::Path, cx: &mut Context<Self>) {
        let (conflicts, operation) = had;
        let st = &self.repo.status;
        let new = (!conflicts && !st.conflicted.is_empty()) || (!operation && st.operation.is_some());
        if !new || self.repo.path != path {
            return;
        }
        if let Some(ix) = self.rows.rows.iter().position(|r| matches!(r, HistoryRow::Wip)) {
            self.close_diff(cx);
            self.select_row(ix, true, cx);
        }
    }

    /// RepoModel.loadMoreCommits: 3,000 more, once the current limit has
    /// actually loaded (a refresh in flight must not grow it twice).
    fn load_more_commits(&mut self, cx: &mut Context<Self>) {
        if !self.repo.has_more || self.repo.commits.len() < self.commit_limit {
            return;
        }
        self.commit_limit += git_cowork_core::git::MORE_COMMITS;
        self.refresh(changes::Refresh::All, cx);
    }

    fn shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>)) {
        if !self.modal_open() {
            f(self, window, cx)
        }
    }

    fn palette(&self, window: &Window) -> Palette {
        palette_for(self.force_dark, window)
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        // Picking one row ends a comparison of two.
        self.end_compare(cx);
        self.select_row(ix, true, cx);
    }

    /// `reveal`: scroll the row into view. A reload keeps the scroll
    /// position (HistoryTable.applySelection scrolls only on first load or
    /// an explicit reveal), so loading more history doesn't jump to the top.
    fn select_row(&mut self, ix: usize, reveal: bool, cx: &mut Context<Self>) {
        if self.selected == Some(ix) {
            return;
        }
        self.selected = Some(ix);
        self.kept = None;
        self.details = None;
        self.details_task = None;
        if reveal {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
        let i = match self.rows.rows[ix] {
            HistoryRow::Commit(i) => i,
            HistoryRow::OtherWip(w) => {
                self.load_worktree_status(w, cx);
                cx.notify();
                return;
            }
            HistoryRow::Stash(i) => {
                self.load_stash(i, cx);
                cx.notify();
                return;
            }
            HistoryRow::Wip => {
                cx.notify();
                return;
            }
        };
        // git show runs in the background; arrow keys never wait for it.
        let path = self.repo.path.clone();
        let id = self.repo.commits[i].id.clone();
        let parent = self.repo.commits[i].parents.first().cloned();
        // CommitPanel: the selected commit's CI, if it is due.
        if let Some(h) = self.host.clone() {
            host::HostStatus::look_up(&h, id.clone(), cx);
        }
        let key = SelKey::Commit(id.clone());
        self.details_task = Some(cx.spawn(async move |this, cx| {
            let d = cx.background_executor().spawn(async move { git::details(&path, &id, parent.as_deref()) }).await;
            this.update(cx, |this, cx| {
                // By what is selected, not by row: a filter typed meanwhile
                // moves the row, or hides it and keeps the selection
                // (`kept`), whose details still show (CommitPanel).
                if this.sel_key().as_ref() == Some(&key) {
                    this.details = Some(d);
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn select_prev(&mut self, _: &SelectPrev, _: &mut Window, cx: &mut Context<Self>) {
        if self.cowork_arrow(0, -1, cx) {
            return;
        }
        let ix = self.selected.map_or(0, |i| i.saturating_sub(1));
        self.select(ix, cx);
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if self.cowork_arrow(0, 1, cx) {
            return;
        }
        let last = self.rows.len().saturating_sub(1);
        let ix = self.selected.map_or(0, |i| (i + 1).min(last));
        self.select(ix, cx);
    }

    fn close_diff_action(&mut self, _: &CloseDiff, window: &mut Window, cx: &mut Context<Self>) {
        // Esc closes an open alert first.
        if self.close_menu(cx) {
            return;
        }
        if self.inbox.open_at.take().is_some() || self.update_panel_at.take().is_some() {
            cx.notify();
            return;
        }
        if self.close_sheet(window, cx) {
            return;
        }
        if self.confirm.is_some() {
            self.confirm_no(window, cx);
            return;
        }
        // The diff first, then the comparison it came from.
        if self.open_diff.is_none() && self.compare.is_some() {
            self.end_compare(cx);
            return;
        }
        self.close_diff(cx);
    }

    /// History | Board | Reviews. Leaving the board saves the open task.
    fn set_center(&mut self, mode: CenterMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.center == mode && self.open_diff.is_none() {
            return;
        }
        self.open_diff = None;
        self.center = mode;
        if mode != CenterMode::Board {
            self.close_task_editor(window, cx);
        }
        cx.notify();
    }

    fn toggle_appearance(&mut self, _: &ToggleAppearance, window: &mut Window, cx: &mut Context<Self>) {
        let dark = self.palette(window).dark;
        self.force_dark = Some(!dark);
        cx.notify();
    }
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectPrev, Some("History")),
        KeyBinding::new("down", SelectNext, Some("History")),
        KeyBinding::new("left", SelectLeft, Some("History")),
        KeyBinding::new("right", SelectRight, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-left"), MoveTaskLeft, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-right"), MoveTaskRight, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-d"), ToggleAppearance, Some("History")),
        KeyBinding::new("escape", CloseDiff, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-z"), Undo, Some("History")),
        // DiffCanvas: ⌘C / ⌘A on the selected diff rows.
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-c"), DiffCopy, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-a"), DiffSelectAll, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-j"), ToggleLog, Some("History")),
        // ⌃⌘P on the Mac.
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-p"), ToggleWorkspace, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-p"), ToggleWorkspace, Some("Chooser")),
        KeyBinding::new("escape", CloseDiff, Some("Chooser")),
        KeyBinding::new("enter", Confirm, Some("Chooser")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-f"), Fetch, Some("History")),
        KeyBinding::new("enter", Confirm, Some("History")),
        // AppCommands.swift, with Ctrl for ⌘.
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-f"), FocusSearch, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-f"), FocusSidebarFilter, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-r"), Refresh, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-l"), PullAction, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-p"), PushAction, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-b"), NewBranch, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-s"), StashAction, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-shift-s"), PopStash, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-t"), OpenTerminal, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-e"), OpenEditor, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-o"), OpenRepository, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-1"), ShowHistory, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-2"), ShowBoard, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-3"), ShowReviews, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-t"), NewTask, Some("History")),
        // AppCommands: Show Uncommitted Changes (⌘0), Request Review (⇧⌘R),
        // and RepoToolbar's sidebar button (⌃⌘S).
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-0"), ShowUncommitted, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-r"), RequestReview, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-s"), ToggleSidebar, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-i"), ToggleInspector, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-,"), OpenSettings, Some("History")),
        // This app's own.
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-0"), TogglePanels, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-a"), StageAll, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-u"), UnstageAll, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-w"), AddWorktree, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-k"), CleanUpBranches, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-c"), CollapseSidebar, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-b"), RebaseFromHere, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-g"), BranchPull, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-g"), OpenOnHost, Some("History")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-alt-r"), RevealInFiles, Some("History")),
    ]);
}

// ---------------------------------------------------------------- helpers

/// --dark/--light, else Settings › Appearance, else the desktop's.
pub fn palette_for(force_dark: Option<bool>, window: &Window) -> Palette {
    use git_cowork_core::settings::{Appearance, current};
    let dark = force_dark.unwrap_or_else(|| match current().appearance {
        Appearance::Dark => true,
        Appearance::Light => false,
        Appearance::System => matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
    });
    if dark { Palette::dark() } else { Palette::light() }
}

fn icon(name: &str, size: f32, color: Rgba) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).flex_none().size(px(size)).text_color(color)
}

/// What another worktree is in the middle of, for its sidebar row and its
/// "// WIP" row: the chip's text ("Rebase 65/77") and its help text. This
/// app's own; the Swift app showed such a worktree as "detached".
fn in_progress_texts(w: &git_cowork_core::git::Worktree) -> Option<(String, String)> {
    let op = w.in_progress.as_ref()?;
    let title = tr(op.operation.title());
    let short = match op.step {
        Some((now, all)) => format!("{title} {now}/{all}"),
        None => title.to_string(),
    };
    let mut help_text = trf("%@ in progress", &[&title]);
    if let Some(b) = &op.branch {
        help_text = format!("{help_text}: {b}");
    }
    if let Some((now, all)) = op.step {
        help_text = format!("{help_text}\n{}", trf("Step %lld of %lld", &[&now, &all]));
    }
    match w.conflicts {
        0 => {}
        1 => help_text = format!("{help_text}\n{}", tr("1 file with a conflict")),
        n => help_text = format!("{help_text}\n{}", trf("%lld files with conflicts", &[&n])),
    }
    Some((short, format!("{help_text}\n{}", tr("Double-click to open the worktree and continue there."))))
}

/// The chip of in_progress_texts: tinted like a conflict while one is open.
fn in_progress_chip(id: SharedString, short: String, help_text: String, conflicts: usize, p: &Palette) -> Stateful<Div> {
    let tint = if conflicts > 0 { p.conflicted } else { p.modified };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(3.))
        .h(px(16.))
        .px(px(5.))
        .rounded(px(4.))
        .bg(alpha(tint, 0.16))
        .child(icon(if conflicts > 0 { "triangle-alert" } else { "git-commit-horizontal" }, 11., p.readable_tint(tint)))
        .child(text(short, 11., p.readable_tint(tint)).font_weight(FontWeight::MEDIUM))
        .tooltip(help::help(help_text, p.dark))
}

/// SidebarStyle and the sidebar List around it, measured on git-cowork:
/// row content 20 pt from the sidebar's edges (the List's cell padding plus
/// SidebarStyle.rowInsets), the band 4 pt outside it (bandInset) and 1 pt
/// inside the row's top and bottom, the first row 10 pt below the filter.
mod side {
    pub const CONTENT: f32 = 20.;
    pub const BAND: f32 = 16.;
    pub const BAND_Y: f32 = 1.;
    pub const BAND_H: f32 = crate::theme::metrics::ROW - 2. * BAND_Y;
    pub const RADIUS: f32 = 6.;
    pub const TOP: f32 = 10.;
    /// SidebarRowLayout: HStack(spacing: Space.s), a chevron column
    /// (chevronWidth), an icon column (iconWidth), one indent per level.
    pub const GAP: f32 = 4.;
    pub const CHEVRON: f32 = 10.;
    pub const ICON: f32 = 16.;
    pub const INDENT: f32 = CHEVRON + GAP;
    /// Where a row's text starts at depth 0 (SidebarNoteRow lines up there).
    pub const TEXT: f32 = CONTENT + CHEVRON + GAP + ICON + GAP;

    /// A banded row's padding before its icon column: inside the band, past
    /// the indent and the empty chevron column.
    pub fn lead(depth: usize) -> f32 {
        CONTENT - BAND + depth as f32 * INDENT + CHEVRON + GAP
    }
}

/// A small icon button in the sidebar, like HeaderAddButton.
fn side_button(id: &'static str, ic: &'static str, p: &Palette) -> Stateful<Div> {
    div().id(id).flex_none().size(px(20.)).flex().items_center().justify_center().rounded(px(4.)).cursor_pointer().hover(|s| s.bg(p.hover)).child(icon(ic, 13., p.secondary))
}

/// Opens or closes a sidebar section or group, in every tab.
fn toggle_section(key: &str, cx: &mut App) {
    change_panels(
        |s| match s.sidebar_collapsed.iter().position(|k| k == key) {
            Some(i) => drop(s.sidebar_collapsed.remove(i)),
            None => s.sidebar_collapsed.push(key.into()),
        },
        cx,
    );
}

/// SidebarIcon: a symbol centered in the icon column.
fn side_icon(el: impl IntoElement) -> Div {
    div().w(px(side::ICON)).flex_none().flex().justify_center().child(el)
}

/// SidebarRowLayout's leading column: a chevron, the current worktree's dot,
/// or nothing.
fn side_chevron<E: IntoElement>(el: Option<E>) -> Div {
    div().w(px(side::CHEVRON)).flex_none().flex().justify_center().children(el)
}

/// Fetch, Pull, Push, Branch, Worktree, Stash, Pop, Terminal, Editor.
const TOOLBAR_ACTIONS: usize = 9;
/// Toolbar row padding and gaps, measured on git-cowork: its sidebar
/// toggle's icon 8 pt from the left edge (4 + HoverFillStyle's 4), the
/// search field 2 pt from the right one.
const TOOLBAR_LEFT: f32 = 4.;
const TOOLBAR_RIGHT: f32 = 2.;
const TOOLBAR_GAP: f32 = 6.;

/// The toolbar actions' widths when last shown, and how many trailing ones
/// are in the » menu now.
#[derive(Default)]
struct ToolbarFit {
    widths: [f32; TOOLBAR_ACTIONS],
    hidden: usize,
    /// Room before the actions, which NSToolbar centers in the window
    /// (ActionButtons is the principal item) as far as the navigation and
    /// the search field leave room.
    lead: f32,
}

impl ToolbarFit {
    const GAP: f32 = 4.;
    const MORE: f32 = 24.;

    /// How many trailing actions to hide so the rest (and the » button,
    /// if any are hidden) fit in `room`.
    fn hidden_for(&self, room: f32) -> usize {
        let n = self.widths.len();
        (0..=n)
            .rev()
            .find(|&k| {
                let shown: f32 = self.widths[..k].iter().sum::<f32>() + Self::GAP * k.saturating_sub(1) as f32;
                let more = if k < n { Self::MORE + if k > 0 { Self::GAP } else { 0. } } else { 0. };
                shown + more <= room
            })
            .map_or(n, |k| n - k)
    }
}

/// How wide `s` is in Inter at `size` and `weight`.
fn text_width(s: &str, size: f32, weight: FontWeight, window: &Window) -> f32 {
    let run = TextRun {
        len: s.len(),
        font: Font { weight, ..font(theme::FONT) },
        color: black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    f32::from(window.text_system().shape_line(s.to_string().into(), px(size), &[run], None).width())
}

/// `.lineLimit(1).truncationMode(.middle)`: `s` with an ellipsis in the
/// middle so it is at most `max` wide in Inter at `size` and `weight`.
fn fit_middle(s: &str, size: f32, weight: FontWeight, max: f32, window: &Window) -> String {
    let width = |t: &str| text_width(t, size, weight, window);
    if width(s) <= max {
        return s.to_string();
    }
    // The most characters that still fit.
    let (mut lo, mut hi) = (1, s.chars().count());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        if width(&board::middle_truncate(s, mid)) <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    board::middle_truncate(s, lo)
}

fn text(s: impl Into<SharedString>, size: f32, color: Rgba) -> Div {
    div().text_size(px(size)).text_color(color).child(s.into())
}

// ---------------------------------------------------------------- render

impl HistoryView {
    /// RepoModel.updateHostStatus: the shared status of the default remote's
    /// repository on its host.
    fn sync_host(&mut self, cx: &mut Context<Self>) {
        let status = self.links(None).and_then(|l| host::HostStatus::of(&l, cx));
        if status.as_ref().map(|s| s.entity_id()) != self.host.as_ref().map(|s| s.entity_id()) {
            self._host_sub = status.as_ref().map(|s| {
                cx.observe(s, |this: &mut Self, s, cx| {
                    this.host_menu = HostMenu::of(s.read(cx));
                    this.keep_found_account(&s, cx);
                    cx.notify();
                })
            });
            self.host_menu = status.as_ref().map(|s| HostMenu::of(s.read(cx))).unwrap_or_default();
            self.host = status;
        }
        let Some(status) = self.host.clone() else { return };
        if std::env::var_os("GIT_COWORK_DEBUG_HOST").is_some() && !status.read(cx).demo {
            let base = self.base_branch_name();
            let subject = |id: &str| self.repo.commits.iter().find(|c| c.id == id).map(|c| c.subject.clone()).unwrap_or_default();
            let mut names: Vec<&String> = self.repo.locals.iter().filter(|n| **n != base).collect();
            names.sort_by(|a, b| git_cowork_core::git::natural_cmp(a, b));
            let branches: Vec<(String, String, String)> = names
                .into_iter()
                .filter_map(|n| self.repo.branches.get(n).map(|b| (n.clone(), b.target.clone(), subject(&b.target))))
                .collect();
            let base_tip = self.repo.branches.get(&base).map(|b| b.target.clone());
            let (pulls, ci) = host::demo_data(&branches, &base, base_tip.as_deref());
            status.update(cx, |s, cx| s.show_demo(pulls, ci, cx));
        }
    }

    /// RepoModel.updateHostStatus: the account this repository uses on the
    /// host (RepoAccounts, as for git), then the pull requests and CI that
    /// are due. When the window opens, on the fetch tick while in front,
    /// and after a fetch, pull or push (`force`).
    pub(super) fn update_host_status(&mut self, force: bool, cx: &mut Context<Self>) {
        self.sync_host(cx);
        self.account_config = git_cowork_core::run::text(&self.repo.path, &["config", "--get-regexp", git_cowork_core::host::repo_accounts::CONFIG_PATTERN]);
        let Some(status) = self.host.clone() else { return };
        if status.read(cx).demo {
            return;
        }
        let config = self.account_config.clone();
        let host_name = status.read(cx).links.host.to_lowercase();
        let choice = git_cowork_core::host::repo_accounts::choices(&crate::accounts::all(), &config)
            .into_iter()
            .find(|c| git_cowork_core::host::ssh_key::ssh_host(&c.host) == host_name);
        let others = choice.as_ref().map(|c| c.untried(&config)).unwrap_or_default();
        let account = choice.map(|c| c.current);
        let signed_in = account.is_some();
        status.update(cx, |s, cx| {
            s.use_account(account, cx);
            s.others = others;
        });
        // GIT_COWORK_NO_SYNC (snapshots, tests): no network in the background,
        // unless GIT_COWORK_ALLOW_HOST says a test's stub curl answers. Signed
        // out still shows as such.
        let allowed = cowork::sync_enabled() || std::env::var_os("GIT_COWORK_ALLOW_HOST").is_some();
        if allowed || !signed_in {
            host::HostStatus::refresh(&status, self.commits_with_ci(), force, cx);
        }
        self.look_up_avatars(cx);
    }

    /// Another account could read the pull requests than the one guessed:
    /// the repository keeps it, as if picked in the status bar, so git and
    /// new pull requests use it as well.
    fn keep_found_account(&mut self, status: &Entity<host::HostStatus>, cx: &mut Context<Self>) {
        let Some(found) = status.read(cx).found.clone() else { return };
        let key = git_cowork_core::host::repo_accounts::config_key(&found.host);
        if git_cowork_core::host::repo_accounts::picked(&self.account_config, &found.host).is_some() {
            return;
        }
        self.account_config += &format!("\n{key} {}\n", found.username);
        let root = self.repo.path.clone();
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = git_cowork_core::log::run(&root, &["config", "--local", &key, &found.username], None) {
                    eprintln!("could not keep the account: {}", e.message);
                }
            })
            .detach();
    }

    /// Linux addition: where to look up profile pictures (avatars.rs): the
    /// default remote's repository on its host, with the account it uses
    /// there. None for sample data and unknown hosts.
    fn avatar_place(&self, cx: &App) -> Option<(git_cowork_core::host::avatars::Place, Option<git_cowork_core::host::HostAccount>)> {
        let s = self.host.as_ref()?.read(cx);
        if s.demo {
            return None;
        }
        let host = s.account.as_ref().map(|a| a.host.clone()).unwrap_or_else(|| s.links.host.to_lowercase());
        Some((git_cowork_core::host::avatars::Place::new(s.links.kind?, &host, &s.links.path), s.account.clone()))
    }

    /// The pictures of `people`, looked up in the background when due.
    pub(super) fn look_up_people(&self, people: Vec<crate::avatars::Person>, cx: &mut App) {
        let Some((place, account)) = self.avatar_place(cx) else { return };
        // As for pull requests: no network in snapshots and tests.
        let network = cowork::sync_enabled() || std::env::var_os("GIT_COWORK_ALLOW_HOST").is_some();
        crate::avatars::look_up(place, account, people, network, cx);
    }

    /// The pictures of everyone the window shows: the history's authors
    /// (newest first, each with a commit of theirs), the team and me. Cheap
    /// once they're known: each person is looked at once an hour at most.
    pub(super) fn look_up_avatars(&self, cx: &mut App) {
        use crate::avatars::Person;
        let mut seen = std::collections::HashSet::new();
        let mut people = Vec::new();
        for c in &self.repo.commits {
            if seen.insert(c.email.as_str()) {
                people.push(Person::new(&c.email, Some(&c.id)));
                if people.len() >= 500 {
                    break;
                }
            }
        }
        people.extend(self.cowork.snapshot.team.iter().map(|m| Person::new(&m.email, None)));
        people.push(Person::new(&self.cowork.me.email, None));
        self.look_up_people(people, cx);
    }

    /// StatusBar.RepoAccountPicker: which account this repository uses, for
    /// servers where you have more than one (so it takes no room otherwise).
    fn account_pickers(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use git_cowork_core::host::repo_accounts;
        repo_accounts::choices(&crate::accounts::all(), &self.account_config)
            .into_iter()
            .filter(|c| c.shows_picker())
            .map(|choice| {
                let enabled = !self.busy;
                let help_text = trf("Account this repository uses on %@", &[&choice.host]);
                div()
                    .id(SharedString::from(format!("account-{}", choice.host)))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when(enabled, |d| d.cursor_pointer())
                    .when(!enabled, |d| d.opacity(0.5))
                    .tooltip(help::help(help_text, p.dark))
                    .child(icon("circle-user", 12., p.accent))
                    .child(text(choice.current.username.clone(), 11., p.text).font_weight(FontWeight::MEDIUM))
                    .child(icon("chevron-down", 9., p.secondary))
                    .when(enabled, |d| {
                        d.on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            let items = choice
                                .accounts
                                .iter()
                                .map(|a| {
                                    let a2 = a.clone();
                                    menu::MenuItem::new(a.username.clone(), move |this, window, cx| this.use_account(a2.clone(), window, cx)).checked(a.id() == choice.current.id())
                                })
                                .collect();
                            this.open_menu(ev.position(), items, cx);
                        }))
                    })
                    .into_any_element()
            })
            .collect()
    }

    /// RepoActions.useAccount: `git config --local cowork.<host>.account`.
    /// Nothing in the repository moves, so Undo stays as it was.
    fn use_account(&mut self, account: git_cowork_core::host::HostAccount, window: &mut Window, cx: &mut Context<Self>) {
        let key = git_cowork_core::host::repo_accounts::config_key(&account.host);
        let name = account.username.clone();
        self.run_git(
            tr("Switch account"),
            changes::Refresh::Status,
            move |root| git_cowork_core::log::run(root, &["config", "--local", &key, &name], None).map(|_| ()),
            |this, done, _, cx| {
                if done.is_some() {
                    // A sign-in pause was about the old account.
                    this.auto_fetch.paused = None;
                    this.update_host_status(true, cx);
                }
            },
            window,
            cx,
        );
    }

    /// RepoHosting.commitsWithCI: what's pushed of each tracked branch, and the base branch.
    fn commits_with_ci(&self) -> HashSet<String> {
        let upstreams: HashSet<&str> = self.repo.branches.values().filter_map(|b| b.upstream.as_deref()).collect();
        let mut out: HashSet<String> = self
            .repo
            .commits
            .iter()
            .filter(|c| c.refs.iter().any(|r| r.kind == git_cowork_core::git::RefKind::Remote && upstreams.contains(r.name.as_str())))
            .map(|c| c.id.clone())
            .collect();
        if let Some(b) = self.repo.branches.get(&self.base_branch_name()) {
            out.insert(b.target.clone());
        }
        out
    }

    /// HistoryCoworkMarks.cowork(forCommit:): tasks and the open review linked
    /// to the branches on a commit, its pull request and CI.
    fn row_marks(&self, commit: &git::Commit, p: &Palette, cx: &App) -> RowMarks {
        use git_cowork_core::cowork::models::ReviewStatus;
        let mut marks = RowMarks::default();
        // A branch only on the server counts by its name without the remote,
        // as the Mac's badge names it.
        let remotes = &self.repo.remote_names;
        let branches: Vec<&str> = commit
            .badges
            .iter()
            .filter(|b| !b.tag)
            .map(|b| if b.local { b.name.as_str() } else { git_cowork_core::names::split_remote(&b.name, remotes).map(|(_, n)| n).unwrap_or(&b.name) })
            .collect();
        if branches.is_empty() && self.host.is_none() {
            return marks;
        }
        let snap = &self.cowork.snapshot;
        for name in &branches {
            for t in snap.tasks.iter().filter(|t| t.branch.as_deref() == Some(*name)) {
                if !marks.tasks.iter().any(|m| m.0 == t.id) {
                    let (_, c) = cowork_parts::status_style(t.status);
                    marks.tasks.push((t.id.clone(), t.title.clone(), tr(t.status.title()), c));
                }
            }
            if marks.review.is_none() {
                let newest = snap.reviews.iter().filter(|r| r.status == ReviewStatus::Open && r.branch == *name).max_by(|a, b| a.updated.0.total_cmp(&b.updated.0));
                if let Some(r) = newest {
                    let (ic, c, title) = cowork_parts::verdict_style(r.overall(), p);
                    marks.review = Some((r.branch.clone(), ic, title, c));
                }
            }
        }
        if let Some(h) = &self.host {
            let h = h.read(cx);
            marks.pull = branches.iter().find_map(|b| h.pull_for_branch(b)).map(|pl| (pl.number, pl.title.clone(), host::pull_color(pl, p)));
            marks.ci = h.ci_state(&commit.id).map(|st| (st, host::ci_style(st, p).2));
        }
        marks
    }

    /// HistoryCell.drawCoworkMarks: review and CI icons, then the pull
    /// request's and up to two tasks' chips, before the subject.
    fn marks_view(&self, marks: &RowMarks, on_band: Option<Rgba>, dimmed: bool, p: &Palette) -> Div {
        let a = if dimmed { g::DIMMED + 0.2 } else { 1. };
        let chip = |label: String, color: Rgba| {
            let c = on_band.unwrap_or(color);
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(18.))
                .px(px(4.))
                .rounded(px(4.))
                .bg(alpha(c, 0.15 * a))
                .text_size(px(10.))
                .font_family(theme::MONO)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(alpha(c, a))
                .child(label)
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .mr(px(6.))
            .self_center()
            .when_some(marks.review.as_ref(), |d, (_, ic, _, c)| d.child(icon(ic, 11., alpha(*c, a))))
            .when_some(marks.ci, |d, (st, _)| d.child(host::ci_badge(st, 11., a, p)))
            .when_some(marks.pull.as_ref(), |d, (n, _, c)| d.child(chip(format!("#{n}"), *c)))
            .children(marks.tasks.iter().take(2).map(|(id, _, _, c)| chip(id.clone(), *c)))
    }

    /// RepoHosting.pull(forBranch:).
    fn pull_for_branch(&self, name: &str, cx: &App) -> Option<git_cowork_core::host::HostPull> {
        self.host.as_ref()?.read(cx).pull_for_branch(name).cloned()
    }

    /// RepoHosting.ciState.
    fn ci_state(&self, sha: &str, cx: &App) -> Option<git_cowork_core::host::CIState> {
        self.host.as_ref()?.read(cx).ci_state(sha)
    }

    /// The graph column's width: its lanes', until it is dragged.
    fn graph_w(&self) -> f32 {
        self.col_w.graph.unwrap_or(self.graph_width)
    }

    /// The saved width of the branches, as far as this window has room.
    fn refs_w(&self) -> f32 {
        let c = self.columns;
        let others: f32 = [(c.author, self.col_w.author), (c.date, self.col_w.date), (c.sha, self.col_w.sha)].iter().filter(|t| t.0).map(|t| t.1 + 1.).sum();
        let hi = self.table_frame.1 - self.graph_w() - 1. - others - col_min::MESSAGE;
        fit(git_cowork_core::settings::current().branch_column, col_min::REFS, hi)
    }

    /// Widest the row's badges and "+N" may be in the Branch / tag column.
    fn badge_room(&self) -> f32 {
        (self.col_w.refs - g::BADGE_LEAD - 6.).max(0.)
    }

    /// HistoryColumns.tableViewColumnDidResize: the divider right of `col`
    /// follows the mouse. The commit message takes what the others leave and
    /// keeps its minimum; its own divider moves width to and from the next
    /// shown column, so nothing ends up past the right edge.
    fn drag_column(&mut self, col: Col, x: f32, cx: &mut Context<Self>) {
        let (left, total) = self.table_frame;
        let at = x - left;
        let c = self.columns;
        let mut w = self.col_w;
        let gw = self.graph_w();
        // The optional columns shown, left to right, each after a 1 px divider.
        let shown: Vec<(Col, f32)> =
            [(c.author, Col::Author, w.author), (c.date, Col::Date, w.date), (c.sha, Col::Sha, w.sha)].iter().filter(|t| t.0).map(|t| (t.1, t.2)).collect();
        let others: f32 = shown.iter().map(|(_, cw)| cw + 1.).sum();
        let message_left = w.refs + gw + 1.;
        let message = total - message_left - others;
        // What the message can give before it reaches its minimum.
        let room = (message - col_min::MESSAGE).max(0.);
        match col {
            Col::Refs => {
                w.refs = fit(at, col_min::REFS, w.refs + room);
                let width = w.refs;
                self.save_width(move |s| s.branch_column = width, cx);
            }
            Col::Graph => w.graph = Some(fit(at - w.refs, col_min::GRAPH, gw + room)),
            Col::Message => {
                let Some(&(next, next_w)) = shown.first() else { return };
                let next_right = message_left + message + 1. + next_w;
                let v = fit(next_right - at - 1., col_min::OTHER, next_w + room);
                match next {
                    Col::Author => w.author = v,
                    Col::Date => w.date = v,
                    _ => w.sha = v,
                }
            }
            Col::Sha => {}
            Col::Author | Col::Date => {
                // NSTableView fits the message only when the mouse goes up:
                // the column's left edge as the drag began.
                let col_left = match self.col_anchor {
                    Some((c, left)) if c == col => left,
                    _ => {
                        let mut left = message_left + message + 1.;
                        for (k, cw) in &shown {
                            if *k == col {
                                break;
                            }
                            left += cw + 1.;
                        }
                        self.col_anchor = Some((col, left));
                        left
                    }
                };
                let current = if col == Col::Author { w.author } else { w.date };
                let v = fit(at - col_left, col_min::OTHER, current + room);
                if col == Col::Author { w.author = v } else { w.date = v }
            }
        }
        if w != self.col_w {
            self.col_w = w;
            self.close_badge_list(cx);
            cx.notify();
        }
    }

    /// ResizeDivider.onChanged: the panel follows the mouse within its range;
    /// the width is saved once the divider rests.
    fn drag_divider(&mut self, panel: Panel, x: f32, cx: &mut Context<Self>) {
        let f = self.divider_frame;
        let clamp = |w: f32, (lo, hi): (f32, f32)| w.clamp(lo, hi).round();
        let width = match panel {
            Panel::Workspace => clamp(x, (workspace::MIN_WIDTH, workspace::MAX_WIDTH)),
            Panel::Sidebar => clamp(x - f.sidebar_left, f.sidebar),
            Panel::Inspector => clamp(f.window_w - x, f.inspector),
        };
        let current = git_cowork_core::settings::current();
        let before = match panel {
            Panel::Workspace => current.workspace_width,
            Panel::Sidebar => current.sidebar_width,
            Panel::Inspector => current.inspector_width,
        };
        if width == before {
            return;
        }
        let set = move |s: &mut git_cowork_core::settings::Settings| match panel {
            Panel::Workspace => s.workspace_width = width,
            Panel::Sidebar => s.sidebar_width = width,
            Panel::Inspector => s.inspector_width = width,
        };
        self.save_width(set, cx);
    }

    /// A dragged width, for every tab and window (shared, like @AppStorage);
    /// written once the divider rests.
    fn save_width(&mut self, set: impl Fn(&mut git_cowork_core::settings::Settings) + Copy + Send + 'static, cx: &mut Context<Self>) {
        git_cowork_core::settings::preview(set);
        cx.refresh_windows();
        self._save_widths = Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
            if let Err(e) = git_cowork_core::settings::update(set) {
                eprintln!("could not save the settings: {e}");
            }
        }));
    }

    /// Shown in a workspace tab: the tree on the left.
    pub fn set_workspace(&mut self, state: Option<Entity<workspace::WorkspaceState>>, cx: &mut Context<Self>) {
        self._workspace_sub = state.as_ref().map(|s| cx.observe(s, |_, _, cx| cx.notify()));
        self.workspace = state;
        cx.notify();
    }

    /// RepoWindow.workspaceSplit: a workspace tab with no repository to
    /// show beside its tree.
    pub fn chooser(workspace: Entity<workspace::WorkspaceState>, force_dark: Option<bool>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut v = Self::new(Repo::default(), force_dark, Start::default(), window, cx);
        v.set_workspace(Some(workspace), cx);
        v
    }

    /// No repository: only the workspace's tree and "Choose a repository".
    pub fn choosing(&self) -> bool {
        self.repo.path.as_os_str().is_empty()
    }

    /// RepoWindow.workspaceSplit's empty side: the tree, and beside it
    /// "Choose a repository" (with Show Workspace while the tree is hidden).
    /// No toolbar and no shortcuts of a repository.
    fn chooser_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette(window);
        let column = self.workspace_shown(cx);
        let window_w = f32::from(window.viewport_size().width);
        let column_w = workspace::width().min((window_w - layout::CENTER_MIN - 1.).max(workspace::MIN_WIDTH));
        let show = (!column).then(|| {
            changes::action_button("chooser-show-workspace", tr("Show Workspace"), None, p.text, &p)
                .on_click(cx.listener(|_, _, _, cx| toggle_workspace_column(cx)))
                .into_any_element()
        });
        div()
            .id("history-root")
            .on_drag_move::<DraggedDivider>(cx.listener(|this, e: &DragMoveEvent<DraggedDivider>, _, cx| this.drag_divider(e.drag(cx).0, f32::from(e.event.position.x), cx)))
            // The workspace shortcut, and Esc / Enter for its menus, sheets and
            // alerts: there is no repository for the others.
            .key_context("Chooser")
            .on_action(cx.listener(|_, _: &ToggleWorkspace, _, cx| toggle_workspace_column(cx)))
            .on_action(cx.listener(Self::close_diff_action))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.confirm_yes(window, cx)))
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .bg(p.content)
            .text_color(p.text)
            .font_family(theme::FONT)
            .when(column, |d| d.child(div().w(px(column_w)).flex_none().h_full().child(self.workspace_column(column_w, &p, window, cx))).child(divider("divider-workspace", Panel::Workspace, &p)))
            .child(changes::empty_state_with("layers", tr("Choose a repository"), Some(tr("Pick one in the workspace on the left.").into()), None, show, &p))
            .relative()
            .children(self.sheet_overlay(&p, window, cx))
            .children(self.menu_overlay(&p, window, cx))
            .children(self.confirm_overlay(&p, window, cx))
            .into_any_element()
    }

    pub fn repo_path(&self) -> std::path::PathBuf {
        self.repo.path.clone()
    }

    /// RepoTabLabel: the repository, and a linked worktree's folder.
    pub fn tab_label(&self) -> (String, Option<String>) {
        let linked = self.repo.worktrees.iter().find(|w| w.path == self.repo.path).is_some_and(|w| !w.is_main);
        let folder = linked.then(|| self.repo.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        (self.repo.name.clone(), folder)
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Kept current for tabs in the background too, which don't render.
    pub fn set_shown(&mut self, _shown: bool, window_active: bool) {
        self.watch.active = window_active;
    }
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        theme::match_text_fields(&self.palette(window), cx);
        help::menu_shown(window, cx.entity_id(), self.menu.is_some() || self.inbox.open_at.is_some() || self.update_panel_at.is_some());
        help::sheet_shown(window, cx.entity_id(), self.sheet.is_some() || self.rebase.is_some() || self.confirm.is_some());
        if self.choosing() {
            return self.chooser_view(window, cx);
        }
        // Signed in or out in Settings: ask the host again with the new account.
        let accounts_now = crate::accounts::generation();
        if accounts_now != self.accounts_seen {
            self.accounts_seen = accounts_now;
            cx.defer_in(window, |this, _, cx| this.update_host_status(true, cx));
        }
        let p = self.palette(window);
        let column = self.workspace_shown(cx);
        // RepoWindow.workspaceSplit: in a window too narrow for both, the tree
        // gives way (down to its minimum) so the repository's panels keep theirs.
        let window_w = f32::from(window.viewport_size().width);
        let saved = git_cowork_core::settings::current();
        let (show_sidebar, show_inspector) = (saved.sidebar_visible, saved.inspector_visible);
        let repo_min = layout::CENTER_MIN + if show_inspector { layout::INSPECTOR_MIN + 1. } else { 0. } + if show_sidebar { layout::SIDEBAR_MIN + 1. } else { 0. };
        let column_w = workspace::width().min((window_w - repo_min - 1.).max(workspace::MIN_WIDTH));
        let total = window_w - if column { column_w + 1. } else { 0. };
        let (sidebar_w, inspector_w) = fitted(total, saved.sidebar_width, saved.inspector_width, show_sidebar, show_inspector);
        self.inspector_w = inspector_w;
        {
            use layout::*;
            let room = (total - CENTER_MIN - show_sidebar as u8 as f32 - show_inspector as u8 as f32).max(0.);
            let range = |min: f32, max: f32, other: f32| (min, min.max(max.min(room - other)));
            self.divider_frame = DividerFrame {
                sidebar_left: if column { column_w + 1. } else { 0. },
                window_w,
                sidebar: range(SIDEBAR_MIN, SIDEBAR_MAX, inspector_w),
                inspector: range(INSPECTOR_MIN, INSPECTOR_MAX, if show_sidebar { sidebar_w } else { 0. }),
            };
        }
        self.watch.active = window.is_window_active();
        self.sync_task_editor(window, cx);
        self.sync_review_editor(window, cx);
        let center_w = total - if show_inspector { inspector_w + 1. } else { 0. } - if show_sidebar { sidebar_w + 1. } else { 0. };
        if self.col_anchor.is_some() && !cx.has_active_drag() {
            self.col_anchor = None;
        }
        self.table_frame = ((if column { column_w + 1. } else { 0. }) + if show_sidebar { sidebar_w + 1. } else { 0. }, center_w);
        self.watch_undo(cx);
        self.columns = HistoryColumns::current();
        self.col_w.refs = self.refs_w();
        let (center, inspector) = match (self.center, self.open_diff.is_some()) {
            // A review's file stays next to the review panel.
            (CenterMode::History, true) => (self.diff_pane(&p, cx), self.inspector(&p, window, cx)),
            (_, true) => (self.diff_pane(&p, cx), self.cowork_inspector(window, &p, cx)),
            (CenterMode::History, false) => (self.table(&p, cx).into_any_element(), self.inspector(&p, window, cx)),
            (CenterMode::Board, false) => (self.board_view(center_w, &p, cx), self.cowork_inspector(window, &p, cx)),
            (CenterMode::Reviews, false) => (self.reviews_view(&p, window, cx), self.cowork_inspector(window, &p, cx)),
        };
        div()
            .id("history-root")
            .on_drag_move::<DraggedDivider>(cx.listener(|this, e: &DragMoveEvent<DraggedDivider>, _, cx| this.drag_divider(e.drag(cx).0, f32::from(e.event.position.x), cx)))
            .on_drag_move::<DraggedColumn>(cx.listener(|this, e: &DragMoveEvent<DraggedColumn>, _, cx| this.drag_column(e.drag(cx).0, f32::from(e.event.position.x), cx)))
            .key_context("History")
            .track_focus(&self.focus)
            // BoardView: "n" makes a new task while the board has the focus
            // (not a text field: only when this view's own handle is focused).
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let k = &ev.keystroke;
                let plain = !(k.modifiers.control || k.modifiers.alt || k.modifiers.platform || k.modifiers.shift);
                if plain && k.key == "n" && this.center == CenterMode::Board && this.sheet.is_none() && this.focus.is_focused(window) {
                    cx.stop_propagation();
                    this.new_task_sheet(git_cowork_core::cowork::models::TaskStatus::Todo, window, cx);
                }
            }))
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(|this, _: &SelectLeft, _, cx| {
                this.cowork_arrow(-1, 0, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectRight, _, cx| {
                this.cowork_arrow(1, 0, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveTaskLeft, _, cx| this.board_move_task(-1, cx)))
            .on_action(cx.listener(|this, _: &MoveTaskRight, _, cx| this.board_move_task(1, cx)))
            .on_action(cx.listener(Self::toggle_appearance))
            .on_action(cx.listener(Self::close_diff_action))
            .on_action(cx.listener(|this, _: &Undo, window, cx| this.shortcut(window, cx, |this, window, cx| this.undo(window, cx))))
            .on_action(cx.listener(|this, _: &DiffCopy, _, cx| {
                if this.modal_open() || !this.diff_copy(cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &DiffSelectAll, _, cx| {
                if this.modal_open() || !this.diff_select_all(cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.confirm_yes(window, cx)))
            // Show/Hide Workspace: only in a workspace tab (AppCommands), so
            // the menu bar greys it elsewhere.
            .when(self.workspace.as_ref().is_some_and(|w| w.read(cx).workspace.is_some()), |d| {
                d.on_action(cx.listener(|_, _: &ToggleWorkspace, _, cx| toggle_workspace_column(cx)))
            })
            .on_action(cx.listener(|_, _: &ToggleLog, _, cx| change_panels(|s| s.log_visible = !s.log_visible, cx)))
            // Shortcuts that start git or open things wait while a menu,
            // sheet or alert is up.
            .on_action(cx.listener(|this, _: &Fetch, window, cx| this.shortcut(window, cx, |this, window, cx| this.fetch(window, cx))))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.shortcut(window, cx, |this, window, cx| {
                    let input = match this.center {
                        CenterMode::Board => this.search.task_input.clone(),
                        CenterMode::Reviews => this.search.review_input.clone(),
                        CenterMode::History => this.search.input.clone(),
                    };
                    input.update(cx, |s, cx| s.focus(window, cx))
                })
            }))
            .on_action(cx.listener(|this, _: &FocusSidebarFilter, window, cx| {
                this.shortcut(window, cx, |this, window, cx| {
                    if !git_cowork_core::settings::current().sidebar_visible {
                        change_panels(|s| s.sidebar_visible = true, cx);
                    }
                    this.search.sidebar_input.update(cx, |s, cx| s.focus(window, cx))
                })
            }))
            .on_action(cx.listener(|this, _: &Refresh, window, cx| this.shortcut(window, cx, |this, _, cx| this.refresh(changes::Refresh::All, cx))))
            .on_action(cx.listener(|this, _: &PullAction, window, cx| {
                this.shortcut(window, cx, |this, window, cx| this.pull(git_cowork_core::remote::PullMode::Default, window, cx))
            }))
            .on_action(cx.listener(|this, _: &PushAction, window, cx| this.shortcut(window, cx, |this, window, cx| this.push(false, window, cx))))
            .on_action(cx.listener(|this, _: &NewBranch, window, cx| {
                this.shortcut(window, cx, |this, window, cx| {
                    let from = this.repo.status.branch.clone().unwrap_or_else(|| "HEAD".into());
                    this.open_sheet(sheets::SheetKind::NewBranch { from: from.clone(), label: from }, window, cx)
                })
            }))
            .on_action(cx.listener(|this, _: &StashAction, window, cx| {
                this.shortcut(window, cx, |this, window, cx| {
                    if !this.repo.status.is_clean() {
                        this.open_sheet(sheets::SheetKind::Stash, window, cx)
                    }
                })
            }))
            .on_action(cx.listener(|this, _: &PopStash, window, cx| this.shortcut(window, cx, |this, window, cx| this.pop_latest(window, cx))))
            .on_action(cx.listener(|this, _: &OpenTerminal, window, cx| this.shortcut(window, cx, |this, _, cx| this.open_terminal(cx))))
            .on_action(cx.listener(|this, _: &OpenEditor, window, cx| this.shortcut(window, cx, |this, _, cx| this.open_editor(cx))))
            .on_action(cx.listener(|this, _: &OpenRepository, window, cx| this.shortcut(window, cx, |this, _, cx| this.choose_repository(cx))))
            .on_action(cx.listener(|this, _: &ShowHistory, window, cx| this.shortcut(window, cx, |this, window, cx| this.set_center(CenterMode::History, window, cx))))
            .on_action(cx.listener(|this, _: &ShowBoard, window, cx| this.shortcut(window, cx, |this, window, cx| this.set_center(CenterMode::Board, window, cx))))
            .on_action(cx.listener(|this, _: &ShowReviews, window, cx| this.shortcut(window, cx, |this, window, cx| this.set_center(CenterMode::Reviews, window, cx))))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| settings_window::open_settings(this.force_dark, cx)))
            // The menu bar (AppCommands: Check for Updates…, Reveal in Finder).
            .on_action(cx.listener(|this, _: &CheckForUpdates, _, cx| this.check_for_updates(cx)))
            .on_action(cx.listener(|this, _: &RevealInFiles, _, _| {
                let _ = crate::external::open(&this.repo.path.to_string_lossy());
            }))
            .on_action(cx.listener(|this, _: &ShowUncommitted, window, cx| this.shortcut(window, cx, |this, window, cx| this.show_uncommitted(window, cx))))
            .on_action(cx.listener(|this, _: &RequestReview, window, cx| {
                this.shortcut(window, cx, |this, window, cx| {
                    if let Some(b) = this.repo.status.branch.clone() {
                        this.request_review_sheet(b, window, cx)
                    }
                })
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| {
                this.shortcut(window, cx, |_, _, cx| change_panels(|s| s.sidebar_visible = !s.sidebar_visible, cx))
            }))
            .on_action(cx.listener(|this, _: &ToggleInspector, window, cx| {
                this.shortcut(window, cx, |_, _, cx| change_panels(|s| s.inspector_visible = !s.inspector_visible, cx))
            }))
            .on_action(cx.listener(|this, _: &TogglePanels, window, cx| {
                this.shortcut(window, cx, |_, _, cx| change_panels(toggle_panels, cx))
            }))
            .on_action(cx.listener(|this, _: &StageAll, window, cx| this.shortcut(window, cx, |this, window, cx| this.stage_all(window, cx))))
            .on_action(cx.listener(|this, _: &UnstageAll, window, cx| this.shortcut(window, cx, |this, window, cx| this.unstage_all(window, cx))))
            .on_action(cx.listener(|this, _: &BranchPull, window, cx| this.shortcut(window, cx, |this, window, cx| this.branch_pull(window, cx))))
            .on_action(cx.listener(|this, _: &OpenOnHost, _, _| {
                if let Some(l) = this.links(None) {
                    let _ = crate::external::open(&l.web_base());
                }
            }))
            .on_action(cx.listener(|this, _: &CollapseSidebar, window, cx| this.shortcut(window, cx, |this, _, cx| this.collapse_sidebar(cx))))
            .on_action(cx.listener(|this, _: &CleanUpBranches, window, cx| {
                this.shortcut(window, cx, |this, window, cx| cleanup_window::open(this, window, cx))
            }))
            .on_action(cx.listener(|this, _: &AddWorktree, window, cx| {
                this.shortcut(window, cx, |this, window, cx| this.open_sheet(sheets::SheetKind::AddWorktree { base: None }, window, cx))
            }))
            .on_action(cx.listener(|this, _: &RebaseFromHere, window, cx| {
                this.shortcut(window, cx, |this, window, cx| {
                    if let Some(HistoryRow::Commit(i)) = this.selected.and_then(|s| this.rows.rows.get(s)) {
                        let sha = this.repo.commits[*i].id.clone();
                        this.open_rebase(sha, window, cx)
                    }
                })
            }))
            .on_action(cx.listener(|this, _: &NewTask, window, cx| {
                this.shortcut(window, cx, |this, window, cx| {
                    this.set_center(CenterMode::Board, window, cx);
                    this.new_task_sheet(git_cowork_core::cowork::models::TaskStatus::Todo, window, cx)
                })
            }))
            .size_full()
            .flex()
            .flex_col()
            .font_family(theme::FONT)
            .text_size(px(13.))
            .text_color(p.text)
            .bg(p.content)
            .child(self.toolbar(&p, window, cx))
            .child(
                // RepoWindow.workspaceSplit: the tree stands beside the
                // repository and its log. The status bar runs below all of
                // it, from edge to edge (the Mac app's starts beside the tree).
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(column, |d| d.child(div().w(px(column_w)).flex_none().h_full().child(self.workspace_column(column_w, &p, window, cx))).child(divider("divider-workspace", Panel::Workspace, &p)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .on_drag_move::<log_panel::DraggedLogDivider>(cx.listener(|this, e: &DragMoveEvent<log_panel::DraggedLogDivider>, _, cx| this.drag_log_divider(e.bounds, f32::from(e.event.position.y), cx)))
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_h(px(git_cowork_core::command_log_height::PANELS_MINIMUM))
                                    .when(show_sidebar, |d| {
                                        d.child(div().w(px(sidebar_w)).flex_none().h_full().child(self.sidebar(&p, sidebar_w, window, cx))).child(divider("divider-sidebar", Panel::Sidebar, &p))
                                    })
                                    .child(div().relative().flex().flex_1().min_w_0().h_full().child(center).children(self.undo_hint(&p, cx)))
                                    .when(show_inspector, |d| d.child(divider("divider-inspector", Panel::Inspector, &p)).child(div().w(px(inspector_w)).flex_none().h_full().child(inspector))),
                            )
                            .when(saved.log_visible, |d| d.child(log_panel::log_divider(&p)).child(self.log_panel(&p, cx))),
                    ),
            )
            .child(self.statusbar(&p, cx))
            .relative()
            .children(self.sheet_overlay(&p, window, cx))
            .children(self.rebase.as_ref().map(|(s, _)| s.clone()))
            .children(self.inbox_overlay(&p, cx))
            .children(self.update_overlay(&p, cx))
            .children(self.menu_overlay(&p, window, cx))
            .children(self.confirm_overlay(&p, window, cx))
            .into_any_element()
    }
}

impl HistoryView {
    // ------------------------------------------------------------ toolbar

    fn toolbar(&self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let picker = |label: &'static str, value: String| {
            div()
                .id(label)
                .cursor_pointer()
                .flex()
                .flex_col()
                .justify_center()
                // StackedPicker in HoverFillStyle.chrome: 4 / 2 padding,
                // caption ChromeStyle.toolbarLabel (10), title Theme.Font.headline (13).
                .px(px(4.))
                .py(px(2.))
                .rounded(px(6.))
                .hover(|s| s.bg(p.hover))
                .child(text(label, 10., p.secondary).line_height(px(12.)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        // StackedPicker: .frame(maxWidth: 220), the title cut in the middle.
                        .child(text(fit_middle(&value, 13., FontWeight::SEMIBOLD, 220. - 13., window), 13., p.text).font_weight(FontWeight::SEMIBOLD).line_height(px(16.)))
                        .child(icon("chevron-down", 9., p.secondary)),
                )
        };
        let center = self.center;
        let segment = |name: &'static str, ic: &'static str, mode: CenterMode| {
            let on = center == mode;
            div()
                .id(name)
                .flex()
                .items_center()
                // CenterModeSwitch.Segment: Theme.Space.s apart, Space.m padding,
                // ChromeStyle.segmentHeight (22), segment 11 medium, symbol 10.
                .gap(px(4.))
                .h(px(22.))
                .px(px(8.))
                .rounded(px(6.))
                .when(on, |d| d.bg(p.selection))
                .when(!on, |d| d.cursor_pointer().hover(|s| s.bg(p.hover)))
                .on_click(cx.listener(move |this, _, window, cx| this.set_center(mode, window, cx)))
                .tooltip(help::help(git_cowork_core::shortcuts::labels(&format!("{name} (Ctrl+{})", mode as usize + 1)), p.dark))
                .child(icon(ic, 10., if on { p.accent } else { p.secondary }))
                .child(
                    text(name, 11., if on { p.readable_tint(p.accent) } else { p.text })
                        .font_weight(FontWeight::MEDIUM),
                )
        };
        // ChromeButton: icon above a small label; ChromeSplitButton adds a ▾
        // beside the icon that opens the variants.
        // ChromeButtonLabel in HoverFillStyle.chrome: minWidth 40 (0 in a split
        // button) plus 4 padding a side, Space.xs between icon and label,
        // label ChromeStyle.toolbarLabel (10).
        let tool = |id: &'static str, label: &'static str, ic: &'static str, badge: usize, enabled: bool, min: f32| {
            let c = if enabled { p.text } else { p.tertiary };
            div()
                .id(id)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(2.))
                .min_w(px(min + 8.))
                // HoverFillStyle.chrome: 2 above and below an 18 pt icon,
                // Space.xs and a 10 pt label (ChromeControls).
                .h(px(36.))
                .px(px(4.))
                .rounded(px(6.))
                .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(p.hover)))
                .child(
                    div()
                        .relative()
                        .child(icon(ic, 18., c))
                        .when(badge > 0, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .top(px(-4.))
                                    .left(px(12.))
                                    .min_w(px(14.))
                                    .h(px(14.))
                                    .px(px(3.))
                                    .rounded_full()
                                    .bg(p.accent)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(text(badge.to_string(), 9., theme::white(1., 1.)).font_weight(FontWeight::SEMIBOLD)),
                            )
                        }),
                )
                .child(text(label, 10., if enabled { p.secondary } else { p.tertiary }).line_height(px(12.)).whitespace_nowrap())
        };
        let chevron = |id: &'static str, enabled: bool| {
            div()
                .id(id)
                .flex()
                .items_start()
                .pt(px(5.))
                .h(px(36.))
                .px(px(2.))
                .rounded(px(5.))
                .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(p.hover)))
                .child(icon("chevron-down", 9., if enabled { p.secondary } else { p.tertiary }))
        };
        let below = |ev: &ClickEvent| point(ev.position().x - px(16.), px(m::TABBAR + m::TOOLBAR - 4.));
        let st = &self.repo.status;
        let (ahead, behind) = (st.ahead, st.behind);
        let dark = p.dark;
        let tip = move |t: String| help::help(t, dark);
        let pull_help = match (&st.upstream, behind) {
            (None, _) => tr("Pull (no upstream set)").to_string(),
            (Some(up), 0) => trf("Pull from %@", &[&up]),
            (Some(up), 1) => trf("Pull 1 commit from %@", &[&up]),
            (Some(up), n) => trf("Pull %lld commits from %@", &[&n, &up]),
        };
        let push_help = match (&st.upstream, ahead) {
            (None, _) => tr("Push and set upstream").to_string(),
            (Some(up), 0) => trf("Push to %@", &[&up]),
            (Some(up), 1) => trf("Push 1 commit to %@", &[&up]),
            (Some(up), n) => trf("Push %lld commits to %@", &[&n, &up]),
        };
        let main_path = self.repo.worktrees.iter().find(|w| w.is_main && !w.is_bare).map(|w| w.path.clone()).unwrap_or_else(|| self.repo.path.clone());

        // Navigation (RepoToolbar): the column toggles, pickers and modes.
        // RepoToolbar's navigation item: HStack(spacing: Space.xs), the
        // sidebar toggle Space.m before the pickers, the mode switch Space.l
        // after them.
        let left = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .when(self.workspace.as_ref().is_some_and(|w| w.read(cx).workspace.is_some()), |d| {
                // Leading edge, before the sidebar's (RepoToolbar).
                d.child(
                    div()
                        .id("toggle-workspace")
                        .p(px(5.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .on_click(cx.listener(|_, _, _, cx| toggle_workspace_column(cx)))
                        .tooltip(tip(git_cowork_core::shortcuts::labels(tr("Show or hide the workspace (Ctrl+Alt+P)")).into()))
                        .child(icon("layers", 17., p.secondary)),
                )
            })
            .child(
                div()
                    .id("toggle-sidebar")
                    .px(px(4.))
                    .py(px(5.))
                    .mr(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .on_click(cx.listener(|_, _, _, cx| change_panels(|s| s.sidebar_visible = !s.sidebar_visible, cx)))
                    .tooltip(tip(git_cowork_core::shortcuts::labels(tr("Show or hide the sidebar (Ctrl+Alt+S)")).into()))
                    .child(icon("panel-left", 17., p.secondary)),
            )
            .child(picker(tr("repository"), self.repo.name.clone()).tooltip(tip(main_path.display().to_string())).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                let items = this.repository_menu();
                this.open_menu(point(ev.position().x - px(30.), px(m::TABBAR + m::TOOLBAR - 4.)), items, cx);
            })))
            .when(self.repo.worktrees.iter().filter(|w| !w.is_bare).count() > 1, |d| {
                // ✕ in a linked worktree: back to the main one, in this tab
                // (StackedPicker close, lined up with the value).
                let main = self.repo.worktrees.iter().find(|w| w.is_main && !w.is_bare).map(|w| w.path.clone()).filter(|m| *m != self.repo.path);
                // CrumbSeparator: chevron.right in Theme.Glyph.dropdown (8).
                d.child(icon("chevron-right", 9., p.tertiary)).child(
                    div()
                        .flex()
                        .items_end()
                        .when_some(main, |d, main| {
                            d.child(
                                div()
                                    .id("leave-worktree")
                                    .mb(px(5.5))
                                    .px(px(2.))
                                    .size(px(14.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.hover))
                                    .tooltip(tip(tr("Leave worktree, back to the main worktree").into()))
                                    .on_click(cx.listener(move |this, _, _, cx| this.open_worktree_here(main.clone(), cx)))
                                    .child(icon("x", 10., p.secondary)),
                            )
                        })
                        .child(picker(tr("worktree"), self.worktree_title()).tooltip(tip(self.repo.path.display().to_string())).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            let items = this.worktree_menu();
                            this.open_menu(point(ev.position().x - px(30.), px(m::TABBAR + m::TOOLBAR - 4.)), items, cx);
                        }))),
                )
            })
            .child(icon("chevron-right", 9., p.tertiary))
            .child(picker(tr("branch"), self.branch_title()).tooltip(tip(tr("Switch branch").into())).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                let items = this.branch_menu();
                this.open_menu(point(ev.position().x - px(30.), px(m::TABBAR + m::TOOLBAR - 4.)), items, cx);
            })))
            .child(
                div()
                    .flex()
                    .items_center()
                    .ml(px(12.))
                    .p(px(2.))
                    .rounded(px(8.))
                    .bg(p.control)
                    .child(segment(tr("History"), "git-fork", CenterMode::History))
                    .child(segment(tr("Board"), "kanban", CenterMode::Board))
                    .child(segment(tr("Reviews"), "message-square-text", CenterMode::Reviews)),
            )
            ;
        // ActionButtons, in toolbar_action's order. NSToolbar moves the
        // trailing items that don't fit into a » menu; so does this.
        let on = self.toolbar_enabled();
        let act = |i: usize| cx.listener(move |this: &mut Self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>| this.toolbar_action(i, window, cx));
        let items: Vec<AnyElement> = vec![
            tool("tb-fetch", tr("Fetch"), "refresh-cw", 0, on[0], 40.).tooltip(tip(git_cowork_core::shortcuts::labels(tr("Fetch all remotes (git fetch --all --prune, Ctrl+Shift+F)")).into())).on_click(act(0)).into_any_element(),
            div()
                .flex()
                .child(tool("tb-pull", tr("Pull"), "arrow-down-to-line", behind, on[1], 0.).tooltip(tip(pull_help)).on_click(act(1)))
                .child(chevron("tb-pull-menu", on[1]).tooltip(tip(tr("More Pull options").into())).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    let items = this.pull_menu();
                    this.open_menu(below(ev), items, cx);
                })))
                .into_any_element(),
            div()
                .flex()
                .child(tool("tb-push", tr("Push"), "arrow-up-from-line", ahead, on[2], 0.).tooltip(tip(push_help)).on_click(act(2)))
                .child(chevron("tb-push-menu", on[2]).tooltip(tip(tr("More Push options").into())).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    let items = this.push_menu();
                    this.open_menu(below(ev), items, cx);
                })))
                .into_any_element(),
            tool("tb-branch", tr("Branch"), "git-branch", 0, on[3], 40.).tooltip(tip(tr("New branch").into())).on_click(act(3)).into_any_element(),
            tool("tb-worktree", tr("Worktree"), "folder-git", 0, on[4], 40.).tooltip(tip(tr("Add worktree").into())).on_click(act(4)).into_any_element(),
            tool("tb-stash", tr("Stash"), "archive", 0, on[5], 40.).tooltip(tip(tr("Stash changes").into())).on_click(act(5)).into_any_element(),
            tool("tb-pop", tr("Pop"), "archive-restore", 0, on[6], 40.).tooltip(tip(tr("Pop latest stash").into())).on_click(act(6)).into_any_element(),
            // ChromeDivider rides with Terminal, so it never ends the row.
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(div().w(px(1.)).h(px(28.)).mx(px(4.)).bg(p.separator))
                .child(tool("tb-terminal", tr("Terminal"), "square-terminal", 0, on[7], 40.).tooltip(tip(trf("Open in %@", &[&crate::external::terminal_name().unwrap_or_else(|| tr("a terminal").into())]))).on_click(act(7)))
                .into_any_element(),
            tool("tb-editor", tr("Editor"), "code-xml", 0, on[8], 40.).tooltip(tip(trf("Open in %@", &[&crate::external::editor_name().unwrap_or_else(|| tr("an editor").into())]))).on_click(act(8)).into_any_element(),
        ];
        let fit = self.toolbar_fit.clone();
        let shown = TOOLBAR_ACTIONS - fit.borrow().hidden.min(TOOLBAR_ACTIONS);
        let more = (shown < TOOLBAR_ACTIONS).then(|| {
            div()
                .id("tb-more")
                .flex()
                .items_center()
                .justify_center()
                .w(px(ToolbarFit::MORE))
                .h(px(36.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .child(icon("chevrons-right", 15., p.secondary))
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    let items = this.toolbar_overflow(shown);
                    this.open_menu(below(ev), items, cx);
                }))
        });
        let lead = fit.borrow().lead;
        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .ml(px(lead))
            // ActionButtons: HStack(spacing: Theme.Space.s).
            .gap(px(ToolbarFit::GAP))
            .children(items.into_iter().take(shown))
            .children(more)
            .on_children_prepainted({
                let fit = fit.clone();
                move |bounds, _, _| {
                    let mut f = fit.borrow_mut();
                    for (i, b) in bounds.iter().take(shown).enumerate() {
                        f.widths[i] = f32::from(b.size.width);
                    }
                }
            });
        let width = f32::from(window.viewport_size().width);
        let right_edge = width - TOOLBAR_RIGHT;
        // NSToolbar (RepoToolbar): the navigation, the actions (principal,
        // centered when there is room), the bell (primaryAction) right after
        // them, flexible space, the search field at the trailing edge.
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(m::TOOLBAR))
            .pl(px(TOOLBAR_LEFT))
            .pr(px(TOOLBAR_RIGHT))
            .pb(px(m::TOOLBAR_BOTTOM))
            .gap(px(TOOLBAR_GAP))
            .bg(p.toolbar)
            .border_b_1()
            .border_color(p.separator)
            .child(left)
            .child(actions)
            .child(self.inbox_bell(p, cx))
            .child(div().flex_1())
            .child(self.search_field(p, cx))
            .child(
                div()
                    .id("toggle-inspector")
                    .p(px(5.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .on_click(cx.listener(|_, _, _, cx| change_panels(|s| s.inspector_visible = !s.inspector_visible, cx)))
                    .tooltip(help::help(git_cowork_core::shortcuts::labels(tr("Show or hide the details (Ctrl+Alt+I)")), p.dark))
                    .child(icon("panel-right", 17., p.secondary)),
            )
            // Room for the actions from what doesn't depend on how many
            // are shown: the navigation's end, the bell, the narrowest
            // search field, the details' toggle and the row's five gaps. Then how far right
            // of the navigation they can sit to be centered.
            .on_children_prepainted(move |bounds, window, cx| {
                let [left, actions, bell, _, _, toggle] = bounds.as_slice() else { return };
                let fixed = f32::from(left.right()) + 5. * TOOLBAR_GAP + f32::from(bell.size.width) + f32::from(toggle.size.width);
                let room = right_edge - fixed - search::SEARCH_MIN;
                let mut f = fit.borrow_mut();
                let hidden = f.hidden_for(room);
                // The margin (lead) isn't part of the bounds.
                let shown_w = f32::from(actions.size.width);
                let centered = (width - shown_w) / 2. - f32::from(left.right()) - TOOLBAR_GAP;
                let spare = right_edge - fixed - shown_w - search::SEARCH_WIDTH;
                let lead = if hidden == f.hidden { centered.min(spare).max(0.).round() } else { 0. };
                if hidden != f.hidden || (lead - f.lead).abs() >= 1. {
                    f.hidden = hidden;
                    f.lead = lead;
                    window.defer(cx, |window, _| window.refresh());
                }
            })
    }

    fn toolbar_enabled(&self) -> [bool; TOOLBAR_ACTIONS] {
        let free = !self.busy;
        [free, free, free, free, free, free && !self.repo.status.is_clean(), free && !self.repo.stashes.is_empty(), true, true]
    }

    /// A toolbar action, from its button or the » menu.
    fn toolbar_action(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.toolbar_enabled()[i] {
            return;
        }
        match i {
            0 => self.fetch(window, cx),
            1 => self.pull(git_cowork_core::remote::PullMode::Default, window, cx),
            2 => self.push(false, window, cx),
            3 => {
                let from = self.repo.status.branch.clone().unwrap_or_else(|| "HEAD".into());
                self.open_sheet(sheets::SheetKind::NewBranch { from: from.clone(), label: from }, window, cx)
            }
            4 => {
                let base = self.repo.status.branch.clone();
                self.open_sheet(sheets::SheetKind::AddWorktree { base }, window, cx)
            }
            5 => self.open_sheet(sheets::SheetKind::Stash, window, cx),
            6 => self.pop_latest(window, cx),
            7 => self.open_terminal(cx),
            _ => self.open_editor(cx),
        }
    }

    /// The » menu: the actions from `from` on (NSToolbar's overflow menu).
    fn toolbar_overflow(&self, from: usize) -> Vec<menu::MenuItem> {
        use menu::MenuItem;
        let titles = ["Fetch", "Pull", "Push", "Branch", "Worktree", "Stash", "Pop", "Terminal", "Editor"];
        let on = self.toolbar_enabled();
        let mut items = vec![];
        for i in from..TOOLBAR_ACTIONS {
            if i == 7 && from < 7 {
                items.push(MenuItem::Divider);
            }
            let title = tr(titles[i]);
            items.push(match i {
                1 if on[i] => MenuItem::Submenu { title: title.into(), items: self.pull_menu() },
                2 if on[i] => MenuItem::Submenu { title: title.into(), items: self.push_menu() },
                _ if on[i] => MenuItem::new(title, move |this, window, cx| this.toolbar_action(i, window, cx)),
                _ => MenuItem::disabled(title),
            });
        }
        items
    }

    // ------------------------------------------------------------ sidebar

    /// Closes every section and folder; when all sections are closed already,
    /// opens everything.
    fn collapse_sidebar(&mut self, cx: &mut Context<Self>) {
        let all = git_cowork_core::git::SIDEBAR_SECTIONS;
        let closed = git_cowork_core::settings::current().sidebar_collapsed;
        if all.iter().all(|k| closed.iter().any(|c| c == k)) {
            self.collapsed_groups.clear();
            change_panels(|s| s.sidebar_collapsed.clear(), cx);
        } else {
            self.collapsed_groups.extend(self.repo.sidebar_folders());
            change_panels(|s| s.sidebar_collapsed = all.map(String::from).into(), cx);
        }
    }

    fn sidebar(&self, p: &Palette, sidebar_w: f32, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut mine = git_cowork_core::cowork::sidebar::SidebarCowork::new(&self.cowork.snapshot, &self.cowork.me.email);
        mine.people = self.cowork.people();
        let query = self.search.sidebar_input.read(cx).value().trim().to_string();
        let filtering = !query.is_empty();
        let host = self.host.as_ref().map(|h| h.read(cx).sidebar());
        let closed = git_cowork_core::settings::current().sidebar_collapsed;
        let all_closed = git_cowork_core::git::SIDEBAR_SECTIONS.iter().all(|k| closed.iter().any(|c| c == k));
        let (rows, matches) =
            if filtering { self.repo.sidebar_filtered(&query, &mine, host.as_ref()) } else { (self.repo.sidebar(&closed, &self.collapsed_groups, &mine, host.as_ref()), 0) };
        let count_label = if !filtering {
            trf("Viewing %lld", &[&self.repo.sidebar_total()])
        } else if matches == 1 {
            tr("1 match").to_string()
        } else {
            trf("%lld matches", &[&matches])
        };
        let sidebar_input = self.search.sidebar_input.clone();
        let on_board = self.center != CenterMode::History;
        let filter = div()
            .flex()
            .flex_none()
            .items_center()
            // PanelBar: panelPadding, one hairline underneath.
            .h(px(m::PANEL_HEADER + 1.))
            .px(px(m::PANEL_PADDING))
            .border_b_1()
            .border_color(p.separator)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap(px(6.))
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .bg(p.control)
                    .text_size(px(13.))
                    .child(icon("list-filter", 13., p.secondary))
                    // Clipped: "Filter (Strg+Alt+F)" is longer than the
                    // Mac's "Filter (⌥⌘F)" and ran into the count at 220.
                    .child(div().flex_1().min_w_0().overflow_hidden().child(Input::new(&sidebar_input)))
                    .child(text(count_label, 11., p.tertiary).flex_none())
                    .when(filtering, |d| {
                        d.child(
                            div()
                                .id("sidebar-filter-clear")
                                .tooltip(help::help(tr("Clear filter"), p.dark))
                                .cursor_pointer()
                                .child(icon("circle-x", 13., p.secondary))
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    sidebar_input.update(cx, |s, cx| s.set_value("", window, cx));
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when(!filtering, |d| {
                let title = if all_closed { tr("Expand All") } else { tr("Collapse All") };
                d.child(
                    side_button("sidebar-collapse", if all_closed { "chevrons-up-down" } else { "chevrons-down-up" }, p)
                        .ml(px(6.))
                        .tooltip(help::help(git_cowork_core::shortcuts::labels(&format!("{title} (Ctrl+Alt+C)")), p.dark))
                        .on_click(cx.listener(|this, _, _, cx| this.collapse_sidebar(cx))),
                )
            });

        // CIIcon on branch and worktree rows: the state of their tip commit.
        let ci_of = {
            let status = self.host.as_ref().map(|h| h.read(cx));
            let mut tips: HashMap<String, git_cowork_core::host::CIState> = HashMap::new();
            if let Some(h) = status.filter(|h| !h.ci.is_empty()) {
                for c in self.repo.commits.iter().filter(|c| !c.refs.is_empty()) {
                    if let Some(state) = h.ci_state(&c.id) {
                        for r in &c.refs {
                            tips.insert(r.name.clone(), state);
                        }
                    }
                }
                for wt in &self.repo.worktrees {
                    if let Some(state) = wt.head.as_deref().and_then(|h| status.and_then(|s| s.ci_state(h))) {
                        tips.insert(format!("wt:{}", wt.path.display()), state);
                    }
                }
            }
            tips
        };
        let ci_icon = |state: Option<git_cowork_core::host::CIState>| {
            state.map(|st| {
                let (_, _, title) = host::ci_style(st, &p);
                div().id(SharedString::from(format!("ci-{title}"))).flex_none().child(host::ci_badge(st, 12., 1., &p)).tooltip(help::help(trf("CI: %@", &[&title]), p.dark))
            })
        };
        // AheadBehind: "↑2 ↓1", small, secondary, with its help text.
        let ahead_behind = |id: SharedString, ahead: usize, behind: usize, help_text: String| {
            (ahead > 0 || behind > 0).then(|| {
                let mut parts = Vec::new();
                if ahead > 0 {
                    parts.push(format!("↑{ahead}"));
                }
                if behind > 0 {
                    parts.push(format!("↓{behind}"));
                }
                div().id(id).flex_none().child(text(parts.join(" "), 11., p.secondary)).when(!help_text.is_empty(), |d| d.tooltip(help::help(help_text, p.dark)))
            })
        };
        // WorktreeBadges.aheadBehindHelp
        let push_pull_help = |ahead: usize, behind: usize| {
            let mut lines = Vec::new();
            if ahead > 0 {
                lines.push(if ahead == 1 { tr("1 commit to push").to_string() } else { trf("%lld commits to push", &[&ahead]) });
            }
            if behind > 0 {
                lines.push(if behind == 1 { tr("1 commit to pull").to_string() } else { trf("%lld commits to pull", &[&behind]) });
            }
            lines.join("\n")
        };
        let (pushed, checked_out) = self.repo.on_both_sides();
        let mut list = div().id("sidebar-list").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().pt(px(side::TOP)).pb(px(8.));
        let mut first = true;
        for row in rows {
            let el: AnyElement = match row {
                SidebarRow::Group { key, title, collapsed } => {
                    let top = !first;
                    first = false;
                    div()
                        .id(SharedString::from(key))
                        .flex()
                        .flex_none()
                        .items_center()
                        .relative()
                        .gap(px(side::GAP))
                        .h(px(m::ROW))
                        .when(top, |d| d.mt(px(9.)).child(div().absolute().top(px(-5.)).left(px(side::BAND)).right(px(side::BAND)).h(px(1.)).bg(p.separator)))
                        .px(px(side::CONTENT))
                        .cursor_pointer()
                        .on_click(cx.listener(move |_, _, _, cx| toggle_section(key, cx)))
                        .child(side_chevron(Some(icon(if collapsed { "chevron-right" } else { "chevron-down" }, 12., p.secondary))))
                        .child(text(title, 11., p.secondary).font_weight(FontWeight::SEMIBOLD).flex_1())
                        .when(key == "group:branches", |d| {
                            d.child(
                                side_button("branches-cleanup", "brush-cleaning", p)
                                    .tooltip(help::help(git_cowork_core::shortcuts::labels(&format!("{} (Ctrl+Alt+K)", tr("Clean Up Branches…"))), p.dark))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        cx.stop_propagation();
                                        cleanup_window::open(this, window, cx);
                                    })),
                            )
                        })
                        .into_any_element()
                }
                SidebarRow::Section { key, title, icon: ic, count, collapsed, highlight } => {
                    div()
                        .id(SharedString::from(key))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(side::GAP))
                        // The same band as the rows below it.
                        .h(px(side::BAND_H))
                        .my(px(side::BAND_Y))
                        .mx(px(side::BAND))
                        .px(px(side::CONTENT - side::BAND))
                        .rounded(px(side::RADIUS))
                        // Filter results can't collapse (expanded: nil).
                        .when(!filtering, |d| d.cursor_pointer().hover(|s| s.bg(p.hover)).on_click(cx.listener(move |_, _, _, cx| toggle_section(key, cx))))
                        .child(side_chevron((!filtering).then(|| icon(if collapsed { "chevron-right" } else { "chevron-down" }, 12., p.secondary))))
                        .child(side_icon(icon(ic, 14., p.secondary)))
                        .child(text(title, 13., p.text).font_weight(FontWeight::MEDIUM).flex_1())
                        // Submodules: Update all (submodule update --init --recursive).
                        .when(key == "submodules" && count > 0, |d| {
                            d.child(
                                div()
                                    .id("submodules-update")
                                    .size(px(18.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.hover))
                                    .tooltip(help::help(tr("Update all submodules to the commits this repository records, loading missing ones (git submodule update --init --recursive)"), p.dark))
                                    .child(icon("refresh-cw", 12., p.secondary))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.update_submodules(vec![], window, cx);
                                    })),
                            )
                        })
                        .when_some(match key {
                            "remote" => Some(tr("Add remote")),
                            "worktrees" => Some(tr("Add worktree")),
                            "tasks" => Some(tr("New task")),
                            "submodules" => Some(tr("Add submodule")),
                            _ => None,
                        }, |d, _help| {
                            // HeaderAddButton.
                            d.child(
                                div()
                                    .id(SharedString::from(format!("{key}-add")))
                                    .size(px(18.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.hover))
                                    .child(icon("plus", 12., p.secondary))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        match key {
                                            "remote" => this.open_sheet(sheets::SheetKind::AddRemote { then_push: None }, window, cx),
                                            "worktrees" => this.open_sheet(sheets::SheetKind::AddWorktree { base: None }, window, cx),
                                            "submodules" => this.open_sheet(sheets::SheetKind::AddSubmodule, window, cx),
                                            _ => this.new_task_sheet(git_cowork_core::cowork::models::TaskStatus::Todo, window, cx),
                                        }
                                    })),
                            )
                        })
                        .child(if highlight {
                            // CountBadge(.accent): reviews waiting for me.
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .min_w(px(18.))
                                .h(px(18.))
                                .px(px(5.))
                                .rounded_full()
                                .bg(p.accent)
                                .child(text(count.to_string(), 11., theme::white(1., 1.)).font_weight(FontWeight::SEMIBOLD))
                                .into_any_element()
                        } else {
                            text(count.to_string(), 11., p.secondary).font_weight(FontWeight::SEMIBOLD).into_any_element()
                        })
                        .into_any_element()
                }
                SidebarRow::Folder { name, depth, remote, id, collapsed } => {
                    // SidebarBuilder: a remote gets "network", its folders "folder".
                    let ic = if remote.is_some() { "globe" } else { "folder" };
                    let chevron = if collapsed { "chevron-right" } else { "chevron-down" };
                    div()
                    .id(SharedString::from(format!("side-{id}")))
                    // SidebarGroupRow: a tap toggles it (SidebarView.toggleFolder).
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed_groups.remove(&id) {
                            this.collapsed_groups.insert(id.clone());
                        }
                        cx.notify();
                    }))
                    .when_some(remote, |d, r| {
                        d.on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            let items = this.sidebar_remote_menu(r.clone());
                            this.open_menu(ev.position, items, cx);
                        }))
                    })
                    .flex()
                    .items_center()
                    .gap(px(side::GAP))
                    .h(px(m::ROW))
                    .pl(px(side::CONTENT + depth as f32 * side::INDENT))
                    .pr(px(side::CONTENT))
                    .child(side_chevron(Some(icon(chevron, 12., p.secondary))))
                    .child(side_icon(icon(ic, 14., p.secondary)))
                    .child(text(name, 13., p.text))
                    .into_any_element()
                }
                SidebarRow::Branch { name, full, depth, current, remote, ahead: _ } => {
                    let ci = ci_icon(ci_of.get(&full).copied());
                    let main = git_cowork_core::cleanup::main_position(if remote { full.split_once('/').map_or("", |f| f.1) } else { &full }, &self.repo.main_branches).is_some();
                    // SidebarRefRow: ahead/behind and a deleted upstream from
                    // for-each-ref; the help names the upstream.
                    let local = (!remote).then(|| self.repo.branches.get(&full)).flatten();
                    let (ahead, behind) = local.map(|b| (b.ahead, b.behind)).unwrap_or((0, 0));
                    let gone = local.is_some_and(|b| b.upstream_gone);
                    let both = if remote { checked_out.contains(full.as_str()) } else { pushed.contains(full.as_str()) };
                    let place = match (both, remote) {
                        (true, _) => tr("On this computer and online"),
                        (false, true) => tr("Only online"),
                        (false, false) => tr("Only on this computer"),
                    };
                    let row_help = match local.and_then(|b| b.upstream.clone()) {
                        Some(up) => format!("{full} → {up}\n{place}"),
                        None => format!("{full}\n{place}"),
                    };
                    // As on the graph's labels; each keeps its column.
                    let places = div()
                        .flex_none()
                        .flex()
                        .gap(px(4.))
                        .child(div().size(px(12.)).when(both || !remote, |d| d.child(icon("laptop", 12., p.secondary))))
                        .child(div().size(px(12.)).when(both || remote, |d| d.child(icon("cloud", 12., p.secondary))));
                    let counts = ahead_behind(SharedString::from(format!("side-ab-{full}")), ahead, behind, String::new());
                    let gone_id = SharedString::from(format!("side-gone-{full}"));
                    div()
                    .id(SharedString::from(format!("side-branch-{full}-{remote}")))
                    .on_mouse_down(MouseButton::Right, cx.listener({
                        let full = full.clone();
                        move |this, ev: &MouseDownEvent, _, cx| {
                            let items = if remote { this.sidebar_remote_branch_menu(full.clone()) } else { this.sidebar_local_menu(full.clone()) };
                            this.open_menu(ev.position, items, cx);
                        }
                    }))
                    // SidebarView: a click shows the branch's commit, a double
                    // click checks it out (primaryAction).
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        if ev.click_count() < 2 {
                            this.reveal_ref(&full, if remote { RefKind::Remote } else { RefKind::Local }, cx);
                        } else if remote {
                            this.checkout_and_pull(full.clone(), window, cx);
                        } else if !current {
                            this.checkout_local(full.clone(), window, cx);
                        }
                    }))
                    .flex()
                    .items_center()
                    .gap(px(side::GAP))
                    .h(px(side::BAND_H))
                    .my(px(side::BAND_Y))
                    .mx(px(side::BAND))
                    .pl(px(side::lead(depth)))
                    .pr(px(side::CONTENT - side::BAND))
                    .rounded(px(side::RADIUS))
                    .when(current, |d| d.bg(p.selection))
                    .when(!current, |d| d.hover(|s| s.bg(p.hover)))
                    .tooltip(help::help(row_help, p.dark))
                    // SidebarRefRow: the icon in the accent color, the name semibold.
                    .child(side_icon(icon(if current { "check" } else if main { "pin" } else { "git-branch" }, 13., if current { p.accent } else { p.secondary })))
                    .child(
                        text(name, 13., p.text)
                            .when(current, |t| t.font_weight(FontWeight::SEMIBOLD))
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .when(gone, |d| {
                        d.child(
                            div()
                                .id(gone_id)
                                .flex_none()
                                .child(icon("cloud-off", 12., p.tertiary))
                                .tooltip(help::help(tr("Upstream branch was deleted"), p.dark)),
                        )
                    })
                    .children(ci)
                    .children(counts)
                    .child(places)
                    .into_any_element()
                }
                SidebarRow::Worktree { branch, folder, current, dirty, ahead: _, path } => {
                    let ci = ci_icon(ci_of.get(&format!("wt:{}", path.display())).copied());
                    let wt = self.repo.worktrees.iter().find(|w| w.path == path);
                    let (ahead, behind) = wt.map(|w| (w.ahead, w.behind)).unwrap_or((0, 0));
                    let (locked, prunable) = wt.map(|w| (w.is_locked, w.is_prunable)).unwrap_or((false, false));
                    let progress = wt.and_then(|w| Some((w.conflicts, in_progress_texts(w)?)));
                    let shown_path = path.display().to_string();
                    let row_help = match &folder {
                        Some(f) => format!("{branch}\n{f} — {shown_path}"),
                        None => format!("{branch}\n{shown_path}"),
                    };
                    // ViewThatFits: the folder only when both names fit whole;
                    // otherwise the branch gets the width (the folder stays in
                    // the help text).
                    // SidebarRows: "Removing…" while git deletes the folder.
                    let removing = removals::contains(&path, cx);
                    let trailing = {
                        let mut w = 0.;
                        if removing {
                            w += 6. + 11. + 4. + text_width(tr("Removing…"), 11., FontWeight::NORMAL, window);
                        }
                        if dirty > 0 {
                            w += 6. + (text_width(&dirty.to_string(), 10., FontWeight::SEMIBOLD, window) + 8.).max(16.);
                        }
                        if let Some((_, (short, _))) = &progress {
                            w += 6. + 5. + 11. + 3. + text_width(short, 11., FontWeight::MEDIUM, window) + 5.;
                        }
                        if ahead > 0 || behind > 0 {
                            w += 6. + text_width("↑0 ↓0", 11., FontWeight::NORMAL, window);
                        }
                        w += (locked as u8 + (prunable && !removing) as u8) as f32 * 18.;
                        if ci.is_some() {
                            w += 18.;
                        }
                        w
                    };
                    let room = sidebar_w - 2. * side::CONTENT - side::CHEVRON - side::ICON - 3. * side::GAP - trailing;
                    let folder = folder.filter(|f| {
                        text_width(&branch, 13., if current { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }, window) + 8. + 12. + 4. + text_width(f, 11., FontWeight::NORMAL, window) <= room
                    });
                    let counts = ahead_behind(SharedString::from(format!("side-wt-ab-{shown_path}")), ahead, behind, push_pull_help(ahead, behind));
                    div()
                    .id(SharedString::from(format!("side-wt-{}", path.display())))
                    .on_mouse_down(MouseButton::Right, cx.listener({
                        let path = path.clone();
                        move |this, ev: &MouseDownEvent, _, cx| {
                            let items = this.sidebar_worktree_menu(path.clone(), cx);
                            this.open_menu(ev.position, items, cx);
                        }
                    }))
                    // SidebarView: a click shows the worktree's commit in the
                    // history, a double click opens the worktree in this tab.
                    .cursor_pointer()
                    .when(!current, |d| d.hover(|s| s.bg(p.hover)))
                    .on_click(cx.listener({
                        let path = path.clone();
                        move |this, ev: &ClickEvent, _, cx| {
                            if ev.click_count() >= 2 {
                                if !current {
                                    this.open_worktree_here(path.clone(), cx);
                                }
                            } else if let Some(head) = this.repo.worktrees.iter().find(|w| w.path == path).and_then(|w| w.head.clone()) {
                                this.show_in_history(head, cx);
                            }
                        }
                    }))
                    .flex()
                    .items_center()
                    .gap(px(side::GAP))
                    .h(px(side::BAND_H))
                    .my(px(side::BAND_Y))
                    .mx(px(side::BAND))
                    .px(px(side::CONTENT - side::BAND))
                    .rounded(px(side::RADIUS))
                    .when(current, |d| d.bg(p.selection))
                    .tooltip(help::help(row_help, p.dark))
                    // SidebarWorktreeRow: the current one's dot in the chevron column.
                    .child(side_chevron(current.then(|| div().size(px(6.)).rounded_full().bg(p.accent))))
                    .child(side_icon(icon(if wt.is_some_and(|w| w.branch_name().is_none()) { "circle-dot" } else { "git-branch" }, 13., if current { p.accent } else { p.secondary })))
                    .child(
                        text(branch, 13., p.text)
                            .when(current, |t| t.font_weight(FontWeight::SEMIBOLD))
                            .min_w_0()
                            .truncate(),
                    )
                    .when_some(folder, |d, f| {
                        // HStack(spacing: Space.m) after the branch.
                        d.child(div().flex().flex_none().items_center().ml(px(8. - side::GAP)).gap(px(4.)).child(icon("folder", 12., p.secondary)).child(text(f, 11., p.secondary)))
                    })
                    .child(div().flex_1())
                    .when(removing, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(4.))
                                .child(icon("loader-circle", 11., p.secondary))
                                .child(text(tr("Removing…"), 11., p.secondary)),
                        )
                    })
                    .when(prunable && !removing, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("side-prune-{shown_path}")))
                                .flex_none()
                                .child(icon("triangle-alert", 12., p.tertiary))
                                .tooltip(help::help(tr("Folder is missing; prune to clean up"), p.dark)),
                        )
                    })
                    .when(locked, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("side-lock-{shown_path}")))
                                .flex_none()
                                .child(icon("lock", 12., p.tertiary))
                                .tooltip(help::help(tr("Locked"), p.dark)),
                        )
                    })
                    .when_some(progress, |d, (conflicts, (short, help_text))| {
                        d.child(in_progress_chip(SharedString::from(format!("side-op-{shown_path}")), short, help_text, conflicts, &p))
                    })
                    .children(ci)
                    .when(dirty > 0, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("side-dirty-{shown_path}")))
                                .tooltip(help::help(trf("%lld uncommitted changes", &[&dirty]), p.dark))
                                .flex_none()
                                .min_w(px(16.))
                                .h(px(16.))
                                .px(px(4.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(alpha(p.modified, 0.18))
                                .child(text(dirty.to_string(), 10., p.readable_tint(p.modified)).font_weight(FontWeight::SEMIBOLD)),
                        )
                    })
                    .children(counts)
                    .into_any_element()
                }
                // This app's own: a submodule, its state at the end.
                SidebarRow::Submodule(sub) => {
                    use git_cowork_core::submodule::SubState;
                    let path = sub.path.clone();
                    let newer = self.sub_newer.get(&path).copied().unwrap_or(0);
                    let loaded = sub.loaded();
                    let mark = match sub.state {
                        SubState::NotLoaded => Some(("circle-dashed", p.tertiary, tr("Not loaded"))),
                        SubState::OtherCommit => Some(("git-commit-horizontal", p.modified, tr("On another commit"))),
                        SubState::Conflict => Some(("triangle-alert", p.deleted, tr("In conflict"))),
                        SubState::UpToDate => None,
                    };
                    let counts = ahead_behind(SharedString::from(format!("side-sub-ab-{path}")), 0, newer, String::new());
                    div()
                        .id(SharedString::from(format!("side-sub-{path}")))
                        .on_mouse_down(MouseButton::Right, cx.listener({
                            let path = path.clone();
                            move |this, ev: &MouseDownEvent, _, cx| {
                                let items = this.sidebar_submodule_menu(path.clone());
                                this.open_menu(ev.position, items, cx);
                            }
                        }))
                        .on_click(cx.listener({
                            let path = path.clone();
                            move |this, ev: &ClickEvent, window, cx| {
                                if ev.click_count() >= 2 {
                                    this.open_submodule(path.clone(), window, cx);
                                }
                            }
                        }))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .tooltip(help::help(submodules::row_help(&sub, newer), p.dark))
                        .flex()
                        .items_center()
                        .gap(px(side::GAP))
                        .h(px(side::BAND_H))
                        .my(px(side::BAND_Y))
                        .mx(px(side::BAND))
                        .pl(px(side::lead(0)))
                        .pr(px(side::CONTENT - side::BAND))
                        .rounded(px(side::RADIUS))
                        .child(side_icon(icon("folder-git-2", 13., if loaded { p.secondary } else { p.tertiary })))
                        .child(text(path.clone(), 13., if loaded { p.text } else { p.secondary }).flex_1().min_w_0().truncate())
                        .when(sub.changes, |d| d.child(div().flex_none().size(px(6.)).rounded_full().bg(p.modified)))
                        .when_some(mark, |d, (ic, color, label)| {
                            d.child(div().flex().flex_none().items_center().gap(px(3.)).child(icon(ic, 11., color)).child(text(label, 11., p.secondary)))
                        })
                        .children(counts)
                        .into_any_element()
                }
                // In a submodule: the repository above; a double click goes back.
                SidebarRow::Superproject { name, path } => div()
                    .id("side-superproject")
                    .on_mouse_down(MouseButton::Right, cx.listener({
                        let path = path.clone();
                        move |this, ev: &MouseDownEvent, _, cx| {
                            let items = this.sidebar_superproject_menu(path.clone());
                            this.open_menu(ev.position, items, cx);
                        }
                    }))
                    .on_click(cx.listener({
                        let path = path.clone();
                        move |this, ev: &ClickEvent, _, cx| {
                            if ev.click_count() >= 2 {
                                this.open_here(path.clone(), cx);
                            }
                        }
                    }))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .tooltip(help::help(format!("{}\n{}", path.display(), tr("This repository is a submodule of it. Double-click to go back.")), p.dark))
                    .flex()
                    .items_center()
                    .gap(px(side::GAP))
                    .h(px(side::BAND_H))
                    .my(px(side::BAND_Y))
                    .mx(px(side::BAND))
                    .pl(px(side::lead(0)))
                    .pr(px(side::CONTENT - side::BAND))
                    .rounded(px(side::RADIUS))
                    .child(side_icon(icon("corner-left-up", 13., p.secondary)))
                    .child(text(name, 13., p.text).min_w_0().truncate())
                    .child(div().flex_1())
                    .child(text(tr("contains this one"), 11., p.tertiary).flex_none())
                    .into_any_element(),
                SidebarRow::Stash { index, label } => {
                    let row = self.rows.rows.iter().position(|r| *r == HistoryRow::Stash(index));
                    let selector = self.repo.stashes.get(index).map(|s| s.selector.clone()).unwrap_or_default();
                    let stash_help = format!("{selector}: {label}");
                    let selected = row.is_some() && row == self.selected;
                    div()
                        .id(SharedString::from(format!("side-stash-{index}")))
                        .flex()
                        .items_center()
                        .gap(px(side::GAP))
                        .h(px(side::BAND_H))
                        .my(px(side::BAND_Y))
                        .mx(px(side::BAND))
                        .pl(px(side::lead(0)))
                        .pr(px(side::CONTENT - side::BAND))
                        .rounded(px(side::RADIUS))
                        .when(selected, |d| d.bg(p.selection))
                        .when(!selected, |d| d.hover(|s| s.bg(p.hover)))
                        .when_some(row, |d, r| {
                            d.cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                                window.focus(&this.focus, cx);
                                this.select(r, cx);
                                show_inspector(cx);
                            }))
                        })
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            let items = this.stash_menu(index);
                            this.open_menu(ev.position, items, cx);
                        }))
                        .tooltip(help::help(stash_help, p.dark))
                        .child(side_icon(icon("archive", 13., p.secondary)))
                        .child(text(label, 13., p.text).flex_1().min_w_0().truncate())
                        .into_any_element()
                }
                SidebarRow::Tag { name } => div()
                    .id(SharedString::from(format!("side-tag-{name}")))
                    .on_mouse_down(MouseButton::Right, {
                        let name = name.clone();
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            let items = this.sidebar_tag_menu(name.clone());
                            this.open_menu(ev.position, items, cx);
                        })
                    })
                    .flex()
                    .items_center()
                    .gap(px(side::GAP))
                    .h(px(side::BAND_H))
                    .my(px(side::BAND_Y))
                    .mx(px(side::BAND))
                    .pl(px(side::lead(0)))
                    .pr(px(side::CONTENT - side::BAND))
                    .rounded(px(side::RADIUS))
                    .hover(|s| s.bg(p.hover))
                    .cursor_pointer()
                    .on_click(cx.listener({
                        let name = name.clone();
                        move |this, ev: &ClickEvent, window, cx| {
                            if ev.click_count() < 2 {
                                this.reveal_ref(&name, RefKind::Tag, cx);
                            } else {
                                // RepoActions.checkout for a tag: switch --detach.
                                let tag = name.clone();
                                this.undoable(tr("Checkout"), move |root| git_cowork_core::branch::checkout_detached(root, &tag), window, cx);
                            }
                        }
                    }))
                    .child(side_icon(icon("tag", 13., p.secondary)))
                    .child(text(name, 13., p.text).flex_1().min_w_0().truncate())
                    .into_any_element(),
                // SidebarNoteRow: its text is also its help.
                SidebarRow::Note(s) => div()
                    .id(SharedString::from(format!("side-note-{s}")))
                    .tooltip(help::help(s, p.dark))
                    .flex()
                    .items_center()
                    .h(px(m::ROW))
                    .pl(px(side::TEXT))
                    // SidebarNoteRow: Theme.Font.small, tertiary.
                    .child(text(s, 11., p.tertiary))
                    .into_any_element(),
                SidebarRow::Message(s) => div()
                    .flex()
                    .items_center()
                    .min_h(px(m::ROW))
                    .py(px(4.))
                    .pl(px(side::TEXT))
                    .pr(px(side::CONTENT))
                    // All of it: it says what to do.
                    .child(text(s, 11., p.secondary).flex_1().min_w_0().line_height(px(15.)))
                    .into_any_element(),
                // SidebarPullRow: [CI or pull icon] #12 Title ……… Draft. A click
                // shows the head commit, a double click opens it on the host.
                SidebarRow::Pull { pull, ci } => {
                    let lead = match ci {
                        Some(st) => host::ci_badge(st, 13., 1., &p),
                        None => div().flex_none().child(icon("git-pull-request", 13., p.secondary)),
                    };
                    let sha = pull.head_sha.clone();
                    let url = pull.web_url.clone();
                    let help = trf("#%lld %@\n%@ → %@ · %@", &[&pull.number, &pull.title, &pull.branch, &pull.base, &pull.author]);
                    div()
                        .id(SharedString::from(format!("side-pull-{}", pull.number)))
                        .on_mouse_down(MouseButton::Right, {
                            let n = pull.number;
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                let items = this.sidebar_pull_menu(n);
                                this.open_menu(ev.position, items, cx);
                            })
                        })
                        .flex()
                        .items_center()
                        .gap(px(side::GAP))
                        .h(px(side::BAND_H))
                        .my(px(side::BAND_Y))
                        .mx(px(side::BAND))
                        .pl(px(side::lead(0)))
                        .pr(px(side::CONTENT - side::BAND))
                        .rounded(px(side::RADIUS))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            if ev.click_count() >= 2 {
                                if let Some(u) = &url {
                                    let _ = crate::external::open(u);
                                }
                            } else {
                                this.show_in_history(sha.clone(), cx);
                            }
                        }))
                        .tooltip(help::help(help, p.dark))
                        .child(side_icon(lead))
                        .child(text(format!("#{}", pull.number), 11., p.secondary).font_family(theme::MONO).flex_none())
                        .child(text(pull.title.clone(), 13., p.text).flex_1().min_w_0().truncate())
                        .when(pull.is_draft, |d| d.child(text(tr("Draft"), 11., p.tertiary).flex_none()))
                        .into_any_element()
                }
                SidebarRow::Link { title, icon: ic, key } => {
                    // Update Submodules stands out: something isn't where the repository says.
                    let strong = key == "submodulesUpdate";
                    div()
                    .id(SharedString::from(format!("side-link-{key}")))
                    .flex()
                    .items_center()
                    .gap(px(side::GAP))
                    .h(px(side::BAND_H))
                    .my(px(side::BAND_Y))
                    .mx(px(side::BAND))
                    .pl(px(side::lead(0)))
                    .rounded(px(side::RADIUS))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .on_click(cx.listener(move |this, _, window, cx| match key {
                        "team" => this.open_sheet(sheets::SheetKind::Team, window, cx),
                        // SidebarLink.signIn: Settings, where the accounts are.
                        "signIn" => settings_window::open_settings_at(this.force_dark, Some(settings_window::SettingsTab::Accounts), cx),
                        "reviews" => this.set_center(CenterMode::Reviews, window, cx),
                        "submodulesUpdate" => this.update_submodules(vec![], window, cx),
                        _ => this.set_center(CenterMode::Board, window, cx),
                    }))
                    .child(side_icon(icon(ic, 13., if strong { p.accent } else { p.tertiary })))
                    .child(text(title, 13., if strong { p.accent } else { p.secondary }))
                    .into_any_element()
                }
                // SidebarPersonRow: [avatar] Name @handle ……… you.
                SidebarRow::Person { member, me } => div()
                    .id(SharedString::from(format!("side-person-{}", member.email)))
                    .tooltip(help::help(format!("{} <{}>", member.name, member.email), p.dark))
                    .flex()
                    .items_center()
                    .gap(px(side::GAP))
                    .h(px(side::BAND_H))
                    .my(px(side::BAND_Y))
                    .mx(px(side::BAND))
                    .pl(px(side::lead(0)))
                    .pr(px(side::CONTENT - side::BAND))
                    .rounded(px(side::RADIUS))
                    .child(cowork_parts::avatar(Some(&member), 16., &p))
                    .child(text(cowork::display_name(&member), 13., p.text).flex_none().max_w(px(150.)).truncate())
                    .when(!member.handle.is_empty(), |d| d.child(text(format!("@{}", member.handle), 11., p.secondary).min_w_0().truncate()))
                    .child(div().flex_1())
                    .when(me, |d| d.child(text(tr("you"), 11., p.tertiary)))
                    .into_any_element(),
                // SidebarTaskRow: [status icon] CW-a3f9 Title.
                SidebarRow::Task(t) => {
                    let selected = on_board && self.cowork_selection == Some(cowork::CoworkSelection::Task(t.id.clone()));
                    let (ic, c) = cowork_parts::status_style(t.status);
                    let id = t.id.clone();
                    div()
                        .id(SharedString::from(format!("side-task-{}", t.id)))
                        .flex()
                        .items_center()
                        .gap(px(side::GAP))
                        .h(px(side::BAND_H))
                        .my(px(side::BAND_Y))
                        .mx(px(side::BAND))
                        .pl(px(side::lead(0)))
                        .pr(px(side::CONTENT - side::BAND))
                        .rounded(px(side::RADIUS))
                        .cursor_pointer()
                        .when(selected, |d| d.bg(p.selection))
                        .when(!selected, |d| d.hover(|s| s.bg(p.hover)))
                        .tooltip(help::help(format!("{} · {}\n{}", t.id, tr(t.status.title()), t.title), p.dark))
                        .on_click(cx.listener(move |this, _, _, cx| this.show_task(&id, cx)))
                        .on_mouse_down(MouseButton::Right, {
                            let id = t.id.clone();
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                let items = this.sidebar_task_menu(id.clone());
                                this.open_menu(ev.position, items, cx);
                            })
                        })
                        .child(side_icon(icon(ic, 13., c)))
                        .child(text(t.id.clone(), 11., p.secondary).font_family(theme::MONO).flex_none())
                        .child(text(t.title.clone(), 13., p.text).flex_1().min_w_0().truncate())
                        .into_any_element()
                }
                // SidebarReviewRow: [verdict icon] branch ……… requester / approvals.
                SidebarRow::Review { review: r, waiting } => {
                    let selected = on_board && self.cowork_selection == Some(cowork::CoworkSelection::Review(r.id.clone()));
                    let (ic, c, overall) = cowork_parts::verdict_style(r.overall(), &p);
                    let approvals = r.reviewers.values().filter(|v| **v == git_cowork_core::cowork::models::ReviewVerdict::Approved).count();
                    let requester = self.cowork.person(Some(&r.requester));
                    let id = r.id.clone();
                    div()
                        .id(SharedString::from(format!("side-review-{}", r.id)))
                        .flex()
                        .items_center()
                        .gap(px(side::GAP))
                        .h(px(side::BAND_H))
                        .my(px(side::BAND_Y))
                        .mx(px(side::BAND))
                        .pl(px(side::lead(0)))
                        .pr(px(side::CONTENT - side::BAND))
                        .rounded(px(side::RADIUS))
                        .cursor_pointer()
                        .when(selected, |d| d.bg(p.selection))
                        .when(!selected, |d| d.hover(|s| s.bg(p.hover)))
                        .tooltip(help::help(
                            if waiting {
                                let who = requester.as_ref().map(|m| m.name.clone()).unwrap_or_else(|| r.requester.clone());
                                trf("%@ asked you to review %@\n%@", &[&who, &r.branch, &r.title])
                            } else {
                                format!("{}: {overall}\n{}", r.branch, r.title)
                            },
                            p.dark,
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| this.show_review(&id, cx)))
                        .on_mouse_down(MouseButton::Right, {
                            let id = r.id.clone();
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                let items = this.sidebar_review_menu(id.clone());
                                this.open_menu(ev.position, items, cx);
                            })
                        })
                        .child(side_icon(icon(ic, 13., if waiting { p.accent } else { c })))
                        .child(text(r.branch.clone(), 13., p.text).when(waiting, |t| t.font_weight(FontWeight::SEMIBOLD)).flex_1().min_w_0().truncate())
                        .child(if waiting {
                            cowork_parts::avatar(requester.as_ref(), 16., &p).into_any_element()
                        } else {
                            div()
                                .id(SharedString::from(format!("side-approvals-{}", r.id)))
                                .child(text(format!("{approvals}/{}", r.reviewers.len()), 11., p.secondary))
                                .tooltip(help::help(trf("%lld of %lld approved", &[&approvals, &r.reviewers.len()]), p.dark))
                                .into_any_element()
                        })
                        .into_any_element()
                }
            };
            list = list.child(div().flex_none().child(el));
        }

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .h_full()
            .bg(p.sidebar)
            .child(filter)
            .child(list)
    }

    /// SidebarView.reveal for a branch or tag: its commit in the history,
    /// when it is among the loaded ones.
    fn reveal_ref(&mut self, name: &str, kind: RefKind, cx: &mut Context<Self>) {
        if let Some(c) = self.repo.commits.iter().find(|c| c.refs.iter().any(|r| r.kind == kind && r.name == name)) {
            let id = c.id.clone();
            self.show_in_history(id, cx);
        }
    }

    // ------------------------------------------------------------ table

    fn table(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let gw = self.graph_w();
        let refs = self.col_w.refs;
        // NSTableHeaderCell: one line, cut with "…" in a narrow column.
        let head = |s: &'static str| text(s, 11., p.secondary).font_weight(FontWeight::SEMIBOLD).truncate();
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(m::PANEL_HEADER + 1.))
            .border_b_1()
            .border_color(p.separator)
            .child(div().w(px(refs)).flex_none().overflow_hidden().pl(px(g::BADGE_LEAD)).child(head(tr("Branch / tag"))))
            .child(col_divider("col-refs", Col::Refs, p))
            .child(div().w(px(gw - 1.)).flex_none().overflow_hidden().pl(px(10.)).child(head(tr("Graph"))))
            .child(col_divider("col-graph", Col::Graph, p))
            .child(div().flex_1().min_w_0().pl(px(10.)).child(head(tr("Commit message"))))
            .when(self.columns.author, |d| d.child(col_divider("col-message", Col::Message, p)).child(div().w(px(self.col_w.author)).flex_none().overflow_hidden().pl(px(10.)).child(head(tr("Author")))))
            .when(self.columns.date, |d| {
                let left = if self.columns.author { Col::Author } else { Col::Message };
                d.child(col_divider("col-before-date", left, p)).child(div().w(px(self.col_w.date)).flex_none().overflow_hidden().pl(px(10.)).child(head(tr("Date"))))
            })
            .when(self.columns.sha, |d| {
                let left = if self.columns.date { Col::Date } else if self.columns.author { Col::Author } else { Col::Message };
                d.child(col_divider("col-before-sha", left, p)).child(div().w(px(self.col_w.sha)).flex_none().overflow_hidden().pl(px(10.)).child(head(tr("SHA"))))
            })
            // HistoryHeaderView: a gear at the right edge (over the last
            // title) opens the column menu, as does a right-click anywhere.
            .relative()
            .on_mouse_down(MouseButton::Right, cx.listener(|this, ev: &MouseDownEvent, _, cx| this.open_column_menu(ev.position, cx)))
            .child(
                div()
                    .id("history-columns")
                    .absolute()
                    .right_0()
                    .top_0()
                    .h_full()
                    .pl(px(6.))
                    .pr(px(10.))
                    .flex()
                    .items_center()
                    .bg(p.content)
                    .cursor_pointer()
                    .child(icon("settings", 11., p.tertiary))
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        let at = point(ev.position().x - px(10.), px(m::TABBAR + m::TOOLBAR + m::PANEL_HEADER + 2.));
                        this.open_column_menu(at, cx)
                    })),
            );

        let count = self.rows.len();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(p.content)
            .child(header)
            .child(
                uniform_list("history", count, cx.processor(|this, range: Range<usize>, window, cx| {
                    // HistoryTable: near the end, load more history, once per size.
                    let n = this.rows.rows.len();
                    if range.end + 50 >= n && this.more_requested_at != n && this.repo.has_more && !this.search.filtering() {
                        this.more_requested_at = n;
                        this.load_more_commits(cx);
                    }
                    let p = this.palette(window);
                    let spans = this.repo.graph.spans_in(this.rows.commit_range(range.clone()));
                    range
                        .map(|ix| {
                            let el = match this.rows.rows[ix].clone() {
                                HistoryRow::Commit(i) => this.row(ix, i, &p, &spans, cx),
                                _ => this.wip_row(ix, &p, cx),
                            };
                            // Right-click selects the row and opens its menu.
                            div()
                                .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    this.select(ix, cx);
                                    let items = this.row_menu(ix);
                                    this.open_menu(ev.position, items, cx);
                                }))
                                .child(el)
                                .into_any_element()
                        })
                        .collect::<Vec<_>>()
                }))
                .track_scroll(&self.scroll)
                .flex_1(),
            )
            .relative()
            .children(self.search_note(p))
            .children(self.empty_repo_state(p, cx))
    }

    /// List row `ix` showing commit `i`.
    fn row(&self, ix: usize, i: usize, p: &Palette, spans: &[Span], cx: &mut Context<Self>) -> AnyElement {
        let commit = &self.repo.commits[i];
        let row = self.repo.graph.rows[i];
        let gw = self.graph_w();
        let refs = self.col_w.refs;
        let selected = self.selected == Some(ix);
        let hovered = self.hovered == Some(ix);
        let is_head = commit.id == self.repo.head_id;
        // The selected row is never dimmed (HistoryCell.swift).
        let dimmed = !selected && !self.repo.on_head.contains(&commit.id);
        let lane_c = theme::lane(row.color as usize);
        // While filtering every node sits in the first lane, without lines.
        let filtering = self.search.filtering();
        let node_x = refs + g::node_x(if filtering { 0 } else { row.lane as usize }, gw);
        let mid = g::ROW / 2.0;
        let bg = p.content;

        // Row background, as in HistoryRowView.swift: a capsule from the node
        // to the right edge, its round end centered on the node, plus a wash
        // left of the node on the selected and the checked-out row.
        // The other compared commit shows like a hovered row.
        let hover_fill = ((hovered || self.in_compare(&commit.id)) && !selected).then_some(p.hover);
        let (wash, band_alpha) = if selected {
            (Some((alpha(lane_c, g::band::SELECTED_WASH), false)), g::band::SELECTED)
        } else if is_head {
            let a = g::band::HEAD + if hovered { 0.06 } else { 0.0 };
            (Some((alpha(lane_c, g::band::HEAD_WASH), true)), a)
        } else {
            (None, g::band::ALPHA * if dimmed { g::band::DIM } else { 1.0 })
        };
        let band = alpha(lane_c, band_alpha);
        // Text on the strong selected band: white or near-black, whichever reads.
        let on_band = selected.then(|| theme::readable_text(blend(bg, lane_c, g::band::SELECTED)));

        let lines: Vec<GraphLine> = if filtering { Vec::new() } else { self.repo.graph.lines(i).to_vec() };
        // Dashed lines of WIP rows above that join this node sideways.
        let joins = self.rows.joins.get(&i).cloned().unwrap_or_default();
        // Lanes passing straight through. Lanes past the right edge share
        // the last slot; one line per slot is enough.
        let mut through: Vec<(f32, u32)> = Vec::new();
        for s in spans.iter().filter(|s| !filtering && s.start as usize <= i && i <= s.end as usize) {
            let x = refs + g::node_x(s.lane as usize, gw);
            match through.iter_mut().find(|(tx, _)| *tx == x) {
                Some(t) => t.1 = s.color,
                None => through.push((x, s.color)),
            }
        }
        let badge = commit.badges.first().cloned();
        let expandable = badge.as_ref().is_some_and(|b| commit.badges.len() > 1 || badge_name_cut(b, self.badge_room(), cx));
        let expanded = self.badge_list == Some(ix);
        let connector = badge.as_ref().map(|_| alpha(lane_c, if dimmed { 0.5 } else { 0.9 }));
        // Commit node: author color inside a ring of the lane color; merge
        // commits get a small lane-colored dot. Painted here, not as divs, so
        // node and HEAD ring share exact (unrounded) centers. Lines keep full
        // color on dimmed rows; nodes blend toward the background
        // (GraphDrawing.faded: controlBackgroundColor), so lines don't show
        // through, and their initials drop to 0.8.
        let merge = commit.parents.len() > 1;
        let faded = |c: Rgba| if dimmed { blend(c, p.content, 1. - g::DIMMED) } else { c };
        let ring_c = faded(lane_c);
        let author_c = faded(theme::person(&commit.email));

        let paint = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let o = bounds.origin;
                let at = |x: f32, y: f32| point(o.x + px(x), o.y + px(y));
                let w = f32::from(bounds.size.width);
                let inset = g::band::INSET;
                let h = g::ROW - 2. * inset;
                if let Some(c) = hover_fill {
                    window.paint_quad(fill(Bounds::new(at(0., 0.), size(px(w), px(g::ROW))), c));
                }
                if let Some((c, inset_wash)) = wash {
                    let top = if inset_wash { inset } else { 0. };
                    window.paint_quad(fill(Bounds::new(at(0., top), size(px(node_x), px(g::ROW - 2. * top))), c));
                }
                if band.a > 0. {
                    let r = px(h / 2.);
                    window.paint_quad(
                        fill(Bounds::new(at(node_x - h / 2., inset), size(px(w - node_x + h / 2.), px(h))), band)
                            .corner_radii(Corners { top_left: r, bottom_left: r, top_right: px(0.), bottom_right: px(0.) }),
                    );
                }
                if let Some(c) = connector {
                    let x0 = refs;
                    window.paint_quad(fill(Bounds::new(at(x0, mid - 0.75), size(px(node_x - g::NODE / 2. - x0), px(1.5))), c));
                }
                let y = |a: Anchor| match a {
                    Anchor::Top => 0.0,
                    Anchor::Middle => mid,
                    Anchor::Bottom => g::ROW,
                };
                for (x, c) in &through {
                    let mut b = PathBuilder::stroke(px(g::LINE));
                    b.move_to(at(*x, 0.));
                    b.line_to(at(*x, g::ROW));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, theme::lane(*c as usize));
                    }
                }
                let r = g::BEND;
                for line in &lines {
                    let x1 = refs + g::node_x(line.from_lane as usize, gw);
                    let x2 = refs + g::node_x(line.to_lane as usize, gw);
                    let (y1, y2) = (y(line.from), y(line.to));
                    let mut b = PathBuilder::stroke(px(g::LINE));
                    b.move_to(at(x1, y1));
                    if x1 == x2 {
                        b.line_to(at(x2, y2));
                    } else if line.from == Anchor::Middle {
                        let dir = if x2 > x1 { 1.0 } else { -1.0 };
                        b.line_to(at(x2 - dir * r, y1));
                        b.cubic_bezier_to(at(x2, y1 + r), at(x2, y1), at(x2, y1));
                        b.line_to(at(x2, y2));
                    } else {
                        let dir = if x2 > x1 { 1.0 } else { -1.0 };
                        b.line_to(at(x1, y2 - r));
                        b.cubic_bezier_to(at(x1 + dir * r, y2), at(x1, y2), at(x1, y2));
                        b.line_to(at(x2, y2));
                    }
                    if let Ok(path) = b.build() {
                        window.paint_path(path, theme::lane(line.color as usize));
                    }
                }

                for j in &joins {
                    // GraphDrawing.drawWIPJoin: down its own lane from the
                    // top, then sideways into the node.
                    let x = refs + g::node_x(j.lane, gw);
                    let dir = if node_x > x { 1.0 } else { -1.0 };
                    let mut b = PathBuilder::stroke(px(2.)).dash_array(&[px(g::WIP_DASH.0), px(g::WIP_DASH.1)]);
                    b.move_to(at(x, 0.));
                    b.line_to(at(x, mid - r));
                    b.cubic_bezier_to(at(x + dir * r, mid), at(x, mid), at(x, mid));
                    b.line_to(at(node_x, mid));
                    if let Ok(path) = b.build() {
                        let c = theme::lane(j.color as usize);
                        window.paint_path(path, if j.dimmed { alpha(c, 0.6) } else { c });
                    }
                }

                let circle = |d: f32| Bounds::new(at(node_x - d / 2., mid - d / 2.), size(px(d), px(d)));
                if is_head {
                    // Ring centered 2.5 + 1 outside the node, 2 wide (GraphDrawing.swift).
                    let d = g::NODE + 2. * (g::HEAD_RING_GAP + g::HEAD_RING);
                    window.paint_quad(
                        fill(circle(d), gpui_kit::transparent_black())
                            .corner_radii(px(d / 2.))
                            .border_widths(px(g::HEAD_RING))
                            .border_color(ring_c),
                    );
                }
                if merge {
                    let d = g::MERGE_DOT;
                    window.paint_quad(fill(circle(d), ring_c).corner_radii(px(d / 2.)));
                } else {
                    let d = g::NODE;
                    window.paint_quad(
                        fill(circle(d), author_c)
                            .corner_radii(px(d / 2.))
                            .border_widths(px(g::NODE_RING))
                            .border_color(ring_c),
                    );
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        // Centered on the node, `d` wide.
        let on_node = |d: f32| div().absolute().left(px(node_x - d / 2.)).top(px(mid - d / 2.)).size(px(d));
        // Inter runs larger than SF, so 8 pt here matches the Mac's 9 pt.
        let letters = git::initials(&commit.author);
        let letters_c = alpha(theme::readable_text(author_c), if dimmed { 0.8 } else { 1. });
        let initials = move || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(g::INITIALS))
                .line_height(px(g::NODE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(letters_c)
                .child(letters.clone())
                .into_any_element()
        };
        // Linux addition: the author's profile picture inside the ring,
        // instead of the initials. Dimmed rows wash it toward the background,
        // as `faded` does the node's color.
        let face = (!merge).then(|| match crate::avatars::picture(&commit.email) {
            Some(path) => on_node(g::NODE - 2. * g::NODE_RING)
                .child(crate::avatars::round(path, author_c, initials, p).size_full())
                .when(dimmed, |e| e.child(div().absolute().top_0().left_0().size_full().rounded_full().bg(alpha(p.content, 1. - g::DIMMED)))),
            None => on_node(g::NODE).child(initials()),
        });

        let text_c = if let Some(c) = on_band {
            c
        } else if dimmed {
            dimmed_text(p)
        } else {
            p.text
        };
        // HistoryCell.secondaryText: body, author, date and sha.
        let date_c = if let Some(c) = on_band {
            alpha(c, 0.78)
        } else if dimmed {
            p.tertiary
        } else {
            p.secondary
        };
        let marks = self.row_marks(commit, p, cx);

        div()
            .id(("row", ix))
            .relative()
            .flex()
            .items_center()
            .h(px(g::ROW))
            .w_full()
            .cursor_pointer()
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                let next = if *h { Some(ix) } else if this.hovered == Some(ix) { None } else { this.hovered };
                if next != this.hovered {
                    this.hovered = next;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                // ⌘-click (Ctrl-click) a commit: compare it with the selected one.
                if ev.modifiers().secondary(cx) && this.compare_click(ix, cx) {
                    return;
                }
                this.select(ix, cx);
                show_inspector(cx);
                if ev.click_count() == 2 {
                    this.double_click(ix, window, cx);
                }
            }))
            .child(paint)
            .child(
                // Badges, then the connector from their right edge to the
                // column end (HistoryCell.drawBadges); never behind a badge.
                div()
                    .w(px(refs))
                    .flex_none()
                    .relative()
                    .flex()
                    .items_center()
                    .pl(px(g::BADGE_LEAD))
                    .when_some(badge, |d, b| {
                        let more = commit.badges.len() - 1;
                        d.child(
                            div()
                                .id(("badges", ix))
                                .when(expandable, |d| d.on_hover(cx.listener(move |this, h: &bool, _, cx| this.hover_badges(ix, *h, cx))))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .min_w_0()
                                .max_w(px(self.badge_room()))
                                .child(badge_view(&b, lane_c, p))
                                .when(more > 0, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .h(px(m::CHIP - 4.))
                                            .px(px(5.))
                                            .rounded(px(4.))
                                            .bg(alpha(lane_c, 0.22))
                                            .child(text(format!("+{more}"), 10., p.secondary).font_weight(FontWeight::SEMIBOLD)),
                                    )
                                }),
                        )
                    })
                    .when_some(connector, |d, c| d.child(div().flex_1().min_w_0().h(px(1.5)).bg(c)))
                    .when(expanded, |d| d.child(self.badge_list_view(ix, i, lane_c, p, cx))),
            )
            .child(div().w(px(gw)).flex_none())
            .child(
                div()
                    .id(("message", ix))
                    .flex_1()
                    .min_w_0()
                    .px(px(10.))
                    .text_color(text_c)
                    .text_size(px(13.))
                    .flex()
                    .items_baseline()
                    .overflow_hidden()
                    .when(!marks.is_empty(), |d| {
                        let tooltip = marks.tooltip();
                        d.child(self.marks_view(&marks, on_band, dimmed, p)).tooltip(help::help(tooltip, p.dark))
                    })
                    .child(div().min_w_0().whitespace_nowrap().truncate().child(commit.subject.clone()))
                    // GraphStyle.Text.bodySeparator + bodyPreview, 12 pt secondary;
                    // it gets the room the subject leaves.
                    .when(!commit.body.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pl(px(12.))
                                .text_size(px(12.))
                                .text_color(date_c)
                                .whitespace_nowrap()
                                .truncate()
                                .child(commit.body.clone()),
                        )
                    }),
            )
            // HistoryCell: author and date 12 pt, the short sha mono 11 pt.
            .when(self.columns.author, |d| {
                d.child(div().w(px(self.col_w.author)).flex_none().pl(px(10.)).text_size(px(12.)).text_color(date_c).truncate().child(commit.author.clone()))
            })
            .when(self.columns.date, |d| {
                d.child(
                    div()
                        .w(px(self.col_w.date))
                        .flex_none()
                        .pl(px(10.))
                        .text_size(px(12.))
                        .text_color(date_c)
                        .truncate()
                        .child(git::relative(commit.time, &commit.short_date)),
                )
            })
            .when(self.columns.sha, |d| {
                d.child(
                    div().w(px(self.col_w.sha)).flex_none().pl(px(10.)).text_size(px(11.)).font_family(theme::MONO).text_color(date_c).truncate().child(commit.short().to_string()),
                )
            })
            .children(face)
            .into_any_element()
    }

    /// A "// WIP" row (HistoryCell.drawWIPGraph / drawWIPMessage): dashed
    /// ring and line down to the commit, lanes passing straight through, and
    /// the summary box with change counts, or "// WIP 2 on branch" for
    /// another worktree. Band only when hovered or selected.
    fn wip_row(&self, ix: usize, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(w): Option<WipInfo> = self.rows.wip.get(&ix).cloned() else { return div().h(px(g::ROW)).into_any_element() };
        let other = match self.rows.rows[ix] {
            HistoryRow::OtherWip(i) => Some(i),
            _ => None,
        };
        let stash = match self.rows.rows[ix] {
            HistoryRow::Stash(i) => self.repo.stashes.get(i).cloned(),
            _ => None,
        };
        let is_stash = stash.is_some();
        let gw = self.graph_w();
        let refs = self.col_w.refs;
        let selected = self.selected == Some(ix);
        let hovered = self.hovered == Some(ix);
        let dimmed = other.is_some() && !selected;
        let lane_c = theme::lane(w.color as usize);
        let node_x = refs + g::node_x(w.lane, gw);
        let mid = g::ROW / 2.0;
        let bg = p.content;

        let (wash, band_alpha) = if selected {
            (Some(alpha(lane_c, g::band::SELECTED_WASH)), g::band::SELECTED)
        } else if hovered {
            (None, g::band::ALPHA * if dimmed { g::band::DIM } else { 1.0 })
        } else {
            (None, 0.0)
        };
        let band = alpha(lane_c, band_alpha);
        let on_band = selected.then(|| theme::readable_text(blend(bg, lane_c, g::band::SELECTED)));
        let stroke = if dimmed { alpha(lane_c, 0.6) } else { lane_c };
        let has_target = w.target.is_some();
        let pass = w.pass_through.clone();
        let dashed = w.dashed_through.clone();
        let own_lane = w.lane;

        let paint = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let o = bounds.origin;
                let at = |x: f32, y: f32| point(o.x + px(x), o.y + px(y));
                let width = f32::from(bounds.size.width);
                let inset = g::band::INSET;
                let h = g::ROW - 2. * inset;
                if let Some(c) = wash {
                    window.paint_quad(fill(Bounds::new(at(0., 0.), size(px(node_x), px(g::ROW))), c));
                }
                if band.a > 0. {
                    let r = px(h / 2.);
                    window.paint_quad(
                        fill(Bounds::new(at(node_x - h / 2., inset), size(px(width - node_x + h / 2.), px(h))), band)
                            .corner_radii(Corners { top_left: r, bottom_left: r, top_right: px(0.), bottom_right: px(0.) }),
                    );
                }
                let r = g::NODE / 2. - 1.;
                let dash = [px(g::WIP_DASH.0), px(g::WIP_DASH.1)];
                // Lanes entering the commit below pass straight through.
                for (lane, color) in &pass {
                    let x = refs + g::node_x(*lane, gw);
                    let mut b = PathBuilder::stroke(px(g::LINE));
                    b.move_to(at(x, 0.));
                    b.line_to(at(x, if *lane == own_lane { mid - r } else { g::ROW }));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, theme::lane(*color as usize));
                    }
                }
                // WIP rows higher up on the same commit pass by in their own lanes.
                for (lane, color) in &dashed {
                    let x = refs + g::node_x(*lane, gw);
                    let mut b = PathBuilder::stroke(px(2.)).dash_array(&dash);
                    b.move_to(at(x, 0.));
                    b.line_to(at(x, g::ROW));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, alpha(theme::lane(*color as usize), 0.6));
                    }
                }
                if has_target {
                    let mut b = PathBuilder::stroke(px(2.)).dash_array(&dash);
                    b.move_to(at(node_x, mid + r));
                    b.line_to(at(node_x, g::ROW));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, stroke);
                    }
                }
                if is_stash {
                    // A dashed rounded square, lightly filled (drawWIPGraph(stash:)).
                    let (x0, y0, x1, y1, q) = (node_x - r, mid - r, node_x + r, mid + r, 4.0);
                    let k = 0.552_284_8 * q;
                    let mut b = PathBuilder::fill();
                    rounded_square(&mut b, &at, (x0, y0, x1, y1, q, k));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, alpha(lane_c, 0.18));
                    }
                    let mut b = PathBuilder::stroke(px(2.)).dash_array(&dash);
                    rounded_square(&mut b, &at, (x0, y0, x1, y1, q, k));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, stroke);
                    }
                    return;
                }
                // Dashed ring: a circle from four cubic arcs.
                let k = 0.552_284_8 * r;
                let (cx0, cy0) = (node_x, mid);
                let mut b = PathBuilder::stroke(px(2.)).dash_array(&dash);
                b.move_to(at(cx0 + r, cy0));
                b.cubic_bezier_to(at(cx0, cy0 + r), at(cx0 + r, cy0 + k), at(cx0 + k, cy0 + r));
                b.cubic_bezier_to(at(cx0 - r, cy0), at(cx0 - k, cy0 + r), at(cx0 - r, cy0 + k));
                b.cubic_bezier_to(at(cx0, cy0 - r), at(cx0 - r, cy0 - k), at(cx0 - k, cy0 - r));
                b.cubic_bezier_to(at(cx0 + r, cy0), at(cx0 + k, cy0 - r), at(cx0 + r, cy0 - k));
                b.close();
                if let Ok(path) = b.build() {
                    window.paint_path(path, stroke);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let primary = on_band.unwrap_or(if dimmed { dimmed_text(p) } else { p.text });
        let secondary = on_band.map(|c| alpha(c, 0.78)).unwrap_or(if dimmed { p.tertiary } else { p.secondary });
        let count_alpha = if dimmed { g::DIMMED + 0.2 } else { 1.0 };
        let count = |st: git_cowork_core::status::FileStatus, n: usize| {
            let (ic, col) = p.status(st);
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(3.))
                .child(icon(ic, 11., alpha(col, count_alpha)))
                .child(text(n.to_string(), 12., alpha(col, count_alpha)).font_weight(FontWeight::MEDIUM))
        };

        let message: AnyElement = match (&stash, other) {
            // "fix login  on main", or "Stashed changes" in italics.
            (Some(st), _) => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .min_w_0()
                .whitespace_nowrap()
                .child(match st.title() {
                    Some(t) => text(t.to_string(), 13., primary).min_w_0().truncate(),
                    None => text(tr("Stashed changes"), 12., primary).italic(),
                })
                .when_some(st.branch().map(str::to_string), |d, b| d.child(text(trf("on %@", &[&b]), 11., secondary).flex_none()))
                .into_any_element(),
            (None, None) => {
                let summary = self.composer.summary.read(cx).value();
                let empty = summary.is_empty();
                let groups = ChangeCounts::new(&self.repo.status.all()).groups();
                div()
                    .flex()
                    .items_center()
                    .gap(px(g::WIP_COUNT_SPACING))
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_shrink(1.)
                            .min_w(px(60.))
                            .w(px(g::WIP_BOX_MIN_WIDTH))
                            .h(px(g::WIP_BOX_HEIGHT))
                            .px(px(10.))
                            .rounded(px(6.))
                            .bg(alpha(p.content, 0.7))
                            .border_1()
                            .border_color(p.tertiary)
                            .child(
                                text(if empty { SharedString::from("// WIP") } else { summary }, 13., if empty { p.tertiary } else { p.text })
                                    .min_w_0()
                                    .truncate(),
                            ),
                    )
                    .children(groups.into_iter().map(|(st, n)| count(st, n)))
                    .into_any_element()
            }
            (None, Some(_)) => div()
                .flex()
                .items_center()
                .gap(px(g::WIP_COUNT_SPACING))
                .min_w_0()
                .whitespace_nowrap()
                .child(text("// WIP", 12., primary).italic())
                .when(w.changes > 0, |d| d.child(count(git_cowork_core::status::FileStatus::Modified, w.changes)))
                .when_some(w.branch.clone(), |d, b| {
                    d.child(div().flex().gap(px(4.)).child(text(trf("on %@", &[&""]).trim_end().to_string(), 11., secondary)).child(text(b, 11., primary)))
                })
                .when_some(other.and_then(|i| self.repo.worktrees.get(i)).and_then(|wt| Some((wt.conflicts, in_progress_texts(wt)?))), |d, (conflicts, (short, help_text))| {
                    d.child(in_progress_chip(SharedString::from(format!("wip-op-{ix}")), short, help_text, conflicts, p))
                })
                .into_any_element(),
        };

        div()
            .id(("row", ix))
            .relative()
            .flex()
            .items_center()
            .h(px(g::ROW))
            .w_full()
            .cursor_pointer()
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                let next = if *h { Some(ix) } else if this.hovered == Some(ix) { None } else { this.hovered };
                if next != this.hovered {
                    this.hovered = next;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                // ⌘-click (Ctrl-click) a commit: compare it with the selected one.
                if ev.modifiers().secondary(cx) && this.compare_click(ix, cx) {
                    return;
                }
                this.select(ix, cx);
                show_inspector(cx);
                if ev.click_count() == 2 {
                    this.double_click(ix, window, cx);
                }
            }))
            .child(paint)
            .when(is_stash, |d| {
                d.child(div().absolute().top(px(mid - 5.5)).left(px(node_x - 5.5)).child(icon("archive", 11., lane_c)))
            })
            .child(div().w(px(refs + gw)).flex_none())
            .child(div().flex_1().min_w_0().px(px(10.)).child(message))
            .when(self.columns.author, |d| d.child(div().w(px(self.col_w.author)).flex_none()))
            .when(self.columns.date, |d| {
                d.child(div().w(px(self.col_w.date)).flex_none().children(
                    stash.as_ref().and_then(|s| s.time.map(|t| text(git::relative(t, &s.short_date), 12., secondary).whitespace_nowrap())),
                ))
            })
            // A stash shows its selector where commits show the sha.
            .when(self.columns.sha, |d| {
                d.child(div().w(px(self.col_w.sha)).flex_none().pl(px(10.)).children(
                    stash.as_ref().map(|s| text(s.selector.clone(), 11., secondary).font_family(theme::MONO).whitespace_nowrap().truncate()),
                ))
            })
            .into_any_element()
    }

    // ------------------------------------------------------------ inspector

    fn inspector(&self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(panel) = self.compare_panel(p, cx) {
            return panel;
        }
        let row = self.selected.and_then(|r| self.rows.rows.get(r)).cloned().or_else(|| self.kept.as_ref().map(|k| k.1.clone()));
        let ix = match row {
            Some(HistoryRow::Commit(i)) => i,
            Some(HistoryRow::Wip) => return self.changes_panel(p, window, cx),
            Some(HistoryRow::OtherWip(w)) => return self.worktree_panel(w, p, window, cx),
            Some(HistoryRow::Stash(i)) => return self.stash_panel(i, p, cx),
            None => {
                // InspectorColumn: EmptyState fills the column (centered).
                return div()
                    .size_full()
                    .flex()
                    .child(changes::empty_state("git-commit-horizontal", tr("Select a commit"), None, p))
                    .into_any_element();
            }
        };
        let c = &self.repo.commits[ix];
        let details = self.details.as_ref();
        let pad = px(m::PANEL_PADDING);

        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(m::PANEL_HEADER + 1.))
            .px(pad)
            .bg(p.panel_header)
            .border_b_1()
            .border_color(p.separator)
            .child(text("Commit", 15., p.text).font_weight(FontWeight::SEMIBOLD))
            // CommitPanel.header: a click copies the full sha.
            .child({
                let full = c.id.clone();
                div()
                    .id("commit-sha")
                    .cursor_pointer()
                    .child(text(if self.sha_copied { tr("copied").to_string() } else { c.short().to_string() }, 13., p.accent).font_family(theme::MONO))
                    .tooltip(help::help(trf("Copy full SHA %@", &[&c.id]), p.dark))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(full.clone()));
                        this.sha_copied = true;
                        this.sha_copied_task = Some(cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(std::time::Duration::from_millis(1200)).await;
                            this.update(cx, |this, cx| {
                                this.sha_copied = false;
                                cx.notify();
                            })
                            .ok();
                        }));
                        cx.notify();
                    }))
            })
            .child(div().flex_1())
            // CommitPanel: "Open on github.com", a link to the commit's page.
            .children(self.links(None).map(|l| {
                let url = l.commit_url(&c.id);
                div()
                    .id("commit-open-web")
                    .tooltip(help::help(url.clone(), p.dark))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .min_w_0()
                    .cursor_pointer()
                    .child(icon("square-arrow-up-right", 12., p.accent))
                    .child(text(trf("Open on %@", &[&l.host]), 11., p.accent).truncate())
                    .on_click(move |_, _, _| {
                        let _ = crate::external::open(&url);
                    })
            }));

        let (body, co_authors) = details.map(|d| git_cowork_core::commit_text::split(&d.body)).unwrap_or_default();
        let card = parts::message_card(c.subject.clone(), Some(body), p);
        // AuthorBlock.committerDiffers.
        let committed = details
            .and_then(|d| d.committer.as_ref())
            .filter(|(name, email, _)| *name != c.author || *email != c.email)
            .map(|(name, _, stamp)| trf("committed by %@, %@", &[name, stamp]));
        let author = parts::author_block(&c.author, &c.email, &c.stamp, committed, self.parent_links(&c.parents.clone(), p, cx), p);
        if !co_authors.is_empty() {
            self.look_up_people(co_authors.iter().map(|a| crate::avatars::Person::new(&a.email, None)).collect(), cx);
        }
        let co_authors = (!co_authors.is_empty()).then(|| parts::co_author_list(&co_authors, p));

        // CommitPanel: a RefBadge per ref (refsByCommit, the local branch
        // and its remote apart), on the lane's tint: its symbol, the name
        // in the primary color, semibold only for HEAD (Components.swift).
        let tint = theme::lane(self.repo.graph.rows[ix].color as usize);
        let head_branch = self.repo.head_branch.clone();
        let is_head = |r: &git::RefLabel| r.kind == RefKind::Local && r.name == head_branch;
        // RepoModel's refsByCommit order: HEAD, then local, remote, tag, by name.
        let mut refs: Vec<&git::RefLabel> = c.refs.iter().collect();
        refs.sort_by_key(|r| (!is_head(r), match r.kind { RefKind::Local => 0, RefKind::Remote => 1, RefKind::Tag => 2 }, r.name.clone()));
        let chips = div().flex().flex_wrap().gap(px(4.)).children(refs.into_iter().enumerate().map(|(i, r)| {
            let head = is_head(r);
            let symbol = match r.kind {
                RefKind::Local if head => "check",
                RefKind::Local => "git-branch",
                RefKind::Remote => "cloud",
                RefKind::Tag => "tag",
            };
            div()
                .id(("commit-ref", i))
                .tooltip(help::help(r.name.clone(), p.dark))
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(6.))
                .py(px(2.))
                .rounded(px(4.))
                .bg(alpha(tint, 0.15))
                .child(icon(symbol, 10., p.text))
                .child(text(r.name.clone(), 11., p.text).line_height(px(14.)).when(head, |t| t.font_weight(FontWeight::SEMIBOLD)))
        }));

        let links = self.commit_links(&c.id.clone(), &c.refs.clone(), p, cx);
        let files = details.map(|d| d.files.clone()).unwrap_or_default();
        let files_header = parts::files_header(&files, self.file_view_controls(p, cx), p);
        let (id, parent) = (c.id.clone(), c.parents.first().cloned());
        let file_list = self.file_list(
            "files",
            files,
            move |f| DiffTarget::Commit { id: id.clone(), parent: parent.clone(), file: f.clone() },
            p,
            cx,
        );

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .h_full()
            .bg(p.content)
            .child(header)
            .children(self.working_copy_banner(p, cx))
            // The details sit on the panel's grey (sampled from 01-history:
            // 246 light, 40 dark), the file list below on white.
            .child(div().flex().flex_col().gap(px(m::SECTION_GAP)).p(pad).bg(p.panel_header).child(card).child(author).children(co_authors).child(chips).children(links))
            .child(files_header)
            .child(file_list)
            .into_any_element()
    }

    // ------------------------------------------------------------ status bar

    fn statusbar(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .gap(px(16.))
            .h(px(m::STATUSBAR))
            .px(px(12.))
            .bg(p.bar)
            .child(self.activity(p))
            .children(self.compare_mark_chip(p, cx))
            .child(div().flex_1())
            .border_t_1()
            .border_color(p.separator)
            .children(self.update_badge(p, cx))
            // AutoFetchStatus: only when background fetching paused for a sign-in.
            .when(self.auto_fetch.paused.is_some(), |d| {
                d.child(
                    div()
                        .id("auto-fetch-paused")
                        .tooltip(help::help(
                            trf(
                                "Automatic fetch couldn't sign in and stopped, so it doesn't retry with the same credentials:\n%@\n\nClick to fetch now. It resumes after you sign in under Settings › Accounts or a fetch, pull or push works.",
                                &[&self.auto_fetch.paused.clone().unwrap_or_default()],
                            ),
                            p.dark,
                        ))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .when(!self.busy, |d| d.cursor_pointer().on_click(cx.listener(|this, _, window, cx| this.fetch(window, cx))))
                        .child(icon("triangle-alert", 11., p.modified))
                        .child(text(tr("Auto-fetch paused"), 11., p.secondary)),
                )
            })
            .child(self.cowork_sync_status(p, cx))
            .child({
                // StatusBar.upstream: "↑2 ↓1 origin/main", a check when in
                // sync, "No upstream" on a branch without one.
                let st = &self.repo.status;
                match &st.upstream {
                    Some(up) => {
                        let sync_help = if st.ahead == 0 && st.behind == 0 { trf("Up to date with %@", &[&up]) } else { trf("%lld ahead, %lld behind %@", &[&st.ahead, &st.behind, &up]) };
                        let mut d = div().id("upstream-status").flex().items_center().gap(px(6.)).tooltip(help::help(sync_help, p.dark));
                        if st.ahead == 0 && st.behind == 0 {
                            d = d.child(icon("check", 11., p.tertiary));
                        } else {
                            if st.ahead > 0 {
                                d = d.child(text(format!("↑{}", st.ahead), 11., p.secondary));
                            }
                            if st.behind > 0 {
                                d = d.child(text(format!("↓{}", st.behind), 11., p.secondary));
                            }
                        }
                        d.child(text(up.clone(), 11., p.secondary)).into_any_element()
                    }
                    None if st.branch.is_some() => text(tr("No upstream"), 11., p.tertiary).into_any_element(),
                    None => div().into_any_element(),
                }
            })
            .children(self.account_pickers(p, cx))
            // StatusBar.commitCount.
            .child(text(
                match (self.repo.commits.len(), self.repo.has_more) {
                    (n, true) => trf("%@+ commits", &[&git_cowork_core::i18n::number(n)]),
                    (1, false) => tr("1 commit").to_string(),
                    (n, false) => trf("%@ commits", &[&git_cowork_core::i18n::number(n)]),
                },
                11.,
                p.tertiary,
            ))
            .child(
                div()
                    .id("repo-path")
                    .min_w_0()
                    .tooltip(help::help(self.repo.path.display().to_string(), p.dark))
                    .child(text(self.repo.path.display().to_string(), 11., p.secondary).max_w(px(360.)).text_ellipsis_start().whitespace_nowrap().overflow_hidden()),
            )
            // This app's own: which build runs here.
            .child(
                div()
                    .id("app-version")
                    .flex_none()
                    .tooltip(help::help(format!("git-cowork {}", env!("CARGO_PKG_VERSION")), p.dark))
                    .child(text(concat!("v", env!("CARGO_PKG_VERSION")), 11., p.tertiary)),
            )
            .child(
                div()
                    .id("toggle-log")
                    .tooltip(help::help(git_cowork_core::shortcuts::labels(if git_cowork_core::settings::current().log_visible { tr("Hide command log (Ctrl+J)") } else { tr("Show command log (Ctrl+J)") }), p.dark))
                    .cursor_pointer()
                    .child(icon("scroll-text", 12., if git_cowork_core::settings::current().log_visible { p.accent } else { p.secondary }))
                    .on_click(cx.listener(|_, _, _, cx| change_panels(|s| s.log_visible = !s.log_visible, cx))),
            )
    }
}

/// One badge, as in BadgePainter.draw: a local branch is filled with the lane
/// color (a little darker), a remote-only branch or a tag gets the lane color
/// at half strength with a lane border. The checked-out branch has a light
/// ring outside.
/// Room the badge takes besides its name: padding, icons and their gaps.
fn badge_chrome(b: &Badge) -> f32 {
    let icons = [b.tag, b.head, b.worktree, b.local, b.remote].iter().filter(|x| **x).count() as f32;
    12. + icons * 14. + if b.head { 3. } else { 0. }
}

/// Width of the badge's name in Inter 11, as badge_view draws it.
fn badge_name_width(b: &Badge, cx: &App) -> f32 {
    let ts = cx.text_system();
    let weight = if b.head { FontWeight::BOLD } else { FontWeight::SEMIBOLD };
    let id = ts.resolve_font(&Font { weight, ..font(theme::FONT) });
    b.name.chars().map(|c| ts.advance(id, px(11.), c).map(|s| f32::from(s.width)).unwrap_or(6.)).sum()
}

/// The badge's name doesn't fit the Branch / Tag column whole
/// (BadgeRowFit.hidesSomething for a lone badge). `room`: badge_room.
fn badge_name_cut(b: &Badge, room: f32, cx: &App) -> bool {
    badge_name_width(b, cx) > room - badge_chrome(b)
}

/// How wide the row's own badge and "+N" are drawn, so the expanded list
/// covers them (BadgeListLayout's `covering`).
fn badge_row_extent(badges: &[Badge], room: f32, cx: &App) -> f32 {
    let Some(first) = badges.first() else { return 0. };
    let more = badges.len() - 1;
    let chip = if more > 0 { 4. + 10. + 6.5 * more.to_string().len() as f32 } else { 0. };
    (badge_chrome(first) + badge_name_width(first, cx) + chip).min(room)
}

fn badge_view(b: &Badge, lane_c: Rgba, p: &Palette) -> AnyElement {
    let strong = b.local;
    let fill_c = if strong { theme::badge_fill(lane_c) } else { alpha(lane_c, 0.5) };
    let fg = if strong { theme::readable_text(fill_c) } else { p.text };
    let trailing = alpha(fg, 0.9);
    let inner = div()
        .flex()
        .flex_shrink(1.)
        .min_w_0()
        .items_center()
        .gap(px(4.))
        .h(px(m::CHIP))
        .px(px(6.))
        .rounded(px(4.))
        .bg(fill_c)
        .when(!strong, |d| d.border_1().border_color(lane_c))
        .when(b.tag, |d| d.child(icon("tag", 10., fg)))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(11.))
                .font_weight(if b.head { FontWeight::BOLD } else { FontWeight::SEMIBOLD })
                .text_color(fg)
                .child(b.name.clone()),
        )
        .when(b.head, |d| d.child(icon("check", 10., trailing)))
        // GraphBadge.trailingIcons: the sidebar's Worktrees icon.
        .when(b.worktree, |d| d.child(icon("layers", 10., trailing)))
        .when(b.local, |d| d.child(icon("laptop", 10., trailing)))
        .when(b.remote, |d| d.child(icon("cloud", 10., trailing)));
    if b.head {
        div()
            .flex()
            .flex_shrink(1.)
            .min_w_0()
            .m(px(-1.5))
            .border(px(1.5))
            .border_color(alpha(p.text, 0.85))
            .rounded(px(5.5))
            .child(inner)
            .into_any_element()
    } else {
        inner.into_any_element()
    }
}

#[cfg(test)]
mod toolbar_fit_tests {
    use super::ToolbarFit;

    #[test]
    fn hides_trailing_actions_that_dont_fit() {
        let fit = ToolbarFit { widths: [40.; 9], hidden: 0, lead: 0. };
        // All nine: 9 × 40 + 8 gaps of 4.
        assert_eq!(fit.hidden_for(392.), 0);
        // One short: eight (348) and the » button with its gap (28).
        assert_eq!(fit.hidden_for(391.), 1);
        assert_eq!(fit.hidden_for(375.), 2);
        // Room for two and the » button: 40 + 4 + 40 + 4 + 24.
        assert_eq!(fit.hidden_for(112.), 7);
        assert_eq!(fit.hidden_for(24.), 9);
        assert_eq!(fit.hidden_for(10.), 9);
    }
}

#[cfg(test)]
mod layout_tests {
    use super::fitted;

    #[test]
    fn hidden_panels_take_no_room_and_the_others_keep_their_minimum() {
        assert_eq!(fitted(1600., 300., 440., true, true), (300., 440.));
        assert_eq!(fitted(1600., 300., 440., true, false), (300., 0.));
        assert_eq!(fitted(1600., 300., 440., false, true), (0., 440.));
        assert_eq!(fitted(1600., 300., 440., false, false), (0., 0.));
        // Too narrow: what shows shrinks, never below its minimum.
        let (s, i) = fitted(900., 300., 440., true, false);
        assert_eq!((s, i), (300., 0.));
        assert_eq!(fitted(700., 300., 440., true, false), (220., 0.));
        assert_eq!(fitted(700., 300., 440., false, true), (0., 320.));
    }
}

#[cfg(test)]
mod dimmed_text_tests {
    use super::{dimmed_text, g};
    use crate::theme::Palette;

    #[test]
    fn sets_the_alpha_instead_of_multiplying_it() {
        for p in [Palette::light(), Palette::dark()] {
            let c = dimmed_text(&p);
            assert_eq!(c.a, g::DIMMED);
            assert_eq!((c.r, c.g, c.b), (p.text.r, p.text.g, p.text.b));
        }
    }
}
