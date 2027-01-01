//! Pieces shared by the commit and stash panels (CommitInfo.swift:
//! MessageCard, AuthorBlock; FileRows.swift: ChangeSummary) and the overlay
//! for confirmations (RepoModel.confirmation, shown as an alert on the Mac).

use git_cowork_core::i18n::{tr, trf};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::{git, log};
use git_cowork_core::status::{ChangeCounts, FileChange, FileStatus};

use super::changes::{DiffTarget, neutral_button, primary_button};
use super::{HistoryView, icon, text};
use crate::theme::{self, Palette, alpha, metrics as m};

/// MessageCard: the subject in large type (InspectorStyle.subjectFont, 17
/// semibold) and the body below it, as plain text with no box; scrolls
/// past InspectorStyle.messageMaxHeight (220).
pub fn message_card(subject: String, body: Option<String>, p: &Palette) -> Stateful<Div> {
    div()
        .id("message-card")
        .flex()
        .flex_col()
        .gap(px(8.))
        .max_h(px(220.))
        .overflow_y_scroll()
        // Line heights of the system font at 17 and 13 (01-history).
        .child(text(subject, 17., p.text).font_weight(FontWeight::SEMIBOLD).line_height(px(21.)))
        .when_some(body.filter(|b| !b.is_empty()), |d, b| d.child(text(b, 13., p.secondary).line_height(px(16.))))
}

/// AuthorBlock: avatar with initials, name, "parent: abc1234" (or the
/// parents of a merge), "authored …" and, when someone else committed it,
/// "committed by …". The name and dates show the author's email on hover.
/// Linux addition: the author's profile picture instead of the initials.
pub fn author_block(name: &str, email: &str, stamp: &str, committed: Option<String>, parents: Option<AnyElement>, p: &Palette) -> Div {
    let avatar_c = theme::person(email);
    let letters = git::initials(name);
    // HStack(alignment: .top, spacing: Space.m), InspectorStyle.avatarSize 40.
    div()
        .flex()
        .items_start()
        .gap(px(8.))
        .child(crate::avatars::over(
            div()
                .size(px(40.))
                .flex_none()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center(),
            avatar_c,
            move || text(letters.clone(), 16., theme::readable_text(avatar_c)).font_weight(FontWeight::SEMIBOLD).into_any_element(),
            email,
            40.,
            p,
        ))
        .child(
            div()
                .id("author-names")
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .tooltip(super::help::help(email.to_string(), p.dark))
                // AuthorBlock: VStack(spacing: 2) of body and small text, at
                // their line heights (GPUI's default is much taller).
                .child(text(name.to_string(), 13., p.text).font_weight(FontWeight::SEMIBOLD).line_height(px(16.)).min_w_0().truncate())
                .gap(px(2.))
                .child(text(trf("authored %@", &[&stamp]), 11., p.secondary).line_height(px(14.)).whitespace_nowrap())
                .when_some(committed, |d, c| d.child(text(c, 11., p.tertiary).line_height(px(14.)))),
        )
        .children(parents)
}

/// CoAuthorList: "Co-authors" and a wrapping row of small avatars with
/// names, the email on hover.
pub fn co_author_list(authors: &[git_cowork_core::commit_text::CoAuthor], p: &Palette) -> Div {
    div().flex().flex_col().gap(px(4.)).child(text(tr("Co-authors"), 11., p.secondary).font_weight(FontWeight::SEMIBOLD)).child(
        div().flex().flex_wrap().gap(px(8.)).children(authors.iter().enumerate().map(|(i, a)| {
            let c = theme::person(&a.email);
            let letters = git::initials(&a.name);
            div()
                .id(("co-author", i))
                .flex()
                .items_center()
                .gap(px(4.))
                .tooltip(super::help::help(a.email.clone(), p.dark))
                .child(crate::avatars::over(
                    div()
                        .size(px(18.))
                        .flex_none()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center(),
                    c,
                    move || text(letters.clone(), 8., theme::readable_text(c)).font_weight(FontWeight::SEMIBOLD).into_any_element(),
                    &a.email,
                    18.,
                    p,
                ))
                .child(text(a.name.clone(), 11., p.text).whitespace_nowrap())
        })),
    )
}

