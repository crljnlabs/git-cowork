//! Sheets.swift and PushSheets.swift: small forms that slide down from the
//! toolbar (SheetScaffold): New Branch, New Tag, Rename Branch, Stash,
//! Add Worktree, Push target, Add Remote.

use git_cowork_core::i18n::{tr, trf};
use std::path::{Path, PathBuf};

use gpui_kit::base::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::branch;
use git_cowork_core::cowork::edit::{ReviewDraft, TaskDraft};
use git_cowork_core::cowork::models::{TaskStatus, TeamMember};
use git_cowork_core::names;
use git_cowork_core::refs;
use git_cowork_core::remote;
use git_cowork_core::run::GitError;
use git_cowork_core::stash;

use super::changes::Refresh;
use super::menu::MenuItem;
use super::{HistoryView, icon, text};
use crate::theme::{self, Palette, alpha};

pub(super) mod merge;
mod publish;
mod delete_branch;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SheetKind {
    NewBranch { from: String, label: String },
    NewTag { sha: String },
    RenameBranch(String),
    AddWorktree { base: Option<String> },
    Stash,
    /// Where a branch goes: one without an upstream, or "Other…" in
    /// "Where should … go?" (`other`). `force`: a Force Push asked for it.
    PushTarget { branch: String, force: bool, other: bool },
    AddRemote { then_push: Option<String> },
    /// Publish Repository (this app's own): a new repository on a signed-in
    /// account's server, added as a remote; `branch` is pushed there.
    Publish { branch: Option<String> },
    /// EditRemoteSheet: rename a remote and/or change its URL.
    EditRemote { old: String, old_url: String },
    /// NewTaskSheet: title, description, status, assignee, labels.
    NewTask { status: TaskStatus },
    /// RequestReviewSheet: base, title, reviewers, note, task.
    RequestReview { branch: String },
    /// TeamSheet: handle, name and email per member; inputs come in threes.
    Team,
    /// CreatePullSheet: title, description, base, draft; pushes first if needed.
    CreatePull { branch: String },
    /// Merge Pull Request (this app's own): asks GitHub, then merges.
    MergePull { number: i64 },
    /// It is merged: what is left of it and can be deleted.
    PullMerged { number: i64 },
    /// Delete a branch: here, on the server, with its worktree.
    DeleteBranch { name: String },
    /// CreateReleaseSheet: a release for `tag`, or for a new tag at `sha`.
    /// The tag is pushed first; the release's page opens afterwards.
    CreateRelease { tag: Option<String>, sha: String },
    /// StartTaskSheet: a task shared between repositories, started in the ones ticked.
    StartTask { id: String, worktree: bool },
    /// IdentitySheet: the name and email git signs commits with.
    Identity,
    /// Add Submodule (this app's own): URL, folder (follows the URL until
    /// typed), branch (optional).
    AddSubmodule,
}

pub struct Sheet {
    pub kind: SheetKind,
    /// The text fields, in the order the sheet shows them.
    inputs: Vec<Entity<InputState>>,
    /// "Check out after creating", "Open in a new tab", "Draft".
    check: bool,
    /// Create Release: "Pre-release".
    check2: bool,
    /// Create Release: the tag this sheet made, so trying again after a
    /// failed push doesn't count it as taken.
    made_tag: Option<String>,
    /// Add Worktree: 0 new branch, 1 existing branch.
    mode: usize,
    /// The picked existing branch (Add Worktree) or remote (Push target).
    pick: String,
    /// The folder was typed or chosen, so it no longer follows the branch.
    path_edited: bool,
    error: Option<String>,
    running: bool,
    /// New Task: the description, its status and assignee ("" = nobody).
    area: Option<Entity<TextareaState>>,
    status: TaskStatus,
    assignee: String,
    /// Request Review: the reviewers ticked and the linked task ("" = none).
    reviewers: Vec<String>,
    task: String,
    /// Start Task: the task's repositories (their ids are ticked in `reviewers`).
    start: Vec<super::task_start::StartTarget>,
    /// Publish Repository: accounts, owners, and what an earlier try made.
    publish: Option<publish::PublishState>,
    /// Merge Pull Request: what GitHub says about it, later what is left.
    merge: Option<merge::MergeSheet>,
    /// Delete a branch: how it stands, and what is ticked.
    delete: Option<delete_branch::DeleteBranch>,
    _subs: Vec<Subscription>,
}

impl Sheet {
    fn value(&self, i: usize, cx: &App) -> String {
        self.inputs.get(i).map(|e| e.read(cx).value().to_string()).unwrap_or_default()
    }
}

impl HistoryView {
    /// The Start Task sheet stays open with what went wrong.
    pub(super) fn start_sheet_failed(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(s) = self.sheet.as_mut() {
            s.running = false;
            s.error = Some(message);
        }
        cx.notify();
    }

    fn free_branches(&self) -> Vec<String> {
        let mut v: Vec<String> =
            self.repo.locals.iter().filter(|b| !self.repo.worktrees.iter().any(|w| w.holds(b.as_str()))).cloned().collect();
        v.sort_by(|a, b| git_cowork_core::git::natural_cmp(a, b));
        v
    }

    pub(super) fn main_worktree(&self) -> PathBuf {
        self.repo.worktrees.iter().find(|w| w.is_main).map(|w| w.path.clone()).unwrap_or_else(|| self.repo.path.clone())
    }

