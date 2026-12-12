//! RepoAutoFetch.swift: background `git fetch --all --prune` shortly after a
//! window opens, then every 5 minutes while it is in front (when, is
//! git_cowork_core::auto_fetch). It never asks for a password; when signing
//! in fails it pauses until a fetch, pull or push of the user's works.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

use gpui_kit::*;

use git_cowork_core::auto_fetch::{self, Conditions};
use git_cowork_core::failure::{FetchFailure, classify_fetch};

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
                    let dir = |a: &str| {
                        let out = git_cowork_core::run::text(&r, &["rev-parse", "--path-format=absolute", a]);
                        (!out.trim().is_empty()).then(|| PathBuf::from(out.trim()))
                    };
                    (dir("--git-common-dir"), dir("--git-dir"))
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
                .spawn(async move {
                    // Never ask for credentials: no credential manager window, no ssh-askpass dialog.
                    let quiet = [("GCM_INTERACTIVE", "never"), ("SSH_ASKPASS_REQUIRE", "never")];
                    git_cowork_core::log::run_env(&root, &["fetch", "--all", "--prune"], None, &quiet)
                })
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
        }
    }
}
