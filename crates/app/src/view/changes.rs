//! Working copy: the Changes panel with the commit box (ChangesPanel.swift,
//! CommitComposer.swift), the panel of another worktree, and the diff pane
//! that covers the history (DiffPane.swift, DiffCanvas.swift,
//! DiffHunkBar.swift, DiffStyle.swift). Git work runs in the background and
//! goes through git_cowork_core::status, which is tested on its own.

use git_cowork_core::i18n::{tr, trf};
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::base::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::diff::{Conflict, DiffDocument, Kind, Part, SplitKind};
use git_cowork_core::run::GitError;
use git_cowork_core::status::{self, Area, FileChange, HunkAction, WorkingStatus};
use git_cowork_core::undo;

use super::{HistoryView, icon, text};
use crate::theme::{self, Palette, alpha, blend, metrics as m};

/// Summary length before the counter warns (InspectorStyle.summaryLimit).
const SUMMARY_LIMIT: i64 = 72;
const DESCRIPTION_HEIGHT: f32 = 72.;
const BUTTON_HEIGHT: f32 = 22.;

pub(super) mod diff_style {
    pub const LINE: f32 = 18.;
    pub const HUNK: f32 = 30.;
    /// A conflict's heading (this app's own).
    pub const CONFLICT: f32 = 24.;
    pub const NUMBER_PADDING: f32 = 8.;
    pub const SIGN: f32 = 18.;
    pub const TEXT_INSET: f32 = 4.;
    pub const HUNK_INSET: f32 = 12.;
    pub const FONT: f32 = 12.;
    pub const GUTTER_FONT: f32 = 11.;
    /// Advance of one digit of the mono font at GUTTER_FONT (JetBrains Mono: 0.6 em).
    pub const DIGIT: f32 = 6.6;
}

#[derive(Clone, Debug, PartialEq)]
pub enum DiffTarget {
    Working(FileChange),
    Commit { id: String, parent: Option<String>, file: FileChange },
    /// A file in another worktree; read-only.
    Worktree { path: PathBuf, file: FileChange },
}

impl DiffTarget {
    pub fn file(&self) -> &FileChange {
        match self {
            DiffTarget::Working(f) => f,
            DiffTarget::Commit { file, .. } => file,
            DiffTarget::Worktree { file, .. } => file,
        }
    }
}

pub struct OpenDiff {
    pub target: DiffTarget,
    pub doc: Option<Arc<DiffDocument>>,
    pub list: ListState,
    /// DiffCanvas.selection: selected rows, for Copy.
    pub sel: Option<DiffSel>,
}

/// Rows `start..=end` of the current view, picked from `anchor` (click,
/// shift-click, drag); `left` is the side in the split view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffSel {
    pub anchor: usize,
    pub start: usize,
    pub end: usize,
    pub left: bool,
    /// The mouse went down on a row and hasn't been released.
    pub dragging: bool,
}

impl DiffSel {
    fn contains(&self, row: usize) -> bool {
        (self.start..=self.end).contains(&row)
    }
}

/// What to reload after an action.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    /// Working copy only (stage, unstage, hunks): cheap.
    Status,
    /// Everything (commit): new commits in the graph.
    All,
}

pub struct Composer {
    pub summary: Entity<InputState>,
    pub description: Entity<TextareaState>,
    pub amend: bool,
}

impl Composer {
    pub fn new(window: &mut Window, cx: &mut Context<HistoryView>) -> Composer {
        let summary = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Summary")));
        let description = cx.new(|cx| TextareaState::new(window, cx).placeholder(tr("Description")).rows(3));
        // The WIP row shows the summary as it is typed.
        cx.subscribe_in(&summary, window, |this, _, e: &InputEvent, window, cx| match e {
            InputEvent::Change => cx.notify(),
            // CommitComposer's button: .keyboardShortcut(.return, modifiers: .command).
            InputEvent::PressEnter { secondary: true, .. } => this.commit(window, cx),
            _ => {}
        })
        .detach();
        cx.subscribe_in(&description, window, |this, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { secondary: true, .. } = e {
                this.commit(window, cx);
            }
        })
        .detach();
        Composer { summary, description, amend: false }
    }
}

/// "Summary", or summary and description separated by a blank line.
fn message(cx: &App, c: &Composer) -> String {
    status::message(&c.summary.read(cx).value(), &c.description.read(cx).value())
}

/// Continue and Skip: the messages given in an interactive rebase still
/// reach their commits.
fn go_on(root: &std::path::Path, args: &[&str]) -> Result<(), GitError> {
    git_cowork_core::log::run_env(root, args, None, &git_cowork_core::rebase::editor_env()).map(|_| ())
}

impl HistoryView {
    // ------------------------------------------------------------ actions

    /// Runs `job` on a background thread, then reloads and reports a failure.
    pub(super) fn run_git<T: Send + 'static>(
        &mut self,
        label: impl Into<String>,
        refresh: Refresh,
        job: impl FnOnce(&std::path::Path) -> Result<T, GitError> + Send + 'static,
        after: impl FnOnce(&mut HistoryView, Option<T>, &mut Window, &mut Context<HistoryView>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = label.into();
        let l2 = label.clone();
        self.run_git_result(
            label,
            refresh,
            job,
            move |this, r, window, cx| {
                let value = match r {
                    Ok(v) => Some(v),
                    Err(e) => {
                        this.report(&l2, e, cx);
                        None
                    }
                };
                after(this, value, window, cx);
            },
            window,
            cx,
        );
    }

