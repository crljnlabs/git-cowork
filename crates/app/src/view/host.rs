//! HostStatus.swift and RepoHosting.swift: open pull requests and CI of a
//! repository on its host. One per repository (host and path): every tab of
//! it shares the same entity, so they don't each ask the host.
//!
//! It asks with the account the repository uses (RepoAccounts) and its
//! token from the keyring, through curl (`net.rs`) off the main thread.
//! GIT_COWORK_DEBUG_HOST=1 fills in the Mac's sample data
//! (DebugSnapshot.applyHostDemo) and never asks.

use git_cowork_core::i18n::{tr, trf};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui_kit::*;

use git_cowork_core::git::{SidebarHost, SidebarHostState};
use git_cowork_core::host::{self as api, CICheck, CIResult, CIState, CreatePullResult, HostAccount, HostPollRules, HostPull, MergeMethod, MergeResult, MergeRules, MergeState, MergeStatus};
use git_cowork_core::remote_links::{HostKind, RemoteLinks};

use crate::accounts;
use crate::theme::Palette;

pub struct HostStatus {
    pub links: RemoteLinks,
    pub state: SidebarHostState,
    pub pulls: Vec<HostPull>,
    /// By full commit id; only commits something asked about.
    pub ci: HashMap<String, CIResult>,
    /// The account this repository uses on the host.
    pub account: Option<HostAccount>,
    /// Accounts to try when that one can't see the repository.
    pub others: Vec<HostAccount>,
    /// The one of them that could.
    pub found: Option<HostAccount>,
    /// Sample data (GIT_COWORK_DEBUG_HOST): no account needed.
    pub demo: bool,
    checked_at: HashMap<String, Instant>,
    pulls_checked_at: Option<Instant>,
    running: bool,
    paused_until: Option<Instant>,
}

/// Every repository's status, by "kind:host/path".
#[derive(Default)]
struct HostStatuses(HashMap<String, Entity<HostStatus>>);

impl Global for HostStatuses {}

/// A failed request.
struct Problem {
    message: String,
    /// Only the user can fix it (sign in again, another account).
    sticky: bool,
    /// The account can't see the repository.
    hidden: bool,
}

impl Problem {
    fn new(message: String, sticky: bool) -> Self {
        Self { message, sticky, hidden: false }
    }
}

/// A pull request as the menu bar shows it.
#[cfg(target_os = "macos")]
pub struct MenuPull {
    pub repo: String,
    pub number: i64,
    pub title: String,
    pub url: String,
    /// Its CI, after the title.
    pub mark: &'static str,
}

/// The open pull requests of the repositories opened since the launch.
#[cfg(target_os = "macos")]
pub fn open_pulls(cx: &App) -> Vec<MenuPull> {
    let mut out: Vec<MenuPull> = cx
        .try_global::<HostStatuses>()
        .into_iter()
        .flat_map(|all| all.0.values())
        .flat_map(|s| {
            let s = s.read(cx);
            let repo = s.links.path.rsplit('/').next().unwrap_or_default().to_string();
            s.pulls.iter().filter_map(move |p| {
                let mark = match s.ci_state(&p.head_sha) {
                    Some(CIState::Success) => "  ✓",
                    Some(CIState::Failure) => "  ✗",
                    Some(CIState::Pending) => "  …",
                    _ => "",
                };
                Some(MenuPull { repo: repo.clone(), number: p.number, title: p.title.clone(), url: p.web_url.clone()?, mark })
            })
        })
        .collect();
    out.sort_by(|a, b| a.repo.cmp(&b.repo).then(b.number.cmp(&a.number)));
    out
}

/// Why a pull request wasn't merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeProblem {
    /// Its branch has other commits than the ones the sheet showed.
    HeadMoved,
    Other(String),
}

impl HostStatus {
    /// HostStatus.of: the shared status for a remote. None for a host of unknown kind.
    pub fn of(links: &RemoteLinks, cx: &mut App) -> Option<Entity<HostStatus>> {
        let kind = links.kind?;
        let key = format!("{}:{}/{}", kind_name(kind), links.host, links.path).to_lowercase();
        if let Some(e) = cx.default_global::<HostStatuses>().0.get(&key) {
            return Some(e.clone());
        }
        let links = links.clone();
        let e = cx.new(|_| HostStatus {
            links,
            state: SidebarHostState::Loading,
            pulls: Vec::new(),
            ci: HashMap::new(),
            account: None,
            others: Vec::new(),
            found: None,
            demo: false,
            checked_at: HashMap::new(),
            pulls_checked_at: None,
            running: false,
            paused_until: None,
        });
        cx.default_global::<HostStatuses>().0.insert(key, e.clone());
        Some(e)
    }

