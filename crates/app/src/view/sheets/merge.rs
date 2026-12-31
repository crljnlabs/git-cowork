//! Merge Pull Request (this app's own; the Mac app only opens the pull
//! request's page): asks GitHub whether it can be merged, merges it, and once
//! GitHub says it is merged offers to delete what is left of it: the branch
//! on the server, its worktree and the branch here.

use git_cowork_core::i18n::{tr, trf};
use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::host::{HostPull, Leftover, Leftovers, MergeMethod, MergeRules, MergeState, MergeStatus, MergedPull};
use git_cowork_core::host as api;

use super::{Sheet, SheetKind, check_box, popup};
use crate::theme::{self, Palette, alpha};
use crate::view::changes::Refresh;
use crate::view::host::{self, HostStatus, MergeProblem};
use crate::view::menu::MenuItem;
use crate::view::parts::AlertAction;
use crate::view::{HistoryView, icon, text};

pub(super) struct MergeSheet {
    pull: HostPull,
    /// What GitHub says; None while it is asked.
    info: Option<(MergeRules, MergeStatus)>,
    /// Once merged: what is left of it, None for a fork's branch (not ours).
    merged: Option<MergedPull>,
    left: Leftovers,
    /// Ticked: the branch on the server, the worktree, the branch here.
    remote: bool,
    worktree: bool,
    local: bool,
}

impl MergeSheet {
    fn new(pull: HostPull) -> Self {
        MergeSheet { pull, info: None, merged: None, left: Leftovers::default(), remote: false, worktree: false, local: false }
    }

    fn method(&self, mode: usize) -> Option<MergeMethod> {
        self.info.as_ref()?.0.methods.get(mode).copied()
    }

    /// A branch goes only together with the worktree that has it.
    fn local_can_go(&self) -> bool {
        self.left.local.is_some() && (self.left.worktree.is_none() || self.worktree)
    }

    fn deletes_local(&self) -> bool {
        self.local && self.local_can_go()
    }

    fn ticked(&self) -> bool {
        self.remote || self.worktree || self.deletes_local()
    }
}

/// Fills in the pull request once the sheet is open, and asks GitHub.
pub(super) fn opened(this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>) {
    let Some(SheetKind::MergePull { number }) = this.sheet.as_ref().map(|s| s.kind.clone()) else { return };
    let pull = this.host_menu.pulls.iter().find(|p| p.number == number).cloned();
    let Some(pull) = pull else {
        this.sheet = None;
        return;
    };
    if let Some(s) = this.sheet.as_mut() {
        s.merge = Some(MergeSheet::new(pull));
        s.mode = 0;
    }
    load(this, number, window, cx);
}

fn load(this: &mut HistoryView, number: i64, window: &mut Window, cx: &mut Context<HistoryView>) {
    let Some(status) = this.host.clone() else { return };
    let job = HostStatus::merge_info(&status, number, cx);
    cx.spawn_in(window, async move |this, cx| {
        let info = job.await;
        this.update_in(cx, |this, window, cx| {
            // Closed meanwhile, or about another pull request by now.
            let Some(s) = this.sheet.as_mut().filter(|s| s.kind == SheetKind::MergePull { number } && !s.running) else { return };
            match info {
                Ok(info) => {
                    let merged = info.1.state == MergeState::Merged;
                    if let Some(m) = s.merge.as_mut() {
                        m.info = Some(info);
                    }
                    // Merged on GitHub since the list was read.
                    if merged {
                        s.running = true;
                        status.update(cx, |h, cx| h.forget_pull(number, cx));
                        after_merge(this, window, cx);
                    }
                }
                Err(e) => s.error = Some(e),
            }
            cx.notify();
        })
        .ok();
    })
    .detach();
}

/// Whether the confirm button can be pressed.
pub(super) fn state(s: &Sheet) -> bool {
    let Some(m) = s.merge.as_ref() else { return false };
    match s.kind {
        SheetKind::MergePull { .. } => m.info.as_ref().is_some_and(|(_, st)| st.state.can_merge()) && m.method(s.mode).is_some(),
        _ => m.left.is_empty() || m.ticked(),
    }
}

