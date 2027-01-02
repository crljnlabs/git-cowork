//! The window's frame and title bar. The Mac app has its repo tabs in the
//! title row (RepoTabBar.swift, WindowChrome.swift), and so does this one:
//!
//! - Linux: windows ask to draw their own frame ([`decorations`]), which
//!   GNOME always and KDE and X11 window managers with a compositor allow:
//!   a shadow, rounded corners, edges to resize from, and the window buttons
//!   in the tab strip, which also moves the window. Where the desktop keeps
//!   drawing it (X11 without a compositor), nothing here changes the window
//!   and the tab strip sits under the desktop's title bar.
//! - macOS: a tab window's title bar is drawn through ([`titlebar`]); the
//!   traffic lights sit where macOS 27 puts them, over the tab strip, which
//!   leaves room for them and moves the window.
//!
//! Built like gpui-component's `window_border` and `TitleBar` (from Zed's
//! window_shadow example), in the app's own colors.

use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;

use crate::theme::{self, Palette, alpha};

use super::icon;

/// Room around the frame for its shadow, where the edges can also be grabbed.
const SHADOW: f32 = 12.;
const RADIUS: f32 = 10.;
/// How far into the frame an edge can still be grabbed.
const GRIP: f32 = 4.;
/// A window button: round, as GNOME's (Adwaita) are.
const BUTTON: f32 = 22.;
const BUTTON_GAP: f32 = 8.;
/// macOS: the title row's height. The Mac app keeps AppKit's title bar and
/// centers its tab strip on the traffic lights (RepoTabs.install). Measured
/// side by side on macOS 27.2: git-cowork's row (expanded toolbar, title
/// removed) is 28 high, its tabs 2 pt from the top and its buttons centered
/// 14 pt down. This window gets AppKit's 14 pt buttons, 9 pt apart.
pub const MAC_TITLE_ROW: f32 = 28.;
/// Where the close button goes: pinned to that place, so a system that puts
/// it elsewhere still centers it on the strip.
const TRAFFIC_LIGHTS: f32 = 9.;
/// Its top edge: the 14 pt buttons centered on the 28 pt row, as the Mac
/// app's are.
const TRAFFIC_LIGHTS_TOP: f32 = (MAC_TITLE_ROW - 14.) / 2.;
/// The zoom button's trailing edge: 9 + 3 × 14 + 2 × 9 (measured on 27.2;
/// AppKit keeps its own spacing between the buttons).
const TRAFFIC_LIGHTS_END: f32 = 69.;
/// The first tab starts this far right of the zoom button
/// (RepoTabs.install: `zoom.trailingAnchor` + `Theme.Space.l`).
const AFTER_TRAFFIC_LIGHTS: f32 = 12.;

thread_local! {
    /// The window whose title bar was pressed and not yet moved: kept apart
    /// from the elements, which are built anew between press and move.
    static PRESSED: std::cell::Cell<Option<WindowId>> = const { std::cell::Cell::new(None) };
}

/// The frame every window asks for: its own on Linux, so the tab strip is
/// the title bar there too. GPUI falls back to the desktop's where that
/// can't be (X11 without a compositor); [`client`] tells which it got.
/// Elsewhere the platform's own.
pub fn decorations() -> Option<WindowDecorations> {
    cfg!(any(target_os = "linux", target_os = "freebsd")).then_some(WindowDecorations::Client)
}

/// A tab window's title bar: on macOS drawn through, so the tab strip lies
/// in the title row next to the traffic lights (WindowChrome.configure:
/// `titleVisibility = .hidden`, tabs in the title row). The title still
/// names the window in the Window menu and Mission Control.
pub fn titlebar(title: impl Into<SharedString>) -> TitlebarOptions {
    let mac = cfg!(target_os = "macos");
    TitlebarOptions {
        title: Some(title.into()),
        appears_transparent: mac,
        traffic_light_position: mac.then(|| point(px(TRAFFIC_LIGHTS), px(TRAFFIC_LIGHTS_TOP))),
    }
}

