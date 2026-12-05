//! Pieces shared by the commit and stash panels (CommitInfo.swift:
//! MessageCard, AuthorBlock; FileRows.swift: ChangeSummary) and the overlay
//! for confirmations (RepoModel.confirmation, shown as an alert on the Mac).

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::git;
use git_cowork_core::status::{ChangeCounts, FileChange, FileStatus};

use super::changes::{DiffTarget, neutral_button, primary_button};
use super::{HistoryView, icon, text};
use crate::theme::{self, Palette, alpha, metrics as m};

/// MessageCard: subject in bold, body below, on a soft card.
pub fn message_card(subject: String, body: Option<String>, p: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .p(px(10.))
        .rounded(px(8.))
        .bg(p.card_fill)
        .border_1()
        .border_color(p.card_border)
        .child(text(subject, 15., p.text).font_weight(FontWeight::SEMIBOLD))
        .when_some(body.filter(|b| !b.is_empty()), |d, b| d.child(text(b, 12., p.secondary).line_height(px(17.))))
}

/// AuthorBlock: avatar with initials, name, "parent: abc1234", "authored …".
pub fn author_block(name: &str, email: &str, stamp: &str, parent: Option<&str>, p: &Palette) -> Div {
    let avatar_c = theme::person(email);
    div()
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
                .child(text(git::initials(name), 14., theme::readable_text(avatar_c)).font_weight(FontWeight::SEMIBOLD)),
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
                        .child(text(name.to_string(), 13., p.text).font_weight(FontWeight::SEMIBOLD).flex_1().min_w_0().truncate())
                        .children(parent.map(|parent| {
                            div()
                                .flex()
                                .flex_none()
                                .gap(px(4.))
                                .child(text("parent:", 12., p.secondary))
                                .child(text(parent[..7.min(parent.len())].to_string(), 12., p.accent).font_family(theme::MONO))
                        })),
                )
                .child(text(format!("authored {stamp}"), 12., p.secondary).whitespace_nowrap()),
        )
}

/// ChangeSummary: "✎ 2 modified  + 1 added".
pub fn change_summary(files: &[FileChange], p: &Palette) -> Div {
    let mut row = div().flex().items_center().gap(px(12.)).flex_1().min_w_0();
    if files.is_empty() {
        return row.child(text("No file changes", 11., p.secondary));
    }
    for (st, n) in ChangeCounts::new(files).groups() {
        let (ic, col) = p.status(st);
        let label = match st {
            FileStatus::Conflicted => "conflicted",
            FileStatus::Added => "added",
            FileStatus::Deleted => "deleted",
            FileStatus::Renamed => "renamed",
            _ => "modified",
        };
        row = row.child(div().flex().items_center().gap(px(4.)).child(icon(ic, 11., col)).child(text(format!("{n} {label}"), 11., p.secondary)));
    }
    row
}

/// The bar above a file list: summary left, Path | Tree right (subheaderHeight 34).
pub fn files_header(files: &[FileChange], p: &Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(34.))
        .px(px(m::PANEL_PADDING))
        .border_t_1()
        .border_b_1()
        .border_color(p.separator)
        .child(change_summary(files, p))
        .child(super::changes::segmented(&[("Path", true), ("Tree", false)], p))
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
        let open = self.open_diff.as_ref().map(|d| d.target.clone());
        let mut list = div().id(id).flex().flex_col().flex_1().min_h_0().overflow_y_scroll().px(px(m::PANEL_PADDING)).py(px(4.));
        for f in files {
            let t = target(&f);
            let is_open = open.as_ref() == Some(&t);
            list = list.child(self.file_row(f, t, is_open, false, p, cx));
        }
        list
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
        self.alert(title, message, None, vec![AlertButton::cancel("Cancel"), AlertButton::new(confirm_title, Role::Destructive, action)], cx);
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
        let mut buttons = vec![AlertButton::cancel(if actions.is_empty() { "OK" } else { "Cancel" })];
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
            None => self.confirm_no(cx),
        }
    }

    pub(super) fn confirm_no(&mut self, cx: &mut Context<Self>) {
        if self.confirm.take().is_some() {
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
    pub(super) fn confirm_overlay(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.confirm.as_ref()?;
        let problem = c.problem;
        let mut row = div().flex().justify_end().items_center().gap(px(8.)).pt(px(if problem.is_some() { 0. } else { 8. }));
        if problem.is_some() {
            row = row
                .child(neutral_button("alert-log", "Command Log", p).on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    this.show_log = true;
                    cx.notify();
                })))
                .child(div().flex_1());
        }
        for (ix, b) in c.buttons.iter().enumerate() {
            let id = SharedString::from(format!("alert-button-{ix}"));
            let el = match b.role {
                Role::Cancel | Role::Normal => neutral_button(id, b.title.clone(), p),
                Role::Primary => primary_button(id, b.title.clone(), None, p.accent, p),
                Role::Destructive => primary_button(id, b.title.clone(), None, p.deleted, p),
            };
            row = row.child(el.on_click(cx.listener(move |this, _, window, cx| this.press(ix, window, cx))));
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
                        .child(text("Details from git", 11., p.secondary))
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
            .w(px(if problem.is_some() { 520. } else if c.buttons.len() > 2 { 420. } else { 320. }))
            .flex()
            .flex_col()
            .gap(px(if problem.is_some() { 12. } else { 8. }))
            .p(px(if problem.is_some() { 24. } else { 18. }))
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
                    .child(head),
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
                .on_click(cx.listener(|this, _, _, cx| this.confirm_no(cx)))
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
