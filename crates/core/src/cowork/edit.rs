//! The edits the app and the `git cowork` tool make, in one place, so both
//! write task, review and comment files exactly the same way (CoworkEdit.swift).

use super::codec;
use super::date::Date;
use super::merge;
use super::models::{CoworkComment, CoworkSnapshot, CoworkTask, ReviewRequest, ReviewVerdict, TaskStatus, TeamMember, paths};
use super::text::trim_ws_nl;
use super::{Changes, Files};
use std::collections::{BTreeMap, HashSet};

pub type BuildFn = Box<dyn Fn(&Files) -> Changes + Send + Sync>;
/// A change to one task, applied to the task as stored at the tip.
pub type TaskChange = Box<dyn Fn(&mut CoworkTask) + Send + Sync>;

/// One commit's worth of changes to the cowork ref. `build` gets the stored
/// content of `paths` at the tip it's written on and returns the changes
/// (path -> new content; None removes). It may run more than once, when
/// another writer moved the ref meanwhile. See `CoworkRepo::apply`.
pub struct CoworkWrite {
    pub paths: Vec<String>,
    pub message: String,
    pub build: BuildFn,
}

impl CoworkWrite {
    pub fn new(paths: Vec<String>, message: impl Into<String>, build: impl Fn(&Files) -> Changes + Send + Sync + 'static) -> Self {
        Self { paths, message: message.into(), build: Box::new(build) }
    }

    /// Fixed changes that don't depend on what's stored.
    fn fixed(message: impl Into<String>, changes: Changes) -> Self {
        Self::new(Vec::new(), message, move |_| changes.clone())
    }
}

/// What a new task starts with (the Swift parameters with defaults).
#[derive(Debug, Clone)]
pub struct TaskDraft {
    pub title: String,
    pub status: TaskStatus,
    pub assignee: Option<String>,
    pub labels: Vec<String>,
    pub body: String,
}

impl TaskDraft {
    pub fn new(title: &str) -> Self {
        Self { title: title.into(), status: TaskStatus::Backlog, assignee: None, labels: Vec::new(), body: String::new() }
    }
}

/// A new task at the top of its column.
pub fn new_task(draft: TaskDraft, author: &str, snapshot: &CoworkSnapshot, now: Date) -> (CoworkTask, CoworkWrite) {
    let existing: HashSet<String> = snapshot.tasks.iter().map(|t| t.id.clone()).collect();
    let id = codec::new_id("CW-", &existing, 4);
    let top = snapshot.tasks.iter().filter(|t| t.status == draft.status).filter_map(|t| t.rank).reduce(f64::min);
    let mut t = CoworkTask::new(&id, &draft.title, author, now, now);
    t.status = draft.status;
    t.assignee = draft.assignee;
    t.labels = draft.labels;
    t.body = draft.body;
    t.rank = Some(top.unwrap_or(0.0) - 1.0);
    let write = CoworkWrite::fixed(format!("Create {id}: {}", draft.title), Changes::from([(t.path(), Some(codec::encode_task(&t)))]));
    (t, write)
}

/// Changes tasks as stored at the tip, so fields changed meanwhile by
/// someone else are kept. Deleted tasks stay deleted; unchanged ones aren't written.
pub fn update_tasks(edits: Vec<(String, TaskChange)>, message: &str, now: Date) -> CoworkWrite {
    let task_paths = edits.iter().map(|(id, _)| paths::task(id)).collect();
    CoworkWrite::new(task_paths, message, move |current| {
        let mut changes = Changes::new();
        for (id, change) in &edits {
            let path = paths::task(id);
            let Some(mut t) = current.get(&path).and_then(|text| codec::decode_task(text, id)) else { continue };
            let before = t.clone();
            change(&mut t);
            if t == before {
                continue;
            }
            t.updated = now;
            changes.insert(path, Some(codec::encode_task(&t)));
        }
        changes
    })
}

/// One task edit, the common case of `update_tasks`.
pub fn update_task(id: &str, message: &str, now: Date, change: impl Fn(&mut CoworkTask) + Send + Sync + 'static) -> CoworkWrite {
    update_tasks(vec![(id.to_string(), Box::new(change))], message, now)
}

/// Copies of shared tasks brought in step (`mirror::changes` for this repository).
pub fn mirror(files: Changes) -> CoworkWrite {
    CoworkWrite::fixed("Sync shared tasks", files)
}

/// A task shared with other repositories leaves a marker, so their
/// copies are deleted too (mirror).
pub fn delete_task(t: &CoworkTask, comments: &[CoworkComment], me: &str, now: Date) -> CoworkWrite {
    let mut changes = Changes::from([(t.path(), None)]);
    for c in comments {
        changes.insert(c.path(), None);
    }
    if !t.repos.is_empty() {
        changes.insert(paths::deleted_task(&t.id), Some(codec::encode_deleted(now, me)));
    }
    CoworkWrite::fixed(format!("Delete {}", t.id), changes)
}

/// `parent` is "tasks/CW-a3f9" or "reviews/R-7k2p".
pub fn comment(parent: &str, body: &str, me: &TeamMember, now: Date) -> (CoworkComment, CoworkWrite) {
    let c = CoworkComment::new(&codec::new_comment_id(now), parent, &me.email, &me.name, now, body);
    let write = CoworkWrite::fixed(format!("Comment on {parent}"), Changes::from([(c.path(), Some(codec::encode_comment(&c)))]));
    (c, write)
}

