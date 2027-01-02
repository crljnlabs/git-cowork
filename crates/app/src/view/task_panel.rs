//! TaskPanel.swift, TaskFields.swift, CommentThread.swift: the inspector for a
//! selected task. Every change is one commit on the cowork ref, so the title
//! saves on Enter or when it loses focus, the description also 4 s after
//! typing stops, never per keystroke.

use git_cowork_core::i18n::{tr, trf};
use std::collections::HashSet;
use std::time::Duration;

use gpui_kit::base::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::cowork::Date;
use git_cowork_core::cowork::models::{CoworkComment, CoworkTask, TaskStatus, TeamMember};
use git_cowork_core::names;

use super::changes::{disabled_button, neutral_button, primary_button};
use super::cowork::{CoworkSelection, display_name};
use super::cowork_parts::{avatar, label_color, status_style};
use super::menu::{MenuItem, sections};
use super::{HistoryView, icon, text};
use crate::theme::{self, Palette, alpha, metrics as m};

const LABEL_WIDTH: f32 = 72.;

/// The text fields of the open task, kept while it stays selected.
pub struct TaskEditor {
    pub id: String,
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    label: Entity<InputState>,
    comment: Entity<TextareaState>,
    /// What this panel last wrote, so a save that fires twice writes once.
    saved_title: String,
    saved_body: String,
    body_save: Option<Task<()>>,
    copied: Option<Task<()>>,
    /// Focus at the last render: leaving a field saves it. (InputState's
    /// Focus/Blur events didn't arrive in a real-input test, so this checks itself.)
    title_focused: bool,
    body_focused: bool,
    _subs: Vec<Subscription>,
}

/// Formatters.full (medium date, short time) in local time: "5. Dec 2026
/// at 04:10" in English as in the Mac's screenshot 03, "05.12.2026, 04:10"
/// in German (what Foundation's de medium style should print; not checked
/// against a German Mac).
pub fn full_date(d: Date) -> String {
    full_date_unix(d.unix() as i64)
}

/// Formatters.full for seconds since 1970.
pub fn full_date_unix(t: i64) -> String {
    use chrono::{Local, TimeZone};
    let format = if git_cowork_core::i18n::german() { "%d.%m.%Y, %H:%M" } else { "%-d. %b %Y at %H:%M" };
    match Local.timestamp_opt(t, 0).single() {
        Some(t) => t.format(format).to_string(),
        None => String::new(),
    }
}

/// The day alone, for seconds since 1970.
pub fn day_unix(t: i64) -> String {
    use chrono::{Local, TimeZone};
    let format = if git_cowork_core::i18n::german() { "%d.%m.%Y" } else { "%-d. %b %Y" };
    Local.timestamp_opt(t, 0).single().map(|t| t.format(format).to_string()).unwrap_or_default()
}

/// "now", "7m ago", … (Formatters.relative).
pub fn relative_date(d: Date) -> String {
    use chrono::{Local, TimeZone};
    let short = Local.timestamp_opt(d.unix() as i64, 0).single().map(|t| t.format("%-d %b %y").to_string()).unwrap_or_default();
    git_cowork_core::git::relative(d.unix() as i64, &short)
}

