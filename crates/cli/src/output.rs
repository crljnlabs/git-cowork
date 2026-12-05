//! Text and JSON output (Output.swift). JSON is for agents and scripts:
//! stable keys, ISO-8601 dates, one object or array per command.

use crate::json::{Json, object};
use git_cowork_core::cowork::{CoworkComment, CoworkTask, Date, InboxItem, InboxKind, ReviewRequest, ReviewStatus, ReviewVerdict, codec};
use std::io::Write;

/// `print`: one line on stdout. A closed pipe (`| head`) isn't an error.
pub fn say(s: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{s}");
}

pub fn json(value: Json) {
    say(&value.pretty());
}

pub fn date(d: Date) -> String {
    codec::string(d)
}

pub fn task(t: &CoworkTask, comments: &[CoworkComment]) -> Json {
    let mut o = object([
        ("id", t.id.as_str().into()),
        ("title", t.title.as_str().into()),
        ("status", t.status.raw().into()),
        ("labels", Json::Array(t.labels.iter().map(|l| l.as_str().into()).collect())),
        ("author", t.author.as_str().into()),
        ("created", date(t.created).into()),
        ("updated", date(t.updated).into()),
        ("body", t.body.as_str().into()),
        ("assignee", t.assignee.clone().into()),
        ("branch", t.branch.clone().into()),
    ]);
    if !comments.is_empty() {
        o.insert("comments".into(), Json::Array(comments.iter().map(comment).collect()));
    }
    Json::Object(o)
}

pub fn review(r: &ReviewRequest, comments: &[CoworkComment]) -> Json {
    let reviewers = r.reviewers.iter().map(|(k, v)| (k.clone(), Json::from(v.raw()))).collect();
    let mut o = object([
        ("id", r.id.as_str().into()),
        ("title", r.title.as_str().into()),
        ("branch", r.branch.as_str().into()),
        ("base", r.base.as_str().into()),
        ("requester", r.requester.as_str().into()),
        ("state", r.status.raw().into()),
        ("overall", r.overall().raw().into()),
        ("reviewers", Json::Object(reviewers)),
        ("created", date(r.created).into()),
        ("updated", date(r.updated).into()),
        ("body", r.body.as_str().into()),
        ("task", r.task_id.clone().into()),
    ]);
    if !comments.is_empty() {
        o.insert("comments".into(), Json::Array(comments.iter().map(comment).collect()));
    }
    Json::Object(o)
}

pub fn comment(c: &CoworkComment) -> Json {
    Json::Object(object([
        ("id", c.id.as_str().into()),
        ("author", c.author.as_str().into()),
        ("name", c.author_name.as_str().into()),
        ("created", date(c.created).into()),
        ("body", c.body.as_str().into()),
    ]))
}

/// The Swift `InboxItem.Kind` raw values.
pub fn inbox_kind(k: InboxKind) -> &'static str {
    match k {
        InboxKind::Assigned => "assigned",
        InboxKind::ReviewRequested => "reviewRequested",
        InboxKind::ReviewVerdict => "reviewVerdict",
        InboxKind::Mention => "mention",
        InboxKind::Comment => "comment",
    }
}

pub fn inbox(i: &InboxItem) -> Json {
    Json::Object(object([
        ("id", i.id.as_str().into()),
        ("kind", inbox_kind(i.kind).into()),
        ("actor", i.actor.as_str().into()),
        ("date", date(i.date).into()),
        ("title", i.title.as_str().into()),
        ("detail", i.detail.as_str().into()),
        ("target", i.target.as_str().into()),
    ]))
}

// MARK: Text

pub fn pad(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count >= n { s.to_string() } else { format!("{s}{}", " ".repeat(n - count)) }
}

pub fn task_line(t: &CoworkTask) -> String {
    let mut line = format!("{}  {}  {}  {}", pad(&t.id, 8), pad(t.status.raw(), 7), pad(&who(t.assignee.as_deref()), 14), t.title);
    if !t.labels.is_empty() {
        line += &format!("  [{}]", t.labels.join(", "));
    }
    if let Some(b) = &t.branch {
        line += &format!("  ({b})");
    }
    line
}

pub fn review_line(r: &ReviewRequest) -> String {
    let done = r.reviewers.values().filter(|v| **v == ReviewVerdict::Approved).count();
    let state = if r.status == ReviewStatus::Closed { "closed" } else { r.overall().raw() };
    format!("{}  {}  {} → {}  {}/{}  {}", pad(&r.id, 7), pad(state, 17), r.branch, r.base, done, r.reviewers.len(), r.title)
}

/// "anna" for anna@x.com, "-" for nobody.
pub fn who(email: Option<&str>) -> String {
    match email {
        Some(e) if !e.is_empty() => e.split('@').find(|s| !s.is_empty()).unwrap_or(e).to_string(),
        _ => "-".into(),
    }
}

pub fn show_task(t: &CoworkTask, comments: &[CoworkComment]) {
    say(&format!("{}  {}", t.id, t.title));
    say(&format!("status:   {}", t.status.raw()));
    say(&format!("assignee: {}", t.assignee.as_deref().unwrap_or("-")));
    if !t.labels.is_empty() {
        say(&format!("labels:   {}", t.labels.join(", ")));
    }
    say(&format!("branch:   {}", t.branch.as_deref().unwrap_or("-")));
    say(&format!("created:  {} by {}", date(t.created), t.author));
    if !t.body.is_empty() {
        say(&format!("\n{}", t.body));
    }
    show_comments(comments);
}

pub fn show_review(r: &ReviewRequest, comments: &[CoworkComment]) {
    say(&format!("{}  {}", r.id, r.title));
    say(&format!("branch:   {} → {}", r.branch, r.base));
    say(&format!("state:    {}, {}", r.status.raw(), r.overall().raw()));
    say(&format!("by:       {}", r.requester));
    // BTreeMap: sorted by email, as in Swift.
    for (who, v) in &r.reviewers {
        say(&format!("reviewer: {who}  {}", v.raw()));
    }
    if let Some(t) = &r.task_id {
        say(&format!("task:     {t}"));
    }
    if !r.body.is_empty() {
        say(&format!("\n{}", r.body));
    }
    show_comments(comments);
}

fn show_comments(comments: &[CoworkComment]) {
    if comments.is_empty() {
        return;
    }
    say("\ncomments:");
    for c in comments {
        say(&format!("- {} ({}):", c.author_name, date(c.created)));
        for line in c.body.split('\n') {
            say(&format!("  {line}"));
        }
    }
}
