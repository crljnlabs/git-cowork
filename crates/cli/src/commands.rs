//! One run of `git cowork <command>` (Commands.swift). The rules (task
//! order, who's waiting, which branch a task starts on, the base branch)
//! are the app's, from git-cowork-core.

use crate::args::{Args, CliError};
use crate::json::{Json, object};
use crate::output::{self, say};
use crate::people;
use crate::start::{self, BaseBranch};
use git_cowork_core::cowork::edit::{self, ReviewDraft, TaskDraft};
use git_cowork_core::cowork::{
    CoworkError, CoworkRepo, CoworkSnapshot, CoworkTask, Date, ReviewStatus, ReviewVerdict, TaskStatus, inbox, task_order,
};
use git_cowork_core::git::{Worktree, parse_worktrees};
use git_cowork_core::names;
use git_cowork_core::refs::suggest_worktree_path;
use git_cowork_core::run;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

pub type Result<T> = std::result::Result<T, CliError>;

impl From<CoworkError> for CliError {
    fn from(e: CoworkError) -> Self {
        CliError::Failed(e.0)
    }
}

fn warn(message: &str) {
    eprintln!("git-cowork: {message}");
}

/// git's own error text, or the output, or the command and exit code
/// (CoworkRepo.message).
fn git_message(o: &run::Output, what: &str) -> String {
    let err = o.stderr.trim();
    if !err.is_empty() {
        return err.to_string();
    }
    let out = o.text().trim().to_string();
    if out.is_empty() { format!("git {what} exited with code {}", o.code) } else { out }
}

pub struct Commands {
    pub args: Args,
    pub repo: CoworkRepo,
    pub remote: Option<String>,
}

impl Commands {
    fn json(&self) -> bool {
        self.args.flag("json")
    }

    // MARK: Reading

    pub fn list(&self) -> Result<()> {
        if self.args.flag("sync") {
            self.sync_quietly();
        }
        let snap = self.repo.snapshot();
        let mut tasks: Vec<CoworkTask> = snap.tasks.clone();
        if let Some(s) = self.args.value("status") {
            let status = status(s)?;
            tasks.retain(|t| t.status == status);
        } else if !self.args.flag("all") {
            tasks.retain(|t| t.status != TaskStatus::Done);
        }
        if self.args.flag("mine") {
            let me = self.repo.me.id();
            tasks.retain(|t| t.assignee.as_ref().map(|a| a.to_lowercase()) == Some(me.clone()));
        }
        if let Some(a) = self.args.value("assignee") {
            let email = self.resolve(a, &snap)?.map(|e| e.to_lowercase());
            tasks.retain(|t| t.assignee.as_ref().map(|a| a.to_lowercase()) == email);
        }
        for l in self.args.all("label") {
            tasks.retain(|t| t.labels.contains(&l));
        }
        let tasks = task_order::sorted(&tasks);
        if self.json() {
            output::json(Json::Array(tasks.iter().map(|t| output::task(t, &[])).collect()));
            return Ok(());
        }
        if tasks.is_empty() {
            say("No tasks.");
            return Ok(());
        }
        for t in &tasks {
            say(&output::task_line(t));
        }
        Ok(())
    }

    pub fn show(&self) -> Result<()> {
        if self.args.flag("sync") {
            self.sync_quietly();
        }
        let id = self.args.arg(1, "task or review id")?;
        let snap = self.repo.snapshot();
        if let Some(t) = snap.task(&id) {
            let comments = snap.comments_on(&t.comment_parent());
            if self.json() { output::json(output::task(t, comments)) } else { output::show_task(t, comments) }
            return Ok(());
        }
        if let Some(r) = snap.review(&id) {
            let comments = snap.comments_on(&r.comment_parent());
            if self.json() { output::json(output::review(r, comments)) } else { output::show_review(r, comments) }
            return Ok(());
        }
        Err(CliError::failed(format!("No task or review {id}.")))
    }