impl HistoryView {
    /// AuthorBlock's "parent:" / "parents:" with a link per parent that
    /// selects it in the history.
    pub(super) fn parent_links(&self, parents: &[String], p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if parents.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_none()
                .items_start()
                .gap(px(4.))
                // AuthorBlock: small text, the SHAs stacked with spacing 2 at
                // their line height.
                .child(text(if parents.len() > 1 { tr("parents:") } else { tr("parent:") }, 11., p.secondary).line_height(px(14.)))
                .child(div().flex().flex_col().items_end().gap(px(2.)).children(parents.iter().enumerate().map(|(i, sha)| {
                    let id = sha.clone();
                    div()
                        .id(("parent-link", i))
                        .cursor_pointer()
                        .child(text(sha[..7.min(sha.len())].to_string(), 11., p.accent).font_family(theme::MONO).line_height(px(14.)))
                        .tooltip(super::help::help(trf("Show parent %@", &[sha]), p.dark))
                        .on_click(cx.listener(move |this, _, _, cx| this.show_in_history(id.clone(), cx)))
                })))
                .into_any_element(),
        )
    }
}

/// ChangeSummary: "✎ 2 modified  + 1 added".
pub fn change_summary(files: &[FileChange], p: &Palette) -> Div {
    let mut row = div().flex().items_center().gap(px(12.)).flex_1().min_w_0();
    if files.is_empty() {
        return row.child(text(tr("No file changes"), 11., p.secondary));
    }
    for (st, n) in ChangeCounts::new(files).groups() {
        let (ic, col) = p.status(st);
        let label = match st {
            FileStatus::Conflicted => tr("conflicted"),
            FileStatus::Added => tr("added"),
            FileStatus::Deleted => tr("deleted"),
            FileStatus::Renamed => tr("renamed"),
            _ => tr("modified"),
        };
        row = row.child(div().flex().items_center().gap(px(4.)).child(icon(ic, 11., col)).child(text(format!("{n} {label}"), 11., p.secondary)));
    }
    row
}

/// The bar above a file list: summary left, sort and Path | Tree right
/// (subheaderHeight 34, a Divider above and below). No background of its
/// own, so the panel's shows, as on git-cowork.
pub fn files_header(files: &[FileChange], controls: Div, p: &Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(34. + 2.))
        .bg(p.panel_header)
        .px(px(m::PANEL_PADDING))
        .border_t_1()
        .border_b_1()
        .border_color(p.separator)
        .child(change_summary(files, p))
        .child(controls)
}

impl HistoryView {
    /// Read-only file rows of a commit or stash; click one for its diff.
    pub(super) fn file_list(
        &self,
        id: &'static str,
        files: Vec<FileChange>,
        target: impl Fn(&FileChange) -> DiffTarget,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let rows = self.file_rows(&files, id, false, target, p, cx);
        div().id(id).flex().flex_col().flex_1().min_h_0().overflow_y_scroll().px(px(m::PANEL_PADDING)).py(px(4.)).children(rows)
    }
}

/// What an alert button runs.
pub type AlertAction = Box<dyn FnOnce(&mut HistoryView, &mut Window, &mut Context<HistoryView>)>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Closes the alert (Cancel, OK).
    Cancel,
    /// A plain extra choice.
    Normal,
    /// The default: blue, Enter runs it.
    Primary,
    /// The default when it can lose something: red.
    Destructive,
}

pub struct AlertButton {
    pub title: String,
    pub role: Role,
    pub action: Option<AlertAction>,
}

impl AlertButton {
    pub fn new(title: impl Into<String>, role: Role, action: impl FnOnce(&mut HistoryView, &mut Window, &mut Context<HistoryView>) + 'static) -> Self {
        AlertButton { title: title.into(), role, action: Some(Box::new(action)) }
    }
    pub fn cancel(title: impl Into<String>) -> Self {
        AlertButton { title: title.into(), role: Role::Cancel, action: None }
    }
}

/// A pending alert: RepoModel.confirmation, .alert and .problem on the Mac.
pub struct Confirm {
    pub title: String,
    pub message: String,
    /// git's command and output, behind "Details from git".
    pub details: Option<(Option<String>, String)>,
    pub show_details: bool,
    /// ProblemSheet: a failed action, with an icon (info or warning).
    pub problem: Option<bool>,
    /// Left to right.
    pub buttons: Vec<AlertButton>,
}

