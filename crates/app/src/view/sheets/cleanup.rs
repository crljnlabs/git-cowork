//! Clean Up Branches (this app's own): what core's `cleanup` finds after a
//! fetch, to pick from, and whether it goes here, on the server or both.

use git_cowork_core::cleanup::{self, Done};
use git_cowork_core::i18n::{tr, trf};
use std::collections::HashSet;

use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{Sheet, SheetKind, check_box};
use crate::theme::Palette;
use crate::view::changes::Refresh;
use crate::view::{HistoryView, icon, text};

pub(super) struct CleanUp {
    /// None while it looks.
    found: Option<Vec<Done>>,
    picked: HashSet<String>,
    remote: Option<String>,
    here: bool,
    /// Off at first: it deletes them for everyone.
    server: bool,
}

impl CleanUp {
    fn can_go(&self, d: &Done) -> bool {
        (self.here && d.local.is_some()) || (self.server && d.remote.is_some())
    }

    fn chosen(&self) -> Vec<Done> {
        self.found.iter().flatten().filter(|d| self.picked.contains(&d.name) && self.can_go(d)).cloned().collect()
    }

    fn nothing_found(&self) -> bool {
        self.found.as_ref().is_some_and(Vec::is_empty)
    }
}

/// Fetches, so what was merged or deleted on the server is known, then looks.
pub(super) fn opened(this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>) {
    if this.sheet.as_ref().is_none_or(|s| s.kind != SheetKind::CleanUp) {
        return;
    }
    let remote = this.default_remote();
    let default = this.base_branch_name();
    let keep: HashSet<String> = this.host_menu.pulls.iter().flat_map(|p| [(!p.is_from_fork).then(|| p.branch.clone()), Some(p.base.clone())]).flatten().collect();
    if let Some(s) = this.sheet.as_mut() {
        s.cleanup = Some(CleanUp { found: None, picked: HashSet::new(), remote: remote.clone(), here: true, server: false });
    }
    this.run_git_result(
        tr("Clean Up Branches…"),
        Refresh::All,
        move |root| {
            let fetched = remote.as_ref().map(|r| git_cowork_core::log::run(root, &["fetch", "--prune", "--", r], None));
            Ok((fetched.and_then(Result::err), cleanup::look(root, remote.as_deref(), &default, &keep)))
        },
        |this, done, _, cx| {
            // Closed meanwhile.
            let Some(s) = this.sheet.as_mut().filter(|s| s.kind == SheetKind::CleanUp) else { return };
            let (problem, found) = match done {
                Ok(d) => d,
                Err(e) => (Some(e), vec![]),
            };
            s.error = problem.map(|e| trf("Fetching failed, so this may be out of date: %@", &[&e.message.trim()]));
            if let Some(c) = s.cleanup.as_mut() {
                // Work that is nowhere else is never ticked by itself.
                c.picked = found.iter().filter(|d| d.into.is_some()).map(|d| d.name.clone()).collect();
                c.found = Some(found);
            }
            cx.notify();
        },
        window,
        cx,
    );
}

/// Whether the confirm button can be pressed.
pub(super) fn state(s: &Sheet) -> bool {
    s.cleanup.as_ref().is_some_and(|c| c.nothing_found() || !c.chosen().is_empty())
}

pub(super) fn submit(this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>) {
    let Some(c) = this.sheet.as_mut().and_then(|s| s.cleanup.take()) else { return };
    this.close_sheet(window, cx);
    let chosen = c.chosen();
    if chosen.is_empty() {
        return;
    }
    let (here, server) = (c.here, c.remote.filter(|_| c.server));
    this.run_git(
        tr("Clean Up Branches…"),
        Refresh::All,
        move |root| Ok(cleanup::delete(root, &chosen, here, server.as_deref())),
        |this, done, _, cx| {
            let Some((undo, failed)) = done else { return };
            if undo.is_some() {
                this.last_undo = undo;
            }
            if let Some(e) = failed {
                this.report(tr("Clean Up Branches…"), e, cx);
            }
        },
        window,
        cx,
    );
}

fn small(t: impl Into<SharedString>, color: Rgba) -> Div {
    text(t, 11., color).line_height(px(14.))
}

