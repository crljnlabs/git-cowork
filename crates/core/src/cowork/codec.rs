//! Converts between cowork files (path -> text) and models (CoworkCodec.swift).

use super::date::Date;
use super::front_matter::{self, FrontMatterDoc, FrontMatterValue};
use super::models::{CoworkComment, CoworkSnapshot, CoworkTask, ReviewRequest, ReviewStatus, ReviewVerdict, TaskStatus};
use super::models::{TeamMember, paths};
use super::text::{parse_double, split_lines_omitting, split_omitting, swift_double, trim_ws};
use super::Files;
use std::collections::{BTreeMap, HashSet};

// MARK: Dates

/// `CoworkCodec.date`
pub fn date(s: Option<&str>) -> Option<Date> {
    s.and_then(Date::parse_iso)
}

/// `CoworkCodec.string`
pub fn string(d: Date) -> String {
    d.iso()
}

// MARK: IDs

/// No look-alikes (no i, l, o, 0, 1).
const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";

/// A random number without a crate: std's per-process random hasher keys,
/// mixed with a counter and the clock.
fn random_u64() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
    h.finish()
}

fn random_chars(n: usize) -> String {
    (0..n).map(|_| ALPHABET[(random_u64() % ALPHABET.len() as u64) as usize] as char).collect()
}

/// "CW-a3f9". Random, so offline teammates don't collide like counters would.
pub fn new_id(prefix: &str, existing: &HashSet<String>, length: usize) -> String {
    loop {
        let id = format!("{prefix}{}", random_chars(length));
        if !existing.contains(&id) {
            return id;
        }
    }
}

/// Comment file name: sortable timestamp plus a random suffix.
pub fn new_comment_id(date: Date) -> String {
    format!("{}-{}", string(date).replace(':', "-"), random_chars(4))
}

// MARK: Decode

pub fn decode(files: &Files) -> CoworkSnapshot {
    let mut snap = CoworkSnapshot::default();
    for (path, text) in files {
        let parts = split_omitting(path, '/', usize::MAX);
        let md_stem = |s: &str| s.strip_suffix(".md").map(str::to_string);
        if parts.len() == 2 && parts[0] == "tasks" && parts[1].ends_with(".md") {
            if let Some(t) = decode_task(text, &md_stem(parts[1]).unwrap_or_default()) {
                snap.tasks.push(t);
            }
        } else if parts.len() == 2 && parts[0] == "reviews" && parts[1].ends_with(".md") {
            if let Some(r) = decode_review(text, &md_stem(parts[1]).unwrap_or_default()) {
                snap.reviews.push(r);
            }
        } else if parts.len() == 4 && parts[2] == "comments" && parts[3].ends_with(".md") {
            let parent = format!("{}/{}", parts[0], parts[1]);
            if let Some(c) = decode_comment(text, &md_stem(parts[3]).unwrap_or_default(), &parent) {
                snap.comments.entry(parent).or_default().push(c);
            }
        } else if parts.len() == 2 && parts[0] == "deleted" && parts[1].ends_with(".md") {
            if let Some(when) = date(front_matter::parse(text).get("deleted")) {
                snap.deleted.insert(md_stem(parts[1]).unwrap_or_default(), when);
            }
        } else if path == paths::TEAM {
            snap.team = decode_team(text);
        }
    }
    for list in snap.comments.values_mut() {
        list.sort_by(|a, b| a.created.total_cmp(&b.created).then_with(|| a.id.cmp(&b.id)));
    }
    snap
}

// Header fields each kind of file has; anything else is kept in `extra`.
const TASK_KEYS: &[&str] = &["id", "title", "status", "assignee", "labels", "branch", "author", "created", "updated", "rank", "repos"];
const REVIEW_KEYS: &[&str] = &["id", "title", "state", "branch", "base", "requester", "reviewers", "task", "created", "updated"];
const COMMENT_KEYS: &[&str] = &["author", "name", "created"];

