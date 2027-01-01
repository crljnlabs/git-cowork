//! Right-click menus on history rows (HistoryContextMenu.swift): always the
//! same sections in the same order (the branch, bringing changes together,
//! working with others, new things from the commit, changing history,
//! copying, removing). One branch shares the sections with the commit;
//! several get a submenu each.

use git_cowork_core::i18n::{tr, trf};
use std::path::{Path, PathBuf};

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::branch::{self, LocalBranch};
use git_cowork_core::git::Commit;
use git_cowork_core::names;
use git_cowork_core::run::{self, GitError};
use git_cowork_core::undo::{ResetMode, UndoRecord};
use git_cowork_core::worktree_checkout::{self, WorktreeCheckout};
use git_cowork_core::worktree_removal::RemovalPlan;

use super::HistoryView;
use super::changes::Refresh;
use super::menu::{MenuItem, sections};
use super::parts::{AlertButton, Role};
use super::sheets::SheetKind;
use crate::external;

#[derive(Default)]
struct BranchSections {
    branch: Vec<MenuItem>,
    integrate: Vec<MenuItem>,
    collaborate: Vec<MenuItem>,
    copy: Vec<MenuItem>,
    /// The branch's page on the host, apart from what only copies.
    browse: Vec<MenuItem>,
    remove: Vec<MenuItem>,
}

pub(super) fn copy_item(title: &str, value: String) -> MenuItem {
    MenuItem::new(title, move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(value)))
}

impl HistoryView {
    /// Runs an action that may move HEAD and keeps its undo record.
    pub(super) fn undoable(
        &mut self,
        label: &'static str,
        job: impl FnOnce(&Path) -> Result<Option<UndoRecord>, GitError> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_git(
            label,
            Refresh::All,
            job,
            |this, rec, _, _| {
                if let Some(Some(r)) = rec {
                    this.last_undo = Some(r);
                }
            },
            window,
            cx,
        );
    }

    pub(super) fn simple(&mut self, label: &'static str, job: impl FnOnce(&Path) -> Result<(), GitError> + Send + 'static, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git(label, Refresh::All, job, |_, _, _, _| {}, window, cx);
    }

    /// Another worktree that has `branch` checked out.
    fn other_worktree(&self, branch: &str) -> Option<PathBuf> {
        self.repo.worktrees.iter().find(|w| w.holds(branch) && w.path != self.repo.path).map(|w| w.path.clone())
    }

    /// The worktree other than this tab's that has `branch` checked out.
    fn other_worktree_entry(&self, branch: &str) -> Option<&git_cowork_core::git::Worktree> {
        self.repo.worktrees.iter().find(|w| w.holds(branch) && w.path != self.repo.path)
    }

    /// The folder for a branch's "Open Worktree in Terminal" and "Copy
    /// Worktree Path": the worktree that has it checked out, this tab's too.
    /// None in a repository without linked worktrees, and for a bare one.
    fn worktree_folder(&self, branch: &str) -> Option<PathBuf> {
        if self.repo.worktrees.len() < 2 {
            return None;
        }
        self.repo.worktrees.iter().find(|w| w.holds(branch) && !w.is_bare).map(|w| w.path.clone())
    }

    fn worktree_terminal_item(&self, branch: &str) -> Option<MenuItem> {
        let path = self.worktree_folder(branch)?;
        Some(MenuItem::new(tr("Open Worktree in Terminal"), move |this, _, cx| this.open_terminal_in(&path, cx)))
    }

    fn worktree_path_item(&self, branch: &str) -> Option<MenuItem> {
        self.worktree_folder(branch).map(|p| copy_item(tr("Copy Worktree Path"), p.to_string_lossy().into_owned()))
    }

    pub(super) fn current(&self) -> String {
        self.repo.status.branch.clone().unwrap_or_else(|| "HEAD".into())
    }

    /// The remote branch Pull brings `local` up to: its upstream, else the
    /// same name on a remote (RepoModel.pullSource).
    fn pull_source(&self, name: &str, info: &LocalBranch) -> Option<String> {
        match &info.upstream {
            Some(up) => (!info.upstream_gone && self.repo.remotes.contains(up)).then(|| up.clone()),
            None => self.repo.remote_names.iter().map(|r| format!("{r}/{name}")).find(|r| self.repo.remotes.contains(r)),
        }
    }

    pub(super) fn checkout_local(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.checkout_branch(name, None, false, window, cx);
    }

    pub(super) fn checkout_remote(&mut self, remote_ref: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(local) = names::split_remote(&remote_ref, &self.repo.remote_names).map(|(_, b)| b.to_string()) else { return };
        self.checkout_branch(local, Some(remote_ref), false, window, cx);
    }

    /// RepoActions.checkout (git-cowork PR #61): with more than one
    /// worktree, WorktreeCheckout decides where the branch goes, without
    /// asking. One another worktree has opens that worktree; in a linked
    /// worktree any other branch is checked out in the main worktree, which
    /// then opens. A linked worktree keeps its branch. `remote_ref`: a remote
    /// branch whose local branch `local` is checked out (a new tracking one
    /// if there is none). `pull`: catch up with it afterwards
    /// (checkoutAndPull). git-cowork does so only when the branch is checked
    /// out in this tab; Linux also in the worktree it opens (the user asked
    /// for it: a double-click on origin/main only switched to main there).
    fn checkout_branch(&mut self, local: String, remote_ref: Option<String>, pull: bool, window: &mut Window, cx: &mut Context<Self>) {
        let pull_from = remote_ref.clone().filter(|_| pull);
        let resolved = worktree_checkout::resolve(&local, &self.repo.path, &self.repo.worktrees);
        // A worktree in the middle of a rebase (or merge) only opens: a pull
        // there would act on the half-done state.
        let busy = |p: &PathBuf| self.repo.worktrees.iter().any(|w| &w.path == p && w.in_progress.is_some());
        let pull_from = pull_from.filter(|_| !matches!(&resolved, WorktreeCheckout::Open(h) if busy(h)));
        match (resolved, pull_from) {
            (WorktreeCheckout::Here, _) => self.checkout_here(local, remote_ref, pull, window, cx),
            (WorktreeCheckout::Open(holder), Some(r)) => self.catch_up_elsewhere(holder, false, r, local, window, cx),
            (WorktreeCheckout::Open(holder), None) => self.open_worktree_here(holder, cx),
            (WorktreeCheckout::InMain(main), Some(r)) => self.catch_up_elsewhere(main, true, r, local, window, cx),
            (WorktreeCheckout::InMain(main), None) => self.checkout_in_main(local, remote_ref, main, window, cx),
        }
    }

    /// The pull of checkout_and_pull in another worktree, `path`: check the
    /// existing branch `local` out there first when `checkout`, fetch it and
    /// fast-forward it (RepoModel.catchUp; with both sides moved nothing
    /// happens until merge or rebase is chosen), then show that worktree.
    /// What the pull found is shown once it has loaded, so merge or rebase
    /// act on it. A failed checkout (changes in the way) stays here.
    fn catch_up_elsewhere(&mut self, path: PathBuf, checkout: bool, remote_ref: String, local: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(remote) = names::split_remote(&remote_ref, &self.repo.remote_names).map(|(r, _)| r.to_string()) else { return };
        let (p, l) = (path.clone(), local.clone());
        self.run_git(
            tr("Pull"),
            Refresh::All,
            move |_| {
                // Its undo record belongs to that worktree, not this tab.
                if checkout {
                    branch::checkout_local(&p, &l)?;
                }
                Ok(git_cowork_core::remote::fetch_and_catch_up(&p, &remote, &l))
            },
            move |this, res, _, cx| {
                // None: the checkout failed and was reported.
                let Some(pulled) = res else { return };
                this.after_open = Some((path.clone(), Box::new(move |this, cx| this.show_pulled(pulled, remote_ref, local, cx))));
                this.open_worktree_after_action(path, cx);
            },
            window,
            cx,
        );
    }

