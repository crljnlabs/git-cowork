//! RepoAutoFetch.swift: background `git fetch --all --prune` shortly after a
//! window opens, then every few minutes (Settings › Git) while it is in front (when, is
//! git_cowork_core::auto_fetch). It never asks for a password; when signing
//! in fails it pauses until a fetch, pull or push of the user's works.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use gpui_kit::*;

use git_cowork_core::auto_fetch::{self, Conditions};
use git_cowork_core::failure::{FetchFailure, classify_fetch};
use git_cowork_core::remote_links::RemoteLinks;
use git_cowork_core::run::GitError;

use super::HistoryView;
use super::changes::Refresh;

pub struct AutoFetcher {
    pub running: bool,
    /// Why background fetching stopped (a sign-in problem), with git's message.
    pub paused: Option<String>,
    opened_at: SystemTime,
    /// The shared .git folder, so windows on worktrees of one repo share a clock.
    key: Option<PathBuf>,
    git_dir: Option<PathBuf>,
    _timer: Option<Task<()>>,
}

impl Default for AutoFetcher {
    fn default() -> Self {
        Self { running: false, paused: None, opened_at: SystemTime::now(), key: None, git_dir: None, _timer: None }
    }
}

/// Last fetch per repository from this app.
static LAST_FETCH: Mutex<Option<HashMap<PathBuf, SystemTime>>> = Mutex::new(None);

fn remember_fetch(key: &PathBuf) {
    if let Ok(mut m) = LAST_FETCH.lock() {
        m.get_or_insert_with(HashMap::new).insert(key.clone(), SystemTime::now());
    }
}

fn interval() -> Duration {
    Duration::from_secs(git_cowork_core::settings::current().fetch_minutes * 60)
}

fn folder(repo: &Path, arg: &str) -> Option<PathBuf> {
    let out = git_cowork_core::run::text(repo, &["rev-parse", "--path-format=absolute", arg]);
    (!out.trim().is_empty()).then(|| PathBuf::from(out.trim()))
}

fn fetch(repo: &Path) -> Result<(), GitError> {
    // Never ask for credentials: no credential manager window, no ssh-askpass dialog.
    let quiet = [("GCM_INTERACTIVE", "never"), ("SSH_ASKPASS_REQUIRE", "never")];
    git_cowork_core::log::run_env(repo, &["fetch", "--all", "--prune"], None, &quiet).map(|_| ())
}

/// Servers where signing in failed during the workspaces' fetch: left alone
/// until a fetch, pull or push of the user's works, or the SSH setup changes.
static PAUSED_HOSTS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub fn resume_hosts() {
    if let Ok(mut h) = PAUSED_HOSTS.lock() {
        h.clear();
    }
}

/// The servers of a repository's remotes, from `git config --get-regexp`.
fn hosts(config: &str) -> Vec<String> {
    let none = HashMap::new();
    config.lines().filter_map(|l| l.split_once(' ')).filter_map(|(_, url)| RemoteLinks::new(url, &none)).map(|l| l.host.to_lowercase()).collect()
}

/// Fetches the workspaces' repositories that no tab shows, one after the
/// other, while the app is in front (this app's own): so the overview's
/// ↑ and ↓ are right without opening each. Tabs fetch theirs themselves.
pub fn start_for_workspaces(cx: &mut App) {
    let opened_at = SystemTime::now();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(auto_fetch::TICK).await;
            let mut fetched = false;
            for repo in cx.background_executor().spawn(async { workspace_repos() }).await {
                // Asked for each: the app may have gone to the back meanwhile.
                let (front, open) = cx.update(|cx| {
                    let front = cx.active_window().is_some() || std::env::var_os("GIT_COWORK_ASSUME_ACTIVE").is_some();
                    let open: Vec<PathBuf> = super::tabs::open_history_views(cx).iter().filter_map(|v| v.read(cx).auto_fetch.key.clone()).collect();
                    (front, open)
                });
                if !front {
                    break;
                }
                fetched |= cx.background_executor().spawn(async move { fetch_unopened(&repo, &open, opened_at) }).await;
            }
            if fetched {
                cx.update(super::tabs::reload_projects);
            }
        }
    })
    .detach();
}

fn workspace_repos() -> Vec<PathBuf> {
    let all: BTreeSet<String> = git_cowork_core::workspace::load().into_iter().flat_map(|w| w.repos).collect();
    all.into_iter().map(PathBuf::from).filter(|r| r.is_dir()).collect()
}

/// Fetches `repo` when it is due; true when that worked.
fn fetch_unopened(repo: &Path, open: &[PathBuf], opened_at: SystemTime) -> bool {
    let Some(key) = folder(repo, "--git-common-dir").filter(|k| !open.contains(k)) else { return false };
    let remotes = git_cowork_core::run::text(repo, &["config", "--get-regexp", r"^remote\..+\.url$"]);
    let hosts = hosts(&remotes);
    let clock = AutoFetcher { git_dir: Some(key.clone()), key: Some(key.clone()), ..Default::default() };
    let c = Conditions {
        enabled: git_cowork_core::settings::current().auto_fetch && super::cowork::sync_enabled(),
        app_active: true,
        has_remotes: !remotes.trim().is_empty(),
        action_running: false,
        paused_for_sign_in: PAUSED_HOSTS.lock().is_ok_and(|p| hosts.iter().any(|h| p.contains(h))),
        interval: interval(),
        opened_at,
        last_fetch: clock.last_fetch(),
    };
    if !auto_fetch::is_due(&c, SystemTime::now()) {
        return false;
    }
    remember_fetch(&key);
    match fetch(repo) {
        Ok(()) => true,
        Err(e) => {
            if classify_fetch(&e.message) == FetchFailure::SignIn
                && let Ok(mut p) = PAUSED_HOSTS.lock()
            {
                p.extend(hosts);
            }
            false
        }
    }
}