    /// Linux: under the push sheet's name field while it has the focus, the
    /// branches on `remote` that match what is typed, ten at most; at once
    /// when the field is empty, so it reads as a search. The upstream and a
    /// branch of the same name come first. A click fills the field in.
    fn push_suggestions(&self, remote: &str, s: &Sheet, branch: &str, window: &Window, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let typed = s.value(0, cx);
        let upstream = self.repo.status.upstream.clone().unwrap_or_default();
        let upstream_branch = upstream.strip_prefix(&format!("{remote}/")).unwrap_or("").to_string();
        let names = remote::push_suggestions(&self.repo.remotes, remote, &typed, &[upstream_branch.as_str(), branch], 10);
        // Just what was typed (picked): nothing more to offer.
        if names.is_empty() || names.len() == 1 && names[0] == typed {
            return None;
        }
        let _ = window;
        let input = s.inputs[0].clone();
        let mut list = div().flex().flex_col().py(px(2.)).rounded(px(6.)).bg(p.control).border_1().border_color(p.separator);
        for (i, name) in names.into_iter().enumerate() {
            let (input, value) = (input.clone(), name.clone());
            list = list.child(
                div()
                    .id(("push-suggestion", i))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(22.))
                    .px(px(8.))
                    .cursor_pointer()
                    .hover(|st| st.bg(p.hover))
                    .child(icon("git-branch", 11., p.secondary))
                    .child(text(format!("{remote}/{name}"), 12., p.text).min_w_0().truncate())
                    // Mouse down: the field keeps its focus (a click would blur it first).
                    .on_mouse_down(MouseButton::Left, cx.listener(move |_, _, window, cx| {
                        cx.stop_propagation();
                        input.update(cx, |st, cx| st.set_value(value.clone(), window, cx));
                        cx.notify();
                    })),
            );
        }
        Some(list)
    }

    pub(super) fn default_remote(&self) -> Option<String> {
        let r = &self.repo.remote_names;
        r.iter().find(|n| *n == "origin").or(r.first()).cloned()
    }

    pub(super) fn open_sheet(&mut self, kind: SheetKind, window: &mut Window, cx: &mut Context<Self>) {
        let field = |placeholder: &str, value: &str, window: &mut Window, cx: &mut Context<Self>| {
            let (placeholder, value) = (placeholder.to_string(), value.to_string());
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value))
        };
        let mut check = true;
        let mut mode = 0;
        let mut pick = String::new();
        let inputs = match &kind {
            SheetKind::NewBranch { .. } => vec![field(tr("Branch name"), "", window, cx)],
            SheetKind::NewTag { .. } => vec![field(tr("Tag name, e.g. v1.2.0"), "", window, cx), field(tr("Message (optional, makes an annotated tag)"), "", window, cx)],
            SheetKind::RenameBranch(old) => vec![field(tr("New name"), old, window, cx)],
            SheetKind::MergePull { .. } | SheetKind::PullMerged { .. } | SheetKind::DeleteBranch { .. } => vec![],
            SheetKind::Stash => vec![field(tr("Message (optional)"), "", window, cx)],
            // "Use for all repositories" starts on.
            SheetKind::Identity => vec![field(tr("Name"), &full_user_name(), window, cx), field(tr("Email"), "", window, cx)],
            SheetKind::PushTarget { branch, other, .. } => {
                pick = self.default_remote().unwrap_or_else(|| "origin".into());
                // "Other…": empty, so the field lists the remote's branches.
                vec![field(tr("Branch name"), if *other { "" } else { branch }, window, cx)]
            }
            SheetKind::AddRemote { .. } => {
                let free = ["origin", "upstream"].into_iter().find(|n| !self.repo.remote_names.iter().any(|r| r == n)).unwrap_or("");
                vec![field(tr("Name"), free, window, cx), field(tr("git@github.com:org/repo.git or https://…"), "", window, cx)]
            }
            SheetKind::EditRemote { old, old_url } => vec![field(tr("Name"), old, window, cx), field(tr("git@github.com:org/repo.git or https://…"), old_url, window, cx)],
            SheetKind::AddSubmodule => vec![
                field(tr("git@github.com:org/repo.git or https://…"), "", window, cx),
                field(tr("e.g. libs/name"), "", window, cx),
                field(tr("Its default branch"), "", window, cx),
            ],
            SheetKind::Publish { .. } => {
                let (name, remote) = publish::defaults(self);
                vec![field(tr("Name"), &name, window, cx), field(tr("Description (optional)"), "", window, cx), field(tr("Remote name"), &remote, window, cx)]
            }
            SheetKind::NewTask { .. } => vec![field(tr("What needs doing?"), "", window, cx), field(tr("Labels, separated by commas"), "", window, cx)],
            SheetKind::StartTask { worktree, .. } => {
                check = *worktree;
                vec![]
            }
            SheetKind::Team => {
                // From the saved team, or from everyone seen in commits.
                let saved = self.cowork.snapshot.team.clone();
                let start = if saved.is_empty() { self.cowork.people() } else { saved };
                let mut v = Vec::new();
                for m in start {
                    let handle = if m.handle.is_empty() { m.email.split('@').next().unwrap_or("").to_string() } else { m.handle.clone() };
                    v.push(field(tr("handle"), &handle, window, cx));
                    v.push(field(tr("Name"), &m.name, window, cx));
                    v.push(field(tr("name@example.com"), &m.email, window, cx));
                }
                v
            }
            SheetKind::CreatePull { branch } => {
                // "Draft" starts off.
                check = false;
                let base = self.base_branch_name();
                pick = if base == *branch { String::new() } else { base };
                let tip = self.repo.branches.get(branch).map(|b| b.target.clone());
                let subject = tip.and_then(|t| self.repo.commits.iter().find(|c| c.id == t).map(|c| c.subject.clone())).unwrap_or_else(|| branch.clone());
                vec![field(tr("Title"), &subject, window, cx)]
            }
            SheetKind::CreateRelease { tag, .. } => {
                check = false;
                // The title follows the tag until it's changed by hand; `pick`
                // remembers the tag it last followed.
                let name = tag.clone().or_else(|| git_cowork_core::host::ReleaseDraft::next_tag(&self.repo.tags)).unwrap_or_default();
                pick = name.clone();
                match tag {
                    Some(_) => vec![field(tr("Title"), &name, window, cx)],
                    None => vec![field(tr("Tag name, e.g. v1.2.0"), &name, window, cx), field(tr("Title"), &name, window, cx)],
                }
            }
            SheetKind::RequestReview { branch } => {
                // "Also open a Pull Request page" starts off.
                check = false;
                let base = self.base_branch_name();
                pick = if base == *branch { String::new() } else { base };
                let tip = self.repo.branches.get(branch).map(|b| b.target.clone());
                let subject = tip.and_then(|t| self.repo.commits.iter().find(|c| c.id == t).map(|c| c.subject.clone())).unwrap_or_else(|| branch.clone());
                vec![field(tr("Title"), &subject, window, cx)]
            }
            SheetKind::AddWorktree { base } => {
                let free = self.free_branches();
                let is_remote = base.as_ref().is_some_and(|b| self.repo.remotes.contains(b));
                let suggested = if is_remote {
                    names::split_remote(base.as_deref().unwrap_or(""), &self.repo.remote_names).map(|(_, b)| b.to_string()).unwrap_or_default()
                } else {
                    String::new()
                };
                let start_existing = base.as_ref().is_some_and(|b| self.repo.locals.contains(b) && free.contains(b));
                mode = if start_existing { 1 } else { 0 };
                pick = if start_existing { base.clone().unwrap_or_default() } else { free.first().cloned().unwrap_or_default() };
                let base_value = base.clone().or(self.repo.status.branch.clone()).unwrap_or_else(|| "HEAD".into());
                vec![field(tr("e.g. claude/fix-login"), &suggested, window, cx), field("", &base_value, window, cx), field("", "", window, cx)]
            }
        };
        if matches!(kind, SheetKind::AddWorktree { .. }) {
            check = true;
        }
        let mut subs = Vec::new();
        for (i, input) in inputs.iter().enumerate() {
            subs.push(cx.subscribe_in(input, window, move |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::Change => {
                    this.sheet_changed(i, window, cx);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.submit_sheet(window, cx),
                _ => {}
            }));
        }
        if let Some(first) = inputs.first() {
            first.update(cx, |s, cx| s.focus(window, cx));
        }
        let status = match &kind {
            SheetKind::NewTask { status } => *status,
            _ => TaskStatus::Todo,
        };
        let area = match &kind {
            SheetKind::NewTask { .. } => Some(cx.new(|cx| TextareaState::new(window, cx).placeholder(tr("Description (optional)")).rows(4))),
            SheetKind::RequestReview { .. } => Some(cx.new(|cx| TextareaState::new(window, cx).placeholder(tr("What should reviewers look at? (optional)")).rows(3))),
            SheetKind::CreatePull { .. } => Some(cx.new(|cx| TextareaState::new(window, cx).placeholder(tr("Description (optional)")).rows(5))),
            SheetKind::CreateRelease { .. } => Some(cx.new(|cx| TextareaState::new(window, cx).placeholder(tr("Release notes (optional)")).rows(7))),
            _ => None,
        };
        if let SheetKind::CreateRelease { tag, sha } = &kind {
            self.fill_release_notes(tag.as_ref().map(|t| format!("refs/tags/{t}")).unwrap_or_else(|| sha.clone()), window, cx);
        }
        let task = match &kind {
            SheetKind::RequestReview { branch } => self.cowork.snapshot.tasks.iter().find(|t| t.branch.as_deref() == Some(branch.as_str())).map(|t| t.id.clone()).unwrap_or_default(),
            _ => String::new(),
        };
        self.sheet = Some(Sheet {
            kind,
            inputs,
            check,
            mode,
            check2: false,
            made_tag: None,
            pick,
            path_edited: false,
            error: None,
            running: false,
            area,
            status,
            assignee: String::new(),
            reviewers: Vec::new(),
            task,
            start: Vec::new(),
            publish: None,
            merge: None,
            delete: None,
            _subs: subs,
        });
        publish::opened(self, cx);
        merge::opened(self, window, cx);
        if let Some(SheetKind::StartTask { id, .. }) = self.sheet.as_ref().map(|s| s.kind.clone()) {
            let targets = self.start_targets(&id, cx);
            if let Some(s) = self.sheet.as_mut() {
                // Every repository that can be reached is ticked.
                s.reviewers = targets.iter().filter(|t| t.available()).map(|t| t.id.clone()).collect();
                s.start = targets;
            }
        }
        self.update_worktree_path(window, cx);
        cx.notify();
    }

    pub(super) fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Not while its git runs: the sheet shows how that went (Esc is swallowed).
        if self.sheet.as_ref().is_some_and(|s| s.running) {
            return true;
        }
        let open = self.sheet.take().is_some();
        if open {
            window.focus(&self.focus, cx);
            cx.notify();
        }
        open
    }

    fn sheet_changed(&mut self, field: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet.as_mut() else { return };
        if let SheetKind::CreateRelease { tag: None, .. } = sheet.kind {
            if field == 0 {
                let new = sheet.value(0, cx);
                let old = std::mem::replace(&mut sheet.pick, new.clone());
                let title = sheet.inputs[1].clone();
                if title.read(cx).value() == old.as_str() {
                    title.update(cx, |st, cx| st.set_value(new, window, cx));
                }
            }
            return;
        }
        if sheet.kind == SheetKind::AddSubmodule {
            let suggested = git_cowork_core::submodule::default_path(&sheet.value(0, cx));
            if field == 1 {
                // Typed by the user (not our own update) unless it still matches.
                if sheet.value(1, cx) != suggested {
                    sheet.path_edited = true;
                }
            } else if field == 0 && !sheet.path_edited {
                let input = sheet.inputs[1].clone();
                if input.read(cx).value() != suggested.as_str() {
                    input.update(cx, |st, cx| st.set_value(suggested, window, cx));
                }
            }
            return;
        }
        if !matches!(sheet.kind, SheetKind::AddWorktree { .. }) {
            return;
        }
        if field == 2 {
            // Typed by the user (not our own update) unless it still matches the suggestion.
            let typed = sheet.value(2, cx);
            let target = self.worktree_target(cx);
            if typed != self.suggested_path(&target) {
                if let Some(s) = self.sheet.as_mut() {
                    s.path_edited = true;
                }
            }
        } else {
            self.update_worktree_path(window, cx);
        }
    }

    fn worktree_target(&self, cx: &App) -> String {
        let Some(s) = self.sheet.as_ref() else { return String::new() };
        if s.mode == 0 { s.value(0, cx) } else { s.pick.clone() }
    }

    fn suggested_path(&self, target: &str) -> String {
        if target.is_empty() { String::new() } else { refs::suggest_worktree_path(&self.main_worktree(), target) }
    }

    fn update_worktree_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.sheet.as_ref() else { return };
        if !matches!(s.kind, SheetKind::AddWorktree { .. }) || s.path_edited {
            return;
        }
        let path = self.suggested_path(&self.worktree_target(cx));
        let input = s.inputs[2].clone();
        if input.read(cx).value() != path.as_str() {
            input.update(cx, |st, cx| st.set_value(path, window, cx));
        }
    }

    /// Whether the confirm button is enabled, and a note under the fields
    /// ("A branch named x already exists.").
    fn sheet_state(&self, cx: &App) -> (bool, Option<String>) {
        let Some(s) = self.sheet.as_ref() else { return (false, None) };
        let busy = self.busy || s.running;
        let v0 = s.value(0, cx);
        let (ok, note) = match &s.kind {
            SheetKind::NewBranch { .. } => {
                let taken = self.repo.locals.contains(&v0);
                (names::is_valid(&v0) && !taken, taken.then(|| trf("A branch named %@ already exists.", &[&v0])))
            }
            SheetKind::NewTag { .. } => {
                let taken = self.repo.tags.contains(&v0);
                (names::is_valid(&v0) && !taken, taken.then(|| trf("A tag named %@ already exists.", &[&v0])))
            }
            SheetKind::RenameBranch(old) => {
                let taken = v0 != *old && self.repo.locals.contains(&v0);
                (names::is_valid(&v0) && v0 != *old && !taken, taken.then(|| trf("A branch named %@ already exists.", &[&v0])))
            }
            SheetKind::Stash => (true, None),
            SheetKind::MergePull { .. } | SheetKind::PullMerged { .. } => (merge::state(s), None),
            SheetKind::DeleteBranch { .. } => (!busy && delete_branch::state(s), None),
            SheetKind::Identity => (!v0.trim().is_empty() && s.value(1, cx).contains('@'), None),
            SheetKind::NewTask { .. } => (!v0.trim().is_empty(), None),
            SheetKind::StartTask { id, .. } => {
                let branch = self.cowork.task(id).and_then(git_cowork_core::task_start::branch_name);
                (!s.running && !s.reviewers.is_empty() && branch.is_some(), None)
            }
            SheetKind::RequestReview { .. } => (!v0.trim().is_empty() && !s.pick.is_empty() && !s.reviewers.is_empty(), None),
            SheetKind::CreatePull { .. } => (!s.running && !v0.trim().is_empty() && !s.pick.is_empty() && !self.busy, None),
            SheetKind::CreateRelease { tag, .. } => {
                let (name, title) = release_fields(s, tag, cx);
                let taken = tag.is_none() && self.repo.tags.contains(&name) && s.made_tag.as_deref() != Some(name.as_str());
                (!busy && names::is_valid(&name) && !taken && !title.is_empty(), taken.then(|| trf("A tag named %@ already exists.", &[&name])))
            }
            SheetKind::Team => {
                let problem = team_problem(&team_rows(s, cx));
                (problem.is_none(), problem)
            }
            SheetKind::PushTarget { .. } => (names::is_valid(&v0), None),
            SheetKind::Publish { .. } => publish::state(self, s, cx),
            SheetKind::AddRemote { .. } => {
                let taken = self.repo.remote_names.contains(&v0);
                let url = s.value(1, cx).trim().to_string();
                (names::is_valid(&v0) && !taken && refs::is_usable_url(&url), taken.then(|| trf("A remote named %@ already exists.", &[&v0])))
            }
            SheetKind::EditRemote { old, old_url } => {
                let taken = v0 != *old && self.repo.remote_names.contains(&v0);
                let url = s.value(1, cx).trim().to_string();
                let unchanged = v0 == *old && url == *old_url;
                (names::is_valid(&v0) && !taken && refs::is_usable_url(&url) && !unchanged, taken.then(|| trf("A remote named %@ already exists.", &[&v0])))
            }
            SheetKind::AddSubmodule => {
                let url = v0.trim().to_string();
                let folder = s.value(1, cx).trim().trim_end_matches('/').to_string();
                let inside = !folder.is_empty() && !Path::new(&folder).is_absolute() && !folder.split(['/', '\\']).any(|p| p == ".." || p == ".git");
                let target = self.repo.path.join(&folder);
                let taken = inside && std::fs::read_dir(&target).is_ok_and(|mut d| d.next().is_some());
                let note = if taken {
                    Some(tr("That folder already exists").to_string())
                } else if !folder.is_empty() && !inside {
                    Some(tr("A folder inside this repository, e.g. libs/name").to_string())
                } else {
                    None
                };
                (refs::is_usable_url(&url) && inside && !taken, note)
            }
            SheetKind::AddWorktree { .. } => {
                let path = s.value(2, cx);
                let exists = !path.is_empty() && Path::new(&path).exists();
                let ok = !path.is_empty()
                    && !exists
                    && if s.mode == 0 { names::is_valid(&v0) && !self.repo.locals.contains(&v0) } else { !s.pick.is_empty() };
                (ok, exists.then(|| tr("That folder already exists").to_string()))
            }
        };
        (ok && !busy, note)
    }

    pub(super) fn submit_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sheet_state(cx).0 {
            return;
        }
        let Some(s) = self.sheet.as_ref() else { return };
        let v0 = s.value(0, cx);
        let v1 = s.value(1, cx);
        let check = s.check;
        match s.kind.clone() {
            SheetKind::StartTask { id, .. } => {
                let Some(branch) = self.cowork.task(&id).and_then(git_cowork_core::task_start::branch_name) else { return };
                let chosen: Vec<_> = s.start.iter().filter(|t| s.reviewers.contains(&t.id)).cloned().collect();
                if let Some(s) = self.sheet.as_mut() {
                    s.running = true;
                    s.error = None;
                }
                cx.notify();
                self.run_start_sheet(id, branch, check, chosen, window, cx);
            }
            SheetKind::Team => {
                let members: Vec<TeamMember> = team_rows(s, cx)
                    .into_iter()
                    .filter(|(_, _, e)| !e.trim().is_empty())
                    .map(|(h, n, e)| {
                        let handle = team_handle(&h, &e);
                        let name = n.trim();
                        TeamMember::new(&handle, if name.is_empty() { &handle } else { name }, e.trim())
                    })
                    .collect();
                if let Some(s) = self.sheet.as_mut() {
                    s.running = true;
                    s.error = None;
                }
                self.save_team(
                    members,
                    Box::new(|this, r, window, cx| {
                        if let Some(s) = this.sheet.as_mut() {
                            s.running = false;
                        }
                        match r {
                            Err(e) => {
                                if let Some(s) = this.sheet.as_mut() {
                                    s.error = Some(trf("Couldn't save the team. %@", &[&e]));
                                }
                            }
                            Ok(()) => {
                                this.close_sheet(window, cx);
                            }
                        }
                        cx.notify();
                    }),
                    cx,
                );
                cx.notify();
            }
            SheetKind::CreatePull { branch } => {
                let draft = PullDraft {
                    title: v0.trim().to_string(),
                    details: s.area.as_ref().map(|a| a.read(cx).value()).unwrap_or_default().to_string(),
                    branch: branch.clone(),
                    base: s.pick.clone(),
                    draft: check,
                };
                if let Some(s) = self.sheet.as_mut() {
                    s.running = true;
                    s.error = None;
                }
                // CreatePullSheet.create: push first when the branch needs it,
                // as the toolbar's Push does (one action at a time, its alert).
                let push = self.push_problem(&branch).and_then(|_| {
                    let up = self.repo.branches.get(&branch).and_then(|b| b.upstream.clone());
                    branch::push_arguments(&branch, up.as_deref(), &self.repo.remote_names, self.default_remote().as_deref())
                });
                match push {
                    Some(args) => self.run_git(
                        tr("Push"),
                        Refresh::All,
                        move |root| branch::push_args(root, &args),
                        move |this, pushed, window, cx| {
                            if pushed.is_some() {
                                this.create_pull(draft, window, cx);
                            } else if let Some(s) = this.sheet.as_mut() {
                                s.running = false;
                                s.error = Some(trf("Couldn't push %@.", &[&draft.branch]));
                            }
                        },
                        window,
                        cx,
                    ),
                    None => self.create_pull(draft, window, cx),
                }
                cx.notify();
            }
            SheetKind::CreateRelease { tag, sha } => {
                let (name, title) = release_fields(&s, &tag, cx);
                let gitlab = self.host.as_ref().and_then(|h| h.read(cx).account_kind()).is_some_and(|k| !git_cowork_core::host::release_has_draft_and_prerelease(k));
                let draft = ReleaseInput {
                    tag: name,
                    sha,
                    title,
                    notes: s.area.as_ref().map(|a| a.read(cx).value().to_string()).unwrap_or_default(),
                    draft: !gitlab && check,
                    prerelease: !gitlab && s.check2,
                };
                if let Some(s) = self.sheet.as_mut() {
                    s.running = true;
                    s.error = None;
                }
                self.create_release(draft, window, cx);
                cx.notify();
            }
            SheetKind::RequestReview { branch } => {
                // In the order the sheet lists them (RequestReviewSheet.request).
                let picked = s.reviewers.clone();
                let reviewers: Vec<String> = self.cowork.others().into_iter().map(|m| m.email).filter(|e| picked.contains(e)).collect();
                let draft = ReviewDraft {
                    branch,
                    base: s.pick.clone(),
                    title: v0.trim().to_string(),
                    reviewers,
                    body: s.area.as_ref().map(|a| a.read(cx).value().trim().to_string()).unwrap_or_default(),
                    task_id: (!s.task.is_empty()).then(|| s.task.clone()),
                };
                let pr_url = if s.check { self.links(None).map(|l| l.new_pull_request_url(&draft.branch, Some(&draft.base))) } else { None };
                if let Some(s) = self.sheet.as_mut() {
                    s.running = true;
                    s.error = None;
                }
                self.request_review(
                    draft,
                    |id| -> super::cowork::WriteDone {
                        Box::new(move |this, r, window, cx| {
                            if let Some(s) = this.sheet.as_mut() {
                                s.running = false;
                            }
                            match r {
                                Err(e) => {
                                    if let Some(s) = this.sheet.as_mut() {
                                        s.error = Some(trf("Couldn't save the review request. %@", &[&e]));
                                    }
                                }
                                Ok(()) => {
                                    this.close_sheet(window, cx);
                                    this.show_review(&id, cx);
                                    if let Some(url) = pr_url.clone() {
                                        let _ = crate::external::open(&url);
                                    }
                                }
                            }
                            cx.notify();
                        })
                    },
                    cx,
                );
                cx.notify();
            }
            SheetKind::NewTask { .. } => {
                let known = self.cowork.all_labels();
                let mut labels: Vec<String> = Vec::new();
                for n in v1.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                    if !labels.iter().any(|l| l.to_lowercase() == n.to_lowercase()) {
                        labels.push(known.iter().find(|k| k.to_lowercase() == n.to_lowercase()).cloned().unwrap_or_else(|| n.to_string()));
                    }
                }
                let body = s.area.as_ref().map(|a| a.read(cx).value().trim().to_string()).unwrap_or_default();
                let draft = TaskDraft {
                    title: v0.trim().to_string(),
                    status: s.status,
                    assignee: (!s.assignee.is_empty()).then(|| s.assignee.clone()),
                    labels,
                    body,
                };
                if let Some(s) = self.sheet.as_mut() {
                    s.running = true;
                    s.error = None;
                }
                self.create_task(
                    draft,
                    |id| -> super::cowork::WriteDone {
                        Box::new(move |this, r, window, cx| match r {
                            Err(e) => {
                                // The sheet stays open, so nothing typed is lost.
                                if let Some(s) = this.sheet.as_mut() {
                                    s.running = false;
                                    s.error = Some(trf("Couldn't save the task. %@", &[&e]));
                                }
                            }
                            Ok(()) => {
                                if let Some(s) = this.sheet.as_mut() {
                                    s.running = false;
                                }
                                this.close_sheet(window, cx);
                                this.open_diff = None;
                                this.center = super::CenterMode::Board;
                                this.cowork_selection = Some(super::cowork::CoworkSelection::Task(id));
                                cx.notify();
                            }
                        })
                    },
                    cx,
                );
                cx.notify();
            }
            SheetKind::NewBranch { from, .. } => self.run_sheet("Create branch", move |root| refs::create_branch(root, &v0, &from, check), |_, _, _| {}, window, cx),
            SheetKind::NewTag { sha } => self.run_sheet("Create tag", move |root| refs::create_tag(root, &v0, &sha, v1.trim()), |_, _, _| {}, window, cx),
            SheetKind::RenameBranch(old) => self.run_sheet("Rename branch", move |root| refs::rename_branch(root, &old, &v0), |_, _, _| {}, window, cx),
            SheetKind::Stash => self.run_sheet(tr("Stash"), move |root| stash::push(root, v0.trim()), |_, _, _| {}, window, cx),
            // RepoModel.saveIdentity, then what was waiting.
            SheetKind::Identity => {
                let scope = if check { "--global" } else { "--local" };
                let (name, email) = (v0.trim().to_string(), v1.trim().to_string());
                self.run_sheet(
                    "Set name",
                    move |root| {
                        git_cowork_core::log::run(root, &["config", scope, "user.name", &name], None)?;
                        git_cowork_core::log::run(root, &["config", scope, "user.email", &email], None).map(|_| ())
                    },
                    |this, window, cx| {
                        if let Some(next) = this.after_identity.take() {
                            next(this, window, cx);
                        }
                    },
                    window,
                    cx,
                )
            }
            SheetKind::PushTarget { branch, force, .. } => {
                let remote = s.pick.clone();
                let label = if force { "Force push" } else { tr("Push") };
                self.run_sheet(label, move |root| remote::push_to_with(root, &branch, &remote, &v0, force), |_, _, _| {}, window, cx)
            }
            SheetKind::Publish { .. } => publish::submit(self, window, cx),
            SheetKind::MergePull { .. } | SheetKind::PullMerged { .. } => merge::submit(self, window, cx),
            SheetKind::DeleteBranch { name } => delete_branch::submit(self, name, window, cx),
            SheetKind::AddRemote { then_push } => {
                let url = v1.trim().to_string();
                let name = v0.clone();
                self.run_sheet(
                    if then_push.is_some() { "Add and push" } else { tr("Add remote") },
                    move |root| {
                        refs::add_remote(root, &v0, &url)?;
                        match &then_push {
                            Some(b) => remote::push_to(root, b, &v0, b),
                            None => Ok(()),
                        }
                    },
                    move |this, window, cx| {
                        // Nothing was pushed, so nothing of the remote is here yet: get its branches.
                        this.run_git(tr("Fetch"), Refresh::All, move |root| refs::fetch_remote(root, &name), |_, _, _, _| {}, window, cx);
                    },
                    window,
                    cx,
                )
            }
            SheetKind::AddSubmodule => {
                let url = v0.trim().to_string();
                let folder = v1.trim().trim_end_matches('/').to_string();
                let branch = s.value(2, cx).trim().to_string();
                self.run_sheet(
                    tr("Add submodule"),
                    move |root| git_cowork_core::submodule::add(root, &url, &folder, Some(branch.as_str()).filter(|b| !b.is_empty()), &[]),
                    |this, _, cx| this.count_submodule_news(false, cx),
                    window,
                    cx,
                )
            }
            SheetKind::EditRemote { old, old_url } => {
                let (name, url) = (v0.clone(), v1.trim().to_string());
                self.run_sheet(
                    "Edit remote",
                    move |root| {
                        if name != old {
                            git_cowork_core::log::run(root, &["remote", "rename", "--", &old, &name], None)?;
                            // Tasks keep syncing with the same remote under its new name.
                            let key = git_cowork_core::cowork::remote::CONFIG_KEY;
                            if git_cowork_core::run::text(root, &["config", "--get", key]).trim() == old {
                                let args = git_cowork_core::cowork::remote::remember_args(&name);
                                let a: Vec<&str> = args.iter().map(String::as_str).collect();
                                git_cowork_core::log::run(root, &a, None)?;
                            }
                        }
                        if url != old_url {
                            git_cowork_core::log::run(root, &["remote", "set-url", "--", &name, &url], None)?;
                        }
                        Ok(())
                    },
                    |this, _, cx| this.reload_cowork(false, cx),
                    window,
                    cx,
                )
            }
            SheetKind::AddWorktree { .. } => {
                let path = s.value(2, cx);
                let (new_branch, base) = if s.mode == 0 { (Some(v0.clone()), v1.trim().to_string()) } else { (None, s.pick.clone()) };
                // A new branch from a remote branch of the same name tracks it.
                let track = new_branch.as_ref().is_some_and(|nb| {
                    self.repo.remotes.contains(&base) && names::split_remote(&base, &self.repo.remote_names).map(|(_, b)| b) == Some(nb.as_str())
                });
                let open = check;
                let p2 = path.clone();
                self.run_sheet(
                    tr("Add worktree"),
                    move |root| refs::add_worktree(root, &p2, new_branch.as_deref(), &base, track),
                    move |this, _, cx| {
                        if open {
                            this.open_in_tab(PathBuf::from(&path), cx);
                        }
                    },
                    window,
                    cx,
                )
            }
        }
    }

    /// Runs a sheet's git work; closes the sheet when it worked, else shows
    /// the failure inside it (the Mac's quiet perform + lastProblemText).
    fn run_sheet(
        &mut self,
        label: &'static str,
        job: impl FnOnce(&Path) -> Result<(), GitError> + Send + 'static,
        after: impl FnOnce(&mut HistoryView, &mut Window, &mut Context<HistoryView>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let Some(s) = self.sheet.as_mut() else { return };
        s.running = true;
        s.error = None;
        self.busy = true;
        self.busy_label = Some(label.to_string());
        let root = self.repo.path.clone();
        cx.notify();
        self.action_task = Some(cx.spawn_in(window, async move |this, cx| {
            // RepoModel.waitForAutoFetch: up to 15 s, then go ahead anyway.
            for _ in 0..150 {
                if !this.update(cx, |this, _| this.auto_fetch.running).unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
            }
            let r = cx.background_executor().spawn(async move { job(&root) }).await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                this.busy_label = None;
                match r {
                    Ok(()) => {
                        if let Some(s) = this.sheet.as_mut() {
                            s.running = false;
                        }
                        this.close_sheet(window, cx);
                        after(this, window, cx);
                    }
                    Err(e) => {
                        let (title, message, _, _) = this.describe(label, &e);
                        if let Some(s) = this.sheet.as_mut() {
                            s.running = false;
                            s.error = Some(format!("{title}\n{message}"));
                        }
                    }
                }
                this.refresh(Refresh::All, cx);
            })
            .ok();
        }));
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.sheet.as_ref() else { return };
        let current = s.value(2, cx);
        let p = PathBuf::from(&current);
        let dir = p.parent().map(Path::to_path_buf).unwrap_or_else(|| self.main_worktree().parent().map(Path::to_path_buf).unwrap_or_default());
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
        let rx = cx.prompt_for_new_path(&dir, name.as_deref());
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            this.update_in(cx, |this, window, cx| {
                let Some(s) = this.sheet.as_mut() else { return };
                s.path_edited = true;
                let input = s.inputs[2].clone();
                input.update(cx, |st, cx| st.set_value(path.to_string_lossy().into_owned(), window, cx));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Request Review for `branch` (Reviews header, branch menus).
    pub(super) fn request_review_sheet(&mut self, branch: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_sheet(SheetKind::RequestReview { branch }, window, cx);
    }

    /// RepoModel.baseBranchName (BaseBranch.resolve): the default remote's
    /// HEAD branch, else main/master, else "main".
    pub(super) fn base_branch_name(&self) -> String {
        let remote = self.default_remote();
        let head = remote.as_ref().and_then(|r| {
            let out = git_cowork_core::run::text(&self.repo.path, &["symbolic-ref", "--quiet", &format!("refs/remotes/{r}/HEAD")]);
            out.trim().strip_prefix(&format!("refs/remotes/{r}/")).map(str::to_string)
        });
        if let (Some(r), Some(d)) = (&remote, &head)
            && self.repo.remotes.contains(&format!("{r}/{d}"))
        {
            return d.clone();
        }
        let name = head.or_else(|| ["main", "master"].into_iter().find(|n| self.repo.locals.iter().any(|l| l == n)).map(str::to_string));
        name.filter(|n| self.repo.locals.contains(n)).unwrap_or_else(|| "main".into())
    }

    /// RepoHosting.baseOptions: local branches plus the base, without `branch`.
    fn base_options(&self, branch: &str, keeping: &str) -> Vec<String> {
        let mut names = self.repo.locals.clone();
        for extra in [self.base_branch_name(), keeping.to_string()] {
            if !extra.is_empty() && !names.contains(&extra) {
                names.push(extra);
            }
        }
        names.retain(|n| n != branch);
        names.sort_by(|a, b| git_cowork_core::git::natural_cmp(a, b));
        names
    }

    /// RepoHosting.pushProblem: why others can't fetch the branch yet.
    fn push_problem(&self, branch: &str) -> Option<String> {
        let local = self.repo.branches.get(branch);
        let on_remote = local.is_some_and(|b| b.upstream.is_some()) || self.repo.remote_names.iter().any(|r| self.repo.remotes.contains(&format!("{r}/{branch}")));
        if !on_remote {
            return Some(trf("%@ isn't on the remote yet. Push it so others can fetch it.", &[&branch]));
        }
        match local.map(|b| b.ahead).unwrap_or(0) {
            0 => None,
            1 => Some(trf("1 commit on %@ not pushed yet.", &[&branch])),
            n => Some(trf("%lld commits on %@ not pushed yet.", &[&n, &branch])),
        }
    }

    /// New Task (N on the board, + of a column, Ctrl+Shift+T).
    pub(super) fn new_task_sheet(&mut self, status: TaskStatus, window: &mut Window, cx: &mut Context<Self>) {
        self.open_sheet(SheetKind::NewTask { status }, window, cx);
    }

    pub(super) fn sheet_overlay(&self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.sheet.as_ref()?;
        let (ok, note) = self.sheet_state(cx);
        let small = |t: String| text(t, 11., p.secondary).line_height(px(14.));
        let error_text = |t: String| text(t, 11., p.deleted).line_height(px(14.));
        let mut body = div().flex().flex_col().gap(px(12.));
        let (title, confirm): (String, &str) = match &s.kind {
            SheetKind::NewBranch { label, .. } => {
                body = body
                    .child(field(&s.inputs[0], p))
                    .children(note.clone().map(error_text))
                    .child(small(trf("Starts from %@", &[&label])))
                    .child(checkbox("sheet-check", tr("Check out after creating"), s.check, p, cx));
                (tr("New Branch").into(), tr("Create Branch"))
            }
            SheetKind::NewTag { sha } => {
                body = body
                    .child(field(&s.inputs[0], p))
                    .children(note.clone().map(error_text))
                    .child(field(&s.inputs[1], p))
                    .child(small(trf("On commit %@", &[&&sha[..7.min(sha.len())]])));
                (tr("New Tag").into(), tr("Create Tag"))
            }
            SheetKind::RenameBranch(old) => {
                body = body.child(field(&s.inputs[0], p)).children(note.clone().map(error_text));
                (trf("Rename %@", &[&old]), tr("Rename"))
            }
            SheetKind::StartTask { id, .. } => {
                use super::task_start::Place;
                if let Some(b) = self.cowork.task(id).and_then(git_cowork_core::task_start::branch_name) {
                    body = body.child(text(trf("Branch %@ in:", &[&b]), 13., p.secondary));
                }
                let mut rows = div().flex().flex_col().gap(px(6.));
                for (ix, t) in s.start.iter().enumerate() {
                    let on = s.reviewers.contains(&t.id);
                    let available = t.available();
                    let note = match t.place {
                        Place::Here => tr("this tab, checked out here"),
                        Place::Loaded(_) => tr("open in another tab, checked out there"),
                        Place::Folder(_) if s.check => tr("on this computer"),
                        Place::Folder(_) => tr("on this computer, branch only (no checkout)"),
                        Place::Missing => tr("not on this computer"),
                    };
                    let rid = t.id.clone();
                    rows = rows.child(
                        div()
                            .id(("start-target", ix))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .when(!available, |d| d.opacity(0.45))
                            .when(available, |d| d.cursor_pointer())
                            .tooltip(super::help::help_in_sheet(t.id.clone(), p.dark))
                            .child(check_box(on, p))
                            .child(text(t.name(), 13., p.text).whitespace_nowrap())
                            .child(text(note, 11., p.secondary).whitespace_nowrap())
                            .when(available, |d| {
                                d.on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(s) = this.sheet.as_mut().filter(|s| !s.running) {
                                        if let Some(i) = s.reviewers.iter().position(|e| *e == rid) {
                                            s.reviewers.remove(i);
                                        } else {
                                            s.reviewers.push(rid.clone());
                                        }
                                    }
                                    cx.notify();
                                }))
                            }),
                    );
                }
                body = body.child(rows).child(checkbox("sheet-check", tr("Each in its own worktree"), s.check, p, cx));
                (trf("Start %@", &[&id]), tr("Start"))
            }
            SheetKind::Identity => {
                body = body
                    .child(small(tr("Git signs every commit with a name and email. Use the email of your GitHub or GitLab account so commits link to you there.").into()))
                    .child(field(&s.inputs[0], p))
                    .child(field(&s.inputs[1], p))
                    .child(checkbox("sheet-check", tr("Use for all repositories"), s.check, p, cx));
                (tr("Who Are You?").into(), tr("Save and Commit"))
            }
            SheetKind::Stash => {
                body = body.child(field(&s.inputs[0], p)).child(small(tr("Stashes all changes, including new files, and leaves a clean working copy.").into()));
                (tr("Stash Changes").into(), tr("Stash"))
            }
            SheetKind::PushTarget { branch, force, other } => {
                let remote = s.pick.clone();
                let exists = self.repo.remotes.contains(&format!("{remote}/{}", s.value(0, cx)));
                let focused = s.inputs[0].focus_handle(cx).is_focused(window);
                let intro = if *other {
                    trf("Pick a branch on the remote or type a new name. %@ follows it from now on.", &[&branch])
                } else {
                    trf("%@ isn't on a remote yet. Where should it push to and pull from?", &[&branch])
                };
                let suggestions = focused.then(|| self.push_suggestions(&remote, s, branch, window, p, cx)).flatten();
                body = body
                    .child(small(intro))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(popup("sheet-remote", remote.clone(), p).on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                let items = this
                                    .repo
                                    .remote_names
                                    .clone()
                                    .into_iter()
                                    .map(|r| {
                                        let chosen = this.sheet.as_ref().is_some_and(|s| s.pick == r);
                                        MenuItem::new(r.clone(), move |this, _, cx| {
                                            if let Some(s) = this.sheet.as_mut() {
                                                s.pick = r;
                                            }
                                            cx.notify();
                                        })
                                        .checked(chosen)
                                    })
                                    .collect();
                                this.open_menu(ev.position(), items, cx);
                            })))
                            .child(text("/", 13., p.secondary))
                            .child(div().flex_1().child(field(&s.inputs[0], p))),
                    )
                    .children(suggestions)
                    .when(exists, |d| {
                        d.child(small(trf("%@/%@ already exists; the push adds your commits to it if it can.", &[&remote, &s.value(0, cx)])))
                    });
                (trf("Push %@", &[&branch]), if *force { tr("Force Push") } else { tr("Push") })
            }
            SheetKind::AddRemote { then_push } => {
                let first = self.repo.remote_names.is_empty();
                body = body
                    .child(small(if first {
                        tr("This repository has no remote yet. Create an empty repository on GitHub, GitLab or your server, then paste its URL.").into()
                    } else {
                        tr("Another place to fetch from and push to, for example your fork or the repository you forked from. Its branches show under Remote once it's fetched.").into()
                    }))
                    .child(field(&s.inputs[0], p))
                    .children(note.clone().map(error_text))
                    .child(field(&s.inputs[1], p));
                // Publish Repository (this app's own): make one from here.
                if first && !crate::accounts::all().is_empty() {
                    let branch = then_push.clone().or_else(|| self.branch_to_publish());
                    body = body.child(
                        div()
                            .id("add-remote-publish")
                            .cursor_pointer()
                            .child(text(tr("Or make a new one on GitHub, GitLab or Gitea with a signed-in account…"), 11., p.accent).line_height(px(14.)))
                            .on_click(cx.listener(move |this, _, window, cx| this.open_sheet(SheetKind::Publish { branch: branch.clone() }, window, cx))),
                    );
                }
                (tr("Add Remote").into(), if then_push.is_some() { tr("Add and Push") } else { tr("Add") })
            }
            SheetKind::Publish { branch } => {
                body = publish::body(self, s, body, note.clone(), p, cx);
                (tr("Publish Repository").into(), if branch.is_some() { tr("Publish and Push") } else { tr("Publish") })
            }
            SheetKind::AddSubmodule => {
                let label = |t: &'static str| div().w(px(56.)).flex().justify_end().child(text(t, 13., p.text));
                let row = |l: &'static str, el: AnyElement| div().flex().items_center().gap(px(8.)).child(label(l)).child(div().flex_1().min_w_0().child(el));
                body = body
                    .child(small(tr("Another repository inside this one, fixed at one of its commits. It is cloned into the folder and staged with .gitmodules: commit both to share it.").into()))
                    .child(row(tr("URL"), field(&s.inputs[0], p).into_any_element()))
                    .child(row(tr("Folder"), field(&s.inputs[1], p).into_any_element()))
                    .child(row(tr("Branch"), field(&s.inputs[2], p).into_any_element()))
                    .children(note.clone().map(error_text))
                    .child(small(tr("The branch is what Update to Newest follows; leave it empty for the default branch.").into()));
                (tr("Add Submodule").into(), tr("Add"))
            }
            SheetKind::EditRemote { old, .. } => {
                // Both fields come filled in, so they get labels (like Add Worktree).
                let label = |t: &'static str| div().w(px(40.)).flex().justify_end().child(text(t, 13., p.text));
                let row = |l: &'static str, el: AnyElement| div().flex().items_center().gap(px(8.)).child(label(l)).child(div().flex_1().min_w_0().child(el));
                let v0 = s.value(0, cx);
                let hint = (v0 != *old && names::is_valid(&v0) && note.is_none())
                    .then(|| small(trf("Its branches are then called %@/…, and local branches keep following them.", &[&v0])));
                body = body
                    .child(row(tr("Name"), field(&s.inputs[0], p).into_any_element()))
                    .child(row(tr("URL"), field(&s.inputs[1], p).into_any_element()))
                    .children(note.clone().map(error_text))
                    .children(hint);
                (trf("Edit Remote %@", &[&old]), tr("Save"))
            }
            SheetKind::NewTask { .. } => {
                let label = |t: &'static str| div().w(px(70.)).flex().justify_end().child(text(t, 13., p.text));
                let row = |l: &'static str, el: AnyElement| div().flex().items_center().gap(px(8.)).child(label(l)).child(div().flex_1().min_w_0().child(el));
                let (ic, c) = super::cowork_parts::status_style(s.status);
                let who = if s.assignee.is_empty() {
                    tr("Unassigned").to_string()
                } else {
                    self.cowork.person(Some(&s.assignee)).map(|m| super::cowork::display_name(&m)).unwrap_or_else(|| s.assignee.clone())
                };
                let area_focused = s.area.as_ref().is_some_and(|a| a.focus_handle(cx).is_focused(window));
                body = body
                    .child(field(&s.inputs[0], p))
                    .children(s.area.as_ref().map(|a| {
                        super::task_panel::editor_box(area_focused, p).h(px(90.)).px(px(7.)).py(px(4.)).text_size(px(13.)).child(Textarea::new(a))
                    }))
                    .children(s.area.as_ref().filter(|_| area_focused).and_then(|a| self.mention_suggestions(a, p, cx)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(row(
                                tr("Status"),
                                div().flex().child(popup_with_icon("sheet-status", tr(s.status.title()).to_string(), Some((ic, c)), p)
                                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                        let cur = this.sheet.as_ref().map(|s| s.status);
                                        let items = TaskStatus::ALL
                                            .into_iter()
                                            .map(|st| {
                                                MenuItem::new(st.title(), move |this, _, cx| {
                                                    if let Some(s) = this.sheet.as_mut() {
                                                        s.status = st;
                                                    }
                                                    cx.notify();
                                                })
                                                .checked(cur == Some(st))
                                            })
                                            .collect();
                                        this.open_menu(ev.position(), items, cx);
                                    }))
                                    ).into_any_element(),
                            ))
                            .child(row(
                                tr("Assignee"),
                                div().flex().child(popup("sheet-assignee", who, p)
                                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                        let cur = this.sheet.as_ref().map(|s| s.assignee.to_lowercase()).unwrap_or_default();
                                        let pick = |email: String, title: String| {
                                            let on = cur == email.to_lowercase();
                                            MenuItem::new(title, move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
                                                if let Some(s) = this.sheet.as_mut() {
                                                    s.assignee = email;
                                                }
                                                cx.notify();
                                            })
                                            .checked(on)
                                        };
                                        let mut first = vec![pick(String::new(), tr("Unassigned").into())];
                                        let me = this.cowork.me.clone();
                                        if !me.email.is_empty() {
                                            first.push(pick(me.email.clone(), trf("Me (%@)", &[&super::cowork::display_name(&me)])));
                                        }
                                        let others = this.cowork.others().into_iter().map(|o| pick(o.email.clone(), super::cowork::display_name(&o))).collect();
                                        let items = super::menu::sections(vec![first, others]);
                                        this.open_menu(ev.position(), items, cx);
                                    }))
                                    ).into_any_element(),
                            ))
                            .child(row(tr("Labels"), field(&s.inputs[1], p).into_any_element())),
                    );
                (tr("New Task").into(), tr("Create Task"))
            }
            SheetKind::Team => {
                let n = s.inputs.len() / 3;
                let head = |t: &'static str| text(t, 11., p.secondary);
                let mut rows = div().flex().flex_col().gap(px(4.)).p(px(8.));
                for r in 0..n {
                    rows = rows.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().w(px(80.)).flex_none().child(field(&s.inputs[3 * r], p)))
                            .child(div().w(px(120.)).flex_none().child(field(&s.inputs[3 * r + 1], p)))
                            .child(div().flex_1().min_w_0().child(field(&s.inputs[3 * r + 2], p)))
                            .child(
                                div()
                                    .id(("team-remove", r))
                                    .w(px(16.))
                                    .flex_none()
                                    .cursor_pointer()
                                    .child(icon("circle-minus", 14., p.secondary))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(s) = this.sheet.as_mut() {
                                            if 3 * r + 3 <= s.inputs.len() {
                                                s.inputs.drain(3 * r..3 * r + 3);
                                                s._subs.drain(3 * r..3 * r + 3);
                                            }
                                        }
                                        cx.notify();
                                    })),
                            ),
                    );
                }
                let table = div()
                    .flex()
                    .flex_col()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(p.separator)
                    .bg(if p.dark { theme::white(1., 0.03) } else { theme::white(1., 1.) })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(crate::theme::metrics::ROW))
                            .px(px(8.))
                            .border_b_1()
                            .border_color(p.separator)
                            .child(div().w(px(80.)).flex_none().child(head(tr("Handle"))))
                            .child(div().w(px(120.)).flex_none().child(head(tr("Name"))))
                            .child(div().flex_1().child(head(tr("Email"))))
                            .child(div().w(px(16.))),
                    )
                    .child(div().id("team-scroll").h(px(180.)).overflow_y_scroll().child(rows));
                body = body
                    .child(small(tr("Saved in the repository for everyone. Handles are used for @mentions; emails match commits and git config user.email.").into()))
                    .child(table)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                push_button("team-add", "", false, true, p)
                                    .gap(px(6.))
                                    .child(icon("plus", 13., p.text))
                                    .child(text(tr("Add Member"), 13., p.text))
                                    .on_click(cx.listener(|this, _, window, cx| this.add_team_row(window, cx))),
                            )
                            .child(div().flex_1())
                            .children(note.clone().map(|t| div().max_w(px(260.)).child(error_text(t)))),
                    );
                (tr("Team").into(), tr("Save Team"))
            }
            SheetKind::CreatePull { branch } => {
                let area_focused = s.area.as_ref().is_some_and(|a| a.focus_handle(cx).is_focused(window));
                let base = if s.pick.is_empty() { tr("Choose…").to_string() } else { s.pick.clone() };
                let b1 = branch.clone();
                body = body
                    .child(text(format!("{branch} → {}", s.pick), 13., p.secondary).font_family(theme::MONO).whitespace_nowrap().text_ellipsis())
                    .child(field(&s.inputs[0], p))
                    .children(s.area.as_ref().map(|a| super::task_panel::editor_box(area_focused, p).h(px(96.)).px(px(7.)).py(px(4.)).text_size(px(13.)).child(Textarea::new(a))))
                    .child(
                        div().flex().items_center().gap(px(8.)).child(text(tr("Base"), 13., p.text)).child(
                            div().flex_1().min_w_0().child(popup("sheet-base", base, p).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                let cur = this.sheet.as_ref().map(|s| s.pick.clone()).unwrap_or_default();
                                let items = this
                                    .base_options(&b1, &cur)
                                    .into_iter()
                                    .map(|b| {
                                        let on = b == cur;
                                        MenuItem::new(b.clone(), move |this, _, cx| {
                                            if let Some(s) = this.sheet.as_mut() {
                                                s.pick = b;
                                            }
                                            cx.notify();
                                        })
                                        .checked(on)
                                    })
                                    .collect();
                                this.open_menu(ev.position(), items, cx);
                            }))),
                        ),
                    )
                    .child(checkbox("sheet-draft", tr("Draft"), s.check, p, cx));
                let problem = self.push_problem(branch);
                if let Some(problem) = &problem {
                    let orange = p.modified;
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .p(px(10.))
                            .rounded(px(8.))
                            .bg(alpha(orange, 0.12))
                            .child(icon("triangle-alert", 14., orange))
                            .child(div().flex_1().min_w_0().child(text(problem.clone(), 11., p.text).line_height(px(14.)))),
                    );
                }
                let term = self.links(None).map(|l| l.pull_request_term()).unwrap_or("Pull Request");
                (trf("Create %@", &[&term]), if problem.is_none() { tr("Create") } else { tr("Push and Create") })
            }
            SheetKind::MergePull { number } => {
                let (title, content, confirm) = merge::merge_body(self, s, *number, p, cx);
                body = body.child(content);
                (title, confirm)
            }
            SheetKind::PullMerged { number } => {
                let (title, content, confirm) = merge::merged_body(self, s, *number, p, cx);
                body = body.child(content);
                (title, confirm)
            }
            SheetKind::DeleteBranch { name } => {
                let (title, content, confirm) = delete_branch::body(s, name, p, cx);
                body = body.child(content);
                (title, confirm)
            }
            SheetKind::CreateRelease { tag, sha } => {
                let area_focused = s.area.as_ref().is_some_and(|a| a.focus_handle(cx).is_focused(window));
                let short: String = sha.chars().take(7).collect();
                let label = |t: &'static str| div().w(px(36.)).flex().justify_end().child(text(t, 13., p.secondary));
                let row = |l: &'static str, el: AnyElement| div().flex().items_center().gap(px(8.)).child(label(l)).child(div().flex_1().min_w_0().child(el));
                let tag_el = match tag {
                    Some(t) => text(format!("{t} · {short}"), 13., p.text).font_family(theme::MONO).into_any_element(),
                    None => field(&s.inputs[0], p).into_any_element(),
                };
                let title_ix = if tag.is_some() { 0 } else { 1 };
                let mut form = div().flex().flex_col().gap(px(8.)).child(row(tr("Tag"), tag_el));
                if let Some(n) = note.clone() {
                    form = form.child(div().pl(px(44.)).child(error_text(n)));
                }
                form = form.child(row(tr("Title"), field(&s.inputs[title_ix], p).into_any_element()));
                let (name, _) = release_fields(s, tag, cx);
                let remote = self.default_remote().unwrap_or_else(|| "origin".into());
                let options = self.host.as_ref().and_then(|h| h.read(cx).account_kind()).is_none_or(git_cowork_core::host::release_has_draft_and_prerelease);
                body = body
                    .child(form)
                    .children(s.area.as_ref().map(|a| super::task_panel::editor_box(area_focused, p).h(px(140.)).px(px(7.)).py(px(4.)).text_size(px(13.)).child(Textarea::new(a))))
                    .when(options, |b| {
                        b.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(16.))
                                .child(checkbox("sheet-draft", tr("Draft"), s.check, p, cx))
                                .child(checkbox_with("sheet-prerelease", tr("Pre-release"), s.check2, p, cx, |s| s.check2 = !s.check2)),
                        )
                    })
                    .child(text(
                        if tag.is_none() { trf("Creates the tag %@ at %@ and pushes it to %@ first.", &[&name, &short, &remote]) } else { trf("Pushes %@ to %@ first, if it isn't there yet.", &[&name, &remote]) },
                        11.,
                        p.secondary,
                    ));
                let host = self.links(None).map(|l| l.host.clone()).unwrap_or_default();
                (trf("Create Release on %@", &[&host]), if tag.is_none() { tr("Create Tag and Release") } else { tr("Create Release") })
            }
            SheetKind::RequestReview { branch } => {
                let label = |t: &'static str| div().w(px(70.)).flex().justify_end().child(text(t, 13., p.text));
                let row = |l: &'static str, el: AnyElement| div().flex().items_center().gap(px(8.)).child(label(l)).child(div().flex_1().min_w_0().child(el));
                let top_row = |l: &'static str, el: AnyElement| {
                    div().flex().items_start().gap(px(8.)).child(label(l).pt(px(4.))).child(div().flex_1().min_w_0().child(el))
                };
                let candidates = self.cowork.others();
                let mut list = div().flex().flex_col();
                if candidates.is_empty() {
                    list = list.child(small(tr("No teammates known yet. Add them under Team, or they appear once they commit.").into()));
                } else {
                    let mut rows = div().flex().flex_col().px(px(8.)).py(px(2.));
                    for m in &candidates {
                        let on = s.reviewers.contains(&m.email);
                        let email = m.email.clone();
                        rows = rows.child(
                            div()
                                .id(SharedString::from(format!("rr-{}", m.email)))
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .h(px(26.))
                                .cursor_pointer()
                                .child(check_box(on, p))
                                .child(super::cowork_parts::avatar(Some(m), 16., p))
                                .child(text(super::cowork::display_name(m), 13., p.text).whitespace_nowrap())
                                .child(div().min_w_0().overflow_hidden().child(text(m.email.clone(), 13., p.secondary).whitespace_nowrap().text_ellipsis()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(s) = this.sheet.as_mut() {
                                        if let Some(i) = s.reviewers.iter().position(|e| *e == email) {
                                            s.reviewers.remove(i);
                                        } else {
                                            s.reviewers.push(email.clone());
                                        }
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                    let h = candidates.len().min(5) as f32 * 26. + 6.;
                    list = list.child(super::task_panel::editor_box(false, p).h(px(h)).child(div().id("rr-scroll").size_full().overflow_y_scroll().child(rows)));
                }
                let area_focused = s.area.as_ref().is_some_and(|a| a.focus_handle(cx).is_focused(window));
                let base = if s.pick.is_empty() { tr("Choose…").to_string() } else { s.pick.clone() };
                let task_title = if s.task.is_empty() {
                    tr("None").to_string()
                } else {
                    self.cowork.task(&s.task).map(|t| format!("{}  {}", t.id, t.title)).unwrap_or_else(|| s.task.clone())
                };
                let b1 = branch.clone();
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(row(
                            tr("Branch"),
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(icon("git-branch", 11., p.secondary))
                                .child(text(branch.clone(), 13., p.text).font_family(theme::MONO).whitespace_nowrap())
                                .into_any_element(),
                        ))
                        .child(row(
                            tr("Into"),
                            div()
                                .flex()
                                .child(popup("sheet-base", base, p).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                    let cur = this.sheet.as_ref().map(|s| s.pick.clone()).unwrap_or_default();
                                    let items = this
                                        .base_options(&b1, &cur)
                                        .into_iter()
                                        .map(|b| {
                                            let on = b == cur;
                                            MenuItem::new(b.clone(), move |this, _, cx| {
                                                if let Some(s) = this.sheet.as_mut() {
                                                    s.pick = b;
                                                }
                                                cx.notify();
                                            })
                                            .checked(on)
                                        })
                                        .collect();
                                    this.open_menu(ev.position(), items, cx);
                                })))
                                .into_any_element(),
                        ))
                        .child(row(tr("Title"), field(&s.inputs[0], p).into_any_element()))
                        .child(top_row(tr("Reviewers"), list.into_any_element()))
                        .child(top_row(
                            tr("Note"),
                            s.area
                                .as_ref()
                                .map(|a| super::task_panel::editor_box(area_focused, p).h(px(60.)).px(px(7.)).py(px(4.)).text_size(px(13.)).child(Textarea::new(a)).into_any_element())
                                .unwrap_or_else(|| div().into_any_element()),
                        ))
                        .child(row(
                            tr("Task"),
                            popup("sheet-task", task_title, p)
                                .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                    let cur = this.sheet.as_ref().map(|s| s.task.clone()).unwrap_or_default();
                                    let mut tasks: Vec<_> =
                                        this.cowork.snapshot.tasks.iter().filter(|t| t.status != TaskStatus::Done || t.id == cur).cloned().collect();
                                    tasks.sort_by(|a, b| b.updated.0.total_cmp(&a.updated.0));
                                    let pick = |id: String, title: String| {
                                        let on = id == cur;
                                        MenuItem::new(title, move |this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
                                            if let Some(s) = this.sheet.as_mut() {
                                                s.task = id;
                                            }
                                            cx.notify();
                                        })
                                        .checked(on)
                                    };
                                    let mut items = vec![pick(String::new(), tr("None").into())];
                                    items.extend(tasks.into_iter().map(|t| pick(t.id.clone(), format!("{}  {}", t.id, t.title))));
                                    this.open_menu(ev.position(), items, cx);
                                }))
                                .into_any_element(),
                        )),
                );
                if let Some(problem) = self.push_problem(&branch) {
                    let orange = p.modified;
                    let can_push = !self.repo.remote_names.is_empty() && !self.busy;
                    let b2 = branch.clone();
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .p(px(10.))
                            .rounded(px(8.))
                            .bg(alpha(orange, 0.12))
                            .child(icon("triangle-alert", 14., orange))
                            .child(div().flex_1().min_w_0().child(text(problem, 11., p.text).line_height(px(14.))))
                            .when(self.busy, |d| d.child(icon("loader-circle", 12., p.secondary)))
                            .child(
                                div()
                                    .id("sheet-push-branch")
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .h(px(22.))
                                    .px(px(10.))
                                    .rounded(px(6.))
                                    .bg(alpha(orange, 0.18))
                                    .when(!can_push, |d| d.opacity(0.5))
                                    .when(can_push, |d| d.cursor_pointer())
                                    .child(text(tr("Push Branch"), 11., p.readable_tint(orange)).font_weight(FontWeight::SEMIBOLD))
                                    .when(can_push, |d| {
                                        d.on_click(cx.listener(move |this, _, window, cx| {
                                            let up = this.repo.branches.get(&b2).and_then(|b| b.upstream.clone());
                                            let fallback = this.default_remote();
                                            if let Some(args) = branch::push_arguments(&b2, up.as_deref(), &this.repo.remote_names, fallback.as_deref()) {
                                                this.simple(tr("Push"), move |root| branch::push_args(root, &args), window, cx);
                                            }
                                        }))
                                    }),
                            ),
                    );
                }
                // "Also open a Pull Request page on github.com" (off at first).
                if let Some(l) = self.links(None) {
                    body = body.child(checkbox("sheet-open-pr", trf("Also open a %@ page on %@", &[&l.pull_request_term(), &l.host]), s.check, p, cx));
                }
                (tr("Request Review").into(), tr("Request Review"))
            }
            SheetKind::AddWorktree { .. } => {
                let mode = s.mode;
                let label = |t: &'static str| div().w(px(70.)).flex().justify_end().child(text(t, 13., p.text));
                let row = |l: &'static str, el: AnyElement| div().flex().items_center().gap(px(8.)).child(label(l)).child(div().flex_1().min_w_0().child(el));
                let existing = s.pick.clone();
                let mut form = div().flex().flex_col().gap(px(8.));
                if mode == 0 {
                    form = form.child(row(tr("Branch"), field(&s.inputs[0], p).into_any_element())).child(row(tr("Based on"), field(&s.inputs[1], p).into_any_element()));
                } else {
                    form = form.child(row(
                        tr("Branch"),
                        popup("sheet-existing", if existing.is_empty() { tr("No free branch").into() } else { existing }, p)
                            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                let items = this
                                    .free_branches()
                                    .into_iter()
                                    .map(|b| {
                                        let chosen = this.sheet.as_ref().is_some_and(|s| s.pick == b);
                                        MenuItem::new(b.clone(), move |this, window, cx| {
                                            if let Some(s) = this.sheet.as_mut() {
                                                s.pick = b;
                                            }
                                            this.update_worktree_path(window, cx);
                                            cx.notify();
                                        })
                                        .checked(chosen)
                                    })
                                    .collect();
                                this.open_menu(ev.position(), items, cx);
                            }))
                            .into_any_element(),
                    ));
                }
                form = form.child(row(
                    tr("Folder"),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().child(field(&s.inputs[2], p)))
                        .child(push_button("sheet-choose", tr("Choose…"), false, true, p).on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx))))
                        .into_any_element(),
                ));
                body = body
                    .child(segmented_wide(&[tr("New branch"), tr("Existing branch")], mode, p, cx))
                    .child(form)
                    .children(note.clone().map(error_text))
                    .child(checkbox("sheet-check", tr("Open in a new tab"), s.check, p, cx));
                (tr("Add Worktree").into(), tr("Create Worktree"))
            }
        };
        // Merged and nothing left to delete: just the one button.
        let merged = matches!(s.kind, SheetKind::PullMerged { .. });
        let only_done = merged && confirm == "OK";
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(s.running, |d| {
                let busy = match s.kind {
                    SheetKind::CreatePull { .. } | SheetKind::CreateRelease { .. } => tr("Creating…"),
                    SheetKind::Publish { .. } => tr("Publishing…"),
                    SheetKind::StartTask { .. } => tr("Starting…"),
                    SheetKind::MergePull { .. } => tr("Merging…"),
                    _ => tr("Working…"),
                };
                d.child(icon("loader-circle", 12., p.secondary)).child(text(busy, 11., p.secondary))
            })
            .child(div().flex_1())
            .when(!only_done, |d| {
                let title = if merged { tr("Keep All") } else { tr("Cancel") };
                d.child(push_button("sheet-cancel", title, false, !s.running, p).when(!s.running, |d| {
                    d.on_click(cx.listener(|this, _, window, cx| {
                        this.close_sheet(window, cx);
                    }))
                }))
            })
            .child(push_button("sheet-confirm", confirm, true, ok, p).when(ok, |d| d.on_click(cx.listener(|this, _, window, cx| this.submit_sheet(window, cx)))));
        let card = div()
            .id("sheet-card")
            .w(px(if matches!(s.kind, SheetKind::CreatePull { .. } | SheetKind::CreateRelease { .. } | SheetKind::Publish { .. }) { 520. } else { 440. }))
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .rounded(px(12.))
            .bg(p.content)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(text(title, 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(body)
            .children(s.error.clone().map(|e| text(e, 11., p.deleted).line_height(px(14.))))
            .child(buttons);
        Some(
            div()
                .id("sheet-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                // macOS 26 and later center a sheet in its window (measured
                // on git-cowork), no longer hanging from the toolbar.
                .items_center()
                .bg(alpha(theme::rgb(0., 0., 0.), 0.15))
                .child(card)
                .into_any_element(),
        )
    }
}

/// What the Create Release sheet sends.
pub(super) struct ReleaseInput {
    tag: String,
    sha: String,
    title: String,
    notes: String,
    draft: bool,
    prerelease: bool,
}

impl HistoryView {
    /// RepoModel.releaseNotes: the commits since the tag before `target`,
    /// into the notes box unless something was typed there already. Empty
    /// when there's no earlier tag (that would be the whole history).
    fn fill_release_notes(&mut self, target: String, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.repo.path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let notes = cx
                .background_executor()
                .spawn(async move {
                    let previous = git_cowork_core::run::text(&root, &["describe", "--tags", "--abbrev=0", "--end-of-options", &format!("{target}^")]);
                    let previous = previous.trim();
                    if previous.is_empty() {
                        return String::new();
                    }
                    let log = git_cowork_core::run::text(&root, &["log", "--no-merges", "--reverse", "--format=%s", "--end-of-options", &format!("refs/tags/{previous}..{target}")]);
                    git_cowork_core::host::ReleaseDraft::notes(&log.lines().collect::<Vec<_>>())
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                let Some(area) = this.sheet.as_ref().filter(|s| matches!(s.kind, SheetKind::CreateRelease { .. })).and_then(|s| s.area.clone()) else { return };
                if area.read(cx).value().is_empty() && !notes.is_empty() {
                    area.update(cx, |a, cx| a.set_value(notes, window, cx));
                }
            })
            .ok();
        })
        .detach();
    }

    /// RepoModel.createRelease: makes the tag if it's new, pushes it to the
    /// default remote, then creates the release and opens its page. A tag
    /// made here stays when a later step fails.
    fn create_release(&mut self, d: ReleaseInput, window: &mut Window, cx: &mut Context<Self>) {
        if self.repo.tags.contains(&d.tag) {
            return self.push_release_tag(d, window, cx);
        }
        let (tag, sha) = (d.tag.clone(), d.sha.clone());
        self.run_git_result(
            "Create tag",
            Refresh::All,
            move |root| refs::create_tag(root, &tag, &sha, ""),
            move |this, done, window, cx| match done {
                Ok(()) => {
                    if let Some(s) = this.sheet.as_mut() {
                        s.made_tag = Some(d.tag.clone());
                    }
                    this.push_release_tag(d, window, cx)
                }
                Err(e) => this.release_failed(git_problem(&e, &trf("Couldn't create the tag %@.", &[&d.tag])), cx),
            },
            window,
            cx,
        );
    }

    fn push_release_tag(&mut self, d: ReleaseInput, window: &mut Window, cx: &mut Context<Self>) {
        let Some(remote) = self.default_remote() else {
            return self.release_failed(tr("No remote. Add a remote to push the tag to.").into(), cx);
        };
        let tag = d.tag.clone();
        self.run_git_result(
            "Push tag",
            Refresh::All,
            move |root| git_cowork_core::log::run(root, &["push", &remote, &format!("refs/tags/{tag}")], None).map(|_| ()),
            move |this, done, window, cx| match done {
                Ok(()) => this.post_release(d, window, cx),
                Err(e) => this.release_failed(git_problem(&e, &trf("Couldn't push %@.", &[&d.tag])), cx),
            },
            window,
            cx,
        );
    }

    fn post_release(&mut self, d: ReleaseInput, window: &mut Window, cx: &mut Context<Self>) {
        let Some(status) = self.host.clone() else { return self.release_failed(tr("Not signed in to this repository's host.").into(), cx) };
        let job = super::host::HostStatus::create_release(&status, d.tag, d.title, d.notes, d.draft, d.prerelease, cx);
        cx.spawn_in(window, async move |this, cx| {
            let created = job.await;
            this.update_in(cx, |this, window, cx| match created {
                Ok(page) => {
                    if let Some(s) = this.sheet.as_mut() {
                        s.running = false;
                    }
                    this.close_sheet(window, cx);
                    if let Some(url) = page {
                        let _ = crate::external::open(&url);
                    }
                    cx.notify();
                }
                Err(e) => this.release_failed(e, cx),
            })
            .ok();
        })
        .detach();
    }

    fn release_failed(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(s) = self.sheet.as_mut() {
            s.running = false;
            s.error = Some(message);
        }
        cx.notify();
    }
}

