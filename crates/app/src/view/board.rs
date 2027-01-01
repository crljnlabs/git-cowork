//! BoardView.swift, BoardCard.swift, BoardActions.swift: the task board in
//! the center (History | Board | Reviews). One column per status; cards
//! drag between and within columns; right-click for Move To, Assign To…

use git_cowork_core::i18n::{tr, trf};
use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::cowork::board;
use git_cowork_core::cowork::models::{task_order, CoworkSnapshot, CoworkTask, ReviewStatus, ReviewVerdict, TaskStatus, TeamMember};

use super::changes::{empty_state_with, primary_button};
use super::cowork::{CoworkSelection, display_name};
use super::cowork_parts::{avatar, label_chip, status_style, verdict_style};
use super::menu::{MenuItem, sections};
use super::{CenterMode, HistoryView, icon, text};
use crate::theme::{self, Palette, alpha, metrics as m};

/// Done shows this many until "Show all".
const DONE_LIMIT: usize = 20;
/// The narrowest a column stays readable; the board scrolls sideways below it.
const MIN_COLUMN: f32 = 164.;
const COLUMN_GAP: f32 = 8.;
const CARD_GAP: f32 = 8.;
const CARD_PADDING: f32 = 10.;

/// Which tasks the board shows: "" everyone, "me", "unassigned" or an email.
#[derive(Default)]
pub struct BoardFilter {
    pub assignee: String,
    pub label: Option<String>,
    pub show_all_done: bool,
}

/// A card being dragged.
#[derive(Clone)]
pub struct DraggedTask {
    id: String,
    title: String,
    status: TaskStatus,
    index: usize,
    width: f32,
    dark: bool,
}

impl Render for DraggedTask {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = if self.dark { Palette::dark() } else { Palette::light() };
        div()
            .w(px(self.width))
            .p(px(CARD_PADDING))
            .rounded(px(8.))
            .bg(p.content)
            .border_1()
            .border_color(p.accent)
            .shadow_md()
            .opacity(0.92)
            .font_family(theme::FONT)
            .child(text(self.title.clone(), 13., p.text).font_weight(FontWeight::MEDIUM).line_clamp(2))
    }
}

/// BoardData: the filtered columns and lookups, worked out once per render.
pub struct BoardData {
    pub columns: Vec<(TaskStatus, Vec<CoworkTask>)>,
    pub visible: usize,
    pub labels: Vec<String>,
    verdicts: HashMap<String, ReviewVerdict>,
}

impl BoardData {
    pub fn new(snap: &CoworkSnapshot, me: &str, f: &BoardFilter, query: &str) -> Self {
        let q = query.trim();
        let mut labels: Vec<String> = Vec::new();
        let mut grouped: HashMap<TaskStatus, Vec<CoworkTask>> = HashMap::new();
        for t in &snap.tasks {
            for l in &t.labels {
                if !labels.contains(l) {
                    labels.push(l.clone());
                }
            }
            let who = t.assignee.as_deref().map(str::to_lowercase);
            let keep = match f.assignee.as_str() {
                "" => true,
                "me" => who.as_deref() == Some(me),
                "unassigned" => who.is_none(),
                other => who.as_deref() == Some(other),
            };
            if !keep || f.label.as_ref().is_some_and(|l| !t.labels.contains(l)) || !board::matches(t, q) {
                continue;
            }
            grouped.entry(t.status).or_default().push(t.clone());
        }
        labels.sort_by_key(|l| l.to_lowercase());
        let mut visible = 0;
        let columns = TaskStatus::ALL
            .into_iter()
            .map(|s| {
                let list = task_order::sorted_column(grouped.get(&s).map(Vec::as_slice).unwrap_or(&[]), s);
                visible += list.len();
                (s, list)
            })
            .collect();
        let verdicts =
            snap.reviews.iter().filter(|r| r.status == ReviewStatus::Open).map(|r| (r.branch.clone(), r.overall())).collect();
        BoardData { columns, visible, labels, verdicts }
    }

    fn verdict(&self, t: &CoworkTask) -> Option<ReviewVerdict> {
        t.branch.as_ref().filter(|b| !b.is_empty()).and_then(|b| self.verdicts.get(b).copied())
    }
}

