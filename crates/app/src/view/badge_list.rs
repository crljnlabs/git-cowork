//! HistoryBadgeHover.swift: resting the mouse on a row's branch badges when
//! some are cut or behind "+N" shows all of them, full width, one per line,
//! over the rows below. Right-click on one: only that branch's items plus
//! the commit's (contextMenu(forRow:onlyBadge:)), with the list still open
//! behind the menu. Clicks act on the row.
//! Also the rows' double-click (HistoryTable.doubleClick).

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::*;

use super::HistoryView;
use crate::theme::{metrics as m, Palette};
use git_cowork_core::history::HistoryRow;

const PADDING: f32 = 4.;
const SPACING: f32 = 4.;
/// Rest this long on the badges before they expand; moving to another
/// row's badges while a list is open switches right away.
const DELAY: Duration = Duration::from_millis(250);

impl HistoryView {
    pub(super) fn hover_badges(&mut self, ix: usize, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            if self.badge_pending.as_ref().is_some_and(|(r, _)| *r == ix) {
                self.badge_pending = None;
            }
            return;
        }
        if self.badge_list == Some(ix) || self.badge_pending.as_ref().is_some_and(|(r, _)| *r == ix) {
            return;
        }
        if self.badge_list.is_some() {
            self.badge_pending = None;
            self.badge_list = Some(ix);
            cx.notify();
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DELAY).await;
            this.update(cx, |this, cx| {
                if this.badge_pending.as_ref().is_some_and(|(r, _)| *r == ix) {
                    this.badge_pending = None;
                    this.badge_list = Some(ix);
                    cx.notify();
                }
            })
            .ok();
        });
        self.badge_pending = Some((ix, task));
    }

    pub(super) fn close_badge_list(&mut self, cx: &mut Context<Self>) {
        self.badge_pending = None;
        if self.badge_list.take().is_some() {
            cx.notify();
        }
    }

    /// The expanded list for row `ix` (commit `i`), placed over the row's
    /// own badges; it flips upward or moves in when the window is too small.
    pub(super) fn badge_list_view(&self, ix: usize, i: usize, lane_c: Rgba, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(commit) = self.repo.commits.get(i) else { return div().into_any_element() };
        let me = cx.weak_entity();
        let lines = commit.badges.iter().enumerate().map(|(n, b)| {
            let name = b.name.clone();
            div()
                .id(("badge-line", n))
                .flex()
                .h(px(m::CHIP))
                .items_center()
                .child(super::badge_view(b, lane_c, p))
                // A double-click acts on this badge alone (PR #53).
                .on_click({
                    let name = name.clone();
                    cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.focus, cx);
                        this.select(ix, cx);
                        if ev.click_count() == 2 {
                            this.close_badge_list(cx);
                            this.double_click_badge(ix, Some(&name), window, cx);
                        }
                    })
                })
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.select(ix, cx);
                    let items = this.commit_menu_for(i, Some(&name));
                    this.open_menu(ev.position, items, cx);
                }))
        });
        let list = div()
            .id("badge-list")
            .occlude()
            .relative()
            .flex()
            .flex_col()
            .gap(px(SPACING))
            .p(px(PADDING))
            .bg(p.content)
            .border_1()
            .border_color(p.separator)
            .min_w(px(super::badge_row_extent(&commit.badges, self.badge_room(), cx) + PADDING * 2. + 2.))
            .rounded(px(6.))
            .shadow_lg()
            .children(lines)
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.select(ix, cx);
                let items = this.row_menu(ix);
                this.open_menu(ev.position, items, cx);
            }))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.select(ix, cx);
                if ev.click_count() == 2 {
                    this.close_badge_list(cx);
                    this.double_click(ix, window, cx);
                }
            }))
            // Leaving the list or scrolling closes it (never chases the rows),
            // but not while a menu opened from it is there: what it is about
            // stays in sight (this app's own; the Mac app closes the list).
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let me2 = me.clone();
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble && !bounds.contains(&ev.position) {
                                me2.update(cx, |this, cx| if this.menu.is_none() { this.close_badge_list(cx) }).ok();
                            }
                        });
                        let me3 = me.clone();
                        window.on_mouse_event(move |_: &ScrollWheelEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                me3.update(cx, |this, cx| if this.menu.is_none() { this.close_badge_list(cx) }).ok();
                            }
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        // The badge cell is as tall as a badge and centered in the row.
        let top = -PADDING - 1.;
        div()
            .absolute()
            .top(px(top))
            .left(px(super::g::BADGE_LEAD - PADDING - 1.))
            .child(deferred(anchored().snap_to_window_with_margin(px(2.)).child(list)).with_priority(1))
            .into_any_element()
    }

    /// HistoryTable.doubleClick: the working copy focuses the commit summary,
    /// another worktree's changes open it in a tab, a branch tip is checked
    /// out (a remote-only tip: its local branch, then pulled; a new tracking
    /// one when there is none).
    pub(super) fn double_click(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.double_click_badge(ix, None, window, cx)
    }

    /// `badge`: the branch double-clicked in the expanded badge list.
    pub(super) fn double_click_badge(&mut self, ix: usize, badge: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        match self.rows.rows.get(ix).cloned() {
            Some(HistoryRow::Wip) => self.composer.summary.update(cx, |s, cx| s.focus(window, cx)),
            Some(HistoryRow::OtherWip(w)) => {
                if let Some(path) = self.repo.worktrees.get(w).map(|w| w.path.clone()) {
                    self.open_in_tab(path, cx);
                }
            }
            Some(HistoryRow::Commit(i)) => {
                use git_cowork_core::branch_double_click::{DoubleClick, resolve};
                let Some(c) = self.repo.commits.get(i) else { return };
                match resolve(&c.badges, badge) {
                    DoubleClick::None => {}
                    DoubleClick::Checkout(name) => self.checkout_local(name, window, cx),
                    DoubleClick::CheckoutAndPull(name) => self.checkout_and_pull(name, window, cx),
                }
            }
            _ => {}
        }
    }
}