    fn checkout_here(&mut self, local: String, remote_ref: Option<String>, pull: bool, window: &mut Window, cx: &mut Context<Self>) {
        match remote_ref {
            Some(r) if pull => self.pull_into(r, local, window, cx),
            Some(r) => {
                let exists = self.repo.locals.contains(&local);
                self.undoable(tr("Checkout"), move |root| branch::checkout_remote(root, &r, &local, exists), window, cx);
            }
            None => self.undoable(tr("Checkout"), move |root| branch::checkout_local(root, &local), window, cx),
        }
    }

    /// This tab shows a linked worktree: check `local` out in the main
    /// worktree, then go there. A failed switch (changes there in the way)
    /// shows git's message and stays in this tab.
    fn checkout_in_main(&mut self, local: String, remote_ref: Option<String>, main: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let exists = self.repo.locals.contains(&local);
        let m2 = main.clone();
        self.run_git(
            tr("Checkout"),
            Refresh::All,
            move |_| match &remote_ref {
                Some(r) => branch::checkout_remote(&m2, r, &local, exists),
                None => branch::checkout_local(&m2, &local),
            },
            // Its undo record belongs to the main worktree, not this tab.
            // None: it failed and was reported.
            move |this, done, _, cx| {
                if done.is_some() {
                    this.open_worktree_after_action(main, cx);
                }
            },
            window,
            cx,
        )
    }

    /// RepoActions.checkoutAndPull: double-click on a remote branch checks
    /// out its local branch (a new tracking one if there is none) and brings
    /// it up to date with the remote, asking first when both have new commits.
    pub(super) fn checkout_and_pull(&mut self, remote_ref: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(local) = names::split_remote(&remote_ref, &self.repo.remote_names).map(|(_, b)| b.to_string()) else { return };
        if !self.repo.locals.contains(&local) {
            self.checkout_remote(remote_ref, window, cx);
        } else if self.repo.status.branch.as_deref() == Some(local.as_str()) {
            self.pull_into(remote_ref, local, window, cx);
        } else {
            self.checkout_branch(local, Some(remote_ref), true, window, cx);
        }
    }

    /// The rest of checkoutAndPull, once the branch may be checked out here:
    /// check it out unless it is, fetch, and catch up.
    fn pull_into(&mut self, remote_ref: String, local: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(remote) = names::split_remote(&remote_ref, &self.repo.remote_names).map(|(r, _)| r.to_string()) else { return };
        let on_it = self.repo.status.branch.as_deref() == Some(local.as_str());
        let (l2, r2) = (local.clone(), remote.clone());
        // A checkout moves the recorded submodule commits too.
        self.run_pull(
            move |root| {
                let undo = if on_it { None } else { branch::checkout_local(root, &l2)? };
                Ok((undo, git_cowork_core::remote::fetch_and_catch_up(root, &r2, &l2)))
            },
            |(undo, pulled)| undo.is_some() || matches!(pulled, Ok(git_cowork_core::remote::PullResult::Done)),
            move |this, res, _, cx| {
                let Some((undo, pulled)) = res else { return };
                if let Some(u) = undo {
                    this.last_undo = Some(u);
                }
                this.show_pulled(pulled, remote_ref, local, cx);
            },
            window,
            cx,
        );
    }

    /// What checkoutAndPull's catch-up found: both sides moved (merge or
    /// rebase?), the remote branch is gone, or git stopped.
    fn show_pulled(&mut self, pulled: Result<git_cowork_core::remote::PullResult, GitError>, remote_ref: String, local: String, cx: &mut Context<Self>) {
        match pulled {
            Ok(git_cowork_core::remote::PullResult::Diverged { ahead, behind }) => self.ask_merge_or_rebase(&remote_ref, Some((remote_ref.clone(), local)), ahead, behind, false, cx),
            Ok(git_cowork_core::remote::PullResult::UpstreamGone) => self.inform(
                trf("%@ doesn't exist anymore", &[&remote_ref]),
                tr("It was probably deleted on the server, for example after its pull request was merged. Nothing was pulled. Push to create it again, or switch to another branch.").into(),
                cx,
            ),
            Ok(_) => {}
            Err(e) => self.report(tr("Pull"), e, cx),
        }
    }

    /// RepoActions.pull(branch:from:): the checked-out one pulls as the
    /// toolbar does; another one is fetched straight into (fast-forward
    /// only), and when both sides moved it offers to check it out and catch
    /// up there. Interim: the checked-out branch always pulls from its
    /// upstream (the Mac's checkoutAndPull for another source is missing).
    fn pull_branch(&mut self, local: String, source: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.repo.status.branch.as_deref() == Some(local.as_str()) {
            self.pull(git_cowork_core::remote::PullMode::Default, window, cx);
            return;
        }
        // RepoModel.refuseIfCheckedOutElsewhere: git won't move a branch
        // that another worktree has checked out.
        if let Some(wt) = self.repo.worktrees.iter().find(|w| w.holds(local.as_str()) && w.path != self.repo.path) {
            let path = wt.path.display().to_string();
            self.inform(
                trf("%@ is checked out in another worktree", &[&local]),
                trf("Git allows a branch in one worktree at a time. It's open in %@. Open that worktree instead, or create a new branch.", &[&path]),
                cx,
            );
            return;
        }
        let Some((remote, b)) = names::split_remote(&source, &self.repo.remote_names).map(|(r, b)| (r.to_string(), b.to_string())) else { return };
        let (l2, s2) = (local.clone(), source.clone());
        self.run_git(
            tr("Pull"),
            Refresh::All,
            move |root| match branch::pull_other(root, &remote, &b, &l2) {
                Ok(()) => Ok(None),
                Err(e) => {
                    let range = format!("refs/heads/{l2}...refs/remotes/{s2}");
                    let counts = run::text(root, &["rev-list", "--left-right", "--count", &range]);
                    match git_cowork_core::failure::CatchUp::from_rev_list(&counts) {
                        Some(git_cowork_core::failure::CatchUp::Diverged { ahead, behind }) => Ok(Some((ahead, behind))),
                        _ => Err(e),
                    }
                }
            },
            move |this, r, _, cx| {
                if let Some(Some((ahead, behind))) = r {
                    let l3 = local.clone();
                    this.alert(
                        trf("%@ and %@ both have new commits", &[&local, &source]),
                        trf("%@ has %lld commits that %@ doesn't, and %@ has %lld new ones. That needs a merge or a rebase, which only works on the checked-out branch. Check out %@ to choose one.", &[&local, &ahead, &source, &source, &behind, &local]),
                        None,
                        vec![
                            AlertButton::cancel(tr("Cancel")),
                            AlertButton::new(trf("Checkout %@", &[&local]), Role::Primary, move |this, window, cx| {
                                // Then catch up with the remote branch, where merge or rebase can run.
                                let l4 = l3.clone();
                                this.run_git(
                                    tr("Checkout"),
                                    Refresh::All,
                                    move |root| branch::checkout_local(root, &l4),
                                    |this, rec, window, cx| {
                                        // None: the checkout failed and was reported.
                                        if let Some(r) = rec {
                                            if r.is_some() {
                                                this.last_undo = r;
                                            }
                                            this.pull(git_cowork_core::remote::PullMode::Default, window, cx);
                                        }
                                    },
                                    window,
                                    cx,
                                )
                            }),
                        ],
                        cx,
                    );
                }
            },
            window,
            cx,
        );
    }

