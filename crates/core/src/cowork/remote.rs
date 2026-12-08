//! Which remote the shared tasks sync with (CoworkRemote.swift). One rule
//! for the app and the `git cowork` tool, so both always talk to the same
//! remote. The choice is `git config cowork.remote` (per repository, all
//! worktrees), independent of the checked-out branch, so a branch tracking
//! a fork's `upstream` never sends the team's tasks there.

use super::text::{split_lines_omitting, trim_ws_nl};
use crate::run;
use std::collections::BTreeSet;
use std::path::Path;

pub const CONFIG_KEY: &str = "cowork.remote";

/// `configured` if it's a remote here; else origin if it has cowork data;
/// else another remote that has it; else origin; else the first remote.
pub fn resolve(remotes: &[String], configured: Option<&str>, has_cowork_ref: impl Fn(&str) -> bool) -> Option<String> {
    if let Some(c) = configured.filter(|c| remotes.iter().any(|r| r == c)) {
        return Some(c.to_string());
    }
    if remotes.is_empty() {
        return None;
    }
    let has_origin = remotes.iter().any(|r| r == "origin");
    if has_origin && has_cowork_ref("origin") {
        return Some("origin".into());
    }
    if let Some(r) = remotes.iter().find(|r| has_cowork_ref(r)) {
        return Some(r.clone());
    }
    Some(if has_origin { "origin".into() } else { remotes[0].clone() })
}

/// Remote names in `git for-each-ref --format=%(refname) refs/cowork/remotes/`
/// output ("refs/cowork/remotes/<remote>/main"; remote names may contain "/").
pub fn remotes_with_data(refs: &str) -> BTreeSet<String> {
    const PREFIX: &str = "refs/cowork/remotes/";
    const SUFFIX: &str = "/main";
    refs.split('\n')
        .filter(|l| !l.is_empty())
        .filter_map(|line| {
            let inner = line.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
            (!inner.is_empty()).then(|| inner.to_string())
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub remote: Option<String>,
    /// Picked because it already has the team's tasks, and not yet in
    /// `git config cowork.remote`: worth writing there (see `remember_args`).
    pub worth_remembering: bool,
}

/// Reads the repo's remotes, `git config cowork.remote` and the fetched cowork refs.
pub fn choose(root: &Path) -> Choice {
    let remotes: Vec<String> =
        split_lines_omitting(&run::text(root, &["remote"])).into_iter().map(str::to_string).collect();
    let configured = trim_ws_nl(&run::text(root, &["config", "--get", CONFIG_KEY])).to_string();
    let with_data = remotes_with_data(&run::text(root, &["for-each-ref", "--format=%(refname)", "refs/cowork/remotes/"]));
    let pick = resolve(&remotes, (!configured.is_empty()).then_some(configured.as_str()), |r| with_data.contains(r));
    let worth_remembering = pick.as_ref().is_some_and(|p| *p != configured && with_data.contains(p));
    Choice { remote: pick, worth_remembering }
}

/// The git command that writes the choice to the repository's config,
/// where both the app and the tool read it.
pub fn remember_args(remote: &str) -> Vec<String> {
    vec!["config".into(), "--local".into(), CONFIG_KEY.into(), remote.into()]
}
