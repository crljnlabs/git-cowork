//! CoworkStore.swift, CoworkEdits.swift and CoworkSync.swift: the tasks and
//! reviews on `refs/cowork/main` as the window sees them. Edits show up at
//! once (optimistic) and are written as commits in the background, one at a
//! time; after each write the ref is synced with the remote.

use git_cowork_core::i18n::{tr, trf};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::cowork::edit::{self, CoworkWrite, ReviewDraft, TaskChange, TaskDraft};
use git_cowork_core::cowork::models::{CoworkComment, CoworkSnapshot, CoworkTask, ReviewRequest, ReviewVerdict, TaskStatus, TeamMember};
use git_cowork_core::cowork::{self, CoworkRepo, Date};

use super::HistoryView;

/// What the board and the task panel show (RepoModel.coworkSelection).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CoworkSelection {
    Task(String),
    Review(String),
}

/// Told whether a write landed: Err carries the message.
pub type WriteDone = Box<dyn FnOnce(&mut HistoryView, Result<(), String>, &mut Window, &mut Context<HistoryView>)>;

/// A write waiting for the one before it (CoworkStore.writeChain: in call order).
struct QueuedWrite {
    write: CoworkWrite,
    token: u64,
    done: Option<WriteDone>,
}

/// An edit already shown in `snapshot`, kept until its commit lands so a
/// reload in between doesn't flicker back.
struct Pending {
    token: u64,
    change: Arc<dyn Fn(&mut CoworkSnapshot) + Send + Sync>,
}

pub struct Cowork {
    pub repo: CoworkRepo,
    pub snapshot: CoworkSnapshot,
    pub me: TeamMember,
    pub loaded: bool,
    pub remote: Option<String>,
    /// RepoID of the sync remote, for tasks shared between repositories.
    pub repo_id: Option<String>,
    /// Unsent comment text per parent ("tasks/CW-a3f9").
    pub drafts: std::collections::HashMap<String, String>,
    pub syncing: bool,
    /// A sync was asked for while one ran: run another after it.
    sync_again: bool,
    pub last_sync: Option<Instant>,
    pub sync_error: Option<String>,
    /// Names and emails from the commit history, for pickers.
    pub known_authors: Vec<(String, String)>,
    tip: Option<String>,
    pending: Vec<Pending>,
    next_token: u64,
    /// Writes run one at a time, in call order.
    queue: VecDeque<QueuedWrite>,
    writing: bool,
    /// For write callbacks that need the window (closing a sheet, focus).
    pub(super) window: Option<AnyWindowHandle>,
    reload_task: Option<Task<()>>,
    sync_task: Option<Task<()>>,
    timer: Option<Task<()>>,
}

impl Cowork {
    pub fn new(root: std::path::PathBuf) -> Self {
        Self {
            repo: CoworkRepo::new(root, TeamMember::new("", "", "")),
            snapshot: CoworkSnapshot::default(),
            me: TeamMember::new("", "", ""),
            loaded: false,
            remote: None,
            repo_id: None,
            drafts: Default::default(),
            syncing: false,
            sync_again: false,
            last_sync: None,
            sync_error: None,
            known_authors: Vec::new(),
            tip: None,
            pending: Vec::new(),
            next_token: 0,
            queue: VecDeque::new(),
            writing: false,
            window: None,
            reload_task: None,
            sync_task: None,
            timer: None,
        }
    }

    pub fn task(&self, id: &str) -> Option<&CoworkTask> {
        self.snapshot.task(id)
    }

    pub fn review(&self, id: &str) -> Option<&ReviewRequest> {
        self.snapshot.reviews.iter().find(|r| r.id == id)
    }

    pub fn comments_on(&self, parent: &str) -> &[CoworkComment] {
        self.snapshot.comments_on(parent)
    }

    /// Team members plus everyone seen in commits, one entry per email, by name.
    pub fn people(&self) -> Vec<TeamMember> {
        let mut by_email: std::collections::BTreeMap<String, TeamMember> = Default::default();
        for (name, email) in &self.known_authors {
            if !email.is_empty() {
                let handle = email.split('@').next().unwrap_or("").to_string();
                by_email.insert(email.to_lowercase(), TeamMember::new(&handle, name, email));
            }
        }
        for m in &self.snapshot.team {
            by_email.insert(m.id(), m.clone());
        }
        if !self.me.email.is_empty() {
            by_email.entry(self.me.id()).or_insert_with(|| self.me.clone());
        }
        let mut out: Vec<TeamMember> = by_email.into_values().collect();
        out.sort_by_key(|m| m.name.to_lowercase());
        out
    }

