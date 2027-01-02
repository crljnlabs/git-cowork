//! The project overview (this app's own): every repository in its
//! workspace, with branch, changes and commits to push or pull. On the
//! start page, and over any tab with ⌘P to get somewhere quickly.

use git_cowork_core::exceptions::{self, Place};
use git_cowork_core::git_config::EMAIL;
use git_cowork_core::i18n::{tr, trf};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use gpui_kit::base::input::{self, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::tab_groups::Color;
use git_cowork_core::workspace::{self as ws, WorktreeInfo};
use git_cowork_core::{dirs, identity, settings};

use super::pickers::{remember_repo, remove_recent, visible_recents};
use super::sheets::{field, push_button};
use super::{icon, text};
use crate::theme::{self, Palette, alpha};

pub enum DashboardEvent {
    Open(PathBuf),
    OpenWorkspace(String),
    /// The sheet for a workspace; None: a new one with these repositories.
    EditWorkspace(Option<String>, Vec<String>),
    WorkspacesChanged,
    Close,
}

/// A workspace, or the recent repositories in none (id "").
#[derive(Debug, Clone, Default)]
struct Group {
    id: String,
    name: String,
    color: Color,
    /// What its repositories commit as.
    email: String,
    root: Option<String>,
    repos: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Group(usize),
    Repo(usize, usize),
}

/// A repository lifted off its row, to drop on another workspace.
#[derive(Clone)]
struct DraggedProject {
    path: String,
    /// The workspace it is in ("": none).
    from: String,
    dark: bool,
    /// Where on the row it was taken: the card hangs at the pointer.
    at: Point<Pixels>,
}

impl Render for DraggedProject {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = if self.dark { Palette::dark() } else { Palette::light() };
        div().pl((self.at.x - px(14.)).max(px(0.))).pt((self.at.y - px(14.)).max(px(0.))).font_family(theme::FONT).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(30.))
                .px(px(10.))
                .rounded(px(6.))
                .bg(p.content)
                .border_1()
                .border_color(p.separator)
                .shadow_lg()
                .child(icon("book", 14., p.secondary))
                .child(text(name_of(&self.path).to_string(), 13., p.text).font_weight(FontWeight::MEDIUM)),
        )
    }
}

actions!(dashboard, [NextGroup, PreviousGroup]);

pub fn bind_dashboard_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("tab", NextGroup, Some("Dashboard > Input")), KeyBinding::new("shift-tab", PreviousGroup, Some("Dashboard > Input"))]);
}

/// The rows to show: closed groups only as their header; with a query, the
/// repositories whose workspace, name or folder has all its words. `only`:
/// the group picked above the list, which needs no header.
fn rows(groups: &[Group], query: &str, closed: &[String], only: Option<&str>) -> Vec<Row> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut out = vec![];
    for (g, group) in groups.iter().enumerate().filter(|(_, group)| only.is_none_or(|id| group.id == id)) {
        let hits: Vec<Row> = group
            .repos
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                let text = format!("{} {}", group.name, dirs::tilde(r)).to_lowercase();
                words.iter().all(|w| text.contains(w))
            })
            .map(|(r, _)| Row::Repo(g, r))
            .collect();
        if only.is_none() && (words.is_empty() || !hits.is_empty()) {
            out.push(Row::Group(g));
        }
        if !words.is_empty() || only.is_some() || !closed.contains(&group.id) {
            out.extend(hits);
        }
    }
    out
}

fn load_groups() -> Vec<Group> {
    let all = ws::sorted(ws::load());
    let known: HashSet<&String> = all.iter().flat_map(|w| &w.repos).collect();
    let loose: Vec<String> = visible_recents()
        .iter()
        .map(|p| ws::real(&p.to_string_lossy()))
        // A worktree belongs where its repository is.
        .filter(|p| !known.contains(p) && !ws::main_worktree_of(p).is_some_and(|m| known.contains(&m)))
        .collect();
    let sets = exceptions::by_workspace(&Place::user());
    let name = if all.is_empty() { tr("Recent") } else { tr("Without Workspace") };
    let mut groups: Vec<Group> = all
        .iter()
        .map(|w| {
            let mut repos = w.repos.clone();
            repos.sort_by(|a, b| ws::cmp_names(name_of(a), name_of(b)));
            Group { id: w.id.clone(), name: w.name.clone(), color: w.color, email: sets.get(&w.id).map(|s| s.text(EMAIL).to_string()).unwrap_or_default(), root: w.scan_root.clone(), repos }
        })
        .collect();
    if !loose.is_empty() {
        groups.push(Group { name: name.into(), repos: loose, ..Default::default() });
    }
    groups
}