pub(super) fn submit(this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>) {
    let Some(s) = this.sheet.as_mut() else { return };
    let Some(m) = s.merge.as_ref() else { return };
    let SheetKind::MergePull { number } = s.kind else { return tidy_up(this, window, cx) };
    let (Some(method), Some((_, status))) = (m.method(s.mode), m.info.as_ref()) else { return };
    let sha = status.head_sha.clone();
    let Some(host) = this.host.clone() else { return };
    s.running = true;
    s.error = None;
    let job = HostStatus::merge_pull(&host, number, sha, method, cx);
    cx.spawn_in(window, async move |this, cx| {
        let done = job.await;
        this.update_in(cx, |this, window, cx| {
            match done {
                Ok(()) => after_merge(this, window, cx),
                Err(problem) => {
                    let Some(s) = this.sheet.as_mut() else { return };
                    s.running = false;
                    match problem {
                        MergeProblem::Other(e) => s.error = Some(e),
                        MergeProblem::HeadMoved => {
                            s.error = Some(tr("The branch has got new commits meanwhile, so nothing was merged. Have a look at them, then merge again.").into());
                            if let Some(m) = s.merge.as_mut() {
                                m.info = None;
                            }
                            load(this, number, window, cx);
                            this.update_host_status(true, cx);
                        }
                    }
                }
            }
            cx.notify();
        })
        .ok();
    })
    .detach();
    cx.notify();
}

/// It is merged: brings that here (fetch), then looks at what is left.
fn after_merge(this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>) {
    let default_branch = this.base_branch_name();
    let remote = this.default_remote();
    let based_on = |branch: &str| this.host_menu.pulls.iter().filter(|p| p.base == branch).map(|p| p.number).collect::<Vec<_>>();
    let Some(m) = this.sheet.as_ref().and_then(|s| s.merge.as_ref()) else { return };
    let merged = remote.filter(|_| !m.pull.is_from_fork).map(|remote| MergedPull {
        number: m.pull.number,
        branch: m.pull.branch.clone(),
        base: m.pull.base.clone(),
        head_sha: m.info.as_ref().map(|(_, st)| st.head_sha.clone()).unwrap_or_else(|| m.pull.head_sha.clone()),
        remote,
        host_deletes: m.info.as_ref().is_some_and(|(r, _)| r.deletes_branch),
        based_on_it: based_on(&m.pull.branch),
        default_branch,
    });
    let fetch_from = merged.as_ref().map(|p| p.remote.clone()).or_else(|| this.default_remote());
    look(this, m.pull.clone(), merged, fetch_from, window, cx);
}

/// Looks at what is left (after fetching from `fetch`) and shows it.
fn look(this: &mut HistoryView, pull: HostPull, merged: Option<MergedPull>, fetch: Option<String>, window: &mut Window, cx: &mut Context<HistoryView>) {
    let root = this.repo.path.clone();
    let worktrees = this.repo.worktrees.clone();
    cx.spawn_in(window, async move |this, cx| {
        // RepoModel.waitForAutoFetch: two fetches at once fight over locks.
        for _ in 0..150 {
            if fetch.is_none() || !this.update(cx, |this, _| this.auto_fetch.running).unwrap_or(false) {
                break;
            }
            cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
        }
        let (number, sha, m) = (pull.number, merged.as_ref().map(|m| m.head_sha.clone()).unwrap_or_else(|| pull.head_sha.clone()), merged.clone());
        let (fetched, left) = cx
            .background_executor()
            .spawn(async move {
                let fetched = fetch.map(|remote| api::fetch_merged(&root, &remote, number, &sha));
                (fetched, m.map(|m| Leftovers::look(&root, &m, &worktrees)).unwrap_or_default())
            })
            .await;
        this.update_in(cx, |this, window, cx| {
            show(this, pull, merged, left, window, cx);
            if let Some(fetched) = fetched {
                if let (Err(e), Some(s)) = (fetched, this.sheet.as_mut()) {
                    s.error = Some(trf("It is merged, but fetching it from the server failed: %@", &[&e.message.trim()]));
                }
                this.refresh(Refresh::All, cx);
                this.update_host_status(true, cx);
            }
        })
        .ok();
    })
    .detach();
}

