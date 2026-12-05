//! Ports of Tests/GitCoworkCoreTests/CoworkTests.swift, CoworkMirrorTests.swift
//! and the cowork suites of SharedRulesTests.swift (ReviewRuleTests,
//! TaskOrderTests), same cases and expected strings.

use super::*;
use std::collections::{BTreeMap, BTreeSet, HashSet};

fn d(secs: f64) -> Date {
    Date::from_unix(secs)
}

fn reviewers(list: &[(&str, ReviewVerdict)]) -> BTreeMap<String, ReviewVerdict> {
    list.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

// MARK: FrontMatterTests

#[test]
fn front_matter_round_trip_tricky_values() {
    let mut doc = FrontMatterDoc::new(BTreeMap::new(), "Line one\n\n---\nnot a header");
    doc.set("title", "Fix: login, \"quotes\" and [brackets]");
    doc.set("empty", "");
    doc.set("lead", "  spaced");
    doc.set_list("labels", ["backend", "needs design", "a,b", "x]y", "\"q\""].map(String::from).to_vec());
    let text = front_matter::serialize(&doc);
    let back = front_matter::parse(&text);
    assert_eq!(back.get("title"), doc.get("title"));
    assert_eq!(back.get("empty"), Some(""));
    assert_eq!(back.get("lead"), Some("  spaced"));
    assert_eq!(back.list("labels"), doc.list("labels"));
    assert_eq!(back.body, doc.body);
}

#[test]
fn front_matter_no_header_is_all_body() {
    let doc = front_matter::parse("just text");
    assert!(doc.fields.is_empty() && doc.body == "just text");
}

// MARK: CodecTests

const D1: f64 = 1_700_000_000.0;

#[test]
fn codec_task_round_trip() {
    let mut t = CoworkTask::new("CW-ab12", "Cache sessions", "ben@x.com", d(D1), d(D1 + 60.0));
    t.status = TaskStatus::Doing;
    t.assignee = Some("anna@x.com".into());
    t.labels = vec!["backend".into()];
    t.branch = Some("feat/cache".into());
    t.body = "Body @anna".into();
    t.rank = Some(2.5);
    let back = codec::decode_task(&codec::encode_task(&t), "ignored");
    assert_eq!(back, Some(t));
}

#[test]
fn codec_review_round_trip_and_overall() {
    let mut r = ReviewRequest::new(
        "R-1",
        "Login cache",
        "feat/x",
        "main",
        "a@x",
        reviewers(&[("b@x", ReviewVerdict::Requested), ("c@x", ReviewVerdict::Approved)]),
        d(D1),
        d(D1),
    );
    let back = codec::decode_review(&codec::encode_review(&r), "R-1");
    assert_eq!(back.as_ref(), Some(&r));
    assert_eq!(r.overall(), ReviewVerdict::Requested);
    r.reviewers.insert("b@x".into(), ReviewVerdict::Approved);
    assert_eq!(r.overall(), ReviewVerdict::Approved);
    r.reviewers.insert("c@x".into(), ReviewVerdict::ChangesRequested);
    assert_eq!(r.overall(), ReviewVerdict::ChangesRequested);
}

#[test]
fn codec_decode_tree() {
    let c = CoworkComment::new("2026-01-01T00-00-00Z-abcd", "tasks/CW-1", "a@x", "Anna", d(D1), "hi");
    let files = Files::from([
        ("tasks/CW-1.md".into(), codec::encode_task(&CoworkTask::new("CW-1", "T", "a@x", d(D1), d(D1)))),
        (c.path(), codec::encode_comment(&c)),
        ("team.md".into(), codec::encode_team(&[TeamMember::new("anna", "Anna Berg", "anna@x.com")])),
        ("README.md".into(), "ignored".into()),
    ]);
    let snap = codec::decode(&files);
    assert_eq!(snap.tasks.len(), 1);
    assert_eq!(snap.comments["tasks/CW-1"].first(), Some(&c));
    assert_eq!(snap.team, vec![TeamMember::new("anna", "Anna Berg", "anna@x.com")]);
}

#[test]
fn codec_ids_are_unique() {
    let mut seen = HashSet::new();
    for _ in 0..200 {
        let id = codec::new_id("CW-", &seen, 4);
        seen.insert(id);
    }
    assert_eq!(seen.len(), 200);
}

// MARK: MergeTests

fn merge_task(edit: impl Fn(&mut CoworkTask)) -> String {
    let mut t = CoworkTask::new("CW-1", "Base", "a@x", d(D1), d(D1));
    t.status = TaskStatus::Todo;
    edit(&mut t);
    codec::encode_task(&t)
}

fn merged_task(base: &str, ours: &str, theirs: &str) -> CoworkTask {
    let text = merge::merge_file("tasks/CW-1.md", Some(base), Some(ours), Some(theirs)).unwrap();
    codec::decode_task(&text, "CW-1").unwrap()
}

#[test]
fn merge_different_fields_both_survive() {
    let base = merge_task(|_| {});
    let ours = merge_task(|t| {
        t.status = TaskStatus::Doing;
        t.updated = d(1_700_000_100.0);
    });
    let theirs = merge_task(|t| {
        t.assignee = Some("b@x".into());
        t.updated = d(1_700_000_050.0);
    });
    let merged = merged_task(&base, &ours, &theirs);
    assert_eq!(merged.status, TaskStatus::Doing);
    assert_eq!(merged.assignee.as_deref(), Some("b@x"));
    assert_eq!(merged.updated, d(1_700_000_100.0));
}

#[test]
fn merge_same_field_newer_wins() {
    let base = merge_task(|_| {});
    let ours = merge_task(|t| {
        t.title = "Ours".into();
        t.updated = d(1_700_000_010.0);
    });
    let theirs = merge_task(|t| {
        t.title = "Theirs".into();
        t.updated = d(1_700_000_020.0);
    });
    assert_eq!(merged_task(&base, &ours, &theirs).title, "Theirs");
}

#[test]
fn merge_concurrent_approvals_both_count() {
    let review = |rv: &[(&str, ReviewVerdict)], t: f64| {
        codec::encode_review(&ReviewRequest::new("R-1", "x", "b", "main", "a@x", reviewers(rv), d(D1), d(D1 + t)))
    };
    use ReviewVerdict::*;
    let base = review(&[("b@x", Requested), ("c@x", Requested)], 0.0);
    let ours = review(&[("b@x", Approved), ("c@x", Requested)], 10.0);
    let theirs = review(&[("b@x", Requested), ("c@x", Approved)], 20.0);
    let text = merge::merge_file("reviews/R-1.md", Some(&base), Some(&ours), Some(&theirs)).unwrap();
    let merged = codec::decode_review(&text, "R-1").unwrap();
    assert_eq!(merged.reviewers, reviewers(&[("b@x", Approved), ("c@x", Approved)]));
    assert_eq!(merged.overall(), Approved);
}

#[test]
fn merge_edit_beats_delete() {
    let base = merge_task(|_| {});
    let theirs = merge_task(|t| t.title = "Edited".into());
    assert_eq!(merge::merge_file("tasks/CW-1.md", Some(&base), None, Some(&theirs)), Some(theirs.clone()));
    assert_eq!(merge::merge_file("tasks/CW-1.md", Some(&base), Some(&base), None), None);
}

#[test]
fn merge_body_merges_like_a_field() {
    let base = merge_task(|_| {});
    let ours = merge_task(|t| t.body = "new body".into());
    let theirs = merge_task(|t| t.status = TaskStatus::Done);
    let merged = merged_task(&base, &ours, &theirs);
    assert!(merged.body == "new body" && merged.status == TaskStatus::Done);
}

fn handles_of(text: &str) -> BTreeSet<String> {
    codec::decode_team(text).into_iter().map(|m| m.handle).collect()
}

#[test]
fn merge_team_union() {
    let a = codec::encode_team(&[TeamMember::new("anna", "Anna", "anna@x")]);
    let b = codec::encode_team(&[TeamMember::new("ben", "Ben", "ben@x")]);
    let merged = merge::merge_file("team.md", None, Some(&a), Some(&b)).unwrap();
    assert_eq!(handles_of(&merged), BTreeSet::from(["anna".into(), "ben".into()]));
}

#[test]
fn merge_team_removal_survives_concurrent_add() {
    let x = TeamMember::new("x", "X", "x@x");
    let y = TeamMember::new("y", "Y", "y@x");
    let z = TeamMember::new("z", "Z", "z@x");
    let base = codec::encode_team(&[x.clone(), y.clone()]);
    let ours = codec::encode_team(std::slice::from_ref(&x)); // removed y
    let theirs = codec::encode_team(&[x, y, z]); // added z
    let merged = merge::merge_file("team.md", Some(&base), Some(&ours), Some(&theirs)).unwrap();
    assert_eq!(handles_of(&merged), BTreeSet::from(["x".into(), "z".into()]));
}

#[test]
fn merge_reviewer_keys_fold_case_insensitively() {
    let text = "---\nbranch: f\nreviewers: [Ben@X.com=requested, ben@x.com=approved]\n---\n";
    let r = codec::decode_review(text, "R-1").unwrap();
    assert!(r.reviewers.len() == 1 && r.overall() == ReviewVerdict::Approved);
}

// MARK: MentionTests

#[test]
fn mentions_find_handles_not_emails() {
    assert_eq!(inbox::handles("@anna can you check? cc @ben.ortiz. mail me at x@y.com"), ["anna", "ben.ortiz"]);
}

#[test]
fn mentions_resolve() {
    let team = [TeamMember::new("anna", "Anna", "Anna@x.com")];
    let e = inbox::emails("@anna @claude @nobody", &team, &["claude@agents.dev".to_string()]);
    assert_eq!(e, BTreeSet::from(["anna@x.com".into(), "claude@agents.dev".into()]));
}

// MARK: CoworkMirrorTests

const FE: &str = "github.com/org/frontend";
const BE: &str = "github.com/org/backend";
const OTHER: &str = "github.com/org/other";

fn t0() -> Date {
    codec::date(Some("2026-11-01T10:00:00Z")).unwrap()
}
fn t1() -> Date {
    codec::date(Some("2026-11-02T10:00:00Z")).unwrap()
}
fn t2() -> Date {
    codec::date(Some("2026-11-03T10:00:00Z")).unwrap()
}

fn mirror_task(title: &str, repos: &[&str], updated: Date, status: TaskStatus) -> CoworkTask {
    let mut t = CoworkTask::new("CW-ab12", title, "a@x.com", t0(), updated);
    t.status = status;
    t.repos = repos.iter().map(|r| r.to_string()).collect();
    t
}

fn shared(repos: &[&str], updated: Date) -> CoworkTask {
    mirror_task("Login", repos, updated, TaskStatus::Todo)
}

fn snap(tasks: Vec<CoworkTask>, comments: Vec<CoworkComment>, deleted: &[(&str, Date)]) -> CoworkSnapshot {
    let mut s = CoworkSnapshot { tasks, ..Default::default() };
    for c in comments {
        s.comments.entry(c.parent.clone()).or_default().push(c);
    }
    s.deleted = deleted.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    s
}

fn mirror_comment(id: &str) -> CoworkComment {
    CoworkComment::new(id, "tasks/CW-ab12", "a@x.com", "Anna", t0(), id)
}

fn repo(id: &str, s: CoworkSnapshot) -> MirrorRepo {
    MirrorRepo { id: id.into(), snapshot: s }
}

fn keys(c: Option<&Changes>) -> Vec<String> {
    c.map(|c| c.keys().cloned().collect()).unwrap_or_default()
}

#[test]
fn mirror_repo_ids() {
    assert_eq!(mirror::repo_id("git@github.com:Org/Frontend.git").as_deref(), Some("github.com/org/frontend"));
    assert_eq!(mirror::repo_id("https://github.com/org/frontend").as_deref(), Some("github.com/org/frontend"));
    assert_eq!(
        mirror::repo_id("ssh://git@gitlab.example.com:2222/group/sub/app.git").as_deref(),
        Some("gitlab.example.com/group/sub/app")
    );
    assert_eq!(mirror::repo_id("/tmp/x/../repos/App.git").as_deref(), Some("file:/tmp/repos/app"));
    assert_eq!(mirror::repo_id("relative/path"), None);
    assert_eq!(mirror::repo_name("github.com/org/frontend"), "frontend");
}

#[test]
fn mirror_repos_round_trip_and_only_when_set() {
    let t = shared(&[FE, BE], t0());
    assert_eq!(codec::decode_task(&codec::encode_task(&t), &t.id).map(|t| t.repos), Some(vec![FE.into(), BE.into()]));
    assert!(!codec::encode_task(&shared(&[], t0())).contains("repos"));
}

#[test]
fn mirror_added_repo_gets_a_copy_with_comments() {
    let a = repo(FE, snap(vec![shared(&[FE, BE], t1())], vec![mirror_comment("c1")], &[]));
    let b = repo(BE, snap(vec![], vec![], &[]));
    let out = mirror::changes(&[a, b], "");
    assert!(!out.contains_key(FE), "the newest copy needs nothing");
    assert_eq!(keys(out.get(BE)), ["tasks/CW-ab12.md", "tasks/CW-ab12/comments/c1.md"]);
    let text = out[BE]["tasks/CW-ab12.md"].clone().unwrap();
    assert_eq!(codec::decode_task(&text, "CW-ab12").map(|t| t.repos), Some(vec![FE.into(), BE.into()]));
}

#[test]
fn mirror_newest_edit_wins_both_ways() {
    let a = repo(FE, snap(vec![mirror_task("Old", &[FE, BE], t1(), TaskStatus::Todo)], vec![], &[]));
    let b = repo(BE, snap(vec![mirror_task("New", &[FE, BE], t2(), TaskStatus::Doing)], vec![], &[]));
    let out = mirror::changes(&[a, b.clone()], "");
    assert!(!out.contains_key(BE));
    let written = out.get(FE).and_then(|c| c.get("tasks/CW-ab12.md")).cloned().flatten();
    assert_eq!(codec::decode_task(&written.unwrap_or_default(), "CW-ab12").map(|t| t.title).as_deref(), Some("New"));
    // Running it again on the result changes nothing.
    let a2 = repo(FE, snap(vec![mirror_task("New", &[FE, BE], t2(), TaskStatus::Doing)], vec![], &[]));
    assert!(mirror::changes(&[a2, b], "").is_empty());
}

#[test]
fn mirror_comments_are_merged() {
    let a = repo(FE, snap(vec![shared(&[FE, BE], t1())], vec![mirror_comment("c1")], &[]));
    let b = repo(BE, snap(vec![shared(&[FE, BE], t1())], vec![mirror_comment("c2")], &[]));
    let out = mirror::changes(&[a, b], "");
    assert_eq!(keys(out.get(FE)), ["tasks/CW-ab12/comments/c2.md"]);
    assert_eq!(keys(out.get(BE)), ["tasks/CW-ab12/comments/c1.md"]);
}

#[test]
fn mirror_removed_repo_loses_its_copy() {
    let a = repo(FE, snap(vec![shared(&[FE], t2())], vec![], &[]));
    let b = repo(BE, snap(vec![shared(&[FE, BE], t1())], vec![mirror_comment("c1")], &[]));
    let out = mirror::changes(&[a, b], "");
    // Comments written in backend stay with the task in frontend.
    assert_eq!(keys(out.get(FE)), ["tasks/CW-ab12/comments/c1.md"]);
    assert_eq!(keys(out.get(BE)), ["tasks/CW-ab12.md", "tasks/CW-ab12/comments/c1.md"]);
    assert!(out[BE].values().all(|v| v.is_none()), "both deleted");
}

#[test]
fn mirror_emptied_list_keeps_the_task_where_it_was_edited() {
    let a = repo(FE, snap(vec![shared(&[], t2())], vec![], &[]));
    let b = repo(BE, snap(vec![shared(&[FE, BE], t1())], vec![], &[]));
    let out = mirror::changes(&[a, b], "");
    assert!(!out.contains_key(FE));
    assert_eq!(out[BE].get("tasks/CW-ab12.md"), Some(&None));
}

#[test]
fn mirror_deletion_spreads_unless_edited_later() {
    let b = repo(BE, snap(vec![shared(&[FE, BE], t1())], vec![mirror_comment("c1")], &[]));
    // Deleted in frontend after the last edit: deleted in backend too, with a marker.
    let deleted = repo(FE, snap(vec![], vec![], &[("CW-ab12", t2())]));
    let out = mirror::changes(&[deleted.clone(), b], "");
    assert!(!out.contains_key(FE));
    assert_eq!(out[BE].get("tasks/CW-ab12.md"), Some(&None));
    assert_eq!(out[BE].get("tasks/CW-ab12/comments/c1.md"), Some(&None));
    assert!(out[BE].contains_key("deleted/CW-ab12.md"));
    // Edited in backend after the delete: the edit wins and comes back.
    let edited = repo(BE, snap(vec![shared(&[FE, BE], t2().adding(60.0))], vec![], &[]));
    let back = mirror::changes(&[deleted, edited], "");
    assert!(back.get(FE).is_some_and(|c| c.contains_key("tasks/CW-ab12.md")));
    assert!(!back.contains_key(BE));
}

#[test]
fn mirror_repos_nobody_has_open_are_left_alone() {
    // Shared with "other" too, which isn't here: only the two present are touched.
    let a = repo(FE, snap(vec![shared(&[FE, BE, OTHER], t1())], vec![], &[]));
    let b = repo(BE, snap(vec![], vec![], &[]));
    let out = mirror::changes(&[a, b], "");
    assert_eq!(out.keys().cloned().collect::<Vec<_>>(), [BE]);
}

#[test]
fn mirror_tasks_of_one_repository_are_not_touched() {
    let mut plain = shared(&[], t1());
    plain.id = "CW-zz99".into();
    let a = repo(FE, snap(vec![plain], vec![], &[]));
    let b = repo(BE, snap(vec![], vec![], &[]));
    assert!(mirror::changes(&[a, b], "").is_empty());
}

// MARK: SharedRulesTests (cowork suites)

fn rule_task(id: &str, status: TaskStatus, rank: Option<f64>, updated: f64) -> CoworkTask {
    let mut t = CoworkTask::new(id, "Cache sessions", "a@x.com", d(D1), d(D1 + updated));
    t.status = status;
    t.rank = rank;
    t
}

fn rule_review(rv: &[(&str, ReviewVerdict)], requester: &str, status: ReviewStatus) -> ReviewRequest {
    let mut r = ReviewRequest::new("R-1", "T", "feat/x", "main", requester, reviewers(rv), d(D1), d(D1));
    r.status = status;
    r
}

#[test]
fn review_waiting_means_asked_and_unanswered() {
    use ReviewVerdict::*;
    let open = ReviewStatus::Open;
    assert!(rule_review(&[("ben@x.com", Requested)], "anna@x.com", open).is_waiting("Ben@x.com"));
    assert!(rule_review(&[("Ben@x.com", Commented)], "anna@x.com", open).is_waiting("ben@x.com"));
    assert!(!rule_review(&[("ben@x.com", Approved)], "anna@x.com", open).is_waiting("ben@x.com"));
    assert!(!rule_review(&[("ben@x.com", Requested)], "anna@x.com", ReviewStatus::Closed).is_waiting("ben@x.com"));
    assert!(!rule_review(&[("anna@x.com", Requested)], "anna@x.com", open).is_waiting("anna@x.com")); // own request
    assert!(!rule_review(&[("ben@x.com", Requested)], "anna@x.com", open).is_waiting(""));
}

#[test]
fn review_verdict_reuses_requesters_key() {
    let mut r = rule_review(&[("Ben@X.com", ReviewVerdict::Requested)], "anna@x.com", ReviewStatus::Open);
    r.set_verdict(ReviewVerdict::Approved, "ben@x.com");
    assert_eq!(r.reviewers, reviewers(&[("Ben@X.com", ReviewVerdict::Approved)]));
    r.set_verdict(ReviewVerdict::Commented, "Carl@x.com");
    assert_eq!(r.reviewers.get("carl@x.com"), Some(&ReviewVerdict::Commented));
}

#[test]
fn review_lookup_ignores_case() {
    let s = CoworkSnapshot {
        tasks: vec![rule_task("CW-a3f9", TaskStatus::Todo, None, 0.0)],
        reviews: vec![rule_review(&[], "anna@x.com", ReviewStatus::Open)],
        ..Default::default()
    };
    assert_eq!(s.task("cw-A3F9").map(|t| t.id.as_str()), Some("CW-a3f9"));
    assert_eq!(s.review("r-1").map(|r| r.id.as_str()), Some("R-1"));
    assert!(s.task("CW-zzzz").is_none());
}

fn ids(list: Vec<CoworkTask>) -> Vec<String> {
    list.into_iter().map(|t| t.id).collect()
}

#[test]
fn task_order_ranked_first_then_newest() {
    use TaskStatus::Todo;
    let list = [
        rule_task("a", Todo, None, 5.0),
        rule_task("b", Todo, Some(2.0), 0.0),
        rule_task("c", Todo, Some(1.0), 0.0),
        rule_task("d", Todo, None, 9.0),
    ];
    assert_eq!(ids(task_order::sorted_column(&list, Todo)), ["c", "b", "d", "a"]);
}

#[test]
fn task_order_done_is_newest_first() {
    use TaskStatus::Done;
    let list = [rule_task("a", Done, Some(1.0), 1.0), rule_task("b", Done, None, 5.0)];
    assert_eq!(ids(task_order::sorted_column(&list, Done)), ["b", "a"]);
}

#[test]
fn task_order_all_columns_in_board_order() {
    use TaskStatus::*;
    let list = [
        rule_task("d", Done, None, 0.0),
        rule_task("x", Doing, None, 0.0),
        rule_task("b", Backlog, None, 0.0),
        rule_task("t", Todo, Some(1.0), 0.0),
    ];
    assert_eq!(ids(task_order::sorted(&list)), ["b", "t", "x", "d"]);
}

// MARK: Format details beyond the Swift tests

#[test]
fn new_task_rank_is_written_like_swift() {
    let (t, w) = edit::new_task(TaskDraft::new("T"), "a@x", &CoworkSnapshot::default(), d(D1));
    assert_eq!(t.rank, Some(-1.0));
    let text = (w.build)(&Files::new())[&t.path()].clone().unwrap();
    assert!(text.contains("\nrank: -1.0\n"), "{text}");
    let mut with_rank = rule_task("CW-1", TaskStatus::Todo, Some(2.5), 0.0);
    with_rank.rank = Some(3.0);
    assert!(codec::encode_task(&with_rank).contains("\nrank: 3.0\n"));
}

#[test]
fn task_without_created_writes_distant_past() {
    let t = codec::decode_task("---\ntitle: T\n---\n", "CW-1").unwrap();
    assert_eq!(t.created, Date::DISTANT_PAST);
    assert!(codec::encode_task(&t).contains("created: 0001-01-01T00:00:00Z\n"));
}

/// Files the Mac app wrote (history of the upstream repository's own
/// refs/cowork/main; email replaced). They must decode and encode back to
/// the same bytes.
#[test]
fn mac_written_files_round_trip_byte_for_byte() {
    let files = [
        "---\nid: CW-sdte\ntitle: Fallback überarbeiten und bessere Rückmeldung geben\nstatus: todo\nassignee: anna@x.com\nbranch: \"\"\nlabels: []\nauthor: anna@x.com\ncreated: 2026-11-17T11:26:42Z\nupdated: 2026-11-17T11:26:42Z\nrank: -1.0\n---\n",
        "---\nid: CW-xage\ntitle: Notion Kalender Integration\nstatus: todo\nassignee: anna@x.com\nbranch: \"\"\nlabels: []\nauthor: anna@x.com\ncreated: 2026-11-17T11:26:55Z\nupdated: 2026-11-17T11:27:01Z\nrank: -2.0\n---\n",
        "---\nid: CW-xage\ntitle: Notion Kalender Integration\nstatus: todo\nassignee: \"\"\nbranch: \"\"\nlabels: []\nauthor: anna@x.com\ncreated: 2026-11-17T11:26:55Z\nupdated: 2026-11-17T11:26:55Z\nrank: -2.0\n---\n",
    ];
    for text in files {
        let t = codec::decode_task(text, "x").unwrap();
        assert_eq!(codec::encode_task(&t), text);
    }
}
