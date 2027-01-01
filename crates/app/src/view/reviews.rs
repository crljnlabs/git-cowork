//! ReviewsView.swift and ReviewPanel.swift: the review requests list in the
//! center (Reviews mode) and the panel for a selected request: branch → base,
//! verdicts, my review, the files the branch changed, and the comments.

use git_cowork_core::i18n::{tr, trf};
use gpui_kit::base::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::branch_changes::{self, BranchChanges};
use git_cowork_core::cowork::models::{ReviewRequest, ReviewStatus, ReviewVerdict, TeamMember};

use super::changes::{DiffTarget, disabled_button, empty_state, neutral_button, primary_button};
use super::cowork::{CoworkSelection, display_name};
use super::cowork_parts::{avatar, chip, status_style, system_gray, verdict_style};
use super::menu::{MenuItem, sections};
use super::task_panel::{editor_box, full_date, relative_date};
use super::{CenterMode, HistoryView, icon, text};
use crate::theme::{self, Palette, alpha, metrics as m};

/// ReviewsView.Filter.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ReviewFilter {
    #[default]
    Waiting,
    Mine,
    Open,
    Closed,
}

impl ReviewFilter {
    pub const ALL: [ReviewFilter; 4] = [ReviewFilter::Waiting, ReviewFilter::Mine, ReviewFilter::Open, ReviewFilter::Closed];

    pub fn title(self) -> &'static str {
        match self {
            ReviewFilter::Waiting => tr("Waiting for me"),
            ReviewFilter::Mine => tr("Mine"),
            ReviewFilter::Open => tr("All open"),
            ReviewFilter::Closed => tr("Closed"),
        }
    }

    fn id(self) -> &'static str {
        match self {
            ReviewFilter::Waiting => "rf-waiting",
            ReviewFilter::Mine => "rf-mine",
            ReviewFilter::Open => "rf-open",
            ReviewFilter::Closed => "rf-closed",
        }
    }

    pub fn matches(self, r: &ReviewRequest, me: &str) -> bool {
        match self {
            ReviewFilter::Waiting => r.is_waiting(me),
            ReviewFilter::Mine => r.status == ReviewStatus::Open && r.requester.to_lowercase() == me.to_lowercase(),
            ReviewFilter::Open => r.status == ReviewStatus::Open,
            ReviewFilter::Closed => r.status == ReviewStatus::Closed,
        }
    }
}

/// The toolbar search: title, branch, base or ID.
fn matches_query(r: &ReviewRequest, q: &str) -> bool {
    let q = q.to_lowercase();
    q.is_empty() || [&r.title, &r.branch, &r.base, &r.id].iter().any(|s| s.to_lowercase().contains(&q))
}

/// The text fields and loaded changes of the open review.
pub struct ReviewEditor {
    pub id: String,
    note: Entity<TextareaState>,
    comment: Entity<TextareaState>,
    sending: bool,
    changes: Option<BranchChanges>,
    changes_key: String,
    _load: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

/// VerdictChip.
pub fn verdict_chip(v: ReviewVerdict, p: &Palette) -> Div {
    let (ic, c, title) = verdict_style(v, p);
    chip(title, Some(ic), c, p)
}

/// ReviewStateChip for a closed review.
fn closed_chip(p: &Palette) -> Div {
    chip(tr("Closed"), Some("lock"), p.secondary, p)
}

/// SectionHeader: "Reviewers 2" in small semibold grey, an accessory on the right.
fn section_header(title: &'static str, count: Option<usize>, p: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(text(title, 11., p.secondary).font_weight(FontWeight::SEMIBOLD))
        .when_some(count, |d, n| d.child(text(n.to_string(), 11., p.secondary)))
        .child(div().flex_1())
}

impl HistoryView {
    pub(super) fn reviews(&self, f: ReviewFilter, cx: &App) -> Vec<ReviewRequest> {
        let me = self.cowork.me.email.clone();
        let q = self.search.review_input.read(cx).value().trim().to_string();
        let mut out: Vec<ReviewRequest> = self.cowork.snapshot.reviews.iter().filter(|r| f.matches(r, &me) && matches_query(r, &q)).cloned().collect();
        out.sort_by(|a, b| b.updated.0.total_cmp(&a.updated.0));
        out
    }

