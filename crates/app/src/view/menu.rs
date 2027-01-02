//! Pop-up menus: the ▾ of Pull and Push, pickers and (later) right-click
//! menus. Drawn like an NSMenu: a rounded light card, 13 pt items, the
//! hovered item filled with the accent color.

use gpui_kit::prelude::*;
use gpui_kit::*;

use super::parts::AlertAction;
use super::{HistoryView, icon, text};
use crate::theme::{self, Palette};

pub enum MenuItem {
    /// `help`: the item's help tag (`.help` on a menu's Button or Toggle).
    Action { title: String, enabled: bool, checked: bool, help: Option<SharedString>, action: Option<AlertAction> },
    /// Small grey caption ("Recent").
    Header(String),
    Divider,
    /// "▸" item that opens its items beside it on hover.
    Submenu { title: String, items: Vec<MenuItem> },
}

/// Items in sections with one divider between non-empty ones (MenuSections.add).
pub fn sections(parts: Vec<Vec<MenuItem>>) -> Vec<MenuItem> {
    let mut out = Vec::new();
    for part in parts.into_iter().filter(|p| !p.is_empty()) {
        if !out.is_empty() {
            out.push(MenuItem::Divider);
        }
        out.extend(part);
    }
    out
}

impl MenuItem {
    pub fn new(title: impl Into<String>, action: impl FnOnce(&mut HistoryView, &mut Window, &mut Context<HistoryView>) + 'static) -> Self {
        MenuItem::Action { title: title.into(), enabled: true, checked: false, help: None, action: Some(Box::new(action)) }
    }
    pub fn disabled(title: impl Into<String>) -> Self {
        MenuItem::Action { title: title.into(), enabled: false, checked: false, help: None, action: None }
    }
    pub fn help(mut self, text: impl Into<SharedString>) -> Self {
        if let MenuItem::Action { help, .. } = &mut self {
            *help = Some(text.into());
        }
        self
    }
    pub fn checked(mut self, on: bool) -> Self {
        if let MenuItem::Action { checked, .. } = &mut self {
            *checked = on;
        }
        self
    }
}

pub struct Menu {
    pub at: Point<Pixels>,
    pub items: Vec<MenuItem>,
    /// The submenu that is open.
    pub open_sub: Option<usize>,
    /// The highlighted item: (submenu index, item index). Kept here rather
    /// than in GPUI's hover state, which scrolling leaves stale.
    pub hot: Option<(Option<usize>, usize)>,
}

impl HistoryView {
    pub(super) fn open_menu(&mut self, at: Point<Pixels>, items: Vec<MenuItem>, cx: &mut Context<Self>) {
        if items.is_empty() {
            return;
        }
        self.menu = Some(Menu { at, items, open_sub: None, hot: None });
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.menu.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    fn pick(&mut self, ix: usize, sub: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut menu) = self.menu.take() else { return };
        let item = match (menu.items.get_mut(ix), sub) {
            (Some(MenuItem::Submenu { items, .. }), Some(j)) => items.get_mut(j),
            (item, None) => item,
            _ => None,
        };
        if let Some(MenuItem::Action { action, .. }) = item
            && let Some(action) = action.take()
        {
            self.close_badge_list(cx);
            action(self, window, cx);
        }
        cx.notify();
    }