fn extra(doc: &FrontMatterDoc, known: &[&str]) -> BTreeMap<String, FrontMatterValue> {
    doc.fields.iter().filter(|(k, _)| !known.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()
}

fn non_empty(s: Option<&str>) -> Option<String> {
    s.filter(|s| !s.is_empty()).map(str::to_string)
}

pub fn decode_task(text: &str, id: &str) -> Option<CoworkTask> {
    let doc = front_matter::parse(text);
    let title = doc.get("title")?;
    let created = date(doc.get("created")).unwrap_or(Date::DISTANT_PAST);
    Some(CoworkTask {
        id: doc.get("id").unwrap_or(id).to_string(),
        title: title.to_string(),
        status: TaskStatus::from_raw(doc.get("status").unwrap_or("")).unwrap_or(TaskStatus::Backlog),
        assignee: non_empty(doc.get("assignee")),
        labels: doc.list("labels"),
        branch: non_empty(doc.get("branch")),
        author: doc.get("author").unwrap_or("").to_string(),
        created,
        updated: date(doc.get("updated")).unwrap_or(created),
        body: doc.body.clone(),
        rank: doc.get("rank").and_then(parse_double),
        repos: doc.list("repos"),
        extra: extra(&doc, TASK_KEYS),
    })
}

pub fn decode_review(text: &str, id: &str) -> Option<ReviewRequest> {
    let doc = front_matter::parse(text);
    let branch = doc.get("branch")?;
    let mut reviewers: BTreeMap<String, ReviewVerdict> = BTreeMap::new();
    for item in doc.list("reviewers") {
        let kv = split_omitting(&item, '=', 1);
        // A bare "=" would crash the Mac app; skip it here.
        let Some(&key) = kv.first() else { continue };
        let verdict = if kv.len() == 2 {
            ReviewVerdict::from_raw(kv[1]).unwrap_or(ReviewVerdict::Requested)
        } else {
            ReviewVerdict::Requested
        };
        // The same person under two spellings ("Ben@x.com", "ben@x.com"):
        // keep one entry, preferring an actual verdict over "requested".
        let lower = key.to_lowercase();
        if let Some(existing) = reviewers.keys().find(|k| k.to_lowercase() == lower).cloned() {
            if verdict != ReviewVerdict::Requested {
                reviewers.remove(&existing);
                reviewers.insert(key.to_string(), verdict);
            }
        } else {
            reviewers.insert(key.to_string(), verdict);
        }
    }
    let created = date(doc.get("created")).unwrap_or(Date::DISTANT_PAST);
    Some(ReviewRequest {
        id: doc.get("id").unwrap_or(id).to_string(),
        title: doc.get("title").unwrap_or(branch).to_string(),
        branch: branch.to_string(),
        base: doc.get("base").unwrap_or("main").to_string(),
        requester: doc.get("requester").unwrap_or("").to_string(),
        reviewers,
        status: ReviewStatus::from_raw(doc.get("state").unwrap_or("")).unwrap_or(ReviewStatus::Open),
        task_id: non_empty(doc.get("task")),
        created,
        updated: date(doc.get("updated")).unwrap_or(created),
        body: doc.body.clone(),
        extra: extra(&doc, REVIEW_KEYS),
    })
}

pub fn decode_comment(text: &str, id: &str, parent: &str) -> Option<CoworkComment> {
    let doc = front_matter::parse(text);
    let author = doc.get("author")?;
    Some(CoworkComment {
        id: id.to_string(),
        parent: parent.to_string(),
        author: author.to_string(),
        author_name: doc.get("name").unwrap_or(author).to_string(),
        created: date(doc.get("created")).unwrap_or(Date::DISTANT_PAST),
        body: doc.body.clone(),
        extra: extra(&doc, COMMENT_KEYS),
    })
}

/// team.md: header-less list, one member per line: "- handle: Name <email>"
pub fn decode_team(text: &str) -> Vec<TeamMember> {
    split_lines_omitting(text)
        .into_iter()
        .filter_map(|line| {
            let l = trim_ws(line).strip_prefix("- ")?;
            let colon = l.find(':')?;
            let lt = l.rfind('<')?;
            let gt = l.rfind('>')?;
            // colon > lt would crash the Mac app; such a line is skipped here.
            if lt >= gt || colon > lt {
                return None;
            }
            Some(TeamMember {
                handle: trim_ws(&l[..colon]).to_string(),
                name: trim_ws(&l[colon + 1..lt]).to_string(),
                email: l[lt + 1..gt].to_string(),
            })
        })
        .collect()
}

// MARK: Encode

pub fn encode_task(t: &CoworkTask) -> String {
    let mut doc = FrontMatterDoc::new(t.extra.clone(), t.body.clone());
    doc.set("id", &t.id);
    doc.set("title", &t.title);
    doc.set("status", t.status.raw());
    doc.set("assignee", t.assignee.clone().unwrap_or_default());
    doc.set_list("labels", t.labels.clone());
    doc.set("branch", t.branch.clone().unwrap_or_default());
    doc.set("author", &t.author);
    doc.set("created", string(t.created));
    doc.set("updated", string(t.updated));
    if let Some(rank) = t.rank {
        doc.set("rank", swift_double(rank));
    }
    if !t.repos.is_empty() {
        doc.set_list("repos", t.repos.clone());
    }
    front_matter::serialize(&doc)
}

pub fn encode_review(r: &ReviewRequest) -> String {
    let mut doc = FrontMatterDoc::new(r.extra.clone(), r.body.clone());
    doc.set("id", &r.id);
    doc.set("title", &r.title);
    doc.set("state", r.status.raw());
    doc.set("branch", &r.branch);
    doc.set("base", &r.base);
    doc.set("requester", &r.requester);
    // BTreeMap keys are already sorted.
    doc.set_list("reviewers", r.reviewers.iter().map(|(k, v)| format!("{k}={}", v.raw())).collect());
    doc.set("task", r.task_id.clone().unwrap_or_default());
    doc.set("created", string(r.created));
    doc.set("updated", string(r.updated));
    front_matter::serialize(&doc)
}

pub fn encode_comment(c: &CoworkComment) -> String {
    let mut doc = FrontMatterDoc::new(c.extra.clone(), c.body.clone());
    doc.set("author", &c.author);
    doc.set("name", &c.author_name);
    doc.set("created", string(c.created));
    front_matter::serialize(&doc)
}

pub fn encode_deleted(at: Date, by: &str) -> String {
    let mut doc = FrontMatterDoc::default();
    doc.set("deleted", string(at));
    doc.set("by", by);
    front_matter::serialize(&doc)
}

pub fn encode_team(members: &[TeamMember]) -> String {
    let mut sorted = members.to_vec();
    sorted.sort_by(|a, b| a.handle.cmp(&b.handle));
    let lines: Vec<String> = sorted.iter().map(|m| format!("- {}: {} <{}>", m.handle, m.name, m.email)).collect();
    format!("# Team\n\n{}\n", lines.join("\n"))
}