impl HistoryView {
    fn board_data(&self, cx: &App) -> BoardData {
        let q = self.search.task_input.read(cx).value().to_string();
        BoardData::new(&self.cowork.snapshot, &self.cowork.me.id(), &self.board, &q)
    }

    /// Arrow keys on the board (BoardView.moveSelection) and in the review
    /// list. Returns false in History, where the arrows move the commit selection.
    pub(super) fn cowork_arrow(&mut self, dx: i32, dy: i32, cx: &mut Context<Self>) -> bool {
        match self.center {
            CenterMode::History => false,
            CenterMode::Reviews => {
                if dy != 0 {
                    let ids: Vec<String> = self.reviews(self.review_filter, cx).into_iter().map(|r| r.id).collect();
                    let cur = match &self.cowork_selection {
                        Some(CoworkSelection::Review(id)) => ids.iter().position(|i| i == id),
                        _ => None,
                    };
                    let next = match cur {
                        None => ids.first().cloned(),
                        Some(i) => ids.get((i as i32 + dy).max(0) as usize).cloned(),
                    };
                    if let Some(id) = next {
                        self.cowork_selection = Some(CoworkSelection::Review(id));
                        cx.notify();
                    }
                }
                true
            }
            CenterMode::Board => {
                let data = self.board_data(cx);
                let visible: Vec<Vec<String>> = data
                    .columns
                    .iter()
                    .map(|(s, l)| {
                        let n = if *s == TaskStatus::Done && !self.board.show_all_done { DONE_LIMIT } else { usize::MAX };
                        l.iter().take(n).map(|t| t.id.clone()).collect()
                    })
                    .collect();
                let at = match &self.cowork_selection {
                    Some(CoworkSelection::Task(id)) => visible
                        .iter()
                        .enumerate()
                        .find_map(|(c, col)| col.iter().position(|i| i == id).map(|r| (c, r))),
                    _ => None,
                };
                let pick = match at {
                    None => visible.iter().find(|c| !c.is_empty()).and_then(|c| c.first().cloned()),
                    Some((col, row)) if dy != 0 => {
                        let r = row as i32 + dy;
                        if r < 0 { None } else { visible[col].get(r as usize).cloned() }
                    }
                    Some((col, row)) => {
                        let mut c = col as i32 + dx;
                        while c >= 0 && (c as usize) < visible.len() && visible[c as usize].is_empty() {
                            c += dx;
                        }
                        (c >= 0 && (c as usize) < visible.len()).then(|| visible[c as usize][row.min(visible[c as usize].len() - 1)].clone())
                    }
                };
                if let Some(id) = pick {
                    self.cowork_selection = Some(CoworkSelection::Task(id));
                    cx.notify();
                }
                true
            }
        }
    }

    /// Ctrl+← / Ctrl+→: the selected task to the previous / next column (BoardView.moveTask).
    pub(super) fn board_move_task(&mut self, step: i32, cx: &mut Context<Self>) {
        if self.center != CenterMode::Board {
            return;
        }
        let Some(CoworkSelection::Task(id)) = self.cowork_selection.clone() else { return };
        let Some(t) = self.cowork.task(&id) else { return };
        let all = TaskStatus::ALL;
        let Some(i) = all.iter().position(|s| *s == t.status) else { return };
        let j = i as i32 + step;
        if j >= 0 && (j as usize) < all.len() {
            self.move_task(&id, all[j as usize], cx);
        }
    }