    /// The open request from this branch of this repository.
    pub fn pull_for_branch(&self, name: &str) -> Option<&HostPull> {
        self.pulls.iter().find(|p| !p.is_from_fork && p.branch == name)
    }

    pub fn ci_state(&self, sha: &str) -> Option<CIState> {
        self.ci.get(sha).and_then(|r| r.state())
    }

    pub fn can_create_pulls(&self) -> bool {
        self.demo || self.account.is_some()
    }

    /// Merging is there for GitHub only.
    pub fn can_merge_pulls(&self) -> bool {
        self.links.kind == Some(HostKind::Github) && self.can_create_pulls()
    }

    pub fn is_gitlab(&self) -> bool {
        self.links.kind == Some(HostKind::Gitlab)
    }

    /// What the sidebar shows.
    pub fn sidebar(&self) -> SidebarHost {
        let ci = self.pulls.iter().filter_map(|p| Some((p.head_sha.clone(), self.ci_state(&p.head_sha)?))).collect();
        SidebarHost { state: self.state.clone(), pulls: self.pulls.clone(), ci, gitlab: self.is_gitlab() }
    }

    /// HostStatus.showDemo.
    pub fn show_demo(&mut self, pulls: Vec<HostPull>, ci: HashMap<String, CIResult>, cx: &mut Context<Self>) {
        self.demo = true;
        self.pulls = pulls;
        self.ci = ci;
        self.state = SidebarHostState::Ready;
        cx.notify();
    }

    /// HostStatus.use: another account can see different things, so its
    /// results start over.
    pub fn use_account(&mut self, account: Option<HostAccount>, cx: &mut Context<Self>) {
        if account.as_ref().map(HostAccount::id) == self.account.as_ref().map(HostAccount::id) {
            return;
        }
        self.account = account;
        self.found = None;
        self.state = SidebarHostState::Loading;
        self.pulls.clear();
        self.ci.clear();
        self.checked_at.clear();
        self.pulls_checked_at = None;
        cx.notify();
    }

    fn signed_out(&mut self, cx: &mut Context<Self>) {
        if self.state == SidebarHostState::SignedOut {
            return;
        }
        self.state = SidebarHostState::SignedOut;
        self.pulls.clear();
        self.ci.clear();
        self.checked_at.clear();
        self.pulls_checked_at = None;
        cx.notify();
    }

    /// A problem signing in always shows. Anything else (offline, say)
    /// leaves what's already on screen alone; the next refresh tries again.
    fn fail(&mut self, p: Problem, keep_data: bool, cx: &mut Context<Self>) {
        if keep_data && !p.sticky && self.state == SidebarHostState::Ready {
            return;
        }
        self.state = SidebarHostState::Failed(p.message);
        cx.notify();
    }

    fn paused(&self) -> bool {
        self.paused_until.is_some_and(|t| Instant::now() < t)
    }

    fn pause(&mut self) {
        self.paused_until = Some(Instant::now() + Duration::from_secs_f64(HostPollRules::RATE_LIMIT_PAUSE));
    }

    fn is_stale(&self, sha: &str) -> bool {
        match self.checked_at.get(sha) {
            None => true,
            Some(at) => HostPollRules::is_stale(self.ci_state(sha), at.elapsed().as_secs_f64()),
        }
    }