fn name_of(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(path)
}

pub struct Dashboard {
    force_dark: Option<bool>,
    /// Over a tab: the search has the focus, Esc closes.
    overlay: bool,
    search: Entity<InputState>,
    /// The group whose tab is picked; None: all.
    only: Option<String>,
    groups: Vec<Group>,
    status: HashMap<String, WorktreeInfo>,
    missing: HashSet<String>,
    selected: usize,
    /// A row's menu and where.
    menu: Option<(Row, Point<Pixels>)>,
    /// Delete Workspace… waiting for its answer: the id and the name.
    ask_delete: Option<(String, String)>,
    note: Option<String>,
    /// While a repository is dragged: its path, and the group it is over.
    drag: Option<(String, usize)>,
    scroll: ScrollHandle,
    _task: Option<Task<()>>,
    _sub: Subscription,
}

impl EventEmitter<DashboardEvent> for Dashboard {}

impl Dashboard {
    pub fn new(overlay: bool, force_dark: Option<bool>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(git_cowork_core::shortcuts::labels(&format!("{} (Ctrl+P)", tr("Search projects")))));
        let sub = cx.subscribe_in(&search, window, |this, _, e: &InputEvent, _, cx| match e {
            InputEvent::PressEnter { .. } => this.open_selected(cx),
            InputEvent::Change => {
                this.selected = this.first_repo(cx);
                this.scroll.scroll_to_item(0);
                cx.notify();
            }
            _ => cx.notify(),
        });
        let mut d = Self {
            force_dark,
            overlay,
            search,
            only: None,
            groups: vec![],
            status: HashMap::new(),
            missing: HashSet::new(),
            selected: 0,
            menu: None,
            ask_delete: None,
            note: None,
            drag: None,
            scroll: ScrollHandle::new(),
            _task: None,
            _sub: sub,
        };
        d.reload(cx);
        d.selected = d.first_repo(cx);
        if overlay {
            d.focus_search(window, cx);
        }
        d
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Reads the workspaces now and their repositories' status in the background.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.groups = load_groups();
        self.only = self.only.take().filter(|id| self.groups.iter().any(|g| g.id == *id));
        self.menu = None;
        let mut paths: Vec<String> = self.groups.iter().flat_map(|g| g.repos.clone()).collect();
        paths.sort();
        paths.dedup();
        self._task = Some(cx.spawn(async move |this, cx| {
            let (missing, status) = cx
                .background_executor()
                .spawn(async move {
                    let (there, missing): (Vec<String>, Vec<String>) = paths.into_iter().partition(|p| ws::exists(p));
                    (missing.into_iter().collect(), ws::each(&there, ws::status_of))
                })
                .await;
            this.update(cx, |this, cx| {
                (this.missing, this.status) = (missing, status);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn rows(&self, cx: &App) -> Vec<Row> {
        rows(&self.groups, &self.search.read(cx).value(), &settings::current().closed_projects, self.only.as_deref())
    }

    fn first_repo(&self, cx: &App) -> usize {
        self.rows(cx).iter().position(|r| matches!(r, Row::Repo(..))).unwrap_or(0)
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.rows(cx).len();
        if n > 0 {
            self.selected = (self.selected.min(n - 1) as isize + by).rem_euclid(n as isize) as usize;
            self.scroll.scroll_to_item(self.selected);
            cx.notify();
        }
    }

    fn show_only(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.only = id;
        self.selected = self.first_repo(cx);
        self.scroll.scroll_to_item(0);
        cx.notify();
    }

    /// Tab: the next group above the list, after the last all of them again.
    fn step_group(&mut self, by: isize, cx: &mut Context<Self>) {
        let now = self.only.as_ref().and_then(|id| self.groups.iter().position(|g| g.id == *id)).map_or(0, |i| i as isize + 1);
        let next = (now + by).rem_euclid(self.groups.len() as isize + 1);
        let id = (next > 0).then(|| self.groups[next as usize - 1].id.clone());
        self.show_only(id, cx);
    }

    /// The groups as tabs in their colors, like Chrome's tab groups.
    fn group_tabs(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let all = (None, tr("All").to_string(), None, self.groups.iter().map(|g| g.repos.len()).sum::<usize>());
        let each = self.groups.iter().map(|g| (Some(g.id.clone()), g.name.clone(), (!g.id.is_empty()).then_some(g.color), g.repos.len()));
        let picked = self.groups.iter().position(|g| self.only.as_ref() == Some(&g.id));
        let tabs = div().flex().flex_1().min_w_0().flex_wrap().gap(px(6.)).children(std::iter::once(all).chain(each).enumerate().map(|(i, (id, name, color, count))| {
            let on = self.only == id;
            let fill = color.map(theme::tab_group);
            let ink = match color {
                Some(c) if on => theme::tab_group_text(c),
                None if on => p.content,
                _ => p.text,
            };
            let tab = div()
                .id(("project-tab", i))
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(26.))
                .px(px(10.))
                .max_w(px(220.))
                .rounded(px(7.))
                .cursor_pointer()
                .bg(match fill {
                    Some(c) if on => c,
                    Some(c) => alpha(c, 0.16),
                    None if on => p.text,
                    None => p.hover,
                })
                .when(!on, |d| d.hover(|s| s.opacity(0.75)))
                .when(!on, |d| d.children(fill.map(|c| div().flex_none().size(px(8.)).rounded(px(3.)).bg(c))))
                .child(text(name, 12., ink).font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM }).min_w_0().truncate())
                .child(text(count.to_string(), 11., if on { ink } else { p.secondary }).flex_none())
                .on_click(cx.listener(move |this, _, _, cx| this.show_only(id.clone(), cx)))
                // The first tab is all of them, the last may be those in none.
                .when(color.is_some(), |d| {
                    d.on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        this.menu = Some((Row::Group(i - 1), ev.position));
                        cx.notify();
                    }))
                });
            if i == 0 { tab } else { self.takes_projects(tab, i - 1, p, cx) }
        }));
        // The picked one has no header below: its email and menu are here.
        div().flex().items_center().gap(px(8.)).pr(px(8.)).child(tabs).children(picked.filter(|g| !self.groups[*g].id.is_empty()).map(|g| {
            div().flex().flex_none().items_center().gap(px(8.)).max_w(relative(0.4)).child(text(self.groups[g].email.clone(), 11., p.secondary).min_w_0().truncate()).child(self.group_menu_button(g, p, cx))
        }))
    }

    /// "…": the workspace's menu.
    fn group_menu_button(&self, g: usize, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(("project-group-menu", g))
            .flex_none()
            .size(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .hover(|s| s.bg(p.hover))
            .tooltip(super::help::help(tr("Workspace actions").to_string(), p.dark))
            .child(icon("ellipsis", 14., p.secondary))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.menu = Some((Row::Group(g), ev.position()));
                cx.notify();
            }))
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        match self.rows(cx).get(self.selected) {
            Some(Row::Group(g)) => self.toggle(*g, cx),
            Some(Row::Repo(g, r)) => self.open(self.groups[*g].repos[*r].clone(), cx),
            _ => {}
        }
    }

    fn open(&mut self, path: String, cx: &mut Context<Self>) {
        if self.missing.contains(&path) {
            self.note = Some(trf("%@ is gone", &[&dirs::tilde(&path)]));
            cx.notify();
        } else {
            cx.emit(DashboardEvent::Open(PathBuf::from(path)));
        }
    }

    fn toggle(&mut self, g: usize, cx: &mut Context<Self>) {
        let id = self.groups[g].id.clone();
        let saved = settings::update(|s| match s.closed_projects.iter().position(|c| *c == id) {
            Some(i) => drop(s.closed_projects.remove(i)),
            None => s.closed_projects.push(id),
        });
        if let Err(e) = saved {
            eprintln!("could not save settings: {e}");
        }
        cx.notify();
    }

    /// Esc: one thing at a time. False when there was nothing left to close here.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.menu.take().is_some() || self.ask_delete.take().is_some() {
        } else if self.overlay {
            cx.emit(DashboardEvent::Close);
        } else if !self.search.read(cx).value().is_empty() {
            self.search.update(cx, |s, cx| s.set_value("", window, cx));
        } else {
            return false;
        }
        cx.notify();
        true
    }

    /// Changes the saved workspaces and shows them everywhere.
    fn change<T>(&mut self, f: impl FnOnce(&mut Vec<ws::Workspace>) -> T, cx: &mut Context<Self>) -> Option<T> {
        match super::workspace::save_workspaces(f, cx) {
            Ok((v, follow)) => {
                self.reload(cx);
                cx.emit(DashboardEvent::WorkspacesChanged);
                self.show_note(follow, cx);
                Some(v)
            }
            Err(e) => {
                self.note = Some(trf("Couldn't save the workspace: %@", &[&e]));
                cx.notify();
                None
            }
        }
    }

    fn add_to(&mut self, id: String, path: String, cx: &mut Context<Self>) {
        // A linked worktree comes with its repository.
        let repo = ws::main_worktree_of(&path).unwrap_or(path);
        let added = self.change(
            |all| {
                let w = all.iter_mut().find(|w| w.id == id)?;
                w.add(std::slice::from_ref(&repo));
                Some(w.clone())
            },
            cx,
        );
        let Some(Some(w)) = added else { return };
        let own = cx.background_executor().spawn(async move { kept_note(&identity::keep_their_own(&Place::user(), &w.id, &[repo])) });
        self.show_note(own, cx);
    }

    /// Says what the task found to say, if anything.
    fn show_note(&mut self, note: Task<Option<String>>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let text = note.await?;
            this.update(cx, |this, cx| {
                this.note = Some(text);
                cx.notify();
            })
            .ok()
        })
        .detach();
    }

    /// Dropped on a group: into that workspace and out of the one it was
    /// in; on those without one, only out of it.
    fn move_to(&mut self, g: usize, d: &DraggedProject, cx: &mut Context<Self>) {
        self.drag = None;
        cx.notify();
        let Some(to) = self.groups.get(g).map(|g| g.id.clone()).filter(|to| *to != d.from) else { return };
        let (from, path) = (d.from.clone(), d.path.clone());
        if from.is_empty() {
            return self.add_to(to, path, cx);
        }
        let (id, moved) = (to.clone(), path.clone());
        if to.is_empty() {
            // Or it would be nowhere on this page.
            remember_repo(Path::new(&path));
        }
        self.change(
            |all| {
                for w in all.iter_mut() {
                    if w.id == from {
                        w.remove(&path);
                    } else if w.id == to {
                        w.add(std::slice::from_ref(&path));
                    }
                }
            },
            cx,
        );
        let own = cx.background_executor().spawn(async move { kept_note(&identity::keep_their_own(&Place::user(), &id, &[moved])) });
        self.show_note(own, cx);
    }

    /// Takes a repository dragged onto this element into group `g`, and
    /// marks the group while it is over it.
    fn takes_projects(&self, el: Stateful<Div>, g: usize, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let over = cx.has_active_drag() && self.drag.as_ref().is_some_and(|(_, over)| *over == g);
        let tint = if self.groups[g].id.is_empty() { p.hover } else { alpha(theme::tab_group(self.groups[g].color), 0.22) };
        el.when(over, |d| d.bg(tint))
            .on_drag_move::<DraggedProject>(cx.listener(move |this, e: &DragMoveEvent<DraggedProject>, _, cx| {
                let now = (e.drag(cx).path.clone(), g);
                if e.bounds.contains(&e.event.position) && this.drag.as_ref() != Some(&now) {
                    this.drag = Some(now);
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(move |this, d: &DraggedProject, _, cx| this.move_to(g, d, cx)))
    }

    fn menu_card(&self, row: Row, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut n = 0usize;
        let mut item = |title: String, f: Box<dyn Fn(&mut Self, &mut Context<Self>)>, cx: &mut Context<Self>| {
            n += 1;
            let accent = p.accent;
            div()
                .id(("project-menu", n))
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
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    f(this, cx);
                    cx.notify();
                }))
        };
        let line = || div().h(px(1.)).mx(px(9.)).my(px(5.)).bg(p.separator);
        let reveal = |path: String| move |_: &mut Self, _: &mut Context<Self>| drop(crate::external::open(&path));
        let mut card = div().flex().flex_col().min_w(px(180.)).p(px(5.)).rounded(px(10.)).bg(p.menu).border_1().border_color(p.separator).shadow_lg().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        match row {
            Row::Group(g) => {
                let g = self.groups[g].clone();
                let (a, b, c) = (g.id.clone(), g.id.clone(), g.id.clone());
                card = card
                    .child(item(tr("Open Workspace").into(), Box::new(move |_, cx| cx.emit(DashboardEvent::OpenWorkspace(a.clone()))), cx))
                    .child(item(tr("Edit Workspace…").into(), Box::new(move |_, cx| cx.emit(DashboardEvent::EditWorkspace(Some(b.clone()), vec![]))), cx));
                if let Some(root) = g.root {
                    card = card.child(item(tr("Show in Files").into(), Box::new(reveal(root)), cx));
                }
                card = card.child(line()).child(item(tr("Delete Workspace…").into(), Box::new(move |this, _| this.ask_delete = Some((c.clone(), g.name.clone()))), cx));
            }
            Row::Repo(g, r) => {
                let (id, path) = (self.groups[g].id.clone(), self.groups[g].repos[r].clone());
                let (a, b) = (path.clone(), path.clone());
                card = card.child(item(tr("Open").into(), Box::new(move |this, cx| this.open(a.clone(), cx)), cx)).child(item(tr("Show in Files").into(), Box::new(reveal(b)), cx)).child(line());
                for other in self.groups.iter().filter(|o| !o.id.is_empty() && !o.repos.contains(&path)) {
                    let (to, path) = (other.id.clone(), path.clone());
                    card = card.child(item(trf("Add to %@", &[&other.name]), Box::new(move |this, cx| this.add_to(to.clone(), path.clone(), cx)), cx));
                }
                let c = path.clone();
                card = card.child(item(tr("Add to New Workspace…").into(), Box::new(move |_, cx| cx.emit(DashboardEvent::EditWorkspace(None, vec![c.clone()]))), cx)).child(line());
                card = card.child(if id.is_empty() {
                    item(
                        tr("Remove from Recents").into(),
                        Box::new(move |this, cx| {
                            // The list may have it under another spelling (a symlink).
                            visible_recents().iter().filter(|p| ws::real(&p.to_string_lossy()) == path).for_each(|p| remove_recent(p));
                            this.reload(cx);
                        }),
                        cx,
                    )
                } else {
                    item(
                        tr("Remove from Workspace").into(),
                        Box::new(move |this, cx| {
                            this.change(|all| all.iter_mut().filter(|w| w.id == id).for_each(|w| w.remove(&path)), cx);
                        }),
                        cx,
                    )
                });
            }
        }
        card
    }

    /// WorkspaceActions.confirmDelete, asked here.
    fn delete_card(&self, id: &str, name: &str, p: &Palette, cx: &mut Context<Self>) -> Div {
        div()
            .w(px(320.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(18.))
            .rounded(px(12.))
            .bg(p.content)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(text(trf("Delete the workspace %@?", &[&name]), 13., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(text(super::workspace::deletes_what(id), 11., p.secondary).line_height(px(15.)))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .pt(px(8.))
                    .child(super::changes::neutral_button("delete-workspace-cancel", tr("Cancel"), p).on_click(cx.listener(|this, _, _, cx| {
                        this.ask_delete = None;
                        cx.notify();
                    })))
                    .child(super::changes::primary_button("delete-workspace-ok", tr("Delete Workspace"), None, p.deleted, p).on_click(cx.listener(|this, _, _, cx| {
                        if let Some((id, _)) = this.ask_delete.take() {
                            this.change(|all| all.retain(|w| w.id != id), cx);
                        }
                    }))),
            )
    }

    /// The menu or the question over the whole window; a click beside it closes it.
    fn cover(&self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let size = window.viewport_size();
        let base = div()
            .id("projects-cover")
            .occlude()
            .w(size.width)
            .h(size.height)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                (this.menu, this.ask_delete) = (None, None);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }));
        let base = if let Some((row, at)) = self.menu {
            base.child(anchored().position(at).snap_to_window_with_margin(px(8.)).child(self.menu_card(row, p, cx)))
        } else {
            let (id, name) = self.ask_delete.clone()?;
            base.flex().items_center().justify_center().bg(alpha(theme::rgb(0., 0., 0.), 0.25)).child(self.delete_card(&id, &name, p, cx))
        };
        Some(deferred(anchored().position(point(px(0.), px(0.))).child(base)).with_priority(3).into_any_element())
    }

    fn header(&self, ix: usize, g: usize, open: bool, selected: bool, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let group = &self.groups[g];
        let is_workspace = !group.id.is_empty();
        let header = div()
            .id(("project-group", ix))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(30.))
            .px(px(8.))
            .when(ix > 0, |d| d.mt(px(8.)))
            .rounded(px(6.))
            .cursor_pointer()
            .when(selected, |d| d.bg(p.selection))
            .when(!selected, |d| d.hover(|s| s.bg(p.hover)))
            .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., p.secondary))
            .when(is_workspace, |d| d.child(div().flex_none().size(px(9.)).rounded(px(3.)).bg(theme::tab_group(group.color))))
            .child(text(group.name.clone(), 13., p.text).font_weight(FontWeight::SEMIBOLD).min_w_0().truncate())
            .child(text(group.repos.len().to_string(), 11., p.secondary).flex_none())
            .child(div().flex_1())
            .child(text(group.email.clone(), 11., p.secondary).min_w_0().truncate())
            .when(is_workspace, |d| {
                d.child(self.group_menu_button(g, p, cx))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.menu = Some((Row::Group(g), ev.position));
                    cx.notify();
                }))
            })
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(g, cx)));
        self.takes_projects(header, g, p, cx)
    }

    fn repo(&self, ix: usize, g: usize, r: usize, selected: bool, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let path = self.groups[g].repos[r].clone();
        let gone = self.missing.contains(&path);
        let info = self.status.get(&path);
        let folder = Path::new(&path).parent().map(|d| dirs::tilde(&d.to_string_lossy())).unwrap_or_default();
        let open = path.clone();
        let lifted = cx.has_active_drag() && self.drag.as_ref().is_some_and(|(d, _)| *d == path);
        let drag = DraggedProject { path: path.clone(), from: self.groups[g].id.clone(), dark: p.dark, at: Point::default() };
        let row = div()
            .id(("project", ix))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(30.))
            .pl(px(if self.only.is_some() { 8. } else { 27. }))
            .pr(px(8.))
            .rounded(px(6.))
            .cursor_pointer()
            .when(selected, |d| d.bg(p.selection))
            .when(!selected, |d| d.hover(|s| s.bg(p.hover)))
            .tooltip(super::help::help(if gone { trf("%@ is gone", &[&dirs::tilde(&path)]) } else { dirs::tilde(&path) }, p.dark))
            .child(icon(if gone { "triangle-alert" } else { "book" }, 14., p.secondary))
            .child(text(name_of(&path).to_string(), 13., if gone { p.tertiary } else { p.text }).font_weight(FontWeight::MEDIUM).flex_shrink_0().max_w(relative(0.4)).truncate())
            .child(text(folder, 11., p.secondary).flex_1().min_w_0().truncate())
            .children(info.and_then(|i| {
                let op = i.in_progress.as_ref()?;
                let title = tr(op.operation.title());
                let short = op.step.map(|(now, all)| format!("{title} {now}/{all}")).unwrap_or_else(|| title.to_string());
                Some(super::in_progress_chip(SharedString::from(format!("project-op-{ix}")), short, trf("%@ in progress", &[&title]), i.conflicts, p))
            }))
            .children(info.filter(|i| i.conflicts > 0 && i.in_progress.is_none()).map(|i| super::in_progress_chip(SharedString::from(format!("project-conflict-{ix}")), tr("Conflict").into(), if i.conflicts == 1 { tr("1 file with a conflict").into() } else { trf("%lld files with conflicts", &[&i.conflicts]) }, i.conflicts, p)))
            .children(info.and_then(|i| super::workspace::branch_badge(ix, i, false, p)).map(|b| b.max_w(px(180.))))
            .children(info.map(|i| super::workspace::badges(ix, i, None, p)))
            .when(lifted, |d| d.opacity(0.4))
            .on_click(cx.listener(move |this, _, _, cx| this.open(open.clone(), cx)))
            .on_drag(drag, |d: &DraggedProject, at, _, cx| cx.new(|_| DraggedProject { at, ..d.clone() }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.menu = Some((Row::Repo(g, r), ev.position));
                cx.notify();
            }));
        self.takes_projects(row, g, p, cx)
    }
}