    /// run_git that hands a failure to `after` instead of the alert (the
    /// Mac's `perform(…, quiet: true)`, for sheets that show it themselves).
    pub(super) fn run_git_result<T: Send + 'static>(
        &mut self,
        label: impl Into<String>,
        refresh: Refresh,
        job: impl FnOnce(&std::path::Path) -> Result<T, GitError> + Send + 'static,
        after: impl FnOnce(&mut HistoryView, Result<T, GitError>, &mut Window, &mut Context<HistoryView>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = label.into();
        // RepoModel.waitForAutoFetch: up to 15 s for a background fetch to
        // finish, then go ahead anyway (two fetches at once fight over locks).
        if self.auto_fetch.running {
            let mut job = Some(job);
            let mut after = Some(after);
            cx.spawn_in(window, async move |this, cx| {
                for _ in 0..150 {
                    if !this.update(cx, |this, _| this.auto_fetch.running).unwrap_or(false) {
                        break;
                    }
                    cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                }
                this.update_in(cx, |this, window, cx| {
                    if let (Some(job), Some(after)) = (job.take(), after.take()) {
                        this.start_git(label, refresh, job, after, window, cx);
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        self.start_git(label, refresh, job, after, window, cx);
    }

    fn start_git<T: Send + 'static>(
        &mut self,
        label: String,
        refresh: Refresh,
        job: impl FnOnce(&std::path::Path) -> Result<T, GitError> + Send + 'static,
        after: impl FnOnce(&mut HistoryView, Result<T, GitError>, &mut Window, &mut Context<HistoryView>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            // One git action at a time (RepoModel.beginBusy).
            let running = self.busy_label.clone().unwrap_or_default();
            self.inform(trf("%@ not started", &[&label]), trf("Wait for %@ to finish, then try again.", &[&running]), cx);
            return;
        }
        self.busy = true;
        self.busy_label = Some(label.clone());
        self.error = None;
        let root = self.repo.path.clone();
        cx.notify();
        self.action_task = Some(cx.spawn_in(window, async move |this, cx| {
            let (r, logged) = cx
                .background_executor()
                .spawn(async move {
                    let before = git_cowork_core::log::version();
                    let r = job(&root);
                    (r, (before, git_cowork_core::log::version()))
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                this.busy_label = None;
                this.last_action = logged;
                this.note_remote_action(&label, r.is_ok());
                // RepoModel: a fetch, pull or push that worked brings pull requests and CI up to date.
                let l = label.to_lowercase();
                if r.is_ok() && (l.contains("fetch") || l.contains("pull") || l.contains("push")) {
                    this.update_host_status(true, cx);
                }
                after(this, r, window, cx);
                this.refresh(refresh, cx);
            })
            .ok();
        }));
    }

    pub(super) fn stage(&mut self, files: Vec<FileChange>, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git(tr("Stage"), Refresh::Status, move |root| status::stage(root, &files), |_, _, _, _| {}, window, cx);
    }

    pub(super) fn unstage(&mut self, files: Vec<FileChange>, window: &mut Window, cx: &mut Context<Self>) {
        let has_head = self.repo.status.head_oid.is_some();
        self.run_git(tr("Unstage"), Refresh::Status, move |root| status::unstage(root, &files, has_head), |_, _, _, _| {}, window, cx);
    }

    pub(super) fn stage_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git(tr("Stage"), Refresh::Status, status::stage_all, |_, _, _, _| {}, window, cx);
    }

    pub(super) fn unstage_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_head = self.repo.status.head_oid.is_some();
        self.run_git(tr("Unstage"), Refresh::Status, move |root| status::unstage_all(root, has_head), |_, _, _, _| {}, window, cx);
    }

    /// RepoActions.discard: asks, saves the files in a snapshot commit, then
    /// restores / cleans them. Undo brings them back.
    pub(super) fn discard(&mut self, files: Vec<FileChange>, cx: &mut Context<Self>) {
        if !files.iter().any(|f| f.area != Area::Conflicted) {
            return;
        }
        let names = if files.len() == 1 { files[0].path.clone() } else { trf("%lld files", &[&files.len()]) };
        self.ask(
            trf("Discard changes to %@?", &[&names]),
            git_cowork_core::shortcuts::labels(tr("Undo (Ctrl+Z) brings them back until you edit them again, commit or switch branches.")),
            tr("Discard"),
            move |this, window, cx| {
                let st = this.repo.status.clone();
                this.run_git(
                    tr("Discard"),
                    Refresh::Status,
                    move |root| undo::discard_with_undo(root, &files, &st),
                    |this, record, _, _| {
                        if let Some(r) = record.flatten() {
                            this.last_undo = Some(r);
                        }
                    },
                    window,
                    cx,
                );
            },
            cx,
        );
    }

    /// HunkStaging.confirmDiscard: no snapshot for a single hunk.
    fn confirm_discard_hunk(&mut self, hunk: usize, cx: &mut Context<Self>) {
        let Some(open) = self.open_diff.as_ref() else { return };
        let Some(doc) = open.doc.clone() else { return };
        let name = open.target.file().file_name().to_string();
        let lines = doc.new_range_of_hunk(hunk).map(|(a, b)| format!(" (lines {a}–{b})")).unwrap_or_default();
        self.ask(
            tr("Discard this hunk?").into(),
            trf("Removes the change in %@%@ from the working copy. This can't be undone.", &[&name, &lines]),
            tr("Discard Hunk"),
            move |this, window, cx| this.hunk_action(hunk, HunkAction::Discard, window, cx),
            cx,
        );
    }

    /// UndoHint.onChange(of: lastUndo): a new record shows the hint, which
    /// hides itself after 8 seconds.
    pub(super) fn watch_undo(&mut self, cx: &mut Context<Self>) {
        if self.last_undo == self.undo_seen {
            return;
        }
        self.undo_seen = self.last_undo.clone();
        self.undo_shown = self.last_undo.clone();
        self.undo_hide = self.undo_shown.is_some().then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(8)).await;
                this.update(cx, |this, cx| {
                    this.undo_shown = None;
                    cx.notify();
                })
                .ok();
            })
        });
    }

    /// UndoHint (RepoView.swift): "✓ Committed  Undo  Ctrl+Z  ✕" floating at
    /// the bottom of the center column while the record is still the last.
    pub(super) fn undo_hint(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let record = self.undo_shown.as_ref().filter(|r| self.last_undo.as_ref() == Some(*r))?;
        let done = match &record.action {
            undo::UndoAction::Commit => tr("Committed").to_string(),
            undo::UndoAction::Amend => tr("Amended the last commit").to_string(),
            undo::UndoAction::Reset(_) => tr("Reset the branch").to_string(),
            undo::UndoAction::Checkout => tr("Switched").to_string(),
            undo::UndoAction::DeleteBranch { name, .. } => trf("Deleted %@", &[name]),
            undo::UndoAction::Discard { .. } => tr("Discarded the changes").to_string(),
        };
        let undo_button = if self.busy {
            disabled_button("undo-hint-undo", tr("Undo"), None, p).into_any_element()
        } else {
            neutral_button("undo-hint-undo", tr("Undo"), p)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.undo_shown = None;
                    this.undo(window, cx);
                }))
                .into_any_element()
        };
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(16.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("undo-hint")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(16.))
                        .py(px(4.))
                        .rounded_full()
                        .bg(p.menu)
                        .border_1()
                        .border_color(alpha(p.text, 0.08))
                        .shadow_lg()
                        .occlude()
                        .child(icon("circle-check", 13., p.added))
                        .child(text(done, 13., p.text).font_weight(FontWeight::MEDIUM))
                        .child(undo_button)
                        .child(text(git_cowork_core::shortcuts::labels("Ctrl+Z"), 11., p.tertiary))
                        .child(
                            div()
                                .id("undo-hint-hide")
                                .cursor_pointer()
                                .child(icon("x", 9., p.secondary))
                                .tooltip(super::help::help(tr("Hide"), p.dark))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.undo_shown = None;
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Edit > Undo: checks the last record against the repo now, then runs it.
    pub(super) fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(record) = self.last_undo.clone() else { return };
        self.run_git(
            tr("Undo"),
            Refresh::All,
            move |root| undo::undo(root, &record),
            |this, done, _, _| {
                if done.is_some() {
                    this.last_undo = None;
                }
            },
            window,
            cx,
        );
    }

    fn hunk_action(&mut self, hunk: usize, action: HunkAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.open_diff.as_ref().and_then(|d| d.doc.clone()) else { return };
        self.run_git(tr("Hunk"), Refresh::Status, move |root| status::apply_hunk(root, &doc, hunk, action), |_, _, _, _| {}, window, cx);
    }

    /// RepoModel.makeInitialCommit.
    pub(super) fn make_initial_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let name = self.repo.name.clone();
        self.run_git(
            "Commit",
            Refresh::All,
            move |root| undo::initial_commit(root, &name),
            |this, record, _, _| {
                if let Some(record) = record {
                    this.last_undo = record;
                }
            },
            window,
            cx,
        );
    }

    /// CommitComposer.commit: stages everything first when nothing is staged.
    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_commit(cx) {
            return;
        }
        let msg = message(cx, &self.composer);
        let amend = self.composer.amend;
        let all = self.stages_all();
        self.run_git(
            if amend { "Amend" } else { "Commit" },
            Refresh::All,
            move |root| {
                if all {
                    status::stage_all(root)?;
                }
                // No name or email yet: ask for them once, then commit (git
                // would only print instructions). RepoModel.commit.
                if git_cowork_core::run::run(root, &["var", "GIT_AUTHOR_IDENT"], None).is_err() {
                    return Ok(None);
                }
                undo::commit_with_undo(root, &msg, amend).map(Some)
            },
            |this, record, window, cx| {
                if let Some(None) = record {
                    this.ask_identity(|this, window, cx| this.commit(window, cx), window, cx);
                } else if let Some(Some(record)) = record {
                    this.last_undo = record;
                    this.composer.summary.update(cx, |s, cx| s.clean(window, cx));
                    this.composer.description.update(cx, |s, cx| s.clean(window, cx));
                    this.composer.amend = false;
                }
            },
            window,
            cx,
        );
    }

    /// RepoModel.leaveVanishedWorktree (PR #55): this tab's linked worktree
    /// was removed elsewhere (a terminal, an agent cleaning up). Git can't
    /// read it any more, so a reload would empty the history; instead the
    /// window is asked once to show the main worktree, or without one the tab
    /// says the folder is gone. True when the reload must not run.
    fn leave_vanished_worktree(&mut self, cx: &mut Context<Self>) -> bool {
        let root = self.repo.path.clone();
        let linked = self.repo.worktrees.iter().any(|w| w.path == root && !w.is_main);
        if !linked || root.join(".git").exists() {
            return false;
        }
        if std::mem::replace(&mut self.left_vanished, true) {
            return true;
        }
        let main = self
            .repo
            .worktrees
            .iter()
            .find(|w| w.is_main && !w.is_bare)
            .map(|w| w.path.clone())
            .filter(|m| *m != root && m.join(".git").exists());
        match main {
            Some(main) => cx.emit(super::tabs::TabEvent::LeaveVanished(main)),
            None => self.inform(tr("Folder gone").into(), trf("The folder %@ no longer exists.", &[&root.display()]), cx),
        }
        true
    }

    /// Reloads the working copy (and with All the history) in the background.
    pub(super) fn refresh(&mut self, what: Refresh, cx: &mut Context<Self>) {
        if self.leave_vanished_worktree(cx) {
            return;
        }
        let root = self.repo.path.clone();
        // RepoModel.commitLimit: grows when the history is scrolled down.
        let limit = self.commit_limit;
        let started = std::time::Instant::now();
        self.watch.pass_start = Some(started);
        let had_conflicts = (!self.repo.status.conflicted.is_empty(), self.repo.status.operation.is_some());
        let started_for = root.clone();
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            match what {
                Refresh::Status => {
                    let st = cx.background_executor().spawn(async move { WorkingStatus::load(&root) }).await;
                    this.update(cx, |this, cx| {
                        this.repo.set_status(st);
                        this.count_review_ahead(cx);
                        this.rebuild_rows();
                        this.reveal_new_conflicts(had_conflicts, &started_for, cx);
                        this.follow_open_diff(cx);
                        cx.notify();
                    })
                    .ok();
                }
                Refresh::All => {
                    let repo = cx.background_executor().spawn(async move { git_cowork_core::git::Repo::load(&root, limit) }).await;
                    this.update(cx, |this, cx| {
                        this.note_refresh_duration(started.elapsed().as_secs_f64());
                        this.replace_repo(repo, cx);
                        this.reveal_new_conflicts(had_conflicts, &started_for, cx);
                        this.follow_open_diff(cx);
                        cx.notify();
                    })
                    .ok();
                }
            }
        }));
    }

    // ------------------------------------------------------------ diff

    pub(super) fn open_diff(&mut self, target: DiffTarget, cx: &mut Context<Self>) {
        let keep_list = self.open_diff.as_ref().filter(|d| d.target == target).map(|d| d.list.clone());
        let same = self.open_diff.as_ref().filter(|d| d.target == target);
        self.open_diff = Some(OpenDiff {
            target: target.clone(),
            doc: same.and_then(|d| d.doc.clone()),
            sel: same.and_then(|d| d.sel),
            list: keep_list.unwrap_or_else(|| ListState::new(0, ListAlignment::Top, px(400.))),
        });
        let root = self.repo.path.clone();
        self.diff_task = Some(cx.spawn(async move |this, cx| {
            let t = target.clone();
            let doc = cx
                .background_executor()
                .spawn(async move {
                    match &t {
                        DiffTarget::Working(f) => status::working_diff(&root, f),
                        DiffTarget::Worktree { path, file } => status::working_diff(path, file),
                        DiffTarget::Commit { id, parent, file } => {
                            status::commit_diff(&root, id, parent.as_deref(), &file.path, file.old_path.as_deref())
                        }
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                let split = this.diff_split;
                if let Some(d) = this.open_diff.as_mut().filter(|d| d.target == target) {
                    let n = if split { doc.split_rows.len() } else { doc.lines.len() };
                    if d.list.item_count() != n || d.doc.is_none() {
                        d.list.reset(n);
                    } else {
                        d.list.splice(0..n, n);
                    }
                    // New content: the rows mean something else now.
                    if d.doc.as_ref().is_none_or(|old| old.raw != doc.raw) {
                        d.sel = None;
                    }
                    d.doc = Some(Arc::new(doc));
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// DiffMode: Hunk (unified) or Split. Kept for the next file, like the Mac's.
    fn set_diff_split(&mut self, split: bool, cx: &mut Context<Self>) {
        if self.diff_split == split {
            return;
        }
        self.diff_split = split;
        if let Some(d) = self.open_diff.as_mut()
            && let Some(doc) = d.doc.clone()
        {
            d.sel = None;
            d.list.reset(if split { doc.split_rows.len() } else { doc.lines.len() });
        }
        cx.notify();
    }

    pub(super) fn close_diff(&mut self, cx: &mut Context<Self>) {
        self.open_diff = None;
        cx.notify();
    }

    /// After staging or unstaging the open file may have moved to the other
    /// list (FileLists.followOpenDiff): follow it there, or close the diff.
    fn follow_open_diff(&mut self, cx: &mut Context<Self>) {
        let Some(DiffTarget::Working(f)) = self.open_diff.as_ref().map(|d| d.target.clone()) else { return };
        let st = &self.repo.status;
        let all = st.all();
        if let Some(same) = all.iter().find(|c| c.area == f.area && c.path == f.path) {
            let same = same.clone();
            self.open_diff.as_mut().unwrap().target = DiffTarget::Working(same.clone());
            self.open_diff(DiffTarget::Working(same), cx);
            return;
        }
        let preferred: Vec<FileChange> = if f.area == Area::Staged {
            st.unstaged.iter().chain(&st.untracked).chain(&st.conflicted).cloned().collect()
        } else {
            st.staged.iter().chain(&st.conflicted).chain(&st.unstaged).chain(&st.untracked).cloned().collect()
        };
        match preferred.into_iter().find(|c| c.path == f.path) {
            Some(next) => self.open_diff(DiffTarget::Working(next), cx),
            None => self.close_diff(cx),
        }
    }

    /// Files the diff header steps through: the Changes panel's order, or the commit's files.
    fn diff_siblings(&self) -> Vec<FileChange> {
        match self.open_diff.as_ref().map(|d| &d.target) {
            Some(DiffTarget::Working(_)) => {
                let st = &self.repo.status;
                st.conflicted.iter().chain(&st.unstaged).chain(&st.untracked).chain(&st.staged).cloned().collect()
            }
            Some(DiffTarget::Commit { id, parent, .. }) => match (self.compare_files(id, parent.as_deref()), self.selected_stash_contents()) {
                (Some(files), _) => files,
                (None, Some(c)) => c.files.clone(),
                (None, None) => self.details.as_ref().map(|d| d.files.clone()).unwrap_or_default(),
            },
            Some(DiffTarget::Worktree { path, .. }) => self.wt_status.get(path).map(worktree_files).unwrap_or_default(),
            None => Vec::new(),
        }
    }

    fn step_diff(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(target) = self.open_diff.as_ref().map(|d| d.target.clone()) else { return };
        let files = self.diff_siblings();
        let Some(i) = files.iter().position(|f| f == target.file()) else { return };
        let j = i as isize + delta;
        if j < 0 || j as usize >= files.len() {
            return;
        }
        let f = files[j as usize].clone();
        let next = match target {
            DiffTarget::Working(_) => DiffTarget::Working(f),
            DiffTarget::Commit { id, parent, .. } => match self.selected_stash_contents().filter(|_| self.compare_files(&id, parent.as_deref()).is_none()) {
                // A stash's untracked files live in another commit.
                Some(c) => {
                    let (id, parent) = c.source(&f);
                    DiffTarget::Commit { id, parent, file: f }
                }
                None => DiffTarget::Commit { id, parent, file: f },
            },
            DiffTarget::Worktree { path, .. } => DiffTarget::Worktree { path, file: f },
        };
        self.open_diff(next, cx);
    }

    pub(super) fn diff_pane(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(open) = self.open_diff.as_ref() else { return div().into_any_element() };
        let file = open.target.file().clone();
        let doc = open.doc.clone();
        let working = matches!(open.target, DiffTarget::Working(_));

        let (ic, col) = p.status(file.status);
        let (added, removed) = doc.as_ref().map_or((0, 0), |d| (d.added, d.removed));
        let siblings = self.diff_siblings();
        let pos = siblings.iter().position(|f| *f == file);

        let mut header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(m::PANEL_HEADER + 1.))
            .px(px(m::PANEL_PADDING))
            // DiffPane: .background(.bar).
            .bg(p.bar)
            .border_b_1()
            .border_color(p.separator)
            .child(div().id("diff-status").child(icon(ic, 12., col)).tooltip(super::help::help(file.status.label().to_string(), p.dark)))
            .child(
                div()
                    .id("diff-title")
                    .tooltip(super::help::help(file.path.clone(), p.dark))
                    .flex()
                    .flex_col()
                    .flex_shrink(1.)
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .when(!file.directory().is_empty(), |d| {
                                let folders = file.directory().split('/').collect::<Vec<_>>().join(" / ");
                                d.child(text(format!("{folders} / "), 13., p.secondary).flex_shrink(1.).min_w_0().text_ellipsis_start())
                            })
                            .child(text(file.file_name().to_string(), 13., p.text).font_weight(FontWeight::SEMIBOLD).flex_none()),
                    )
                    .when_some(file.old_path.clone(), |d, old| d.child(text(trf("renamed from %@", &[&old]), 11., p.secondary).truncate())),
            )
            .when(added + removed > 0, |d| {
                d.child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .font_family(theme::MONO)
                        .when(added > 0, |d| d.child(text(format!("+{added}"), 11., p.added)))
                        .when(removed > 0, |d| d.child(text(format!("−{removed}"), 11., p.deleted))),
                )
            })
            .child(div().flex_1());

        if let (Some(i), true) = (pos, siblings.len() > 1) {
            let n = siblings.len();
            header = header.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(chrome_button("diff-prev", "chevron-up", i > 0, p).tooltip(super::help::help(tr("Previous file"), p.dark)).on_click(cx.listener(|this, _, _, cx| this.step_diff(-1, cx))))
                    .child(
                        chrome_button("diff-next", "chevron-down", i + 1 < n, p)
                            .tooltip(super::help::help(tr("Next file"), p.dark))
                            .on_click(cx.listener(|this, _, _, cx| this.step_diff(1, cx))),
                    )
                    .child(text(trf("%lld of %lld", &[&(i + 1), &n]), 11., p.secondary)),
            );
        }
        // Hunk | Split (DiffMode).
        let split = self.diff_split;
        header = header.child(
            div()
                .id("diff-mode")
                .tooltip(super::help::help(tr("Hunk: one column. Split: old and new side by side."), p.dark))
                .flex()
                .flex_none()
                // Picker(.segmented) at .controlSize(.small), like Path | Tree.
                .p(px(1.))
                .rounded(px(5.))
                .bg(p.control)
                .child(segment_button("diff-hunk", tr("Hunk"), !split, p).on_click(cx.listener(|this, _, _, cx| this.set_diff_split(false, cx))))
                .child(segment_button("diff-split", tr("Split"), split, p).on_click(cx.listener(|this, _, _, cx| this.set_diff_split(true, cx)))),
        );
        if working {
            let f = file.clone();
            header = header.child(match file.area {
                Area::Unstaged | Area::Untracked => action_button("stage-file", tr("Stage File"), Some("plus"), p.added, p)
                    .on_click(cx.listener(move |this, _, window, cx| this.stage(vec![f.clone()], window, cx)))
                    .into_any_element(),
                Area::Staged => action_button("unstage-file", tr("Unstage File"), Some("minus"), p.deleted, p)
                    .on_click(cx.listener(move |this, _, window, cx| this.unstage(vec![f.clone()], window, cx)))
                    .into_any_element(),
                Area::Conflicted => action_button("resolve-file", tr("Mark Resolved"), None, p.added, p)
                    .on_click(cx.listener(move |this, _, window, cx| this.stage(vec![f.clone()], window, cx)))
                    .into_any_element(),
            });
        }
        // Open in Editor: the file in this repository or the other worktree.
        let (dir, rel) = match &open.target {
            DiffTarget::Worktree { path, file } => (path.clone(), file.path.clone()),
            DiffTarget::Working(f) => (self.repo.path.clone(), f.path.clone()),
            DiffTarget::Commit { file, .. } => (self.repo.path.clone(), file.path.clone()),
        };
        header = header.child(chrome_button("diff-editor", "square-pen", true, p).tooltip(super::help::help(tr("Open in Editor"), p.dark)).on_click(cx.listener(move |this, _, _, cx| {
            if let Err(e) = crate::external::open_editor(&dir, &dir.join(&rel)) {
                this.inform(tr("Couldn't open the editor").into(), e, cx);
            }
        })));
        header = header.child(chrome_button("diff-close", "x", true, p).tooltip(super::help::help(tr("Back to history (Esc)"), p.dark)).on_click(cx.listener(|this, _, _, cx| this.close_diff(cx))));

        let body: AnyElement = match doc {
            None => div().flex_1().into_any_element(),
            Some(d) if d.is_empty() => empty_state("file-text", tr("No text changes"), Some(tr("The file may be binary, empty, or only its mode changed.")), p)
                .into_any_element(),
            Some(d) => {
                let actions: Vec<HunkAction> = match (&open.target, d.supports_hunk_actions()) {
                    (DiffTarget::Working(f), true) if f.old_path.is_none() && f.status != status::FileStatus::TypeChanged => {
                        match f.area {
                            Area::Unstaged => vec![HunkAction::Discard, HunkAction::Stage],
                            Area::Staged => vec![HunkAction::Unstage],
                            _ => vec![],
                        }
                    }
                    _ => vec![],
                };
                let pal = *p;
                let busy = self.busy;
                let doc = d.clone();
                list(
                    open.list.clone(),
                    cx.processor(move |this, ix: usize, _, cx| {
                        let split = this.diff_split;
                        let row = if split { split_row(&doc, ix, &actions, busy, &pal, cx) } else { diff_row(&doc, ix, &actions, busy, &pal, cx) };
                        // Split code rows pick a side; hunk bars and meta rows span both.
                        let sided = split && matches!(doc.split_rows.get(ix).map(|r| r.kind), Some(SplitKind::Code | SplitKind::Note));
                        let sel = this.open_diff.as_ref().and_then(|d| d.sel);
                        selectable_row(row, ix, sided, sel, &pal, cx)
                    }),
                )
                .flex_1()
                .font_family(theme::MONO)
                .into_any_element()
            }
        };

        div().flex().flex_col().flex_1().min_w_0().h_full().bg(p.content).child(header).child(body).into_any_element()
    }

    // ------------------------------------------------------------ panels

    pub(super) fn changes_panel(&self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = &self.repo.status;
        let n = st.change_count();
        let branch = st.branch.clone();
        // PanelBar's ViewThatFits: the long title, then the short one
        // ("2 on main", verbatim on the Mac), then that with the branch
        // truncated in the middle. Room: the panel minus padding, the
        // spacer's Space.s and the Path | Tree controls when shown.
        let w = |t: &str| super::text_width(t, 15., FontWeight::SEMIBOLD, window);
        let controls = if n > 0 { 8. + self.file_view_controls_width(window) } else { 0. };
        // inspectorTasks(branches:).first: the task on this branch, as a chip
        // after the title (Space.m apart); icon-only when room is short.
        let task = branch.as_ref().and_then(|b| self.cowork.snapshot.tasks.iter().find(|t| t.branch.as_deref() == Some(b.as_str()))).cloned();
        let chip_w = task.as_ref().map(|t| 8. + 8. + 9. + 4. + super::text_width(&t.id, 11., FontWeight::MEDIUM, window) + 8.);
        let mut compact = false;
        let mut room = self.inspector_w - 2. * m::PANEL_PADDING - 4. - controls - 1. - chip_w.unwrap_or(0.);
        let long_prefix = match (n, &branch) {
            (0, Some(_)) => tr("No changes on ").to_string(),
            (0, None) => tr("No changes").to_string(),
            (1, _) => tr("1 file change on ").to_string(),
            (n, _) => trf("%lld file changes on ", &[&n]),
        };
        let long_name = match (&branch, n) {
            (Some(b), _) => b.clone(),
            (None, 0) => String::new(),
            (None, _) => "detached HEAD".to_string(),
        };
        let short_prefix = if n == 0 { String::new() } else { format!("{n} {}", trf("on %@", &[&""])) };
        let short_name = branch.clone().unwrap_or_else(|| "detached".to_string());
        if task.is_some() && w(&long_prefix) + w(&long_name) > room && w(&short_prefix) + w(&short_name) > room {
            compact = true;
            room += chip_w.unwrap_or(0.) - (8. + m::CHIP);
        }
        // The Mac has no long title with the icon-only chip.
        let (prefix, name) = if !compact && w(&long_prefix) + w(&long_name) <= room {
            (long_prefix, long_name)
        } else {
            let left = (room - w(&short_prefix)).max(20.);
            let fitted = super::fit_middle(&short_name, 15., FontWeight::SEMIBOLD, left, window);
            (short_prefix, fitted)
        };
        let title = div()
            .flex()
            .items_center()
            .min_w_0()
            .whitespace_nowrap()
            .overflow_hidden()
            .child(text(prefix, 15., p.text))
            .child(text(name, 15., if branch.is_some() { p.accent } else { p.secondary }))
            .font_weight(FontWeight::SEMIBOLD);
        let chip = task.map(|t| {
            let (ic, c) = super::cowork_parts::status_style(t.status);
            let tip = trf("%@: %@ (%@). Show on the board.", &[&t.id, &t.title, &tr(t.status.title())]);
            let id = t.id.clone();
            let body = if compact {
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(m::CHIP))
                    .rounded_full()
                    .bg(alpha(c, 0.15))
                    .child(icon(ic, 10., p.readable_tint(c)))
            } else {
                super::cowork_parts::chip(t.id.clone(), Some(ic), c, p)
            };
            div()
                .id("changes-task-chip")
                .flex_none()
                .cursor_pointer()
                .child(body)
                .tooltip(super::help::help(tip, p.dark))
                .on_click(cx.listener(move |this, _, _, cx| this.show_task(&id, cx)))
        });
        let title = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w_0()
            .child(title)
            .children(chip)
            .font_weight(FontWeight::SEMIBOLD);
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(m::PANEL_HEADER + 1.))
            .px(px(m::PANEL_PADDING))
            .bg(p.panel_header)
            .border_b_1()
            .border_color(p.separator)
            .child(title)
            .child(div().flex_1())
            .when(n > 0, |d| d.child(self.file_view_controls(p, cx)));

        let banner = self.changes_banner(p, cx);
        let body: AnyElement = if st.is_clean() {
            empty_state(
                "circle-check",
                tr("Working copy is clean"),
                Some(tr("Edit files, or let an agent work in this worktree. Changes show up here live.")),
                p,
            )
            .into_any_element()
        } else {
            self.file_lists(p, window, cx).into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .h_full()
            .bg(p.content)
            .child(header)
            .children(banner)
            .child(body)
            .child(div().h(px(1.)).flex_none().bg(p.separator))
            .child(self.composer_view(p, window, cx))
            .children(self.branch_review_bar(p, cx))
            .into_any_element()
    }

    fn file_lists(&self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.repo.status;
        let unstaged: Vec<FileChange> = st.unstaged_and_untracked();
        let discard_files = unstaged.clone();
        // ViewThatFits: the long titles when the header row has room for
        // them (the header: chevron, title and count; each button: padding,
        // icon and title; all 4 apart).
        let wide = {
            let w = |t: &str, weight| super::text_width(t, 11., weight, window);
            let button = |t: &str| 10. + 11. + 4. + w(t, FontWeight::MEDIUM) + 10.;
            let header = 10. + 4. + w(tr("Unstaged files"), FontWeight::SEMIBOLD) + 4. + w(&unstaged.len().to_string(), FontWeight::NORMAL);
            let needed = header + 3. * 4. + button(tr("Discard All")) + button(tr("Stage All Changes"));
            needed <= self.inspector_w - 2. * m::PANEL_PADDING - 1.
        };
        let stage_all: Vec<AnyElement> = if unstaged.is_empty() {
            vec![]
        } else {
            vec![
                // ViewThatFits: shorter titles when the panel is narrow.
                action_button("discard-all", if wide { tr("Discard All") } else { tr("Discard") }, Some("trash"), p.deleted, p)
                    .tooltip(super::help::help(tr("Discard all unstaged changes and delete untracked files"), p.dark))
                    .on_click(cx.listener(move |this, _, _, cx| this.discard(discard_files.clone(), cx)))
                    .into_any_element(),
                action_button("stage-all", if wide { tr("Stage All Changes") } else { tr("Stage All") }, Some("plus"), p.added, p)
                    .tooltip(super::help::help(tr("Stage all changes"), p.dark))
                    .on_click(cx.listener(|this, _, window, cx| this.stage_all(window, cx)))
                    .into_any_element(),
            ]
        };
        let unstage_all = (!st.staged.is_empty()).then(|| {
            action_button("unstage-all", tr("Unstage All"), Some("minus"), p.deleted, p)
                .on_click(cx.listener(|this, _, window, cx| this.unstage_all(window, cx)))
                .into_any_element()
        });
        let mut list = div().id("file-lists").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().px(px(m::PANEL_PADDING)).pb(px(8.));

        let mut first = true;
        let mut section = |key: &'static str, title: &'static str, files: Vec<FileChange>, trailing: Vec<AnyElement>, list: Stateful<Div>| {
            let collapsed = self.collapsed_files.contains(key);
            let top = std::mem::take(&mut first);
            let mut list = list.child(
                div()
                    .id(SharedString::from(format!("section-{key}")))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .h(px(m::FILE_SECTION))
                    // The List's header at the top floats, with a hairline
                    // under it across the panel (as on git-cowork).
                    .when(top, |d| d.h(px(m::FILE_SECTION + 1.)).mx(px(-m::PANEL_PADDING)).px(px(m::PANEL_PADDING)).border_b_1().border_color(p.separator))
                    .child(
                        div()
                            .id(SharedString::from(format!("toggle-{key}")))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            // Even the short buttons may not fit next to a
                            // long German title in a narrow panel: the title
                            // gives way with "…", as a compressed SwiftUI Text.
                            .min_w_0()
                            .overflow_hidden()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.collapsed_files.remove(key) {
                                    this.collapsed_files.insert(key);
                                }
                                cx.notify();
                            }))
                            .child(div().w(px(10.)).child(icon(if collapsed { "chevron-right" } else { "chevron-down" }, 10., p.secondary)))
                            .child(text(title, 11., p.secondary).font_weight(FontWeight::SEMIBOLD).min_w_0().truncate())
                            .child(text(files.len().to_string(), 11., p.secondary).flex_none()),
                    )
                    .child(div().flex_1())
                    .children(trailing),
            );
            if !collapsed {
                list = list.children(self.file_rows(&files, key, true, |f| DiffTarget::Working(f.clone()), p, cx));
            }
            list
        };

        if !st.conflicted.is_empty() {
            list = section("conflicts", tr("Conflicted files"), st.conflicted.clone(), vec![], list);
        }
        list = section("unstaged", tr("Unstaged files"), unstaged, stage_all, list);
        list = section("staged", tr("Staged files"), st.staged.clone(), unstage_all.into_iter().collect(), list);
        list
    }

    /// FileRow: status icon, grey folder + file name, a hover button.
    /// Outside the plain Lists (ReviewPanel.changeRow) it is rowHeight high.
    pub(super) fn file_row(&self, f: FileChange, target: DiffTarget, open: bool, editable: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        self.file_row_at(f, target, open, editable, 0, true, m::ROW, p, cx)
    }

    /// FileRow at a tree `depth`; without `show_directory` only the name
    /// (tree mode). `editable` rows have the hover button and the file menu.
    /// `height`: m::FILE_ROW in the plain Lists, m::ROW elsewhere.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn file_row_at(&self, f: FileChange, target: DiffTarget, open: bool, editable: bool, depth: usize, show_directory: bool, height: f32, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (ic, col) = p.status(f.status);
        let id = SharedString::from(format!("file-{:?}-{}", f.area, f.path));
        let hovered = editable && self.hovered_file.as_ref() == Some(&id);
        let (title, tint, stage) = match f.area {
            Area::Staged => (tr("Unstage"), p.deleted, false),
            Area::Conflicted => (tr("Mark Resolved"), p.added, true),
            _ => (tr("Stage"), p.added, true),
        };
        let toggled = f.clone();
        let menu_file = f.clone();
        let hover_id = id.clone();
        let menu_target = target.clone();
        let row_help = f.path.clone();
        div()
            .id(id)
            .tooltip(super::help::help(row_help, p.dark))
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(height))
            .mx(px(-6.))
            .px(px(6.))
            .pl(px(6. + depth as f32 * 14.))
            .rounded(px(5.))
            .cursor_pointer()
            .when(open, |d| d.bg(p.selection))
            .when(!open, |d| d.hover(|s| s.bg(p.hover)))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                let next = if *h { Some(hover_id.clone()) } else if this.hovered_file.as_ref() == Some(&hover_id) { None } else { this.hovered_file.clone() };
                if next != this.hovered_file {
                    this.hovered_file = next;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.open_diff(target.clone(), cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let items = match &menu_target {
                        _ if editable => this.file_menu(std::slice::from_ref(&menu_file), None),
                        DiffTarget::Worktree { path, file } => worktree_file_menu(path, file, menu_target.clone()),
                        _ => vec![],
                    };
                    this.open_menu(ev.position, items, cx);
                }),
            )
            .child(
                div()
                    .id(SharedString::from(format!("status-{:?}-{}", f.area, f.path)))
                    .w(px(16.))
                    .flex()
                    .justify_center()
                    .child(icon(ic, 11., col))
                    .tooltip(super::help::help(f.status.label().to_string(), p.dark)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .when(show_directory && !f.directory().is_empty(), |d| d.child(text(format!("{}/", f.directory()), 13., p.secondary).flex_shrink(1.).min_w_0().text_ellipsis_start()))
                    .child(text(f.file_name().to_string(), 13., p.text).flex_none())
                    .when_some(f.old_path.clone(), |d, old| {
                        let old = if show_directory { old } else { old.rsplit('/').next().unwrap_or(&old).to_string() };
                        d.child(text(format!(" ← {old}"), 13., p.tertiary).truncate())
                    }),
            )
            .when(hovered, |d| {
                d.child(action_button("row-action", title, None, tint, p).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if stage {
                        this.stage(vec![toggled.clone()], window, cx);
                    } else {
                        this.unstage(vec![toggled.clone()], window, cx);
                    }
                })))
            })
            .into_any_element()
    }

    fn stages_all(&self) -> bool {
        let st = &self.repo.status;
        st.staged.is_empty() && st.operation.is_none() && !self.composer.amend && !(st.unstaged.is_empty() && st.untracked.is_empty())
    }

    fn can_commit(&self, cx: &App) -> bool {
        if self.busy {
            return false;
        }
        if self.repo.status.operation == Some(status::RepoOperation::Merge) {
            return self.repo.status.conflicted.is_empty();
        }
        if self.composer.amend {
            return true;
        }
        let has_summary = !self.composer.summary.read(cx).value().trim().is_empty();
        (!self.repo.status.staged.is_empty() || self.stages_all()) && has_summary
    }

    fn button_title(&self) -> String {
        let st = &self.repo.status;
        let n = st.staged.len();
        if st.operation == Some(status::RepoOperation::Merge) {
            return tr("Commit Merge").into();
        }
        if self.composer.amend {
            return match n {
                0 => tr("Amend Previous Commit").into(),
                1 => tr("Amend Previous Commit with 1 file").into(),
                n => trf("Amend Previous Commit with %lld files", &[&n]),
            };
        }
        if n == 0 {
            if !self.stages_all() {
                return tr("Stage Changes to Commit").into();
            }
            let all = st.unstaged.len() + st.untracked.len();
            return if all == 1 { tr("Stage All and Commit 1 file").into() } else { trf("Stage All and Commit %lld files", &[&all]) };
        }
        if n == 1 { tr("Commit Changes to 1 file").into() } else { trf("Commit Changes to %lld files", &[&n]) }
    }

    fn composer_view(&self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let summary_len = self.composer.summary.read(cx).value().chars().count() as i64;
        let remaining = SUMMARY_LIMIT - summary_len;
        let summary_focused = self.composer.summary.focus_handle(cx).is_focused(window);
        let details_focused = self.composer.description.focus_handle(cx).is_focused(window);
        let can_amend = self.repo.status.operation.is_none() && self.repo.status.head_oid.is_some();
        let can_commit = self.can_commit(cx);
        let amend = self.composer.amend;

        let editor_box = |focused: bool| {
            div()
                .rounded(px(6.))
                .bg(p.content)
                .border(px(if focused { 2. } else { 1. }))
                .border_color(if focused { alpha(p.accent, 0.8) } else { p.separator })
        };

        let checkbox = div()
            .id("amend")
            .tooltip(super::help::help(
                if can_amend { tr("Rewrite the last commit with the staged changes") } else { tr("Nothing to amend while a merge or another operation is in progress") },
                p.dark,
            ))
            .flex()
            .items_center()
            .gap(px(5.))
            .when(can_amend, |d| d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                this.composer.amend = !this.composer.amend;
                cx.notify();
            })))
            .when(!can_amend, |d| d.opacity(0.45))
            .child(
                div()
                    .size(px(14.))
                    .rounded(px(3.5))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(amend, |d| d.bg(p.accent).child(icon("check", 10., theme::white(1., 1.))))
                    .when(!amend, |d| d.bg(p.content).border_1().border_color(alpha(p.text, 0.3))),
            )
            .child(text(tr("Amend previous commit"), 11., p.text));

        let button_c = p.added;
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .p(px(m::PANEL_PADDING))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(text("Commit", 11., p.secondary).font_weight(FontWeight::SEMIBOLD))
                    .child(div().flex_1())
                    .child(checkbox),
            )
            .child(
                editor_box(summary_focused)
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(8.))
                    .h(px(28.))
                    .child(div().flex_1().min_w_0().text_size(px(13.)).child(Input::new(&self.composer.summary)))
                    .child(
                        div()
                            .id("summary-remaining")
                            .child(text(remaining.to_string(), 11., if remaining < 0 { p.modified } else { p.secondary }))
                            .tooltip(super::help::help(trf("Characters left before %lld", &[&SUMMARY_LIMIT]), p.dark)),
                    ),
            )
            .child(
                editor_box(details_focused)
                    .h(px(DESCRIPTION_HEIGHT + 8.))
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(13.))
                    .child(Textarea::new(&self.composer.description)),
            )
            .when_some(self.error.clone(), |d, e| d.child(text(e, 11., p.deleted)))
            .child(
                div()
                    .id("commit")
                    .tooltip(super::help::help(git_cowork_core::shortcuts::labels(tr("Commit (Ctrl+Enter)")), p.dark))
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(30.))
                    .rounded(px(6.))
                    .bg(if can_commit { button_c } else { alpha(p.text, 0.06) })
                    .when(can_commit, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(blend(button_c, p.content, 0.12)))
                            .on_click(cx.listener(|this, _, window, cx| this.commit(window, cx)))
                    })
                    .child(
                        text(self.button_title(), 13., if can_commit { theme::white(1., 1.) } else { p.tertiary })
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
            )
    }

    /// Loads another worktree's status for its panel (WorktreePanel's .task).
    pub(super) fn load_worktree_status(&mut self, wt: usize, cx: &mut Context<Self>) {
        let Some(path) = self.repo.worktrees.get(wt).map(|w| w.path.clone()) else { return };
        self.wt_task = Some(cx.spawn(async move |this, cx| {
            let p = path.clone();
            let st = cx.background_executor().spawn(async move { WorkingStatus::load(&p) }).await;
            this.update(cx, |this, cx| {
                this.wt_status.insert(path, st);
                cx.notify();
            })
            .ok();
        }));
    }

    /// open_worktree_here from a run_git `after`: run_git reloads this tab's
    /// worktree right after it, and that reload replaced (cancelled) the
    /// load of the other one. The tab stayed where it was, and stayed busy.
    /// Started once that reload has begun, this load replaces it instead.
    pub(super) fn open_worktree_after_action(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            this.update(cx, |this, cx| this.open_worktree_here(path, cx)).ok();
        })
        .detach();
    }

    /// "Open Here": this window switches to the worktree.
    pub(super) fn open_worktree_here(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.left_vanished = false;
        self.open_diff = None;
        // Another repository: the undo belongs to this one.
        self.last_undo = None;
        self.commit_limit = git_cowork_core::git::FIRST_COMMITS;
        self.busy = true;
        cx.notify();
        let opened = path.clone();
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            let repo = cx.background_executor().spawn(async move { git_cowork_core::git::Repo::load(&path, git_cowork_core::git::FIRST_COMMITS) }).await;
            this.update(cx, |this, cx| {
                this.busy = false;
                this.selected = None;
                this.kept = None;
                this.replace_repo(repo, cx);
                // Another worktree is a first load: show its selection.
                if let Some(ix) = this.selected {
                    this.scroll.scroll_to_item(ix, gpui_kit::ScrollStrategy::Nearest);
                }
                // Another worktree: its own FETCH_HEAD, its own submodule checkouts.
                this.start_auto_fetch(cx);
                this.count_submodule_news(false, cx);
                if let Some((_, then)) = this.after_open.take_if(|(p, _)| *p == opened) {
                    then(this, cx);
                }
                if this.selected.is_none() {
                    if let Some(r) = this.rows.wip_row() {
                        this.select(r, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// "Open in New Tab": the window's tab showing `path` comes to the
    /// front, or a new tab opens it (RepoWindow.openTab).
    pub(super) fn open_in_tab(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        cx.emit(super::tabs::TabEvent::OpenInTab(path));
    }

    /// WorktreePanel: another worktree's "// WIP" row. Its files (click for
    /// the diff) and buttons to switch to it; staging happens over there.
    pub(super) fn worktree_panel(&self, wt: usize, p: &Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(w) = self.repo.worktrees.get(wt) else { return div().into_any_element() };
        let path = w.path.clone();
        let status = self.wt_status.get(&path);
        let name = w.branch_name().map(str::to_string).unwrap_or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let dirty = status.is_some_and(|s| !s.is_clean());
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(m::PANEL_HEADER + 1.))
            .px(px(m::PANEL_PADDING))
            .bg(p.panel_header)
            .border_b_1()
            .border_color(p.separator)
            .child(text(tr("Worktree"), 15., p.text).font_weight(FontWeight::SEMIBOLD).flex_none())
            // WorktreePanel: the path on hover.
            .child(
                div()
                    .id("wt-panel-name")
                    .min_w_0()
                    .child(text(name, 13., p.secondary).font_family(theme::MONO).truncate())
                    .tooltip(super::help::help(path.display().to_string(), p.dark)),
            )
            .child(div().flex_1())
            .when(dirty, |d| d.child(self.file_view_controls(p, cx)));

        let here = path.clone();
        let new_window = path.clone();
        let more = path.clone();
        // WorktreePanel's ViewThatFits: "Open Worktree in New Tab" and
        // "Open Here" when both fit before the More button, then "Open in
        // New Tab", then "New Tab" alone.
        let (new_tab, show_here) = {
            let w = |t: &str, weight| super::text_width(t, 11., weight, window);
            let primary = |t: &str| 10. + 11. + 4. + w(t, FontWeight::SEMIBOLD) + 10.;
            let here_w = 8. + 10. + w(tr("Open Here"), FontWeight::MEDIUM) + 10.;
            let room = self.inspector_w - 2. * m::PANEL_PADDING - 8. - 22. - 1.;
            if primary(tr("Open Worktree in New Tab")) + here_w <= room {
                (tr("Open Worktree in New Tab"), true)
            } else if primary(tr("Open in New Tab")) + here_w <= room {
                (tr("Open in New Tab"), true)
            } else {
                (tr("New Tab"), false)
            }
        };
        let info = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(m::SECTION_GAP))
            .p(px(m::PANEL_PADDING))
            // No background of its own on git-cowork: the panel's shows.
            .bg(p.panel_header)
            .border_b_1()
            .border_color(p.separator)
            .child(text(tr("Changes in another worktree. Open it to stage and commit them."), 11., p.secondary).line_height(px(14.)))
            .child(
                div()
                    .id("wt-panel-path")
                    .min_w_0()
                    // lineLimit(1), truncationMode(.head).
                    .child(text(path.display().to_string(), 11., p.secondary).font_family(theme::MONO).line_height(px(14.)).overflow_hidden().whitespace_nowrap().text_ellipsis_start())
                    .tooltip(super::help::help(path.display().to_string(), p.dark)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        primary_button("wt-new-tab", new_tab, Some("copy-plus"), p.accent, p)
                            .tooltip(super::help::help(tr("Switch to this worktree in a tab of its own (double-click the row)"), p.dark))
                            .when(!self.busy, |d| d.on_click(cx.listener(move |this, _, _, cx| this.open_in_tab(new_window.clone(), cx)))),
                    )
                    .when(show_here, |d| {
                        d.child(
                            neutral_button("wt-open-here", tr("Open Here"), p)
                                .tooltip(super::help::help(tr("Show this worktree in this tab instead"), p.dark))
                                .when(!self.busy, |d| d.on_click(cx.listener(move |this, _, _, cx| this.open_worktree_here(here.clone(), cx)))),
                        )
                    })
                    // Spacer(minLength: 0) inside ViewThatFits, which sizes
                    // the row to fit: the More menu follows the buttons.
                    .child(div())
                    // WorktreePanel: the "More" menu (ellipsis.circle).
                    .child(chrome_button("wt-more", "circle-ellipsis", true, p).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_menu(ev.position, worktree_more_menu(&more), cx);
                        }),
                    )),
            );

        let body: AnyElement = match status {
            None => div().flex_1().into_any_element(),
            Some(st) if st.is_clean() => {
                empty_state("circle-check", tr("No uncommitted changes"), Some(tr("Everything in this worktree is committed.")), p).into_any_element()
            }
            Some(st) => {
                let mut list = div().id("wt-files").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().px(px(m::PANEL_PADDING)).pb(px(8.));
                let unstaged = st.unstaged_and_untracked();
                let mut first = true;
                for (key, title, files) in [
                    ("wt-conflicts", tr("Conflicted files"), st.conflicted.clone()),
                    ("wt-unstaged", tr("Unstaged files"), unstaged),
                    ("wt-staged", tr("Staged files"), st.staged.clone()),
                ] {
                    if files.is_empty() {
                        continue;
                    }
                    let collapsed = self.collapsed_files.contains(key);
                    list = list.child(section_header(key, title, files.len(), collapsed, std::mem::take(&mut first), p, cx));
                    if !collapsed {
                        list = list.children(self.file_rows(&files, key, false, |f| DiffTarget::Worktree { path: path.clone(), file: f.clone() }, p, cx));
                    }
                }
                list.into_any_element()
            }
        };

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .h_full()
            .bg(p.content)
            .child(header)
            .children(self.working_copy_banner(p, cx))
            .child(info)
            .child(body)
            .into_any_element()
    }

    /// ChangesPanel's banners, first that applies: an operation in progress
    /// (OperationBanner), a stash applied with conflicts
    /// (StashConflictBanner), HEAD on no branch (DetachedBanner).
    fn changes_banner(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let st = &self.repo.status;
        let conflicts = st.conflicted.len();
        let card = |ic: &'static str, tint: Rgba, title: String, message: String, buttons: Vec<AnyElement>| {
            div()
                .flex_none()
                .px(px(m::PANEL_PADDING))
                .pt(px(m::PANEL_PADDING))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .p(px(10.))
                        .rounded(px(8.))
                        .bg(alpha(p.modified, 0.12))
                        .child(icon(ic, 13., tint).flex_none())
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(text(title, 13., p.text).font_weight(FontWeight::SEMIBOLD))
                                .child(text(message, 11., p.secondary)),
                        )
                        .children(buttons),
                )
                .into_any_element()
        };
        let warn_or = |c: Rgba| if conflicts > 0 { ("triangle-alert", p.modified) } else { ("", c) };
        if let Some(op) = st.operation {
            let (ic, tint) = match warn_or(p.accent) {
                ("", c) => ("git-merge", c),
                x => x,
            };
            let message = match conflicts {
                0 => tr("No conflicts left.").to_string(),
                1 => tr("1 conflicted file: resolve, then stage.").to_string(),
                n => trf("%lld conflicted files: resolve, then stage.", &[&n]),
            };
            let mut buttons = vec![
                action_button("op-abort", tr("Abort"), None, p.deleted, p)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let (label, args) = op.abort_args();
                        this.run_git(label, Refresh::All, move |root| git_cowork_core::remote::perform(root, args), |_, _, _, _| {}, window, cx);
                    }))
                    .into_any_element(),
            ];
            if op == status::RepoOperation::Rebase {
                buttons.push(
                    neutral_button("op-skip", tr("Skip"), p)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.run_git("Skip commit", Refresh::All, |root| go_on(root, &["rebase", "--skip"]), |_, _, _, _| {}, window, cx);
                        }))
                        .into_any_element(),
                );
            }
            buttons.push(if conflicts > 0 {
                disabled_button("op-continue", tr("Continue"), None, p).into_any_element()
            } else {
                primary_button("op-continue", tr("Continue"), None, p.accent, p)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let (label, args) = op.continue_args();
                        this.run_git(label, Refresh::All, move |root| go_on(root, args), |_, _, _, _| {}, window, cx);
                    }))
                    .into_any_element()
            });
            return Some(card(ic, tint, trf("%@ in progress", &[&tr(op.title())]), message, buttons));
        }
        if let Some(sha) = &self.stash_conflict
            && let Some(stash) = self.repo.stashes.iter().find(|s| &s.sha == sha)
        {
            let (ic, tint) = match warn_or(p.accent) {
                ("", c) => ("archive", c),
                x => x,
            };
            let message = if conflicts > 0 {
                tr("Resolve the conflicted files and stage them. The stash is kept until you delete it.")
            } else {
                tr("All resolved. The stash is still in the list; delete it if you don't need it anymore.")
            };
            let (selector, stash_message) = (stash.selector.clone(), stash.message.clone());
            let delete = if conflicts > 0 {
                disabled_button("stash-delete", tr("Delete Stash"), None, p).into_any_element()
            } else {
                primary_button("stash-delete", tr("Delete Stash"), None, p.accent, p)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.stash_conflict = None;
                        this.drop_stash(selector.clone(), stash_message.clone(), cx);
                    }))
                    .into_any_element()
            };
            let keep = neutral_button("stash-keep", tr("Keep Stash"), p)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.stash_conflict = None;
                    cx.notify();
                }))
                .into_any_element();
            return Some(card(ic, tint, tr("The stash was applied with conflicts").into(), message.into(), vec![keep, delete]));
        }
        if st.branch.is_none()
            && let Some(sha) = st.head_oid.clone()
        {
            let short: String = sha.chars().take(7).collect();
            let label = short.clone();
            let create = primary_button("detached-branch", tr("Create Branch Here…"), None, p.accent, p)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_sheet(super::sheets::SheetKind::NewBranch { from: sha.clone(), label: label.clone() }, window, cx)
                }))
                .into_any_element();
            return Some(card(
                "circle-dot",
                p.modified,
                tr("Not on a branch").into(),
                trf("You're on commit %@. Commits made here belong to no branch and are easy to lose. Create a branch to keep them.", &[&short]),
                vec![create],
            ));
        }
        None
    }

    /// BranchReviewBar.countAhead: commits on HEAD that aren't on the base
    /// branch; on the base itself none, and without a base the upstream's
    /// ahead count.
    pub(super) fn count_review_ahead(&mut self, cx: &mut Context<Self>) {
        let Some(branch) = self.repo.status.branch.clone().filter(|_| !self.repo.head_id.is_empty()) else {
            self.review_ahead = None;
            self.review_ahead_task = None;
            return;
        };
        let fallback = self.repo.status.upstream.clone().filter(|_| self.repo.status.ahead > 0).map(|up| (self.repo.status.ahead, up));
        let base = self.base_ref();
        if base == "HEAD" {
            self.review_ahead = fallback;
            return;
        }
        if branch == self.base_branch_name() {
            self.review_ahead = None;
            return;
        }
        let root = self.repo.path.clone();
        self.review_ahead_task = Some(cx.spawn(async move |this, cx| {
            let range = format!("{base}..HEAD");
            let n = cx
                .background_executor()
                .spawn(async move { git_cowork_core::run::text(&root, &["rev-list", "--count", &range]).trim().parse::<usize>().ok() })
                .await;
            this.update(cx, |this, cx| {
                let next = match n {
                    Some(n) => Some((n, base)),
                    None => fallback,
                };
                if this.review_ahead != next {
                    this.review_ahead = next;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// BranchReviewBar under the commit box: the open review of this branch,
    /// else "3 commits ahead of origin/main · Request Review…".
    fn branch_review_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        use git_cowork_core::cowork::models::ReviewStatus;
        let branch = self.repo.status.branch.clone()?;
        let review = self.cowork.snapshot.reviews.iter().find(|r| r.status == ReviewStatus::Open && r.branch == branch);
        let bar = div().flex_none().border_t_1().border_color(p.separator).px(px(m::PANEL_PADDING));
        if let Some(r) = review {
            let (ic, c, title) = super::cowork_parts::verdict_style(r.overall(), p);
            let id = r.id.clone();
            return Some(
                bar.py(px(4.))
                    .child(
                        super::host::link_row("branch-review".into(), tr("Review"), super::cowork_parts::chip(title, Some(ic), c, p), None, r.title.clone(), trf("Show the review of %@", &[&r.branch]), p)
                            .on_click(cx.listener(move |this, _, _, cx| this.show_review(&id, cx))),
                    )
                    .into_any_element(),
            );
        }
        let (n, base) = self.review_ahead.clone().filter(|(n, _)| *n > 0)?;
        let label = if n == 1 { trf("1 commit ahead of %@", &[&base]) } else { trf("%lld commits ahead of %@", &[&n, &base]) };
        Some(
            bar.h(px(m::ROW + 8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(text(label, 11., p.secondary).min_w_0().truncate())
                .child(div().flex_1().min_w(px(4.)))
                .child(
                    div()
                        .id("branch-request-review")
                        .flex_none()
                        .cursor_pointer()
                        .child(text(tr("Request Review…"), 11., p.accent))
                        .tooltip(super::help::help(trf("Ask teammates to review %@", &[&branch]), p.dark))
                        .on_click(cx.listener(move |this, _, window, cx| this.request_review_sheet(branch.clone(), window, cx))),
                )
                .into_any_element(),
        )
    }

    /// Accent strip on the commit panel: "4 uncommitted files  View Changes".
    pub(super) fn working_copy_banner(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let n = self.repo.status.change_count();
        (n > 0).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(m::PANEL_PADDING))
                // Space.m above and below; the Divider overlays the bottom
                // padding there, so the border takes 1 of it here.
                .pt(px(8.))
                .pb(px(7.))
                .bg(alpha(p.accent, 0.12))
                .border_b_1()
                .border_color(p.separator)
                .child(icon("pencil-line", 13., p.accent))
                .child(text(if n == 1 { tr("1 uncommitted file").into() } else { trf("%lld uncommitted files", &[&n]) }, 13., p.text).font_weight(FontWeight::MEDIUM).min_w_0().truncate())
                // CommitPanel: the text has lineLimit(1), Spacer(minLength: Space.s).
                .child(div().flex_1().min_w(px(4.)))
                .child(action_button("view-changes", tr("View Changes"), None, p.accent, p).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(r) = this.rows.wip_row() {
                        this.select(r, cx);
                    }
                    this.close_diff(cx);
                })))
                .into_any_element()
        })
    }

}

/// SectionHeader: chevron, "Unstaged files", count; click to collapse.
/// `top`: the List's first header floats with a hairline under it across
/// the panel, as in the Changes panel.
#[allow(clippy::too_many_arguments)]
fn section_header(key: &'static str, title: &'static str, count: usize, collapsed: bool, top: bool, p: &Palette, cx: &mut Context<HistoryView>) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("section-{key}")))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(m::FILE_SECTION))
        .when(top, |d| d.h(px(m::FILE_SECTION + 1.)).mx(px(-m::PANEL_PADDING)).px(px(m::PANEL_PADDING)).border_b_1().border_color(p.separator))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this.collapsed_files.remove(key) {
                this.collapsed_files.insert(key);
            }
            cx.notify();
        }))
        .child(div().w(px(10.)).child(icon(if collapsed { "chevron-right" } else { "chevron-down" }, 10., p.secondary)))
        .child(text(title, 11., p.secondary).font_weight(FontWeight::SEMIBOLD))
        .child(text(count.to_string(), 11., p.secondary))
}