impl AutoFetcher {
    /// Last fetch from anywhere: this app, or the terminal (FETCH_HEAD's date).
    fn last_fetch(&self) -> Option<SystemTime> {
        let ours = self.key.as_ref().and_then(|k| LAST_FETCH.lock().ok().and_then(|m| m.as_ref().and_then(|m| m.get(k).copied())));
        let head = self.git_dir.as_ref().and_then(|d| std::fs::metadata(d.join("FETCH_HEAD")).ok()).and_then(|m| m.modified().ok());
        ours.into_iter().chain(head).max()
    }
}

impl HistoryView {
    /// Starts the 30 s tick (after the first delay).
    pub(super) fn start_auto_fetch(&mut self, cx: &mut Context<Self>) {
        let root = self.repo.path.clone();
        self.auto_fetch._timer = Some(cx.spawn(async move |this, cx| {
            let r = root.clone();
            let (key, git_dir) = cx
                .background_executor()
                .spawn(async move {
                    (folder(&r, "--git-common-dir"), folder(&r, "--git-dir"))
                })
                .await;
            if this
                .update(cx, |this, _| {
                    this.auto_fetch.key = key;
                    this.auto_fetch.git_dir = git_dir;
                })
                .is_err()
            {
                return;
            }
            cx.background_executor().timer(auto_fetch::FIRST_DELAY).await;
            loop {
                if this.update(cx, |this, cx| this.auto_fetch_tick(cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(auto_fetch::TICK).await;
            }
        }));
    }

    fn auto_fetch_tick(&mut self, cx: &mut Context<Self>) {
        // RepoAutoFetch: pull requests and CI on every tick while in front.
        if self.watch.active || std::env::var_os("GIT_COWORK_ASSUME_ACTIVE").is_some() {
            self.update_host_status(false, cx);
        }
        let a = &self.auto_fetch;
        let c = Conditions {
            // GIT_COWORK_NO_SYNC (snapshots, tests): no network in the background at all.
            enabled: git_cowork_core::settings::current().auto_fetch && super::cowork::sync_enabled(),
            // GIT_COWORK_ASSUME_ACTIVE: test harnesses without a window manager.
            app_active: self.watch.active || std::env::var_os("GIT_COWORK_ASSUME_ACTIVE").is_some(),
            has_remotes: !self.repo.remote_names.is_empty(),
            action_running: self.busy || a.running,
            paused_for_sign_in: a.paused.is_some(),
            interval: interval(),
            opened_at: a.opened_at,
            last_fetch: a.last_fetch(),
        };
        if !auto_fetch::is_due(&c, SystemTime::now()) {
            return;
        }
        self.auto_fetch.running = true;
        if let Some(k) = &self.auto_fetch.key {
            remember_fetch(k);
        }
        let root = self.repo.path.clone();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move { fetch(&root) })
                .await;
            this.update(cx, |this, cx| {
                this.auto_fetch.running = false;
                match r {
                    Ok(_) => {
                        this.refresh(Refresh::All, cx);
                        this.update_host_status(true, cx);
                        this.count_submodule_news(true, cx);
                    }
                    Err(e) => {
                        // Offline and other errors stay in the command log; the next tick retries.
                        if classify_fetch(&e.message) == FetchFailure::SignIn {
                            this.auto_fetch.paused = Some(e.message.trim().to_string());
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// RepoAutoFetch.note: a fetch, pull or push the user ran. The timer
    /// starts over after a fetch, and a sign-in pause ends once one worked.
    pub(super) fn note_remote_action(&mut self, label: &str, succeeded: bool) {
        let l = label.to_lowercase();
        if !(l.contains("fetch") || l.contains("pull") || l.contains("push")) {
            return;
        }
        if (l.contains("fetch") || l.contains("pull"))
            && let Some(k) = &self.auto_fetch.key
        {
            remember_fetch(k);
        }
        if succeeded {
            self.auto_fetch.paused = None;
            resume_hosts();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PAUSED_HOSTS, Path, SystemTime, fetch_unopened, folder, hosts, resume_hosts};

    /// A server that refuses the sign-in is asked once, not for each of its
    /// repositories; a fetch of the user's that works ends the pause.
    #[test]
    fn a_refused_server_is_left_alone() {
        assert_eq!(hosts("remote.origin.url git@GitHub.com:a/b.git\nremote.x.url /srv/x.git\nremote.y.url https://git.example.com:8443/a/b"), ["github.com", "git.example.com"]);
        let dir = std::env::temp_dir().join(format!("git-cowork-hosts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |repo: &Path, args: &[&str]| assert!(git_cowork_core::run::execute(repo, args, None).ok(), "{args:?}");
        let (server, repo) = (dir.join("server.git"), dir.join("repo"));
        git(&dir, &["init", "-q", "--bare", "server.git"]);
        git(&dir, &["init", "-q", "repo"]);
        // Looks like a server, goes to a local folder: no network here.
        git(&repo, &["remote", "add", "origin", "https://refused.example/a/b.git"]);
        git(&repo, &["config", &format!("url.{}.insteadOf", server.display()), "https://refused.example/a/b.git"]);
        let start = SystemTime::UNIX_EPOCH;
        PAUSED_HOSTS.lock().unwrap().insert("refused.example".into());
        assert!(!fetch_unopened(&repo, &[], start));
        resume_hosts();
        let key = folder(&repo, "--git-common-dir").unwrap();
        assert!(!fetch_unopened(&repo, &[key], start), "a tab shows it");
        assert_eq!(fetch_unopened(&repo, &[], start), super::super::cowork::sync_enabled());
        assert!(!fetch_unopened(&repo, &[], start), "just fetched");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