    pub fn reviews(&self) -> Result<()> {
        if self.args.flag("sync") {
            self.sync_quietly();
        }
        let mut list = self.repo.snapshot().reviews;
        let me = self.repo.me.id();
        if self.args.flag("waiting") {
            list.retain(|r| r.is_waiting(&me));
        } else if self.args.flag("mine") {
            list.retain(|r| r.requester.to_lowercase() == me);
        } else if !self.args.flag("all") {
            list.retain(|r| r.status == ReviewStatus::Open);
        }
        list.sort_by(|a, b| b.updated.total_cmp(&a.updated));
        if self.json() {
            output::json(Json::Array(list.iter().map(|r| output::review(r, &[])).collect()));
            return Ok(());
        }
        if list.is_empty() {
            say("No reviews.");
            return Ok(());
        }
        for r in &list {
            say(&output::review_line(r));
        }
        Ok(())
    }

    pub fn inbox(&self) -> Result<()> {
        if self.args.flag("sync") {
            self.sync_quietly();
        }
        let snap = self.repo.snapshot();
        let mut known: BTreeSet<String> = BTreeSet::new();
        for t in &snap.tasks {
            known.insert(t.author.clone());
            known.extend(t.assignee.clone());
        }
        known.extend(snap.reviews.iter().map(|r| r.requester.clone()));
        let known: Vec<String> = known.into_iter().collect();
        let items = inbox::items(&self.repo.me.email, &snap, &known, &HashMap::new());
        if self.json() {
            output::json(Json::Array(items.iter().map(output::inbox).collect()));
            return Ok(());
        }
        if items.is_empty() {
            say("Nothing new.");
            return Ok(());
        }
        for i in &items {
            say(&format!("{}  {}  — {}", output::date(i.date), i.title, i.detail));
        }
        Ok(())
    }

    // MARK: Writing

    pub fn new_task(&self) -> Result<()> {
        let title = self.args.text(1);
        if title.is_empty() {
            return Err(CliError::usage("missing task title"));
        }
        let status = self.args.value("status").map(status).transpose()?.unwrap_or(TaskStatus::Todo);
        let snap = self.repo.snapshot();
        let assignee = match self.args.value("assign") {
            Some(a) => self.resolve(a, &snap)?,
            None => None,
        };
        let draft = TaskDraft {
            title,
            status,
            assignee,
            labels: self.args.all("label"),
            body: self.args.value("body").unwrap_or("").to_string(),
        };
        let (t, write) = edit::new_task(draft, &self.repo.me.email, &snap, Date::now());
        self.repo.apply(&write)?;
        self.sync_after_write();
        if self.json() { output::json(output::task(&t, &[])) } else { say(&t.id) }
        Ok(())
    }

    pub fn assign(&self, who: &str) -> Result<()> {
        let resolved = self.resolve(who, &self.repo.snapshot())?;
        self.edit(None, Some(resolved))
    }

    /// `edit <id>`, plus the shortcuts `move`, `assign`, `done`.
    /// `assignee`: None = unchanged, Some(None) = nobody.
    pub fn edit(&self, status_arg: Option<TaskStatus>, assignee: Option<Option<String>>) -> Result<()> {
        let snap = self.repo.snapshot();
        let id = self.task(&self.args.arg(1, "task id")?, &snap)?.id.clone();
        let new_status = match status_arg {
            Some(s) => Some(s),
            None => self.args.value("status").map(status).transpose()?,
        };
        let new_assignee: Option<Option<String>> = match assignee {
            Some(a) => Some(a),
            None => match self.args.value("assign") {
                Some(a) => Some(self.resolve(a, &snap)?),
                None => None,
            },
        };
        let title = self.args.value("title").map(str::to_string);
        let body = self.args.value("body").map(str::to_string);
        let branch = self.args.value("branch").map(str::to_string);
        if let Some(b) = &branch
            && b != "none"
            && !names::is_valid(b)
        {
            return Err(CliError::usage(format!("{b} isn't a valid branch name")));
        }
        let labels = self.args.all("label");
        let write = edit::update_task(&id, &format!("Update {id}"), Date::now(), move |t| {
            if let Some(title) = &title {
                t.title = title.clone();
            }
            if let Some(body) = &body {
                t.body = body.clone();
            }
            if let Some(s) = new_status {
                t.status = s;
            }
            if let Some(a) = &new_assignee {
                t.assignee = a.clone();
            }
            if let Some(b) = &branch {
                t.branch = if b == "none" { None } else { Some(b.clone()) };
            }
            for l in &labels {
                if let Some(name) = l.strip_prefix('-') {
                    t.labels.retain(|x| x != name);
                } else {
                    let name = l.strip_prefix('+').unwrap_or(l);
                    if !t.labels.iter().any(|x| x == name) {
                        t.labels.push(name.to_string());
                    }
                }
            }
        });
        if self.repo.apply(&write)? {
            self.sync_after_write();
        }
        self.print_task(&id);
        Ok(())
    }