    pub(super) fn menu_overlay(&self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        // Taller than the window: the menu scrolls (NSMenu shows scroll arrows).
        let max_h = window.viewport_size().height - px(16.);
        let card = self.menu_card(&menu.items, None, menu.open_sub, max_h, p, cx);
        // All of it above the expanded badge list, which stays open below.
        Some(
            deferred(
                div()
                    .id("menu-backdrop")
                    .occlude()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        this.close_menu(cx);
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                        this.close_menu(cx);
                    }))
                    .child(anchored().position(menu.at).snap_to_window_with_margin(px(8.)).child(card)),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

impl HistoryView {
    /// One menu card; `parent` is the submenu's index in the top menu.
    fn menu_card(&self, items: &[MenuItem], parent: Option<usize>, open_sub: Option<usize>, max_h: Pixels, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let checks = items.iter().any(|i| matches!(i, MenuItem::Action { checked: true, .. }));
        let mut card = div()
            .id(("menu-card", parent.map_or(0, |i| i + 1)))
            .flex()
            .flex_col()
            .min_w(px(160.))
            .max_h(max_h)
            .overflow_y_scroll()
            .p(px(5.))
            .rounded(px(10.))
            .bg(p.menu)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .font_family(theme::FONT)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // Scrolling moves another item under the pointer: no highlight
            // until the pointer moves again.
            .on_scroll_wheel(cx.listener(|this, _, _, cx| {
                if let Some(m) = this.menu.as_mut()
                    && m.hot.take().is_some()
                {
                    cx.notify();
                }
            }));
        let hot = self.menu.as_ref().and_then(|m| m.hot);
        for (ix, item) in items.iter().enumerate() {
            let accent = p.accent;
            let row = |id: (&'static str, usize)| {
                div().id(id).flex().items_center().gap(px(6.)).h(px(24.)).px(px(9.)).rounded(px(5.)).whitespace_nowrap()
            };
            card = card.child(match item {
                MenuItem::Divider => div().h(px(1.)).mx(px(9.)).my(px(5.)).bg(p.separator).into_any_element(),
                MenuItem::Header(t) => div().px(px(9.)).pt(px(4.)).pb(px(2.)).child(text(t.clone(), 11., p.secondary).font_weight(FontWeight::SEMIBOLD)).into_any_element(),
                MenuItem::Action { title, enabled, checked, help, .. } => {
                    let enabled = *enabled;
                    let lit = enabled && hot == Some((parent, ix));
                    let fg = if lit { theme::white(1., 1.) } else if enabled { p.text } else { p.tertiary };
                    let id = if parent.is_some() { ("menu-sub-item", ix) } else { ("menu-item", ix) };
                    row(id)
                        .text_color(fg)
                        .when(lit, |d| d.bg(accent))
                        .when(enabled, |d| {
                            d.cursor_pointer()
                                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                    if let Some(m) = this.menu.as_mut()
                                        && m.hot != Some((parent, ix))
                                    {
                                        m.hot = Some((parent, ix));
                                        cx.notify();
                                    }
                                }))
                                .on_click(cx.listener(move |this, _, window, cx| match parent {
                                    Some(top) => this.pick(top, Some(ix), window, cx),
                                    None => this.pick(ix, None, window, cx),
                                }))
                        })
                        // Entering closes an open submenu; leaving drops the highlight.
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            let Some(m) = this.menu.as_mut() else { return };
                            let mut changed = false;
                            if *hovered && parent.is_none() && m.open_sub.is_some() {
                                m.open_sub = None;
                                changed = true;
                            }
                            if !*hovered && m.hot == Some((parent, ix)) {
                                m.hot = None;
                                changed = true;
                            }
                            if changed {
                                cx.notify();
                            }
                        }))
                        .when_some(help.clone(), |d, h| d.tooltip(super::help::help_in_menu(h, p.dark)))
                        .when(checks, |d| d.child(div().w(px(12.)).flex_none().when(*checked, |d| d.child(icon("check", 12., fg)))))
                        .child(div().text_size(px(13.)).child(title.clone()))
                        .into_any_element()
                }
                MenuItem::Submenu { title, items } => {
                    let open = open_sub == Some(ix) && parent.is_none();
                    let fg = if open { theme::white(1., 1.) } else { p.text };
                    row(("menu-sub", ix))
                        .relative()
                        .text_color(fg)
                        .when(open, |d| d.bg(accent))
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if *hovered && let Some(m) = this.menu.as_mut() && m.open_sub != Some(ix) {
                                m.open_sub = Some(ix);
                                cx.notify();
                            }
                        }))
                        .when(checks, |d| d.child(div().w(px(12.)).flex_none()))
                        .child(div().flex_1().text_size(px(13.)).child(title.clone()))
                        .child(icon("chevron-right", 11., fg))
                        // Drawn above the scrolling card, so it isn't cut off.
                        .when(open, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .top(px(-5.))
                                    .left_full()
                                    .ml(px(2.))
                                    .child(deferred(anchored().snap_to_window_with_margin(px(8.)).child(self.menu_card(items, Some(ix), None, max_h, p, cx))).with_priority(2)),
                            )
                        })
                        .into_any_element()
                }
            });
        }
        card
    }
}