    /// The first time the list shows, "Waiting for me" with nothing in it
    /// while other reviews are open switches to "All open" (once per window).
    fn settle_review_filter(&mut self, cx: &App) {
        if self.review_filter_settled || !self.cowork.loaded {
            return;
        }
        self.review_filter_settled = true;
        if self.review_filter == ReviewFilter::Waiting && self.reviews(ReviewFilter::Waiting, cx).is_empty() && !self.reviews(ReviewFilter::Open, cx).is_empty() {
            self.review_filter = ReviewFilter::Open;
        }
    }

    /// ReviewsView.showFilter: keeps the filter if it shows `id`, else the first that does.
    pub(super) fn show_review(&mut self, id: &str, cx: &mut Context<Self>) {
        let me = self.cowork.me.email.clone();
        if let Some(r) = self.cowork.review(id).cloned()
            && !self.review_filter.matches(&r, &me)
        {
            self.review_filter = ReviewFilter::ALL.into_iter().find(|f| f.matches(&r, &me)).unwrap_or(ReviewFilter::Open);
        }
        self.review_filter_settled = true;
        self.open_diff = None;
        self.center = CenterMode::Reviews;
        self.cowork_selection = Some(CoworkSelection::Review(id.to_string()));
        super::show_inspector(cx);
        cx.notify();
    }

    /// openCoworkTarget("tasks/…"): the task on the board.
    pub(super) fn show_task(&mut self, id: &str, cx: &mut Context<Self>) {
        self.open_diff = None;
        self.center = CenterMode::Board;
        self.cowork_selection = Some(CoworkSelection::Task(id.to_string()));
        super::show_inspector(cx);
        cx.notify();
    }

    // ------------------------------------------------------------ list

    pub(super) fn reviews_view(&mut self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        self.settle_review_filter(cx);
        let items = self.reviews(self.review_filter, cx);
        let header = self.reviews_header(p, window, cx);
        let body = if !self.cowork.loaded {
            div().flex_1().into_any_element()
        } else if items.is_empty() {
            let (ic, title, msg) = match self.review_filter {
                ReviewFilter::Waiting => ("message-square-check", tr("Nothing waiting for you"), Some(tr("Review requests from teammates show up here."))),
                ReviewFilter::Mine => ("git-branch", tr("No open requests from you"), Some(tr("Right-click a branch and choose Request Review, or use the button above."))),
                ReviewFilter::Open => ("message-square-check", tr("No open reviews"), None),
                ReviewFilter::Closed => ("lock", tr("No closed reviews"), None),
            };
            div().flex().flex_1().child(empty_state(ic, title, msg, p)).into_any_element()
        } else {
            let mut list = div().flex().flex_col().gap(px(2.)).p(px(10.));
            for r in &items {
                list = list.child(self.review_row(r, p, cx));
            }
            div().id("reviews-scroll").flex_1().min_h_0().overflow_y_scroll().child(list).into_any_element()
        };
        div().flex().flex_col().flex_1().min_w_0().h_full().overflow_hidden().bg(p.content).child(header).child(body).into_any_element()
    }