fn show(this: &mut HistoryView, pull: HostPull, merged: Option<MergedPull>, mut left: Leftovers, window: &mut Window, cx: &mut Context<HistoryView>) {
    // This tab shows the worktree and has nowhere else to go.
    if left.worktree.is_some() && left.worktree_path == this.repo.path && !this.can_leave_for_main_worktree() {
        left.worktree = None;
        left.local = None;
        left.local_stays = Some(tr("This tab shows its worktree.").into());
    }
    if let Some(s) = this.sheet.as_mut() {
        s.running = false;
    }
    this.open_sheet(SheetKind::PullMerged { number: pull.number }, window, cx);
    let on = |l: &Option<Leftover>| l.as_ref().is_some_and(|l| l.suggested);
    if let Some(s) = this.sheet.as_mut() {
        s.merge = Some(MergeSheet { remote: on(&left.remote), worktree: on(&left.worktree), local: on(&left.local), merged, left, ..MergeSheet::new(pull) });
    }
    cx.notify();
}

/// Deletes what is ticked: the worktree first, since git keeps a branch that
/// is checked out, then the branch here, last the one on the server.
fn tidy_up(this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>) {
    let Some(m) = this.sheet.as_mut().and_then(|s| s.merge.take()) else { return };
    this.close_sheet(window, cx);
    let local = m.deletes_local();
    let Some(merged) = m.merged.clone().filter(|_| m.ticked()) else { return };
    let (pull, left, remote) = (m.pull, m.left, m.remote);

    let branches: Option<AlertAction> = (local || remote).then(|| {
        let info = this.repo.branches.get(&merged.branch).cloned().unwrap_or_default();
        let base_is_free = !this.repo.worktrees.iter().any(|w| !w.is_main && w.holds(&merged.base));
        let (p, l) = (merged.clone(), left.clone());
        Box::new(move |this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>| {
            this.run_git(
                "Delete branch",
                Refresh::All,
                move |root| {
                    let mut undo = None;
                    if local {
                        if let Some(main) = &l.leaves {
                            api::leave_branch(main, &p.remote, &p.base, base_is_free)?;
                        }
                        undo = api::delete_merged_local(root, &p.branch, &l.local_tip, &info)?;
                    }
                    // The local branch is gone either way: keep its undo.
                    let failed = remote.then(|| api::delete_merged_remote(root, &p.remote, &p.branch, &l.remote_tip).err()).flatten();
                    Ok((undo, failed))
                },
                |this, done, _, cx| {
                    let Some((undo, failed)) = done else { return };
                    if undo.is_some() {
                        this.last_undo = undo;
                    }
                    if let Some(e) = failed {
                        this.report(tr("Delete remote branch"), e, cx);
                    }
                },
                window,
                cx,
            )
        }) as AlertAction
    });

    if !m.worktree {
        if let Some(branches) = branches {
            branches(this, window, cx);
        }
        return;
    }
    let path = left.worktree_path.clone();
    let main = this.main_worktree();
    let current = path == this.repo.path;
    let force = left.plan.force;
    this.if_still_loses_nothing(
        path.clone(),
        left.plan.clone(),
        window,
        cx,
        move |this, window, cx| this.remove_in_background(path, force, main, current, branches, window, cx),
        // Something was written there since: shows that, asks again.
        move |this, window, cx| look(this, pull, Some(merged), None, window, cx),
    );
}

// -------------------------------------------------------------------- drawing

fn small(t: impl Into<SharedString>, color: Rgba) -> Div {
    text(t, 11., color).line_height(px(14.))
}

