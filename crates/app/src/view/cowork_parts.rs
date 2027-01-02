//! CoworkComponents.swift and the Theme extensions for tasks: status and
//! verdict icons and colors, chips, avatars.

use git_cowork_core::i18n::tr;
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::cowork::models::{ReviewVerdict, TaskStatus, TeamMember};
use git_cowork_core::git;

use super::cowork::display_name;
use super::{icon, text};
use crate::theme::{self, Palette, alpha, rgb};

/// NSColor.systemGray.
pub fn system_gray() -> Rgba {
    rgb(0.56, 0.56, 0.58)
}

/// TaskStatus.symbol / .color (Theme.status): lucide stand-ins for the SF Symbols.
pub fn status_style(s: TaskStatus) -> (&'static str, Rgba) {
    match s {
        TaskStatus::Backlog => ("inbox", system_gray()),
        TaskStatus::Todo => ("circle", theme::lane(0)),
        TaskStatus::Doing => ("contrast", theme::lane(3)),
        TaskStatus::Review => ("eye", theme::lane(4)),
        TaskStatus::Done => ("circle-check", theme::lane(2)),
    }
}

/// ReviewVerdict.symbol / .color / .title.
pub fn verdict_style(v: ReviewVerdict, p: &Palette) -> (&'static str, Rgba, &'static str) {
    match v {
        ReviewVerdict::Requested => ("clock", system_gray(), tr("Waiting")),
        ReviewVerdict::Approved => ("circle-check", p.added, tr("Approved")),
        ReviewVerdict::ChangesRequested => ("circle-alert", p.modified, tr("Changes requested")),
        ReviewVerdict::Commented => ("message-square-text", p.renamed, tr("Commented")),
    }
}

/// Theme.labelColor: every label keeps one color.
pub fn label_color(label: &str) -> Rgba {
    theme::lane(git::stable_hash(&label.to_lowercase()))
}

/// Chip: a capsule tinted with `color`, 11 pt medium text, optional icon.
pub fn chip(label: impl Into<SharedString>, ic: Option<&'static str>, color: Rgba, p: &Palette) -> Div {
    let fg = p.readable_tint(color);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(theme::metrics::CHIP))
        .px(px(8.))
        .rounded_full()
        .bg(alpha(color, 0.15))
        .when_some(ic, |d, ic| d.child(icon(ic, 9., fg)))
        .child(text(label, 11., fg).font_weight(FontWeight::MEDIUM).whitespace_nowrap())
}

pub fn label_chip(label: &str, p: &Palette) -> Div {
    chip(label.to_string(), None, label_color(label), p)
}

pub fn status_chip(s: TaskStatus, p: &Palette) -> Div {
    let (ic, c) = status_style(s);
    chip(tr(s.title()), Some(ic), c, p)
}

/// PersonAvatar: initials on the person's color, or a grey "nobody" icon.
/// Linux addition: their profile picture instead of the initials, once found.
pub fn avatar(person: Option<&TeamMember>, size: f32, p: &Palette) -> Div {
    match person {
        Some(m) => {
            let letters = git::initials(&display_name(m));
            crate::avatars::over(
                div().flex().flex_none().items_center().justify_center().size(px(size)).rounded_full(),
                theme::person(&m.email),
                move || text(letters.clone(), size * 0.4, theme::white(1., 1.)).font_weight(FontWeight::SEMIBOLD).into_any_element(),
                &m.email,
                size,
                p,
            )
        }
        None => div().flex().flex_none().items_center().justify_center().size(px(size)).child(icon("circle-user", size * 0.9, p.tertiary)),
    }
}