impl HistoryView {
    /// Keeps `task_editor` on the selected task: builds it for a new
    /// selection, and takes a teammate's edit unless the field is being typed in.
    pub(super) fn sync_task_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = match &self.cowork_selection {
            Some(CoworkSelection::Task(id)) if self.center == super::CenterMode::Board => id.clone(),
            _ => {
                self.close_task_editor(window, cx);
                return;
            }
        };
        let Some(task) = self.cowork.task(&id).cloned() else { return };
        if self.task_editor.as_ref().is_some_and(|e| e.id != id) {
            self.close_task_editor(window, cx);
        }
        if self.task_editor.is_none() {
            self.task_editor = Some(self.new_task_editor(&task, window, cx));
            return;
        }
        let e = self.task_editor.as_mut().unwrap();
        let (title_now, body_now) = (e.title.focus_handle(cx).is_focused(window), e.body.focus_handle(cx).is_focused(window));
        let (left_title, left_body) = (e.title_focused && !title_now, e.body_focused && !body_now);
        e.title_focused = title_now;
        e.body_focused = body_now;
        if left_title {
            self.save_task_title(window, cx);
        }
        if left_body {
            self.save_task_body(cx);
        }
        if left_title || left_body {
            // `task` predates the save; compare again on the next frame.
            cx.notify();
            return;
        }
        let Some(e) = self.task_editor.as_mut() else { return };
        if !title_now && task.title != e.saved_title {
            e.saved_title = task.title.clone();
            let t = task.title.clone();
            e.title.update(cx, |s, cx| s.set_value(t, window, cx));
        }
        if !body_now && e.body_save.is_none() && task.body != e.saved_body {
            e.saved_body = task.body.clone();
            let b = task.body.clone();
            e.body.update(cx, |s, cx| s.set_value(b, window, cx));
        }
    }

    fn new_task_editor(&mut self, task: &CoworkTask, window: &mut Window, cx: &mut Context<Self>) -> TaskEditor {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Task title")).default_value(task.title.clone()));
        let body = cx.new(|cx| TextareaState::new(window, cx).placeholder(tr("Add a description")).auto_grow(4, 24).default_value(task.body.clone()));
        let label = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Add label")));
        let draft = self.cowork.drafts.get(&task.comment_parent()).cloned().unwrap_or_default();
        let comment = cx.new(|cx| TextareaState::new(window, cx).placeholder(tr("Write a comment")).rows(3).default_value(draft));
        let subs = vec![
            cx.subscribe_in(&title, window, |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.save_task_title(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&body, window, |this, _, e: &InputEvent, _, cx| match e {
                InputEvent::Change => this.schedule_body_save(cx),
                InputEvent::Blur => this.save_task_body(cx),
                _ => {}
            }),
            cx.subscribe_in(&label, window, |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { .. } => {
                    let v = this.task_editor.as_ref().map(|e| e.label.read(cx).value().to_string()).unwrap_or_default();
                    this.add_labels(&v, window, cx);
                }
                InputEvent::Focus | InputEvent::Blur | InputEvent::Change => cx.notify(),
            }),
            cx.subscribe_in(&comment, window, |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { secondary: true, .. } => this.send_comment(window, cx),
                InputEvent::Change | InputEvent::Focus | InputEvent::Blur => cx.notify(),
                _ => {}
            }),
        ];
        TaskEditor {
            id: task.id.clone(),
            title,
            body,
            label,
            comment,
            saved_title: task.title.clone(),
            saved_body: task.body.clone(),
            body_save: None,
            title_focused: false,
            body_focused: false,
            copied: None,
            _subs: subs,
        }
    }

    /// Saves what was typed and keeps an unsent comment as a draft.
    pub(super) fn close_task_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.task_editor.is_none() {
            return;
        }
        self.save_task_title(window, cx);
        self.save_task_body(cx);
        if let Some(e) = self.task_editor.take() {
            let draft = e.comment.read(cx).value().to_string();
            let parent = format!("tasks/{}", e.id);
            if draft.trim().is_empty() {
                self.cowork.drafts.remove(&parent);
            } else {
                self.cowork.drafts.insert(parent, draft);
            }
        }
    }

    fn save_task_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.task_editor.as_mut() else { return };
        let raw = e.title.read(cx).value().to_string();
        let t = raw.replace('\n', " ").trim().to_string();
        if t.is_empty() {
            let back = e.saved_title.clone();
            e.title.update(cx, |s, cx| s.set_value(back, window, cx));
            return;
        }
        if t == e.saved_title {
            return;
        }
        e.saved_title = t.clone();
        let id = e.id.clone();
        self.update_task(&id, move |task| task.title = t.clone(), cx);
    }

    fn schedule_body_save(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.task_editor.as_mut() else { return };
        if e.body.read(cx).value() == e.saved_body.as_str() {
            return;
        }
        e.body_save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            this.update(cx, |this, cx| this.save_task_body(cx)).ok();
        }));
        cx.notify();
    }

    fn save_task_body(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.task_editor.as_mut() else { return };
        e.body_save = None;
        let b = e.body.read(cx).value().to_string();
        if b == e.saved_body {
            return;
        }
        e.saved_body = b.clone();
        let id = e.id.clone();
        self.update_task(&id, move |task| task.body = b.clone(), cx);
    }

    /// LabelEditor.add: comma-separated, reusing the spelling of known labels.
    fn add_labels(&mut self, raw: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.task_editor.as_ref() else { return };
        let id = e.id.clone();
        e.label.update(cx, |s, cx| s.set_value("", window, cx));
        let Some(task) = self.cowork.task(&id) else { return };
        let known = self.cowork.all_labels();
        let mut added: Vec<String> = Vec::new();
        for n in raw.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            let taken = task.labels.iter().chain(added.iter()).any(|l| l.to_lowercase() == n.to_lowercase());
            if !taken {
                added.push(known.iter().find(|k| k.to_lowercase() == n.to_lowercase()).cloned().unwrap_or_else(|| n.to_string()));
            }
        }
        if added.is_empty() {
            return;
        }
        self.update_task(
            &id,
            move |t| {
                for n in &added {
                    if !t.labels.iter().any(|l| l.to_lowercase() == n.to_lowercase()) {
                        t.labels.push(n.clone());
                    }
                }
            },
            cx,
        );
    }

    fn send_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.task_editor.as_ref() else { return };
        let body = e.comment.read(cx).value().trim().to_string();
        if body.is_empty() {
            return;
        }
        let parent = format!("tasks/{}", e.id);
        let id = e.id.clone();
        let saved = e.comment.read(cx).value().to_string();
        e.comment.update(cx, |s, cx| s.set_value("", window, cx));
        self.cowork.drafts.remove(&parent);
        self.add_comment(
            &parent,
            &body,
            Box::new(move |this, r, window, cx| {
                // Not written: put the text back so nothing is lost.
                if r.is_err() {
                    match this.task_editor.as_ref().filter(|e| e.id == id) {
                        Some(e) if e.comment.read(cx).value().is_empty() => e.comment.update(cx, |s, cx| s.set_value(saved, window, cx)),
                        Some(_) => {}
                        None => {
                            this.cowork.drafts.entry(format!("tasks/{id}")).or_insert(saved);
                        }
                    }
                }
            }),
            cx,
        );
    }

    pub(super) fn copy_text(&mut self, s: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(s));
        if let Some(e) = self.task_editor.as_mut() {
            e.copied = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(1200)).await;
                this.update(cx, |this, cx| {
                    if let Some(e) = this.task_editor.as_mut() {
                        e.copied = None;
                    }
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
    }

    /// Show in History: the branch's commit, selected in the graph.
    pub(super) fn show_in_history(&mut self, sha: String, cx: &mut Context<Self>) {
        self.center = super::CenterMode::History;
        self.open_diff = None;
        if let Some(i) = self.repo.commits.iter().position(|c| c.id == sha)
            && let Some(r) = self.rows.row_of_commit(i)
        {
            self.select(r, cx);
            self.scroll.scroll_to_item(r, ScrollStrategy::Center);
        }
        cx.notify();
    }

    // ------------------------------------------------------------ render

    pub(super) fn task_panel(&self, id: &str, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(task) = self.cowork.task(id).cloned() else { return div().into_any_element() };
        let Some(e) = self.task_editor.as_ref().filter(|e| e.id == id) else { return div().size_full().bg(p.content).into_any_element() };
        let pad = px(m::PANEL_PADDING);

        let more_id = task.id.clone();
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
            .child(text(task.id.clone(), 11., p.secondary).font_family(theme::MONO).font_weight(FontWeight::MEDIUM))
            .child(div().flex_1())
            .when(e.copied.is_some(), |d| d.child(text(tr("Copied"), 11., p.secondary)))
            .child(
                div()
                    .id("task-more")
                    .tooltip(super::help::help(tr("More"), p.dark))
                    .p(px(3.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(icon("circle-ellipsis", 16., p.secondary))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        let items = this.task_more_menu(&more_id);
                        this.open_menu(point(ev.position().x - px(150.), ev.position().y + px(12.)), items, cx);
                    })),
            );

        let title_focused = e.title.focus_handle(cx).is_focused(window);
        let title = div()
            .text_size(px(17.))
            .font_weight(FontWeight::SEMIBOLD)
            .rounded(px(5.))
            .when(title_focused, |d| d.bg(alpha(p.text, 0.04)))
            .child(Input::new(&e.title));

        let props = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(property_row(tr("Status"), self.status_value(&task, p, cx), p))
            .child(property_row(tr("Assignee"), self.assignee_value(&task, p, cx), p))
            .child(property_row(tr("Labels"), self.labels_value(&task, e, window, p, cx), p))
            .child(property_row(tr("Repos"), self.repos_value(&task, p, cx), p))
            .child(property_row(tr("Branch"), self.branch_value(&task, p, cx), p));

        let body_focused = e.body.focus_handle(cx).is_focused(window);
        let description = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(text(tr("Description"), 11., p.secondary).font_weight(FontWeight::SEMIBOLD))
                    .child(div().flex_1())
                    .when(e.body_save.is_some(), |d| d.child(text(tr("Saving…"), 11., p.tertiary))),
            )
            .child(editor_box(body_focused, p).px(px(8.)).py(px(6.)).text_size(px(13.)).child(Textarea::new(&e.body)))
            .when_some(body_focused.then(|| self.mention_suggestions(&e.body, p, cx)).flatten(), |d, s| d.child(s));

        let author = self.cowork.person(Some(&task.author));
        let author_name = self.mention_name(Some(&task.author));
        let meta = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(avatar(author.as_ref(), 14., p))
                    .child(text(trf("Created by %@ · %@", &[&author_name, &full_date(task.created)]), 11., p.secondary).whitespace_nowrap()),
            )
            .child(
                div()
                    .id("task-updated")
                    .child(text(trf("Updated %@", &[&relative_date(task.updated)]), 11., p.secondary))
                    .tooltip(super::help::help(full_date(task.updated), p.dark)),
            );

        let comments = self.cowork.comments_on(&task.comment_parent()).to_vec();
        let handles = self.mention_handles();
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(m::PANEL_PADDING))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(text(tr("Comments"), 11., p.secondary).font_weight(FontWeight::SEMIBOLD))
                    .child(text(comments.len().to_string(), 11., p.secondary)),
            );
        if comments.is_empty() {
            list = list.child(text(tr("No comments yet"), 11., p.secondary));
        }
        for c in &comments {
            list = list.child(self.comment_row(c, &handles, p));
        }

        let scroll = div()
            .id("task-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(m::SECTION_GAP))
                    .p(pad)
                    .child(title)
                    .child(props)
                    .child(description)
                    .child(meta)
                    .child(div().h(px(1.)).bg(p.separator))
                    .child(list),
            );

        let composer = self.comment_composer("comment-send", &e.comment, window, p, cx, |this, window, cx| this.send_comment(window, cx));

        div().flex().flex_col().size_full().bg(p.content).child(header).child(scroll).child(composer).into_any_element()
    }

    /// CommentComposer: the box pinned under the thread, Ctrl+Enter or the button sends.
    /// MentionSuggestions: people to complete the "@par" at the end of the
    /// text with; picking one completes it. None when no mention is typed.
    pub(super) fn mention_suggestions(&self, state: &Entity<TextareaState>, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        use git_cowork_core::cowork::mention;
        let value = state.read(cx).value().to_string();
        let q = mention::pending_query(&value)?;
        let matches = mention::candidates(q, &self.cowork.people(), 5);
        if matches.is_empty() {
            return None;
        }
        let mut list = div().flex().flex_col().py(px(2.)).rounded(px(6.)).bg(p.control).border_1().border_color(p.separator);
        for (i, person) in matches.into_iter().enumerate() {
            let (st, v, who) = (state.clone(), value.clone(), person.clone());
            list = list.child(
                div()
                    .id(("mention", i))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(24.))
                    .px(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(avatar(Some(&person), 16., p))
                    .child(text(display_name(&person), 11., p.text).flex_none())
                    .child(text(format!("@{}", mention::handle(&person)), 11., p.secondary).min_w_0().truncate())
                    // Mouse down: the field keeps its focus (a click would blur it first).
                    .on_mouse_down(MouseButton::Left, cx.listener(move |_, _, window, cx| {
                        cx.stop_propagation();
                        let done = mention::complete(&v, &who);
                        // The cursor goes after the completed handle, at the end.
                        let line = done.matches('\n').count() as u32;
                        let col = done.rsplit('\n').next().unwrap_or("").encode_utf16().count() as u32;
                        st.update(cx, |s, cx| {
                            s.set_value(done, window, cx);
                            s.set_cursor_position(gpui_kit::base::input::Position::new(line, col), window, cx);
                        });
                        cx.notify();
                    })),
            );
        }
        Some(list)
    }

    pub(super) fn comment_composer(
        &self,
        id: &'static str,
        state: &Entity<TextareaState>,
        window: &mut Window,
        p: &Palette,
        cx: &mut Context<Self>,
        send: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> Div {
        let pad = px(m::PANEL_PADDING);
        let comment_focused = state.focus_handle(cx).is_focused(window);
        let can_send = !state.read(cx).value().trim().is_empty();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .p(pad)
            .border_t_1()
            .border_color(p.separator)
            .when_some(comment_focused.then(|| self.mention_suggestions(state, p, cx)).flatten(), |d, s| d.child(s))
            .child(editor_box(comment_focused, p).h(px(64.)).px(px(8.)).py(px(6.)).text_size(px(13.)).child(Textarea::new(state)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(text(git_cowork_core::shortcuts::labels(tr("Ctrl+Enter to send")), 11., p.tertiary))
                    .child(div().flex_1())
                    .child(if can_send {
                        primary_button(id, tr("Comment"), None, p.accent, p).on_click(cx.listener(move |this, _, window, cx| send(this, window, cx))).into_any_element()
                    } else {
                        disabled_button(id, tr("Comment"), None, p).into_any_element()
                    }),
            )
    }

    fn task_more_menu(&self, id: &str) -> Vec<MenuItem> {
        let Some(t) = self.cowork.task(id).cloned() else { return Vec::new() };
        let (a, b) = (t.id.clone(), format!("{} {}", t.id, t.title));
        let mut copy = vec![
            MenuItem::new(tr("Copy ID"), move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| this.copy_text(a, cx)),
            MenuItem::new(tr("Copy Title"), move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| this.copy_text(b, cx)),
        ];
        if let Some(branch) = t.branch.clone() {
            copy.push(MenuItem::new(tr("Copy Branch Name"), move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
                this.copy_text(branch, cx)
            }));
        }
        let del = t.id.clone();
        sections(vec![
            copy,
            vec![MenuItem::new(tr("Delete Task…"), move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
                this.confirm_delete_task(&del, cx)
            })],
        ])
    }

    fn status_value(&self, task: &CoworkTask, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (ic, c) = status_style(task.status);
        let id = task.id.clone();
        let cur = task.status;
        div()
            .id("task-status")
            .tooltip(super::help::help(tr("Change status"), p.dark))
            .flex()
            .items_center()
            .gap(px(2.))
            .cursor_pointer()
            .child(super::cowork_parts::chip(tr(task.status.title()), Some(ic), c, p))
            .child(icon("chevron-down", 10., p.secondary))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                let items = TaskStatus::ALL
                    .into_iter()
                    .map(|s| {
                        let id = id.clone();
                        if s == cur {
                            MenuItem::disabled(tr(s.title()))
                        } else {
                            MenuItem::new(tr(s.title()), move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
                                this.update_task(&id, move |t| t.status = s, cx)
                            })
                        }
                    })
                    .collect();
                this.open_menu(ev.position(), items, cx);
            }))
            .into_any_element()
    }

    /// displayName(_:in:): "Sam Rivera", "Me (me)", "Unassigned".
    pub(super) fn mention_name(&self, email: Option<&str>) -> String {
        match email.filter(|e| !e.is_empty()) {
            None => tr("Unassigned").into(),
            Some(e) if e.to_lowercase() == self.cowork.me.id() => format!("{}{}", display_name(&self.cowork.me), tr(" (me)")),
            Some(e) => self.cowork.person(Some(e)).map(|m| display_name(&m)).unwrap_or_else(|| e.to_string()),
        }
    }

    fn assignee_value(&self, task: &CoworkTask, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let person = self.cowork.person(task.assignee.as_deref());
        let name = self.mention_name(task.assignee.as_deref());
        let id = task.id.clone();
        let cur = task.assignee.as_deref().map(str::to_lowercase);
        div()
            .id("task-assignee")
            .tooltip(super::help::help(tr("Assign"), p.dark))
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .child(avatar(person.as_ref(), 18., p))
            .child(text(name, 13., if task.assignee.is_none() { p.secondary } else { p.text }).whitespace_nowrap())
            .child(icon("chevron-down", 10., p.secondary))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                let pick = |email: Option<String>, title: String| {
                    let id = id.clone();
                    let same = cur == email.as_deref().map(str::to_lowercase);
                    if same {
                        MenuItem::disabled(title)
                    } else {
                        MenuItem::new(title, move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| this.assign_task(&id, email, cx))
                    }
                };
                let mut first = vec![pick(None, tr("Unassigned").into())];
                let me = this.cowork.me.clone();
                if !me.email.is_empty() {
                    first.push(pick(Some(me.email.clone()), trf("Me (%@)", &[&display_name(&me)])));
                }
                let others = this.cowork.others().into_iter().map(|o| pick(Some(o.email.clone()), display_name(&o))).collect();
                let items = sections(vec![first, others]);
                this.open_menu(ev.position(), items, cx);
            }))
            .into_any_element()
    }

    fn labels_value(&self, task: &CoworkTask, e: &TaskEditor, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut row = div().flex().flex_wrap().items_center().gap(px(4.)).py(px(4.));
        for l in &task.labels {
            let color = label_color(l);
            let fg = p.readable_tint(color);
            let (id, l2) = (task.id.clone(), l.clone());
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(px(m::CHIP))
                    .pl(px(8.))
                    .pr(px(4.))
                    .rounded_full()
                    .bg(alpha(color, 0.15))
                    .child(text(l.clone(), 11., fg).font_weight(FontWeight::MEDIUM))
                    .child(
                        div()
                            .id(SharedString::from(format!("label-x-{l}")))
                            .tooltip(super::help::help(tr("Remove label"), p.dark))
                            .size(px(12.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(alpha(color, 0.25)))
                            .child(icon("x", 9., fg))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let l = l2.clone();
                                this.update_task(&id, move |t| t.labels.retain(|x| x != &l), cx)
                            })),
                    ),
            );
        }
        let focused = e.label.focus_handle(cx).is_focused(window);
        // TaskFields: 84 wide plus Space.m a side; wider when the
        // placeholder needs it (German "Label hinzufügen" in Inter).
        let field = (super::text_width(tr("Add label"), 11., FontWeight::NORMAL, window).ceil() + 4.).max(84.);
        row = row.child(
            div()
                .w(px(field + 16.))
                .h(px(m::CHIP))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded_full()
                .border_1()
                .border_dashed()
                .border_color(if focused { alpha(p.accent, 0.7) } else { p.separator })
                .text_size(px(11.))
                .child(Input::new(&e.label)),
        );
        let mut col = div().flex().flex_col().gap(px(6.)).child(row);
        if focused {
            let q = e.label.read(cx).value().trim().to_lowercase();
            let taken: HashSet<String> = task.labels.iter().map(|l| l.to_lowercase()).collect();
            let hits: Vec<String> = self
                .cowork
                .all_labels()
                .into_iter()
                .filter(|l| !taken.contains(&l.to_lowercase()))
                .filter(|l| q.is_empty() || (l.to_lowercase().starts_with(&q) && l.to_lowercase() != q))
                .take(8)
                .collect();
            if !hits.is_empty() {
                let mut sug = div().flex().flex_wrap().gap(px(4.));
                for h in hits {
                    let h2 = h.clone();
                    sug = sug.child(
                        div()
                            .id(SharedString::from(format!("label-sug-{h}")))
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .h(px(m::CHIP))
                            .px(px(8.))
                            .rounded_full()
                            .bg(alpha(p.text, 0.05))
                            .cursor_pointer()
                            .hover(|s| s.bg(alpha(p.text, 0.10)))
                            .child(icon("plus", 8., p.secondary))
                            .child(text(h, 11., p.secondary))
                            // Mouse down, not click: the field loses focus (and
                            // this row) before a click would land.
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.add_labels(&h2, window, cx))),
                    );
                }
                col = col.child(sug);
            }
        }
        col.into_any_element()
    }

    /// TaskReposRow: the repositories a task belongs to, this one first.
    /// Adding one stores the task there too, so it shows on that
    /// repository's board; removing one takes it off there (the hub keeps
    /// the copies in step).
    fn repos_value(&self, task: &CoworkTask, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(mine) = self.cowork.repo_id.clone() else {
            return text(tr("Needs a remote to share with other repositories"), 11., p.secondary).py(px(4.)).into_any_element();
        };
        let mut repos = vec![mine.clone()];
        repos.extend(task.repos.iter().filter(|r| r.to_lowercase() != mine.to_lowercase()).cloned());
        let gray = super::cowork_parts::system_gray();
        let fg = p.readable_tint(gray);
        let mut row = div().flex().flex_wrap().items_center().gap(px(4.)).py(px(4.));
        for (ix, r) in repos.iter().enumerate() {
            let name = git_cowork_core::cowork::mirror::repo_name(r);
            let tip = super::help::help(r.clone(), p.dark);
            if ix == 0 {
                row = row.child(super::cowork_parts::chip(name, Some("folder"), gray, p).id(("task-repo", ix)).tooltip(tip));
                continue;
            }
            let (id, r2) = (task.id.clone(), r.to_lowercase());
            row = row.child(
                div()
                    .id(("task-repo", ix))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(px(m::CHIP))
                    .pl(px(8.))
                    .pr(px(4.))
                    .rounded_full()
                    .bg(alpha(gray, 0.15))
                    .tooltip(tip)
                    .child(icon("folder", 9., fg))
                    .child(text(name, 11., fg).font_weight(FontWeight::MEDIUM).whitespace_nowrap())
                    .child(
                        div()
                            .id(("task-repo-x", ix))
                            .size(px(14.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(alpha(p.text, 0.14)))
                            .tooltip(super::help::help(tr("Remove from this repository's board"), p.dark))
                            .child(icon("x", 8., fg))
                            // Never empties the list: the task stays here, now only here.
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let r = r2.clone();
                                this.update_task(&id, move |t| t.repos.retain(|x| x.to_lowercase() != r), cx)
                            })),
                    ),
            );
        }
        // AddChipLabel: a round chip of the same height, dashed like "Add label", filled while hovered.
        let taken: HashSet<String> = repos.iter().map(|r| r.to_lowercase()).collect();
        let id = task.id.clone();
        row = row.child(
            div()
                .id("task-repo-add")
                .size(px(m::CHIP))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_dashed()
                .border_color(p.separator)
                .cursor_pointer()
                .hover(|s| s.bg(alpha(p.text, 0.10)).border_color(p.separator))
                .tooltip(super::help::help(tr("Also show this task on another repository's board"), p.dark))
                .child(icon("plus", 9., p.secondary))
                .on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| {
                    let (at, taken, id, mine) = (ev.position(), taken.clone(), id.clone(), mine.clone());
                    // The list is read again first, as the Mac does when the row appears.
                    cx.spawn(async move |this, cx| {
                        super::hub::refresh_known(cx).await;
                        this.update(cx, |this, cx| {
                            let known = cx.try_global::<super::hub::CoworkHub>().map(|h| h.known.clone()).unwrap_or_default();
                            let mut items: Vec<MenuItem> = known
                                .into_iter()
                                .filter(|k| !taken.contains(&k.id))
                                .map(|k| {
                                    let (id, mine, add) = (id.clone(), mine.clone(), k.id.clone());
                                    MenuItem::new(k.name(), move |this, _, cx| {
                                        this.update_task(
                                            &id,
                                            move |t| {
                                                if !t.repos.iter().any(|r| r.to_lowercase() == mine.to_lowercase()) {
                                                    t.repos.insert(0, mine.clone());
                                                }
                                                if !t.repos.iter().any(|r| r.to_lowercase() == add.to_lowercase()) {
                                                    t.repos.push(add.clone());
                                                }
                                            },
                                            cx,
                                        )
                                    })
                                    .help(k.path.to_string_lossy().into_owned())
                                })
                                .collect();
                            if items.is_empty() {
                                items.push(MenuItem::disabled(tr("Open another repository to add it here")));
                            }
                            this.open_menu(at, items, cx);
                        })
                        .ok();
                    })
                    .detach();
                })),
        );
        row.into_any_element()
    }

    fn branch_value(&self, task: &CoworkTask, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.busy;
        // The branch name comes from the task file: only a valid name is used.
        let Some(branch) = names::linked_branch(task).map(str::to_string) else {
            let locals = self.repo.locals.clone();
            let id = task.id.clone();
            let (start_id, wt_id) = (id.clone(), id.clone());
            let made = git_cowork_core::names::task_branch(task);
            return div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .py(px(4.))
                .child(super::changes::primary_button("task-start", tr("Start Task"), Some("play"), p.accent, p).tooltip(super::help::help(trf("Check out %@ here (created if needed), then link it", &[&made]), p.dark)).when(!busy, |d| {
                    d.on_click(cx.listener(move |this, _, window, cx| this.start_task_here(start_id.clone(), window, cx)))
                }))
                .child(neutral_button("task-start-wt", tr("In New Worktree"), p).tooltip(super::help::help(trf("Create %@ in its own folder and open it in a new tab, e.g. for an agent", &[&made]), p.dark)).when(!busy, |d| {
                    d.on_click(cx.listener(move |this, _, window, cx| this.start_task_in_worktree(wt_id.clone(), window, cx)))
                }))
                .child(
                    neutral_button("link-branch", tr("Link Branch ▾"), p).tooltip(super::help::help(tr("Link an existing local branch"), p.dark)).when(!busy && !locals.is_empty(), |d| {
                        d.on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            let items = locals
                                .iter()
                                .map(|b| {
                                    let (id, b) = (id.clone(), b.clone());
                                    MenuItem::new(b.clone(), move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
                                        this.update_task(&id, move |t| t.branch = Some(b.clone()), cx)
                                    })
                                })
                                .collect();
                            this.open_menu(ev.position(), items, cx);
                        }))
                    }),
                )
                .into_any_element();
        };
        let is_head = self.repo.status.branch.as_deref() == Some(branch.as_str());
        let local = self.repo.branches.get(&branch).map(|b| b.target.clone());
        let remote = self.repo.remote_names.iter().map(|r| format!("{r}/{branch}")).find(|r| self.repo.remotes.contains(r));
        let found = local.is_some() || remote.is_some();
        let worktree = self.repo.worktrees.iter().find(|w| w.holds(branch.as_str()) && w.path != self.repo.path).map(|w| w.path.clone());
        let id = task.id.clone();
        let line = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .min_w_0()
            .child(icon(if is_head { "check" } else { "git-branch" }, 11., if is_head { p.accent } else { p.secondary }))
            .child(div().min_w_0().overflow_hidden().child(text(branch.clone(), 12., p.text).font_family(theme::MONO).whitespace_nowrap()))
            .when(!found, |d| {
                d.child(
                    div()
                        .id("task-branch-missing")
                        .child(text(tr("not found"), 11., p.modified))
                        .tooltip(super::help::help(tr("No local or remote branch with this name. Fetch, or link another branch."), p.dark)),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .id("unlink-branch")
                    .tooltip(super::help::help(tr("Unlink branch"), p.dark))
                    .p(px(3.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(icon("x", 11., p.secondary))
                    .on_click(cx.listener(move |this, _, _, cx| this.update_task(&id, |t| t.branch = None, cx))),
            );
        let mut buttons = div().flex().flex_wrap().gap(px(6.));
        if found && !is_head {
            let b = branch.clone();
            let r = remote.clone();
            let has_local = local.is_some();
            buttons = buttons.child(neutral_button("task-checkout", tr("Checkout"), p).when(!busy, |d| {
                d.on_click(cx.listener(move |this, _, window, cx| {
                    if has_local {
                        this.checkout_local(b.clone(), window, cx);
                    } else if let Some(r) = r.clone() {
                        this.checkout_remote(r, window, cx);
                    }
                }))
            }));
        }
        let target = local.clone().or_else(|| {
            remote.as_ref().and_then(|r| self.repo.commits.iter().find(|c| c.badges.iter().any(|b| &b.name == r)).map(|c| c.id.clone()))
        });
        if let Some(sha) = target {
            buttons = buttons.child(
                neutral_button("task-show", tr("Show in History"), p).on_click(cx.listener(move |this, _, _, cx| this.show_in_history(sha.clone(), cx))),
            );
        }
        let any_worktree = self.repo.worktrees.iter().any(|w| w.holds(branch.as_str()));
        if let Some(path) = worktree {
            buttons = buttons.child(
                neutral_button("task-open-wt", tr("Open Worktree"), p).on_click(cx.listener(move |this, _, _, cx| this.open_in_tab(path.clone(), cx))),
            );
        } else if found && !any_worktree {
            let wt_id = task.id.clone();
            buttons = buttons.child(neutral_button("task-new-wt", tr("Open in New Worktree"), p).tooltip(super::help::help(trf("Check out %@ in its own folder and open it in a new tab", &[&branch]), p.dark)).when(!busy, |d| {
                d.on_click(cx.listener(move |this, _, window, cx| this.start_task_in_worktree(wt_id.clone(), window, cx)))
            }));
        }
        if found {
            let b = branch.clone();
            buttons = buttons.child(neutral_button("task-request-review", tr("Request Review…"), p).on_click(cx.listener(move |this, _, window, cx| {
                this.request_review_sheet(b.clone(), window, cx)
            })));
        }
        div().flex().flex_col().gap(px(6.)).py(px(4.)).min_w_0().child(line).child(buttons).into_any_element()
    }

    /// Lowercased handles of people, for @mention highlighting.
    pub(super) fn mention_handles(&self) -> HashSet<String> {
        self.cowork
            .people()
            .iter()
            .map(|m| if m.handle.is_empty() { m.email.split('@').next().unwrap_or("").to_lowercase() } else { m.handle.to_lowercase() })
            .collect()
    }

    pub(super) fn comment_row(&self, c: &CoworkComment, handles: &HashSet<String>, p: &Palette) -> AnyElement {
        let person: Option<TeamMember> = self.cowork.person(Some(&c.author));
        let name = person.as_ref().map(display_name).unwrap_or_else(|| c.author_name.clone());
        div()
            .flex()
            .items_start()
            .gap(px(8.))
            .child(avatar(person.as_ref(), 22., p))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(4.))
                            .child(text(name, 13., p.text).font_weight(FontWeight::SEMIBOLD))
                            // CommentThread: the full date on hover.
                            .child(
                                div()
                                    .id(SharedString::from(format!("comment-date-{}", c.id)))
                                    .child(text(relative_date(c.created), 11., p.secondary))
                                    .tooltip(super::help::help(full_date(c.created), p.dark)),
                            ),
                    )
                    .child(div().text_size(px(13.)).text_color(p.text).child(mention_text(&c.body, handles, p))),
            )
            .into_any_element()
    }
}

