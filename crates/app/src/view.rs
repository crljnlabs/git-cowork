//! The history window: toolbar, tab row, sidebar, commit table with graph,
//! commit inspector and status bar. Layout and sizes follow the Mac app.

use std::collections::HashSet;
use std::ops::Range;

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::status::{ChangeCounts, FileStatus};
use git_cowork_core::git::{self, Badge, Details, Repo, SidebarRow};
use git_cowork_core::graph::{Anchor, GraphLine, Span};
use crate::theme::{self, Palette, alpha, blend, graph as g, metrics as m};

pub struct HistoryView {
    repo: Repo,
    selected: Option<usize>,
    details: Option<Details>,
    details_task: Option<Task<()>>,
    hovered: Option<usize>,
    collapsed: HashSet<&'static str>,
    scroll: UniformListScrollHandle,
    force_dark: Option<bool>,
    graph_width: f32,
    focus: FocusHandle,
}

actions!(history, [SelectPrev, SelectNext, ToggleAppearance]);

impl HistoryView {
    pub fn new(repo: Repo, force_dark: Option<bool>, select: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lanes = repo.graph.max_lanes.max(1);
        let graph_width = (g::INSET + lanes as f32 * g::LANE + g::INSET).clamp(g::MIN_WIDTH, g::MAX_WIDTH);
        let head = select.filter(|&i| i < repo.commits.len()).or_else(|| repo.commits.iter().position(|c| c.id == repo.head_id));
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let scroll = UniformListScrollHandle::new();
        if let Some(h) = head {
            scroll.scroll_to_item(h, ScrollStrategy::Center);
        }
        let mut view = HistoryView {
            repo,
            selected: None,
            details: None,
            details_task: None,
            hovered: None,
            collapsed: HashSet::from(["stashes", "tags"]),
            scroll,
            force_dark,
            graph_width,
            focus,
        };
        if let Some(h) = head {
            view.select(h, cx);
        }
        view
    }

    fn palette(&self, window: &Window) -> Palette {
        let dark = self.force_dark.unwrap_or(matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        if dark { Palette::dark() } else { Palette::light() }
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.selected == Some(ix) {
            return;
        }
        self.selected = Some(ix);
        self.details = None;
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        // git show runs in the background; arrow keys never wait for it.
        let path = self.repo.path.clone();
        let id = self.repo.commits[ix].id.clone();
        let parent = self.repo.commits[ix].parents.first().cloned();
        self.details_task = Some(cx.spawn(async move |this, cx| {
            let d = cx.background_executor().spawn(async move { git::details(&path, &id, parent.as_deref()) }).await;
            this.update(cx, |this, cx| {
                if this.selected == Some(ix) {
                    this.details = Some(d);
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn select_prev(&mut self, _: &SelectPrev, _: &mut Window, cx: &mut Context<Self>) {
        let ix = self.selected.map_or(0, |i| i.saturating_sub(1));
        self.select(ix, cx);
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.repo.commits.len().saturating_sub(1);
        let ix = self.selected.map_or(0, |i| (i + 1).min(last));
        self.select(ix, cx);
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
        KeyBinding::new("ctrl-shift-d", ToggleAppearance, Some("History")),
    ]);
}

// ---------------------------------------------------------------- helpers

fn icon(name: &str, size: f32, color: Rgba) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).flex_none().size(px(size)).text_color(color)
}

fn hairline_v(p: &Palette) -> Div {
    div().w(px(1.)).h_full().flex_none().bg(p.separator)
}

fn text(s: impl Into<SharedString>, size: f32, color: Rgba) -> Div {
    div().text_size(px(size)).text_color(color).child(s.into())
}

// ---------------------------------------------------------------- render

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(window);
        div()
            .id("history-root")
            .key_context("History")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::toggle_appearance))
            .size_full()
            .flex()
            .flex_col()
            .font_family(theme::FONT)
            .text_size(px(13.))
            .text_color(p.text)
            .bg(p.content)
            .child(self.toolbar(&p))
            .child(self.tabbar(&p))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.sidebar(&p, cx))
                    .child(hairline_v(&p))
                    .child(self.table(&p, cx))
                    .child(hairline_v(&p))
                    .child(self.inspector(&p)),
            )
            .child(self.statusbar(&p))
    }
}