    fn reviews_header(&self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> Div {
        // ReviewsView: Picker(.segmented) at .controlSize(.small). AppKit
        // gives every segment the widest title's width (87 pt each on the
        // demo repository) and draws a short line between two unselected ones.
        let titles: Vec<(ReviewFilter, String)> = ReviewFilter::ALL
            .into_iter()
            .map(|f| {
                let n = if f == ReviewFilter::Closed { 0 } else { self.reviews(f, cx).len() };
                (f, if n > 0 { format!("{} {n}", f.title()) } else { f.title().to_string() })
            })
            .collect();
        let width = titles.iter().map(|(_, t)| super::text_width(t, 11., FontWeight::NORMAL, window)).fold(0., f32::max) + 14.;
        let mut seg = div().flex().flex_none().p(px(1.)).rounded(px(5.)).bg(p.control);
        for (i, (f, title)) in titles.into_iter().enumerate() {
            let on = f == self.review_filter;
            let line = i > 0 && !on && ReviewFilter::ALL[i - 1] != self.review_filter;
            seg = seg.child(
                div()
                    .id(f.id())
                    .relative()
                    .w(px(width))
                    .h(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(p.segment_on()).border_1().border_color(p.separator))
                    .when(line, |d| d.child(div().absolute().left(px(-0.5)).top(px(3.)).w(px(1.)).h(px(10.)).bg(p.separator)))
                    .child(text(title, 11., p.text))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.review_filter = f;
                        this.review_filter_settled = true;
                        cx.notify();
                    })),
            );
        }
        let branch = self.repo.status.branch.clone();
        div()
            .flex()
            .flex_none()
            .items_center()
            // Two equal Spacers around the picker: the free room is shared
            // like space-between, without spacer divs that each cost a gap.
            .justify_between()
            .gap(px(8.))
            .h(px(m::PANEL_HEADER + 1.))
            .px(px(m::PANEL_PADDING))
            // PanelBar has no background of its own: ReviewsView's textBackgroundColor.
            .bg(p.content)
            .border_b_1()
            .border_color(p.separator)
            // Like the Mac's HStack when it runs out of room: the picker keeps
            // its size (.fixedSize()), the title and the button's label end in
            // "…" instead of the button running past the edge (German). The
            // title gives way first (SwiftUI's lower layoutPriority would), so
            // the button keeps "+ Revi…" as long as it can.
            .child(text(tr("Reviews"), 13., p.text).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().flex_shrink(100.).min_w_0().text_ellipsis())
            .child(seg)
            .child(match branch {
                Some(b) => primary_button("reviews-request", tr("Request Review"), Some("plus"), p.accent, p)
                    .flex_shrink(1.)
                    .min_w_0()
                    .tooltip(super::help::help(trf("Ask teammates to review %@", &[&b]), p.dark))
                    .on_click(cx.listener(move |this, _, window, cx| this.request_review_sheet(b.clone(), window, cx)))
                    .into_any_element(),
                None => disabled_button("reviews-request", tr("Request Review"), Some("plus"), p)
                    .flex_shrink(1.)
                    .min_w_0()
                    .tooltip(super::help::help(tr("Check out a branch first"), p.dark))
                    .into_any_element(),
            })
    }

    /// ReviewRow: branch → base and verdict; title, people, comments and age.
    fn review_row(&self, r: &ReviewRequest, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.cowork_selection == Some(CoworkSelection::Review(r.id.clone()));
        let comments = self.cowork.comments_on(&r.comment_parent()).len();
        let id = r.id.clone();
        let mut people = div().flex().items_center().gap(px(6.)).flex_none();
        people = people.child(avatar(self.cowork.person(Some(&r.requester)).as_ref(), 16., p));
        if !r.reviewers.is_empty() {
            people = people.child(icon("arrow-right", 9., p.tertiary));
            let mut avatars = div().flex().items_center().gap(px(3.));
            for (email, v) in &r.reviewers {
                let person = self.cowork.person(Some(email));
                // ReviewRow: "<name>: <verdict>".
                let help = format!("{}: {}", person.as_ref().map(display_name).unwrap_or_else(|| tr("Unknown").to_string()), verdict_style(*v, p).2);
                avatars = avatars.child(
                    reviewer_avatar(person.as_ref(), *v, p)
                        .id(SharedString::from(format!("review-{}-{email}", r.id)))
                        .tooltip(super::help::help(help, p.dark)),
                );
            }
            people = people.child(avatars);
        }
        if comments > 0 {
            people = people.child(div().flex().items_center().gap(px(3.)).child(icon("message-square-text", 10., p.secondary)).child(text(comments.to_string(), 11., p.secondary)));
        }
        people = people.child(div().min_w(px(48.)).flex().justify_end().child(text(relative_date(r.updated), 11., p.secondary)));

        div()
            .id(SharedString::from(format!("review-{}", r.id)))
            .flex()
            .flex_col()
            .gap(px(4.))
            .py(px(8.))
            .px(px(8.))
            .rounded(px(6.))
            .cursor_pointer()
            .when(selected, |d| d.bg(p.selection))
            .when(!selected, |d| d.hover(|s| s.bg(p.hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_diff = None;
                this.cowork_selection = Some(CoworkSelection::Review(id.clone()));
                super::show_inspector(cx);
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon("git-branch", 11., p.secondary))
                    .child(div().min_w_0().overflow_hidden().child(text(r.branch.clone(), 13., p.text).font_family(theme::MONO).font_weight(FontWeight::MEDIUM).whitespace_nowrap()))
                    .child(icon("arrow-right", 10., p.tertiary))
                    .child(text(r.base.clone(), 13., p.secondary).font_family(theme::MONO).whitespace_nowrap())
                    .child(div().flex_1())
                    .child(if r.status == ReviewStatus::Closed { closed_chip(p) } else { verdict_chip(r.overall(), p) }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().overflow_hidden().child(text(r.title.clone(), 11., p.secondary).whitespace_nowrap().text_ellipsis()))
                    .child(people),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------ panel state

    /// Keeps `review_editor` on the selected review and reloads its changes
    /// when the branch or base moves.
    pub(super) fn sync_review_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = match &self.cowork_selection {
            Some(CoworkSelection::Review(id)) if self.center != CenterMode::History => id.clone(),
            _ => {
                self.close_review_editor(cx);
                return;
            }
        };
        let Some(review) = self.cowork.review(&id).cloned() else { return };
        if self.review_editor.as_ref().is_some_and(|e| e.id != id) {
            self.close_review_editor(cx);
        }
        if self.review_editor.is_none() {
            let note_draft = self.cowork.drafts.get(&format!("note:{id}")).cloned().unwrap_or_default();
            let comment_draft = self.cowork.drafts.get(&review.comment_parent()).cloned().unwrap_or_default();
            let note = cx.new(|cx| TextareaState::new(window, cx).placeholder(tr("Add a note (optional)")).auto_grow(1, 5).default_value(note_draft));
            let comment = cx.new(|cx| TextareaState::new(window, cx).placeholder(tr("Write a comment")).rows(3).default_value(comment_draft));
            let subs = vec![
                cx.subscribe_in(&note, window, |_, _, e: &InputEvent, _, cx| {
                    if let InputEvent::Change = e {
                        cx.notify();
                    }
                }),
                cx.subscribe_in(&comment, window, |this, _, e: &InputEvent, window, cx| match e {
                    InputEvent::PressEnter { secondary: true, .. } => this.send_review_comment(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                }),
            ];
            self.review_editor = Some(ReviewEditor { id: id.clone(), note, comment, sending: false, changes: None, changes_key: String::new(), _load: None, _subs: subs });
        }
        // Reload when either tip moves (ReviewPanel.changesKey).
        let tip = |name: &str| self.repo.branches.get(name).map(|b| b.target.clone()).unwrap_or_default();
        let key = format!("{}@{}|{}@{}|{}", review.branch, tip(&review.branch), review.base, tip(&review.base), self.repo.remotes.len());
        let e = self.review_editor.as_mut().unwrap();
        if e.changes_key != key {
            e.changes_key = key;
            let dir = self.repo.path.clone();
            let remotes = self.repo.remote_names.clone();
            let preferred = self.cowork.remote.clone().unwrap_or_else(|| "origin".into());
            let (branch, base) = (review.branch.clone(), review.base.clone());
            e._load = Some(cx.spawn(async move |this, cx| {
                let c = cx.background_executor().spawn(async move { branch_changes::branch_changes(&dir, &branch, &base, &remotes, &preferred) }).await;
                this.update(cx, |this, cx| {
                    if let Some(e) = this.review_editor.as_mut().filter(|e| e.id == id) {
                        e.changes = Some(c);
                        cx.notify();
                    }
                })
                .ok();
            }));
        }
    }

    /// Keeps unsent text as drafts, so a selection change doesn't drop it.
    fn close_review_editor(&mut self, cx: &App) {
        self.keep_review_drafts(cx);
        self.review_editor = None;
    }

    fn keep_review_drafts(&mut self, cx: &App) {
        if let Some(e) = self.review_editor.as_ref() {
            let note = e.note.read(cx).value().to_string();
            let comment = e.comment.read(cx).value().to_string();
            let (nk, ck) = (format!("note:{}", e.id), format!("reviews/{}", e.id));
            for (k, v) in [(nk, note), (ck, comment)] {
                if v.trim().is_empty() {
                    self.cowork.drafts.remove(&k);
                } else {
                    self.cowork.drafts.insert(k, v);
                }
            }
        }
    }

    fn send_review_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.review_editor.as_ref() else { return };
        let body = e.comment.read(cx).value().trim().to_string();
        if body.is_empty() {
            return;
        }
        let id = e.id.clone();
        let parent = format!("reviews/{id}");
        let saved = e.comment.read(cx).value().to_string();
        e.comment.update(cx, |s, cx| s.set_value("", window, cx));
        self.cowork.drafts.remove(&parent);
        self.add_comment(
            &parent,
            &body,
            Box::new(move |this, r, window, cx| {
                if r.is_err() {
                    match this.review_editor.as_ref().filter(|e| e.id == id) {
                        Some(e) if e.comment.read(cx).value().is_empty() => e.comment.update(cx, |s, cx| s.set_value(saved, window, cx)),
                        Some(_) => {}
                        None => {
                            this.cowork.drafts.entry(format!("reviews/{id}")).or_insert(saved);
                        }
                    }
                }
            }),
            cx,
        );
    }

    /// ReviewPanel.verdict: the note goes along as a comment; it comes back if the write fails.
    fn send_verdict(&mut self, v: ReviewVerdict, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.review_editor.as_mut() else { return };
        let Some(review) = self.cowork.review(&e.id).cloned() else { return };
        let note = e.note.read(cx).value().to_string();
        if v == ReviewVerdict::Commented && note.trim().is_empty() {
            return;
        }
        e.sending = true;
        e.note.update(cx, |s, cx| s.set_value("", window, cx));
        let id = review.id.clone();
        self.cowork.drafts.remove(&format!("note:{id}"));
        let text = note.clone();
        self.set_verdict(
            v,
            &review,
            &text,
            Box::new(move |this, r, window, cx| {
                if let Some(e) = this.review_editor.as_mut().filter(|e| e.id == id) {
                    e.sending = false;
                    if r.is_err() && e.note.read(cx).value().is_empty() {
                        e.note.update(cx, |s, cx| s.set_value(note, window, cx));
                    }
                } else if r.is_err() && !note.trim().is_empty() {
                    this.cowork.drafts.entry(format!("note:{id}")).or_insert(note);
                }
                cx.notify();
            }),
            cx,
        );
        cx.notify();
    }

    // ------------------------------------------------------------ panel

    /// The inspector in Board and Reviews mode: the selected task or review.
    pub(super) fn cowork_inspector(&self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        match &self.cowork_selection {
            Some(CoworkSelection::Review(id)) => match self.cowork.review(id).cloned() {
                Some(r) => self.review_panel(&r, window, p, cx),
                None => div()
                    .flex()
                    .size_full()
                    .bg(p.content)
                    .child(empty_state(
                        "message-square-check",
                        tr("Review not found"),
                        self.cowork.loaded.then_some(tr("It may have been removed by a teammate.")),
                        p,
                    ))
                    .into_any_element(),
            },
            Some(CoworkSelection::Task(_)) if self.center == CenterMode::Board || self.center == CenterMode::Reviews => self.board_inspector(window, p, cx),
            _ if self.center == CenterMode::Reviews => div()
                .flex()
                .size_full()
                .bg(p.content)
                .child(empty_state("message-square-check", tr("No review selected"), Some(tr("Pick a review request to see its changes and comments.")), p))
                .into_any_element(),
            _ => self.board_inspector(window, p, cx),
        }
    }

    fn review_panel(&self, review: &ReviewRequest, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(e) = self.review_editor.as_ref().filter(|e| e.id == review.id) else { return div().size_full().bg(p.content).into_any_element() };
        let pad = px(m::PANEL_PADDING);
        let me = self.cowork.me.email.to_lowercase();
        let is_requester = review.requester.to_lowercase() == me;
        let my_verdict = review.reviewers.iter().find(|(k, _)| k.to_lowercase() == me).map(|(_, v)| *v);

        // Header: branch → base, verdict, ⋯
        let more = (review.id.clone(), review.branch.clone(), review.status, is_requester);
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
            .child(icon("git-branch", 12., p.secondary))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .min_w_0()
                    .overflow_hidden()
                    .child(text(review.branch.clone(), 12., p.text).font_family(theme::MONO).whitespace_nowrap())
                    .child(icon("arrow-right", 10., p.tertiary))
                    .child(text(review.base.clone(), 12., p.secondary).font_family(theme::MONO).whitespace_nowrap()),
            )
            .child(div().flex_1())
            .child(verdict_chip(review.overall(), p))
            .when(review.status == ReviewStatus::Closed, |d| d.child(closed_chip(p)))
            .child(
                div()
                    .id("review-more")
                    .p(px(3.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(icon("circle-ellipsis", 16., p.secondary))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        let items = review_more_menu(&more.0, &more.1, more.2, more.3);
                        this.open_menu(point(ev.position().x - px(150.), ev.position().y + px(12.)), items, cx);
                    })),
            );

        // Summary
        let handles = self.mention_handles();
        let body = review.body.trim().to_string();
        let requester = self.cowork.person(Some(&review.requester));
        let summary = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(text(review.title.clone(), 17., p.text).font_weight(FontWeight::SEMIBOLD))
            .when(!body.is_empty(), |d| d.child(div().text_size(px(13.)).text_color(p.text).child(super::task_panel::mention_text(&body, &handles, p))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(avatar(requester.as_ref(), 14., p))
                    .child(
                        div()
                            .id("review-requested")
                            .child(
                                text(trf("Requested by %@ · %@", &[&self.mention_name(Some(&review.requester)), &relative_date(review.created)]), 11., p.secondary)
                                    .whitespace_nowrap(),
                            )
                            .tooltip(super::help::help(full_date(review.created), p.dark)),
                    ),
            );

        // Reviewers
        let open = review.status == ReviewStatus::Open;
        let mut reviewers: Vec<(String, ReviewVerdict)> = review.reviewers.iter().map(|(k, v)| (k.clone(), *v)).collect();
        reviewers.sort_by_key(|(e, _)| self.mention_name(Some(e)).to_lowercase());
        let add_candidates: Vec<TeamMember> = self
            .cowork
            .people()
            .into_iter()
            .filter(|m| m.email.to_lowercase() != review.requester.to_lowercase() && !review.reviewers.keys().any(|k| k.to_lowercase() == m.email.to_lowercase()))
            .collect();
        let rid = review.id.clone();
        let mut people = div().flex().flex_col().gap(px(2.)).child(section_header(tr("Reviewers"), Some(review.reviewers.len()), p).when(
            is_requester && open && !add_candidates.is_empty(),
            |d| {
                d.child(
                    div()
                        .id("review-add")
                        .tooltip(super::help::help(tr("Add reviewer"), p.dark))
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .cursor_pointer()
                        .child(icon("plus", 11., p.accent))
                        .child(text(tr("Add"), 11., p.accent).font_weight(FontWeight::MEDIUM))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            let items = add_candidates
                                .iter()
                                .map(|m| {
                                    let (rid, key) = (rid.clone(), m.email.to_lowercase());
                                    MenuItem::new(display_name(m), move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
                                        this.update_review(
                                            &rid,
                                            move |r| {
                                                if !r.reviewers.keys().any(|k| k.to_lowercase() == key) {
                                                    r.reviewers.insert(key.clone(), ReviewVerdict::Requested);
                                                }
                                            },
                                            cx,
                                        )
                                    })
                                })
                                .collect();
                            this.open_menu(point(ev.position().x - px(120.), ev.position().y + px(10.)), items, cx);
                        })),
                )
            },
        ));
        if reviewers.is_empty() {
            people = people.child(div().h(px(m::ROW)).flex().items_center().child(text(tr("Nobody asked yet"), 11., p.secondary)));
        }
        for (email, v) in &reviewers {
            let person = self.cowork.person(Some(email));
            let (rid, key) = (review.id.clone(), email.to_lowercase());
            people = people.child(
                div()
                    .id(SharedString::from(format!("reviewer-{email}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(m::ROW + 4.))
                    .child(avatar(person.as_ref(), 22., p))
                    .child(text(self.mention_name(Some(email)), 13., p.text).whitespace_nowrap())
                    .child(div().flex_1())
                    .child(verdict_chip(*v, p))
                    .when(is_requester, |d| {
                        d.on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                let (rid, key) = (rid.clone(), key.clone());
                                let item = MenuItem::new(tr("Remove Reviewer"), move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
                                    this.update_review(&rid, move |r| r.reviewers.retain(|k, _| k.to_lowercase() != key), cx)
                                });
                                this.open_menu(ev.position, vec![item], cx);
                            }),
                        )
                    }),
            );
        }
        if let Some(tid) = review.task_id.clone() {
            let task = self.cowork.task(&tid).cloned();
            let t2 = tid.clone();
            people = people.child(
                div()
                    .id("review-task")
                    .tooltip(super::help::help(tr("Open task"), p.dark))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(m::ROW + 4.))
                    .mt(px(4.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.show_task(&t2, cx)))
                    .child(div().w(px(32.)).child(text(tr("Task"), 11., p.secondary)))
                    .child(text(tid.clone(), 11., p.secondary).font_family(theme::MONO))
                    .child(
                        div().flex_1().min_w_0().overflow_hidden().child(
                            text(task.as_ref().map(|t| t.title.clone()).unwrap_or_else(|| tr("Not found").into()), 13., if task.is_some() { p.text } else { p.secondary })
                                .whitespace_nowrap()
                                .text_ellipsis(),
                        ),
                    )
                    .when_some(task.as_ref(), |d, t| {
                        let (ic, c) = status_style(t.status);
                        d.child(chip(tr(t.status.title()), Some(ic), c, p))
                    })
                    .child(icon("chevron-right", 11., p.tertiary)),
            );
        }

        // Your review
        let my_review = (open && my_verdict.is_some()).then(|| {
            let note_focused = e.note.focus_handle(cx).is_focused(window);
            let has_note = !e.note.read(cx).value().trim().is_empty();
            let sending = e.sending;
            let (_, approved, _) = verdict_style(ReviewVerdict::Approved, p);
            let (_, changes, _) = verdict_style(ReviewVerdict::ChangesRequested, p);
            let mine = my_verdict.filter(|v| *v != ReviewVerdict::Requested).map(|v| trf("You: %@", &[&verdict_style(v, p).2.to_lowercase()]));
            let tinted = |id: &'static str, title: &'static str, ic: &'static str, c: Rgba| {
                div()
                    .id(id)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .h(px(22.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .bg(alpha(c, 0.15))
                    .cursor_pointer()
                    .hover(move |s| s.bg(alpha(c, 0.24)))
                    .child(icon(ic, 11., p.readable_tint(c)))
                    .child(text(title, 11., p.readable_tint(c)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap())
            };
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(12.))
                .rounded(px(8.))
                .bg(p.card_fill)
                .border_1()
                .border_color(p.card_border)
                .child(section_header(tr("Your review"), None, p).when_some(mine, |d, s| d.child(text(s, 11., p.secondary))))
                .child(editor_box(note_focused, p).px(px(8.)).py(px(4.)).text_size(px(13.)).child(Textarea::new(&e.note)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(sending, |d| d.opacity(0.5))
                        .child(primary_button("verdict-approve", tr("Approve"), Some("check"), approved, p).when(!sending, |d| {
                            d.on_click(cx.listener(|this, _, window, cx| this.send_verdict(ReviewVerdict::Approved, window, cx)))
                        }))
                        .child(tinted("verdict-changes", tr("Request Changes"), "circle-alert", changes).when(!sending, |d| {
                            d.on_click(cx.listener(|this, _, window, cx| this.send_verdict(ReviewVerdict::ChangesRequested, window, cx)))
                        }))
                        .child(neutral_button("verdict-comment", tr("Comment"), p).when(!has_note, |d| d.opacity(0.5)).when(has_note && !sending, |d| {
                            d.on_click(cx.listener(|this, _, window, cx| this.send_verdict(ReviewVerdict::Commented, window, cx)))
                        })),
                )
        });

        // Links
        let local = self.repo.branches.get(&review.branch).map(|b| b.target.clone());
        let remote = self.repo.remote_names.iter().map(|r| format!("{r}/{}", review.branch)).find(|r| self.repo.remotes.contains(r));
        let is_head = self.repo.status.branch.as_deref() == Some(review.branch.as_str());
        let target = e.changes.as_ref().filter(|c| c.error.is_none()).map(|c| c.tip.clone()).or(local.clone());
        let mut links = div().flex().flex_wrap().gap(px(6.));
        let mut any_link = false;
        if let Some(sha) = target.filter(|_| local.is_some() || remote.is_some()) {
            any_link = true;
            links = links.child(neutral_button("review-show", tr("Show in History"), p).on_click(cx.listener(move |this, _, _, cx| this.show_in_history(sha.clone(), cx))));
        }
        if !is_head && (local.is_some() || remote.is_some()) {
            any_link = true;
            let (b, r, has_local, busy) = (review.branch.clone(), remote.clone(), local.is_some(), self.busy);
            links = links.child(neutral_button("review-checkout", tr("Checkout"), p).when(!busy, |d| {
                d.on_click(cx.listener(move |this, _, window, cx| {
                    if has_local {
                        this.checkout_local(b.clone(), window, cx);
                    } else if let Some(r) = r.clone() {
                        this.checkout_remote(r, window, cx);
                    }
                }))
            }));
        }
        // ReviewPanel.links: the host's page for a pull request of this branch.
        if let Some(l) = self.links(None) {
            any_link = true;
            let url = l.new_pull_request_url(&review.branch, Some(&review.base));
            links = links.child(
                neutral_button("review-open-pr", trf("Open %@ on %@", &[&l.pull_request_term(), &l.host]), p)
                    .tooltip(super::help::help(url.clone(), p.dark))
                    .on_click(move |_, _, _| {
                        let _ = crate::external::open(&url);
                    }),
            );
        }

        // Changes
        let mut changes = div().flex().flex_col().gap(px(4.));
        match &e.changes {
            None => {
                changes = changes.child(section_header(tr("Changes"), None, p)).child(div().h(px(m::ROW)).flex().items_center().child(text(tr("Loading…"), 11., p.secondary)));
            }
            Some(c) if c.error.is_some() => {
                changes = changes.child(section_header(tr("Changes"), None, p)).child(text(c.error.clone().unwrap_or_default(), 11., p.secondary));
            }
            Some(c) => {
                changes = changes.child(section_header(tr("Changes"), Some(c.files.len()), p).child(text(trf("since %@", &[&review.base]), 11., p.secondary)));
                if c.files.is_empty() {
                    changes = changes.child(text(trf("No changes between %@ and %@.", &[&review.base, &review.branch]), 11., p.secondary));
                }
                const LIMIT: usize = 300;
                for f in c.files.iter().take(LIMIT) {
                    let target = DiffTarget::Commit { id: c.tip.clone(), parent: Some(c.merge_base.clone()), file: f.clone() };
                    let open = self.open_diff.as_ref().is_some_and(|o| o.target == target);
                    changes = changes.child(self.file_row(f.clone(), target, open, false, p, cx));
                }
                if c.files.len() > LIMIT {
                    changes = changes.child(text(trf("and %lld more files", &[&(c.files.len() - LIMIT)]), 11., p.secondary));
                }
            }
        }

        // Comments
        let comments = self.cowork.comments_on(&review.comment_parent()).to_vec();
        let mut list = div().flex().flex_col().gap(px(m::PANEL_PADDING)).child(section_header(tr("Comments"), Some(comments.len()), p));
        if comments.is_empty() {
            list = list.child(text(tr("No comments yet"), 11., p.secondary));
        }
        for c in &comments {
            list = list.child(self.comment_row(c, &handles, p));
        }

        let separator = || div().h(px(1.)).bg(p.separator);
        let scroll = div().id("review-scroll").flex_1().min_h_0().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .gap(px(m::SECTION_GAP))
                .p(pad)
                .child(summary)
                .child(people)
                .children(my_review)
                .when(any_link, |d| d.child(links))
                .child(separator())
                .child(changes)
                .child(separator())
                .child(list),
        );
        let composer = self.comment_composer("review-comment-send", &e.comment, window, p, cx, |this, window, cx| this.send_review_comment(window, cx));
        div().flex().flex_col().size_full().bg(p.content).child(header).child(scroll).child(composer).into_any_element()
    }
}