    /// The center in Board mode. `width` is the room the center has.
    pub(super) fn board_view(&self, width: f32, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let data = self.board_data(cx);
        let header = self.board_header(&data, p, cx);
        let body: AnyElement = if self.cowork.loaded && self.cowork.snapshot.tasks.is_empty() {
            // BoardView.emptyState: the button inside the centered stack.
            empty_state_with(
                "kanban",
                tr("No tasks yet"),
                Some(tr("Tasks are stored in this repository on refs/cowork/main and sync with your teammates through the remote.").into()),
                Some(320.),
                Some(
                    primary_button("board-first", tr("Create First Task"), None, p.accent, p)
                        .on_click(cx.listener(|this, _, window, cx| this.new_task_sheet(TaskStatus::Todo, window, cx)))
                        .into_any_element(),
                ),
                p,
            )
            .into_any_element()
        } else {
            let count = TaskStatus::ALL.len() as f32;
            let inset = m::PANEL_PADDING;
            let col_w = ((width - inset * 2. - COLUMN_GAP * (count - 1.)) / count).max(MIN_COLUMN);
            let mut row = div().flex().h_full().gap(px(COLUMN_GAP)).p(px(inset));
            for (status, tasks) in &data.columns {
                row = row.child(self.board_column(*status, tasks, &data, col_w, p, cx));
            }
            div().id("board-scroll").flex_1().min_h_0().w_full().overflow_x_scroll().child(row).into_any_element()
        };
        div().flex().flex_col().flex_1().min_w_0().h_full().overflow_hidden().bg(p.content).child(header).child(body).into_any_element()
    }