/// macOS: the room the traffic lights take at the left of a title bar drawn
/// through, before the tab row's own inset; None in full screen, where
/// AppKit takes them away with the title bar.
fn traffic_lights(window: &Window) -> Option<f32> {
    (cfg!(target_os = "macos") && !window.is_fullscreen()).then_some(TRAFFIC_LIGHTS_END + AFTER_TRAFFIC_LIGHTS - super::tabs::ROW_INSET)
}

/// A window and its monitor: what another one opens over.
pub type Under = (Bounds<Pixels>, Option<std::rc::Rc<dyn PlatformDisplay>>);

/// The window in front. Not while a window handles a click or a key: it
/// can't be asked then (`cx.defer` first).
pub fn front(cx: &mut App) -> Option<Under> {
    let front = cx.active_window().or_else(|| cx.window_stack().and_then(|w| w.first().copied())).or_else(|| cx.windows().first().copied())?;
    front.update(cx, |_, window, cx| (window.bounds(), window.display(cx))).ok()
}

/// Where a window of this size opens: over the middle of the one it was
/// opened from. The monitor has to be named too: AppKit counts from the
/// corner of the one given, and takes the main one without.
pub fn over(under: Option<Under>, size: Size<Pixels>, cx: &App) -> (Bounds<Pixels>, Option<DisplayId>) {
    match under {
        Some((window, Some(display))) => (centered_over(window, size, display.visible_bounds()), Some(display.id())),
        _ => (Bounds::centered(None, size, cx), None),
    }
}

fn centered_over(window: Bounds<Pixels>, size: Size<Pixels>, screen: Bounds<Pixels>) -> Bounds<Pixels> {
    let size = size.min(&screen.size);
    let b = Bounds::centered_at(window.center(), size);
    // All of it on the monitor, also over a window halfway off it.
    let x = b.origin.x.min(screen.right() - size.width).max(screen.left());
    let y = b.origin.y.min(screen.bottom() - size.height).max(screen.top());
    Bounds { origin: point(x, y), size }
}

/// The tiling of a window whose frame is ours to draw, None when the
/// desktop draws it.
pub fn client(window: &Window) -> Option<Tiling> {
    match window.window_decorations() {
        Decorations::Client { tiling } => Some(tiling),
        Decorations::Server => None,
    }
}

/// The insets of the visible frame inside the window.
fn insets(tiling: &Tiling) -> Edges<f32> {
    Edges {
        top: if tiling.top { 0. } else { SHADOW },
        right: if tiling.right { 0. } else { SHADOW },
        bottom: if tiling.bottom { 0. } else { SHADOW },
        left: if tiling.left { 0. } else { SHADOW },
    }
}

/// The width the frame takes from the window's content, left plus right.
pub fn horizontal_inset(window: &Window) -> f32 {
    client(window).map(|t| insets(&t)).map(|e| e.left + e.right).unwrap_or(0.)
}

/// The height the frame takes above the window's content.
pub fn top_inset(window: &Window) -> f32 {
    client(window).map(|t| insets(&t).top).unwrap_or(0.)
}