/// What a review request starts with.
#[derive(Debug, Clone)]
pub struct ReviewDraft {
    pub branch: String,
    pub base: String,
    pub title: String,
    pub reviewers: Vec<String>,
    pub body: String,
    pub task_id: Option<String>,
}

/// A review request; a linked task moves to In Review.
pub fn request_review(draft: ReviewDraft, requester: &str, snapshot: &CoworkSnapshot, now: Date) -> (ReviewRequest, CoworkWrite) {
    let existing: HashSet<String> = snapshot.reviews.iter().map(|r| r.id.clone()).collect();
    let id = codec::new_id("R-", &existing, 4);
    let reviewers: BTreeMap<String, ReviewVerdict> =
        draft.reviewers.iter().map(|r| (r.to_lowercase(), ReviewVerdict::Requested)).collect();
    let mut r = ReviewRequest::new(&id, &draft.title, &draft.branch, &draft.base, requester, reviewers, now, now);
    r.task_id = draft.task_id.clone();
    r.body = draft.body;
    let text = codec::encode_review(&r);
    let review_path = r.path();
    let task_id = draft.task_id;
    let read = task_id.iter().map(|t| paths::task(t)).collect();
    let write = CoworkWrite::new(read, format!("Request review of {}", draft.branch), move |current| {
        let mut changes = Changes::from([(review_path.clone(), Some(text.clone()))]);
        if let Some(task_id) = &task_id {
            let stored = current.get(&paths::task(task_id)).and_then(|s| codec::decode_task(s, task_id));
            if let Some(mut t) = stored.filter(|t| t.status != TaskStatus::Review && t.status != TaskStatus::Done) {
                t.status = TaskStatus::Review;
                t.updated = now;
                changes.insert(t.path(), Some(codec::encode_task(&t)));
            }
        }
        changes
    });
    (r, write)
}

/// Changes one review as stored at the tip. `extra` is written alongside (e.g. a comment).
pub fn update_review(
    id: &str,
    extra: Changes,
    message: Option<&str>,
    now: Date,
    change: impl Fn(&mut ReviewRequest) + Send + Sync + 'static,
) -> CoworkWrite {
    let path = paths::review(id);
    let id = id.to_string();
    let message = message.map(str::to_string).unwrap_or_else(|| format!("Update review {id}"));
    CoworkWrite::new(vec![path.clone()], message, move |current| {
        let Some(mut r) = current.get(&path).and_then(|text| codec::decode_review(text, &id)) else {
            return Changes::new();
        };
        let before = r.clone();
        change(&mut r);
        let mut changes = extra.clone();
        if r != before {
            r.updated = now;
            changes.insert(path.clone(), Some(codec::encode_review(&r)));
        }
        changes
    })
}

/// My verdict on a review, with an optional comment.
pub fn verdict(verdict: ReviewVerdict, review: &ReviewRequest, comment_text: &str, me: &TeamMember, now: Date) -> CoworkWrite {
    let extra = if trim_ws_nl(comment_text).is_empty() {
        Changes::new()
    } else {
        (comment(&review.comment_parent(), comment_text, me, now).1.build)(&Files::new())
    };
    let my_email = me.email.clone();
    let message = format!("{} {}", verdict.raw(), review.branch);
    update_review(&review.id, extra, Some(&message), now, move |r| r.set_verdict(verdict, &my_email))
}

/// What starting a task changes: links `branch`, moves a backlog or to-do
/// task to the top of In Progress, and assigns it to `me` if nobody has it.
/// `snapshot` gives the current top of In Progress.
pub fn started_change(branch: &str, me: &str, snapshot: &CoworkSnapshot) -> TaskChange {
    let top = snapshot.tasks.iter().filter(|t| t.status == TaskStatus::Doing).filter_map(|t| t.rank).reduce(f64::min);
    let (branch, me) = (branch.to_string(), me.to_string());
    Box::new(move |t: &mut CoworkTask| {
        t.branch = Some(branch.clone());
        if matches!(t.status, TaskStatus::Backlog | TaskStatus::Todo) {
            t.status = TaskStatus::Doing;
            t.rank = Some(top.unwrap_or(0.0) - 1.0);
        }
        if t.assignee.is_none() && !me.is_empty() {
            t.assignee = Some(me.clone());
        }
    })
}

/// Starting a task (see `started_change`), written like any task update.
pub fn mark_started(id: &str, branch: &str, me: &str, snapshot: &CoworkSnapshot, now: Date) -> CoworkWrite {
    update_tasks(vec![(id.to_string(), started_change(branch, me, snapshot))], &format!("Start {id}"), now)
}

/// The team list, merged with whatever is stored at the tip, so members
/// someone else added or removed meanwhile stay that way.
pub fn save_team(members: &[TeamMember], previous: &[TeamMember]) -> CoworkWrite {
    let base = codec::encode_team(previous);
    let ours = codec::encode_team(members);
    CoworkWrite::new(vec![paths::TEAM.to_string()], "Update team", move |current| {
        let theirs = current.get(paths::TEAM).unwrap_or(&base);
        let merged = merge::merge_file(paths::TEAM, Some(&base), Some(&ours), Some(theirs));
        Changes::from([(paths::TEAM.to_string(), Some(merged.unwrap_or_else(|| ours.clone())))])
    })
}
