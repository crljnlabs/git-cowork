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
    /// Belongs to a control inside a sheet, so a sheet doesn't hide it.
    in_sheet: bool,
    /// Belongs to a menu item, so the open menu doesn't hide it.
    in_menu: bool,
}

thread_local! {
    /// Views showing a menu, by window. macOS shows no help tags while a
    /// menu is open; GPUI would still show one that was waiting (a click
    /// before the tag appeared opens the menu under it).
    static MENUS: RefCell<HashSet<(WindowId, EntityId)>> = RefCell::default();
    /// Views showing a sheet, by window. A sheet is modal on the Mac: the
    /// window behind it shows no help tags (one that was waiting on the
    /// toolbar button that opened the sheet stayed on top of it).
    static SHEETS: RefCell<HashSet<(WindowId, EntityId)>> = RefCell::default();
}

/// Forgets the menus and sheets of views in this window other than `keep`:
/// a tab that isn't shown no longer renders, so it can't clear its own.
pub fn keep_only(window: &Window, keep: &[EntityId]) {
    let id = window.window_handle().window_id();
    for set in [&MENUS, &SHEETS] {
        set.with_borrow_mut(|m| m.retain(|(w, v)| *w != id || keep.contains(v)));
    }
}

/// Call from a view's render with whether it shows a sheet now.
pub fn sheet_shown(window: &Window, view: EntityId, open: bool) {
    let key = (window.window_handle().window_id(), view);
    SHEETS.with_borrow_mut(|m| {
        if open {
            m.insert(key);
        } else {
            m.remove(&key);
        }
    });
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
        if !self.in_menu && MENUS.with_borrow(|m| m.iter().any(|(w, _)| *w == id)) {
            return div();
        }
        if !self.in_sheet && SHEETS.with_borrow(|m| m.iter().any(|(w, _)| *w == id)) {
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
    move |_, cx| cx.new(|_| HelpTag { text: text.clone(), dark, in_sheet: false, in_menu: false }).into()
}

/// `help` for a control inside a sheet.
pub fn help_in_sheet(text: impl Into<SharedString>, dark: bool) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| HelpTag { text: text.clone(), dark, in_sheet: true, in_menu: false }).into()
}

/// `help` for a menu item (an NSMenuItem's toolTip).
pub fn help_in_menu(text: impl Into<SharedString>, dark: bool) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| HelpTag { text: text.clone(), dark, in_sheet: false, in_menu: true }).into()
}
