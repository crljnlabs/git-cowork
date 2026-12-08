//! SidebarCowork (SidebarItems.swift): what the sidebar's Tasks and Reviews
//! sections list for me.

use super::models::{CoworkSnapshot, CoworkTask, ReviewRequest, ReviewStatus, TaskStatus};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SidebarCowork {
    /// My open tasks: In Progress, In Review, To Do, Backlog, newest first within each.
    pub tasks: Vec<CoworkTask>,
    /// Open reviews where I'm asked and haven't answered.
    pub waiting: Vec<ReviewRequest>,
    /// My own open requests (minus any already in `waiting`).
    pub requested: Vec<ReviewRequest>,
    /// The Team section: everyone known (team.md plus commit authors), set by the caller.
    pub people: Vec<super::models::TeamMember>,
    /// My email, lowercased, to mark my own row.
    pub me: String,
}

impl SidebarCowork {
    pub fn new(snapshot: &CoworkSnapshot, me: &str) -> Self {
        let email = me.to_lowercase();
        if email.is_empty() {
            return Self::default();
        }
        let order = |s: TaskStatus| match s {
            TaskStatus::Doing => 0,
            TaskStatus::Review => 1,
            TaskStatus::Todo => 2,
            TaskStatus::Backlog => 3,
            TaskStatus::Done => 9,
        };
        let mut tasks: Vec<CoworkTask> = snapshot
            .tasks
            .iter()
            .filter(|t| t.assignee.as_deref().is_some_and(|a| a.to_lowercase() == email) && t.status != TaskStatus::Done)
            .cloned()
            .collect();
        tasks.sort_by(|a, b| order(a.status).cmp(&order(b.status)).then(b.updated.0.total_cmp(&a.updated.0)));
        let mut open: Vec<&ReviewRequest> = snapshot.reviews.iter().filter(|r| r.status == ReviewStatus::Open).collect();
        open.sort_by(|a, b| b.updated.0.total_cmp(&a.updated.0));
        let waiting: Vec<ReviewRequest> = open.iter().filter(|r| r.is_waiting(&email)).map(|r| (*r).clone()).collect();
        let requested = open
            .iter()
            .filter(|r| r.requester.to_lowercase() == email && !waiting.iter().any(|w| w.id == r.id))
            .map(|r| (*r).clone())
            .collect();
        Self { tasks, waiting, requested, people: Vec::new(), me: email }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cowork::Date;
    use crate::cowork::models::ReviewVerdict;
    use std::collections::BTreeMap;

    #[test]
    fn mine_in_order() {
        let d = |s: f64| Date::from_unix(s);
        let task = |id: &str, status, who: Option<&str>, at| {
            let mut t = CoworkTask::new(id, id, "x@x", d(0.), d(at));
            t.status = status;
            t.assignee = who.map(str::to_string);
            t
        };
        let mut snap = CoworkSnapshot::default();
        snap.tasks = vec![
            task("A", TaskStatus::Todo, Some("Me@x"), 5.),
            task("B", TaskStatus::Doing, Some("me@x"), 1.),
            task("C", TaskStatus::Done, Some("me@x"), 9.),
            task("D", TaskStatus::Todo, Some("me@x"), 7.),
            task("E", TaskStatus::Doing, Some("other@x"), 8.),
        ];
        let review = |id: &str, requester: &str, reviewers: &[(&str, ReviewVerdict)], at| {
            let r: BTreeMap<String, ReviewVerdict> = reviewers.iter().map(|(k, v)| (k.to_string(), *v)).collect();
            ReviewRequest::new(id, id, "b", "main", requester, r, d(0.), d(at))
        };
        snap.reviews = vec![
            review("R1", "o@x", &[("me@x", ReviewVerdict::Requested)], 1.),
            review("R2", "me@x", &[("o@x", ReviewVerdict::Approved)], 2.),
            review("R3", "o@x", &[("me@x", ReviewVerdict::Approved)], 3.),
        ];
        let s = SidebarCowork::new(&snap, "me@x");
        assert_eq!(s.tasks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["B", "D", "A"]);
        assert_eq!(s.waiting.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["R1"]);
        assert_eq!(s.requested.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["R2"]);
        assert_eq!(SidebarCowork::new(&snap, ""), SidebarCowork::default());
    }
}
