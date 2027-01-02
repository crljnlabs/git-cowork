//! Clean Up Branches (this app's own): what core's `cleanup` finds after a
//! fetch, to pick from, and whether it goes here, on the server or both. A
//! window of its own, so the history behind it can still be scrolled and
//! looked at while picking.

use git_cowork_core::cleanup::{self, Done, Names};
use git_cowork_core::i18n::{tr, trf};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::*;

use super::changes::Refresh;
use super::sheets::{check_box, push_button};
use super::{HistoryView, help, icon, text};
use crate::theme::{self, Palette};

actions!(cleanup_window, [CloseCleanUp]);

pub fn bind_cleanup_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseCleanUp, Some("CleanUpWindow"))]);
}

/// The open windows, by the repository tab each belongs to.
#[derive(Default)]
struct Open(HashMap<EntityId, WindowHandle<CleanupView>>);
impl Global for Open {}

struct CleanupView {
    repo: WeakEntity<HistoryView>,
    /// The window the repository is in: git runs there.
    home: AnyWindowHandle,
    force_dark: Option<bool>,
    name: String,
    focus: FocusHandle,
    /// None while it looks for the first time.
    found: Option<Vec<Done>>,
    /// Every name shown so far: only new ones get ticked by themselves.
    seen: HashSet<String>,
    picked: HashSet<String>,
    remote: Option<String>,
    here: bool,
    /// Off at first: it deletes them for everyone.
    server: bool,
    /// Those the server deleted without anyone having their commits.
    rest: bool,
    running: bool,
    /// The refs and worktrees the list was made from.
    state: u64,
    error: Option<String>,
    deleted: usize,
    _subs: Vec<Subscription>,
}

/// Opens it for this tab's repository, or brings it to the front.
pub(super) fn open(this: &HistoryView, window: &Window, cx: &mut Context<HistoryView>) {
    let me = cx.entity();
    let open = cx.try_global::<Open>().and_then(|o| o.0.get(&me.entity_id()).copied());
    let (home, force_dark, name, remote) = (window.window_handle(), this.force_dark, this.repo.name.clone(), this.default_remote());
    // Beside the middle of the window it came from, not over its graph's start.
    let from = window.bounds();
    cx.defer(move |cx| {
        if let Some(h) = open
            && h.update(cx, |view, window, cx| {
                window.activate_window();
                view.look(true, cx);
            })
            .is_ok()
        {
            return;
        }
        let size = size(px(540.), px(480.));
        let origin = point(from.origin.x + (from.size.width - size.width).max(px(0.)) - px(32.).min(from.size.width / 20.), from.origin.y + px(96.));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin, size })),
            titlebar: Some(TitlebarOptions { title: Some(trf("Clean Up Branches – %@", &[&name]).into()), ..Default::default() }),
            window_min_size: Some(gpui_kit::size(px(420.), px(320.))),
            window_decorations: super::frame::decorations(),
            // Stays above the window it is about while that one is used.
            kind: WindowKind::Floating,
            app_id: Some("git-cowork".into()),
            ..Default::default()
        };
        let id = me.entity_id();
        let opened = cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| CleanupView::new(me, home, force_dark, name, remote, window, cx));
            view.update(cx, |v, cx| v.look(true, cx));
            view
        });
        match opened {
            Ok(h) => {
                cx.default_global::<Open>().0.insert(id, h);
            }
            Err(e) => eprintln!("could not open a window: {e}"),
        }
    });
}

/// What the list depends on, as a number: it is made again when that changes.
fn state_of(repo: &git_cowork_core::git::Repo) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    repo.head_id.hash(&mut h);
    repo.head_branch.hash(&mut h);
    repo.remotes.hash(&mut h);
    repo.main_branches.hash(&mut h);
    for l in &repo.locals {
        (l, repo.branches.get(l).map(|b| (&b.target, b.upstream_gone))).hash(&mut h);
    }
    for w in &repo.worktrees {
        (&w.path, &w.branch, w.changes, w.is_locked).hash(&mut h);
    }
    h.finish()
}