/// The sheet: title, body, confirm button.
pub(super) fn body(s: &Sheet, p: &Palette, cx: &mut Context<HistoryView>) -> (String, Div, &'static str) {
    let title = tr("Clean Up Branches").to_string();
    let mut body = div().flex().flex_col().gap(px(12.));
    let Some(c) = s.cleanup.as_ref() else { return (title, body, "OK") };
    let Some(found) = &c.found else {
        let looking = div().flex().items_center().gap(px(8.)).child(icon("loader-circle", 12., p.secondary)).child(small(tr("Fetching and looking for merged branches…"), p.secondary));
        return (title, body.child(looking), tr("Delete"));
    };
    if found.is_empty() {
        return (title, body.child(text(tr("Everything is tidy: no merged branches left."), 13., p.text).line_height(px(17.))), "OK");
    }
    body = body.child(small(tr("These branches are already in a main branch or were deleted on the server. Main branches, checked-out branches and open pull requests are never listed."), p.secondary));

    let edit = |change: fn(&mut CleanUp)| {
        cx.listener(move |this: &mut HistoryView, _: &ClickEvent, _, cx| {
            if let Some(c) = this.sheet.as_mut().and_then(|s| s.cleanup.as_mut()) {
                change(c);
            }
            cx.notify();
        })
    };
    let place = |id: &'static str, ic: &'static str, title: String, on: bool| {
        div().id(id).flex().items_center().gap(px(7.)).cursor_pointer().child(check_box(on, p)).child(icon(ic, 13., p.secondary)).child(text(title, 13., p.text))
    };
    let mut places = div().flex().gap(px(20.)).child(place("cleanup-here", "laptop", tr("On this computer").into(), c.here).on_click(edit(|c| c.here = !c.here)));
    if let Some(r) = c.remote.as_ref().filter(|_| found.iter().any(|d| d.remote.is_some())) {
        places = places.child(place("cleanup-server", "cloud", trf("On %@", &[r]), c.server).on_click(edit(|c| c.server = !c.server)));
    }
    body = body.child(places);

    let every = found.iter().filter(|d| c.can_go(d)).all(|d| c.picked.contains(&d.name));
    body = body.child(
        div().flex().items_center().child(small(trf("%lld selected", &[&c.chosen().len()]), p.secondary).flex_1()).child(
            div().id("cleanup-all").cursor_pointer().child(small(if every { tr("Select None") } else { tr("Select All") }, p.accent)).on_click(edit(|c| {
                let all: HashSet<String> = c.found.iter().flatten().filter(|d| c.can_go(d)).map(|d| d.name.clone()).collect();
                c.picked = if all.is_subset(&c.picked) { HashSet::new() } else { all };
            })),
        ),
    );
    let mut list = div().id("cleanup-found").flex().flex_col().p(px(4.)).max_h(px(260.)).overflow_y_scroll().rounded(px(6.)).bg(p.card_fill);
    for (i, d) in found.iter().enumerate() {
        let (can, name) = (c.can_go(d), d.name.clone());
        let (note, color) = match &d.into {
            Some(into) => (trf("in %@", &[into]), p.secondary),
            None if d.own == 1 => (tr("1 commit only here").to_string(), p.readable_tint(p.modified)),
            None => (trf("%lld commits only here", &[&d.own]), p.readable_tint(p.modified)),
        };
        let side = |there: bool, ic| div().flex_none().size(px(12.)).when(there, |d| d.child(icon(ic, 12., p.secondary)));
        list = list.child(
            div()
                .id(("cleanup-branch", i))
                // Without it the rows shrink to fit the list instead of scrolling.
                .flex_none()
                .h(px(26.))
                .px(px(6.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(4.))
                .when(!can, |d| d.opacity(0.45))
                .child(check_box(can && c.picked.contains(&d.name), p))
                .child(text(name.clone(), 12., p.text).flex_1().min_w_0().truncate())
                .child(small(note, color).flex_none())
                .child(side(d.local.is_some(), "laptop"))
                .child(side(d.remote.is_some(), "cloud"))
                .when(can, |d| {
                    d.cursor_pointer().hover(|s| s.bg(p.hover)).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(c) = this.sheet.as_mut().and_then(|s| s.cleanup.as_mut())
                            && !c.picked.remove(&name)
                        {
                            c.picked.insert(name.clone());
                        }
                        cx.notify();
                    }))
                }),
        );
    }
    body = body.child(list);
    if c.server {
        body = body.child(small(tr("This deletes the branches on the server for everyone."), p.readable_tint(p.modified)));
    }
    if c.chosen().iter().any(|d| d.into.is_none()) {
        body = body.child(small(tr("Commits that are only here are lost with their branch."), p.readable_tint(p.modified)));
    }
    (title, body, tr("Delete"))
}
