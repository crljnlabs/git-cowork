//! SwiftUI's `.help(...)`: a small tag under the pointer after it rests on
//! a control. Drawn like a macOS help tag: a light (or dark) rounded box,
//! 11 pt text, a soft shadow.

use std::cell::RefCell;
use std::collections::HashSet;

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::theme;

struct HelpTag {
    text: SharedString,
    dark: bool,
}

thread_local! {
    /// Views showing a menu, by window. macOS shows no help tags while a
    /// menu is open; GPUI would still show one that was waiting (a click
    /// before the tag appeared opens the menu under it).
    static MENUS: RefCell<HashSet<(WindowId, EntityId)>> = RefCell::default();
}

/// Call from a view's render with whether it shows a menu now.
pub fn menu_shown(window: &Window, view: EntityId, open: bool) {
    let key = (window.window_handle().window_id(), view);
    MENUS.with_borrow_mut(|m| {
        if open {
            m.insert(key);
        } else {
            m.remove(&key);
        }
    });
}

impl Render for HelpTag {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let id = window.window_handle().window_id();
        if MENUS.with_borrow(|m| m.iter().any(|(w, _)| *w == id)) {
            return div();
        }
        let (bg, border, fg) = if self.dark {
            (theme::rgb(0.17, 0.17, 0.18), theme::white(1., 0.14), theme::white(1., 0.88))
        } else {
            (theme::rgb(0.97, 0.97, 0.97), theme::white(0., 0.12), theme::white(0., 0.85))
        };
        // Below the pointer, clear of the cursor.
        div().pl(px(4.)).pt(px(14.)).child(
            div()
                .max_w(px(360.))
                .px(px(7.))
                .py(px(3.))
                .rounded(px(5.))
                .bg(bg)
                .border_1()
                .border_color(border)
                .shadow_md()
                .font_family(theme::FONT)
                .text_size(px(11.))
                .line_height(px(15.))
                .text_color(fg)
                .child(self.text.clone()),
        )
    }
}

/// For `.tooltip(...)`: shows `text` after the pointer rests on the element.
pub fn help(text: impl Into<SharedString>, dark: bool) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| HelpTag { text: text.clone(), dark }).into()
}