/// ReviewerAvatar: avatar with a small verdict-colored dot at the bottom right.
fn reviewer_avatar(person: Option<&TeamMember>, v: ReviewVerdict, p: &Palette) -> Div {
    let c = match v {
        ReviewVerdict::Requested => system_gray(),
        other => verdict_style(other, p).1,
    };
    div().relative().child(avatar(person, 16., p)).child(
        div().absolute().right(px(-2.)).bottom(px(-2.)).size(px(7.)).rounded_full().bg(c).border(px(1.5)).border_color(p.content),
    )
}

fn review_more_menu(id: &str, branch: &str, status: ReviewStatus, is_requester: bool) -> Vec<MenuItem> {
    let (a, b) = (branch.to_string(), id.to_string());
    let copy = vec![
        MenuItem::new(tr("Copy Branch Name"), move |_: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
            cx.write_to_clipboard(ClipboardItem::new_string(a))
        }),
        MenuItem::new(tr("Copy Review ID"), move |_: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
            cx.write_to_clipboard(ClipboardItem::new_string(b))
        }),
    ];
    let mut parts = vec![copy];
    if is_requester {
        let id = id.to_string();
        let (title, next) = if status == ReviewStatus::Open { (tr("Close Review"), ReviewStatus::Closed) } else { (tr("Reopen Review"), ReviewStatus::Open) };
        parts.push(vec![MenuItem::new(title, move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
            this.update_review(&id, move |r| r.status = next, cx)
        })]);
    }
    sections(parts)
}

