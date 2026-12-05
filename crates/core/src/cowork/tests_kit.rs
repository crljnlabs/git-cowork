//! Ports of Tests/CoworkKitTests/CoworkRepoTests.swift, SharedKitTests.swift
//! (CoworkRemoteTests, MarkStartedTests) and UnknownFieldsTests.swift.
//! Repositories are throwaway ones in the temp directory.

use super::*;
use std::path::{Path, PathBuf};

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_dir(tag: &str) -> TempDir {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("gc-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
}

/// Setup commands, without the user's global config (it may sign commits).
fn sh(dir: &Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .args(["-c", "user.name=T", "-c", "user.email=t@x", "-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {}", args.join(" "));
}

fn git_line(dir: &Path, args: &[&str]) -> String {
    crate::run::text(dir, args).trim().to_string()
}

// Two teammates (anna, ben) with clones of one bare remote, syncing the
// cowork ref with real git. Same scenarios as the app's self-test, as tests.
struct Team {
    _dir: TempDir,
    anna: CoworkRepo,
    ben: CoworkRepo,
}

fn team_with(init_args: &[&str]) -> Team {
    let dir = temp_dir("kit");
    let remote = dir.0.join("remote.git");
    let (a, b) = (dir.0.join("anna"), dir.0.join("ben"));
    let s = |p: &Path| p.to_str().unwrap().to_string();
    let mut init = vec!["init", "-q", "--bare", "-b", "main"];
    init.extend(init_args);
    let remote_s = s(&remote);
    init.push(&remote_s);
    sh(&dir.0, &init);
    sh(&dir.0, &["clone", "-q", &s(&remote), &s(&a)]);
    std::fs::write(a.join("README.md"), "hello\n").unwrap();
    sh(&a, &["add", "."]);
    sh(&a, &["-c", "user.name=Anna", "-c", "user.email=anna@x.com", "commit", "-qm", "init"]);
    sh(&a, &["push", "-q", "origin", "main"]);
    sh(&dir.0, &["clone", "-q", &s(&remote), &s(&b)]);
    // The repos below run with the user's config; never sign test commits.
    for r in [&a, &b] {
        sh(r, &["config", "commit.gpgsign", "false"]);
    }
    Team {
        anna: CoworkRepo::new(&a, TeamMember::new("anna", "Anna", "anna@x.com")),
        ben: CoworkRepo::new(&b, TeamMember::new("ben", "Ben", "ben@x.com")),
        _dir: dir,
    }
}

fn team() -> Team {
    team_with(&[])
}

fn task_change(f: impl Fn(&mut CoworkTask) + Send + Sync + 'static) -> edit::TaskChange {
    Box::new(f)
}

// MARK: CoworkRepoTests

#[test]
fn task_reaches_teammate() {
    let team = team();
    let mut draft = TaskDraft::new("Cache sessions");
    draft.status = TaskStatus::Todo;
    draft.body = "@ben please".into();
    let (t, write) = edit::new_task(draft, "anna@x.com", &CoworkSnapshot::default(), Date::now());
    team.anna.apply(&write).unwrap();
    assert!(team.anna.sync("origin").unwrap());
    assert!(team.ben.sync("origin").unwrap());
    let snap = team.ben.snapshot();
    assert_eq!(snap.task(&t.id).map(|t| t.title.as_str()), Some("Cache sessions"));
    let items = inbox::items("ben@x.com", &snap, &["anna@x.com".to_string()], &Default::default());
    assert!(items.iter().any(|i| i.kind == InboxKind::Mention));
}

#[test]
fn concurrent_edits_and_comments_merge() {
    let team = team();
    let mut draft = TaskDraft::new("T");
    draft.status = TaskStatus::Todo;
    let (t, write) = edit::new_task(draft, "anna@x.com", &CoworkSnapshot::default(), Date::now());
    team.anna.apply(&write).unwrap();
    team.anna.sync("origin").unwrap();
    team.ben.sync("origin").unwrap();

    // Both edit the same task (different fields) and comment, without syncing in between.
    let edit_a = edit::update_tasks(vec![(t.id.clone(), task_change(|t| t.status = TaskStatus::Doing))], "a", Date::now());
    team.anna.apply(&edit_a).unwrap();
    let edit_b = edit::update_tasks(
        vec![(t.id.clone(), task_change(|t| t.assignee = Some("ben@x.com".into())))],
        "b",
        Date::now().adding(1.0),
    );
    team.ben.apply(&edit_b).unwrap();
    team.anna.apply(&edit::comment(&t.comment_parent(), "on it", &team.anna.me, Date::now()).1).unwrap();
    team.ben.apply(&edit::comment(&t.comment_parent(), "me too", &team.ben.me, Date::now()).1).unwrap();

    team.anna.sync("origin").unwrap();
    team.ben.sync("origin").unwrap(); // diverged: merges
    team.anna.sync("origin").unwrap();
    for repo in [&team.anna, &team.ben] {
        let snap = repo.snapshot();
        let task = snap.task(&t.id).unwrap();
        assert!(task.status == TaskStatus::Doing && task.assignee.as_deref() == Some("ben@x.com"));
        assert_eq!(snap.comments_on(&t.comment_parent()).len(), 2);
    }
}

#[test]
fn simultaneous_approvals_both_count() {
    let team = team();
    let draft = ReviewDraft {
        branch: "feat/x".into(),
        base: "main".into(),
        title: "X".into(),
        reviewers: vec!["anna@x.com".into(), "ben@x.com".into()],
        body: String::new(),
        task_id: None,
    };
    let (r, write) = edit::request_review(draft, "carl@x.com", &CoworkSnapshot::default(), Date::now());
    team.anna.apply(&write).unwrap();
    team.anna.sync("origin").unwrap();
    team.ben.sync("origin").unwrap();
    team.anna.apply(&edit::verdict(ReviewVerdict::Approved, &r, "", &team.anna.me, Date::now())).unwrap();
    team.ben.apply(&edit::verdict(ReviewVerdict::Approved, &r, "LGTM", &team.ben.me, Date::now())).unwrap();
    team.anna.sync("origin").unwrap();
    team.ben.sync("origin").unwrap();
    team.anna.sync("origin").unwrap();
    let snap = team.anna.snapshot();
    assert_eq!(snap.review(&r.id).map(|r| r.overall()), Some(ReviewVerdict::Approved));
    assert_eq!(snap.comments_on(&r.comment_parent()).len(), 1);
}

#[test]
fn never_touches_working_tree_or_head() {
    let team = team();
    let root = team.ben.root.clone();
    std::fs::write(root.join("README.md"), "wip\n").unwrap();
    let head = git_line(&root, &["rev-parse", "HEAD"]);
    team.ben.apply(&edit::new_task(TaskDraft::new("T"), "ben@x.com", &CoworkSnapshot::default(), Date::now()).1).unwrap();
    team.ben.sync("origin").unwrap();
    assert_eq!(git_line(&root, &["rev-parse", "HEAD"]), head);
    assert_eq!(git_line(&root, &["status", "--porcelain"]), "M README.md");
    assert!(!crate::run::text(&root, &["branch", "-a"]).contains("cowork"));
}

#[test]
fn unchanged_edit_writes_nothing() {
    let team = team();
    let mut draft = TaskDraft::new("T");
    draft.status = TaskStatus::Todo;
    let (t, write) = edit::new_task(draft, "anna@x.com", &CoworkSnapshot::default(), Date::now());
    team.anna.apply(&write).unwrap();
    let tip = team.anna.tip();
    let noop = edit::update_tasks(vec![(t.id.clone(), task_change(|t| t.status = TaskStatus::Todo))], "noop", Date::now());
    assert!(!team.anna.apply(&noop).unwrap());
    assert_eq!(team.anna.tip(), tip);
}

/// Not in the Swift tests: the Mac hardcodes 40 zeros for "no object", which
/// SHA-256 repositories reject. Create, delete and merge must work there too.
#[test]
fn sha256_repositories_work() {
    let team = team_with(&["--object-format=sha256"]);
    let (t, write) = edit::new_task(TaskDraft::new("T"), "anna@x.com", &CoworkSnapshot::default(), Date::now());
    team.anna.apply(&write).unwrap();
    assert_eq!(team.anna.tip().map(|s| s.len()), Some(64));
    team.anna.sync("origin").unwrap();
    team.ben.sync("origin").unwrap();
    team.anna.apply(&edit::comment(&t.comment_parent(), "a", &team.anna.me, Date::now()).1).unwrap();
    team.ben.apply(&edit::delete_task(&t, &[], "ben@x.com", Date::now())).unwrap();
    team.anna.sync("origin").unwrap();
    team.ben.sync("origin").unwrap(); // diverged: merges
    let snap = team.ben.snapshot();
    assert!(snap.task(&t.id).is_none());
    assert_eq!(snap.comments_on(&t.comment_parent()).len(), 1);
}

// MARK: CoworkRemoteTests

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn remote_configured_wins() {
    assert_eq!(remote::resolve(&strings(&["origin", "up"]), Some("up"), |_| false).as_deref(), Some("up"));
    // A configured remote that's gone falls back to the usual rule.
    assert_eq!(remote::resolve(&strings(&["origin"]), Some("gone"), |_| false).as_deref(), Some("origin"));
}

#[test]
fn remote_with_data_before_origin() {
    assert_eq!(remote::resolve(&strings(&["origin", "team"]), None, |r| r == "team").as_deref(), Some("team"));
    assert_eq!(remote::resolve(&strings(&["origin", "team"]), None, |_| true).as_deref(), Some("origin"));
    assert_eq!(remote::resolve(&strings(&["a", "b"]), None, |_| false).as_deref(), Some("a"));
    assert_eq!(remote::resolve(&[], Some("x"), |_| true), None);
}

#[test]
fn remotes_with_data() {
    let out = "refs/cowork/remotes/origin/main\nrefs/cowork/remotes/my/fork/main\nrefs/cowork/remotes/x/other\n";
    assert_eq!(remote::remotes_with_data(out), ["origin".to_string(), "my/fork".to_string()].into_iter().collect());
}

#[test]
fn app_and_tool_pick_the_same_remote() {
    let dir = temp_dir("remote");
    let root = dir.0.as_path();
    sh(root, &["init", "-q", "-b", "main"]);
    sh(root, &["remote", "add", "origin", "https://example.invalid/a.git"]);
    sh(root, &["remote", "add", "team", "https://example.invalid/b.git"]);
    sh(root, &["commit", "-q", "--allow-empty", "-m", "i", "--author", "A <a@x.com>"]);
    sh(root, &["update-ref", "refs/cowork/remotes/team/main", "HEAD"]);

    let first = remote::choose(root);
    assert_eq!(first, remote::Choice { remote: Some("team".into()), worth_remembering: true });
    let args = remote::remember_args("team");
    crate::run::run(root, &args.iter().map(String::as_str).collect::<Vec<_>>(), None).unwrap();
    assert_eq!(git_line(root, &["config", "cowork.remote"]), "team");
    assert_eq!(remote::choose(root), remote::Choice { remote: Some("team".into()), worth_remembering: false });
}

// MARK: MarkStartedTests

#[test]
fn started_change_matches_the_board_rules() {
    let now = Date::now();
    let mut doing = CoworkTask::new("CW-1", "a", "x", now, now);
    doing.status = TaskStatus::Doing;
    doing.rank = Some(3.0);
    let snap = CoworkSnapshot { tasks: vec![doing], ..Default::default() };
    let change = edit::started_change("CW-2-b", "me@x.com", &snap);
    let mut t = CoworkTask::new("CW-2", "b", "x", now, now);
    t.status = TaskStatus::Todo;
    change(&mut t);
    assert!(
        t.branch.as_deref() == Some("CW-2-b")
            && t.status == TaskStatus::Doing
            && t.rank == Some(2.0)
            && t.assignee.as_deref() == Some("me@x.com")
    );

    let mut in_review = CoworkTask::new("CW-3", "c", "x", now, now);
    in_review.status = TaskStatus::Review;
    in_review.assignee = Some("ann@x.com".into());
    change(&mut in_review);
    assert!(
        in_review.status == TaskStatus::Review
            && in_review.assignee.as_deref() == Some("ann@x.com")
            && in_review.branch.as_deref() == Some("CW-2-b")
    );
}

// MARK: UnknownFieldsTests
// A newer version may add header fields (e.g. the repositories a task
// belongs to). Editing with this version must write them back unchanged.

const TASK_TEXT: &str = "---
id: CW-ab12
title: Login page
status: todo
assignee: \"\"
branch: \"\"
repos: [github.com/org/frontend, github.com/org/backend]
labels: [web]
author: a@x.com
created: 2026-11-01T10:00:00Z
updated: 2026-11-01T10:00:00Z
future: \"some value\"
---

Shared between both repositories.";

#[test]
fn task_keeps_unknown_fields() {
    let t = codec::decode_task(TASK_TEXT, "CW-ab12").unwrap();
    assert_eq!(t.repos, ["github.com/org/frontend", "github.com/org/backend"], "known since multi-repository tasks");
    assert_eq!(t.extra.get("future"), Some(&FrontMatterValue::String("some value".into())));
    assert!(
        !t.extra.contains_key("title") && !t.extra.contains_key("labels") && !t.extra.contains_key("repos"),
        "known fields aren't extra"
    );
    let again = codec::decode_task(&codec::encode_task(&t), "CW-ab12");
    assert_eq!(again, Some(t));
}

#[test]
fn editing_a_task_keeps_them() {
    let write = edit::update_task("CW-ab12", "edit", Date::now(), |t| {
        t.status = TaskStatus::Doing;
        t.title = "Login page v2".into();
    });
    let out = (write.build)(&Files::from([(paths::task("CW-ab12"), TASK_TEXT.to_string())]));
    let text = out[&paths::task("CW-ab12")].clone().unwrap();
    let doc = front_matter::parse(&text);
    assert_eq!(doc.list("repos"), ["github.com/org/frontend", "github.com/org/backend"]);
    assert_eq!(doc.get("future"), Some("some value"));
    assert!(doc.get("status") == Some("doing") && doc.get("title") == Some("Login page v2"));
    assert_eq!(doc.body, "Shared between both repositories.");
}

#[test]
fn reviews_and_comments_keep_them() {
    let review = "---
id: R-1
title: Login
state: open
branch: feat/login
base: main
requester: a@x.com
reviewers: [b@x.com=requested]
repo: github.com/org/frontend
created: 2026-11-01T10:00:00Z
updated: 2026-11-01T10:00:00Z
---";
    let r = codec::decode_review(review, "R-1").unwrap();
    assert_eq!(front_matter::parse(&codec::encode_review(&r)).get("repo"), Some("github.com/org/frontend"));

    let comment = "---\nauthor: a@x.com\nname: Anna\ncreated: 2026-11-01T10:00:00Z\nedited: yes\n---\n\nHi\n";
    let c = codec::decode_comment(comment, "c1", "tasks/CW-ab12").unwrap();
    assert_eq!(front_matter::parse(&codec::encode_comment(&c)).get("edited"), Some("yes"));
}

#[test]
fn merge_keeps_a_field_added_on_one_side() {
    // One person (newer version) adds a repository, another (this
    // version) changes the title at the same time: both survive.
    let base = TASK_TEXT.replace(
        "repos: [github.com/org/frontend, github.com/org/backend]\n",
        "repos: [github.com/org/frontend]\n",
    );
    let ours = TASK_TEXT;
    let mut t = codec::decode_task(&base, "CW-ab12").unwrap();
    t.title = "Renamed".into();
    t.updated = codec::date(Some("2026-11-02T10:00:00Z")).unwrap();
    let theirs = codec::encode_task(&t);
    let merged = merge::merge_file(&paths::task("CW-ab12"), Some(&base), Some(ours), Some(&theirs)).unwrap();
    let doc = front_matter::parse(&merged);
    assert_eq!(doc.list("repos"), ["github.com/org/frontend", "github.com/org/backend"]);
    assert_eq!(doc.get("title"), Some("Renamed"));
}

#[test]
fn tasks_without_extra_fields_are_written_as_before() {
    let d = codec::date(Some("2026-01-01T00:00:00Z")).unwrap();
    let t = CoworkTask::new("CW-1", "T", "a@x", d, d);
    assert_eq!(
        codec::encode_task(&t),
        "---
id: CW-1
title: T
status: backlog
assignee: \"\"
branch: \"\"
labels: []
author: a@x
created: 2026-01-01T00:00:00Z
updated: 2026-01-01T00:00:00Z
---
"
    );
}