    /// HostStatus.refresh: brings the list and these commits' CI up to
    /// date, asking only for what's due.
    pub fn refresh(this: &Entity<Self>, wanted: HashSet<String>, force: bool, cx: &mut App) {
        let start = this.update(cx, |s, cx| {
            if s.demo || s.running || s.paused() {
                return None;
            }
            let Some(account) = s.account.clone() else {
                s.signed_out(cx);
                return None;
            };
            s.running = true;
            if s.state == SidebarHostState::SignedOut {
                s.state = SidebarHostState::Loading;
                cx.notify();
            }
            let due = force || s.pulls_checked_at.is_none_or(|t| t.elapsed().as_secs_f64() >= HostPollRules::PULLS_INTERVAL);
            Some((account, s.others.clone(), s.links.path.clone(), due))
        });
        let Some((mut account, others, path, due)) = start else { return };
        let this = this.clone();
        cx.spawn(async move |cx| {
            let acc = account.clone();
            let token = cx.background_executor().spawn(async move { accounts::tokens(&acc) }).await;
            let mut token = match token {
                Ok(Some(t)) => t.access,
                Ok(None) | Err(_) => {
                    // The keyring's or gh's own reason when there is one.
                    let message = match token {
                        Err(e) if !e.is_empty() => e,
                        _ => accounts::no_token(&account.host),
                    };
                    this.update(cx, |s, cx| {
                        s.running = false;
                        s.fail(Problem::new(message, true), false, cx);
                    });
                    return;
                }
            };
            if due {
                let (a, p, t) = (account.clone(), path.clone(), token.clone());
                let answer = cx.background_executor().spawn(async move { fetch_with_any(a, t, &others, &p) }).await;
                let (used, used_token, answer) = answer;
                let same = this.update(cx, |s, cx| {
                    // The repository switched accounts meanwhile: this answer is for the old one.
                    if s.account.as_ref().map(HostAccount::id) != Some(account.id()) {
                        return false;
                    }
                    if used.id() != account.id() {
                        s.account = Some(used.clone());
                        s.found = Some(used.clone());
                        cx.notify();
                    }
                    match answer {
                        Ok(Some(found)) => {
                            s.pulls_checked_at = Some(Instant::now());
                            if found != s.pulls || s.state != SidebarHostState::Ready {
                                s.pulls = found;
                                s.state = SidebarHostState::Ready;
                                cx.notify();
                            }
                        }
                        Ok(None) => s.pause(),
                        Err(p) => {
                            if p.hidden {
                                // Asked again with the next list, not on every tick.
                                s.pulls_checked_at = Some(Instant::now());
                            }
                            s.fail(p, true, cx)
                        }
                    }
                    true
                });
                if !same {
                    this.update(cx, |s, _| s.running = false);
                    return;
                }
                (account, token) = (used, used_token);
            }
            let commits = this
                .update(cx, |s, _| {
                    let mut all: Vec<String> = wanted.iter().cloned().chain(s.pulls.iter().map(|p| p.head_sha.clone())).filter(|c| !c.is_empty()).collect();
                    all.sort();
                    all.dedup();
                    all.retain(|c| s.is_stale(c));
                    all.sort_by_key(|c| s.checked_at.get(c).copied());
                    all.truncate(HostPollRules::MAX_COMMITS_PER_REFRESH);
                    for c in &all {
                        s.checked_at.insert(c.clone(), Instant::now());
                    }
                    all
                });
            if !commits.is_empty() {
                let (a, p, t) = (account.clone(), path.clone(), token);
                let answers = cx.background_executor().spawn(async move { fetch_ci(&a, &p, &t, &commits) }).await;
                this.update(cx, |s, cx| s.apply_ci(&account, answers, cx));
            }
            this.update(cx, |s, _| s.running = false);
        })
        .detach();
    }

    /// HostStatus.lookUp: the selected commit's CI, if it is due.
    pub fn look_up(this: &Entity<Self>, sha: String, cx: &mut App) {
        let start = this.update(cx, |s, _| {
            if s.demo || s.paused() || !s.is_stale(&sha) {
                return None;
            }
            let account = s.account.clone()?;
            s.checked_at.insert(sha.clone(), Instant::now());
            Some((account, s.links.path.clone()))
        });
        let Some((account, path)) = start else { return };
        let this = this.clone();
        cx.spawn(async move |cx| {
            let acc = account.clone();
            let answers = cx
                .background_executor()
                .spawn(async move {
                    match accounts::tokens(&acc) {
                        Ok(Some(t)) => fetch_ci(&acc, &path, &t.access, &[sha]),
                        _ => Vec::new(),
                    }
                })
                .await;
            this.update(cx, |s, cx| s.apply_ci(&account, answers, cx));
        })
        .detach();
    }