/// Wraps a window's content in its frame. The element ids stay the same
/// with and without one, so state keyed by them survives a change.
pub fn frame(content: AnyElement, p: &Palette, window: &mut Window) -> AnyElement {
    let Some(tiling) = client(window) else {
        return div().id("window-frame").size_full().child(content).into_any_element();
    };
    // Set even when tiled on all sides: the platform sizes the window by it.
    window.set_client_inset(px(SHADOW));
    let e = insets(&tiling);
    let round = |a: bool, b: bool| if a || b { px(0.) } else { px(RADIUS) };
    let (tl, tr, bl, br) =
        (round(tiling.top, tiling.left), round(tiling.top, tiling.right), round(tiling.bottom, tiling.left), round(tiling.bottom, tiling.right));
    window.set_client_corner_radii(Corners { top_left: tl, top_right: tr, bottom_left: bl, bottom_right: br });
    let active = window.is_window_active();
    let resizable = window.is_resizable();
    let size = window.viewport_size();
    let (w, h) = (f32::from(size.width), f32::from(size.height));
    div()
        .id("window-frame")
        .size_full()
        .relative()
        .bg(gpui::transparent_black())
        .pt(px(e.top))
        .pr(px(e.right))
        .pb(px(e.bottom))
        .pl(px(e.left))
        .when(resizable, |d| {
            d.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                if let Some(edge) = edge_at(f32::from(ev.position.x), f32::from(ev.position.y), w, h, &e) {
                    cx.stop_propagation();
                    window.start_window_resize(edge);
                }
            })
        })
        .child(
            div()
                .size_full()
                .overflow_hidden()
                .rounded_tl(tl)
                .rounded_tr(tr)
                .rounded_bl(bl)
                .rounded_br(br)
                .border_color(alpha(if p.dark { theme::white(1., 1.) } else { theme::white(0., 1.) }, if p.dark { 0.16 } else { 0.18 }))
                .when(e.top > 0., |d| d.border_t_1())
                .when(e.right > 0., |d| d.border_r_1())
                .when(e.bottom > 0., |d| d.border_b_1())
                .when(e.left > 0., |d| d.border_l_1())
                .when(!tiling.is_tiled(), |d| {
                    let a = if active { 0.22 } else { 0.12 };
                    d.shadow(vec![
                        BoxShadow { color: hsla(0., 0., 0., a), offset: point(px(0.), px(2.)), blur_radius: px(9.), spread_radius: px(-1.), inset: false },
                        BoxShadow { color: hsla(0., 0., 0., a), offset: point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.), inset: false },
                    ])
                })
                .child(content),
        )
        .when(resizable, |d| d.children(grips(w, h, &e)))
        .into_any_element()
}

/// The edge or corner a press at x, y grabs, if any: the shadow around the
/// frame and a few pixels of the frame itself. Corners reach as far as
/// they are round.
fn edge_at(x: f32, y: f32, w: f32, h: f32, e: &Edges<f32>) -> Option<ResizeEdge> {
    let near = |inset: f32, d: f32| inset > 0. && d < inset + GRIP;
    let corner = |inset: f32, d: f32| inset > 0. && d < inset + RADIUS;
    let (left, right, top, bottom) = (near(e.left, x), near(e.right, w - x), near(e.top, y), near(e.bottom, h - y));
    let (c_left, c_right, c_top, c_bottom) = (corner(e.left, x), corner(e.right, w - x), corner(e.top, y), corner(e.bottom, h - y));
    Some(match () {
        _ if (top && c_left) || (left && c_top) => ResizeEdge::TopLeft,
        _ if (top && c_right) || (right && c_top) => ResizeEdge::TopRight,
        _ if (bottom && c_left) || (left && c_bottom) => ResizeEdge::BottomLeft,
        _ if (bottom && c_right) || (right && c_bottom) => ResizeEdge::BottomRight,
        _ if top => ResizeEdge::Top,
        _ if bottom => ResizeEdge::Bottom,
        _ if left => ResizeEdge::Left,
        _ if right => ResizeEdge::Right,
        _ => return None,
    })
}

/// Invisible bands over the edges that show the resize cursor. A press on
/// one reaches the frame's own handler, which starts the resize.
fn grips(w: f32, h: f32, e: &Edges<f32>) -> Vec<AnyElement> {
    let band = |x: f32, y: f32, bw: f32, bh: f32, cursor: CursorStyle| {
        div().absolute().left(px(x)).top(px(y)).w(px(bw.max(0.))).h(px(bh.max(0.))).cursor(cursor).into_any_element()
    };
    let (gl, gr, gt, gb) = (e.left + GRIP, e.right + GRIP, e.top + GRIP, e.bottom + GRIP);
    let c = RADIUS;
    let mut out = Vec::new();
    if e.top > 0. {
        out.push(band(gl + c, 0., w - gl - gr - 2. * c, gt, CursorStyle::ResizeUpDown));
    }
    if e.bottom > 0. {
        out.push(band(gl + c, h - gb, w - gl - gr - 2. * c, gb, CursorStyle::ResizeUpDown));
    }
    if e.left > 0. {
        out.push(band(0., gt + c, gl, h - gt - gb - 2. * c, CursorStyle::ResizeLeftRight));
    }
    if e.right > 0. {
        out.push(band(w - gr, gt + c, gr, h - gt - gb - 2. * c, CursorStyle::ResizeLeftRight));
    }
    if e.top > 0. && e.left > 0. {
        out.push(band(0., 0., gl + c, gt + c, CursorStyle::ResizeUpLeftDownRight));
    }
    if e.bottom > 0. && e.right > 0. {
        out.push(band(w - gr - c, h - gb - c, gr + c, gb + c, CursorStyle::ResizeUpLeftDownRight));
    }
    if e.top > 0. && e.right > 0. {
        out.push(band(w - gr - c, 0., gr + c, gt + c, CursorStyle::ResizeUpRightDownLeft));
    }
    if e.bottom > 0. && e.left > 0. {
        out.push(band(0., h - gb - c, gl + c, gb + c, CursorStyle::ResizeUpRightDownLeft));
    }
    out
}

