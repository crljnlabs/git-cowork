//! Turns what someone typed for a person (`--assign anna`, `--to ben@x.com`)
//! into the email stored in tasks and reviews (People.swift).

use crate::args::CliError;
use git_cowork_core::cowork::{CoworkSnapshot, TeamMember};
use std::collections::BTreeMap;

/// Swift `CharacterSet.whitespaces`: space separators (Zs) and tab, no newlines.
pub fn is_swift_whitespace(c: char) -> bool {
    c == '\t' || (c.is_whitespace() && !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}'))
}

/// "me" -> `me`; "none", "nobody", "-" -> None; anything with "@" stays as
/// it is; otherwise a handle, which must belong to exactly one known person
/// (team handle, or the part of an email before "@").
pub fn resolve(who: &str, me: &str, known: &[TeamMember]) -> Result<Option<String>, CliError> {
    let w = who.trim_matches(is_swift_whitespace);
    match w.to_lowercase().as_str() {
        "me" => return Ok(Some(me.to_string())),
        "none" | "nobody" | "-" => return Ok(None),
        _ => {}
    }
    if w.contains('@') {
        return Ok(Some(w.to_string()));
    }
    if w.is_empty() {
        return Err(CliError::usage("missing a person (me, none, or an email)"));
    }
    let lw = w.to_lowercase();
    let mut matches: BTreeMap<String, String> = BTreeMap::new(); // lowercased email -> email
    for p in known.iter().filter(|p| !p.email.is_empty()) {
        let local = p.email.split('@').find(|s| !s.is_empty()).unwrap_or("");
        if p.handle.to_lowercase() == lw || local.to_lowercase() == lw {
            matches.entry(p.email.to_lowercase()).or_insert_with(|| p.email.clone());
        }
    }
    match matches.len() {
        1 => Ok(matches.into_values().next()),
        0 => Err(CliError::failed(format!("Nobody called {w} here yet; use their email."))),
        _ => {
            let mut all: Vec<String> = matches.into_values().collect();
            all.sort();
            Err(CliError::failed(format!("{w} could be {}; use the email.", all.join(" or "))))
        }
    }
}

/// Everyone the shared data knows: team members first, then everyone who
/// wrote, was assigned, asked for or was asked for a review, or commented.
pub fn known(snapshot: &CoworkSnapshot) -> Vec<TeamMember> {
    let mut people = snapshot.team.clone();
    let mut emails: Vec<&str> = Vec::new();
    for t in &snapshot.tasks {
        emails.push(&t.author);
        emails.extend(t.assignee.as_deref());
    }
    for r in &snapshot.reviews {
        emails.push(&r.requester);
        emails.extend(r.reviewers.keys().map(String::as_str));
    }
    for c in snapshot.comments.values().flatten() {
        emails.push(&c.author);
    }
    people.extend(emails.into_iter().filter(|e| !e.is_empty()).map(|e| TeamMember::new("", "", e)));
    people
}