    fn push_branch(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let info = self.repo.branches.get(&name).cloned().unwrap_or_default();
        if info.upstream.is_none() {
            if self.repo.remote_names.is_empty() {
                self.publish_or_add_remote(Some(name), window, cx);
            } else {
                self.open_sheet(SheetKind::PushTarget { branch: name, force: false, other: false }, window, cx);
            }
            return;
        }
        // Checked like the toolbar's push: a branch the server has other
        // commits on says what they are.
        if let Some((r, b)) = info.upstream.as_deref().and_then(|u| git_cowork_core::remote::split_remote(u, &self.repo.remote_names)) {
            let (r, b) = (r.to_string(), b.to_string());
            self.push_checked(name, r, b, window, cx);
            return;
        }
        let fallback = self.repo.remote_names.iter().find(|r| *r == "origin").or(self.repo.remote_names.first()).cloned();
        let Some(args) = branch::push_arguments(&name, info.upstream.as_deref(), &self.repo.remote_names, fallback.as_deref()) else { return };
        self.simple(tr("Push"), move |root| branch::push_args(root, &args), window, cx);
    }

    /// Always asks first. `detach`: the main worktree that has the branch
    /// checked out and switches to a detached HEAD first (PR #54).
    fn delete_local_branch(&mut self, name: String, detach: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(info) = self.repo.branches.get(&name).cloned() else { return };
        let mut message = branch::only_on_branch_message(&self.repo.path, &name);
        if let Some(main) = &detach {
            let detached = trf(
                tr("%@ is checked out in the main worktree %@. It stays on the same commit there, without a branch (detached HEAD). Its files and uncommitted changes stay as they are."),
                &[&name, &main.display()],
            );
            message = format!("{detached} {message}");
        }
        message.push(' ');
        message.push_str(&git_cowork_core::shortcuts::labels(tr("Undo (Ctrl+Z) brings the branch back until you run another git command.")));
        let remote = info.upstream.clone().filter(|u| !info.upstream_gone && self.repo.remotes.contains(u));
        let delete = {
            let (name, info, detach) = (name.clone(), info.clone(), detach.clone());
            move |this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>| {
                this.undoable(
                    "Delete branch",
                    move |root| match &detach {
                        Some(main) => branch::delete_local_detaching(root, main, &name, &info),
                        None => branch::delete_local(root, &name, &info),
                    },
                    window,
                    cx,
                )
            }
        };
        let mut buttons = vec![AlertButton::cancel(tr("Cancel"))];
        if let Some(up) = remote
            && let Some((r, b)) = names::split_remote(&up, &self.repo.remote_names).map(|(r, b)| (r.to_string(), b.to_string()))
        {
            let (name, info, detach) = (name.clone(), info.clone(), detach.clone());
            buttons.push(AlertButton::new(trf("Delete Here and on %@", &[&r]), Role::Normal, move |this, window, cx| {
                this.run_git(
                    "Delete branch",
                    Refresh::All,
                    move |root| {
                        let rec = match &detach {
                            Some(main) => branch::delete_local_detaching(root, main, &name, &info)?,
                            None => branch::delete_local(root, &name, &info)?,
                        };
                        // The local branch is gone either way: keep its undo.
                        Ok((rec, branch::delete_remote(root, &r, &b).err()))
                    },
                    |this, res, _, cx| {
                        if let Some((rec, remote_err)) = res {
                            if let Some(r) = rec {
                                this.last_undo = Some(r);
                            }
                            if let Some(e) = remote_err {
                                this.report(tr("Delete remote branch"), e, cx);
                            }
                        }
                    },
                    window,
                    cx,
                )
            }));
        }
        buttons.push(AlertButton::new(tr("Delete"), Role::Destructive, delete));
        self.alert(trf("Delete %@?", &[&name]), message, None, buttons, cx);
    }

    fn delete_remote_branch(&mut self, remote_ref: String, cx: &mut Context<Self>) {
        let Some((r, b)) = names::split_remote(&remote_ref, &self.repo.remote_names).map(|(r, b)| (r.to_string(), b.to_string())) else { return };
        self.ask(
            trf("Delete %@ on %@?", &[&remote_ref, &r]),
            tr("This deletes the branch on the server for everyone.").into(),
            tr("Delete Remote Branch"),
            move |this, window, cx| this.simple(tr("Delete remote branch"), move |root| branch::delete_remote(root, &r, &b), window, cx),
            cx,
        );
    }

    fn cherry_pick(&mut self, c: &Commit, cx: &mut Context<Self>, window: &mut Window) {
        let sha = c.id.clone();
        if c.parents.len() < 2 {
            self.simple(tr("Cherry-pick"), move |root| branch::cherry_pick(root, &sha, false), window, cx);
            return;
        }
        let current = self.current();
        self.alert(
            trf("Cherry-pick the merge %@?", &[&&sha[..7]]),
            trf("%@\n\nThis copies everything the merge brought in onto %@ as one new commit.", &[&c.subject, &current]),
            None,
            vec![
                AlertButton::cancel(tr("Cancel")),
                AlertButton::new(tr("Cherry-pick"), Role::Primary, move |this, window, cx| {
                    this.simple(tr("Cherry-pick"), move |root| branch::cherry_pick(root, &sha, true), window, cx)
                }),
            ],
            cx,
        );
    }

    fn revert(&mut self, c: &Commit, cx: &mut Context<Self>, window: &mut Window) {
        let sha = c.id.clone();
        if c.parents.len() < 2 {
            self.simple(tr("Revert"), move |root| branch::revert(root, &sha, false), window, cx);
            return;
        }
        self.alert(
            trf("Revert the merge %@?", &[&&sha[..7]]),
            trf("%@\n\nThis adds a commit that takes out everything the merge brought in. Merging the same branch again later won't bring those changes back; revert this revert for that.", &[&c.subject]),
            None,
            vec![
                AlertButton::cancel(tr("Cancel")),
                AlertButton::new(tr("Revert"), Role::Primary, move |this, window, cx| this.simple(tr("Revert"), move |root| branch::revert(root, &sha, true), window, cx)),
            ],
            cx,
        );
    }

    fn reset_to(&mut self, sha: String, mode: ResetMode, window: &mut Window, cx: &mut Context<Self>) {
        if mode != ResetMode::Hard {
            self.undoable(tr("Reset"), move |root| branch::reset(root, &sha, mode), window, cx);
            return;
        }
        let short = sha[..7.min(sha.len())].to_string();
        self.ask(
            trf("Hard reset %@ to %@?", &[&self.current(), &short]),
            git_cowork_core::shortcuts::labels(&trf("All uncommitted changes are lost, and commits after %@ leave the branch. Undo (Ctrl+Z) can move the branch back, but not restore uncommitted changes.", &[&short])),
            tr("Reset"),
            move |this, window, cx| this.undoable(tr("Reset"), move |root| branch::reset(root, &sha, ResetMode::Hard), window, cx),
            cx,
        );
    }

