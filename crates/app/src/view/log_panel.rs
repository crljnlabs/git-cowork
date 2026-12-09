//! CommandLogView.swift: every git command the app ran that changed
//! something, with its output; and the status bar's "what's running".
//! RepoView.CommandLogArea: the line above the log drags to make it taller
//! or shorter (ResizeDivider(height:), CommandLogHeight.swift).

use git_cowork_core::i18n::tr;
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::command_log_height;
use git_cowork_core::log::{self, Entry};
use git_cowork_core::settings;

use super::changes::empty_state;
use super::{HistoryView, icon, text};
use crate::theme::{self, Palette, metrics as m};

/// Seconds east of UTC, once (chrono reads the system's time zone; there
/// is no `date +%z` on Windows).
fn utc_offset() -> i64 {
    static OFFSET: OnceLock<i64> = OnceLock::new();
    *OFFSET.get_or_init(|| i64::from(chrono::Local::now().offset().local_minus_utc()))
}

/// "14:05", local time.
fn clock(e: &Entry) -> String {
    let secs = e.start.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) + utc_offset();
    let day = secs.rem_euclid(86_400);
    format!("{:02}:{:02}", day / 3600, (day % 3600) / 60)
}

/// What is dragged while the log's top line moves; draws nothing.
#[derive(Clone)]
pub struct DraggedLogDivider;

impl Render for DraggedLogDivider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// ResizeDivider(height:): the one-point line above the log, with a wider
/// invisible grip that takes the drag, like the panels' dividers.
pub(super) fn log_divider(p: &Palette) -> Div {
    div().relative().flex_none().w_full().h(px(1.)).bg(p.separator).child(
        div()
            .id("divider-log")
            .absolute()
            .left_0()
            .top(px(-3.))
            .w_full()
            .h(px(7.))
            .occlude()
            .cursor(CursorStyle::ResizeUpDown)
            .on_drag(DraggedLogDivider, |d: &DraggedLogDivider, _, _, cx| cx.new(|_| d.clone())),
    )
}

impl HistoryView {
    /// ResizeDivider.onChanged for the log: its top line follows the mouse
    /// within CommandLogHeight.range; the height is saved once the line rests.
    /// `column` holds the panels, the log and the status bar.
    pub(super) fn drag_log_divider(&mut self, column: Bounds<Pixels>, y: f32, cx: &mut Context<Self>) {
        let available = f32::from(column.size.height) - m::STATUSBAR;
        let bottom = f32::from(column.bottom()) - m::STATUSBAR;
        let (lo, hi) = command_log_height::range(available);
        let height = (bottom - y).clamp(lo, hi).round();
        if height == settings::current().command_log_height {
            return;
        }
        let set = move |s: &mut settings::Settings| s.command_log_height = height;
        settings::preview(set);
        // Every tab and window shows the new height (shared, like @AppStorage).
        cx.refresh_windows();
        self._save_log_height = Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
            if let Err(e) = settings::update(set) {
                eprintln!("could not save the settings: {e}");
            }
        }));
    }

    fn log_entries(&self) -> Vec<Entry> {
        let all = log::entries();
        if self.log_this_worktree_only { all.into_iter().filter(|e| e.directory == self.repo.path).collect() } else { all }
    }

    /// StatusBar.activity: a spinner with what's running, else the last
    /// command of this worktree with its time.
    pub(super) fn activity(&self, p: &Palette) -> AnyElement {
        if let Some(label) = &self.busy_label {
            return div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(icon("loader-circle", 11., p.secondary))
                .child(text(format!("{label}…"), 11., p.secondary))
                .into_any_element();
        }
        let Some(last) = log::entries().into_iter().rev().find(|e| e.directory == self.repo.path) else {
            return div().into_any_element();
        };
        let help = if last.succeeded { last.command_line() } else { last.output.clone() };
        div()
            .id("last-command")
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .tooltip(super::help::help(help, p.dark))
            .child(icon(if last.succeeded { "circle-check" } else { "octagon-x" }, 11., if last.succeeded { p.secondary } else { p.deleted }))
            .child(text(last.command_line(), 11., p.secondary).font_family(theme::MONO).whitespace_nowrap().overflow_hidden().text_ellipsis().max_w(px(380.)))
            .child(text(format!("{:.1}s", last.duration.as_secs_f32()), 11., p.tertiary))
            .into_any_element()
    }

    pub(super) fn log_panel(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let entries = self.log_entries();
        let only = self.log_this_worktree_only;
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(m::PANEL_HEADER))
            .px(px(m::PANEL_PADDING))
            .border_b_1()
            .border_color(p.separator)
            .child(text(tr("Command log"), 11., p.secondary).font_weight(FontWeight::SEMIBOLD))
            .child(text(entries.len().to_string(), 11., p.tertiary))
            .child(div().flex_1())
            .child(
                div()
                    .id("log-only-here")
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(13.))
                            .rounded(px(3.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(only, |d| d.bg(p.accent))
                            .when(!only, |d| d.border_1().border_color(p.tertiary))
                            .when(only, |d| d.child(icon("check", 10., theme::white(1., 1.)))),
                    )
                    .child(text(tr("This worktree only"), 11., p.text))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.log_this_worktree_only = !this.log_this_worktree_only;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("log-clear")
                    .ml(px(8.))
                    .cursor_pointer()
                    .child(text(tr("Clear"), 11., p.accent))
                    .on_click(cx.listener(|_, _, _, cx| {
                        log::clear();
                        cx.notify();
                    })),
            );
        let body: AnyElement = if entries.is_empty() {
            empty_state("square-terminal", tr("No commands yet"), Some(tr("Fetch, push, commit and other actions show up here with git's output.")), p).into_any_element()
        } else {
            let mut list = div().id("log-list").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().px(px(m::PANEL_PADDING)).py(px(4.));
            for e in entries.iter() {
                list = list.child(log_row(e, p));
            }
            list.into_any_element()
        };
        // The saved height; in a short window flex shrinks it, down to its
        // minimum, while the panels keep theirs (CommandLogHeight.fitted).
        let height = settings::current().command_log_height.max(command_log_height::MINIMUM);
        div()
            .flex()
            .flex_col()
            .flex_shrink_1()
            .h(px(height))
            .min_h(px(command_log_height::MINIMUM))
            .overflow_hidden()
            .bg(p.content)
            .child(header)
            .child(body)
            .into_any_element()
    }
}

/// LogRow: ✓/✕, "$ command", folder, duration, time; output below.
fn log_row(e: &Entry, p: &Palette) -> AnyElement {
    let folder = e.directory.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .py(px(3.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon(if e.succeeded { "circle-check" } else { "octagon-x" }, 13., if e.succeeded { p.added } else { p.deleted }))
                .child(text(format!("$ {}", e.command_line()), 12., p.text).font_family(theme::MONO).flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap())
                .child(text(folder, 11., p.tertiary))
                .child(text(format!("{:.2}s", e.duration.as_secs_f32()), 11., p.tertiary))
                .child(text(clock(e), 11., p.tertiary)),
        )
        .when(!e.output.is_empty(), |d| {
            d.child(
                text(e.output.clone(), 11., if e.succeeded { p.secondary } else { p.deleted })
                    .font_family(theme::MONO)
                    .line_height(px(15.))
                    .pl(px(21.)),
            )
        })
        .into_any_element()
}
