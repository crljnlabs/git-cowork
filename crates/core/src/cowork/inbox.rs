//! What teammates did that concerns me (CoworkInbox.swift), and @mentions
//! in task bodies and comments (Mentions.swift).

use super::date::Date;
use super::models::{CoworkSnapshot, CoworkTask, ReviewRequest, ReviewStatus, ReviewVerdict, TeamMember};
use super::text::{split_lines_omitting, split_omitting};
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InboxKind {
    /// a task was assigned to me
    Assigned,
    /// someone asked me to review
    ReviewRequested,
    /// a reviewer approved / asked for changes on my request
    ReviewVerdict,
    /// @me in a task or comment
    Mention,
    /// a comment on my task or review
    Comment,
}

/// Something a teammate did that concerns me.
#[derive(Debug, Clone, PartialEq)]
pub struct InboxItem {
    /// Stable key; also used to remember what was already seen.
    pub id: String,
    pub kind: InboxKind,
    /// email of who did it
    pub actor: String,
    pub date: Date,
    /// "Anna assigned you CW-a3f9"
    pub title: String,
    /// task title / comment excerpt
    pub detail: String,
    /// "tasks/CW-a3f9" or "reviews/R-7k2p"
    pub target: String,
}

/// Items for `me`, newest first. Things I did myself are never included.
/// `names` maps lowercased emails to display names (e.g. from git history).
pub fn items(me: &str, snap: &CoworkSnapshot, known_emails: &[String], names: &HashMap<String, String>) -> Vec<InboxItem> {
    let me = me.to_lowercase();
    let name = |email: &str| -> String {
        let lower = email.to_lowercase();
        if let Some(n) = names.get(&lower) {
            return n.clone();
        }
        if let Some(m) = snap.team.iter().find(|m| m.id() == lower) {
            return m.name.clone();
        }
        split_omitting(email, '@', usize::MAX).first().copied().unwrap_or(email).to_string()
    };
    let mut known: Vec<String> = known_emails.to_vec();
    known.push(me.clone());
    let mentions_me = |text: &str| emails(text, &snap.team, &known).contains(&me);
    let excerpt = |s: &str| -> String {
        let line = split_lines_omitting(s).first().copied().unwrap_or("");
        // Swift counts Characters (grapheme clusters); chars are close enough for a preview.
        if line.chars().count() > 120 {
            format!("{}…", line.chars().take(117).collect::<String>())
        } else {
            line.to_string()
        }
    };
    let item = |id: String, kind, actor: &str, date, title: String, detail: String, target: String| InboxItem {
        id,
        kind,
        actor: actor.to_string(),
        date,
        title,
        detail,
        target,
    };

    let mut out = Vec::new();
    let mut tasks_by_parent: HashMap<String, &CoworkTask> = HashMap::new();
    let mut reviews_by_parent: HashMap<String, &ReviewRequest> = HashMap::new();

    for t in &snap.tasks {
        tasks_by_parent.insert(t.comment_parent(), t);
        let author_is_me = t.author.to_lowercase() == me;
        if t.assignee.as_ref().map(|a| a.to_lowercase()) == Some(me.clone()) && !author_is_me {
            out.push(item(
                format!("assigned:{}", t.id),
                InboxKind::Assigned,
                &t.author,
                t.created,
                format!("{} assigned you {}", name(&t.author), t.id),
                t.title.clone(),
                t.comment_parent(),
            ));
        }
        if !author_is_me && mentions_me(&t.body) {
            out.push(item(
                format!("mention:{}", t.path()),
                InboxKind::Mention,
                &t.author,
                t.created,
                format!("{} mentioned you in {}", name(&t.author), t.id),
                t.title.clone(),
                t.comment_parent(),
            ));
        }
    }

    for r in &snap.reviews {
        reviews_by_parent.insert(r.comment_parent(), r);
        let requester_is_me = r.requester.to_lowercase() == me;
        if r.status == ReviewStatus::Open && r.reviewers.keys().any(|k| k.to_lowercase() == me) && !requester_is_me {
            out.push(item(
                format!("review:{}", r.id),
                InboxKind::ReviewRequested,
                &r.requester,
                r.created,
                format!("{} asked you to review {}", name(&r.requester), r.branch),
                r.title.clone(),
                r.comment_parent(),
            ));
        }
        if requester_is_me {
            for (reviewer, verdict) in &r.reviewers {
                if reviewer.to_lowercase() == me
                    || !matches!(verdict, ReviewVerdict::Approved | ReviewVerdict::ChangesRequested)
                {
                    continue;
                }
                let what = if *verdict == ReviewVerdict::Approved { "approved" } else { "requested changes on" };
                out.push(item(
                    format!("verdict:{}:{}:{}", r.id, reviewer, verdict.raw()),
                    InboxKind::ReviewVerdict,
                    reviewer,
                    r.updated,
                    format!("{} {} {}", name(reviewer), what, r.branch),
                    r.title.clone(),
                    r.comment_parent(),
                ));
            }
        }
    }

    for (parent, comments) in &snap.comments {
        let owner_task = tasks_by_parent.get(parent);
        let owner_review = reviews_by_parent.get(parent);
        let owner = owner_task
            .and_then(|t| t.assignee.clone().or_else(|| Some(t.author.clone())))
            .or_else(|| owner_review.map(|r| r.requester.clone()))
            .map(|e| e.to_lowercase());
        let label = owner_task
            .map(|t| t.id.clone())
            .or_else(|| owner_review.map(|r| r.branch.clone()))
            .unwrap_or_else(|| parent.clone());
        for c in comments.iter().filter(|c| c.author.to_lowercase() != me) {
            if mentions_me(&c.body) {
                out.push(item(
                    format!("mention:{}", c.path()),
                    InboxKind::Mention,
                    &c.author,
                    c.created,
                    format!("{} mentioned you on {}", name(&c.author), label),
                    excerpt(&c.body),
                    parent.clone(),
                ));
            } else if owner.as_deref() == Some(me.as_str()) {
                out.push(item(
                    format!("comment:{}", c.path()),
                    InboxKind::Comment,
                    &c.author,
                    c.created,
                    format!("{} commented on {}", name(&c.author), label),
                    excerpt(&c.body),
                    parent.clone(),
                ));
            }
        }
    }

    out.sort_by(|a, b| b.date.total_cmp(&a.date));
    out
}