    fn board_header(&self, data: &BoardData, p: &Palette, cx: &mut Context<Self>) -> Div {
        let who = match self.board.assignee.as_str() {
            "" => tr("Everyone").to_string(),
            "me" => tr("Mine").to_string(),
            "unassigned" => tr("Unassigned").to_string(),
            email => self.cowork.person(Some(email)).map(|m| display_name(&m)).unwrap_or_else(|| email.to_string()),
        };
        let filtered = !self.board.assignee.is_empty();
        let label_on = self.board.label.is_some();
        let labels = data.labels.clone();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(m::PANEL_HEADER + 1.))
            .px(px(m::PANEL_PADDING))
            .bg(p.panel_header)
            .border_b_1()
            .border_color(p.separator)
            .child(text(tr("Tasks"), 13., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(text(data.visible.to_string(), 11., p.secondary).mr(px(4.)))
            .child(
                div()
                    .id("board-assignee")
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .h(px(22.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .tooltip(super::help::help(tr("Show tasks of one person"), p.dark))
                    .child(icon(if filtered { "user" } else { "users" }, 14., if filtered { p.accent } else { p.secondary }))
                    .child(text(who, 13., if filtered { p.readable_tint(p.accent) } else { p.text }).font_weight(FontWeight::MEDIUM))
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        let items = this.assignee_filter_menu();
                        this.open_menu(point(ev.position().x - px(10.), px(m::TOOLBAR + m::TABBAR + m::PANEL_HEADER - 4.)), items, cx);
                    })),
            )
            .child(
                div()
                    .id("board-labels")
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(px(22.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if label_on { alpha(p.accent, 0.6) } else { p.separator })
                    .bg(if label_on { alpha(p.accent, 0.10) } else { p.content })
                    .when(labels.is_empty() && !label_on, |d| d.opacity(0.5))
                    .when(!labels.is_empty() || label_on, |d| {
                        d.cursor_pointer().hover(|s| s.bg(p.hover)).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            let items = this.label_filter_menu(&labels);
                            this.open_menu(point(ev.position().x - px(10.), px(m::TOOLBAR + m::TABBAR + m::PANEL_HEADER - 4.)), items, cx);
                        }))
                    })
                    .tooltip(super::help::help(tr("Filter by label"), p.dark))
                    .child(icon("tag", 11., if label_on { p.accent } else { p.secondary }))
                    .child(
                        text(self.board.label.clone().unwrap_or_else(|| tr("Labels").into()), 11., if label_on { p.readable_tint(p.accent) } else { p.text })
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(icon("chevron-down", 10., p.secondary)),
            )
            .child(div().flex_1())
            .child(
                primary_button("board-new", tr("New Task"), Some("plus"), p.accent, p)
                    .tooltip(super::help::help(tr("New task in To Do (N)"), p.dark))
                    .on_click(cx.listener(|this, _, window, cx| this.new_task_sheet(TaskStatus::Todo, window, cx))),
            )
    }

    fn assignee_filter_menu(&self) -> Vec<MenuItem> {
        let cur = self.board.assignee.clone();
        let set = |v: String| move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
            this.board.assignee = v;
            cx.notify();
        };
        let mut people = vec![MenuItem::new(tr("Unassigned"), set("unassigned".into())).checked(cur == "unassigned")];
        if !self.cowork.me.email.is_empty() {
            people.push(MenuItem::new(trf("Me (%@)", &[&display_name(&self.cowork.me)]), set("me".into())).checked(cur == "me"));
        }
        let others: Vec<MenuItem> = self
            .cowork
            .others()
            .into_iter()
            .map(|o| {
                let id = o.id();
                MenuItem::new(display_name(&o), set(id.clone())).checked(cur == id)
            })
            .collect();
        sections(vec![vec![MenuItem::new(tr("Everyone"), set(String::new())).checked(cur.is_empty())], people, others])
    }

    fn label_filter_menu(&self, labels: &[String]) -> Vec<MenuItem> {
        let cur = self.board.label.clone();
        let all = vec![MenuItem::new(tr("All Labels"), |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
            this.board.label = None;
            cx.notify();
        })];
        let each = labels
            .iter()
            .map(|l| {
                let l2 = l.clone();
                let on = cur.as_deref() == Some(l.as_str());
                MenuItem::new(l.clone(), move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
                    this.board.label = if on { None } else { Some(l2) };
                    cx.notify();
                })
                .checked(on)
            })
            .collect();
        sections(vec![all, each])
    }

    fn board_column(&self, status: TaskStatus, all: &[CoworkTask], data: &BoardData, w: f32, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (ic, color) = status_style(status);
        let limited = status == TaskStatus::Done && !self.board.show_all_done && all.len() > DONE_LIMIT;
        let shown = if limited { &all[..DONE_LIMIT] } else { all };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(m::PANEL_HEADER))
            .pl(px(8. + CARD_PADDING))
            .pr(px(4.))
            .child(div().w(px(14.)).flex().justify_center().child(icon(ic, 13., color)))
            .child(text(tr(status.title()), 13., p.text).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap())
            .child(text(all.len().to_string(), 11., p.secondary))
            .child(div().flex_1())
            .child(
                div()
                    .id(("col-add", status as usize))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(m::CHIP))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(icon("plus", 13., p.secondary))
                    .on_click(cx.listener(move |this, _, window, cx| this.new_task_sheet(status, window, cx))),
            );
        let mut cards = div().flex().flex_col().px(px(8.)).pb(px(8.));
        for (i, t) in shown.iter().enumerate() {
            cards = cards.child(self.board_card(t, i, data, w - 16., p, cx));
        }
        if status == TaskStatus::Done && all.len() > DONE_LIMIT {
            let label = if self.board.show_all_done { tr("Show fewer").to_string() } else { trf("Show all %lld", &[&all.len()]) };
            cards = cards.child(
                div()
                    .id("done-all")
                    .py(px(4.))
                    .flex()
                    .justify_center()
                    .cursor_pointer()
                    .child(text(label, 11., p.accent))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.board.show_all_done = !this.board.show_all_done;
                        cx.notify();
                    })),
            );
        }
        let accent = p.accent;
        div()
            .id(("column", status as usize))
            .flex()
            .flex_col()
            .flex_none()
            .w(px(w))
            .h_full()
            .rounded(px(10.))
            .bg(p.card_fill)
            .border_1()
            .border_color(transparent_black())
            .drag_over::<DraggedTask>(move |s, _, _, _| s.bg(alpha(accent, 0.08)).border_color(alpha(accent, 0.6)))
            .on_drop(cx.listener(move |this, d: &DraggedTask, _, cx| this.drop_task(&d.id, status, None, cx)))
            .child(header)
            .child(div().id(("column-scroll", status as usize)).flex_1().min_h_0().overflow_y_scroll().child(cards))
            .into_any_element()
    }

    fn board_card(&self, t: &CoworkTask, index: usize, data: &BoardData, w: f32, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.cowork_selection.as_ref() == Some(&CoworkSelection::Task(t.id.clone()));
        let comments = self.cowork.comments_on(&t.comment_parent()).len();
        let assignee: Option<TeamMember> = self.cowork.person(t.assignee.as_deref());
        let id = t.id.clone();
        let status = t.status;
        let drag = DraggedTask { id: t.id.clone(), title: t.title.clone(), status, index, width: w, dark: p.dark };

        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(CARD_PADDING))
            .rounded(px(8.))
            .bg(p.content)
            .border_color(if selected { p.accent } else { alpha(p.separator, 0.7) })
            .when(selected, |d| d.border_2())
            .when(!selected, |d| d.border_1().hover(|s| s.bg(alpha(p.text, 0.035)).border_color(p.separator)))
            .child(
                text(t.title.clone(), 13., if status == TaskStatus::Done { p.secondary } else { p.text })
                    .font_weight(FontWeight::MEDIUM)
                    .line_clamp(2)
                    .text_ellipsis(),
            );
        if !t.labels.is_empty() {
            let mut row = div().flex().flex_wrap().gap(px(4.));
            for l in t.labels.iter().take(3) {
                row = row.child(label_chip(l, p));
            }
            if t.labels.len() > 3 {
                row = row.child(
                    div()
                        .id(SharedString::from(format!("card-more-labels-{}", t.id)))
                        .h(px(m::CHIP))
                        .flex()
                        .items_center()
                        .child(text(format!("+{}", t.labels.len() - 3), 11., p.secondary))
                        .tooltip(super::help::help(t.labels[3..].join(", "), p.dark)),
                );
            }
            body = body.child(row);
        }
        if let Some(b) = t.branch.as_ref().filter(|b| !b.is_empty()) {
            let verdict = data.verdict(t);
            // About 6.6 px per character of 11 pt mono; icon and verdict take the rest.
            let room = w - CARD_PADDING * 2. - 16. - if verdict.is_some() { 16. } else { 0. };
            let fits = ((room / 6.6).floor() as usize).max(6);
            body = body.child(
                div()
                    .id(SharedString::from(format!("card-branch-{}", t.id)))
                    .tooltip(super::help::help(b.clone(), p.dark))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .min_w_0()
                    .child(icon("git-branch", 11., p.secondary))
                    .child(div().min_w_0().overflow_hidden().child(text(middle_truncate(b, fits), 11., p.secondary).font_family(theme::MONO).whitespace_nowrap()))
                    .children(verdict.map(|v| {
                        let (ic, c, title) = verdict_style(v, p);
                        div()
                            .id(SharedString::from(format!("card-verdict-{}", t.id)))
                            .flex_none()
                            .child(icon(ic, 12., c))
                            .tooltip(super::help::help(trf("Review: %@", &[&title]), p.dark))
                    })),
            );
        }
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(18.))
                .child(text(t.id.clone(), 11., p.secondary).font_family(theme::MONO).font_weight(FontWeight::MEDIUM).whitespace_nowrap())
                .child(div().flex_1())
                .when(t.repos.len() > 1, |d| {
                    let names: Vec<String> = t.repos.iter().map(|r| git_cowork_core::cowork::mirror::repo_name(r)).collect();
                    d.child(
                        div()
                            .id(SharedString::from(format!("card-repos-{}", t.id)))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(icon("copy", 11., p.secondary))
                            .child(text(t.repos.len().to_string(), 11., p.secondary))
                            .tooltip(super::help::help(trf("Shared with %@", &[&names.join(", ")]), p.dark)),
                    )
                })
                .when(comments > 0, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("card-comments-{}", t.id)))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(icon("message-square", 11., p.secondary))
                            .child(text(comments.to_string(), 11., p.secondary))
                            .tooltip(super::help::help(if comments == 1 { tr("1 comment").to_string() } else { trf("%lld comments", &[&comments]) }, p.dark)),
                    )
                })
                .child(avatar(assignee.as_ref(), 18., p)),
        );

        // Drop line: above the card, or below it when dragging down in the same column.
        let accent = p.accent;
        let drop_id = id.clone();
        div()
            .id(SharedString::from(format!("card-{}", t.id)))
            .pb(px(CARD_GAP))
            .border_t_2()
            .border_b_2()
            .border_color(transparent_black())
            .drag_over::<DraggedTask>(move |s, d, _, _| {
                if d.id == drop_id {
                    return s;
                }
                if d.status == status && d.index < index { s.border_b_2().border_color(accent) } else { s.border_t_2().border_color(accent) }
            })
            .on_drop(cx.listener({
                let id = id.clone();
                move |this, d: &DraggedTask, _, cx| {
                    cx.stop_propagation();
                    this.drop_task(&d.id, status, Some(&id), cx)
                }
            }))
            .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _, window, cx| {
                    this.cowork_selection = Some(CoworkSelection::Task(id.clone()));
                    super::show_inspector(cx);
                    window.focus(&this.focus, cx);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let id = id.clone();
                    move |this, ev: &MouseDownEvent, _, cx| {
                        let items = this.card_menu(&id);
                        this.open_menu(ev.position, items, cx);
                    }
                }),
            )
            .child(body)
            .into_any_element()
    }

    /// BoardCardMenu: Move To, Assign To; Start Task or Checkout Branch, Open
    /// Worktree or Start in New Worktree, Copy ID; Delete….
    fn card_menu(&self, id: &str) -> Vec<MenuItem> {
        let Some(t) = self.cowork.task(id).cloned() else { return Vec::new() };
        let moves = TaskStatus::ALL
            .into_iter()
            .map(|s| {
                let id = t.id.clone();
                MenuItem::new(tr(s.title()), move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| this.move_task(&id, s, cx))
                    .checked(s == t.status)
            })
            .collect();
        let cur = t.assignee.as_deref().map(str::to_lowercase);
        let assign = |email: Option<String>| {
            let id = t.id.clone();
            move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| this.assign_task(&id, email, cx)
        };
        let mut people = vec![MenuItem::new(tr("Unassigned"), assign(None)).checked(cur.is_none())];
        if !self.cowork.me.email.is_empty() {
            let me = self.cowork.me.clone();
            people.push(
                MenuItem::new(trf("Me (%@)", &[&display_name(&me)]), assign(Some(me.email.clone()))).checked(cur.as_deref() == Some(me.id().as_str())),
            );
        }
        let others: Vec<MenuItem> = self
            .cowork
            .others()
            .into_iter()
            .map(|o| MenuItem::new(display_name(&o), assign(Some(o.email.clone()))).checked(cur.as_deref() == Some(o.id().as_str())))
            .collect();
        let copy_id = t.id.clone();
        let del = t.id.clone();
        // RepoModel.linkedBranch(of:): the linked branch, if it exists here.
        let linked = git_cowork_core::names::linked_branch(&t).map(str::to_string);
        let local = linked.as_ref().filter(|b| self.repo.branches.contains_key(*b));
        let remote = linked.as_ref().and_then(|b| self.repo.remote_names.iter().map(|r| format!("{r}/{b}")).find(|r| self.repo.remotes.contains(r)));
        let start_id = t.id.clone();
        let start = move |this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>| this.start_task_here(start_id, window, cx);
        let mut work = vec![if local.is_some() || remote.is_some() {
            let is_head = local.is_some() && self.repo.status.branch.as_deref() == linked.as_deref();
            if is_head { MenuItem::disabled(tr("Checkout Branch")) } else { MenuItem::new(tr("Checkout Branch"), start) }
        } else {
            MenuItem::new(tr("Start Task"), start)
        }];
        // RepoModel.worktree(of:).
        match linked.as_ref().and_then(|b| self.repo.worktrees.iter().find(|w| w.holds(b.as_str()))) {
            Some(wt) if wt.path != self.repo.path => {
                let path = wt.path.clone();
                work.push(MenuItem::new(tr("Open Worktree"), move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| this.open_in_tab(path, cx)));
            }
            Some(_) => {}
            None => {
                let wt_id = t.id.clone();
                work.push(MenuItem::new(tr("Start in New Worktree"), move |this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>| {
                    this.start_task_in_worktree(wt_id, window, cx)
                }));
            }
        }
        work.push(MenuItem::new(tr("Copy ID"), move |_: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
            cx.write_to_clipboard(ClipboardItem::new_string(copy_id))
        }));
        sections(vec![
            vec![
                MenuItem::Submenu { title: tr("Move To").into(), items: moves },
                MenuItem::Submenu { title: tr("Assign To").into(), items: sections(vec![people, others]) },
            ],
            work,
            vec![MenuItem::new(tr("Delete…"), move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| this.confirm_delete_task(&del, cx))],
        ])
    }

    /// BoardActions.confirmDelete.
    pub(super) fn confirm_delete_task(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(t) = self.cowork.task(id).cloned() else { return };
        let n = self.cowork.comments_on(&t.comment_parent()).len();
        let extra = match n {
            0 => String::new(),
            1 => tr(" and its comment").to_string(),
            n => trf(" and its %lld comments", &[&n]),
        };
        let id = t.id.clone();
        self.ask(
            trf("Delete %@?", &[&t.id]),
            trf("“%@”%@ will be removed for everyone on the next sync.", &[&t.title, &extra]),
            tr("Delete"),
            move |this, _, cx| {
                if this.cowork_selection == Some(CoworkSelection::Task(id.clone())) {
                    this.cowork_selection = None;
                }
                this.delete_task(&id, cx);
            },
            cx,
        );
    }

    /// BoardActions.drop: into `status`, before `target` (after it when
    /// dragged down in its own column), or at the end.
    fn drop_task(&mut self, id: &str, status: TaskStatus, target: Option<&str>, cx: &mut Context<Self>) {
        let Some(t) = self.cowork.task(id).cloned() else { return };
        if target == Some(id) {
            return;
        }
        let in_col: Vec<CoworkTask> = self.cowork.snapshot.tasks.iter().filter(|t| t.status == status).cloned().collect();
        let full = task_order::sorted_column(&in_col, status);
        if status == TaskStatus::Done {
            if t.status != TaskStatus::Done {
                self.update_task(id, |t| t.status = TaskStatus::Done, cx);
            }
            return;
        }
        let source = full.iter().position(|x| x.id == id);
        let column: Vec<CoworkTask> = full.iter().filter(|x| x.id != id).cloned().collect();
        let mut index = column.len();
        if let Some(target) = target
            && let Some(i) = column.iter().position(|x| x.id == target)
        {
            let down = source.zip(full.iter().position(|x| x.id == target)).is_some_and(|(s, tg)| s < tg);
            index = if down { i + 1 } else { i };
        }
        if source == Some(index) {
            return;
        }
        let ranks = board::ranks(id, index, &column);
        let mut edits: Vec<(String, Arc<dyn Fn(&mut CoworkTask) + Send + Sync>)> = Vec::new();
        for (other, r) in &ranks {
            if other != id {
                let r = *r;
                edits.push((other.clone(), Arc::new(move |t: &mut CoworkTask| t.rank = Some(r))));
            }
        }
        let rank = ranks.get(id).copied();
        edits.push((
            id.to_string(),
            Arc::new(move |t: &mut CoworkTask| {
                t.status = status;
                if let Some(r) = rank {
                    t.rank = Some(r);
                }
            }),
        ));
        let message = if edits.len() == 1 { format!("Update {id}") } else { format!("Reorder {}", status.title()) };
        self.update_tasks(edits, &message, cx);
    }

    /// The inspector in Board mode: the selected task, or a hint.
    pub(super) fn board_inspector(&self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        if let Some(CoworkSelection::Task(id)) = &self.cowork_selection
            && self.cowork.task(id).is_some()
        {
            return self.task_panel(id, window, p, cx);
        }
        // InspectorColumn: EmptyState with a ShortcutHint (Keycap: 11 pt
        // mono, 4 / 1 padding, cardFill and cardBorder, radius 4).
        let hint = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(text(tr("New task"), 11., p.secondary))
            .child(
                div()
                    .px(px(4.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .bg(p.card_fill)
                    .border_1()
                    .border_color(p.card_border)
                    .child(text(git_cowork_core::shortcuts::labels(tr("Ctrl+Shift+T")), 11., p.secondary).font_family(theme::MONO)),
            );
        div()
            .size_full()
            .flex()
            .bg(p.content)
            .child(empty_state_with(
                "columns-3",
                tr("No task selected"),
                Some(tr("Pick a card to see its details and comments.").into()),
                None,
                Some(hint.into_any_element()),
                p,
            ))
            .into_any_element()
    }
}

/// "featur…x-port": keep both ends of a long branch name.
pub(super) fn middle_truncate(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    let head = (max - 1) / 2;
    let tail = max - 1 - head;
    format!("{}…{}", chars[..head].iter().collect::<String>(), chars[chars.len() - tail..].iter().collect::<String>())
}
