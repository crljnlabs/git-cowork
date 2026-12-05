//! Pieces shared by the commit and stash panels (CommitInfo.swift:
//! MessageCard, AuthorBlock; FileRows.swift: ChangeSummary) and the overlay
//! for confirmations (RepoModel.confirmation, shown as an alert on the Mac).

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::git;
use git_cowork_core::status::{ChangeCounts, FileChange, FileStatus};

use super::changes::{DiffTarget, neutral_button};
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

/// A pending "Are you sure?" (RepoModel.Confirmation).
pub struct Confirm {
    pub title: String,
    pub message: String,
    pub confirm_title: &'static str,
    pub action: Box<dyn FnOnce(&mut HistoryView, &mut Window, &mut Context<HistoryView>)>,
}

impl HistoryView {
    pub(super) fn ask(
        &mut self,
        title: String,
        message: String,
        confirm_title: &'static str,
        action: impl FnOnce(&mut HistoryView, &mut Window, &mut Context<HistoryView>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.confirm = Some(Confirm { title, message, confirm_title, action: Box::new(action) });
        cx.notify();
    }

    pub(super) fn confirm_yes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.confirm.take() {
            (c.action)(self, window, cx);
            cx.notify();
        }
    }

    pub(super) fn confirm_no(&mut self, cx: &mut Context<Self>) {
        if self.confirm.take().is_some() {
            cx.notify();
        }
    }

    /// Alert over a dimmed window: title, message, Cancel and a red action.
    pub(super) fn confirm_overlay(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.confirm.as_ref()?;
        let card = div()
            .id("confirm-card")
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
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(text(c.title.clone(), 13., p.text).font_weight(FontWeight::SEMIBOLD))
            .when(!c.message.is_empty(), |d| d.child(text(c.message.clone(), 11., p.secondary).line_height(px(15.))))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .pt(px(8.))
                    .child(neutral_button("confirm-cancel", "Cancel", p).on_click(cx.listener(|this, _, _, cx| this.confirm_no(cx))))
                    .child(
                        div()
                            .id("confirm-ok")
                            .flex()
                            .items_center()
                            .h(px(22.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .bg(p.deleted)
                            .cursor_pointer()
                            .hover(|s| s.bg(alpha(p.deleted, 0.88)))
                            .child(text(c.confirm_title, 11., theme::white(1., 1.)).font_weight(FontWeight::SEMIBOLD))
                            .on_click(cx.listener(|this, _, window, cx| this.confirm_yes(window, cx))),
                    ),
            );
        Some(
            div()
                .id("confirm-backdrop")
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