/// The window buttons the desktop asks for on one side (GNOME's
/// button-layout setting) and the window manager supports.
fn buttons(left: bool, window: &Window, cx: &App) -> Vec<WindowButton> {
    let layout = cx.button_layout().unwrap_or_else(default_layout);
    let can = window.window_controls();
    let side = if left { layout.left } else { layout.right };
    side.into_iter()
        .flatten()
        .filter(|b| match b {
            WindowButton::Minimize => can.minimize,
            WindowButton::Maximize => can.maximize,
            WindowButton::Close => true,
        })
        .collect()
}

/// Minimize, maximize and close on the right, when the desktop names no
/// layout (GPUI's `linux_default`, which only exists on Linux).
fn default_layout() -> WindowButtonLayout {
    let mut right = [None; gpui_kit::MAX_BUTTONS_PER_SIDE];
    right[..3].copy_from_slice(&[Some(WindowButton::Minimize), Some(WindowButton::Maximize), Some(WindowButton::Close)]);
    WindowButtonLayout { left: [None; gpui_kit::MAX_BUTTONS_PER_SIDE], right }
}

/// What is right of the tab strip's end: the frame's right edge and the
/// window buttons on the right (none on macOS).
pub fn right_end(window: &Window, cx: &App) -> f32 {
    if traffic_lights(window).is_some() {
        return 0.;
    }
    let Some(t) = client(window) else { return 0. };
    let n = buttons(false, window, cx).len();
    insets(&t).right + if n == 0 { 0. } else { n as f32 * (BUTTON + BUTTON_GAP) + BUTTON_GAP }
}

/// The width the window buttons take on both sides of the tab strip.
pub fn buttons_width(window: &Window, cx: &App) -> f32 {
    if let Some(w) = traffic_lights(window) {
        return w;
    }
    if client(window).is_none() {
        return 0.;
    }
    let side = |n: usize| if n == 0 { 0. } else { n as f32 * (BUTTON + BUTTON_GAP) + BUTTON_GAP };
    side(buttons(true, window, cx).len()) + side(buttons(false, window, cx).len())
}

/// A title bar's window buttons on one side, or nothing when the desktop
/// draws its own. On macOS the room the traffic lights take, on the left:
/// only for a title bar drawn through ([`titlebar`]).
pub fn window_buttons(left: bool, p: &Palette, window: &Window, cx: &App) -> Option<AnyElement> {
    if let Some(w) = traffic_lights(window) {
        return left.then(|| div().flex_none().w(px(w)).h_full().into_any_element());
    }
    client(window)?;
    let list = buttons(left, window, cx);
    if list.is_empty() {
        return None;
    }
    let maximized = window.is_maximized();
    let (rest, hover) = (alpha(p.text, if p.dark { 0.10 } else { 0.07 }), alpha(p.text, if p.dark { 0.18 } else { 0.13 }));
    let fg = p.text;
    Some(
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(BUTTON_GAP))
            .px(px(BUTTON_GAP))
            .h_full()
            .children(list.into_iter().map(move |b| {
                let (id, name) = match b {
                    WindowButton::Minimize => ("window-minimize", "minus"),
                    WindowButton::Maximize if maximized => ("window-maximize", "copy"),
                    WindowButton::Maximize => ("window-maximize", "square"),
                    WindowButton::Close => ("window-close", "x"),
                };
                div()
                    .id(id)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(BUTTON))
                    .rounded_full()
                    .bg(rest)
                    .hover(move |s| s.bg(hover))
                    .child(icon(name, 12., fg))
                    // Not a window move, and no drag of what is below.
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        match b {
                            WindowButton::Minimize => window.minimize_window(),
                            WindowButton::Maximize => window.zoom_window(),
                            WindowButton::Close => window.remove_window(),
                        }
                    })
            }))
            .into_any_element(),
    )
}