/// Another worktree's files in the Changes panel's order.
fn worktree_files(st: &WorkingStatus) -> Vec<FileChange> {
    st.conflicted.iter().chain(&st.unstaged).chain(&st.untracked).chain(&st.staged).cloned().collect()
}

// ---------------------------------------------------------------- diff rows

/// A part's name, in the words of the menu that takes one side (Use Mine,
/// Use Theirs; during a rebase Use My Commit, Use Upstream), and its color:
/// the user's own is always the green one.
fn conflict_part(part: Part, rebasing: bool, p: &Palette) -> (&'static str, Rgba) {
    match (part, rebasing) {
        (Part::Before, _) => (tr("Before both changes"), p.secondary),
        (Part::Ours, false) => (tr("Mine"), p.added),
        (Part::Theirs, false) => (tr("Theirs"), p.renamed),
        (Part::Ours, true) => (tr("Upstream"), p.renamed),
        (Part::Theirs, true) => (tr("My Commit"), p.added),
    }
}

/// The background, number column and changed words of a conflict's lines.
fn conflict_fill(tint: Rgba) -> (Option<Rgba>, Rgba, Option<Rgba>) {
    (Some(alpha(tint, 0.12)), alpha(tint, 0.20), Some(alpha(tint, 0.34)))
}