impl HistoryView {
    /// "Are you sure?": Cancel and a red button.
    pub(super) fn ask(
        &mut self,
        title: String,
        message: String,
        confirm_title: impl Into<String>,
        action: impl FnOnce(&mut HistoryView, &mut Window, &mut Context<HistoryView>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.alert(title, message, None, vec![AlertButton::cancel(tr("Cancel")), AlertButton::new(confirm_title, Role::Destructive, action)], cx);
    }

    pub(super) fn alert(&mut self, title: String, message: String, details: Option<(Option<String>, String)>, buttons: Vec<AlertButton>, cx: &mut Context<Self>) {
        self.confirm = Some(Confirm { title, message, details, show_details: false, problem: None, buttons });
        cx.notify();
    }

    /// ProblemSheet: Cancel (or OK without actions) and the actions.
    pub(super) fn problem(
        &mut self,
        title: String,
        message: String,
        info: bool,
        details: Option<(Option<String>, String)>,
        actions: Vec<AlertButton>,
        cx: &mut Context<Self>,
    ) {
        let mut buttons = vec![AlertButton::cancel(if actions.is_empty() { "OK" } else { tr("Cancel") })];
        buttons.extend(actions);
        self.confirm = Some(Confirm { title, message, details, show_details: false, problem: Some(info), buttons });
        cx.notify();
    }

    /// Just a message with OK.
    pub(super) fn inform(&mut self, title: String, message: String, cx: &mut Context<Self>) {
        self.alert(title, message, None, vec![AlertButton::cancel("OK")], cx);
    }

    /// Enter: the default button, or close when there is none. In an alert
    /// that's the last primary or destructive one; in a problem sheet only a
    /// primary action is the default (a destructive one needs a click).
    pub(super) fn confirm_yes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.confirm.as_ref() else { return };
        let ix = if c.problem.is_some() {
            c.buttons.iter().rposition(|b| b.role == Role::Primary)
        } else {
            c.buttons.iter().rposition(|b| matches!(b.role, Role::Primary | Role::Destructive))
        };
        match ix {
            Some(ix) => self.press(ix, window, cx),
            None => self.confirm_no(window, cx),
        }
    }

    pub(super) fn confirm_no(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut c) = self.confirm.take() {
            // A Cancel button with an action (a follow-up alert) runs it
            // on Escape too.
            if let Some(action) = c.buttons.iter_mut().find(|b| b.role == Role::Cancel).and_then(|b| b.action.take()) {
                action(self, window, cx);
            }
            cx.notify();
        }
    }

    fn press(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut c) = self.confirm.take() else { return };
        if let Some(action) = c.buttons.get_mut(ix).and_then(|b| b.action.take()) {
            action(self, window, cx);
        }
        cx.notify();
    }

    /// Alert over a dimmed window: title, message, details, buttons.
    pub(super) fn confirm_overlay(&self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.confirm.as_ref()?;
        let problem = c.problem;
        let card_w = if problem.is_some() { 520. } else if c.buttons.len() > 2 { 420. } else { 320. };
        let padding = if problem.is_some() { 24. } else { 18. };
        // As NSAlert lays out RepoView's .alert: the buttons side by side
        // while they fit, else one under the other at full width, the
        // default on top and Cancel at the bottom. Side by side, long
        // titles ran out of the card on the left and hid Cancel.
        let button_w = |title: &str, weight: FontWeight| super::text_width(title, 11., weight, window) + 2. * 10. + 2.;
        let weight = |role: Role| if matches!(role, Role::Cancel | Role::Normal) { FontWeight::MEDIUM } else { FontWeight::SEMIBOLD };
        let mut need = c.buttons.iter().map(|b| button_w(&b.title, weight(b.role)) + 8.).sum::<f32>() - 8.;
        if problem.is_some() {
            need += button_w(tr("Command Log"), FontWeight::MEDIUM) + 8.;
        }
        let stacked = need > card_w - 2. * padding - 2.;
        let log_button = |cx: &mut Context<Self>| {
            neutral_button("alert-log", tr("Command Log"), p).on_click(cx.listener(|this, _, _, cx| {
                this.confirm = None;
                super::change_panels(|s| s.log_visible = true, cx);
                cx.notify();
            }))
        };
        // To pass on: what the sheet says and every command of the action,
        // the app's own checks too. The sheet stays.
        let copy_button = |cx: &mut Context<Self>| {
            let (ic, help) = if self.log_copied.is_some() { ("check", tr("Copied")) } else { ("copy", tr("Copy this message and the commands that were run")) };
            div().id("alert-copy").flex_none().p(px(4.)).rounded(px(5.)).cursor_pointer().hover(|d| d.bg(p.hover)).tooltip(super::help::help(help, p.dark)).child(icon(ic, 14., p.secondary)).on_click(cx.listener(|this, _, _, cx| {
                let Some(c) = this.confirm.as_ref() else { return };
                let (before, after) = this.last_action;
                let ran: Vec<_> = log::all_entries().into_iter().filter(|e| e.id > before && e.id <= after && e.directory == this.repo.path).collect();
                let parts = [c.title.clone(), c.message.clone(), log::transcript(&ran)];
                this.copy_log(parts.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n"), cx);
            }))
        };
        let top = if problem.is_some() { 0. } else { 8. };
        let mut row = if stacked {
            div().flex().flex_col().gap(px(8.)).pt(px(top))
        } else {
            div().flex().justify_end().items_center().gap(px(8.)).pt(px(top))
        };
        if problem.is_some() && !stacked {
            row = row.child(log_button(cx)).child(div().flex_1());
        }
        let order: Vec<usize> = if stacked { (0..c.buttons.len()).rev().collect() } else { (0..c.buttons.len()).collect() };
        for ix in order {
            let b = &c.buttons[ix];
            let id = SharedString::from(format!("alert-button-{ix}"));
            let el = match b.role {
                Role::Cancel | Role::Normal => neutral_button(id, b.title.clone(), p),
                Role::Primary => primary_button(id, b.title.clone(), None, p.accent, p),
                Role::Destructive => primary_button(id, b.title.clone(), None, p.deleted, p),
            };
            let el = if stacked { el.w_full().justify_center() } else { el };
            row = row.child(el.on_click(cx.listener(move |this, _, window, cx| this.press(ix, window, cx))));
        }
        if problem.is_some() && stacked {
            row = row.child(log_button(cx).w_full().justify_center());
        }
        let details = c.details.as_ref().map(|(command, output)| {
            let open = c.show_details;
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .id("alert-details")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .cursor_pointer()
                        .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., p.secondary))
                        .child(text(tr("Details from git"), 11., p.secondary))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(c) = this.confirm.as_mut() {
                                c.show_details = !c.show_details;
                            }
                            cx.notify();
                        })),
                )
                .when(open, |d| d.child(terminal_output(command.as_deref(), output)))
        });
        let head = div()
            .flex()
            .flex_col()
            .gap(px(if problem.is_some() { 4. } else { 8. }))
            .flex_1()
            .min_w_0()
            .child(text(c.title.clone(), if problem.is_some() { 15. } else { 13. }, p.text).font_weight(FontWeight::SEMIBOLD))
            .when(!c.message.is_empty(), |d| {
                d.child(text(c.message.clone(), if problem.is_some() { 13. } else { 11. }, p.secondary).line_height(px(if problem.is_some() { 17. } else { 15. })))
            });
        let card = div()
            .id("confirm-card")
            .w(px(card_w))
            .flex()
            .flex_col()
            .gap(px(if problem.is_some() { 12. } else { 8. }))
            .p(px(padding))
            .rounded(px(12.))
            .bg(p.content)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(match problem {
                Some(info) => div()
                    .flex()
                    .items_start()
                    .gap(px(12.))
                    .child(icon(if info { "info" } else { "triangle-alert" }, 26., if info { p.accent } else { p.modified }))
                    .child(head)
                    .child(copy_button(cx)),
                None => head,
            })
            .children(details)
            .child(row);
        Some(
            div()
                .id("confirm-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(alpha(theme::rgb(0., 0., 0.), 0.25))
                .on_click(cx.listener(|this, _, window, cx| this.confirm_no(window, cx)))
                .child(card)
                .into_any_element(),
        )
    }
}