    fn apply_ci(&mut self, account: &HostAccount, answers: Vec<CiAnswer>, cx: &mut Context<Self>) {
        if self.account.as_ref().map(HostAccount::id) != Some(account.id()) {
            return;
        }
        let mut changed = false;
        for a in answers {
            if a.rate_limited {
                self.pause();
            }
            if a.rate_limited || a.failed {
                self.checked_at.remove(&a.sha);
                continue;
            }
            let result = CIResult::new(a.checks);
            if self.ci.get(&a.sha) != Some(&result) {
                self.ci.insert(a.sha, result);
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// HostStatus.createPull: the new request goes first in the list.
    /// The kind of host a release goes to, once signed in.
    pub fn account_kind(&self) -> Option<HostKind> {
        self.account.as_ref().map(|a| a.kind)
    }

    /// HostStatus.createRelease: the release for a tag that's on the server
    /// already. Ok: its page, if the answer has one.
    #[allow(clippy::too_many_arguments)]
    pub fn create_release(this: &Entity<Self>, tag: String, title: String, notes: String, draft: bool, prerelease: bool, cx: &mut App) -> Task<Result<Option<String>, String>> {
        let (account, path, host) = {
            let s = this.read(cx);
            (s.account.clone(), s.links.path.clone(), s.links.host.clone())
        };
        let Some(acc) = account else { return Task::ready(Err(accounts::no_token(&host))) };
        cx.background_executor().spawn(async move {
            let token = accounts::tokens(&acc)?.ok_or_else(|| accounts::no_token(&acc.host))?.access;
            let request = api::create_release_request(acc.kind, &acc.host, &path, &token, &tag, &title, &notes, draft, prerelease)
                .ok_or_else(|| trf("%@ isn't a repository path %@ can use.", &[&path, &acc.host]))?;
            let r = crate::net::send(&request).map_err(|e| trf("Couldn't reach %@: %@", &[&acc.host, &e]))?;
            match api::parse_created_release(r.status, &r.body, acc.kind) {
                api::CreateReleaseResult::Created(page) => Ok(page),
                api::CreateReleaseResult::AlreadyExists => Err(trf("%@ already has a release on %@.", &[&tag, &host])),
                api::CreateReleaseResult::SignedOut => Err(accounts::token_rejected(&acc.host)),
                api::CreateReleaseResult::Failed(m) => Err(m),
            }
        })
    }

    pub fn create_pull(this: &Entity<Self>, title: String, description: String, branch: String, base: String, draft: bool, cx: &mut App) -> Task<Result<HostPull, String>> {
        let (account, path, host) = {
            let s = this.read(cx);
            (s.account.clone(), s.links.path.clone(), s.links.host.clone())
        };
        let Some(account) = account else { return Task::ready(Err(accounts::no_token(&host))) };
        let this = this.clone();
        cx.spawn(async move |cx| {
            let acc = account.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let token = accounts::tokens(&acc)?.ok_or_else(|| accounts::no_token(&acc.host))?.access;
                    let request = api::create_pull_request(acc.kind, &acc.host, &path, &token, &title, &description, &branch, &base, draft)
                        .ok_or_else(|| trf("%@ isn't a repository path %@ can use.", &[&path, &acc.host]))?;
                    let r = crate::net::send(&request).map_err(|e| trf("Couldn't reach %@: %@", &[&acc.host, &e]))?;
                    match api::parse_created_pull(r.status, &r.body, acc.kind) {
                        CreatePullResult::Created(p) => Ok(p),
                        CreatePullResult::SignedOut => Err(accounts::token_rejected(&acc.host)),
                        CreatePullResult::Failed(m) => Err(m),
                    }
                })
                .await;
            if let Ok(pull) = &result {
                this.update(cx, |s, cx| {
                    s.pulls.insert(0, pull.clone());
                    s.pulls_checked_at = None;
                    cx.notify();
                });
            }
            result
        })
    }
}

/// The pull requests as `account` sees them. When the repository is hidden
/// from it (a private one answers "not found"), as the first of `others` that
/// can see it. With the account and token that worked.
fn fetch_with_any(account: HostAccount, token: String, others: &[HostAccount], path: &str) -> (HostAccount, String, Result<Option<Vec<HostPull>>, Problem>) {
    let first = fetch_pulls(&account, path, &token);
    if matches!(&first, Err(Problem { hidden: true, .. })) {
        for other in others {
            if let Ok(Some(t)) = accounts::tokens(other)
                && let Ok(Some(found)) = fetch_pulls(other, path, &t.access)
            {
                return (other.clone(), t.access, Ok(Some(found)));
            }
        }
    }
    (account, token, first)
}

impl HostStatus {
    /// This app's own: how the repository lets pull requests be merged, and
    /// whether this one can be now. Waits while GitHub is working that out.
    pub fn merge_info(this: &Entity<Self>, number: i64, cx: &mut App) -> Task<Result<(MergeRules, MergeStatus), String>> {
        let s = this.read(cx);
        if s.demo {
            let head_sha = s.pulls.iter().find(|p| p.number == number).map(|p| p.head_sha.clone()).unwrap_or_default();
            return Task::ready(Ok((MergeRules { methods: MergeMethod::ALL.to_vec(), deletes_branch: false }, MergeStatus { state: MergeState::Ready, head_sha })));
        }
        let (account, path) = (s.account.clone(), s.links.path.clone());
        let Some(acc) = account else { return Task::ready(Err(accounts::no_token(&s.links.host))) };
        cx.background_executor().spawn(async move {
            let token = accounts::tokens(&acc)?.ok_or_else(|| accounts::no_token(&acc.host))?.access;
            let rules = ask(&acc, api::merge_rules_request(acc.kind, &acc.host, &path, &token), &path, api::parse_merge_rules)?;
            let mut status = merge_status(&acc, &path, &token, number)?;
            for _ in 0..MERGE_CHECKS {
                if status.state != MergeState::Checking {
                    break;
                }
                std::thread::sleep(MERGE_CHECK_PAUSE);
                status = merge_status(&acc, &path, &token, number)?;
            }
            Ok((rules, status))
        })
    }