/// A heading instead of git's marker line: whose lines follow.
fn conflict_bar(at: &Conflict, rebasing: bool, p: &Palette) -> AnyElement {
    use diff_style as ds;
    let bar = div().flex().w_full().items_center().gap(px(6.)).px(px(ds::HUNK_INSET)).font_family(theme::FONT).whitespace_nowrap().overflow_hidden();
    match at {
        Conflict::Start(part, name) => {
            let (title, tint) = conflict_part(*part, rebasing, p);
            bar.h(px(ds::CONFLICT))
                .bg(alpha(tint, 0.20))
                .when(*part == Part::Ours, |d| d.border_t_1().border_color(p.separator))
                .child(text(title, 11., p.text).font_weight(FontWeight::SEMIBOLD).flex_none())
                .when(!name.is_empty(), |d| d.child(text(name.clone(), 11., p.secondary).min_w_0().truncate()))
                .into_any_element()
        }
        _ => bar.h(px(ds::LINE)).border_b_1().border_color(p.separator).child(text(tr("End of the conflict"), 11., p.tertiary)).into_any_element(),
    }
}

fn diff_row(doc: &DiffDocument, ix: usize, actions: &[HunkAction], busy: bool, p: &Palette, cx: &mut Context<HistoryView>) -> AnyElement {
    use diff_style as ds;
    let line = &doc.lines[ix];
    let digits = doc.max_line_number.to_string().len().max(3) as f32;
    let number_w = digits * ds::DIGIT + ds::NUMBER_PADDING * 2.;
    let gutter_w = number_w * 2.;
    let gutter_bg = alpha(p.text, 0.035);
    if let Some(at @ (Conflict::Start(..) | Conflict::End)) = &line.conflict {
        return conflict_bar(at, doc.rebasing, p);
    }

    match line.kind {
        Kind::Hunk => {
            let hunk = line.hunk.unwrap_or(0);
            let mut bar = div()
                .flex()
                .w_full()
                .font_family(theme::MONO)
                .items_center()
                .gap(px(6.))
                .h(px(ds::HUNK))
                .px(px(ds::HUNK_INSET))
                .bg(alpha(p.renamed, 0.10))
                .when(ix > 0, |d| d.border_t_1().border_color(p.separator))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(ds::GUTTER_FONT))
                        .text_color(p.secondary)
                        .child(line.text.clone()),
                );
            for &a in actions {
                let (title, tint) = match a {
                    HunkAction::Stage => (tr("Stage Hunk"), p.added),
                    HunkAction::Unstage => (tr("Unstage Hunk"), p.deleted),
                    HunkAction::Discard => (tr("Discard Hunk"), p.deleted),
                };
                bar = bar.child(
                    div()
                        .id(("hunk", hunk * 4 + a as usize))
                        .flex()
                        .items_center()
                        .h(px(BUTTON_HEIGHT))
                        .px(px(10.))
                        .rounded(px(6.))
                        .bg(blend(p.content, tint, if busy { 0.05 } else { 0.10 }))
                        .border_1()
                        .border_color(alpha(tint, if busy { 0.25 } else { 0.55 }))
                        .font_family(theme::FONT)
                        // A press on the button isn't a row selection.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .when(!busy, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.bg(blend(p.content, tint, 0.18)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if a == HunkAction::Discard {
                                        this.confirm_discard_hunk(hunk, cx);
                                    } else {
                                        this.hunk_action(hunk, a, window, cx);
                                    }
                                }))
                        })
                        .child(
                            text(title, 11., if busy { p.tertiary } else { p.readable_tint(tint) }).font_weight(FontWeight::MEDIUM),
                        ),
                );
            }
            bar.into_any_element()
        }
        Kind::Meta => div()
            .flex()
            .w_full()
            .font_family(theme::MONO)
            .h(px(ds::LINE))
            .child(div().w(px(gutter_w - 1.)).h_full().flex_none().bg(gutter_bg))
            .child(div().w(px(1.)).h_full().flex_none().bg(p.separator))
            .child(
                div()
                    .pl(px(ds::SIGN + ds::TEXT_INSET))
                    .font_family(theme::FONT)
                    .text_size(px(11.))
                    .text_color(p.secondary)
                    .whitespace_nowrap()
                    .child(line.text.clone()),
            )
            .into_any_element(),
        Kind::Added | Kind::Removed | Kind::Context => {
            let (bg, gutter, hl, sign) = match line.kind {
                Kind::Added => (Some(alpha(p.added, 0.14)), alpha(p.added, 0.22), Some(alpha(p.added, 0.34)), Some(("+", p.added))),
                Kind::Removed => {
                    (Some(alpha(p.deleted, 0.14)), alpha(p.deleted, 0.22), Some(alpha(p.deleted, 0.34)), Some(("−", p.deleted)))
                }
                _ => (None, gutter_bg, None, None),
            };
            let (bg, gutter, hl, sign) = match line.conflict {
                Some(Conflict::Line(part)) => {
                    let (bg, gutter, hl) = conflict_fill(conflict_part(part, doc.rebasing, p).1);
                    (bg, gutter, hl, None)
                }
                _ => (bg, gutter, hl, sign),
            };
            let number = |n: Option<usize>| {
                div()
                    .w(px(number_w))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .pr(px(ds::NUMBER_PADDING))
                    .text_size(px(ds::GUTTER_FONT))
                    .text_color(p.tertiary)
                    .children(n.map(|n| n.to_string()))
            };
            let mut styled = StyledText::new(SharedString::from(line.text.clone()));
            if let (Some(hl), Some(r)) = (hl, line.change.clone()) {
                if r.end > r.start {
                    styled = styled.with_highlights(vec![(r, HighlightStyle { background_color: Some(hl.into()), ..Default::default() })]);
                }
            }
            div()
                .flex()
                .w_full()
                .font_family(theme::MONO)
                .h(px(ds::LINE))
                .items_center()
                .when_some(bg, |d, c| d.bg(c))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .h_full()
                        .w(px(gutter_w))
                        .bg(if bg.is_some() { blend(p.content, gutter, 1.0) } else { gutter })
                        .border_r_1()
                        .border_color(p.separator)
                        .child(number(line.old))
                        .child(number(line.new)),
                )
                .child(
                    div()
                        .w(px(ds::SIGN))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .text_size(px(ds::FONT))
                        .children(sign.map(|(s, c)| text(s, ds::FONT, c))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pl(px(ds::TEXT_INSET))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(ds::FONT))
                        .text_color(p.text)
                        .child(styled),
                )
                .into_any_element()
        }
    }
}