/// TerminalOutput: git's output the way a terminal shows it, dark,
/// monospaced, the command after a green prompt, errors red, hints dimmed.
fn terminal_output(command: Option<&str>, output: &str) -> AnyElement {
    let c = |r: f32, g: f32, b: f32| theme::rgb(r, g, b);
    let (bg, fg, cmd, prompt, err, warn, hint) =
        (c(0.11, 0.11, 0.12), c(0.86, 0.86, 0.86), c(1., 1., 1.), c(0.45, 0.85, 0.45), c(1.0, 0.42, 0.40), c(0.98, 0.78, 0.35), c(0.55, 0.55, 0.58));
    let mut all = String::new();
    let mut runs: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    let mut push = |all: &mut String, s: &str, color: Rgba| {
        let start = all.len();
        all.push_str(s);
        runs.push((start..all.len(), HighlightStyle { color: Some(color.into()), ..Default::default() }));
    };
    if let Some(command) = command {
        push(&mut all, "$ ", prompt);
        push(&mut all, &format!("{command}\n"), cmd);
    }
    for line in output.trim_end().split('\n') {
        let lower = line.to_lowercase();
        let color = if lower.starts_with("error") || lower.starts_with("fatal") || lower.contains("[rejected]") {
            err
        } else if lower.starts_with("hint") {
            hint
        } else if lower.starts_with("warning") {
            warn
        } else {
            fg
        };
        push(&mut all, &format!("{line}\n"), color);
    }
    let all = all.trim_end().to_string();
    let len = all.len();
    let runs: Vec<_> = runs.into_iter().filter(|(r, _)| r.start < len).map(|(r, h)| (r.start..r.end.min(len), h)).collect();
    div()
        .id("terminal-output")
        .max_h(px(220.))
        .overflow_y_scroll()
        .p(px(8.))
        .rounded(px(6.))
        .bg(bg)
        .text_size(px(11.))
        .line_height(px(15.))
        .font_family(theme::MONO)
        .text_color(fg)
        .child(StyledText::new(all).with_highlights(runs))
        .into_any_element()
}