/// The orange box of the other sheets, with a button when there is one.
fn notice(message: String, button: Option<AnyElement>, p: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .p(px(10.))
        .rounded(px(8.))
        .bg(alpha(p.modified, 0.12))
        .child(icon("triangle-alert", 14., p.modified))
        .child(div().flex_1().min_w_0().child(small(message, p.text)))
        .children(button)
}

/// "Merge…" next to a pull request, "Open on github.com" in the notice.
pub(in crate::view) fn small_button(id: impl Into<ElementId>, title: impl Into<SharedString>, color: Rgba, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .h(px(22.))
        .px(px(10.))
        .rounded(px(6.))
        .bg(alpha(color, 0.18))
        .cursor_pointer()
        .child(text(title, 11., p.readable_tint(color)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap())
}

fn branch_line(pull: &HostPull, p: &Palette) -> Div {
    text(format!("{} → {}", pull.branch, pull.base), 11., p.secondary).font_family(theme::MONO).min_w_0().truncate()
}

/// The Merge sheet: title, body, confirm button.
pub(super) fn merge_body(this: &HistoryView, s: &Sheet, number: i64, p: &Palette, cx: &mut Context<HistoryView>) -> (String, Div, &'static str) {
    let title = trf("Merge Pull Request #%lld", &[&number]);
    let mut body = div().flex().flex_col().gap(px(12.));
    let Some(m) = s.merge.as_ref() else { return (title, body, tr("Merge")) };
    body = body.child(
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(text(m.pull.title.clone(), 13., p.text).font_weight(FontWeight::MEDIUM).line_height(px(17.)))
            .child(branch_line(&m.pull, p)),
    );
    let Some(host_status) = this.host.as_ref().map(|h| h.read(cx)) else { return (title, body, tr("Merge")) };
    // Of the commit that would be merged, which can be newer than the list's.
    let head = m.info.as_ref().map_or(&m.pull.head_sha, |(_, st)| &st.head_sha);
    if let Some(ci) = host_status.ci.get(head)
        && let Some(state) = ci.state()
    {
        body = body.child(div().flex().items_center().gap(px(6.)).child(host::ci_badge(state, 13., 1., p)).child(text(host::ci_summary(ci), 11., p.secondary)));
    }
    let web = m.pull.web_url.clone();
    let host_name = host_status.links.host.clone();
    match &m.info {
        None if s.error.is_none() => {
            body = body.child(div().flex().items_center().gap(px(6.)).child(icon("loader-circle", 12., p.secondary)).child(small(MergeState::Checking.note().unwrap_or_default(), p.secondary)));
        }
        None => {}
        Some((rules, status)) => {
            if status.state.can_merge()
                && let Some(method) = m.method(s.mode)
            {
                let methods = rules.methods.clone();
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(div().flex().child(popup("merge-method", method.title().into(), p).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            let cur = this.sheet.as_ref().map(|s| s.mode);
                            let items = methods
                                .iter()
                                .enumerate()
                                .map(|(i, me)| {
                                    MenuItem::new(me.title(), move |this, _, cx| {
                                        if let Some(s) = this.sheet.as_mut() {
                                            s.mode = i;
                                        }
                                        cx.notify();
                                    })
                                    .checked(cur == Some(i))
                                })
                                .collect();
                            this.open_menu(ev.position(), items, cx);
                        }))))
                        .child(small(method.explanation(), p.secondary)),
                );
            }
            if let Some(note) = status.state.note() {
                let button = web.filter(|_| !status.state.can_merge()).map(|u| {
                    small_button("merge-open", trf("Open on %@", &[&host_name]), p.modified, p)
                        .on_click(move |_, _, _| {
                            let _ = crate::external::open(&u);
                        })
                        .into_any_element()
                });
                body = body.child(notice(note.into(), button, p));
            }
            // Commits made here since the last push aren't part of it.
            if !m.pull.is_from_fork {
                match this.repo.branches.get(&m.pull.branch).map_or(0, |b| b.ahead) {
                    0 => {}
                    1 => body = body.child(notice(trf("1 commit on %@ isn't pushed yet and won't be merged.", &[&m.pull.branch]), None, p)),
                    n => body = body.child(notice(trf("%lld commits on %@ aren't pushed yet and won't be merged.", &[&n, &m.pull.branch]), None, p)),
                }
            }
        }
    }
    (title, body, tr("Merge"))
}

