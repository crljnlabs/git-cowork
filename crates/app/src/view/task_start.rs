//! CoworkActions.swift: Start Task (check out the task's branch here) and
//! Start in New Worktree (its own folder next to the main checkout). Which
//! branch and which git command is git_cowork_core::task_start, the same as
//! `git cowork start`. A task shared with other repositories on this
//! computer asks where to start it (StartTaskSheet).

use git_cowork_core::i18n::{tr, trf};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::*;

use git_cowork_core::cowork::edit;
use git_cowork_core::cowork::models::CoworkTask;
use git_cowork_core::refs;
use git_cowork_core::task_start;

use super::HistoryView;
use super::changes::Refresh;

/// Hears whether a start worked (the Start Task sheet waits for it).
pub(super) type StartDone = Box<dyn FnOnce(&mut HistoryView, bool, &mut Window, &mut Context<HistoryView>)>;

/// One of a shared task's repositories, and how it can be reached here
/// (StartTaskSheet.Target).
#[derive(Clone)]
pub(super) struct StartTarget {
    pub id: String,
    pub place: Place,
}

#[derive(Clone)]
pub(super) enum Place {
    Here,
    Loaded(Entity<HistoryView>),
    Folder(PathBuf),
    Missing,
}

impl StartTarget {
    pub fn name(&self) -> String {
        git_cowork_core::cowork::mirror::repo_name(&self.id)
    }
    pub fn available(&self) -> bool {
        !matches!(self.place, Place::Missing)
    }
}

fn finish(done: Option<StartDone>, ok: bool, this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>) {
    if let Some(done) = done {
        done(this, ok, window, cx);
    }
}

impl HistoryView {
    /// RepoModel.baseBranch()?.ref: "origin/main" when fetched, else a local main, else HEAD.
    pub(super) fn base_ref(&self) -> String {
        let name = self.base_branch_name();
        if let Some(r) = self.default_remote()
            && self.repo.remotes.contains(&format!("{r}/{name}"))
        {
            return format!("{r}/{name}");
        }
        if self.repo.locals.contains(&name) { name } else { "HEAD".into() }
    }

    /// RepoModel.remoteBranch(named:): on the default remote, else on any.
    fn remote_branch_named(&self, name: &str) -> Option<String> {
        let preferred = self.default_remote().map(|r| format!("{r}/{name}"));
        if let Some(p) = preferred.filter(|p| self.repo.remotes.contains(p)) {
            return Some(p);
        }
        self.repo.remote_names.iter().map(|r| format!("{r}/{name}")).find(|r| self.repo.remotes.contains(r))
    }

    /// CoworkStore.markStarted: links the branch, In Progress, assigned to me if nobody has it.
    fn mark_started(&mut self, id: &str, branch: &str, cx: &mut Context<Self>) {
        let change: Arc<dyn Fn(&mut CoworkTask) + Send + Sync> = Arc::from(edit::started_change(branch, &self.cowork.me.email, &self.cowork.snapshot));
        self.update_tasks(vec![(id.to_string(), change)], &format!("Start {id}"), cx);
    }

    fn start_branch(&mut self, id: &str, cx: &mut Context<Self>) -> Option<String> {
        let t = self.cowork.task(id)?.clone();
        let name = task_start::branch_name(&t);
        if name.is_none() {
            self.inform(tr("Start task failed").to_string(), trf("%@ has no usable branch name.", &[&t.id]), cx);
        }
        name
    }

    /// startTaskHere: the task's branch (local, else tracking the remote one,
    /// else new from the base branch) is checked out, then the task is
    /// marked started. When another worktree has the branch, the task is
    /// started and this window switches to that worktree.
    pub(super) fn start_task_here(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_shared_here(&id, cx) {
            self.open_sheet(super::sheets::SheetKind::StartTask { id, worktree: false }, window, cx);
        } else {
            self.start_task_here_then(id, None, window, cx);
        }
    }