/// WorktreePanel's "More" menu for the worktree at `path`.
fn worktree_more_menu(path: &std::path::Path) -> Vec<super::menu::MenuItem> {
    use super::menu::MenuItem;
    let (t, e, f, c) = (path.to_path_buf(), path.to_path_buf(), path.to_path_buf(), path.to_string_lossy().into_owned());
    vec![
        MenuItem::new(tr("Open in Terminal"), move |this, _, cx| {
            if let Err(err) = crate::external::open_terminal(&t) {
                this.inform(tr("Couldn't open a terminal").into(), err, cx);
            }
        }),
        MenuItem::new(tr("Open in Editor"), move |this, _, cx| {
            if let Err(err) = crate::external::open_editor(&e, &e) {
                this.inform(tr("Couldn't open the editor").into(), err, cx);
            }
        }),
        MenuItem::new(tr("Show in Files"), move |_, _, _| {
            let _ = crate::external::open(&f.to_string_lossy());
        }),
        MenuItem::Divider,
        MenuItem::new(tr("Copy Path"), move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(c.clone()))),
    ]
}

/// WorktreePanel.fileList's context menu: a file of another worktree.
fn worktree_file_menu(root: &std::path::Path, file: &FileChange, target: DiffTarget) -> Vec<super::menu::MenuItem> {
    use super::menu::MenuItem;
    let (dir, full, copy) = (root.to_path_buf(), root.join(&file.path), file.path.clone());
    vec![
        MenuItem::new(tr("Show Diff"), move |this, _, cx| this.open_diff(target.clone(), cx)),
        MenuItem::new(tr("Open in Editor"), move |this, _, cx| {
            if let Err(err) = crate::external::open_editor(&dir, &full) {
                this.inform(tr("Couldn't open the editor").into(), err, cx);
            }
        }),
        MenuItem::Divider,
        MenuItem::new(tr("Copy Path"), move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
    ]
}

/// DiffCanvasInput: a row that takes part in the selection (click,
/// shift-click, drag, right-click menu) and shows it.
fn selectable_row(row: AnyElement, ix: usize, sided: bool, sel: Option<DiffSel>, p: &Palette, cx: &mut Context<HistoryView>) -> AnyElement {
    let fill = alpha(p.accent, 0.22);
    let target = |left: Option<bool>| {
        div()
            .absolute()
            .top_0()
            .h_full()
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, window, cx| this.diff_press(ix, left, ev.modifiers.shift, window, cx)))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| this.diff_drag(ix, ev.pressed_button == Some(MouseButton::Left), cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, window, cx| this.diff_menu(ix, left, ev.position, window, cx)))
    };
    let mut d = div().relative().w_full().child(row);
    if sided {
        let shown = |left: bool| sel.is_some_and(|s| s.contains(ix) && s.left == left);
        d = d
            .child(target(Some(true)).left_0().w(relative(0.5)).when(shown(true), |d| d.bg(fill)))
            .child(target(Some(false)).right_0().w(relative(0.5)).when(shown(false), |d| d.bg(fill)));
    } else {
        // Spanning rows keep their buttons clickable: the handlers sit on
        // the row itself, the highlight is drawn underneath them.
        d = d
            .when(sel.is_some_and(|s| s.contains(ix)), |d| d.child(div().absolute().top_0().left_0().size_full().bg(fill)))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, window, cx| this.diff_press(ix, None, ev.modifiers.shift, window, cx)))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| this.diff_drag(ix, ev.pressed_button == Some(MouseButton::Left), cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, window, cx| this.diff_menu(ix, None, ev.position, window, cx)));
    }
    d.into_any_element()
}