    pub fn comment(&self) -> Result<()> {
        let id = self.args.arg(1, "task or review id")?;
        let body = self.args.text(2);
        if body.is_empty() {
            return Err(CliError::usage("missing comment text"));
        }
        let snap = self.repo.snapshot();
        let parent = if let Some(t) = snap.task(&id) {
            t.comment_parent()
        } else if let Some(r) = snap.review(&id) {
            r.comment_parent()
        } else {
            return Err(CliError::failed(format!("No task or review {id}.")));
        };
        let (c, write) = edit::comment(&parent, &body, &self.repo.me, Date::now());
        self.repo.apply(&write)?;
        self.sync_after_write();
        if self.json() { output::json(output::comment(&c)) } else { say(&format!("Commented on {id}.")) }
        Ok(())
    }

    pub fn request_review(&self) -> Result<()> {
        let branch = self.args.arg(1, "branch")?;
        if !names::is_valid(&branch) {
            return Err(CliError::usage(format!("{branch} isn't a valid branch name")));
        }
        let snap = self.repo.snapshot();
        let mut reviewers = Vec::new();
        for to in self.args.all("to") {
            // Swift's split(separator:) drops empty pieces before trimming.
            for who in to.split(',').filter(|s| !s.is_empty()) {
                if let Some(email) = self.resolve(who.trim_matches(people::is_swift_whitespace), &snap)? {
                    reviewers.push(email);
                }
            }
        }
        if reviewers.is_empty() {
            return Err(CliError::usage("--to needs at least one reviewer"));
        }
        let local_tip = self.repo.sha(&format!("refs/heads/{branch}"));
        let remote_tip = || self.remote.as_ref().and_then(|r| self.repo.sha(&format!("refs/remotes/{r}/{branch}")));
        let Some(tip) = local_tip.or_else(remote_tip) else {
            return Err(CliError::failed(format!("No branch {branch} here.")));
        };
        let mut base = self.args.value("base").unwrap_or("").to_string();
        if base.is_empty() {
            base = RepoState::load(&self.repo.root).base_name();
        }
        if !names::is_valid(&base) {
            return Err(CliError::usage(format!("{base} isn't a valid branch name")));
        }
        if base == branch {
            return Err(CliError::usage(format!("{branch} is the base branch; review another branch, or pass --base")));
        }
        let task_id = match self.args.value("task") {
            Some(t) => Some(self.task(t, &snap)?.id.clone()),
            None => snap.tasks.iter().find(|t| names::linked_branch(t) == Some(branch.as_str())).map(|t| t.id.clone()),
        };
        let log = run::execute(&self.repo.root, &["log", "-1", "--format=%s", &tip], None);
        let last_subject = log.text().trim().to_string();
        let draft = ReviewDraft {
            branch: branch.clone(),
            base,
            title: self.args.value("title").map(str::to_string).unwrap_or(last_subject),
            reviewers,
            body: self.args.value("body").unwrap_or("").to_string(),
            task_id,
        };
        let (r, write) = edit::request_review(draft, &self.repo.me.email, &snap, Date::now());
        self.repo.apply(&write)?;
        self.sync_after_write();
        if self.json() { output::json(output::review(&r, &[])) } else { say(&r.id) }
        Ok(())
    }