    /// Merges the pull request at `sha`. Ok only when GitHub says that it is
    /// merged; it then leaves the list of open ones.
    pub fn merge_pull(this: &Entity<Self>, number: i64, sha: String, method: MergeMethod, cx: &mut App) -> Task<Result<(), MergeProblem>> {
        let s = this.read(cx);
        let (account, path, demo) = (s.account.clone(), s.links.path.clone(), s.demo);
        let no_token = accounts::no_token(&s.links.host);
        let this = this.clone();
        cx.spawn(async move |cx| {
            if !demo {
                let Some(acc) = account else { return Err(MergeProblem::Other(no_token)) };
                cx.background_executor().spawn(async move { send_merge(&acc, &path, number, &sha, method) }).await?;
            }
            this.update(cx, |s, cx| s.forget_pull(number, cx));
            Ok(())
        })
    }

    /// No longer open: off the list now, not only after the next look.
    pub fn forget_pull(&mut self, number: i64, cx: &mut Context<Self>) {
        self.pulls.retain(|p| p.number != number);
        self.pulls_checked_at = None;
        cx.notify();
    }
}

/// How often to ask again while GitHub works out whether a pull request can
/// be merged (a few seconds after a push, as a rule), and the pause between.
const MERGE_CHECKS: usize = 8;
const MERGE_CHECK_PAUSE: Duration = Duration::from_millis(1500);

/// Sends one of the merge questions and reads its answer.
fn ask<T>(acc: &HostAccount, request: Option<api::Request>, path: &str, parse: impl Fn(&[u8]) -> Option<T>) -> Result<T, String> {
    let request = request.ok_or_else(|| trf("%@ isn't a repository path %@ can use.", &[&path, &acc.host]))?;
    let r = crate::net::send(&request).map_err(|e| trf("Couldn't reach %@: %@", &[&acc.host, &e]))?;
    if r.status == 401 {
        return Err(accounts::token_rejected(&acc.host));
    }
    (200..300).contains(&r.status).then(|| parse(&r.body)).flatten().ok_or_else(|| api::error_message(&r.body).unwrap_or_else(|| format!("HTTP {}", r.status)))
}

fn merge_status(acc: &HostAccount, path: &str, token: &str, number: i64) -> Result<MergeStatus, String> {
    ask(acc, api::merge_status_request(acc.kind, &acc.host, path, token, number), path, api::parse_merge_status)
}

fn send_merge(acc: &HostAccount, path: &str, number: i64, sha: &str, method: MergeMethod) -> Result<(), MergeProblem> {
    let other = MergeProblem::Other;
    let token = accounts::tokens(acc).map_err(other)?.ok_or_else(|| other(accounts::no_token(&acc.host)))?.access;
    let request = api::merge_pull_request(acc.kind, &acc.host, path, &token, number, sha, method)
        .ok_or_else(|| other(trf("%@ isn't a repository path %@ can use.", &[&path, &acc.host])))?;
    let problem = match crate::net::send(&request) {
        Ok(r) => match api::parse_merged(r.status, &r.body) {
            MergeResult::Merged => return Ok(()),
            MergeResult::HeadMoved => return Err(MergeProblem::HeadMoved),
            MergeResult::SignedOut => return Err(other(accounts::token_rejected(&acc.host))),
            MergeResult::NotAllowed(m) => trf("%@ doesn't let this account merge here: %@", &[&acc.host, &m]),
            MergeResult::Failed(m) => m,
        },
        Err(e) => trf("Couldn't reach %@: %@", &[&acc.host, &e]),
    };
    // The answer may have been lost on its way, or someone else was quicker:
    // the pull request itself says what is true.
    match merge_status(acc, path, &token, number) {
        Ok(s) if s.state == MergeState::Merged => Ok(()),
        _ => Err(other(problem)),
    }
}

/// HostStatus.loadPulls, off the main thread. Ok(None): rate limited.
fn fetch_pulls(account: &HostAccount, path: &str, token: &str) -> Result<Option<Vec<HostPull>>, Problem> {
    let (kind, host) = (account.kind, account.host.as_str());
    let mut request = api::pulls_request(kind, host, path, token);
    let mut found = Vec::new();
    let mut pages = 0;
    while let Some(r) = request.take() {
        if pages >= api::MAX_PULL_PAGES {
            break;
        }
        let resp = crate::net::send(&r).map_err(|e| Problem::new(trf("Couldn't reach %@: %@", &[&host, &e]), false))?;
        if resp.status == 401 {
            return Err(Problem::new(accounts::token_rejected(host), true));
        }
        if api::is_rate_limited(resp.status, resp.header("x-ratelimit-remaining"), resp.header("retry-after")) {
            return Ok(None);
        }
        if api::pulls_are_off(kind, resp.status) {
            break;
        }
        // GitHub answers 403 when a token leaves this repository out.
        if matches!(resp.status, 403 | 404) {
            let message = trf("%@ can't see %@ on %@. Pick another account in the status bar, or give its token access to this repository.", &[&account.username, &path, &host]);
            return Err(Problem { message, sticky: true, hidden: true });
        }
        let page = (200..300).contains(&resp.status).then(|| api::parse_pulls(&resp.body, kind)).flatten();
        let Some(page) = page else {
            let msg = api::error_message(&resp.body).unwrap_or_else(|| trf("%@ didn't return a list (HTTP %lld).", &[&host, &resp.status]));
            return Err(Problem::new(msg, false));
        };
        found.extend(page);
        pages += 1;
        request = api::next_page_request(resp.header("link"), kind, host, token);
    }
    Ok(Some(found))
}

struct CiAnswer {
    sha: String,
    checks: Vec<CICheck>,
    rate_limited: bool,
    failed: bool,
}

/// HostStatus.loadCI/ask: five commits at a time. Anything but a clear
/// answer counts as "no checks known".
fn fetch_ci(account: &HostAccount, path: &str, token: &str, commits: &[String]) -> Vec<CiAnswer> {
    let ask = |sha: &String| {
        let mut a = CiAnswer { sha: sha.clone(), checks: Vec::new(), rate_limited: false, failed: false };
        for r in api::ci_requests(account.kind, &account.host, path, sha, token) {
            let Ok(resp) = crate::net::send(&r) else {
                a.failed = true;
                return a;
            };
            if api::is_rate_limited(resp.status, resp.header("x-ratelimit-remaining"), resp.header("retry-after")) {
                a.rate_limited = true;
                return a;
            }
            if (200..300).contains(&resp.status) {
                a.checks.extend(api::parse_checks(&resp.body, &account.host));
            }
        }
        a
    };
    let mut out = Vec::new();
    for batch in commits.chunks(5) {
        std::thread::scope(|scope| {
            let handles: Vec<_> = batch.iter().map(|sha| scope.spawn(|| ask(sha))).collect();
            out.extend(handles.into_iter().filter_map(|h| h.join().ok()));
        });
    }
    out
}

fn kind_name(k: HostKind) -> &'static str {
    match k {
        HostKind::Github => "github",
        HostKind::Gitlab => "gitlab",
        HostKind::Gitea => "gitea",
    }
}