impl HistoryView {
    /// DiffCanvas.mouseDown: a click selects the row, shift extends from the anchor.
    fn diff_press(&mut self, ix: usize, left: Option<bool>, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some(d) = self.open_diff.as_mut() else { return };
        let side = left.or(d.sel.map(|s| s.left)).unwrap_or(false);
        d.sel = Some(match d.sel {
            Some(s) if shift => DiffSel { start: s.anchor.min(ix), end: s.anchor.max(ix), dragging: true, ..s },
            _ => DiffSel { anchor: ix, start: ix, end: ix, left: side, dragging: true },
        });
        cx.notify();
    }

    /// DiffCanvas.mouseDragged.
    fn diff_drag(&mut self, ix: usize, pressed: bool, cx: &mut Context<Self>) {
        let Some(s) = self.open_diff.as_mut().and_then(|d| d.sel.as_mut()) else { return };
        if !s.dragging {
            return;
        }
        if !pressed {
            s.dragging = false;
            return;
        }
        let (start, end) = (s.anchor.min(ix), s.anchor.max(ix));
        if (start, end) != (s.start, s.end) {
            s.start = start;
            s.end = end;
            cx.notify();
        }
    }

    /// DiffCanvas.menu(for:): Copy, Select All and the hunk's actions.
    fn diff_menu(&mut self, ix: usize, left: Option<bool>, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let split = self.diff_split;
        let Some(d) = self.open_diff.as_mut() else { return };
        if !d.sel.is_some_and(|s| s.contains(ix)) {
            let side = left.or(d.sel.map(|s| s.left)).unwrap_or(false);
            d.sel = Some(DiffSel { anchor: ix, start: ix, end: ix, left: side, dragging: false });
        }
        let hunk = d.doc.as_ref().and_then(|doc| doc.hunk_of_row(split, ix));
        let actions: Vec<HunkAction> = match (&d.target, d.doc.as_ref().is_some_and(|doc| doc.supports_hunk_actions())) {
            (DiffTarget::Working(f), true) if f.old_path.is_none() && f.status != status::FileStatus::TypeChanged => match f.area {
                Area::Unstaged => vec![HunkAction::Discard, HunkAction::Stage],
                Area::Staged => vec![HunkAction::Unstage],
                _ => vec![],
            },
            _ => vec![],
        };
        let mut items = vec![
            super::menu::MenuItem::new(tr("Copy"), |this, _, cx| {
                this.diff_copy(cx);
            }),
            super::menu::MenuItem::new(tr("Select All"), |this, _, cx| {
                this.diff_select_all(cx);
            }),
        ];
        if let Some(h) = hunk.filter(|_| !actions.is_empty()) {
            items.push(super::menu::MenuItem::Divider);
            for a in actions {
                let title = match a {
                    HunkAction::Stage => tr("Stage Hunk"),
                    HunkAction::Unstage => tr("Unstage Hunk"),
                    HunkAction::Discard => tr("Discard Hunk…"),
                };
                items.push(if self.busy {
                    super::menu::MenuItem::disabled(title)
                } else {
                    super::menu::MenuItem::new(title, move |this, window, cx| {
                        if a == HunkAction::Discard {
                            this.confirm_discard_hunk(h, cx);
                        } else {
                            this.hunk_action(h, a, window, cx);
                        }
                    })
                });
            }
        }
        self.open_menu(at, items, cx);
    }