/// PropertyRow: a fixed-width grey label, then the value.
pub(super) fn property_row(label: &'static str, value: AnyElement, p: &Palette) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(8.))
        .min_h(px(m::ROW))
        .child(div().w(px(LABEL_WIDTH)).flex_none().h(px(m::ROW)).flex().items_center().child(text(label, 11., p.secondary)))
        .child(div().flex_1().min_w_0().min_h(px(m::ROW)).flex().items_center().child(value))
}

/// EditorBox: rounded field background, accent ring while focused.
pub fn editor_box(focused: bool, p: &Palette) -> Div {
    div()
        .rounded(px(6.))
        .bg(p.content)
        // Typed text inherits its color (see sheets::field).
        .text_color(p.text)
        .border(px(if focused { 2. } else { 1. }))
        .border_color(if focused { alpha(p.accent, 0.8) } else { p.separator })
}

/// MentionText: @handles of known people in the accent color, semibold.
pub(super) fn mention_text(s: &str, handles: &HashSet<String>, p: &Palette) -> StyledText {
    let is_word = |c: char| c.is_alphanumeric() || c == '.' || c == '_';
    let mut highlights = Vec::new();
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (start, c) = chars[i];
        let prev_ok = i == 0 || !is_word(chars[i - 1].1);
        if c == '@' && prev_ok {
            let mut j = i + 1;
            while j < chars.len() && (is_word(chars[j].1) || chars[j].1 == '-') {
                j += 1;
            }
            let mut end = j;
            while end > i + 1 && matches!(chars[end - 1].1, '.' | '-') {
                end -= 1;
            }
            let byte_end = chars.get(end).map(|x| x.0).unwrap_or(s.len());
            let handle = &s[start + 1..byte_end];
            if !handle.is_empty() && handles.contains(&handle.to_lowercase()) {
                highlights.push((
                    start..byte_end,
                    HighlightStyle { color: Some(p.accent.into()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() },
                ));
            }
            i = j.max(i + 1);
            continue;
        }
        i += 1;
    }
    StyledText::new(SharedString::from(s.to_string())).with_highlights(highlights)
}