/// DebugSnapshot.applyHostDemo: three pull requests from the first local
/// branches (the third a draft) and CI on the first two and the base.
/// `branches` are (name, tip, subject) without the base branch.
pub fn demo_data(branches: &[(String, String, String)], base: &str, base_tip: Option<&str>) -> (Vec<HostPull>, HashMap<String, CIResult>) {
    let pulls = branches
        .iter()
        .take(3)
        .enumerate()
        .map(|(n, (name, tip, subject))| HostPull {
            number: 12 + n as i64,
            title: if subject.is_empty() { name.clone() } else { subject.clone() },
            author: "anna".into(),
            branch: name.clone(),
            base: base.into(),
            head_sha: tip.clone(),
            web_url: Some(format!("https://example.com/pull/{}", 12 + n)),
            is_draft: n == 2,
            is_from_fork: false,
        })
        .collect();
    let check = |name: &str, state| CICheck::new(name, state, Some("https://example.com/run"));
    let mut ci = HashMap::new();
    if let Some((_, tip, _)) = branches.first() {
        ci.insert(tip.clone(), CIResult::new(vec![check("build", CIState::Success), check("test", CIState::Failure), check("lint", CIState::Success)]));
    }
    if let Some((_, tip, _)) = branches.get(1) {
        ci.insert(tip.clone(), CIResult::new(vec![check("build", CIState::Pending), check("lint", CIState::Success)]));
    }
    if let Some(tip) = base_tip {
        ci.insert(tip.to_string(), CIResult::new(vec![check("build", CIState::Success)]));
    }
    (pulls, ci)
}