impl CleanupView {
    fn new(repo: Entity<HistoryView>, home: AnyWindowHandle, force_dark: Option<bool>, name: String, remote: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let id = repo.entity_id();
        let here = window.window_handle();
        let subs = vec![
            cx.observe(&repo, |this, repo, cx| {
                // Checked out, deleted or committed meanwhile.
                if !this.running && this.found.is_some() && state_of(&repo.read(cx).repo) != this.state {
                    this.look(false, cx);
                }
            }),
            // Its tab or window is gone.
            cx.observe_release(&repo, move |_, _, cx| {
                cx.defer(move |cx| {
                    here.update(cx, |_, window, _| window.remove_window()).ok();
                })
            }),
            cx.on_release(move |_, cx| {
                if cx.has_global::<Open>() {
                    cx.global_mut::<Open>().0.remove(&id);
                }
            }),
            cx.observe_window_appearance(window, |_, _, cx| cx.notify()),
        ];
        CleanupView {
            repo: repo.downgrade(),
            home,
            force_dark,
            name,
            focus,
            found: None,
            seen: HashSet::new(),
            picked: HashSet::new(),
            remote,
            here: true,
            server: false,
            rest: false,
            running: false,
            state: 0,
            error: None,
            deleted: 0,
            _subs: subs,
        }
    }

    fn can_go(&self, d: &Done) -> bool {
        (self.here && d.local.is_some()) || (self.server && d.remote.is_some())
    }

    fn chosen(&self) -> Vec<Done> {
        self.found.iter().flatten().filter(|d| self.picked.contains(&d.name) && self.can_go(d)).cloned().collect()
    }