/// What to say when added repositories kept their own identity.
pub fn kept_note(own: &[String]) -> Option<String> {
    (!own.is_empty()).then(|| trf("These repositories have a name, email or account of their own, which still applies there: %@. To replace it, open Edit Workspace… and click Save.", &[&own.iter().map(|r| name_of(r)).collect::<Vec<_>>().join(", ")]))
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = super::palette_for(self.force_dark, window);
        theme::match_text_fields(&p, cx);
        super::help::menu_shown(window, cx.entity_id(), self.menu.is_some());
        let rows = self.rows(cx);
        self.selected = self.selected.min(rows.len().saturating_sub(1));
        // The mark says where Enter goes: only while typing here.
        let searching = self.search.focus_handle(cx).is_focused(window);
        let query = !self.search.read(cx).value().trim().is_empty();
        let closed = settings::current().closed_projects;
        let mut list = div().id("projects").flex().flex_col();
        if self.overlay {
            list = list.min_h_0().max_h(window.viewport_size().height * 0.6).overflow_y_scroll().track_scroll(&self.scroll);
        }
        if rows.is_empty() {
            let empty = if query || self.only.is_some() { tr("No projects found") } else { tr("Repositories you open show up here") };
            list = list.child(div().px(px(8.)).py(px(12.)).child(text(empty, 13., p.secondary)));
        }
        for (ix, row) in rows.into_iter().enumerate() {
            let selected = searching && ix == self.selected;
            list = list.child(match row {
                Row::Group(g) => self.header(ix, g, query || !closed.contains(&self.groups[g].id), selected, &p, cx),
                Row::Repo(g, r) => self.repo(ix, g, r, selected, &p, cx),
            });
        }
        let cover = self.cover(&p, window, cx);
        div()
            .key_context("Dashboard")
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_color(p.text)
            .font_family(theme::FONT)
            // Before the text field takes them (it has one line: nowhere to go).
            .capture_action(cx.listener(|this, _: &input::MoveUp, _, cx| {
                cx.stop_propagation();
                this.step(-1, cx)
            }))
            .capture_action(cx.listener(|this, _: &input::MoveDown, _, cx| {
                cx.stop_propagation();
                this.step(1, cx)
            }))
            .on_action(cx.listener(|this, _: &NextGroup, _, cx| this.step_group(1, cx)))
            .on_action(cx.listener(|this, _: &PreviousGroup, _, cx| this.step_group(-1, cx)))
            .capture_action(cx.listener(|this, _: &input::Escape, window, cx| {
                if this.escape(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(field(&self.search, &p).h(px(28.))))
                    .child(push_button("project-new-workspace", tr("New Workspace…"), false, true, &p).h(px(28.)).on_click(cx.listener(|_, _, _, cx| cx.emit(DashboardEvent::EditWorkspace(None, vec![]))))),
            )
            .when(self.groups.len() > 1, |d| d.child(self.group_tabs(&p, cx)))
            .children(self.note.clone().map(|n| div().px(px(8.)).child(text(n, 11., p.readable_tint(p.modified)).line_height(px(14.)))))
            .child(list)
            .children(cover)
    }
}

#[cfg(test)]
mod tests {
    use super::{Group, Row, rows};

    fn groups() -> Vec<Group> {
        let group = |id: &str, name: &str, repos: &[&str]| Group { id: id.into(), name: name.into(), repos: repos.iter().map(|r| r.to_string()).collect(), ..Default::default() };
        vec![group("1", "Firma", &["/w/shop", "/w/api"]), group("2", "Privat", &["/p/blog"]), group("", "Ohne", &[])]
    }

    #[test]
    fn closed_groups_show_only_their_header() {
        use Row::*;
        assert_eq!(rows(&groups(), " ", &[], None), [Group(0), Repo(0, 0), Repo(0, 1), Group(1), Repo(1, 0), Group(2)]);
        assert_eq!(rows(&groups(), "", &["1".into()], None), [Group(0), Group(1), Repo(1, 0), Group(2)]);
    }

    #[test]
    fn a_search_looks_into_closed_groups_too() {
        use Row::*;
        assert_eq!(rows(&groups(), "API", &["1".into()], None), [Group(0), Repo(0, 1)]);
        assert_eq!(rows(&groups(), "firma shop", &[], None), [Group(0), Repo(0, 0)]);
        assert_eq!(rows(&groups(), "privat", &[], None), [Group(1), Repo(1, 0)]);
        assert!(rows(&groups(), "privat shop", &[], None).is_empty());
    }

    #[test]
    fn one_group_alone_is_open_without_a_header() {
        use Row::*;
        assert_eq!(rows(&groups(), "", &["1".into()], Some("1")), [Repo(0, 0), Repo(0, 1)]);
        assert!(rows(&groups(), "blog", &[], Some("1")).is_empty());
    }
}
