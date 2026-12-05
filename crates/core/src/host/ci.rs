//! HostCI.swift: CI results of a commit (GitHub check runs and commit
//! statuses, GitLab jobs, Gitea/Forgejo statuses), and when to ask again.

use std::cmp::Ordering;

use serde_json::{Map, Value};

use super::api::{authorized, json, objects, string, web_url, Request};
use super::pulls::api_url;
use crate::git::natural_cmp;
use crate::remote_links::HostKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CIState {
    Pending,
    Success,
    Failure,
}

/// One CI job or status on a commit.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CICheck {
    pub name: String,
    pub state: CIState,
    pub url: Option<String>,
}

impl CICheck {
    pub fn new(name: &str, state: CIState, url: Option<&str>) -> Self {
        Self { name: name.to_string(), state, url: url.map(str::to_string) }
    }

    pub fn id(&self) -> &str {
        &self.name
    }
}

/// Everything the host knows about CI on one commit.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct CIResult {
    /// Failed first, then running, then passed. Skipped jobs aren't listed.
    pub checks: Vec<CICheck>,
}

impl CIResult {
    /// One entry per name, the worst state winning: GitHub can report the
    /// same name as both a check run and a commit status.
    pub fn new(mut checks: Vec<CICheck>) -> Self {
        checks.sort_by(|a, b| match rank(a.state).cmp(&rank(b.state)) {
            Ordering::Equal => natural_cmp(&a.name, &b.name),
            o => o,
        });
        let mut seen = std::collections::HashSet::new();
        checks.retain(|c| seen.insert(c.name.clone()));
        Self { checks }
    }

    /// Failed if anything failed, running if anything still runs. None
    /// without checks.
    pub fn state(&self) -> Option<CIState> {
        self.checks.first().map(|c| c.state)
    }

    pub fn count(&self, state: CIState) -> usize {
        self.checks.iter().filter(|c| c.state == state).count()
    }
}

fn rank(s: CIState) -> u8 {
    match s {
        CIState::Failure => 0,
        CIState::Pending => 1,
        CIState::Success => 2,
    }
}

/// When to ask the host again. Pure logic so it can be tested.
pub struct HostPollRules;

impl HostPollRules {
    /// Seconds between looks at the list of open pull requests.
    pub const PULLS_INTERVAL: f64 = 60.0;
    /// Most commits asked about in one go; the rest wait for the next tick.
    pub const MAX_COMMITS_PER_REFRESH: usize = 20;
    /// Seconds to wait after the host said to slow down.
    pub const RATE_LIMIT_PAUSE: f64 = 600.0;

    /// Running CI changes soon; a finished result only on a re-run. `age`
    /// in seconds.
    pub fn is_stale(state: Option<CIState>, age: f64) -> bool {
        match state {
            Some(CIState::Pending) => age >= 30.0,
            None => age >= 120.0,
            Some(CIState::Success | CIState::Failure) => age >= 600.0,
        }
    }
}

/// Requests that together give a commit's CI. GitHub keeps Actions (check
/// runs) and older integrations (commit statuses) apart.
pub fn ci_requests(kind: HostKind, host: &str, path: &str, sha: &str, token: &str) -> Vec<Request> {
    if !(7..=64).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Vec::new();
    }
    let suffixes = match kind {
        HostKind::Github => vec![format!("/commits/{sha}/check-runs?per_page=100"), format!("/commits/{sha}/status?per_page=100")],
        HostKind::Gitlab => vec![format!("/repository/commits/{sha}/statuses?per_page=100")],
        HostKind::Gitea => vec![format!("/commits/{sha}/status")],
    };
    suffixes.iter().filter_map(|s| api_url(kind, host, path, s)).map(|url| authorized(url, kind, token)).collect()
}