    /// Everyone in `people` except me.
    pub fn others(&self) -> Vec<TeamMember> {
        let me = self.me.id();
        self.people().into_iter().filter(|p| p.id() != me).collect()
    }

    /// CoworkStore.person: a name for an email, falling back to the email.
    pub fn person(&self, email: Option<&str>) -> Option<TeamMember> {
        let email = email.filter(|e| !e.is_empty())?;
        let id = email.to_lowercase();
        let handle = email.split('@').next().unwrap_or("").to_string();
        if let Some(m) = self.snapshot.team.iter().find(|m| m.id() == id) {
            return Some(m.clone());
        }
        if let Some((name, e)) = self.known_authors.iter().find(|(_, e)| e.to_lowercase() == id) {
            return Some(TeamMember::new(&handle, name, e));
        }
        if id == self.me.id() {
            return Some(self.me.clone());
        }
        Some(TeamMember::new(&handle, email, email))
    }

    /// Every label used on any task, most used first.
    pub fn all_labels(&self) -> Vec<String> {
        let mut counts: std::collections::HashMap<&str, usize> = Default::default();
        for t in &self.snapshot.tasks {
            for l in &t.labels {
                *counts.entry(l.as_str()).or_default() += 1;
            }
        }
        let mut out: Vec<(&str, usize)> = counts.into_iter().collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        out.into_iter().map(|(l, _)| l.to_string()).collect()
    }
}

/// TeamMember.displayName: the name, or the email without one.
pub fn display_name(m: &TeamMember) -> String {
    if m.name.is_empty() { m.email.clone() } else { m.name.clone() }
}

impl HistoryView {
    /// RepoModel.load's cowork part: identity, remote, first read, then the
    /// sync timer (every 60 s while the window is open).
    pub(super) fn start_cowork(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cowork.window = Some(window.window_handle());
        let root = self.repo.path.clone();
        let authors = known_authors(&self.repo);
        self.cowork.known_authors = authors;
        self.cowork.reload_task = Some(cx.spawn(async move |this, cx| {
            let (me, remote, repo_id) = cx
                .background_executor()
                .spawn(async move {
                    let me = CoworkRepo::identity(&root);
                    let choice = cowork::remote::choose(&root);
                    if let (Some(r), true) = (&choice.remote, choice.worth_remembering) {
                        let args = cowork::remote::remember_args(r);
                        let args: Vec<&str> = args.iter().map(String::as_str).collect();
                        git_cowork_core::run::text(&root, &args);
                    }
                    let id = choice.remote.as_ref().and_then(|r| {
                        let url = git_cowork_core::run::text(&root, &["remote", "get-url", "--", r]);
                        cowork::mirror::repo_id(url.trim())
                    });
                    (me, choice.remote, id)
                })
                .await;
            this.update(cx, |this, cx| {
                this.cowork.repo.me = me.clone();
                this.cowork.me = me;
                this.cowork.remote = remote;
                this.cowork.repo_id = repo_id;
                this.reload_cowork(false, cx);
                super::hub::repository_opened(cx);
                if auto_sync_enabled() {
                    this.sync_cowork(cx);
                }
                this.start_cowork_timer(cx);
            })
            .ok();
        }));
    }

