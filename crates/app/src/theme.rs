//! Design tokens, taken from Sources/GitCowork/Views/Theme.swift and
//! GraphStyle.swift of the Mac app. System colors of macOS are written out
//! as fixed values here.

use gpui_kit::*;

pub const FONT: &str = "Inter";
pub const MONO: &str = "JetBrains Mono";

pub mod metrics {
    pub const PANEL_HEADER: f32 = 40.0;
    pub const PANEL_PADDING: f32 = 12.0;
    pub const ROW: f32 = 26.0;
    pub const CHIP: f32 = 20.0;
    /// A file row in git-cowork's plain Lists (changes, commit, stash):
    /// minHeight rowHeight plus the List's own insets, measured 34.
    pub const FILE_ROW: f32 = 34.0;
    /// A section header there ("Unstaged files 4  Discard All …"): its
    /// Space.s padding inside the List's group row, measured 37.
    pub const FILE_SECTION: f32 = 37.0;
    /// Measured on git-cowork (NSToolbar, expanded): its bottom line 71 pt
    /// down, under a 28 pt title row; the controls centered 46.5 pt down.
    pub const TOOLBAR: f32 = 44.0;
    /// Room under the toolbar's controls, which sit above its middle.
    pub const TOOLBAR_BOTTOM: f32 = 6.0;
    /// The tab strip above the toolbar (view::tabs::STRIP).
    pub const TABBAR: f32 = 28.0;
    pub const STATUSBAR: f32 = 26.0; // Theme.Metrics.rowHeight
    /// Gap between blocks of a panel (Theme.Metrics.sectionGap).
    pub const SECTION_GAP: f32 = 16.0;
}

pub mod graph {
    pub const ROW: f32 = 34.0;
    pub const LANE: f32 = 24.0;
    pub const INSET: f32 = 6.0;
    pub const NODE: f32 = 20.0;
    pub const MERGE_DOT: f32 = 9.0;
    pub const LINE: f32 = 2.5;
    pub const BEND: f32 = 10.0;
    pub const HEAD_RING_GAP: f32 = 2.5;
    pub const HEAD_RING: f32 = 2.0;
    pub const NODE_RING: f32 = 2.0;
    pub const INITIALS: f32 = 7.5;
    pub const MIN_WIDTH: f32 = 60.0;
    pub const MAX_WIDTH: f32 = 360.0;
    /// HistoryColumn.width of the refs and date columns.
    pub const BADGE_COLUMN: f32 = 180.0;
    /// Left inset of the first badge (Theme.Metrics.panelPadding).
    pub const BADGE_LEAD: f32 = 12.0;
    pub const DATE_COLUMN: f32 = 92.0;
    /// HistoryColumn.width of the optional author and SHA columns.
    pub const AUTHOR_COLUMN: f32 = 140.0;
    pub const SHA_COLUMN: f32 = 76.0;

    pub mod band {
        pub const INSET: f32 = 2.0;
        pub const ALPHA: f32 = 0.12;
        pub const SELECTED: f32 = 0.70;
        pub const SELECTED_WASH: f32 = 0.10;
        pub const DIM: f32 = 0.4;
        pub const HEAD: f32 = 0.34;
        pub const HEAD_WASH: f32 = 0.20;
    }
    pub const DIMMED: f32 = 0.45;
    /// Dash pattern of WIP lines and rings (GraphStyle.wipDash).
    pub const WIP_DASH: (f32, f32) = (3.0, 2.5);
    /// WIP message box (GraphStyle.WIP).
    pub const WIP_BOX_HEIGHT: f32 = 22.0;
    pub const WIP_BOX_MIN_WIDTH: f32 = 180.0;
    pub const WIP_COUNT_SPACING: f32 = 10.0;

    pub fn x(lane: usize) -> f32 {
        INSET + lane as f32 * LANE + LANE / 2.0
    }

    /// Lanes past the right edge share the last slot.
    pub fn node_x(lane: usize, width: f32) -> f32 {
        x(0).max(x(lane).min(width - LANE / 2.0))
    }
}

pub fn rgb(r: f32, g: f32, b: f32) -> Rgba {
    Rgba { r, g, b, a: 1.0 }
}

pub fn white(w: f32, a: f32) -> Rgba {
    Rgba { r: w, g: w, b: w, a }
}

pub fn alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a: c.a * a, ..c }
}

/// `a` with fraction `t` of `b` mixed in (like NSColor.blended).
pub fn blend(a: Rgba, b: Rgba, t: f32) -> Rgba {
    Rgba { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a + (b.a - a.a) * t }
}

