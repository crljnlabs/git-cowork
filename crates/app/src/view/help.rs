//! SwiftUI's `.help(...)`: a small tag under the pointer after it rests on
//! a control. Drawn like a macOS help tag: a light (or dark) rounded box,
//! 11 pt text, a soft shadow.

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::theme;

struct HelpTag {
    text: SharedString,
    dark: bool,
}

impl Render for HelpTag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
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