/// What the Create Pull Request sheet sends.
pub(super) struct PullDraft {
    title: String,
    details: String,
    branch: String,
    base: String,
    draft: bool,
}

impl HistoryView {
    /// HostStatus.createPull, then the new pull request's head commit.
    fn create_pull(&mut self, d: PullDraft, window: &mut Window, cx: &mut Context<Self>) {
        let Some(status) = self.host.clone() else { return };
        let job = super::host::HostStatus::create_pull(&status, d.title, d.details, d.branch, d.base, d.draft, cx);
        cx.spawn_in(window, async move |this, cx| {
            let created = job.await;
            this.update_in(cx, |this, window, cx| {
                if let Some(s) = this.sheet.as_mut() {
                    s.running = false;
                }
                match created {
                    Ok(pull) => {
                        this.close_sheet(window, cx);
                        this.center = super::CenterMode::History;
                        this.show_in_history(pull.head_sha, cx);
                    }
                    Err(e) => {
                        if let Some(s) = this.sheet.as_mut() {
                            s.error = Some(e);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// The Team sheet's rows as (handle, name, email).
fn team_rows(s: &Sheet, cx: &App) -> Vec<(String, String, String)> {
    (0..s.inputs.len() / 3).map(|r| (s.value(3 * r, cx), s.value(3 * r + 1, cx), s.value(3 * r + 2, cx))).collect()
}

/// TeamSheet.handle(for:): the typed handle without "@", else the email's local part.
fn team_handle(handle: &str, email: &str) -> String {
    let h = handle.trim().trim_matches('@');
    if h.is_empty() { email.trim().split('@').next().unwrap_or("").to_string() } else { h.to_string() }
}

/// TeamSheet.problem: rows without an email are left out when saving.
fn team_problem(rows: &[(String, String, String)]) -> Option<String> {
    let filled: Vec<&(String, String, String)> = rows.iter().filter(|(_, _, e)| !e.trim().is_empty()).collect();
    let email_ok = |e: &str| {
        let parts: Vec<&str> = e.trim().split('@').collect();
        parts.len() == 2 && !parts[0].is_empty() && !parts[1].is_empty() && !e.trim().contains(' ')
    };
    if let Some((_, _, e)) = filled.iter().find(|(_, _, e)| !email_ok(e)) {
        return Some(trf("“%@” isn't an email address.", &[&e]));
    }
    let emails: Vec<String> = filled.iter().map(|(_, _, e)| e.trim().to_lowercase()).collect();
    if emails.iter().collect::<std::collections::HashSet<_>>().len() != emails.len() {
        return Some(tr("Each email can only be listed once.").into());
    }
    let handles: Vec<String> = filled.iter().map(|(h, _, e)| team_handle(h, e)).collect();
    if handles.iter().map(|h| h.to_lowercase()).collect::<std::collections::HashSet<_>>().len() != handles.len() {
        return Some(tr("Handles must be unique.").into());
    }
    if handles.iter().any(|h| h.chars().any(|c| !(c.is_alphanumeric() || c == '.' || c == '_' || c == '-'))) {
        return Some(tr("Handles may only use letters, digits, . _ and -.").into());
    }
    None
}

impl HistoryView {
    /// TeamSheet "Add Member": an empty row, its handle field focused.
    fn add_team_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.sheet.as_ref() else { return };
        if !matches!(s.kind, SheetKind::Team) {
            return;
        }
        let mut inputs = Vec::new();
        let mut subs = Vec::new();
        for ph in [tr("handle"), tr("Name"), tr("name@example.com")] {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
            subs.push(cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.submit_sheet(window, cx),
                _ => {}
            }));
            inputs.push(input);
        }
        inputs[0].update(cx, |st, cx| st.focus(window, cx));
        if let Some(s) = self.sheet.as_mut() {
            s.inputs.extend(inputs);
            s._subs.extend(subs);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui's own `test` attribute would shadow the standard one.
    use super::{team_handle, team_problem};
    use git_cowork_core::i18n::tr;

    fn row(h: &str, n: &str, e: &str) -> (String, String, String) {
        (h.into(), n.into(), e.into())
    }

    #[test]
    fn team_rules() {
        assert_eq!(team_problem(&[row("alex", "Alex", "alex@x.com"), row("", "", "")]), None);
        assert_eq!(team_problem(&[row("a", "", "nope")]).unwrap(), "“nope” isn't an email address.");
        assert_eq!(team_problem(&[row("a", "", "a@x"), row("b", "", "A@x")]).unwrap(), tr("Each email can only be listed once."));
        assert_eq!(team_problem(&[row("", "", "kim@x"), row("Kim", "", "k@y")]).unwrap(), tr("Handles must be unique."));
        assert_eq!(team_problem(&[row("k m", "", "k@y")]).unwrap(), tr("Handles may only use letters, digits, . _ and -."));
        assert_eq!(team_handle("@sam ", "x@y"), "sam");
    }
}

/// NSTextField's box: a rounded border on the field color.
pub(super) fn field_frame(p: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .rounded(px(6.))
        .bg(if p.dark { theme::white(1., 0.06) } else { theme::white(1., 1.) })
        .border_1()
        .border_color(if p.dark { theme::white(1., 0.15) } else { theme::white(0., 0.15) })
}

/// NSTextField, rounded border.
pub(super) fn field(state: &Entity<InputState>, p: &Palette) -> Div {
    field_frame(p)
        .h(px(24.))
        .px(px(7.))
        .text_size(px(13.))
        // Typed text inherits its color: set here, a field shows it on any
        // background, in any window (welcome, settings, overlays).
        .text_color(p.text)
        .child(div().flex_1().min_w_0().child(Input::new(state)))
}

/// NSButton (push button): white with a hairline, the default one blue.
pub(super) fn push_button(id: impl Into<ElementId>, title: &'static str, default: bool, enabled: bool, p: &Palette) -> Stateful<Div> {
    let (bg, fg) = match (default, enabled) {
        (true, true) => (p.accent, theme::white(1., 1.)),
        (_, false) => (if p.dark { theme::white(1., 0.05) } else { theme::white(0., 0.03) }, p.tertiary),
        (false, true) => (if p.dark { theme::white(1., 0.12) } else { theme::white(1., 1.) }, p.text),
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(24.))
        .px(px(12.))
        .min_w(px(64.))
        .rounded(px(6.))
        .bg(bg)
        .when(!(default && enabled), |d| d.border_1().border_color(p.separator))
        .when(enabled, |d| d.cursor_pointer())
        .when(!title.is_empty(), |d| d.child(text(title, 13., fg).whitespace_nowrap()))
}

/// NSPopUpButton: value and ⌃⌄.
pub(super) fn popup(id: &'static str, value: String, p: &Palette) -> Stateful<Div> {
    popup_with_icon(id, value, None, p)
}

fn popup_with_icon(id: &'static str, value: String, ic: Option<(&'static str, Rgba)>, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(24.))
        .px(px(8.))
        .rounded(px(6.))
        .bg(if p.dark { theme::white(1., 0.12) } else { theme::white(1., 1.) })
        .border_1()
        .border_color(p.separator)
        .cursor_pointer()
        .when_some(ic, |d, (ic, c)| d.child(icon(ic, 12., c)))
        .child(text(value, 13., p.text).whitespace_nowrap())
        .child(icon("chevrons-up-down", 11., p.secondary))
}

/// NSButton checkbox square.
pub(super) fn check_box(on: bool, p: &Palette) -> Div {
    div()
        .flex_none()
        .size(px(14.))
        .rounded(px(3.))
        .flex()
        .items_center()
        .justify_center()
        .when(on, |d| d.bg(p.accent))
        .when(!on, |d| d.border_1().border_color(p.tertiary))
        .when(on, |d| d.child(icon("check", 11., theme::white(1., 1.))))
}

/// One thing that can go, in the sheets that delete several: the tick, what
/// it is, and under it what to know about it.
fn tick_row(id: &'static str, title: impl Into<SharedString>, on: bool, enabled: bool, details: Vec<(String, Rgba)>, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_start()
        .gap(px(8.))
        .when(!enabled, |d| d.opacity(0.45))
        .when(enabled, |d| d.cursor_pointer())
        .child(div().pt(px(1.)).child(check_box(on, p)))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(text(title, 13., p.text).line_height(px(16.)))
                .children(details.into_iter().map(|(t, c)| text(t, 11., c).line_height(px(14.)))),
        )
}

/// NSFullUserName: the full name from the password database (the GECOS
/// field up to its first comma), or nothing.
fn full_user_name() -> String {
    let user = std::env::var("USER").unwrap_or_default();
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    passwd
        .lines()
        .map(|l| l.split(':').collect::<Vec<_>>())
        .find(|f| f.len() > 4 && !user.is_empty() && f[0] == user)
        .map(|f| f[4].split(',').next().unwrap_or("").trim().to_string())
        .unwrap_or_default()
}

impl HistoryView {
    /// RepoModel: `afterIdentity = then; sheet = .identity`.
    pub(super) fn ask_identity(&mut self, then: impl FnOnce(&mut HistoryView, &mut Window, &mut Context<HistoryView>) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        self.after_identity = Some(Box::new(then));
        self.open_sheet(SheetKind::Identity, window, cx);
    }
}

fn checkbox(id: &'static str, label: impl Into<SharedString>, on: bool, p: &Palette, cx: &mut Context<HistoryView>) -> Stateful<Div> {
    checkbox_with(id, label, on, p, cx, |s| s.check = !s.check)
}

/// A checkbox that flips what `toggle` says in the open sheet.
fn checkbox_with(id: &'static str, label: impl Into<SharedString>, on: bool, p: &Palette, cx: &mut Context<HistoryView>, toggle: fn(&mut Sheet)) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .cursor_pointer()
        .child(
            div()
                .size(px(14.))
                .rounded(px(3.))
                .flex()
                .items_center()
                .justify_center()
                .when(on, |d| d.bg(p.accent))
                .when(!on, |d| d.border_1().border_color(p.tertiary))
                .when(on, |d| d.child(icon("check", 11., theme::white(1., 1.)))),
        )
        .child(text(label, 13., p.text))
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(s) = this.sheet.as_mut() {
                toggle(s);
            }
            cx.notify();
        }))
}

/// RepoModel.lastProblemText: git's own message, else `fallback`.
fn git_problem(e: &GitError, fallback: &str) -> String {
    let m = e.message.trim();
    if m.is_empty() { fallback.to_string() } else { m.to_string() }
}

/// Create Release: the tag (the given one, or what's typed) and the title.
fn release_fields(s: &Sheet, tag: &Option<String>, cx: &App) -> (String, String) {
    match tag {
        Some(t) => (t.clone(), s.value(0, cx).trim().to_string()),
        None => (s.value(0, cx).trim().to_string(), s.value(1, cx).trim().to_string()),
    }
}

/// Full-width segmented picker (Add Worktree's mode).
fn segmented_wide(items: &[&'static str], selected: usize, p: &Palette, cx: &mut Context<HistoryView>) -> Div {
    let mut d = div().flex().p(px(2.)).rounded(px(7.)).bg(p.control);
    for (i, t) in items.iter().enumerate() {
        let on = i == selected;
        d = d.child(
            div()
                .id(("seg", i))
                .flex_1()
                .flex()
                .justify_center()
                .h(px(22.))
                .items_center()
                .rounded(px(5.))
                .cursor_pointer()
                .when(on, |d| d.bg(if p.dark { theme::white(1., 0.18) } else { theme::white(1., 1.) }).shadow_sm())
                .child(text(*t, 13., p.text))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(s) = this.sheet.as_mut() {
                        s.mode = i;
                    }
                    this.update_worktree_path(window, cx);
                    cx.notify();
                })),
        );
    }
    d
}