pub const LANES: [Rgba; 10] = [
    Rgba { r: 0.27, g: 0.60, b: 0.96, a: 1.0 }, // blue
    Rgba { r: 0.90, g: 0.42, b: 0.62, a: 1.0 }, // pink
    Rgba { r: 0.36, g: 0.72, b: 0.42, a: 1.0 }, // green
    Rgba { r: 0.95, g: 0.62, b: 0.22, a: 1.0 }, // orange
    Rgba { r: 0.63, g: 0.47, b: 0.86, a: 1.0 }, // purple
    Rgba { r: 0.20, g: 0.72, b: 0.76, a: 1.0 }, // teal
    Rgba { r: 0.84, g: 0.71, b: 0.20, a: 1.0 }, // yellow
    Rgba { r: 0.92, g: 0.38, b: 0.36, a: 1.0 }, // red
    Rgba { r: 0.52, g: 0.58, b: 0.94, a: 1.0 }, // indigo
    Rgba { r: 0.68, g: 0.53, b: 0.40, a: 1.0 }, // brown
];

pub fn lane(i: usize) -> Rgba {
    LANES[i % LANES.len()]
}

/// Theme.tabGroup (git-cowork #58): the graph's lane colors, plus a grey.
pub fn tab_group(c: git_cowork_core::tab_groups::Color) -> Rgba {
    use git_cowork_core::tab_groups::Color::*;
    match c {
        Grey => rgb(0.56, 0.57, 0.60),
        Blue => LANES[0],
        Red => LANES[7],
        Yellow => LANES[6],
        Green => LANES[2],
        Pink => LANES[1],
        Purple => LANES[4],
        Cyan => LANES[5],
        Orange => LANES[3],
    }
}

/// Theme.tabGroupText: white, dark on the light yellow.
pub fn tab_group_text(c: git_cowork_core::tab_groups::Color) -> Rgba {
    if c == git_cowork_core::tab_groups::Color::Yellow {
        white(0., 0.8)
    } else {
        white(1., 1.)
    }
}

pub fn person(email: &str) -> Rgba {
    lane(git_cowork_core::git::stable_hash(&email.to_lowercase()))
}

/// White or near-black, whichever reads better on `c`.
pub fn readable_text(c: Rgba) -> Rgba {
    let l = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    if l > 0.62 { white(0.1, 1.0) } else { white(1.0, 1.0) }
}

/// Fill of a local branch badge: the lane color, a little darker.
pub fn badge_fill(c: Rgba) -> Rgba {
    blend(c, rgb(0.0, 0.0, 0.0), 0.2)
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub toolbar: Rgba,
    /// Inspector header and file-list header bars.
    pub panel_header: Rgba,
    pub content: Rgba,
    /// SwiftUI's .bar material (DiffPane's header, StatusBar), sampled from
    /// git-cowork: white over content in light, #353332 in dark.
    pub bar: Rgba,
    pub sidebar: Rgba,
    pub text: Rgba,
    pub secondary: Rgba,
    pub tertiary: Rgba,
    pub separator: Rgba,
    /// Between the window's panels: the separator alone hardly shows on
    /// some screens (this app's own, asked for by the user).
    pub panel_divider: Rgba,
    pub accent: Rgba,
    pub card_fill: Rgba,
    pub card_border: Rgba,
    pub control: Rgba,
    /// Pop-up menu background (sampled from Mac screenshot 07e).
    pub menu: Rgba,
    pub hover: Rgba,
    pub selection: Rgba,
    pub modified: Rgba,
    pub added: Rgba,
    pub deleted: Rgba,
    pub renamed: Rgba,
    pub conflicted: Rgba,
    pub untracked: Rgba,
}

/// A test run's --dark / --light, which win over Settings › Appearance.
static FORCED_DARK: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();

pub fn set_forced_dark(dark: Option<bool>) {
    let _ = FORCED_DARK.set(dark);
}