    fn start_cowork_timer(&mut self, cx: &mut Context<Self>) {
        self.cowork.timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(30)).await;
                let Ok(due) = this.update(cx, |this, _| this.cowork.last_sync.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)))
                else {
                    return;
                };
                // Also redraws "Tasks synced 2m ago".
                this.update(cx, |this, cx| {
                    if due && auto_sync_enabled() {
                        this.sync_cowork(cx);
                    }
                    cx.notify();
                })
                .ok();
            }
        }));
    }

    /// Re-reads the local ref if it moved (or always with `force`); edits
    /// still being written are applied on top.
    pub(super) fn reload_cowork(&mut self, force: bool, cx: &mut Context<Self>) {
        let repo = self.cowork.repo.clone();
        let known = self.cowork.tip.clone();
        let loaded = self.cowork.loaded;
        self.cowork.reload_task = Some(cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move {
                    let tip = repo.tip();
                    if tip == known && loaded && !force {
                        return None;
                    }
                    let snap = match &tip {
                        Some(t) => cowork::codec::decode(&repo.read_all(t)),
                        None => CoworkSnapshot::default(),
                    };
                    Some((tip, snap))
                })
                .await;
            this.update(cx, |this, cx| {
                this.cowork.loaded = true;
                if let Some((tip, mut snap)) = read {
                    for p in &this.cowork.pending {
                        (p.change)(&mut snap);
                    }
                    this.cowork.tip = tip;
                    let shared = super::hub::has_shared(&snap);
                    this.cowork.snapshot = snap;
                    this.look_up_avatars(cx);
                    this.refresh_inbox(cx);
                    if shared {
                        super::hub::changed(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// CoworkSync.sync: fetch, merge and push the cowork ref, then reload.
    pub(super) fn sync_cowork(&mut self, cx: &mut Context<Self>) {
        let Some(remote) = self.cowork.remote.clone() else {
            self.reload_cowork(false, cx);
            return;
        };
        if self.cowork.syncing {
            self.cowork.sync_again = true;
            return;
        }
        self.cowork.syncing = true;
        let repo = self.cowork.repo.clone();
        cx.notify();
        self.cowork.sync_task = Some(cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { repo.sync(&remote) }).await;
            this.update(cx, |this, cx| {
                this.cowork.syncing = false;
                this.cowork.last_sync = Some(Instant::now());
                this.cowork.sync_error = match result {
                    Ok(true) => None,
                    Ok(false) => Some(tr("Couldn't push cowork changes: the remote kept moving. Will retry.").into()),
                    Err(e) if git_cowork_core::host::credentials::is_auth_failure(&e.0) => {
                        let agent = git_cowork_core::settings::current().ssh_agent;
                        let one_password = git_cowork_core::dirs::home().is_some_and(|h| git_cowork_core::host::ssh_key::uses_one_password(&agent, &h));
                        Some(git_cowork_core::failure::sign_in_message(&e.0, one_password))
                    }
                    Err(e) => Some(e.0),
                };
                if std::mem::take(&mut this.cowork.sync_again) {
                    this.sync_cowork(cx);
                } else {
                    this.reload_cowork(false, cx);
                }
            })
            .ok();
        }));
    }

    /// CoworkStore.write: shows `optimistic` at once and queues the commit;
    /// writes run one at a time in call order, then the ref is synced.
    /// `done` hears whether it landed (the sheet stays open, a comment comes back).
    pub(super) fn write_cowork(
        &mut self,
        w: CoworkWrite,
        optimistic: Option<Arc<dyn Fn(&mut CoworkSnapshot) + Send + Sync>>,
        done: Option<WriteDone>,
        cx: &mut Context<Self>,
    ) {
        self.cowork.next_token += 1;
        let token = self.cowork.next_token;
        if let Some(change) = optimistic {
            change(&mut self.cowork.snapshot);
            self.cowork.pending.push(Pending { token, change });
        }
        self.cowork.queue.push_back(QueuedWrite { write: w, token, done });
        self.next_cowork_write(cx);
        cx.notify();
    }

    fn next_cowork_write(&mut self, cx: &mut Context<Self>) {
        if self.cowork.writing {
            return;
        }
        let Some(QueuedWrite { write, token, done }) = self.cowork.queue.pop_front() else { return };
        self.cowork.writing = true;
        let repo = self.cowork.repo.clone();
        let handle = self.cowork.window;
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { repo.apply(&write).map(|_| ()).map_err(|e| e.0) }).await;
            let finish = |this: &mut HistoryView, cx: &mut Context<HistoryView>| {
                this.cowork.writing = false;
                this.cowork.pending.retain(|p| p.token != token);
                match &result {
                    Err(e) => this.cowork.sync_error = Some(e.clone()),
                    Ok(()) if this.cowork.sync_error.as_deref().is_some_and(|e| e.starts_with("Couldn't save")) => this.cowork.sync_error = None,
                    Ok(()) => {}
                }
                this.reload_cowork(true, cx);
                if result.is_ok() && sync_enabled() {
                    this.schedule_cowork_push(cx);
                }
                this.next_cowork_write(cx);
            };
            match (done, handle) {
                (Some(done), Some(handle)) => {
                    let r = result.clone();
                    cx.update_window(handle, |_, window, app| {
                        this.update(app, |this, cx| {
                            finish(this, cx);
                            done(this, r, window, cx);
                        })
                    })
                    .ok();
                }
                _ => {
                    this.update(cx, |this, cx| finish(this, cx)).ok();
                }
            }
        })
        .detach();
    }

    fn schedule_cowork_push(&mut self, cx: &mut Context<Self>) {
        if self.cowork.syncing {
            self.cowork.sync_again = true;
            return;
        }
        self.cowork.sync_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(800)).await;
            this.update(cx, |this, cx| this.sync_cowork(cx)).ok();
        }));
    }

    /// StatusBar's CoworkSyncStatus: "Tasks synced 2m ago", "Syncing tasks…",
    /// or "Task sync failed". Click to sync now.
    pub(super) fn cowork_sync_status(&self, p: &crate::theme::Palette, cx: &mut Context<Self>) -> impl IntoElement {
        use super::{icon, text};
        let c = &self.cowork;
        let mut when_synced = String::new();
        let (ic, color, label) = if c.syncing {
            ("loader-circle", p.tertiary, tr("Syncing tasks…").to_string())
        } else if c.sync_error.is_some() {
            ("triangle-alert", p.modified, tr("Task sync failed").to_string())
        } else if let Some(t) = c.last_sync {
            let ago = t.elapsed().as_secs();
            let when = match ago {
                0..60 => tr("now").to_string(),
                60..3600 => trf("%lldm ago", &[&(ago / 60)]),
                3600..86_400 => trf("%lldh ago", &[&(ago / 3600)]),
                _ => trf("%lldd ago", &[&(ago / 86_400)]),
            };
            when_synced = when.clone();
            ("refresh-cw", p.tertiary, trf("Tasks synced %@", &[&when]))
        } else {
            ("refresh-cw", p.tertiary, tr("Tasks not synced").to_string())
        };
        let syncing = c.syncing;
        // StatusBar.help(store), whole sentences.
        let help = match (&c.sync_error, &c.remote, c.last_sync.is_some()) {
            (Some(e), _, _) => trf("Task sync failed: %@\nClick to try again.", &[&e]),
            (None, Some(r), true) => trf("Tasks and reviews synced with %@ (%@). Click to sync now.", &[&r, &when_synced]),
            (None, None, true) => tr("Tasks and reviews saved. No remote: tasks stay on this computer.").to_string(),
            (None, Some(r), false) => trf("Sync tasks and reviews with %@ now", &[&r]),
            (None, None, false) => tr("No remote: tasks stay on this computer").to_string(),
        };
        div()
            .id("cowork-sync")
            .tooltip(super::help::help(help, p.dark))
            .flex()
            .items_center()
            .gap(px(5.))
            .when(!syncing, |d| d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.sync_cowork(cx))))
            .child(icon(ic, 11., color))
            .child(text(label, 11., p.secondary))
    }

    // ------------------------------------------------------------ edits (CoworkEdits.swift)

    /// CoworkStore.createTask: written first, shown after (the sheet waits).
    /// `done` gets the new task's id.
    pub(super) fn create_task(&mut self, draft: TaskDraft, done: impl FnOnce(String) -> WriteDone, cx: &mut Context<Self>) {
        let (t, w) = edit::new_task(draft, &self.cowork.me.email, &self.cowork.snapshot, Date::now());
        self.write_cowork(w, None, Some(done(t.id)), cx);
    }

    /// Changes one task as stored at the tip (fields changed meanwhile stay).
    pub(super) fn update_task(&mut self, id: &str, change: impl Fn(&mut CoworkTask) + Send + Sync + Clone + 'static, cx: &mut Context<Self>) {
        self.update_tasks(vec![(id.to_string(), Arc::new(change))], &format!("Update {id}"), cx);
    }

    pub(super) fn update_tasks(&mut self, edits: Vec<(String, Arc<dyn Fn(&mut CoworkTask) + Send + Sync>)>, message: &str, cx: &mut Context<Self>) {
        let boxed: Vec<(String, TaskChange)> = edits
            .iter()
            .map(|(id, f)| {
                let f = f.clone();
                (id.clone(), Box::new(move |t: &mut CoworkTask| f(t)) as TaskChange)
            })
            .collect();
        let now = Date::now();
        let w = edit::update_tasks(boxed, message, now);
        self.write_cowork(
            w,
            Some(Arc::new(move |s: &mut CoworkSnapshot| {
                for (id, f) in &edits {
                    if let Some(t) = s.tasks.iter_mut().find(|t| &t.id == id) {
                        let before = t.clone();
                        f(t);
                        if *t != before {
                            t.updated = now;
                        }
                    }
                }
            })),
            None,
            cx,
        );
    }

    pub(super) fn delete_task(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(t) = self.cowork.task(id).cloned() else { return };
        let comments = self.cowork.comments_on(&t.comment_parent()).to_vec();
        let w = edit::delete_task(&t, &comments, &self.cowork.me.email, Date::now());
        let id = t.id.clone();
        self.write_cowork(w, Some(Arc::new(move |s: &mut CoworkSnapshot| s.tasks.retain(|t| t.id != id))), None, cx);
    }

    /// CoworkStore.addComment; `done` hears whether it was written.
    pub(super) fn add_comment(&mut self, parent: &str, body: &str, done: WriteDone, cx: &mut Context<Self>) {
        let (_, w) = edit::comment(parent, body, &self.cowork.me, Date::now());
        self.write_cowork(w, None, Some(done), cx);
    }

    /// BoardActions.move: lands on top of the new column.
    pub(super) fn move_task(&mut self, id: &str, status: TaskStatus, cx: &mut Context<Self>) {
        let Some(t) = self.cowork.task(id) else { return };
        if t.status == status {
            return;
        }
        let top = self.cowork.snapshot.tasks.iter().filter(|t| t.status == status).filter_map(|t| t.rank).reduce(f64::min);
        self.update_task(
            id,
            move |t| {
                t.status = status;
                if status != TaskStatus::Done {
                    t.rank = Some(top.unwrap_or(0.) - 1.);
                }
            },
            cx,
        );
    }

    pub(super) fn assign_task(&mut self, id: &str, email: Option<String>, cx: &mut Context<Self>) {
        let Some(t) = self.cowork.task(id) else { return };
        if t.assignee.as_deref().map(str::to_lowercase) == email.as_deref().map(str::to_lowercase) {
            return;
        }
        self.update_task(id, move |t| t.assignee = email.clone(), cx);
    }

    // ------------------------------------------------------------ review edits

    /// CoworkStore.updateReview: changes one review as stored at the tip.
    pub(super) fn update_review(&mut self, id: &str, change: impl Fn(&mut ReviewRequest) + Send + Sync + Clone + 'static, cx: &mut Context<Self>) {
        let now = Date::now();
        let w = edit::update_review(id, Default::default(), None, now, change.clone());
        let id = id.to_string();
        self.write_cowork(
            w,
            Some(Arc::new(move |s: &mut CoworkSnapshot| {
                if let Some(r) = s.reviews.iter_mut().find(|r| r.id == id) {
                    let before = r.clone();
                    change(r);
                    if *r != before {
                        r.updated = now;
                    }
                }
            })),
            None,
            cx,
        );
    }

    /// CoworkStore.setVerdict: my verdict, with the note as a comment.
    pub(super) fn set_verdict(&mut self, v: ReviewVerdict, review: &ReviewRequest, note: &str, done: WriteDone, cx: &mut Context<Self>) {
        let now = Date::now();
        let w = edit::verdict(v, review, note, &self.cowork.me, now);
        let (id, me) = (review.id.clone(), self.cowork.me.email.clone());
        self.write_cowork(
            w,
            Some(Arc::new(move |s: &mut CoworkSnapshot| {
                if let Some(r) = s.reviews.iter_mut().find(|r| r.id == id) {
                    r.set_verdict(v, &me);
                    r.updated = now;
                }
            })),
            Some(done),
            cx,
        );
    }

    /// CoworkStore.requestReview; `done` gets the new review's id.
    /// CoworkEdits.saveTeam: team.md, merged with whatever is at the tip.
    pub(super) fn save_team(&mut self, members: Vec<TeamMember>, done: WriteDone, cx: &mut Context<Self>) {
        let w = edit::save_team(&members, &self.cowork.snapshot.team);
        self.write_cowork(w, Some(Arc::new(move |s: &mut CoworkSnapshot| s.team = members.clone())), Some(done), cx);
    }

    pub(super) fn request_review(&mut self, draft: ReviewDraft, done: impl FnOnce(String) -> WriteDone, cx: &mut Context<Self>) {
        let (r, w) = edit::request_review(draft, &self.cowork.me.email, &self.cowork.snapshot, Date::now());
        let id = r.id.clone();
        // Shown at once so the list can switch to a filter that has it; gone again if the write fails.
        self.write_cowork(w, Some(Arc::new(move |s: &mut CoworkSnapshot| s.reviews.push(r.clone()))), Some(done(id)), cx);
    }
}

/// Authors of the loaded commits, one per email (RepoModel.updateKnownAuthors).
fn known_authors(repo: &git_cowork_core::git::Repo) -> Vec<(String, String)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for c in &repo.commits {
        if seen.insert(c.email.to_lowercase()) {
            out.push((c.author.clone(), c.email.clone()));
        }
    }
    out
}

/// Off with GIT_COWORK_NO_SYNC=1 (snapshots, tests); the Mac's coworkAutoSync.
/// Settings › Sync tasks automatically: the sync at start and once a minute.
/// Edits are pushed either way, like on the Mac.
pub fn auto_sync_enabled() -> bool {
    sync_enabled() && git_cowork_core::settings::current().cowork_auto_sync
}

pub fn sync_enabled() -> bool {
    std::env::var_os("GIT_COWORK_NO_SYNC").is_none()
}
