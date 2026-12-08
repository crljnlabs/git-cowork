//! Ports of Tests/GitCoworkCLITests/ArgsTests.swift (ArgsTests, PeopleTests),
//! plus a few checks of what the Swift tests leave implicit.

use crate::args::{Args, CliError};
use crate::people;
use crate::spec;
use git_cowork_core::cowork::{CoworkSnapshot, Date, ReviewRequest, ReviewVerdict, TeamMember};
use std::collections::{BTreeMap, BTreeSet};

fn parse(v: &[&str]) -> Args {
    Args::parse(v).unwrap()
}

fn check(v: &[&str]) -> Result<(), CliError> {
    spec::check(&parse(v))
}

fn usage(m: &str) -> Result<(), CliError> {
    Err(CliError::Usage(m.into()))
}

// MARK: ArgsTests

#[test]
fn title_without_quotes() {
    let a = parse(&["new", "Fix", "login", "bug", "--label", "auth"]);
    assert_eq!(a.text(1), "Fix login bug");
    assert_eq!(a.all("label"), ["auth"]);
    spec::check(&a).unwrap();
}

#[test]
fn key_equals_value_and_repeats() {
    let a = parse(&["edit", "CW-1", "--label=a", "--label", "-b", "--title=Fix: x=y", "--json"]);
    assert_eq!(a.all("label"), ["a", "-b"]);
    assert_eq!(a.value("title"), Some("Fix: x=y"));
    assert!(a.flag("json"));
    spec::check(&a).unwrap();
}

#[test]
fn unknown_options_are_rejected() {
    assert_eq!(check(&["new", "x", "--asign", "me"]), usage("new doesn't take --asign"));
    assert_eq!(check(&["list", "--worktree"]), usage("list doesn't take --worktree"));
    assert!(matches!(Args::parse(&["new", "-x"]), Err(CliError::Usage(_))));
    assert_eq!(Args::parse(&["list", "--json=1"]).unwrap_err(), CliError::Usage("--json doesn't take a value".into()));
    assert_eq!(Args::parse(&["review", "b", "--to"]).unwrap_err(), CliError::Usage("--to needs a value".into()));
    assert_eq!(check(&["frobnicate"]), usage("unknown command frobnicate"));
}

#[test]
fn extra_words_are_rejected() {
    assert_eq!(check(&["show", "CW-1", "extra"]), usage("too many arguments for show: extra"));
    check(&["comment", "CW-1", "looks", "good"]).unwrap();
    check(&["move", "CW-1", "done"]).unwrap();
}

#[test]
fn dash_dash_and_aliases() {
    let a = parse(&["add", "--", "-1", "is", "wrong"]);
    assert_eq!(a.text(1), "-1 is wrong");
    assert_eq!(spec::canonical("ls").as_deref(), Some("list"));
    assert_eq!(spec::canonical("nope"), None);
    let c = parse(&["-C", "/tmp", "list", "--mine"]);
    assert_eq!(c.value("C"), Some("/tmp"));
    assert_eq!(c.positional, ["list"]);
    spec::check(&c).unwrap();
}

// MARK: Beyond the Swift tests

#[test]
fn more_args_edge_cases() {
    // A lone "-" is a word; -h is --help; the last value wins.
    let a = parse(&["assign", "CW-1", "-", "-h", "--status", "a", "--status=b"]);
    assert_eq!(a.positional, ["assign", "CW-1", "-"]);
    assert!(a.flag("help"));
    assert_eq!(a.value("status"), Some("b"));
    assert_eq!(a.all("status"), ["a", "b"]);
    assert_eq!(a.value("title"), None);
    assert_eq!(a.arg(3, "x"), Err(CliError::Usage("missing x".into())));
    assert_eq!(
        Args::parse(&["new", "-x"]).unwrap_err(),
        CliError::Usage("unknown option -x (put -- before text that starts with -)".into())
    );
    assert_eq!(a.option_names(), BTreeSet::from(["help".to_string(), "status".to_string()]));
}

#[test]
fn more_spec_checks() {
    // Errors name the command as typed; -C is shown with one dash.
    assert_eq!(check(&["ls", "--worktree"]), usage("ls doesn't take --worktree"));
    assert_eq!(check(&["status", "CW-1", "done", "now"]), usage("too many arguments for status: now"));
    // The smallest bad option is named first.
    assert_eq!(check(&["inbox", "--zz", "--aa"]), usage("inbox doesn't take --aa"));
    for c in ["tasks", "add", "status"] {
        assert!(spec::canonical(c).is_some(), "{c}");
    }
    check(&["list", "--json", "--sync", "--no-sync", "--remote", "up", "-C", "/x", "--help"]).unwrap();
    check(&["new", "a", "b", "c", "--assign", "me", "--label", "x", "--status", "todo", "--body", "b"]).unwrap();
    check(&["start", "CW-1", "--worktree", "--worktree-path", "/w"]).unwrap();
    check(&["review", "b", "--to", "a,b", "--base", "main", "--title", "t", "--body", "x", "--task", "CW-1"]).unwrap();
    assert_eq!(check(&["review", "b", "c"]), usage("too many arguments for review: c"));
    check(&[]).unwrap();
}

#[test]
fn statuses() {
    use crate::commands::status;
    use git_cowork_core::cowork::TaskStatus;
    assert_eq!(status("In Progress"), Ok(TaskStatus::Doing));
    assert_eq!(status("to-do"), Ok(TaskStatus::Todo));
    assert_eq!(status("closed"), Ok(TaskStatus::Done));
    assert_eq!(status("nope"), Err(CliError::Usage("unknown status nope (backlog, todo, doing, review, done)".into())));
}

// MARK: PeopleTests

fn known() -> Vec<TeamMember> {
    vec![TeamMember::new("anna", "Anna", "anna@x.com"), TeamMember::new("", "", "Ben@x.com"), TeamMember::new("", "", "ben@y.com")]
}

#[test]
fn special_words_and_emails() {
    let k = known();
    assert_eq!(people::resolve("me", "me@x.com", &k), Ok(Some("me@x.com".into())));
    assert_eq!(people::resolve("none", "me@x.com", &k), Ok(None));
    assert_eq!(people::resolve("carl@z.com", "", &k), Ok(Some("carl@z.com".into())));
}

#[test]
fn handles() {
    let k = known();
    assert_eq!(people::resolve("Anna", "", &k), Ok(Some("anna@x.com".into())));
    // two Bens
    assert_eq!(
        people::resolve("ben", "", &k),
        Err(CliError::Failed("ben could be Ben@x.com or ben@y.com; use the email.".into()))
    );
    assert_eq!(people::resolve("zoe", "", &k), Err(CliError::Failed("Nobody called zoe here yet; use their email.".into())));
    assert_eq!(people::resolve("  ", "", &k), Err(CliError::Usage("missing a person (me, none, or an email)".into())));
}

#[test]
fn known_from_snapshot() {
    let mut snap = CoworkSnapshot::default();
    let reviewers = BTreeMap::from([("q@x.com".to_string(), ReviewVerdict::Requested)]);
    let now = Date::now();
    snap.reviews = vec![ReviewRequest::new("R-1", "", "b", "main", "r@x.com", reviewers, now, now)];
    let emails: BTreeSet<String> = people::known(&snap).into_iter().map(|p| p.email).collect();
    assert_eq!(emails, BTreeSet::from(["r@x.com".to_string(), "q@x.com".to_string()]));
}