/// The sheet after merging: title, body, confirm button.
pub(super) fn merged_body(this: &HistoryView, s: &Sheet, number: i64, p: &Palette, cx: &mut Context<HistoryView>) -> (String, Div, &'static str) {
    let title = trf("#%lld is merged", &[&number]);
    let mut body = div().flex().flex_col().gap(px(12.));
    let Some(m) = s.merge.as_ref() else { return (title, body, "OK") };
    body = body.child(
        div()
            .flex()
            .items_start()
            .gap(px(8.))
            .child(icon("circle-check", 16., p.added))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(text(m.pull.title.clone(), 13., p.text).font_weight(FontWeight::MEDIUM).line_height(px(17.)))
                    .child(branch_line(&m.pull, p)),
            ),
    );
    let stays = m.left.local_stays.clone().map(|why| small(trf("The branch %@ stays here. %@", &[&m.pull.branch, &why]), p.secondary));
    let (Some(merged), false) = (&m.merged, m.left.is_empty()) else {
        return (title, body.children(stays), "OK");
    };

    // One row: the tick, what goes, and under it what to know about it.
    let row = |id: &'static str, title: String, on: bool, enabled: bool, details: Vec<(String, Rgba)>, toggle: fn(&mut MergeSheet), cx: &mut Context<HistoryView>| {
        div()
            .id(id)
            .flex()
            .items_start()
            .gap(px(8.))
            .when(!enabled, |d| d.opacity(0.45))
            .child(div().pt(px(1.)).child(check_box(on, p)))
            .child(div().flex().flex_col().flex_1().min_w_0().gap(px(2.)).child(text(title, 13., p.text).line_height(px(16.))).children(details.into_iter().map(|(t, c)| small(t, c))))
            .when(enabled, |d| {
                d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(m) = this.sheet.as_mut().and_then(|s| s.merge.as_mut()) {
                        toggle(m);
                    }
                    cx.notify();
                }))
            })
    };
    let warning = p.readable_tint(p.modified);
    let note = |l: &Leftover| l.note.clone().map(|n| (n, warning));
    let mut rows = div().flex().flex_col().gap(px(10.));
    if let Some(l) = &m.left.remote {
        rows = rows.child(row("tidy-remote", trf("Delete %@ on %@", &[&merged.branch, &merged.remote]), m.remote, true, note(l).into_iter().collect(), |m| m.remote = !m.remote, cx));
    }
    if let Some(l) = &m.left.worktree {
        let folder: PathBuf = m.left.worktree_path.clone();
        let mut details = vec![(folder.display().to_string(), p.secondary)];
        if folder == this.repo.path {
            details.push((tr("This tab then shows the main worktree.").into(), p.secondary));
        }
        details.extend(note(l));
        rows = rows.child(row("tidy-worktree", tr("Remove its worktree").into(), m.worktree, true, details, |m| m.worktree = !m.worktree, cx));
    }
    if let Some(l) = &m.left.local {
        let mut details: Vec<_> = note(l).into_iter().collect();
        if m.left.leaves.is_some() {
            let base_is_free = !this.repo.worktrees.iter().any(|w| !w.is_main && w.holds(&merged.base));
            let what = if base_is_free { trf("It is checked out in the main worktree, which switches to %@.", &[&merged.base]) } else { tr("It is checked out in the main worktree, which stays on the same commit without a branch (detached HEAD).").into() };
            details.push((what, p.secondary));
        }
        if !m.local_can_go() {
            details.push((tr("Only together with its worktree.").into(), p.secondary));
        }
        rows = rows.child(row("tidy-local", trf("Delete the local branch %@", &[&merged.branch]), m.deletes_local(), m.local_can_go(), details, |m| m.local = !m.local, cx));
    }
    body = body.child(rows).children(stays);
    (title, body, tr("Clean Up"))
}