/// Where the window draws its own frame ([`decorations`]): a title bar with
/// its title and buttons, for windows that only have a page below it.
pub fn plain_title_bar(title: impl Into<SharedString>, bg: Rgba, p: &Palette, window: &Window, cx: &App) -> Option<AnyElement> {
    client(window)?;
    Some(
        title_bar(
            div()
                .id("plain-title")
                .flex_none()
                .flex()
                .items_center()
                .h(px(38.))
                .bg(bg)
                .border_b_1()
                .border_color(p.separator)
                .children(window_buttons(true, p, window, cx))
                .child(div().flex_1().min_w_0().flex().justify_center().child(super::text(title, 13., p.text).font_weight(FontWeight::SEMIBOLD).truncate()))
                .children(window_buttons(false, p, window, cx)),
            window,
        )
        .into_any_element(),
    )
}

/// Pressing a title bar and moving the mouse moves the window, a double
/// click maximizes it (on macOS: what System Settings › Desktop & Dock asks,
/// as WindowDragArea in RepoTabBar.swift), the right button opens the window
/// menu (Linux). A control that took the press calls `prevent_default` to
/// keep it. On macOS this only works in a window that leaves the title row
/// to the app (`app_owns_titlebar_drag`, see `tabs::window_options`):
/// otherwise AppKit moves the window from a tab too.
pub fn title_bar<E: InteractiveElement + StatefulInteractiveElement + IntoElement>(bar: E, window: &Window) -> E {
    if client(window).is_none() && traffic_lights(window).is_none() {
        return bar;
    }
    bar.on_mouse_down(MouseButton::Left, move |ev, window, _| {
        if window.default_prevented() {
            return;
        }
        let id = window.window_handle().window_id();
        if ev.click_count == 2 {
            PRESSED.with(|p| p.set(None));
            if cfg!(target_os = "macos") {
                window.titlebar_double_click();
            } else {
                window.zoom_window();
            }
        } else {
            PRESSED.with(|p| p.set(Some(id)));
        }
    })
    .on_mouse_move(move |ev, window, cx| {
        let id = window.window_handle().window_id();
        let mine = PRESSED.with(|p| p.get() == Some(id));
        if !mine {
            return;
        }
        PRESSED.with(|p| p.set(None));
        if ev.pressed_button == Some(MouseButton::Left) {
            cx.stop_active_drag(window);
            window.start_window_move();
        }
    })
    .on_mouse_up(MouseButton::Left, |_, _, _| PRESSED.with(|p| p.set(None)))
    .on_mouse_down(MouseButton::Right, |ev, window, _| {
        if !window.default_prevented() {
            window.show_window_menu(ev.position);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::centered_over;
    use gpui_kit::{Bounds, Pixels, point, px, size};

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }
    }

    #[test]
    fn a_window_opens_over_the_middle_of_the_one_before_it() {
        let screen = rect(0., 30., 1920., 1050.);
        let small = size(px(500.), px(400.));
        assert_eq!(centered_over(rect(200., 100., 1000., 800.), small, screen), rect(450., 300., 500., 400.));
        // Halfway off the monitor: back onto it.
        assert_eq!(centered_over(rect(1700., 900., 1000., 800.), small, screen), rect(1420., 680., 500., 400.));
        assert_eq!(centered_over(rect(-900., -300., 1000., 400.), small, screen), rect(0., 30., 500., 400.));
        // Larger than the monitor: as large as it.
        assert_eq!(centered_over(rect(0., 30., 900., 900.), size(px(3000.), px(400.)), screen), rect(0., 280., 1920., 400.));
    }
}