/// Checks in one response; empty for anything it can't read. An error (a
/// commit the host doesn't have yet, a token without access to checks)
/// simply means nothing is known.
pub fn parse_checks(data: &[u8], host: &str) -> Vec<CICheck> {
    let Some(v) = json(data) else { return Vec::new() };
    if let Some(jobs) = objects(&v) {
        return jobs.into_iter().filter_map(gitlab_check).collect();
    }
    let Some(obj) = v.as_object() else { return Vec::new() };
    if let Some(runs) = obj.get("check_runs").and_then(objects) {
        return runs.into_iter().filter_map(github_run).collect();
    }
    if let Some(statuses) = obj.get("statuses").and_then(objects) {
        return statuses.into_iter().filter_map(|s| commit_status(s, host)).collect();
    }
    Vec::new()
}

/// Forgejo Actions reports links relative to the server ("/org/repo/actions/runs/1").
fn target_url(s: Option<&str>, host: &str) -> Option<String> {
    let s = s?;
    if s.starts_with('/') && !s.starts_with("//") {
        return web_url(&format!("https://{host}{s}"));
    }
    web_url(s)
}

fn github_run(run: &Map<String, Value>) -> Option<CICheck> {
    let name = string(run, "name")?;
    let state = if string(run, "status") != Some("completed") {
        Some(CIState::Pending)
    } else {
        match string(run, "conclusion") {
            Some("success") => Some(CIState::Success),
            Some("failure" | "timed_out" | "cancelled" | "startup_failure") => Some(CIState::Failure),
            Some("action_required") => Some(CIState::Pending),
            _ => None, // neutral, skipped, stale
        }
    };
    state.map(|s| CICheck { name: name.to_string(), state: s, url: string(run, "html_url").and_then(web_url) })
}

/// GitHub says `state`, Gitea and Forgejo say `status`.
fn commit_status(status: &Map<String, Value>, host: &str) -> Option<CICheck> {
    let name = string(status, "context")?;
    let state = match status.get("state").or_else(|| status.get("status")).and_then(Value::as_str) {
        Some("success") => CIState::Success,
        Some("failure" | "error") => CIState::Failure,
        Some("pending") => CIState::Pending,
        _ => return None,
    };
    Some(CICheck { name: name.to_string(), state, url: target_url(string(status, "target_url"), host) })
}