fn is_handle_char(c: char) -> bool {
    c.is_alphabetic() || c.is_numeric() || c == '.' || c == '_'
}

/// Handles written as @name (letters, digits, . _ -), not part of an email address.
pub fn handles(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut result: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '@' && (i == 0 || !is_handle_char(chars[i - 1])) {
            let mut j = i + 1;
            while j < chars.len() && (is_handle_char(chars[j]) || chars[j] == '-') {
                j += 1;
            }
            let mut handle: String = chars[i + 1..j].iter().collect();
            // "@anna." at sentence end
            while handle.ends_with('.') || handle.ends_with('-') {
                handle.pop();
            }
            if !handle.is_empty() && !result.contains(&handle) {
                result.push(handle);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    result
}

/// Emails (lowercased) of the people mentioned. A handle matches a team
/// member's handle, or the part of a known email before the "@".
pub fn emails(text: &str, team: &[TeamMember], known_emails: &[String]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for h in handles(text).iter().map(|h| h.to_lowercase()) {
        if let Some(m) = team.iter().find(|m| m.handle.to_lowercase() == h) {
            out.insert(m.email.to_lowercase());
        } else if let Some(e) = known_emails.iter().find(|e| {
            let lower = e.to_lowercase();
            split_omitting(&lower, '@', usize::MAX).first().copied() == Some(h.as_str())
        }) {
            out.insert(e.to_lowercase());
        }
    }
    out
}