    /// DiffCanvas.copy. Returns false when there was nothing to copy.
    pub(super) fn diff_copy(&mut self, cx: &mut Context<Self>) -> bool {
        let split = self.diff_split;
        let Some(d) = self.open_diff.as_ref() else { return false };
        let (Some(doc), Some(s)) = (d.doc.as_ref(), d.sel) else { return false };
        cx.write_to_clipboard(ClipboardItem::new_string(doc.selection_text(split, s.start..=s.end, s.left)));
        true
    }

    /// DiffCanvas.selectAll. Returns false without an open diff.
    pub(super) fn diff_select_all(&mut self, cx: &mut Context<Self>) -> bool {
        let split = self.diff_split;
        let Some(d) = self.open_diff.as_mut() else { return false };
        let Some(n) = d.doc.as_ref().map(|doc| doc.row_count(split)).filter(|n| *n > 0) else { return false };
        let left = d.sel.is_some_and(|s| s.left);
        d.sel = Some(DiffSel { anchor: 0, start: 0, end: n - 1, left, dragging: false });
        cx.notify();
        true
    }
}

/// DiffCanvas.drawSplitRow: removed lines on the left beside the added
/// ones they pair with; one number column per side, a hairline between
/// the halves. Hunk bars and file-level meta rows span both sides.
fn split_row(doc: &DiffDocument, ix: usize, actions: &[HunkAction], busy: bool, p: &Palette, cx: &mut Context<HistoryView>) -> AnyElement {
    use diff_style as ds;
    let row = &doc.split_rows[ix];
    match row.kind {
        SplitKind::Hunk | SplitKind::Meta | SplitKind::Conflict => return row.left.map(|l| diff_row(doc, l, actions, busy, p, cx)).unwrap_or_else(|| div().into_any_element()),
        SplitKind::Code | SplitKind::Note => {}
    }
    let digits = doc.max_line_number.to_string().len().max(3) as f32;
    let number_w = digits * ds::DIGIT + ds::NUMBER_PADDING * 2.;
    let gutter_bg = alpha(p.text, 0.035);
    let note = row.kind == SplitKind::Note;
    let side = |index: Option<usize>, left: bool| -> Div {
        let half = div().flex().flex_1().min_w_0().h_full().overflow_hidden();
        let Some(i) = index else {
            // DiffStyle.emptySide: nothing on this side.
            return half.bg(alpha(p.text, 0.06)).child(div().w(px(number_w)).h_full().flex_none().border_r_1().border_color(p.separator));
        };
        let line = &doc.lines[i];
        if note {
            return half
                .child(div().w(px(number_w)).h_full().flex_none().bg(gutter_bg).border_r_1().border_color(p.separator))
                .child(
                    div()
                        .pl(px(ds::SIGN + ds::TEXT_INSET))
                        .font_family(theme::FONT)
                        .text_size(px(11.))
                        .text_color(p.secondary)
                        .whitespace_nowrap()
                        .child(line.text.clone()),
                );
        }
        let (bg, gutter, hl, sign) = match line.kind {
            Kind::Added => (Some(alpha(p.added, 0.14)), alpha(p.added, 0.22), Some(alpha(p.added, 0.34)), Some(("+", p.added))),
            Kind::Removed => (Some(alpha(p.deleted, 0.14)), alpha(p.deleted, 0.22), Some(alpha(p.deleted, 0.34)), Some(("−", p.deleted))),
            _ => (None, gutter_bg, None, None),
        };
        let (bg, gutter, hl, sign) = match line.conflict {
            Some(Conflict::Line(part)) => {
                let (bg, gutter, hl) = conflict_fill(conflict_part(part, doc.rebasing, p).1);
                (bg, gutter, hl, None)
            }
            _ => (bg, gutter, hl, sign),
        };
        let number = if left { line.old } else { line.new };
        let mut styled = StyledText::new(SharedString::from(line.text.clone()));
        if let (Some(hl), Some(r)) = (hl, line.change.clone())
            && r.end > r.start
        {
            styled = styled.with_highlights(vec![(r, HighlightStyle { background_color: Some(hl.into()), ..Default::default() })]);
        }
        half.items_center()
            .when_some(bg, |d, c| d.bg(c))
            .child(
                div()
                    .w(px(number_w))
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .pr(px(ds::NUMBER_PADDING))
                    .bg(if bg.is_some() { blend(p.content, gutter, 1.0) } else { gutter })
                    .border_r_1()
                    .border_color(p.separator)
                    .text_size(px(ds::GUTTER_FONT))
                    .text_color(p.tertiary)
                    .children(number.map(|n| n.to_string())),
            )
            .child(
                div()
                    .w(px(ds::SIGN))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .children(sign.map(|(s, c)| text(s, ds::FONT, c))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(ds::TEXT_INSET))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(ds::FONT))
                    .text_color(p.text)
                    .child(styled),
            )
    };
    div()
        .flex()
        .w_full()
        .font_family(theme::MONO)
        .h(px(ds::LINE))
        .child(side(row.left, true))
        .child(div().w(px(1.)).h_full().flex_none().bg(p.separator))
        .child(side(row.right, false))
        .into_any_element()
}

