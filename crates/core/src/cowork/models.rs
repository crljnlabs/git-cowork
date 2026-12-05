//! The shared data on `refs/cowork/main` (CoworkModels.swift) and the rules
//! the app and the `git cowork` tool share about it (CoworkRules.swift).

use super::date::Date;
use super::front_matter::FrontMatterValue;
use super::text::eq_ignore_case;
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// Where things live on the cowork ref:
///
/// ```text
/// team.md                                 members (optional)
/// tasks/CW-a3f9.md                        one file per task
/// tasks/CW-a3f9/comments/<stamp>-<rnd>.md one file per comment
/// reviews/R-7k2p.md                       one file per review request
/// reviews/R-7k2p/comments/<stamp>-<rnd>.md
/// deleted/CW-a3f9.md                      a deleted shared task
/// ```
///
/// One file per thing and random ids mean two people rarely touch the same
/// file; when they do, `merge` merges field by field.
pub mod paths {
    pub const REF: &str = "refs/cowork/main";
    pub const TEAM: &str = "team.md";

    pub fn remote_ref(remote: &str) -> String {
        format!("refs/cowork/remotes/{remote}/main")
    }
    pub fn task(id: &str) -> String {
        format!("tasks/{id}.md")
    }
    /// Left where a task shared with other repositories was deleted, so
    /// their copies are deleted too instead of coming back (mirror).
    pub fn deleted_task(id: &str) -> String {
        format!("deleted/{id}.md")
    }
    pub fn review(id: &str) -> String {
        format!("reviews/{id}.md")
    }
    /// `parent` is "tasks/CW-a3f9" or "reviews/R-7k2p".
    pub fn comment(parent: &str, id: &str) -> String {
        format!("{parent}/comments/{id}.md")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TaskStatus {
    Backlog,
    Todo,
    Doing,
    Review,
    Done,
}

impl TaskStatus {
    /// Board columns, left to right.
    pub const ALL: [TaskStatus; 5] = [Self::Backlog, Self::Todo, Self::Doing, Self::Review, Self::Done];

    pub fn raw(self) -> &'static str {
        match self {
            Self::Backlog => "backlog",
            Self::Todo => "todo",
            Self::Doing => "doing",
            Self::Review => "review",
            Self::Done => "done",
        }
    }

    pub fn from_raw(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.raw() == s)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Backlog => "Backlog",
            Self::Todo => "To Do",
            Self::Doing => "In Progress",
            Self::Review => "In Review",
            Self::Done => "Done",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CoworkTask {
    pub id: String,
    pub title: String,
    pub status: TaskStatus,
    /// email
    pub assignee: Option<String>,
    pub labels: Vec<String>,
    pub branch: Option<String>,
    /// email of the creator
    pub author: String,
    pub created: Date,
    pub updated: Date,
    pub body: String,
    /// Order inside a board column; lower first. None means "by update time".
    pub rank: Option<f64>,
    /// The repositories (RepoId) the task belongs to when it's shared
    /// between several; empty for a task of this repository only.
    pub repos: Vec<String>,
    /// Header fields this version doesn't know, written back unchanged, so
    /// editing with an older version keeps what a newer one added.
    pub extra: BTreeMap<String, FrontMatterValue>,
}

impl CoworkTask {
    /// The Swift initializer's defaults: backlog, no assignee, labels,
    /// branch, body or rank.
    pub fn new(id: &str, title: &str, author: &str, created: Date, updated: Date) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            status: TaskStatus::Backlog,
            assignee: None,
            labels: Vec::new(),
            branch: None,
            author: author.into(),
            created,
            updated,
            body: String::new(),
            rank: None,
            repos: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    pub fn path(&self) -> String {
        paths::task(&self.id)
    }

    pub fn comment_parent(&self) -> String {
        format!("tasks/{}", self.id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReviewVerdict {
    Requested,
    Approved,
    ChangesRequested,
    Commented,
}

impl ReviewVerdict {
    pub const ALL: [ReviewVerdict; 4] = [Self::Requested, Self::Approved, Self::ChangesRequested, Self::Commented];

    pub fn raw(self) -> &'static str {
        match self {
            Self::Requested => "requested",
            Self::Approved => "approved",
            Self::ChangesRequested => "changes-requested",
            Self::Commented => "commented",
        }
    }

    pub fn from_raw(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.raw() == s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReviewStatus {
    Open,
    Closed,
}

impl ReviewStatus {
    pub fn raw(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
        }
    }

    pub fn from_raw(s: &str) -> Option<Self> {
        match s {
            "open" => Some(Self::Open),
            "closed" => Some(Self::Closed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReviewRequest {
    pub id: String,
    pub title: String,
    pub branch: String,
    pub base: String,
    /// email
    pub requester: String,
    /// reviewer email -> verdict
    pub reviewers: BTreeMap<String, ReviewVerdict>,
    pub status: ReviewStatus,
    pub task_id: Option<String>,
    pub created: Date,
    pub updated: Date,
    pub body: String,
    /// Header fields this version doesn't know, written back unchanged.
    pub extra: BTreeMap<String, FrontMatterValue>,
}

impl ReviewRequest {
    /// Open, no linked task, empty body (the Swift initializer's defaults).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: &str,
        title: &str,
        branch: &str,
        base: &str,
        requester: &str,
        reviewers: BTreeMap<String, ReviewVerdict>,
        created: Date,
        updated: Date,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            branch: branch.into(),
            base: base.into(),
            requester: requester.into(),
            reviewers,
            status: ReviewStatus::Open,
            task_id: None,
            created,
            updated,
            body: String::new(),
            extra: BTreeMap::new(),
        }
    }

    pub fn path(&self) -> String {
        paths::review(&self.id)
    }

    pub fn comment_parent(&self) -> String {
        format!("reviews/{}", self.id)
    }

    /// Approved by everyone asked / someone wants changes / still waiting.
    pub fn overall(&self) -> ReviewVerdict {
        let v: Vec<_> = self.reviewers.values().collect();
        if v.contains(&&ReviewVerdict::ChangesRequested) {
            return ReviewVerdict::ChangesRequested;
        }
        if !v.is_empty() && v.iter().all(|x| **x == ReviewVerdict::Approved) {
            return ReviewVerdict::Approved;
        }
        ReviewVerdict::Requested
    }

    /// Open, asked of `email`, and not answered yet. Only commenting doesn't
    /// count as an answer: the review still waits for an approval or changes.
    pub fn is_waiting(&self, email: &str) -> bool {
        let me = email.to_lowercase();
        if self.status != ReviewStatus::Open || me.is_empty() || self.requester.to_lowercase() == me {
            return false;
        }
        self.reviewers.iter().any(|(k, v)| {
            k.to_lowercase() == me && matches!(v, ReviewVerdict::Requested | ReviewVerdict::Commented)
        })
    }

    /// Records `email`'s verdict, reusing the key the requester wrote, whatever its case.
    pub fn set_verdict(&mut self, verdict: ReviewVerdict, email: &str) {
        let me = email.to_lowercase();
        let key = self.reviewers.keys().find(|k| k.to_lowercase() == me).cloned().unwrap_or(me);
        self.reviewers.insert(key, verdict);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CoworkComment {
    /// file name without .md
    pub id: String,
    /// "tasks/CW-a3f9"
    pub parent: String,
    /// email
    pub author: String,
    pub author_name: String,
    pub created: Date,
    pub body: String,
    /// Header fields this version doesn't know, written back unchanged.
    pub extra: BTreeMap<String, FrontMatterValue>,
}

impl CoworkComment {
    pub fn new(id: &str, parent: &str, author: &str, author_name: &str, created: Date, body: &str) -> Self {
        Self {
            id: id.into(),
            parent: parent.into(),
            author: author.into(),
            author_name: author_name.into(),
            created,
            body: body.into(),
            extra: BTreeMap::new(),
        }
    }

    pub fn path(&self) -> String {
        paths::comment(&self.parent, &self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TeamMember {
    pub handle: String,
    pub name: String,
    pub email: String,
}

impl TeamMember {
    pub fn new(handle: &str, name: &str, email: &str) -> Self {
        Self { handle: handle.into(), name: name.into(), email: email.into() }
    }

    /// Members are the same person by email, ignoring case.
    pub fn id(&self) -> String {
        self.email.to_lowercase()
    }
}

/// Everything on the cowork ref, decoded.
#[derive(Debug, Clone, Default)]
pub struct CoworkSnapshot {
    pub tasks: Vec<CoworkTask>,
    pub reviews: Vec<ReviewRequest>,
    /// parent ("tasks/CW-a3f9") -> comments, oldest first
    pub comments: BTreeMap<String, Vec<CoworkComment>>,
    pub team: Vec<TeamMember>,
    /// Shared tasks deleted here: id -> when (paths::deleted_task).
    pub deleted: BTreeMap<String, Date>,
}

impl CoworkSnapshot {
    /// The task with this id, ignoring case ("cw-a3f9" finds CW-a3f9).
    pub fn task(&self, id: &str) -> Option<&CoworkTask> {
        self.tasks.iter().find(|t| t.id == id).or_else(|| self.tasks.iter().find(|t| eq_ignore_case(&t.id, id)))
    }

    /// The review with this id, ignoring case.
    pub fn review(&self, id: &str) -> Option<&ReviewRequest> {
        self.reviews
            .iter()
            .find(|r| r.id == id)
            .or_else(|| self.reviews.iter().find(|r| eq_ignore_case(&r.id, id)))
    }

    /// Comments on a task or review ("tasks/CW-a3f9"), oldest first.
    pub fn comments_on(&self, parent: &str) -> &[CoworkComment] {
        self.comments.get(parent).map_or(&[], |c| c.as_slice())
    }
}

/// The order tasks are shown in: board columns and `git cowork list`.
pub mod task_order {
    use super::*;

    /// One column: ranked tasks first (lower rank on top), then unranked
    /// ones by most recent update. Done is always newest first.
    pub fn sorted_column(tasks: &[CoworkTask], status: TaskStatus) -> Vec<CoworkTask> {
        let mut out = tasks.to_vec();
        let newest_first = |a: &CoworkTask, b: &CoworkTask| {
            if a.updated != b.updated { b.updated.total_cmp(&a.updated) } else { a.id.cmp(&b.id) }
        };
        if status == TaskStatus::Done {
            out.sort_by(newest_first);
            return out;
        }
        out.sort_by(|a, b| match (a.rank, b.rank) {
            // `x != y` as in Swift; total_cmp only so a NaN can't break the sort.
            (Some(x), Some(y)) if x != y => x.partial_cmp(&y).unwrap_or_else(|| x.total_cmp(&y)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            _ => newest_first(a, b),
        });
        out
    }

    /// All tasks, column by column (backlog, to do, … done), each in board order.
    pub fn sorted(tasks: &[CoworkTask]) -> Vec<CoworkTask> {
        TaskStatus::ALL
            .into_iter()
            .flat_map(|s| {
                let column: Vec<CoworkTask> = tasks.iter().filter(|t| t.status == s).cloned().collect();
                sorted_column(&column, s)
            })
            .collect()
    }
}