    /// Runs git in the repository's tab once that has nothing else running.
    fn run<T: Send + 'static>(
        &mut self,
        refresh: Refresh,
        job: impl FnOnce(&std::path::Path) -> T + Send + 'static,
        after: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.running = true;
        cx.notify();
        let (repo, home) = (self.repo.clone(), self.home);
        cx.spawn(async move |this, cx| {
            // A fetch or a push can take a while.
            while repo.read_with(cx, |r, _| r.busy || r.auto_fetch.running).unwrap_or(false) {
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
            let back = this.clone();
            let started = home.update(cx, |_, window, cx| {
                repo.update(cx, |r, cx| {
                    r.run_git_result(
                        tr("Clean Up Branches…"),
                        refresh,
                        move |root| Ok(job(root)),
                        move |_, done, _, cx| {
                            let Ok(done) = done else { return };
                            // Not before the history is let go: the window reads it again.
                            cx.defer(move |cx| {
                                back.update(cx, |this, cx| {
                                    this.running = false;
                                    after(this, done, cx);
                                    cx.notify();
                                })
                                .ok();
                            });
                        },
                        window,
                        cx,
                    )
                })
            });
            if !matches!(started, Ok(Ok(()))) {
                this.update(cx, |this, cx| {
                    this.running = false;
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Makes the list; with `fetch`, asks the server first what was merged
    /// and deleted there.
    fn look(&mut self, fetch: bool, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        let Some((default, asked, bases, state)) = self
            .repo
            .read_with(cx, |r, _| {
                let asked: HashSet<String> = r.host_menu.pulls.iter().filter(|p| !p.is_from_fork).map(|p| p.branch.clone()).collect();
                let bases: HashSet<String> = r.host_menu.pulls.iter().map(|p| p.base.clone()).collect();
                (r.base_branch_name(), asked, bases, state_of(&r.repo))
            })
            .ok()
        else {
            return;
        };
        self.state = state;
        let remote = self.remote.clone();
        self.run(
            if fetch { Refresh::All } else { Refresh::Status },
            move |root| {
                let fetched = remote.as_ref().filter(|_| fetch).map(|r| git_cowork_core::log::run(root, &["fetch", "--prune", "--", r], None));
                let names = Names { remote: remote.as_deref(), default: &default, asked: &asked, bases: &bases };
                (fetched.and_then(Result::err), cleanup::look(root, &names))
            },
            move |this, (problem, found), _| {
                if fetch {
                    this.error = problem.map(|e| trf("Fetching failed, so this may be out of date: %@", &[&e.message.trim()]));
                }
                let new: Vec<_> = found.iter().filter(|d| this.seen.insert(d.name.clone()) && d.pick).map(|d| d.name.clone()).collect();
                this.picked.extend(new);
                this.found = Some(found);
            },
            cx,
        );
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let chosen = self.chosen();
        if chosen.is_empty() || self.running {
            return;
        }
        let (here, server) = (self.here, self.remote.clone().filter(|_| self.server));
        let count = chosen.len();
        self.error = None;
        self.deleted = 0;
        self.run(
            Refresh::All,
            move |root| cleanup::delete(root, &chosen, here, server.as_deref()),
            move |this, (undo, failed), cx| {
                match failed {
                    Some(e) => this.error = Some(e.message),
                    None => this.deleted = count,
                }
                if undo.is_some() {
                    this.repo.update(cx, |r, _| r.last_undo = undo).ok();
                }
                this.look(false, cx);
            },
            cx,
        );
    }

    /// Selects its commit in the history behind.
    fn show(&mut self, sha: String, cx: &mut Context<Self>) {
        self.repo.update(cx, |r, cx| r.show_in_history(sha, cx)).ok();
    }

    fn row(&self, i: usize, d: &Done, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let (can, name) = (self.can_go(d), d.name.clone());
        let warning = p.readable_tint(p.modified);
        let (note, color) = match &d.into {
            Some(into) => (trf("in %@", &[into]), p.secondary),
            None if d.own == 1 => (tr("1 commit only here").to_string(), warning),
            None => (trf("%lld commits only here", &[&d.own]), warning),
        };
        let side = |id: &'static str, ic: &'static str, hint: Option<String>| {
            div().id((id, i)).flex_none().size(px(12.)).when_some(hint, |d, hint| d.child(icon(ic, 12., p.secondary)).tooltip(help::help(hint, p.dark)))
        };
        let sha = d.local.clone().or(d.remote.clone()).unwrap_or_default();
        div()
            .id(("cleanup-branch", i))
            .group("cleanup-row")
            .flex_none()
            .h(px(28.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(5.))
            .hover(|s| s.bg(p.hover))
            .child(
                div()
                    .id(("cleanup-tick", i))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .gap(px(8.))
                    .when(!can, |d| d.opacity(0.45))
                    .child(check_box(can && self.picked.contains(&d.name), p))
                    .child(text(d.name.clone(), 13., p.text).flex_1().min_w_0().truncate())
                    .child(text(note, 11., color).flex_none().max_w(px(200.)).truncate())
                    .when(can && !self.running, |d| {
                        d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                            if !this.picked.remove(&name) {
                                this.picked.insert(name.clone());
                            }
                            cx.notify();
                        }))
                    }),
            )
            .child(side("cleanup-worktree", "folder-git-2", d.worktree.as_ref().map(|w| trf("Its worktree %@ is removed too.", &[&w.display()]))))
            .child(side("cleanup-local", "laptop", d.local.as_ref().map(|_| tr("On this computer").to_string())))
            .child(side("cleanup-remote", "cloud", d.remote.as_ref().zip(self.remote.as_ref()).map(|(_, r)| trf("On %@", &[r]))))
            .child(
                div()
                    .id(("cleanup-show", i))
                    .flex_none()
                    .p(px(3.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(icon("locate", 12., p.secondary))
                    .tooltip(help::help(tr("Show in History"), p.dark))
                    .on_click(cx.listener(move |this, _, _, cx| this.show(sha.clone(), cx))),
            )
    }

    fn list(&self, found: &[Done], p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let (merged, rest): (Vec<_>, Vec<_>) = found.iter().enumerate().partition(|(_, d)| d.into.is_some());
        let mut list = div().id("cleanup-found").flex().flex_col().flex_1().min_h_0().p(px(4.)).overflow_y_scroll().rounded(px(8.)).bg(p.card_fill);
        if merged.is_empty() {
            list = list.child(div().p(px(8.)).child(small(tr("No merged branches left."), p.secondary)));
        }
        for (i, d) in &merged {
            list = list.child(self.row(*i, d, p, cx));
        }
        if rest.is_empty() {
            return list;
        }
        list = list.child(
            div()
                .id("cleanup-rest")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(28.))
                .px(px(8.))
                .mt(px(6.))
                .cursor_pointer()
                .child(icon(if self.rest { "chevron-down" } else { "chevron-right" }, 12., p.secondary))
                .child(text(trf("Deleted on the server, but not merged (%lld)", &[&rest.len()]), 11., p.secondary).font_weight(FontWeight::SEMIBOLD))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.rest = !this.rest;
                    cx.notify();
                })),
        );
        if self.rest {
            for (i, d) in &rest {
                list = list.child(self.row(*i, d, p, cx));
            }
        }
        list
    }

    fn places(&self, found: &[Done], p: &Palette, cx: &mut Context<Self>) -> Div {
        let place = |id: &'static str, ic: &'static str, title: String, on: bool| {
            div().id(id).flex().items_center().gap(px(7.)).cursor_pointer().child(check_box(on, p)).child(icon(ic, 13., p.secondary)).child(text(title, 13., p.text))
        };
        let here = place("cleanup-here", "laptop", tr("On this computer").into(), self.here).on_click(cx.listener(|this, _, _, cx| {
            this.here = !this.here;
            cx.notify();
        }));
        let server = self.remote.as_ref().filter(|_| found.iter().any(|d| d.remote.is_some())).map(|r| {
            place("cleanup-server", "cloud", trf("On %@", &[r]), self.server).on_click(cx.listener(|this, _, _, cx| {
                this.server = !this.server;
                cx.notify();
            }))
        });
        let may: Vec<&Done> = found.iter().filter(|d| d.into.is_some() && self.can_go(d)).collect();
        let every = !may.is_empty() && may.iter().all(|d| self.picked.contains(&d.name));
        div().flex().items_center().gap(px(20.)).child(here).children(server).child(div().flex_1()).when(!may.is_empty(), |d| {
            d.child(div().id("cleanup-all").cursor_pointer().child(small(if every { tr("Select None") } else { tr("Select All") }, p.accent)).on_click(cx.listener(move |this, _, _, cx| {
                if every {
                    this.picked.clear();
                } else {
                    let all: Vec<_> = this.found.iter().flatten().filter(|d| d.into.is_some() && this.can_go(d)).map(|d| d.name.clone()).collect();
                    this.picked.extend(all);
                }
                cx.notify();
            })))
        })
    }
}

fn small(t: impl Into<SharedString>, color: Rgba) -> Div {
    text(t, 11., color).line_height(px(14.))
}

impl Render for CleanupView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &super::palette_for(self.force_dark, window);
        let warning = p.readable_tint(p.modified);
        let chosen = self.chosen();
        let mut body = div().flex().flex_col().flex_1().min_h_0().gap(px(12.)).p(px(16.));
        match &self.found {
            None => body = body.child(div().flex().flex_1().items_start().gap(px(8.)).child(icon("loader-circle", 12., p.secondary)).child(small(tr("Fetching and looking for merged branches…"), p.secondary))),
            Some(found) if found.is_empty() => {
                body = body.child(text(tr("Everything is tidy: no merged branches left."), 13., p.text).line_height(px(17.)).flex_1());
            }
            Some(found) => {
                body = body
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(text(tr("Ticked branches are contained in the branch named beside them. No commits get lost."), 13., p.text).line_height(px(17.)))
                            .child(small(tr("Not listed: branches that aren't merged, main branches, the checked-out one and open pull requests."), p.secondary)),
                    )
                    .child(self.places(found, p, cx))
                    .child(self.list(found, p, cx));
            }
        }
        if self.server && chosen.iter().any(|d| d.remote.is_some()) {
            body = body.child(small(tr("This deletes the branches on the server for everyone."), warning));
        }
        if chosen.iter().any(|d| d.into.is_none()) {
            body = body.child(small(tr("Commits that are only here are lost with their branch."), warning));
        }
        if let Some(e) = &self.error {
            body = body.child(div().id("cleanup-error").max_h(px(90.)).overflow_y_scroll().child(small(e.clone(), p.readable_tint(p.deleted))));
        }
        let ok = !chosen.is_empty() && !self.running && self.found.is_some();
        let note = match (self.running && self.found.is_some(), self.deleted, chosen.len()) {
            (true, ..) => tr("Working…").to_string(),
            (_, 1, 0) => tr("1 branch deleted.").into(),
            (_, n, 0) if n > 1 => trf("%lld branches deleted.", &[&n]),
            (_, _, n) => trf("%lld selected", &[&n]),
        };
        let footer = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .px(px(16.))
            .py(px(12.))
            .border_t_1()
            .border_color(p.separator)
            .when(self.found.as_ref().is_some_and(|f| !f.is_empty()) || self.deleted > 0, |d| d.child(small(note, p.secondary)))
            .child(div().flex_1())
            .child(push_button("cleanup-close", tr("Close"), false, true, p).on_click(|_, window, _| window.remove_window()))
            .child(push_button("cleanup-delete", tr("Delete"), true, ok, p).when(ok, |d| d.on_click(cx.listener(|this, _, _, cx| this.delete(cx)))));
        let title_bar = super::frame::plain_title_bar(trf("Clean Up Branches – %@", &[&self.name]), p.content, p, window, cx);
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.content)
            .font_family(theme::FONT)
            .text_color(p.text)
            .key_context("CleanUpWindow")
            .track_focus(&self.focus)
            .on_action(|_: &CloseCleanUp, window, _| window.remove_window())
            .children(title_bar)
            .child(body)
            .child(footer);
        super::frame::frame(root.into_any_element(), p, window)
    }
}