// ---------------------------------------------------------------- small views

/// ActionButtonStyle.secondary(tint): tinted text on a soft tinted fill.
pub(super) fn action_button(id: impl Into<ElementId>, title: impl Into<SharedString>, ic: Option<&'static str>, tint: Rgba, p: &Palette) -> Stateful<Div> {
    let fg = p.readable_tint(tint);
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(BUTTON_HEIGHT))
        .px(px(10.))
        .rounded(px(6.))
        .bg(alpha(tint, 0.15))
        .cursor_pointer()
        .hover(|s| s.bg(alpha(tint, 0.22)))
        .when_some(ic, |d, ic| d.child(icon(ic, 11., fg)))
        .child(text(title, 11., fg).font_weight(FontWeight::MEDIUM).whitespace_nowrap())
}

/// ActionButtonStyle.secondary() without a tint: faint fill, hairline border.
pub(super) fn neutral_button(id: impl Into<ElementId>, title: impl Into<SharedString>, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .h(px(BUTTON_HEIGHT))
        .px(px(10.))
        .rounded(px(6.))
        .bg(alpha(p.text, 0.05))
        .border_1()
        .border_color(p.separator)
        .cursor_pointer()
        .hover(|s| s.bg(alpha(p.text, 0.16)))
        .child(text(title, 11., p.text).font_weight(FontWeight::MEDIUM).whitespace_nowrap())
}

/// ActionButtonStyle.primary: filled with the tint, white semibold text.
pub(super) fn primary_button(id: impl Into<ElementId>, title: impl Into<SharedString>, ic: Option<&'static str>, tint: Rgba, _p: &Palette) -> Stateful<Div> {
    let fg = theme::white(1., 1.);
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(BUTTON_HEIGHT))
        .px(px(10.))
        .rounded(px(6.))
        .bg(tint)
        .cursor_pointer()
        .hover(|s| s.bg(alpha(tint, 0.88)))
        .when_some(ic, |d, ic| d.child(icon(ic, 11., fg)))
        .child(text(title, 11., fg).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().min_w_0().text_ellipsis())
}

/// A primary button that can't be pressed yet: faint fill, grey title.
pub(super) fn disabled_button(id: impl Into<ElementId>, title: impl Into<SharedString>, ic: Option<&'static str>, p: &Palette) -> Stateful<Div> {
    let bg = if p.dark { theme::white(1., 0.06) } else { theme::white(0., 0.05) };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(BUTTON_HEIGHT))
        .px(px(10.))
        .rounded(px(6.))
        .bg(bg)
        .when_some(ic, |d, ic| d.child(icon(ic, 11., p.tertiary)))
        .child(text(title, 11., p.tertiary).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().min_w_0().text_ellipsis())
}

/// Flat icon button of headers (HoverFillStyle.chrome).
fn chrome_button(id: &'static str, ic: &'static str, enabled: bool, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(22.))
        .rounded(px(6.))
        .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(alpha(p.text, 0.08))))
        .child(icon(ic, 13., if enabled { p.secondary } else { p.tertiary }))
}

/// One segment of a clickable segmented control.
/// A segment of a small segmented Picker: 16 high in a 1 pt inset, 11 pt
/// titles in the primary color (measured on git-cowork).
fn segment_button(id: &'static str, title: &'static str, on: bool, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(7.))
        .h(px(16.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .cursor_pointer()
        .when(on, |d| d.bg(p.segment_on()).border_1().border_color(p.separator))
        .child(text(title, 11., p.text))
}

pub(super) fn empty_state(ic: &'static str, title: &'static str, message: Option<&'static str>, p: &Palette) -> Div {
    empty_state_with(ic, title, message.map(SharedString::from), None, None, p)
}

/// EmptyState with `messageWidth` and actions (a button below, Space.s
/// further down), all in the centered stack.
pub(super) fn empty_state_with(
    ic: &'static str,
    title: impl Into<SharedString>,
    message: Option<SharedString>,
    message_width: Option<f32>,
    actions: Option<AnyElement>,
    p: &Palette,
) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        // In a row (the inbox popover) it may shrink below its message's
        // one-line width, so the message wraps like EmptyState's Text.
        .min_w_0()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .p(px(24.))
        .child(icon(ic, 28., p.tertiary))
        .child(text(title, 13., p.text).font_weight(FontWeight::MEDIUM))
        .when_some(message, |d, msg| d.child(text(msg, 11., p.secondary).text_center().when_some(message_width, |t, w| t.max_w(px(w)))))
        .when_some(actions, |d, a| d.child(div().pt(px(4.)).child(a)))
}