impl HistoryView {
    // ------------------------------------------------------------ toolbar

    fn toolbar(&self, p: &Palette) -> impl IntoElement {
        let picker = |label: &'static str, value: String| {
            div()
                .flex()
                .flex_col()
                .justify_center()
                .px(px(6.))
                .py(px(2.))
                .rounded(px(6.))
                .hover(|s| s.bg(p.hover))
                .child(text(label, 11., p.secondary).line_height(px(13.)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(text(value, 15., p.text).font_weight(FontWeight::SEMIBOLD).line_height(px(19.)))
                        .child(icon("chevron-down", 11., p.secondary)),
                )
        };
        let segment = |name: &'static str, ic: &'static str, on: bool| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .h(px(26.))
                .px(px(9.))
                .rounded(px(6.))
                .when(on, |d| d.bg(p.selection))
                .when(!on, |d| d.hover(|s| s.bg(p.hover)))
                .child(icon(ic, 13., if on { p.accent } else { p.secondary }))
                .child(
                    text(name, 13., if on { p.readable_tint(p.accent) } else { p.text })
                        .font_weight(FontWeight::MEDIUM),
                )
        };
        let tool = |label: &'static str, ic: &'static str, menu: bool, enabled: bool| {
            let c = if enabled { p.text } else { p.tertiary };
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(3.))
                .min_w(px(52.))
                .h(px(44.))
                .px(px(6.))
                .rounded(px(6.))
                .when(enabled, |d| d.hover(|s| s.bg(p.hover)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(icon(ic, 18., c))
                        .when(menu, |d| d.child(icon("chevron-down", 9., p.secondary))),
                )
                .child(text(label, 11., if enabled { p.secondary } else { p.tertiary }))
        };

        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(m::TOOLBAR))
            .px(px(10.))
            .gap(px(6.))
            .bg(p.toolbar)
            .border_b_1()
            .border_color(p.separator)
            .child(div().p(px(5.)).rounded(px(6.)).hover(|s| s.bg(p.hover)).child(icon("panel-left", 17., p.secondary)))
            .child(picker("repository", self.repo.name.clone()))
            .child(icon("chevron-right", 12., p.tertiary))
            .child(picker("branch", self.repo.head_branch.clone()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .ml(px(8.))
                    .p(px(2.))
                    .rounded(px(8.))
                    .bg(p.control)
                    .child(segment("History", "git-fork", true))
                    .child(segment("Board", "kanban", false))
                    .child(segment("Reviews", "message-square-text", false)),
            )
            .child(div().flex_1())
            .child(tool("Pull", "arrow-down-to-line", true, true))
            .child(tool("Push", "arrow-up-from-line", true, true))
            .child(tool("Branch", "git-branch", false, true))
            .child(tool("Worktree", "folder-git", false, true))
            .child(tool("Stash", "archive", false, true))
            .child(tool("Pop", "archive-restore", false, self.repo.stashes > 0))
            .child(div().w(px(1.)).h(px(28.)).mx(px(6.)).bg(p.separator))
            .child(tool("Terminal", "square-terminal", false, true))
            .child(tool("Editor", "code-xml", false, true))
            .child(div().flex_1())
            .child(div().p(px(6.)).rounded(px(6.)).hover(|s| s.bg(p.hover)).child(icon("bell", 17., p.secondary)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .w(px(240.))
                    .h(px(28.))
                    .px(px(8.))
                    .ml(px(6.))
                    .rounded(px(7.))
                    .bg(p.control)
                    .child(icon("search", 14., p.secondary))
                    .child(text("Filter commits", 13., p.tertiary)),
            )
    }

    fn tabbar(&self, p: &Palette) -> impl IntoElement {
        div()
            .flex()
            .flex_none()
            .h(px(m::TABBAR))
            .bg(p.tabbar)
            .border_b_1()
            .border_color(p.separator)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(text(self.repo.name.clone(), 12., p.secondary)),
            )
            .child(hairline_v(p))
            .child(div().w(px(34.)).flex().items_center().justify_center().child(icon("plus", 14., p.secondary)))
    }

    // ------------------------------------------------------------ sidebar

    fn sidebar(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.repo.sidebar(&self.collapsed);
        let filter = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(m::PANEL_HEADER))
            .px(px(10.))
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
                    .child(icon("list-filter", 13., p.secondary))
                    .child(text("Filter (Ctrl+Alt+F)", 13., p.secondary).flex_1())
                    .child(text(format!("Viewing {}", self.repo.commits.len()), 11., p.tertiary)),
            );

        let mut list = div().id("sidebar-list").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().pb(px(8.));
        let mut first = true;
        for row in rows {
            let indent = |depth: usize| px(12. + 16. * (depth as f32 + 1.0));
            let el: AnyElement = match row {
                SidebarRow::Section { key, title, icon: ic, count, collapsed } => {
                    let top = !first;
                    first = false;
                    div()
                        .id(SharedString::from(key))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(30.))
                        .px(px(12.))
                        .when(top, |d| d.border_t_1().border_color(p.separator).mt(px(4.)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.collapsed.remove(key) {
                                this.collapsed.insert(key);
                            }
                            cx.notify();
                        }))
                        .child(icon(if collapsed { "chevron-right" } else { "chevron-down" }, 11., p.secondary))
                        .child(icon(ic, 14., p.secondary))
                        .child(text(title, 13., p.text).font_weight(FontWeight::SEMIBOLD).flex_1())
                        .child(text(count.to_string(), 11., p.secondary).font_weight(FontWeight::SEMIBOLD))
                        .into_any_element()
                }
                SidebarRow::Folder { name, depth } => div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(m::ROW))
                    .pl(indent(depth))
                    .pr(px(12.))
                    .child(icon("chevron-down", 10., p.tertiary))
                    .child(icon("folder", 14., p.secondary))
                    .child(text(name, 13., p.secondary))
                    .into_any_element(),
                SidebarRow::Branch { name, depth, current, remote: _, ahead } => div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(m::ROW))
                    .mx(px(6.))
                    .pl(indent(depth) - px(6.) + px(16.))
                    .pr(px(6.))
                    .rounded(px(5.))
                    .when(current, |d| d.bg(p.selection))
                    .when(!current, |d| d.hover(|s| s.bg(p.hover)))
                    .child(icon(if current { "check" } else { "git-branch" }, 13., if current { p.accent } else { p.secondary }))
                    .child(
                        text(name, 13., if current { p.readable_tint(p.accent) } else { p.secondary })
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .when(ahead > 0, |d| d.child(text(format!("↑{ahead}"), 11., p.secondary)))
                    .into_any_element(),
                SidebarRow::Worktree { branch, folder, current, dirty, ahead } => div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(m::ROW))
                    .mx(px(6.))
                    .pl(px(14.))
                    .pr(px(6.))
                    .rounded(px(5.))
                    .when(current, |d| d.bg(p.selection))
                    .child(div().size(px(5.)).rounded_full().when(current, |d| d.bg(p.accent)))
                    .child(icon("git-branch", 13., if current { p.accent } else { p.secondary }))
                    .child(
                        text(branch, 13., if current { p.readable_tint(p.accent) } else { p.secondary })
                            .min_w_0()
                            .truncate(),
                    )
                    .when_some(folder, |d, f| {
                        d.child(icon("folder", 12., p.tertiary)).child(text(f, 12., p.secondary).min_w_0().truncate())
                    })
                    .child(div().flex_1())
                    .when(dirty > 0, |d| {
                        d.child(
                            div()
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
                    .when(ahead > 0, |d| d.child(text(format!("↑{ahead}"), 11., p.secondary)))
                    .into_any_element(),
                SidebarRow::Note(s) => div()
                    .flex()
                    .items_center()
                    .h(px(m::ROW))
                    .pl(px(40.))
                    .child(text(s, 12., p.tertiary))
                    .into_any_element(),
                SidebarRow::Link { title, icon: ic } => div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(m::ROW))
                    .pl(px(28.))
                    .child(icon(ic, 13., p.secondary))
                    .child(text(title, 13., p.secondary))
                    .into_any_element(),
            };
            list = list.child(el);
        }

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(m::SIDEBAR))
            .h_full()
            .bg(p.sidebar)
            .child(filter)
            .child(list)
    }

    // ------------------------------------------------------------ table

    fn table(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let gw = self.graph_width;
        let head = |s: &'static str| text(s, 11., p.secondary).font_weight(FontWeight::SEMIBOLD);
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(m::PANEL_HEADER + 1.))
            .border_b_1()
            .border_color(p.separator)
            .child(div().w(px(g::BADGE_COLUMN)).pl(px(g::BADGE_LEAD)).child(head("Branch / tag")))
            .child(hairline_v(p).h(px(18.)))
            .child(div().w(px(gw - 1.)).pl(px(10.)).child(head("Graph")))
            .child(hairline_v(p).h(px(18.)))
            .child(div().flex_1().pl(px(10.)).child(head("Commit message")))
            .child(hairline_v(p).h(px(18.)))
            .child(div().w(px(g::DATE_COLUMN)).pl(px(10.)).flex().items_center().child(head("Date").flex_1()).child(
                div().pr(px(10.)).child(icon("settings", 11., p.tertiary)),
            ));

        let count = self.repo.commits.len();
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
                    let p = this.palette(window);
                    let spans = this.repo.graph.spans_in(range.clone());
                    range.map(|ix| this.row(ix, &p, &spans, cx)).collect::<Vec<_>>()
                }))
                .track_scroll(&self.scroll)
                .flex_1(),
            )
    }

    fn row(&self, ix: usize, p: &Palette, spans: &[Span], cx: &mut Context<Self>) -> AnyElement {
        let commit = &self.repo.commits[ix];
        let row = self.repo.graph.rows[ix];
        let gw = self.graph_width;
        let selected = self.selected == Some(ix);
        let hovered = self.hovered == Some(ix);
        let is_head = commit.id == self.repo.head_id;
        // The selected row is never dimmed (HistoryCell.swift).
        let dimmed = !selected && !self.repo.on_head.contains(&commit.id);
        let lane_c = theme::lane(row.color as usize);
        let node_x = g::BADGE_COLUMN + g::node_x(row.lane as usize, gw);
        let mid = g::ROW / 2.0;
        let bg = p.content;

        // Row background, as in HistoryRowView.swift: a capsule from the node
        // to the right edge, its round end centered on the node, plus a wash
        // left of the node on the selected and the checked-out row.
        let hover_fill = (hovered && !selected).then_some(p.hover);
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

        let lines: Vec<GraphLine> = self.repo.graph.lines(ix).to_vec();
        // Lanes passing straight through. Lanes past the right edge share
        // the last slot; one line per slot is enough.
        let mut through: Vec<(f32, u32)> = Vec::new();
        for s in spans.iter().filter(|s| s.start as usize <= ix && ix <= s.end as usize) {
            let x = g::BADGE_COLUMN + g::node_x(s.lane as usize, gw);
            match through.iter_mut().find(|(tx, _)| *tx == x) {
                Some(t) => t.1 = s.color,
                None => through.push((x, s.color)),
            }
        }
        let badge = commit.badges.first().cloned();
        let connector = badge.as_ref().map(|_| alpha(lane_c, if dimmed { 0.5 } else { 0.9 }));
        let fade = move |c: Rgba| if dimmed { blend(c, bg, 1.0 - g::DIMMED) } else { c };

        // Commit node: author color inside a ring of the lane color; merge
        // commits get a small lane-colored dot. Painted here, not as divs, so
        // node and HEAD ring share exact (unrounded) centers.
        let merge = commit.parents.len() > 1;
        let ring_c = fade(lane_c);
        let author_c = fade(theme::person(&commit.email));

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
                    let x0 = g::BADGE_COLUMN;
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
                        window.paint_path(path, fade(theme::lane(*c as usize)));
                    }
                }
                let r = g::BEND;
                for line in &lines {
                    let x1 = g::BADGE_COLUMN + g::node_x(line.from_lane as usize, gw);
                    let x2 = g::BADGE_COLUMN + g::node_x(line.to_lane as usize, gw);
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
                        window.paint_path(path, fade(theme::lane(line.color as usize)));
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

        // Initials, centered on the node. Inter runs larger than SF, so 8 pt
        // here matches the Mac's 9 pt.
        let initials = (!merge).then(|| {
            let d = g::NODE;
            div()
                .absolute()
                .left(px(node_x - d / 2.))
                .top(px(mid - d / 2.))
                .size(px(d))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(g::INITIALS))
                .line_height(px(d))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(alpha(theme::readable_text(author_c), if dimmed { 0.8 } else { 1.0 }))
                .child(git::initials(&commit.author))
        });

        let text_c = if let Some(c) = on_band {
            c
        } else if dimmed {
            alpha(p.text, g::DIMMED)
        } else {
            p.text
        };
        let date_c = if let Some(c) = on_band {
            alpha(c, 0.78)
        } else if dimmed {
            alpha(p.secondary, g::DIMMED)
        } else {
            p.secondary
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
            .on_click(cx.listener(move |this, _, _, cx| this.select(ix, cx)))
            .child(paint)
            .child(
                // Badges, then the connector from their right edge to the
                // column end (HistoryCell.drawBadges); never behind a badge.
                div()
                    .w(px(g::BADGE_COLUMN))
                    .flex_none()
                    .flex()
                    .items_center()
                    .pl(px(g::BADGE_LEAD))
                    .when_some(badge, |d, b| {
                        let more = commit.badges.len() - 1;
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .min_w_0()
                                .max_w(px(g::BADGE_COLUMN - g::BADGE_LEAD - 6.))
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
                    .when_some(connector, |d, c| d.child(div().flex_1().min_w_0().h(px(1.5)).bg(c))),
            )
            .child(div().w(px(gw)).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(10.))
                    .text_color(text_c)
                    .text_size(px(13.))
                    .truncate()
                    .child(commit.subject.clone()),
            )
            .child(
                div()
                    .w(px(g::DATE_COLUMN))
                    .flex_none()
                    .pl(px(10.))
                    .text_size(px(12.))
                    .text_color(date_c)
                    .truncate()
                    .child(git::relative(commit.time, &commit.short_date)),
            )
            .children(initials)
            .into_any_element()
    }

    // ------------------------------------------------------------ inspector

    fn inspector(&self, p: &Palette) -> impl IntoElement {
        let Some(ix) = self.selected else {
            return div().w(px(m::INSPECTOR)).flex_none().into_any_element();
        };
        let c = &self.repo.commits[ix];
        let details = self.details.as_ref();
        let avatar_c = theme::person(&c.email);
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
            .child(text(c.short().to_string(), 13., p.accent).font_family(theme::MONO));

        let card = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(10.))
            .rounded(px(8.))
            .bg(p.card_fill)
            .border_1()
            .border_color(p.card_border)
            .child(text(c.subject.clone(), 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .when_some(details.filter(|d| !d.body.is_empty()), |d, det| {
                d.child(text(det.body.clone(), 12., p.secondary).line_height(px(17.)))
            });

        let author = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .size(px(36.))
                    .flex_none()
                    .rounded_full()
                    .bg(avatar_c)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        text(git::initials(&c.author), 14., theme::readable_text(avatar_c)).font_weight(FontWeight::SEMIBOLD),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(text(c.author.clone(), 13., p.text).font_weight(FontWeight::SEMIBOLD).flex_1().min_w_0().truncate())
                            .children(c.parents.first().map(|parent| {
                                div()
                                    .flex()
                                    .flex_none()
                                    .gap(px(4.))
                                    .child(text("parent:", 12., p.secondary))
                                    .child(text(parent[..7].to_string(), 12., p.accent).font_family(theme::MONO))
                            })),
                    )
                    .child(text(format!("authored {}", c.stamp), 12., p.secondary).whitespace_nowrap()),
            );

        let chips = div().flex().flex_wrap().gap(px(4.)).children(c.badges.iter().map(|b| {
            let tint = theme::lane(self.repo.graph.rows[ix].color as usize);
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(m::CHIP))
                .px(px(7.))
                .rounded(px(4.))
                .bg(alpha(tint, 0.15))
                .when(b.head, |d| d.child(icon("check", 11., p.readable_tint(tint))))
                .when(b.tag, |d| d.child(icon("tag", 11., p.readable_tint(tint))))
                .child(text(b.name.clone(), 11., p.readable_tint(tint)).font_weight(FontWeight::SEMIBOLD))
        }));

        let files = details.map(|d| d.files.clone()).unwrap_or_default();
        let mut summary = div().flex().items_center().gap(px(10.)).flex_1();
        for (st, n) in ChangeCounts::new(&files).groups() {
            let (ic, col) = p.status(st);
            let label = match st {
                FileStatus::Conflicted => "conflicted",
                FileStatus::Added => "added",
                FileStatus::Deleted => "deleted",
                FileStatus::Renamed => "renamed",
                _ => "modified",
            };
            summary = summary.child(
                div().flex().items_center().gap(px(4.)).child(icon(ic, 11., col)).child(text(format!("{n} {label}"), 12., p.secondary)),
            );
        }
        let seg = |s: &'static str, on: bool| {
            div()
                .px(px(8.))
                .h(px(20.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .when(on, |d| d.bg(p.content).border_1().border_color(p.separator))
                .child(text(s, 12., if on { p.text } else { p.secondary }))
        };
        let files_header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(36.))
            .px(pad)
            .bg(p.panel_header)
            .border_t_1()
            .border_b_1()
            .border_color(p.separator)
            .child(summary)
            .child(div().flex().p(px(2.)).rounded(px(7.)).bg(p.control).child(seg("Path", true)).child(seg("Tree", false)));

        let file_list = div().id("files").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().py(px(4.)).children(
            files.into_iter().map(|f| {
                let (ic, col) = p.status(f.status);
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(m::ROW))
                    .px(pad)
                    .hover(|s| s.bg(p.hover))
                    .child(icon(ic, 12., col))
                    .child(text(f.path, 13., p.text).min_w_0().truncate())
            }),
        );

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(m::INSPECTOR))
            .h_full()
            .bg(p.content)
            .child(header)
            .child(div().flex().flex_col().gap(px(14.)).p(pad).child(card).child(author).child(chips))
            .child(files_header)
            .child(file_list)
            .into_any_element()
    }

    // ------------------------------------------------------------ status bar

    fn statusbar(&self, p: &Palette) -> impl IntoElement {
        let item = |ic: &'static str, s: String| {
            div().flex().items_center().gap(px(5.)).child(icon(ic, 11., p.secondary)).child(text(s, 11., p.secondary))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .gap(px(16.))
            .h(px(m::STATUSBAR))
            .px(px(12.))
            .bg(p.content)
            .border_t_1()
            .border_color(p.separator)
            .child(item("refresh-cw", "Tasks synced now".into()))
            .child({
                // StatusBar.upstream: "↑2 ↓1 origin/main", a check when in
                // sync, "No upstream" on a branch without one.
                let st = &self.repo.status;
                match &st.upstream {
                    Some(up) => {
                        let mut d = div().flex().items_center().gap(px(6.));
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
                    None if st.branch.is_some() => text("No upstream", 11., p.tertiary).into_any_element(),
                    None => div().into_any_element(),
                }
            })
            .child(text(format!("{} commits", self.repo.commits.len()), 11., p.tertiary))
            .child(text(self.repo.path.display().to_string(), 11., p.secondary).max_w(px(420.)).text_ellipsis_start().whitespace_nowrap().overflow_hidden())
    }
}

/// One badge, as in BadgePainter.draw: a local branch is filled with the lane
/// color (a little darker), a remote-only branch or a tag gets the lane color
/// at half strength with a lane border. The checked-out branch has a light
/// ring outside.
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