/// AppAppearance.apply: Settings › Appearance (or --dark / --light) for
/// the whole app, so macOS draws the title bars, menus and alerts in it
/// too; System leaves it to macOS. Elsewhere GPUI has nothing to set.
/// Only tells the platform when it changed.
pub fn apply_appearance(cx: &mut App) {
    use git_cowork_core::settings::{Appearance, current};
    use std::sync::atomic::{AtomicU8, Ordering};
    static APPLIED: AtomicU8 = AtomicU8::new(u8::MAX);
    let dark = FORCED_DARK.get().copied().flatten().or(match current().appearance {
        Appearance::System => None,
        Appearance::Light => Some(false),
        Appearance::Dark => Some(true),
    });
    let code = match dark {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    if APPLIED.swap(code, Ordering::Relaxed) != code {
        cx.set_window_appearance(dark.map(|d| if d { WindowAppearance::Dark } else { WindowAppearance::Light }));
    }
}

/// Text fields (gpui-base) draw their caret in the base theme's foreground,
/// which stays on its light palette: a near-black caret on a dark field.
/// Sets it to the window's text color; written only when it differs, since
/// every caret's blink observes the theme.
pub fn match_text_fields(p: &Palette, cx: &mut App) {
    let ink: Hsla = p.text.into();
    if cx.try_global::<gpui_kit::base::Theme>().is_some_and(|t| t.tokens.colors.foreground == ink) {
        return;
    }
    gpui_kit::base::Theme::global_mut(cx).tokens.colors.foreground = ink;
}

impl Palette {
    /// The selected segment of a segmented Picker: white in light mode, a
    /// light grey in dark (#807f7f on git-cowork's Path | Tree).
    pub fn segment_on(&self) -> Rgba {
        if self.dark { white(0.43, 1.0) } else { self.content }
    }

    pub fn light() -> Self {
        let accent = rgb(0.0, 0.478, 1.0);
        Palette {
            dark: false,
            // Sampled from docs/images/history.webp of the Mac app.
            toolbar: white(0.941, 1.0),
            panel_header: white(0.965, 1.0),
            content: white(1.0, 1.0),
            bar: white(1.0, 1.0),
            sidebar: white(0.93, 1.0),
            text: white(0.0, 0.85),
            secondary: white(0.0, 0.50),
            tertiary: white(0.0, 0.26),
            separator: white(0.0, 0.10),
            panel_divider: white(0.0, 0.20),
            accent,
            card_fill: white(0.0, 0.067),
            card_border: white(0.0, 0.08),
            control: white(0.0, 0.055),
            menu: white(0.969, 1.0),
            hover: white(0.0, 0.05),
            selection: alpha(accent, 0.16),
            modified: rgb(1.0, 0.584, 0.0),
            added: rgb(0.204, 0.78, 0.349),
            deleted: rgb(1.0, 0.231, 0.188),
            renamed: accent,
            conflicted: rgb(1.0, 0.176, 0.333),
            untracked: rgb(0.188, 0.69, 0.78),
        }
    }

    pub fn dark() -> Self {
        let accent = rgb(0.039, 0.518, 1.0);
        Palette {
            dark: true,
            toolbar: white(0.175, 1.0),
            panel_header: white(0.15, 1.0),
            content: white(0.118, 1.0),
            // Renders as #353332 here, as content's 0.118 renders as #282828.
            bar: white(0.155, 1.0),
            sidebar: white(0.20, 1.0),
            text: white(1.0, 0.86),
            secondary: white(1.0, 0.55),
            tertiary: white(1.0, 0.28),
            separator: white(1.0, 0.10),
            panel_divider: white(1.0, 0.24),
            accent,
            card_fill: white(1.0, 0.04),
            card_border: white(1.0, 0.08),
            control: white(1.0, 0.07),
            menu: white(0.169, 1.0),
            hover: white(1.0, 0.05),
            selection: alpha(accent, 0.22),
            modified: rgb(1.0, 0.624, 0.039),
            added: rgb(0.188, 0.82, 0.345),
            deleted: rgb(1.0, 0.271, 0.227),
            renamed: accent,
            conflicted: rgb(1.0, 0.216, 0.373),
            untracked: rgb(0.251, 0.784, 0.878),
        }
    }

    /// Icon and color of a file status (FileStatus.symbol / .color in Theme.swift).
    pub fn status(&self, s: git_cowork_core::status::FileStatus) -> (&'static str, Rgba) {
        use git_cowork_core::status::FileStatus as F;
        match s {
            F::Modified | F::TypeChanged => ("pencil", self.modified),
            F::Unknown => ("pencil", self.secondary),
            F::Added | F::Copied => ("plus", self.added),
            F::Untracked => ("plus", self.untracked),
            F::Deleted => ("minus", self.deleted),
            F::Renamed => ("arrow-right", self.renamed),
            F::Conflicted => ("triangle-alert", self.conflicted),
        }
    }

    /// Light tints are too pale on white: darken them a bit in light mode.
    pub fn readable_tint(&self, c: Rgba) -> Rgba {
        if self.dark { c } else { blend(c, rgb(0.0, 0.0, 0.0), 0.28) }
    }
}
