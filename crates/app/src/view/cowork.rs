//! CoworkStore.swift, CoworkEdits.swift and CoworkSync.swift: the tasks and
//! reviews on `refs/cowork/main` as the window sees them. Edits show up at
//! once (optimistic) and are written as commits in the background, one at a
//! time; after each write the ref is synced with the remote.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::*;

use git_cowork_core::cowork::edit::{self, CoworkWrite, TaskChange, TaskDraft};
use git_cowork_core::cowork::models::{CoworkComment, CoworkSnapshot, CoworkTask, TaskStatus, TeamMember};
use git_cowork_core::cowork::{self, CoworkRepo, Date};

use super::HistoryView;

/// What the board and the task panel show (RepoModel.coworkSelection).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CoworkSelection {
    Task(String),
    Review(String),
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
    /// Writes and syncs take this in the background, so they run one at a time.
    lock: Arc<Mutex<()>>,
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
            lock: Arc::new(Mutex::new(())),
            reload_task: None,
            sync_task: None,
            timer: None,
        }
    }

    pub fn task(&self, id: &str) -> Option<&CoworkTask> {
        self.snapshot.task(id)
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
    pub(super) fn start_cowork(&mut self, cx: &mut Context<Self>) {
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
                if std::env::var_os("GIT_COWORK_NO_SYNC").is_none() {
                    this.sync_cowork(cx);
                    this.start_cowork_timer(cx);
                }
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
                if due {
                    this.update(cx, |this, cx| this.sync_cowork(cx)).ok();
                }
            }
        }));
    }

    /// Re-reads the local ref if it moved (or always with `force`); edits
    /// still being written are applied on top.
    pub(super) fn reload_cowork(&mut self, force: bool, cx: &mut Context<Self>) {
        let repo = self.cowork.repo.clone();
        let lock = self.cowork.lock.clone();
        let known = self.cowork.tip.clone();
        let loaded = self.cowork.loaded;
        self.cowork.reload_task = Some(cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move {
                    let _guard = lock.lock();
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
                    this.cowork.snapshot = snap;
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
        let lock = self.cowork.lock.clone();
        cx.notify();
        self.cowork.sync_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let _guard = lock.lock();
                    repo.sync(&remote)
                })
                .await;
            this.update(cx, |this, cx| {
                this.cowork.syncing = false;
                this.cowork.last_sync = Some(Instant::now());
                this.cowork.sync_error = match result {
                    Ok(true) => None,
                    Ok(false) => Some("Couldn't push cowork changes: the remote kept moving. Will retry.".into()),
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

    /// CoworkStore.write: shows `optimistic` at once, writes the commit in the
    /// background, reloads, then syncs.
    pub(super) fn write_cowork(
        &mut self,
        w: CoworkWrite,
        optimistic: Option<Arc<dyn Fn(&mut CoworkSnapshot) + Send + Sync>>,
        cx: &mut Context<Self>,
    ) {
        self.cowork.next_token += 1;
        let token = self.cowork.next_token;
        if let Some(change) = optimistic {
            change(&mut self.cowork.snapshot);
            self.cowork.pending.push(Pending { token, change });
        }
        let repo = self.cowork.repo.clone();
        let lock = self.cowork.lock.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let _guard = lock.lock();
                    repo.apply(&w)
                })
                .await;
            this.update(cx, |this, cx| {
                this.cowork.pending.retain(|p| p.token != token);
                if let Err(e) = &result {
                    this.cowork.sync_error = Some(e.0.clone());
                }
                this.reload_cowork(true, cx);
                if result.is_ok() && std::env::var_os("GIT_COWORK_NO_SYNC").is_none() {
                    this.schedule_cowork_push(cx);
                }
            })
            .ok();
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

    // ------------------------------------------------------------ edits (CoworkEdits.swift)

    pub(super) fn create_task(&mut self, draft: TaskDraft, cx: &mut Context<Self>) -> String {
        let (t, w) = edit::new_task(draft, &self.cowork.me.email, &self.cowork.snapshot, Date::now());
        let id = t.id.clone();
        self.write_cowork(w, Some(Arc::new(move |s: &mut CoworkSnapshot| s.tasks.push(t.clone()))), cx);
        id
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
            cx,
        );
    }

    pub(super) fn delete_task(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(t) = self.cowork.task(id).cloned() else { return };
        let comments = self.cowork.comments_on(&t.comment_parent()).to_vec();
        let w = edit::delete_task(&t, &comments, &self.cowork.me.email, Date::now());
        let id = t.id.clone();
        self.write_cowork(w, Some(Arc::new(move |s: &mut CoworkSnapshot| s.tasks.retain(|t| t.id != id))), cx);
    }

    pub(super) fn add_comment(&mut self, parent: &str, body: &str, cx: &mut Context<Self>) {
        let (c, w) = edit::comment(parent, body, &self.cowork.me, Date::now());
        let parent = parent.to_string();
        self.write_cowork(
            w,
            Some(Arc::new(move |s: &mut CoworkSnapshot| s.comments.entry(parent.clone()).or_default().push(c.clone()))),
            cx,
        );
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
