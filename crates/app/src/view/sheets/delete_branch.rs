//! Delete a branch (this app's own; the Mac app asks with an alert): one
//! question for the branch here, its copy on the server and its worktree.
//! Merged, all of it is ticked; otherwise only what is here, with what
//! would be lost.

use git_cowork_core::branch;
use git_cowork_core::cleanup::{self, Names, Standing};
use git_cowork_core::host::merge as api;
use git_cowork_core::i18n::{tr, trf};
use git_cowork_core::remote as names;
use git_cowork_core::worktree_removal::RemovalPlan;
use std::collections::HashSet;
use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{Sheet, SheetKind, tick_row};
use crate::theme::Palette;
use crate::view::changes::Refresh;
use crate::view::parts::AlertAction;
use crate::view::{HistoryView, icon, removals, text};

pub(super) struct DeleteBranch {
    standing: Standing,
    /// Its copy on the server: the remote, and its name there.
    there: Option<(String, String)>,
    /// An open pull request from it, which goes with that copy.
    pull: Option<i64>,
    /// The linked worktree that has it checked out.
    worktree: Option<(PathBuf, RemovalPlan)>,
    /// The main worktree, when that has it checked out.
    detach: Option<PathBuf>,
    /// Commits no other branch has, here or on the server.
    only_here: String,
    here: bool,
    server: bool,
}

