//! Pop-up menus: the ▾ of Pull and Push, pickers and (later) right-click
//! menus. Drawn like an NSMenu: a rounded light card, 13 pt items, the
//! hovered item filled with the accent color.

use gpui_kit::prelude::*;
use gpui_kit::*;

use super::parts::AlertAction;
use super::{HistoryView, icon, text};
use crate::theme::{self, Palette};

pub enum MenuItem {
    Action { title: String, enabled: bool, checked: bool, action: Option<AlertAction> },
    /// Small grey caption ("Recent").
    Header(String),
    Divider,
}

impl MenuItem {
    pub fn new(title: impl Into<String>, action: impl FnOnce(&mut HistoryView, &mut Window, &mut Context<HistoryView>) + 'static) -> Self {
        MenuItem::Action { title: title.into(), enabled: true, checked: false, action: Some(Box::new(action)) }
    }
    pub fn disabled(title: impl Into<String>) -> Self {
        MenuItem::Action { title: title.into(), enabled: false, checked: false, action: None }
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
}

impl HistoryView {
    pub(super) fn open_menu(&mut self, at: Point<Pixels>, items: Vec<MenuItem>, cx: &mut Context<Self>) {
        self.menu = Some(Menu { at, items });
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.menu.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    fn pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut menu) = self.menu.take() else { return };
        if let Some(MenuItem::Action { action, .. }) = menu.items.get_mut(ix)
            && let Some(action) = action.take()
        {
            action(self, window, cx);
        }
        cx.notify();
    }

    pub(super) fn menu_overlay(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let checks = menu.items.iter().any(|i| matches!(i, MenuItem::Action { checked: true, .. }));
        let mut card = div()
            .id("menu-card")
            .flex()
            .flex_col()
            .min_w(px(160.))
            .p(px(5.))
            .rounded(px(10.))
            .bg(p.menu)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .font_family(theme::FONT)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (ix, item) in menu.items.iter().enumerate() {
            card = card.child(match item {
                MenuItem::Divider => div().h(px(1.)).mx(px(9.)).my(px(5.)).bg(p.separator).into_any_element(),
                MenuItem::Header(t) => div().px(px(9.)).pt(px(4.)).pb(px(2.)).child(text(t.clone(), 11., p.secondary).font_weight(FontWeight::SEMIBOLD)).into_any_element(),
                MenuItem::Action { title, enabled, checked, .. } => {
                    let enabled = *enabled;
                    let fg = if enabled { p.text } else { p.tertiary };
                    let accent = p.accent;
                    div()
                        .id(("menu-item", ix))
                        .group("menu-item")
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(24.))
                        .px(px(9.))
                        .rounded(px(5.))
                        .text_color(fg)
                        .when(enabled, |d| {
                            d.cursor_pointer()
                                .hover(move |s| s.bg(accent).text_color(theme::white(1., 1.)))
                                .on_click(cx.listener(move |this, _, window, cx| this.pick(ix, window, cx)))
                        })
                        .when(checks, |d| {
                            d.child(div().w(px(12.)).flex_none().when(*checked, |d| d.child(icon("check", 12., fg))))
                        })
                        .child(div().text_size(px(13.)).whitespace_nowrap().child(title.clone()))
                        .into_any_element()
                }
            });
        }
        Some(
            div()
                .id("menu-backdrop")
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
                .child(deferred(anchored().position(menu.at).snap_to_window_with_margin(px(8.)).child(card)).with_priority(1))
                .into_any_element(),
        )
    }
}