    pub fn verdict(&self, v: ReviewVerdict) -> Result<()> {
        let id = self.args.arg(1, "review id")?;
        let text = self.args.text(2);
        if v == ReviewVerdict::ChangesRequested && text.is_empty() {
            return Err(CliError::usage("say what should change"));
        }
        let Some(r) = self.repo.snapshot().review(&id).cloned() else {
            return Err(CliError::failed(format!("No review {id}.")));
        };
        self.repo.apply(&edit::verdict(v, &r, &text, &self.repo.me, Date::now()))?;
        self.sync_after_write();
        if self.json() {
            let snap = self.repo.snapshot();
            let updated = snap.review(&r.id).unwrap_or(&r);
            output::json(output::review(updated, snap.comments_on(&updated.comment_parent())));
            return Ok(());
        }
        say(&if v == ReviewVerdict::Approved {
            format!("Approved {}.", r.branch)
        } else {
            format!("Asked for changes on {}.", r.branch)
        });
        Ok(())
    }

    /// Checks out (or creates) the task's branch, here or in a new worktree,
    /// links it, moves the task to In Progress and assigns it to me. Same
    /// branch and git command as the app's Start Task (TaskStart).
    pub fn start(&self) -> Result<()> {
        let snap = self.repo.snapshot();
        let t = self.task(&self.args.arg(1, "task id")?, &snap)?;
        let Some(name) = start::branch_name(t) else {
            return Err(CliError::failed(format!("{} has no usable branch name.", t.id)));
        };
        let state = RepoState::load(&self.repo.root);
        let worktree_path = self.args.value("worktree-path");
        let wants_worktree = self.args.flag("worktree") || worktree_path.is_some();

        let existing = state.worktrees.iter().find(|w| w.holds(name.as_str()));
        let path: Option<String> = if let (true, Some(w)) = (wants_worktree, existing) {
            // Already has its own worktree: reuse it, like the app.
            Some(w.path.to_string_lossy().into_owned())
        } else {
            let has_local = state.refs.local.contains(&name);
            let preferred = state.default_remote().unwrap_or_else(|| "origin".into());
            let remote_ref = start::remote_named(&name, &state.refs.remote, Some(&preferred), &state.remotes);
            let path = if wants_worktree {
                Some(match worktree_path {
                    // A path typed by the user is relative to where they are, not the repo root.
                    Some(p) => {
                        let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
                        start::standardize(p, &cwd)
                    }
                    None => {
                        let main = state.main_path().unwrap_or_else(|| self.repo.root.clone());
                        suggest_worktree_path(&main, &name)
                    }
                })
            } else {
                None
            };
            let base = state.base().map(|b| b.git_ref).unwrap_or_else(|| "HEAD".into());
            let cmd = start::plan(&name, has_local, remote_ref.as_deref(), &base, path.as_deref());
            self.run(&cmd)?;
            path
        };
        self.repo.apply(&edit::mark_started(&t.id, &name, &self.repo.me.email, &snap, Date::now()))?;
        self.sync_after_write();
        if self.json() {
            output::json(Json::Object(object([
                ("id", t.id.as_str().into()),
                ("branch", name.as_str().into()),
                ("worktree", path.into()),
            ])));
            return Ok(());
        }
        say(&match path {
            Some(p) => format!("Started {} on {name} in {p}", t.id),
            None => format!("Started {} on {name}", t.id),
        });
        Ok(())
    }

    pub fn sync(&self) -> Result<()> {
        let Some(remote) = &self.remote else {
            return Err(CliError::failed("No remote to sync with."));
        };
        if self.repo.sync(remote)? {
            say(&format!("Synced with {remote}."));
            Ok(())
        } else {
            Err(CliError::failed("The remote kept changing; try again."))
        }
    }

    // MARK: Helpers

    /// "me", "none", an email, or a handle of someone the shared data knows (see people).
    fn resolve(&self, who: &str, snap: &CoworkSnapshot) -> Result<Option<String>> {
        let mut known = people::known(snap);
        known.push(self.repo.me.clone());
        people::resolve(who, &self.repo.me.email, &known)
    }