    /// Shared with at least one other repository this computer has (isSharedHere).
    fn is_shared_here(&self, id: &str, cx: &App) -> bool {
        let (Some(t), Some(mine)) = (self.cowork.task(id), self.cowork.repo_id.as_ref().map(|m| m.to_lowercase())) else { return false };
        if t.repos.len() < 2 {
            return false;
        }
        let known: Vec<String> = cx.try_global::<super::hub::CoworkHub>().map(|h| h.known.iter().map(|k| k.id.clone()).collect()).unwrap_or_default();
        t.repos.iter().map(|r| r.to_lowercase()).any(|r| r != mine && known.contains(&r))
    }

    /// The task's repositories, this one first (StartTaskSheet.targets).
    pub(super) fn start_targets(&self, id: &str, cx: &Context<Self>) -> Vec<StartTarget> {
        let (Some(t), Some(mine)) = (self.cowork.task(id), self.cowork.repo_id.clone()) else { return vec![] };
        let me = cx.entity_id();
        let loaded: Vec<Entity<HistoryView>> = super::tabs::open_history_views(cx).into_iter().filter(|v| v.entity_id() != me).collect();
        let known: Vec<super::hub::KnownRepo> = cx.try_global::<super::hub::CoworkHub>().map(|h| h.known.clone()).unwrap_or_default();
        let mut out = vec![StartTarget { id: mine.clone(), place: Place::Here }];
        for r in t.repos.iter().filter(|r| r.to_lowercase() != mine.to_lowercase()) {
            let key = r.to_lowercase();
            let place = if let Some(v) = loaded.iter().find(|v| {
                let c = &v.read(cx).cowork;
                c.loaded && c.repo_id.as_ref().is_some_and(|i| i.to_lowercase() == key)
            }) {
                Place::Loaded(v.clone())
            } else if let Some(k) = known.iter().find(|k| k.id == key) {
                Place::Folder(k.path.clone())
            } else {
                Place::Missing
            };
            out.push(StartTarget { id: r.clone(), place });
        }
        out
    }

    pub(super) fn start_task_here_then(&mut self, id: String, done: Option<StartDone>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.start_branch(&id, cx) else { return finish(done, false, self, window, cx) };
        if let Some(wt) = self.repo.worktrees.iter().find(|w| w.branch.as_deref() == Some(name.as_str()) && w.path != self.repo.path) {
            let path = wt.path.clone();
            // Saved first: this window shows the other worktree next.
            self.mark_started(&id, &name, cx);
            self.open_worktree_here(path, cx);
            return finish(done, true, self, window, cx);
        }
        let args = task_start::plan(&name, self.repo.locals.contains(&name), self.remote_branch_named(&name).as_deref(), &self.base_ref(), None);
        self.run_git(
            "Start task",
            Refresh::All,
            move |root| run_args(root, &args),
            move |this, ok, window, cx| {
                if ok.is_some() {
                    this.mark_started(&id, &name, cx);
                }
                finish(done, ok.is_some(), this, window, cx);
            },
            window,
            cx,
        );
    }

    /// startTaskInWorktree: reuses the task's worktree, else adds one next to
    /// the main checkout (a unique folder name), marks the task started and
    /// opens it in a new window (the Mac opens a tab).
    pub(super) fn start_task_in_worktree(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_shared_here(&id, cx) {
            self.open_sheet(super::sheets::SheetKind::StartTask { id, worktree: true }, window, cx);
        } else {
            self.start_task_in_worktree_then(id, None, window, cx);
        }
    }