/// CIState.symbol / .color / .title (HostMarks): lucide stand-ins for the
/// filled SF Symbols.
pub fn ci_style(s: CIState, p: &Palette) -> (&'static str, Rgba, &'static str) {
    match s {
        CIState::Success => ("circle-check", p.added, tr("Passed")),
        CIState::Failure => ("circle-x", p.deleted, tr("Failed")),
        CIState::Pending => ("clock", p.modified, tr("Running")),
    }
}

/// CIIcon: a filled circle in the state's color with a white glyph
/// (xmark.circle.fill, checkmark.circle.fill, clock.fill).
pub fn ci_badge(state: CIState, size: f32, opacity: f32, p: &Palette) -> gpui_kit::Div {
    use gpui_kit::prelude::*;
    let (_, c, _) = ci_style(state, p);
    let glyph = match state {
        CIState::Success => "check",
        CIState::Failure => "x",
        CIState::Pending => "clock",
    };
    gpui_kit::div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(gpui_kit::px(size))
        .rounded_full()
        .bg(crate::theme::alpha(c, opacity))
        .child(super::icon(glyph, size * 0.72, crate::theme::white(1., opacity)))
}

/// CIResult.summary: "1 failed, 4 passed".
pub fn ci_summary(r: &CIResult) -> String {
    let mut parts = Vec::new();
    for (state, word) in [(CIState::Failure, "failed"), (CIState::Pending, "running"), (CIState::Success, "passed")] {
        let n = r.count(state);
        if n > 0 {
            parts.push(format!("{n} {word}"));
        }
    }
    parts.join(", ")
}

/// PullChip's color: accent when open, grey for a draft.
pub fn pull_color(pull: &HostPull, p: &Palette) -> Rgba {
    if pull.is_draft { p.secondary } else { p.accent }
}

// ------------------------------------------------------------ inspector


use gpui_kit::prelude::*;

use super::{cowork_parts, help, icon, text, HistoryView};
use crate::theme;

/// linkableBranchNames: local branches, and remote ones with and without
/// the remote's name. Tags don't count.
pub fn linkable_branch_names(refs: &[git_cowork_core::git::RefLabel]) -> HashSet<String> {
    use git_cowork_core::git::RefKind;
    let mut names = HashSet::new();
    for r in refs {
        match r.kind {
            RefKind::Local => {
                names.insert(r.name.clone());
            }
            RefKind::Remote => {
                names.insert(r.name.clone());
                if let Some((_, rest)) = r.name.split_once('/') {
                    names.insert(rest.to_string());
                }
            }
            RefKind::Tag => {}
        }
    }
    names
}

/// CoworkLinkRow: "Task  [chip] CW-… Title  ›", clickable.
pub(super) fn link_row(id: SharedString, label: &'static str, chip: Div, tag: Option<String>, title: String, tooltip: String, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(super::m::ROW))
        .cursor_pointer()
        .group("link")
        .child(text(label, 11., p.secondary).w(px(LINK_LABEL)).flex_none())
        .child(chip)
        .when_some(tag, |d, t| d.child(text(t, 11., p.secondary).font_family(theme::MONO).font_weight(FontWeight::MEDIUM).flex_none()))
        .child(text(title, 13., p.text).flex_1().min_w_0().truncate().group_hover("link", |s| s.underline()))
        .child(icon("chevron-right", 10., p.tertiary))
        .tooltip(help::help(tooltip, p.dark))
}

/// Most unfinished or failed checks listed (HostLinks.shownChecks).
const SHOWN_CHECKS: usize = 5;
/// InspectorStyle.linkLabelWidth.
const LINK_LABEL: f32 = 48.;

