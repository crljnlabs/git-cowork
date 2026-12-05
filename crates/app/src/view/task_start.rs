//! CoworkActions.swift: Start Task (check out the task's branch here) and
//! Start in New Worktree (its own folder next to the main checkout). Which
//! branch and which git command is git_cowork_core::task_start, the same as
//! `git cowork start`. Tasks shared with other repositories on this computer
//! (StartTaskSheet, CoworkHub) aren't ported yet: they start here.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::*;

use git_cowork_core::cowork::edit;
use git_cowork_core::cowork::models::CoworkTask;
use git_cowork_core::refs;
use git_cowork_core::task_start;

use super::HistoryView;
use super::changes::Refresh;

impl HistoryView {
    /// RepoModel.baseBranch()?.ref: "origin/main" when fetched, else a local main, else HEAD.
    fn base_ref(&self) -> String {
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
            self.inform("Start task failed".to_string(), format!("{} has no usable branch name.", t.id), cx);
        }
        name
    }

    /// startTaskHere: the task's branch (local, else tracking the remote one,
    /// else new from the base branch) is checked out, then the task is
    /// marked started. When another worktree has the branch, the task is
    /// started and this window switches to that worktree.
    pub(super) fn start_task_here(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.start_branch(&id, cx) else { return };
        if let Some(wt) = self.repo.worktrees.iter().find(|w| w.branch.as_deref() == Some(name.as_str()) && w.path != self.repo.path) {
            let path = wt.path.clone();
            // Saved first: this window shows the other worktree next.
            self.mark_started(&id, &name, cx);
            self.open_worktree_here(path, cx);
            return;
        }
        let args = task_start::plan(&name, self.repo.locals.contains(&name), self.remote_branch_named(&name).as_deref(), &self.base_ref(), None);
        self.run_git(
            "Start task",
            Refresh::All,
            move |root| run_args(root, &args),
            move |this, ok, _, cx| {
                if ok.is_some() {
                    this.mark_started(&id, &name, cx);
                }
            },
            window,
            cx,
        );
    }

    /// startTaskInWorktree: reuses the task's worktree, else adds one next to
    /// the main checkout (a unique folder name), marks the task started and
    /// opens it in a new window (the Mac opens a tab).
    pub(super) fn start_task_in_worktree(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.cowork.task(&id).cloned() else { return };
        if let Some(b) = git_cowork_core::names::linked_branch(&t)
            && let Some(wt) = self.repo.worktrees.iter().find(|w| w.branch.as_deref() == Some(b))
        {
            let path = wt.path.clone();
            self.open_worktree_window(path, cx);
            return;
        }
        let Some(name) = self.start_branch(&id, cx) else { return };
        let mut path = refs::suggest_worktree_path(&self.main_worktree(), &name);
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        if let Some(existing) = self.repo.worktrees.iter().find(|w| real(&w.path) == real(Path::new(&path))) {
            let on = existing.branch.clone().unwrap_or_else(|| "detached".into());
            self.inform("That worktree already exists".to_string(), format!("{path} is already a worktree, on {on}. Open it, or remove it first."), cx);
            return;
        }
        path = refs::unique_path(&path, |p| Path::new(p).exists());
        let args = task_start::plan(&name, self.repo.locals.contains(&name), self.remote_branch_named(&name).as_deref(), &self.base_ref(), Some(&path));
        self.run_git(
            "Add worktree",
            Refresh::All,
            move |root| run_args(root, &args),
            move |this, ok, _, cx| {
                if ok.is_some() {
                    this.mark_started(&id, &name, cx);
                    this.open_worktree_window(PathBuf::from(path), cx);
                }
            },
            window,
            cx,
        );
    }
}

/// Through the Command Log, like every action the user starts.
fn run_args(root: &Path, args: &[String]) -> Result<(), git_cowork_core::run::GitError> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    git_cowork_core::remote::perform(root, &a)
}