    pub(super) fn start_task_in_worktree_then(&mut self, id: String, done: Option<StartDone>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.cowork.task(&id).cloned() else { return finish(done, false, self, window, cx) };
        if let Some(b) = git_cowork_core::names::linked_branch(&t)
            && let Some(wt) = self.repo.worktrees.iter().find(|w| w.branch.as_deref() == Some(b))
        {
            let path = wt.path.clone();
            self.open_in_tab(path, cx);
            return finish(done, true, self, window, cx);
        }
        let Some(name) = self.start_branch(&id, cx) else { return finish(done, false, self, window, cx) };
        let mut path = refs::suggest_worktree_path(&self.main_worktree(), &name);
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        if let Some(existing) = self.repo.worktrees.iter().find(|w| real(&w.path) == real(Path::new(&path))) {
            let on = existing.branch.clone().unwrap_or_else(|| "detached".into());
            self.inform(tr("That worktree already exists").to_string(), trf("%@ is already a worktree, on %@. Open it, or remove it first.", &[&path, &on]), cx);
            return finish(done, false, self, window, cx);
        }
        path = refs::unique_path(&path, |p| Path::new(p).exists());
        let args = task_start::plan(&name, self.repo.locals.contains(&name), self.remote_branch_named(&name).as_deref(), &self.base_ref(), Some(&path));
        self.run_git(
            tr("Add worktree"),
            Refresh::All,
            move |root| run_args(root, &args),
            move |this, ok, window, cx| {
                if ok.is_some() {
                    this.mark_started(&id, &name, cx);
                    this.open_in_tab(PathBuf::from(path), cx);
                }
                finish(done, ok.is_some(), this, window, cx);
            },
            window,
            cx,
        );
    }
}

impl HistoryView {
    /// StartTaskSheet.start: one repository after the other; this one and
    /// other loaded tabs check out (or add a worktree) like Start Task, a
    /// repository that isn't loaded gets the branch without a checkout.
    pub(super) fn run_start_sheet(&mut self, id: String, branch: String, worktree: bool, chosen: Vec<StartTarget>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let mut failures: Vec<String> = vec![];
            let mut started_here = false;
            for t in chosen {
                let name = t.name();
                match t.place {
                    Place::Here | Place::Loaded(_) => {
                        let flag = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
                        let f2 = flag.clone();
                        let done: StartDone = Box::new(move |_, ok, _, _| f2.set(Some(ok)));
                        let (id, here) = (id.clone(), matches!(t.place, Place::Here));
                        let run = move |v: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>| {
                            // A busy view never calls back: count it as failed.
                            if v.busy {
                                done(v, false, window, cx);
                            } else if worktree {
                                v.start_task_in_worktree_then(id, Some(done), window, cx);
                            } else {
                                v.start_task_here_then(id, Some(done), window, cx);
                            }
                        };
                        let started = match &t.place {
                            Place::Loaded(v) => {
                                let handle = v.read_with(cx, |v, _| v.cowork.window);
                                let v = v.clone();
                                handle.and_then(|h| cx.update_window(h, |_, window, cx| v.update(cx, |v, cx| run(v, window, cx))).ok()).is_some()
                            }
                            _ => this.update_in(cx, |v, window, cx| run(v, window, cx)).is_ok(),
                        };
                        let since = std::time::Instant::now();
                        while started && flag.get().is_none() && since.elapsed() < std::time::Duration::from_secs(120) {
                            cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
                        }
                        match flag.get() {
                            Some(true) => started_here |= here,
                            _ => failures.push(name),
                        }
                    }
                    Place::Folder(path) => {
                        let b = branch.clone();
                        let r = cx.background_executor().spawn(async move { git_cowork_core::task_start::start_elsewhere(&path, &b, worktree) }).await;
                        match r {
                            Err(e) => failures.push(format!("{name}: {e}")),
                            Ok(folder) if worktree => {
                                this.update(cx, |this, cx| this.open_in_tab(folder, cx)).ok();
                            }
                            Ok(_) => {}
                        }
                    }
                    Place::Missing => {}
                }
            }
            this.update_in(cx, |this, window, cx| {
                // Linked and In Progress in every copy (the hub copies the change).
                if !started_here {
                    this.mark_started(&id, &branch, cx);
                }
                if failures.is_empty() {
                    this.start_sheet_failed(String::new(), cx);
                    this.close_sheet(window, cx);
                } else {
                    this.start_sheet_failed(trf("Couldn't start it in: %@", &[&failures.join(", ")]), cx);
                }
            })
            .ok();
        })
        .detach();
    }
}

/// Through the Command Log, like every action the user starts.
fn run_args(root: &Path, args: &[String]) -> Result<(), git_cowork_core::run::GitError> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    git_cowork_core::remote::perform(root, &a)
}