impl HistoryView {
    /// CoworkLinks + HostLinks: the tasks and open reviews of a commit's
    /// branches, their pull requests and its CI. None when nothing is known.
    pub(super) fn commit_links(&self, sha: &str, refs: &[git_cowork_core::git::RefLabel], p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        use git_cowork_core::cowork::models::ReviewStatus;
        let branches = linkable_branch_names(refs);
        let mut rows: Vec<AnyElement> = Vec::new();
        let row = link_row;
        if !branches.is_empty() {
            let snap = &self.cowork.snapshot;
            for t in snap.tasks.iter().filter(|t| t.branch.as_ref().is_some_and(|b| branches.contains(b))) {
                let (ic, c) = cowork_parts::status_style(t.status);
                let id = t.id.clone();
                rows.push(
                    row(format!("link-task-{}", t.id).into(), tr("Task"), cowork_parts::chip(tr(t.status.title()), Some(ic), c, p), Some(t.id.clone()), t.title.clone(), trf("Show %@ on the board", &[&t.id]), p)
                        .on_click(cx.listener(move |this, _, _, cx| this.show_task(&id, cx)))
                        .into_any_element(),
                );
            }
            for r in snap.reviews.iter().filter(|r| r.status == ReviewStatus::Open && branches.contains(&r.branch)) {
                let (ic, c, title) = cowork_parts::verdict_style(r.overall(), p);
                let id = r.id.clone();
                rows.push(
                    row(format!("link-review-{}", r.id).into(), tr("Review"), cowork_parts::chip(title, Some(ic), c, p), None, r.title.clone(), trf("Show the review of %@", &[&r.branch]), p)
                        .on_click(cx.listener(move |this, _, _, cx| this.show_review(&id, cx)))
                        .into_any_element(),
                );
            }
        }
        if let Some(h) = &self.host {
            let h = h.read(cx);
            let open_on = trf("Open on %@", &[&h.links.host]);
            let mut pulls: Vec<&HostPull> = branches.iter().filter_map(|b| h.pull_for_branch(b)).collect();
            pulls.sort_by_key(|pl| pl.number);
            pulls.dedup_by_key(|pl| pl.number);
            for pl in pulls {
                let chip = if pl.is_draft { cowork_parts::chip(tr("Draft"), Some("pencil"), p.secondary, p) } else { cowork_parts::chip(tr("Open"), Some("circle"), p.accent, p) };
                let url = pl.web_url.clone();
                let number = pl.number;
                let link = row(format!("link-pull-{number}").into(), if h.is_gitlab() { "MR" } else { "PR" }, chip, Some(format!("#{number}")), pl.title.clone(), open_on.clone(), p)
                    .on_click(move |_, _, _| {
                        if let Some(u) = &url {
                            let _ = crate::external::open(u);
                        }
                    });
                // This app's own: merge it right here.
                let merge = (h.can_merge_pulls() && !pl.is_draft).then(|| {
                    super::sheets::merge::small_button(SharedString::from(format!("link-merge-{number}")), tr("Merge…"), p.accent, p)
                        .on_click(cx.listener(move |this, _, window, cx| this.open_sheet(super::sheets::SheetKind::MergePull { number }, window, cx)))
                });
                rows.push(div().flex().items_center().gap(px(8.)).child(link.flex_1().min_w_0()).children(merge).into_any_element());
            }
            if let Some(result) = h.ci.get(sha)
                && let Some(state) = result.state()
            {
                let (ic, c, title) = ci_style(state, p);
                let open: Vec<&CICheck> = result.checks.iter().filter(|ch| ch.state != CIState::Success).collect();
                let target = open.first().and_then(|ch| ch.url.clone()).unwrap_or_else(|| h.links.commit_url(sha));
                rows.push(
                    row("link-ci".into(), tr("CI"), cowork_parts::chip(title, Some(ic), c, p), None, ci_summary(result), open_on.clone(), p)
                        .on_click(move |_, _, _| {
                            let _ = crate::external::open(&target);
                        })
                        .into_any_element(),
                );
                for (n, check) in open.into_iter().take(SHOWN_CHECKS).enumerate() {
                    let (ic, c, title) = ci_style(check.state, p);
                    let url = check.url.clone();
                    rows.push(
                        div()
                            .id(("link-check", n))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(super::m::ROW))
                            .when(url.is_some(), |d| d.cursor_pointer().hover(|s| s.underline()))
                            .child(div().w(px(LINK_LABEL)).flex_none())
                            .child(icon(ic, 12., c))
                            .child(text(check.name.clone(), 11., p.secondary).min_w_0().truncate())
                            .tooltip(help::help(format!("{}: {title}", check.name), p.dark))
                            .on_click(move |_, _, _| {
                                if let Some(u) = &url {
                                    let _ = crate::external::open(u);
                                }
                            })
                            .into_any_element(),
                    );
                }
            }
        }
        (!rows.is_empty()).then(|| div().flex().flex_col().children(rows))
    }
}