    fn task<'a>(&self, id: &str, snap: &'a CoworkSnapshot) -> Result<&'a CoworkTask> {
        snap.task(id).ok_or_else(|| CliError::failed(format!("No task {id}.")))
    }

    fn print_task(&self, id: &str) {
        let snap = self.repo.snapshot();
        let Some(t) = snap.task(id) else { return };
        if self.json() { output::json(output::task(t, &[])) } else { say(&output::task_line(t)) }
    }

    fn run(&self, cmd: &[String]) -> Result<()> {
        let args: Vec<&str> = cmd.iter().map(String::as_str).collect();
        let r = run::execute(&self.repo.root, &args, None);
        if r.ok() { Ok(()) } else { Err(CliError::failed(git_message(&r, args.first().copied().unwrap_or("git")))) }
    }

    /// Writes push right away so teammates see them; a failed push is only a
    /// warning (the change is saved locally and goes out with the next sync).
    fn sync_after_write(&self) {
        if self.args.flag("no-sync") {
            return;
        }
        let Some(remote) = &self.remote else { return };
        match self.repo.sync(remote) {
            Ok(true) => {}
            Ok(false) => warn("saved locally; the remote kept changing, run `git cowork sync` later."),
            Err(e) => warn(&format!("saved locally, but sync failed: {e}")),
        }
    }

    fn sync_quietly(&self) {
        if let Some(remote) = &self.remote {
            let _ = self.repo.sync(remote);
        }
    }
}

/// A task status as typed: "todo", "in progress", "closed", ...
pub fn status(s: &str) -> Result<TaskStatus> {
    Ok(match s.to_lowercase().as_str() {
        "backlog" => TaskStatus::Backlog,
        "todo" | "to-do" | "to do" => TaskStatus::Todo,
        "doing" | "progress" | "in-progress" | "in progress" | "started" => TaskStatus::Doing,
        "review" | "in-review" | "in review" => TaskStatus::Review,
        "done" | "closed" => TaskStatus::Done,
        _ => return Err(CliError::usage(format!("unknown status {s} (backlog, todo, doing, review, done)"))),
    })
}

/// The repo's branches, remotes and worktrees, for picking branches and the
/// base like the app does (RepoState in Commands.swift).
#[derive(Debug, Default)]
pub struct RepoState {
    pub refs: start::Refs,
    pub remotes: Vec<String>,
    pub worktrees: Vec<Worktree>,
    pub upstream: Option<String>,
}

impl RepoState {
    pub fn load(root: &Path) -> RepoState {
        let refs = start::parse_refs(&run::text(root, &["for-each-ref", start::REF_FORMAT, "refs/heads", "refs/remotes"]));
        let remotes = run::text(root, &["remote"]).split('\n').filter(|l| !l.is_empty()).map(str::to_string).collect();
        let mut worktrees = parse_worktrees(&run::text(root, &["worktree", "list", "--porcelain"]));
        // A branch a stopped rebase rebuilds stays that worktree's (Worktree::holds).
        for w in worktrees.iter_mut().filter(|w| !w.is_bare && !w.is_prunable) {
            w.in_progress = git_cowork_core::status::InProgress::read(&w.path);
        }
        let up = run::execute(root, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}"], None);
        let line = up.text().trim().to_string();
        let upstream = (up.ok() && !line.is_empty()).then_some(line);
        RepoState { refs, remotes, worktrees, upstream }
    }

    pub fn main_path(&self) -> Option<std::path::PathBuf> {
        self.worktrees.iter().find(|w| w.is_main).map(|w| w.path.clone())
    }

    pub fn default_remote(&self) -> Option<String> {
        start::default_remote(self.upstream.as_deref(), &self.remotes)
    }

    pub fn base(&self) -> Option<BaseBranch> {
        let remote = self.default_remote();
        let head = self.refs.remote_defaults.get(remote.as_deref().unwrap_or("origin"));
        start::resolve_base(remote.as_deref(), head.map(String::as_str), &self.refs.remote, &self.refs.local)
    }

    /// Plain name of the base branch, for review requests ("main" without a hint).
    pub fn base_name(&self) -> String {
        self.base().map(|b| b.name).unwrap_or_else(|| start::FALLBACK_BASE.into())
    }
}