impl HistoryView {
    /// Asks about deleting the local branch `name`. Looks at it first.
    pub(in crate::view) fn ask_delete_branch(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(info) = self.repo.branches.get(&name).cloned() else { return };
        let holds = self.repo.worktrees.iter().find(|w| w.holds(name.as_str())).cloned();
        // Not for the branch of this tab: it has to switch away first.
        if holds.as_ref().is_some_and(|w| w.path == self.repo.path || w.in_progress.is_some() || removals::contains(&w.path, cx)) {
            return;
        }
        let upstream = info.upstream.filter(|u| !info.upstream_gone && self.repo.remotes.contains(u));
        let same_name = || self.default_remote().map(|r| format!("{r}/{name}")).filter(|u| self.repo.remotes.contains(u));
        let there = upstream.or_else(same_name).and_then(|u| names::split_remote(&u, &self.repo.remote_names).map(|(r, b)| (r.to_string(), b.to_string())));
        let pull = there.as_ref().and_then(|(_, b)| self.host_menu.pulls.iter().find(|p| !p.is_from_fork && p.branch == *b)).map(|p| p.number);
        let (root, default) = (self.repo.path.clone(), self.base_branch_name());
        cx.spawn_in(window, async move |this, cx| {
            let n = name.clone();
            let found = cx
                .background_executor()
                .spawn(async move {
                    let none = HashSet::new();
                    let asked = Names { remote: there.as_ref().map(|t| t.0.as_str()), default: &default, asked: &none, bases: &none };
                    let standing = cleanup::standing(&root, &asked, &n, there.as_ref().map_or(&n, |t| &t.1));
                    let worktree = holds.as_ref().filter(|w| !w.is_main).map(|w| (w.path.clone(), RemovalPlan::look(&w.path, w.changes > 0)));
                    let detach = holds.filter(|w| w.is_main && !w.is_bare).map(|w| w.path);
                    let there = there.filter(|_| standing.remote.is_some());
                    let merged = standing.into.is_some();
                    DeleteBranch {
                        server: merged && pull.is_none() && there.is_some(),
                        // Something in its worktree would be lost: a decision of its own.
                        here: worktree.as_ref().is_none_or(|(_, p)| p.loses_nothing()),
                        only_here: branch::only_on_branch_message(&root, &n),
                        pull: pull.filter(|_| there.is_some()),
                        standing,
                        there,
                        worktree,
                        detach,
                    }
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                if found.standing.local.is_none() || this.modal_open() {
                    return;
                }
                this.open_sheet(SheetKind::DeleteBranch { name }, window, cx);
                if let Some(s) = this.sheet.as_mut() {
                    s.delete = Some(found);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// Whether the confirm button can be pressed.
pub(super) fn state(s: &Sheet) -> bool {
    s.delete.as_ref().is_some_and(|d| d.here || d.server)
}

/// The worktree first, since git keeps a branch that is checked out, then
/// the branch here, last the one on the server.
pub(super) fn submit(this: &mut HistoryView, name: String, window: &mut Window, cx: &mut Context<HistoryView>) {
    let Some(d) = this.sheet.as_mut().and_then(|s| s.delete.take()) else { return };
    this.close_sheet(window, cx);
    let info = this.repo.branches.get(&name).cloned().unwrap_or_default();
    let (here, server, again) = (d.here, d.server, name.clone());
    let (local, remote, there, detach) = (d.standing.local.unwrap_or_default(), d.standing.remote.unwrap_or_default(), d.there, d.detach);
    let main = this.main_worktree();
    let branches: AlertAction = Box::new(move |this, window, cx| {
        this.run_git(
            "Delete branch",
            Refresh::All,
            move |root| {
                let mut undo = None;
                if here {
                    undo = match &detach {
                        Some(main) => branch::delete_local_detaching(root, main, &name, &info)?,
                        None => api::delete_merged_local(root, &name, &local, &info)?,
                    };
                }
                // The local branch is gone either way: keep its undo.
                let failed = there.filter(|_| server).and_then(|(r, b)| api::delete_merged_remote(root, &r, &b, &remote).err());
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
    });
    let Some((path, plan)) = d.worktree.filter(|_| here) else {
        branches(this, window, cx);
        return;
    };
    this.if_still_loses_nothing(
        path.clone(),
        plan.clone(),
        window,
        cx,
        move |this, window, cx| this.remove_in_background(path, plan.force, main, false, Some(branches), window, cx),
        // Something was written there since: shows that, asks again.
        move |this, window, cx| this.ask_delete_branch(again, window, cx),
    );
}

/// The sheet: title, body, confirm button.
pub(super) fn body(s: &Sheet, name: &str, p: &Palette, cx: &mut Context<HistoryView>) -> (String, Div, &'static str) {
    let title = trf("Delete %@?", &[&name]);
    let mut body = div().flex().flex_col().gap(px(12.));
    let Some(d) = s.delete.as_ref() else { return (title, body, tr("Delete")) };
    let warning = p.readable_tint(p.modified);
    let (mark, color, says) = match &d.standing.into {
        Some(into) => ("circle-check", p.added, trf("It is merged: %@ has everything in it.", &[into])),
        None => ("triangle-alert", p.modified, format!("{} {}", tr("It isn't merged."), d.only_here)),
    };
    body = body.child(
        div().flex().items_start().gap(px(8.)).child(icon(mark, 15., color)).child(text(says, 13., p.text).line_height(px(17.)).flex_1().min_w_0()),
    );

    let flip = |change: fn(&mut DeleteBranch)| {
        cx.listener(move |this: &mut HistoryView, _: &ClickEvent, _, cx| {
            if let Some(d) = this.sheet.as_mut().and_then(|s| s.delete.as_mut()) {
                change(d);
            }
            cx.notify();
        })
    };
    let mut here = vec![];
    if let Some(main) = &d.detach {
        here.push((trf("It is checked out in the main worktree %@, which stays on the same commit without a branch (detached HEAD).", &[&main.display()]), p.secondary));
    }
    let mut rows = div().flex().flex_col().gap(px(10.)).child(tick_row("delete-here", tr("On this computer"), d.here, true, here, p).on_click(flip(|d| d.here = !d.here)));
    if let Some((path, plan)) = &d.worktree {
        let mut details = vec![(path.display().to_string(), p.secondary)];
        if plan.changes {
            details.push((tr("It has uncommitted changes. They will be lost for good.").into(), warning));
        }
        details.extend(plan.submodule_commits_message().map(|m| (m, warning)));
        // Git keeps a branch that is checked out: one doesn't go without the other.
        rows = rows.child(tick_row("delete-worktree", tr("Its worktree"), d.here, true, details, p).on_click(flip(|d| d.here = !d.here)));
    }
    if let Some((remote, there)) = &d.there {
        let mut details = vec![];
        if there != name {
            details.push((trf("It is called %@ there.", &[there]), p.secondary));
        }
        details.push((tr("This deletes the branch on the server for everyone.").into(), if d.server { warning } else { p.secondary }));
        if let Some(n) = d.pull {
            details.push((trf("Pull request #%lld is still open and would be closed.", &[&n]), warning));
        }
        rows = rows.child(tick_row("delete-server", trf("On %@", &[remote]), d.server, true, details, p).on_click(flip(|d| d.server = !d.server)));
    }
    body = body.child(rows);
    if d.here {
        let undo = if d.worktree.is_some() { tr("Undo (Ctrl+Z) brings the branch back, but not the worktree's folder.") } else { tr("Undo (Ctrl+Z) brings the branch back until you run another git command.") };
        body = body.child(text(git_cowork_core::shortcuts::labels(undo), 11., p.secondary).line_height(px(14.)));
    }
    (title, body, tr("Delete"))
}