    /// RepoActions.removeWorktree: asks, then removes the worktree's folder
    /// in the background (the branch stays). This tab's own worktree too: the
    /// tab first moves to the main worktree. Never the main one. What the
    /// question says, and whether it takes `--force`, comes from a fresh look
    /// at the worktree and its submodules (RemovalPlan, git-cowork PR #59).
    fn remove_worktree(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(wt) = self.repo.worktrees.iter().find(|w| w.path == path).cloned() else { return };
        if wt.is_main || super::removals::contains(&wt.path, cx) {
            return;
        }
        let current = wt.path == self.repo.path;
        if current && !self.can_leave_for_main_worktree() {
            return;
        }
        let counted = wt.changes > 0;
        cx.spawn(async move |this, cx| {
            let p = wt.path.clone();
            let plan = cx.background_executor().spawn(async move { RemovalPlan::look(&p, counted) }).await;
            this.update(cx, |this, cx| {
                let b = wt.branch_name().map(str::to_string).unwrap_or_default();
                let mut message = if plan.changes {
                    trf("It has uncommitted changes. They will be lost. The branch %@ stays.", &[&b])
                } else {
                    trf("Deletes the folder %@. The branch %@ stays.", &[&wt.path.display(), &b])
                };
                if let Some(commits) = plan.submodule_commits_message() {
                    message = format!("{message} {commits}");
                }
                if current {
                    message = format!("{message}\n\n{}", tr("This tab then shows the main worktree."));
                }
                let main = this.main_worktree();
                let name = wt.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                this.ask(
                    trf("Remove worktree %@?", &[&name]),
                    message,
                    tr("Remove"),
                    move |this, window, cx| {
                        let (p, again) = (wt.path.clone(), wt.path.clone());
                        this.if_still_loses_nothing(
                            p,
                            plan.clone(),
                            window,
                            cx,
                            move |this, window, cx| this.remove_in_background(wt.path, plan.force, main, current, None, window, cx),
                            move |this, _, cx| this.remove_worktree(again, cx),
                        )
                    },
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    /// RepoActions.stillLosesNothing: right before a `--force` whose question
    /// said nothing gets lost, looks again (in the background). Still so:
    /// `go`. Something was written since it was asked: `ask_again`, which
    /// then says what is lost.
    pub(super) fn if_still_loses_nothing(
        &mut self,
        path: PathBuf,
        plan: RemovalPlan,
        window: &mut Window,
        cx: &mut Context<Self>,
        go: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        ask_again: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if !plan.force || !plan.loses_nothing() {
            go(self, window, cx);
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let still = cx.background_executor().spawn(async move { plan.still_loses_nothing(&path) }).await;
            this.update_in(cx, |this, window, cx| if still { go(this, window, cx) } else { ask_again(this, window, cx) }).ok();
        })
        .detach();
    }

    /// RepoModel.canLeaveForMainWorktree: not when the main one is bare
    /// (it has no files to show).
    pub(super) fn can_leave_for_main_worktree(&self) -> bool {
        self.repo.worktrees.iter().any(|w| w.is_main && !w.is_bare)
    }

    /// RepoActions.removeInBackground: without `busy`, so pull, commit and
    /// the rest keep working meanwhile; git runs from the main worktree,
    /// never inside the folder it deletes. `leave_first` moves this tab to
    /// the main worktree before the folder goes. `then` runs once it's gone.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn remove_in_background(
        &mut self,
        path: PathBuf,
        force: bool,
        main: PathBuf,
        leave_first: bool,
        then: Option<super::parts::AlertAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !super::removals::begin(&path, cx) {
            return;
        }
        if leave_first {
            self.last_undo = None;
            self.open_worktree_here(main.clone(), cx);
        }
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let (p, m) = (path.clone(), main.clone());
            let r = cx.background_executor().spawn(async move { branch::remove_worktree(&m, &p, force) }).await;
            // The tab that left still loads the main worktree: refresh that,
            // not the folder that is gone.
            for _ in 0..100 {
                if !this.update(cx, |this, _| this.repo.path == path).unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
            }
            this.update_in(cx, |this, window, cx| {
                super::removals::end(&path, cx);
                this.refresh(Refresh::All, cx);
                match r {
                    Ok(()) => {
                        if let Some(then) = then {
                            then(this, window, cx);
                        }
                    }
                    Err(e) => {
                        let (_, mut message, info, mut actions) = this.describe("Remove worktree", &e);
                        // git refuses every worktree with submodules unless
                        // forced. Asked without --force only when the look
                        // before couldn't tell what is in it: the user may
                        // still remove it, told what goes with it.
                        if !force && e.message.contains("submodules cannot be moved or removed") {
                            message = tr("Git doesn't remove a worktree that holds submodules. Remove Anyway deletes its folder with everything in it, uncommitted changes and the submodules' own commits too.").into();
                            let (p, m) = (path.clone(), main.clone());
                            actions.push(super::parts::AlertButton::new(tr("Remove Anyway"), super::parts::Role::Destructive, move |this, window, cx| {
                                this.remove_in_background(p, true, m, false, then, window, cx)
                            }));
                        }
                        let command = Some(format!("git {}", e.args.join(" ")));
                        this.problem(tr("Remove worktree failed").into(), message, info, Some((command, e.message)), actions, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// RepoActions.removeWorktreeAndDeleteBranch: asks once, removes the
    /// worktree that has `name` checked out and, only once its folder is
    /// gone, deletes the branch. Not for this tab's worktree or the main one.
    fn remove_worktree_and_delete(&mut self, path: PathBuf, name: String, cx: &mut Context<Self>) {
        let Some(wt) = self.repo.worktrees.iter().find(|w| w.path == path).cloned() else { return };
        let Some(info) = self.repo.branches.get(&name).cloned() else { return };
        if wt.is_main || wt.path == self.repo.path || wt.branch.as_deref() != Some(name.as_str()) || super::removals::contains(&wt.path, cx) {
            return;
        }
        let counted = wt.changes > 0;
        let root = self.repo.path.clone();
        cx.spawn(async move |this, cx| {
            let (p, n) = (wt.path.clone(), name.clone());
            let (plan, only_on_branch) = cx
                .background_executor()
                .spawn(async move { (RemovalPlan::look(&p, counted), branch::only_on_branch_message(&root, &n)) })
                .await;
            this.update(cx, |this, cx| {
                let mut message = if plan.changes {
                    trf("Deletes the folder %@. It has uncommitted changes, they will be lost for good.", &[&wt.path.display()])
                } else {
                    trf("Deletes the folder %@.", &[&wt.path.display()])
                };
                if let Some(commits) = plan.submodule_commits_message() {
                    message.push(' ');
                    message.push_str(&commits);
                }
                message.push(' ');
                message.push_str(&only_on_branch);
                message.push(' ');
                message.push_str(&git_cowork_core::shortcuts::labels(tr("Undo (Ctrl+Z) brings the branch back, but not the worktree's folder.")));
                let main = this.main_worktree();
                let folder = wt.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                this.ask(
                    trf("Remove worktree %@ and delete %@?", &[&folder, &name]),
                    message,
                    tr("Remove and Delete"),
                    move |this, window, cx| {
                        let (p, again, again_name) = (wt.path.clone(), wt.path.clone(), name.clone());
                        this.if_still_loses_nothing(
                            p,
                            plan.clone(),
                            window,
                            cx,
                            move |this, window, cx| {
                                let m = main.clone();
                                // The branch only once the folder is gone.
                                let delete: super::parts::AlertAction = Box::new(move |this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>| {
                                    this.undoable("Delete branch", move |_| branch::delete_local(&m, &name, &info), window, cx)
                                });
                                this.remove_in_background(wt.path, plan.force, main, false, Some(delete), window, cx)
                            },
                            move |this, _, cx| this.remove_worktree_and_delete(again, again_name, cx),
                        )
                    },
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    fn branch_sections(&self, c: &Commit, badge_name: &str, local: bool, remote: bool) -> BranchSections {
        let mut s = BranchSections::default();
        let current = self.current();
        let remote_ref = if local {
            c.refs
                .iter()
                .filter(|r| r.kind == git_cowork_core::git::RefKind::Remote)
                .find(|r| names::split_remote(&r.name, &self.repo.remote_names).map(|(_, b)| b) == Some(badge_name))
                .map(|r| r.name.clone())
        } else if remote {
            Some(badge_name.to_string())
        } else {
            None
        };
        let short_name = if local {
            badge_name.to_string()
        } else {
            names::split_remote(badge_name, &self.repo.remote_names).map(|(_, b)| b.to_string()).unwrap_or(badge_name.to_string())
        };
        let is_head = local && self.repo.status.branch.as_deref() == Some(badge_name);
        if local {
            let name = badge_name.to_string();
            let info = self.repo.branches.get(&name).cloned().unwrap_or_default();
            let elsewhere = self.other_worktree(&name);
            if let Some(path) = &elsewhere {
                let p2 = path.clone();
                s.branch.push(MenuItem::new(trf("Open Worktree for %@", &[&name]), move |this, _, cx| this.open_worktree_here(p2, cx)));
                let p3 = path.clone();
                s.branch.push(MenuItem::new(trf("Open Worktree for %@ in New Tab", &[&name]), move |this, _, cx| this.open_in_tab(p3, cx)));
                s.branch.extend(self.worktree_terminal_item(&name));
                if !self.repo.worktrees.iter().any(|w| w.path == *path && w.is_main) {
                    let p4 = path.clone();
                    s.remove.push(MenuItem::new(trf("Remove Worktree for %@…", &[&name]), move |this, _, cx| this.remove_worktree(p4, cx)));
                    let (p5, n5) = (path.clone(), name.clone());
                    s.remove.push(MenuItem::new(trf("Remove Worktree and Delete %@…", &[&name]), move |this, _, cx| this.remove_worktree_and_delete(p5, n5, cx)));
                }
            } else if !is_head {
                let n = name.clone();
                s.branch.push(MenuItem::new(trf("Checkout %@", &[&name]), move |this, window, cx| this.checkout_local(n, window, cx)));
            }
            if let Some(source) = self.pull_source(&name, &info)
                && (is_head || elsewhere.is_none())
            {
                let n = name.clone();
                s.branch.push(MenuItem::new(trf("Pull %@", &[&name]), move |this, window, cx| this.pull_branch(n, source, window, cx)));
            }
            let n = name.clone();
            s.branch.push(MenuItem::new(trf("Push %@", &[&name]), move |this, window, cx| this.push_branch(n, window, cx)));
            if info.upstream.is_none() || info.upstream_gone {
                for candidate in self.repo.remotes.iter().filter(|r| names::split_remote(r, &self.repo.remote_names).map(|(_, b)| b) == Some(name.as_str())) {
                    let (n, cand) = (name.clone(), candidate.clone());
                    s.branch.push(MenuItem::new(trf("Set Upstream to %@", &[&candidate]), move |this, window, cx| {
                        this.simple("Set upstream", move |root| branch::set_upstream(root, &n, &cand), window, cx)
                    }));
                }
            }
            let n = name.clone();
            s.branch.push(MenuItem::new(trf("Rename %@…", &[&name]), move |this, window, cx| this.open_sheet(SheetKind::RenameBranch(n), window, cx)));
            if elsewhere.is_none() {
                s.branch.extend(self.worktree_terminal_item(&name));
            }
        } else if let Some(r) = &remote_ref {
            if self.repo.locals.contains(&short_name) {
                let other = short_name.clone();
                let other_head = self.repo.status.branch.as_deref() == Some(other.as_str());
                if !other_head {
                    let at = self.repo.branches.get(&other).map(|b| b.target[..7.min(b.target.len())].to_string()).unwrap_or_default();
                    let o = other.clone();
                    s.branch.push(MenuItem::new(trf("Checkout %@ (local, at %@)", &[&other, &at]), move |this, window, cx| this.checkout_local(o, window, cx)));
                }
                if other_head || self.other_worktree(&other).is_none() {
                    let (o, src) = (other.clone(), r.clone());
                    s.branch.push(MenuItem::new(trf("Pull %@", &[&other]), move |this, window, cx| this.pull_branch(o, src, window, cx)));
                }
            } else {
                let r2 = r.clone();
                s.branch.push(MenuItem::new(trf("Checkout %@", &[&r]), move |this, window, cx| this.checkout_remote(r2, window, cx)));
            }
        }
        if !is_head {
            let target = if local { badge_name.to_string() } else { remote_ref.clone().unwrap_or(badge_name.to_string()) };
            let (t1, t2) = (target.clone(), target.clone());
            s.integrate.push(MenuItem::new(trf("Merge %@ into %@", &[&target, &current]), move |this, window, cx| {
                this.simple(tr("Merge"), move |root| branch::merge(root, &t1), window, cx)
            }));
            s.integrate.push(MenuItem::new(trf("Rebase %@ onto %@", &[&current, &target]), move |this, window, cx| {
                this.simple(tr("Rebase"), move |root| branch::rebase(root, &t2), window, cx)
            }));
        }
        s.collaborate.extend(self.history_pull_items(&short_name));
        s.collaborate.extend(self.branch_cowork_items(&short_name, &trf("Request Review of %@…", &[&short_name])));
        s.copy.push(copy_item(tr("Copy Branch Name"), short_name.clone()));
        // Only for a branch the server has.
        let info = self.repo.branches.get(badge_name).cloned().unwrap_or_default();
        let on_server = remote_ref.is_some() || (local && info.upstream.is_some() && !info.upstream_gone);
        if on_server && let Some(l) = self.links(None) {
            s.copy.push(super::links::copy_link_item(tr("Copy Link to Branch").into(), l.branch_url(&short_name)));
            s.browse.extend(self.branch_link_items(&short_name, None));
        }
        s.copy.extend(self.copy_pull_items(&short_name));
        if local {
            s.copy.extend(self.worktree_path_item(&short_name));
        }
        // Not for the checked-out branch or one in a linked worktree (that
        // one has Remove Worktree); one in the main worktree is let go of there first.
        use branch::LocalBranchRemoval as Removal;
        let removal = local.then(|| branch::local_branch_removal(is_head, self.other_worktree_entry(badge_name)));
        if let Some(r @ (Removal::Delete | Removal::DetachMainWorktree(_))) = removal {
            let n = badge_name.to_string();
            let detach = if let Removal::DetachMainWorktree(p) = r { Some(p) } else { None };
            s.remove.push(MenuItem::new(trf("Delete %@…", &[&badge_name]), move |this, _, cx| this.delete_local_branch(n, detach, cx)));
        } else if !local && let Some(r) = remote_ref {
            let (remote_name, b) = names::split_remote(&r, &self.repo.remote_names).map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or_default();
            let default = run::text(&self.repo.path, &["symbolic-ref", "--short", "-q", &format!("refs/remotes/{remote_name}/HEAD")]);
            if default.trim() != format!("{remote_name}/{b}") {
                s.remove.push(MenuItem::new(trf("Delete %@…", &[&r]), move |this, _, cx| this.delete_remote_branch(r, cx)));
            }
        }
        s
    }

    pub(super) fn commit_menu(&self, i: usize) -> Vec<MenuItem> {
        self.commit_menu_for(i, None)
    }

    /// With `only_badge`, the branch items are only that badge's (a right-click
    /// on it in the expanded badge list).
    pub(super) fn commit_menu_for(&self, i: usize, only_badge: Option<&str>) -> Vec<MenuItem> {
        let Some(c) = self.repo.commits.get(i).cloned() else { return vec![] };
        let current = self.current();
        let sha = c.id.clone();
        let short = c.short().to_string();
        let branches: Vec<_> = c.badges.iter().filter(|b| !b.tag && only_badge.is_none_or(|o| o == b.name)).cloned().collect();
        // Compare (this app's own): the badge clicked, the one branch here,
        // else the commit.
        let compare_side = match only_badge.and_then(|o| c.badges.iter().find(|b| b.name == o)).or_else(|| (branches.len() == 1).then(|| &branches[0])) {
            Some(b) if b.tag => super::compare::Side::tag(&b.name),
            Some(b) if b.local => super::compare::Side::branch(&b.name),
            Some(b) => super::compare::Side::remote_branch(&b.name),
            None => super::compare::Side::commit(&sha),
        };
        let compare = self.compare_items(compare_side);
        let c1 = c.clone();
        let integrate = vec![MenuItem::new(trf("Cherry-pick into %@", &[&current]), move |this, window, cx| this.cherry_pick(&c1, cx, window))];
        let (s1, s2, s3, s4) = (sha.clone(), sha.clone(), sha.clone(), sha.clone());
        let mut create = vec![
            MenuItem::new(tr("Create Branch Here…"), {
                let short = short.clone();
                move |this, window, cx| this.open_sheet(SheetKind::NewBranch { from: s1, label: short }, window, cx)
            }),
            MenuItem::new(tr("Create Worktree Here…"), move |this, window, cx| this.open_sheet(SheetKind::AddWorktree { base: Some(s2) }, window, cx)),
            MenuItem::new(tr("Create Tag Here…"), move |this, window, cx| this.open_sheet(SheetKind::NewTag { sha: s3 }, window, cx)),
            MenuItem::new(trf("Checkout %@ (detached)", &[&short]), move |this, window, cx| {
                this.undoable(tr("Checkout"), move |root| branch::checkout_detached(root, &s4), window, cx)
            }),
        ];
        let c2 = c.clone();
        let reset = |mode: ResetMode, title: &str| {
            let sha = sha.clone();
            MenuItem::new(title, move |this, window, cx| this.reset_to(sha, mode, window, cx))
        };
        let history = vec![
            MenuItem::new(tr("Revert Commit"), move |this, window, cx| this.revert(&c2, cx, window)),
            MenuItem::new(tr("Interactive Rebase from Here…"), {
                let sha = sha.clone();
                move |this, window, cx| this.open_rebase(sha, window, cx)
            }),
            MenuItem::Submenu {
                title: trf("Reset %@ to this commit", &[&current]),
                items: vec![
                    reset(ResetMode::Soft, tr("Soft – keep all changes")),
                    reset(ResetMode::Mixed, tr("Mixed – keep working copy but reset index")),
                    reset(ResetMode::Hard, tr("Hard – discard all changes…")),
                ],
            },
        ];
        let mut copy = vec![copy_item(tr("Copy SHA"), sha.clone()), copy_item(tr("Copy Message"), c.subject.clone())];
        let mut browse = vec![];
        // A release for each tag here (in the app when signed in, else on the
        // host's page); without a tag, one with a new tag.
        let mut releases = vec![];
        let can_release = self.host_menu.can_create;
        if let Some(l) = self.links(None) {
            copy.push(super::links::copy_link_item(tr("Copy Link to Commit").into(), l.commit_url(&sha)));
            browse.push(super::links::browse_item(trf("Open Commit on %@", &[&l.host]), l.commit_url(&sha)));
            let mut tags: Vec<&str> = c.badges.iter().filter(|b| b.tag).map(|b| b.name.as_str()).collect();
            tags.sort();
            for t in &tags {
                if can_release {
                    let (t2, s2) = (t.to_string(), sha.clone());
                    releases.push(MenuItem::new(trf("Create Release for %@…", &[&t]), move |this, window, cx| {
                        this.open_sheet(SheetKind::CreateRelease { tag: Some(t2.clone()), sha: s2.clone() }, window, cx)
                    }));
                } else {
                    releases.push(super::links::browse_item(trf("Create Release for %@ on %@", &[&t, &l.host]), l.new_release_url(t)));
                }
            }
            if tags.is_empty() && can_release {
                let s2 = sha.clone();
                create.push(MenuItem::new(tr("Create Release Here…"), move |this, window, cx| this.open_sheet(SheetKind::CreateRelease { tag: None, sha: s2.clone() }, window, cx)));
            }
        }
        if branches.len() <= 1 {
            let b = branches.first().map(|b| self.branch_sections(&c, &b.name, b.local, b.remote)).unwrap_or_default();
            let mut int = b.integrate;
            int.extend(integrate);
            let mut cp = b.copy;
            cp.extend(copy);
            let mut br = b.browse;
            br.extend(browse);
            let mut collab = b.collaborate;
            collab.extend(releases);
            return sections(vec![b.branch, int, collab, compare, create, history, cp, br, b.remove]);
        }
        let subs = branches
            .iter()
            .map(|badge| {
                let b = self.branch_sections(&c, &badge.name, badge.local, badge.remote);
                MenuItem::Submenu { title: badge.name.clone(), items: sections(vec![b.branch, b.integrate, b.collaborate, b.copy, b.browse, b.remove]) }
            })
            .collect();
        sections(vec![subs, integrate, releases, compare, create, history, copy, browse])
    }

    /// The menu for list row `ix`.
    pub(super) fn row_menu(&self, ix: usize) -> Vec<MenuItem> {
        match self.rows.rows.get(ix).cloned() {
            Some(super::HistoryRow::Commit(i)) => self.commit_menu(i),
            Some(super::HistoryRow::Wip) => self.wip_menu(),
            Some(super::HistoryRow::OtherWip(w)) => self.repo.worktrees.get(w).map(|w| self.other_wip_menu(w.path.clone())).unwrap_or_default(),
            Some(super::HistoryRow::Stash(i)) => self.stash_menu(i),
            None => vec![],
        }
    }

    pub(super) fn wip_menu(&self) -> Vec<MenuItem> {
        vec![
            MenuItem::new(tr("Write Commit Message"), |this, window, cx| {
                this.composer.summary.update(cx, |s, cx| s.focus(window, cx));
            }),
            MenuItem::new(tr("Stash Changes…"), |this, window, cx| this.open_sheet(SheetKind::Stash, window, cx)),
        ]
    }

    pub(super) fn other_wip_menu(&self, path: PathBuf) -> Vec<MenuItem> {
        let Some(wt) = self.repo.worktrees.iter().find(|w| w.path == path).cloned() else { return vec![] };
        let (p1, p2, p3, p4, p5, p6) = (path.clone(), path.clone(), path.clone(), path.clone(), path.clone(), path.clone());
        let mut remove = vec![];
        if !wt.is_main {
            remove.push(MenuItem::new(tr("Remove Worktree…"), move |this, _, cx| this.remove_worktree(p6, cx)));
        }
        sections(vec![
            vec![
                MenuItem::new(tr("Open Worktree"), move |this, _, cx| this.open_worktree_here(p1, cx)),
                MenuItem::new(tr("Open Worktree in New Tab"), move |this, _, cx| this.open_in_tab(p2, cx)),
            ],
            vec![
                MenuItem::new(tr("Open in Terminal"), move |_, _, _| {
                    let _ = external::open_terminal(&p3);
                }),
                MenuItem::new(tr("Open in Editor"), move |_, _, _| {
                    let _ = external::open_editor(&p4, &p4);
                }),
                MenuItem::new(tr("Show in Files"), move |_, _, _| {
                    let _ = external::open(&p5.to_string_lossy());
                }),
            ],
            vec![copy_item(tr("Copy Path"), path.to_string_lossy().into_owned())],
            self.worktree_link_section(&path),
            remove,
        ])
    }

    /// The worktree's branch on the host: pull request page, branch page.
    fn worktree_link_section(&self, path: &Path) -> Vec<MenuItem> {
        let branch = self.repo.worktrees.iter().find(|w| w.path == path).and_then(|w| w.branch_name().map(str::to_string));
        let mut v = branch.as_deref().map(|b| self.pull_link_items(b, None)).unwrap_or_default();
        v.extend(branch.as_deref().map(|b| self.branch_link_items(b, None)).unwrap_or_default());
        v
    }

    pub(super) fn stash_menu(&self, ix: usize) -> Vec<MenuItem> {
        let Some(s) = self.repo.stashes.get(ix).cloned() else { return vec![] };
        let (a, p, d) = (s.selector.clone(), s.selector.clone(), s.selector.clone());
        let msg = s.message.clone();
        sections(vec![
            vec![
                MenuItem::new(tr("Apply"), move |this, window, cx| this.apply_stash(a.clone(), window, cx)),
                MenuItem::new(tr("Pop"), move |this, window, cx| this.pop_stash(p.clone(), window, cx)),
            ],
            vec![copy_item(tr("Copy Stash Name"), s.selector.clone())],
            vec![MenuItem::new(tr("Delete…"), move |this, _, cx| this.drop_stash(d, msg, cx))],
        ])
    }
}

/// SidebarMenu.swift: the sidebar's branch, worktree, tag and remote menus.
/// Same sections as the history menu: the branch, merging and rebasing,
/// new things from it, copying, and last whatever removes something.
impl HistoryView {
    pub(super) fn sidebar_local_menu(&self, name: String) -> Vec<MenuItem> {
        let current = self.current();
        let is_head = self.repo.status.branch.as_deref() == Some(name.as_str());
        let info = self.repo.branches.get(&name).cloned().unwrap_or_default();
        let other = self.other_worktree(&name);
        let n = || name.clone();
        let mut first = vec![];
        if let Some(path) = &other {
            let (p1, p2) = (path.clone(), path.clone());
            first.push(MenuItem::new(tr("Open Worktree"), move |this, _, cx| this.open_worktree_here(p1, cx)));
            first.push(MenuItem::new(tr("Open Worktree in New Tab"), move |this, _, cx| this.open_in_tab(p2, cx)));
            first.extend(self.worktree_terminal_item(&name));
            let n1 = n();
            first.push(MenuItem::new(tr("Push"), move |this, window, cx| this.push_branch(n1, window, cx)));
        } else if !is_head {
            let n1 = n();
            first.push(MenuItem::new(tr("Checkout"), move |this, window, cx| this.checkout_local(n1, window, cx)));
            if let Some(source) = self.pull_source(&name, &info) {
                let n2 = n();
                first.push(MenuItem::new(tr("Pull"), move |this, window, cx| this.pull_branch(n2, source, window, cx)));
            }
            let n3 = n();
            first.push(MenuItem::new(tr("Push"), move |this, window, cx| this.push_branch(n3, window, cx)));
        } else {
            first.push(MenuItem::new(tr("Pull"), |this, window, cx| this.pull(git_cowork_core::remote::PullMode::Default, window, cx)));
            first.push(MenuItem::new(tr("Push"), |this, window, cx| this.push(false, window, cx)));
        }
        let n4 = n();
        first.push(MenuItem::new(tr("Rename…"), move |this, window, cx| this.open_sheet(SheetKind::RenameBranch(n4), window, cx)));
        if other.is_none() {
            first.extend(self.worktree_terminal_item(&name));
        }
        let mut integrate = vec![];
        if !is_head {
            let (a, b) = (n(), n());
            integrate.push(MenuItem::new(trf("Merge %@ into %@", &[&name, &current]), move |this, window, cx| {
                this.simple(tr("Merge"), move |root| branch::merge(root, &a), window, cx)
            }));
            integrate.push(MenuItem::new(trf("Rebase %@ onto %@", &[&current, &name]), move |this, window, cx| {
                this.simple(tr("Rebase"), move |root| branch::rebase(root, &b), window, cx)
            }));
        }
        let (a, b) = (n(), n());
        let upstream_remote = info.upstream.as_deref().and_then(|u| names::split_remote(u, &self.repo.remote_names)).map(|(r, _)| r.to_string());
        let mut collab = self.pull_link_items(&name, upstream_remote.as_deref());
        collab.extend(self.branch_cowork_items(&name, tr("Request Review…")));
        let mut create = vec![MenuItem::new(trf("New Branch from %@…", &[&name]), move |this, window, cx| {
            this.open_sheet(SheetKind::NewBranch { from: a.clone(), label: a }, window, cx)
        })];
        if !self.repo.worktrees.iter().any(|w| w.holds(name.as_str())) {
            create.push(MenuItem::new(tr("Create Worktree…"), move |this, window, cx| this.open_sheet(SheetKind::AddWorktree { base: Some(b) }, window, cx)));
        }
        let mut copy = vec![copy_item(tr("Copy Name"), n())];
        copy.extend(self.worktree_path_item(&name));
        let browse = self.branch_link_items(&name, upstream_remote.as_deref());
        let mut remove = vec![];
        if let Some(path) = other {
            let main = self.repo.worktrees.iter().any(|w| w.path == path && w.is_main);
            let bare = self.repo.worktrees.iter().any(|w| w.path == path && w.is_bare);
            if main {
                if !bare {
                    let n6 = n();
                    remove.push(MenuItem::new(tr("Delete…"), move |this, _, cx| this.delete_local_branch(n6, Some(path), cx)));
                }
            } else {
                let (p2, n2) = (path.clone(), n());
                remove.push(MenuItem::new(tr("Remove Worktree…"), move |this, _, cx| this.remove_worktree(path, cx)));
                remove.push(MenuItem::new(trf("Remove Worktree and Delete %@…", &[&name]), move |this, _, cx| this.remove_worktree_and_delete(p2, n2, cx)));
            }
        } else if !is_head {
            let n5 = n();
            remove.push(MenuItem::new(tr("Delete…"), move |this, _, cx| this.delete_local_branch(n5, None, cx)));
        }
        let compare = self.compare_items(super::compare::Side::branch(&name));
        sections(vec![first, integrate, collab, compare, create, copy, browse, remove])
    }

    pub(super) fn sidebar_remote_branch_menu(&self, full: String) -> Vec<MenuItem> {
        let current = self.current();
        let (remote, local) = names::split_remote(&full, &self.repo.remote_names).map(|(r, b)| (r.to_string(), b.to_string())).unwrap_or_default();
        let f = || full.clone();
        let first = match self.other_worktree(&local) {
            Some(path) => vec![MenuItem::new(trf("Open Worktree for %@", &[&local]), move |this, _, cx| this.open_worktree_here(path, cx))],
            None => {
                let f1 = f();
                vec![MenuItem::new(tr("Checkout as Local Branch"), move |this, window, cx| this.checkout_remote(f1, window, cx))]
            }
        };
        let (a, b, c, d, e) = (f(), f(), f(), f(), f());
        let mut collab = self.pull_link_items(&local, Some(&remote));
        collab.extend(self.branch_cowork_items(&local, tr("Request Review…")));
        let copy = vec![copy_item(tr("Copy Name"), f())];
        let browse = self.branch_link_items(&local, Some(&remote));
        sections(vec![
            first,
            vec![
                MenuItem::new(trf("Merge %@ into %@", &[&full, &current]), move |this, window, cx| this.simple(tr("Merge"), move |root| branch::merge(root, &a), window, cx)),
                MenuItem::new(trf("Rebase %@ onto %@", &[&current, &full]), move |this, window, cx| {
                    this.simple(tr("Rebase"), move |root| branch::rebase(root, &b), window, cx)
                }),
            ],
            collab,
            self.compare_items(super::compare::Side::remote_branch(&full)),
            vec![
                MenuItem::new(trf("New Branch from %@…", &[&full]), move |this, window, cx| {
                    this.open_sheet(SheetKind::NewBranch { from: c.clone(), label: c }, window, cx)
                }),
                MenuItem::new(tr("Create Worktree…"), move |this, window, cx| this.open_sheet(SheetKind::AddWorktree { base: Some(d) }, window, cx)),
            ],
            copy,
            browse,
            vec![MenuItem::new(trf("Delete on %@…", &[&remote]), move |this, _, cx| this.delete_remote_branch(e, cx))],
        ])
    }

    pub(super) fn sidebar_worktree_menu(&self, path: PathBuf, cx: &App) -> Vec<MenuItem> {
        let Some(wt) = self.repo.worktrees.iter().find(|w| w.path == path).cloned() else { return vec![] };
        // SidebarMenu.worktree: only the path while it's being removed.
        if super::removals::contains(&path, cx) {
            return vec![MenuItem::disabled(tr("Removing…")), copy_item(tr("Copy Path"), path.to_string_lossy().into_owned())];
        }
        let current = wt.path == self.repo.path;
        let p = || path.clone();
        let mut open = vec![];
        if !current {
            let (a, b) = (p(), p());
            open.push(MenuItem::new(tr("Open Here"), move |this, _, cx| this.open_worktree_here(a, cx)));
            open.push(MenuItem::new(tr("Open in New Tab"), move |this, _, cx| this.open_in_tab(b, cx)));
        }
        let (t, e, f) = (p(), p(), p());
        let mut remove = vec![];
        if !wt.is_main {
            remove.push(MenuItem::new(tr("Prune Stale Worktrees"), |this, window, cx| {
                this.simple("Prune worktrees", |root| run::run(root, &["worktree", "prune"], None).map(|_| ()), window, cx)
            }));
            // This tab's own worktree too: it then moves to the main worktree.
            if !current || self.can_leave_for_main_worktree() {
                let r = p();
                remove.push(MenuItem::new(tr("Remove Worktree…"), move |this, _, cx| this.remove_worktree(r, cx)));
            } else {
                remove.push(MenuItem::disabled(tr("Remove Worktree…")));
            }
            if !current {
                if let Some(b) = wt.branch.clone().filter(|b| self.repo.branches.contains_key(b)) {
                    let r2 = p();
                    remove.push(MenuItem::new(trf("Remove Worktree and Delete %@…", &[&b]), move |this, _, cx| this.remove_worktree_and_delete(r2, b.clone(), cx)));
                }
            }
        }
        sections(vec![
            open,
            vec![
                MenuItem::new(tr("Open in Terminal"), move |_, _, _| {
                    let _ = external::open_terminal(&t);
                }),
                MenuItem::new(tr("Open in Editor"), move |_, _, _| {
                    let _ = external::open_editor(&e, &e);
                }),
                MenuItem::new(tr("Show in Files"), move |_, _, _| {
                    let _ = external::open(&f.to_string_lossy());
                }),
            ],
            vec![copy_item(tr("Copy Path"), path.to_string_lossy().into_owned())],
            self.worktree_link_section(&path),
            remove,
        ])
    }

    pub(super) fn sidebar_tag_menu(&self, name: String) -> Vec<MenuItem> {
        let (a, b, c) = (name.clone(), name.clone(), name.clone());
        let remote = self.repo.remote_names.iter().find(|r| *r == "origin").or(self.repo.remote_names.first()).cloned();
        let mut first = vec![MenuItem::new(tr("Checkout (detached)"), move |this, window, cx| {
            this.undoable(tr("Checkout"), move |root| branch::checkout_detached(root, &a), window, cx)
        })];
        if let Some(remote) = remote {
            first.push(MenuItem::new(tr("Push Tag"), move |this, window, cx| {
                this.simple("Push tag", move |root| git_cowork_core::log::run(root, &["push", &remote, &format!("refs/tags/{b}")], None).map(|_| ()), window, cx)
            }));
        }
        let release = match self.links(None) {
            Some(_) if self.host_menu.can_create => {
                let (t, root) = (name.clone(), self.repo.path.clone());
                vec![MenuItem::new(tr("Create Release…"), move |this, window, cx| {
                    let sha = git_cowork_core::run::text(&root, &["rev-parse", "--verify", "--end-of-options", &format!("refs/tags/{t}^{{commit}}")]).trim().to_string();
                    this.open_sheet(SheetKind::CreateRelease { tag: Some(t.clone()), sha }, window, cx)
                })]
            }
            Some(l) => vec![super::links::browse_item(trf("Create Release on %@", &[&l.host]), l.new_release_url(&name))],
            None => Vec::new(),
        };
        sections(vec![
            first,
            release,
            self.compare_items(super::compare::Side::tag(&name)),
            vec![copy_item(tr("Copy Name"), name.clone())],
            vec![MenuItem::new(tr("Delete…"), move |this, _, cx| {
                let c2 = c.clone();
                this.ask(
                    trf("Delete tag %@?", &[&c]),
                    tr("Only deletes the local tag.").into(),
                    tr("Delete"),
                    move |this, window, cx| this.simple("Delete tag", move |root| git_cowork_core::log::run(root, &["tag", "-d", &c2], None).map(|_| ()), window, cx),
                    cx,
                )
            })],
        ])
    }

    /// SidebarMenu for a task row: open it, check out its branch (or open
    /// the worktree that has it), copy its ID.
    pub(super) fn sidebar_task_menu(&self, id: String) -> Vec<MenuItem> {
        let Some(t) = self.cowork.task(&id).cloned() else { return vec![] };
        let i1 = id.clone();
        let mut open = vec![MenuItem::new(tr("Open Task"), move |this, _, cx| this.show_task(&i1, cx))];
        if let Some(b) = t.branch.clone().filter(|b| self.repo.locals.contains(b) && self.repo.status.branch.as_deref() != Some(b.as_str())) {
            match self.other_worktree(&b) {
                Some(path) => open.push(MenuItem::new(trf("Open Worktree for %@", &[&b]), move |this, _, cx| this.open_worktree_here(path.clone(), cx))),
                None => {
                    let b2 = b.clone();
                    open.push(MenuItem::new(trf("Checkout %@", &[&b]), move |this, window, cx| this.checkout_local(b2.clone(), window, cx)))
                }
            }
        }
        sections(vec![open, vec![copy_item(tr("Copy ID"), id)]])
    }

    /// SidebarMenu for a review row.
    pub(super) fn sidebar_review_menu(&self, id: String) -> Vec<MenuItem> {
        let Some(r) = self.cowork.review(&id).cloned() else { return vec![] };
        let mut open = vec![MenuItem::new(tr("Open Review"), move |this, _, cx| this.show_review(&id, cx))];
        if let Some(task) = r.task_id.clone() {
            open.push(MenuItem::new(trf("Open Task %@", &[&task]), move |this, _, cx| this.show_task(&task, cx)));
        }
        sections(vec![open, vec![copy_item(tr("Copy Branch Name"), r.branch.clone())]])
    }

    pub(super) fn sidebar_remote_menu(&self, name: String) -> Vec<MenuItem> {
        let (a, b) = (name.clone(), name.clone());
        let url = run::text(&self.repo.path, &["remote", "get-url", "--", &name]).trim().to_string();
        sections(vec![
            vec![MenuItem::new(trf("Fetch %@", &[&name]), move |this, window, cx| {
                this.simple(tr("Fetch"), move |root| git_cowork_core::log::run(root, &["fetch", "--prune", "--", &a], None).map(|_| ()), window, cx)
            })],
            {
                let (n, u) = (name.clone(), url.clone());
                let mut v = vec![
                    MenuItem::new(tr("Edit Remote…"), move |this, window, cx| {
                        this.open_sheet(SheetKind::EditRemote { old: n.clone(), old_url: u.clone() }, window, cx)
                    }),
                    copy_item(tr("Copy URL"), url),
                ];
                if let Some(l) = self.links(Some(&name)) {
                    v.push(super::links::browse_item(trf("Open on %@", &[&l.host]), l.web_base()));
                }
                v
            },
            vec![MenuItem::new(tr("Remove Remote…"), move |this, _, cx| {
                let tracking = this
                    .repo
                    .branches
                    .values()
                    .filter(|i| i.upstream.as_deref().and_then(|u| names::split_remote(u, &this.repo.remote_names)).map(|(r, _)| r) == Some(b.as_str()))
                    .count();
                let mut message = tr("Its branches disappear from this repository. Nothing changes on the server, and your local branches and commits stay.").to_string();
                match tracking {
                    0 => {}
                    1 => message.push_str(&format!(" {}", tr("1 local branch pushes to and pulls from it and will have no remote branch afterwards."))),
                    n => message.push_str(&format!(" {}", trf("%lld local branches push to and pull from it and will have no remote branch afterwards.", &[&n]))),
                }
                let b2 = b.clone();
                this.ask(
                    trf("Remove remote %@?", &[&b]),
                    message,
                    tr("Remove"),
                    move |this, window, cx| {
                        this.simple("Remove remote", move |root| git_cowork_core::log::run(root, &["remote", "remove", "--", &b2], None).map(|_| ()), window, cx)
                    },
                    cx,
                )
            })],
        ])
    }
}