fn gitlab_check(job: &Map<String, Value>) -> Option<CICheck> {
    let name = string(job, "name")?;
    let state = match string(job, "status") {
        Some("success") => CIState::Success,
        Some("failed") if job.get("allow_failure").and_then(Value::as_bool) == Some(true) => return None,
        Some("failed" | "canceled") => CIState::Failure,
        Some("running" | "pending" | "created" | "preparing" | "waiting_for_resource" | "scheduled") => CIState::Pending,
        _ => return None, // skipped, manual
    };
    Some(CICheck { name: name.to_string(), state, url: string(job, "target_url").and_then(web_url) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ci_requests_per_host() {
        let sha = "abc1234def";
        let urls = |kind, host| ci_requests(kind, host, "o/r", sha, "t").into_iter().map(|r| r.url).collect::<Vec<_>>();
        assert_eq!(
            urls(HostKind::Github, "github.com"),
            [
                format!("https://api.github.com/repos/o/r/commits/{sha}/check-runs?per_page=100"),
                format!("https://api.github.com/repos/o/r/commits/{sha}/status?per_page=100"),
            ]
        );
        assert_eq!(urls(HostKind::Gitlab, "gitlab.com")[0], format!("https://gitlab.com/api/v4/projects/o%2Fr/repository/commits/{sha}/statuses?per_page=100"));
        assert_eq!(urls(HostKind::Gitea, "c.org")[0], format!("https://c.org/api/v1/repos/o/r/commits/{sha}/status"));
        assert!(ci_requests(HostKind::Github, "github.com", "o/r", "../../x", "t").is_empty());
    }

    #[test]
    fn reads_git_hub_check_runs() {
        let checks = parse_checks(
            br#"
        {"total_count": 5, "check_runs": [
          {"name": "build", "status": "completed", "conclusion": "success", "html_url": "https://github.com/run/1"},
          {"name": "test", "status": "completed", "conclusion": "failure", "html_url": "https://github.com/run/2"},
          {"name": "lint", "status": "in_progress", "conclusion": null},
          {"name": "skip", "status": "completed", "conclusion": "skipped"},
          {"name": "timeout", "status": "completed", "conclusion": "timed_out"}]}
        "#,
            "github.com",
        );
        assert_eq!(checks.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["build", "test", "lint", "timeout"]);
        assert_eq!(
            checks.iter().map(|c| c.state).collect::<Vec<_>>(),
            [CIState::Success, CIState::Failure, CIState::Pending, CIState::Failure]
        );
    }

    #[test]
    fn empty_commit_status_is_not_pending() {
        // GitHub's combined status says "pending" when nothing reported at all.
        assert!(parse_checks(br#"{"state": "pending", "statuses": []}"#, "github.com").is_empty());
    }

    #[test]
    fn reads_commit_statuses_of_git_hub_and_gitea() {
        let gh = parse_checks(br#"{"state": "failure", "statuses": [{"context": "ci/x", "state": "error", "target_url": "https://ci.example/1"}]}"#, "c.org");
        assert_eq!(gh, [CICheck::new("ci/x", CIState::Failure, Some("https://ci.example/1"))]);
        let gitea = parse_checks(
            br#"{"state": "success", "statuses": [{"context": "a", "status": "success", "target_url": "file:///etc/passwd"}, {"context": "b", "status": "warning"}]}"#,
            "c.org",
        );
        assert_eq!(gitea, [CICheck::new("a", CIState::Success, None)]);
    }

    #[test]
    fn resolves_forgejo_relative_links() {
        let data = br#"{"statuses": [{"context": "a", "status": "success", "target_url": "/o/r/actions/runs/1"}, {"context": "b", "status": "success", "target_url": "//evil.example/x"}]}"#;
        let checks = parse_checks(data, "codeberg.org");
        assert_eq!(checks[0].url.as_deref(), Some("https://codeberg.org/o/r/actions/runs/1"));
        assert_eq!(checks[1].url, None);
    }

    #[test]
    fn reads_git_lab_jobs() {
        let checks = parse_checks(
            br#"
        [{"name": "ok", "status": "success", "target_url": "https://gitlab.com/j/1"},
         {"name": "allowed", "status": "failed", "allow_failure": true},
         {"name": "bad", "status": "failed", "allow_failure": false},
         {"name": "wait", "status": "created"},
         {"name": "man", "status": "manual"}]
        "#,
            "gitlab.com",
        );
        assert_eq!(checks.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["ok", "bad", "wait"]);
        assert_eq!(checks.iter().map(|c| c.state).collect::<Vec<_>>(), [CIState::Success, CIState::Failure, CIState::Pending]);
    }

    #[test]
    fn rolls_up_failed_first() {
        let c = |n: &str, s| CICheck::new(n, s, None);
        assert_eq!(CIResult::new(vec![]).state(), None);
        assert_eq!(CIResult::new(vec![c("a", CIState::Success)]).state(), Some(CIState::Success));
        assert_eq!(CIResult::new(vec![c("a", CIState::Success), c("b", CIState::Pending)]).state(), Some(CIState::Pending));
        let mixed = CIResult::new(vec![c("a", CIState::Success), c("b", CIState::Pending), c("c", CIState::Failure)]);
        assert_eq!(mixed.state(), Some(CIState::Failure));
        assert_eq!(mixed.checks.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["c", "b", "a"]);
        assert_eq!(mixed.count(CIState::Success), 1);
        assert_eq!(CIResult::new(vec![c("a", CIState::Success), c("a", CIState::Failure)]).checks, [c("a", CIState::Failure)]);
        // Names sort like Finder: numbers by value, case ignored.
        let named = CIResult::new(vec![c("test 10", CIState::Success), c("Test 9", CIState::Success), c("build", CIState::Success)]);
        assert_eq!(named.checks.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["build", "Test 9", "test 10"]);
    }

    #[test]
    fn poll_rules() {
        assert!(HostPollRules::is_stale(Some(CIState::Pending), 30.0) && !HostPollRules::is_stale(Some(CIState::Pending), 29.0));
        assert!(HostPollRules::is_stale(None, 120.0) && !HostPollRules::is_stale(None, 60.0));
        assert!(HostPollRules::is_stale(Some(CIState::Success), 600.0) && !HostPollRules::is_stale(Some(CIState::Failure), 300.0));
    }
}
