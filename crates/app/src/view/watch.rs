//! RepoModel's file watching (FileWatcher.swift, handleFileEvents,
//! RefreshPacing) with inotify through the `notify` crate: the worktrees
//! and git's common folder are watched; git's own files mean a refresh,
//! files in a worktree only when git doesn't ignore them, and the cowork
//! ref means re-reading tasks. Changes are picked up in batches every
//! 0.3 s, like FSEvents' latency.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui_kit::*;

use git_cowork_core::ignored_paths::{Answer, IgnoredPaths, pacing};
use notify::{RecursiveMode, Watcher};

use super::HistoryView;
use super::changes::Refresh;

#[derive(Default)]
pub struct Watch {
    watcher: Option<notify::RecommendedWatcher>,
    roots: Vec<PathBuf>,
    common_dir: Option<PathBuf>,
    ignored: IgnoredPaths,
    /// Bumped when `ignored` is forgotten, so an answer asked under old rules is dropped.
    epoch: u64,
    due: Option<Task<()>>,
    changed_at: Option<Instant>,
    last_refresh: Option<Instant>,
    last_duration: f64,
    /// When the last read of the repository (any refresh) started.
    pub pass_start: Option<Instant>,
    /// The window is focused: changes that keep coming are read more often.
    pub active: bool,
    _drain: Option<Task<()>>,
    _setup: Option<Task<()>>,
}

/// Watched folders: the worktrees and git's common folder, none inside another.
fn watch_roots(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.sort();
    paths.dedup();
    let all = paths.clone();
    paths.retain(|p| !all.iter().any(|q| q != p && p.starts_with(q)));
    paths
}

impl HistoryView {
    /// RepoModel.restartWatcher: (re)starts watching when the set of folders changed.
    pub(super) fn restart_watcher(&mut self, cx: &mut Context<Self>) {
        let root = self.repo.path.clone();
        let worktrees: Vec<PathBuf> = self.repo.worktrees.iter().filter(|w| !w.is_bare).map(|w| w.path.clone()).collect();
        self.watch._setup = Some(cx.spawn(async move |this, cx| {
            let r = root.clone();
            let common = cx
                .background_executor()
                .spawn(async move {
                    let out = git_cowork_core::run::text(&r, &["rev-parse", "--path-format=absolute", "--git-common-dir"]);
                    let p = PathBuf::from(out.trim());
                    (!out.trim().is_empty()).then(|| std::fs::canonicalize(&p).unwrap_or(p))
                })
                .await;
            this.update(cx, |this, cx| {
                let mut paths = vec![root.clone()];
                paths.extend(common.clone());
                paths.extend(worktrees.into_iter().filter(|p| p.exists()));
                let roots = watch_roots(paths);
                if roots == this.watch.roots && this.watch.watcher.is_some() {
                    return;
                }
                this.watch.common_dir = common;
                this.watch.roots = roots.clone();
                this.forget_ignored();
                let (tx, rx) = mpsc::channel::<PathBuf>();
                let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                    if let Ok(ev) = res {
                        // Reads don't change anything we show.
                        if matches!(ev.kind, notify::EventKind::Access(_)) {
                            return;
                        }
                        for p in ev.paths {
                            let _ = tx.send(p);
                        }
                    }
                });
                let Ok(mut watcher) = watcher else {
                    this.watch.watcher = None;
                    return;
                };
                for r in &roots {
                    // A folder that can't be watched (gone, or too many watches) is skipped.
                    let _ = watcher.watch(r, RecursiveMode::Recursive);
                }
                this.watch.watcher = Some(watcher);
                this.watch._drain = Some(cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_millis(300)).await;
                        let batch: Vec<PathBuf> = rx.try_iter().collect();
                        if batch.is_empty() {
                            continue;
                        }
                        if this.update(cx, |this, cx| this.handle_file_events(batch, cx)).is_err() {
                            break;
                        }
                    }
                }));
            })
            .ok();
        }));
    }

    fn forget_ignored(&mut self) {
        self.watch.epoch += 1;
        self.watch.ignored.forget();
    }

    /// handleFileEvents: sorts a batch of changed paths.
    fn handle_file_events(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let root = self.repo.path.clone();
        // Deepest first: a worktree can sit inside another one's folder.
        let mut roots: Vec<PathBuf> = self.repo.worktrees.iter().map(|w| w.path.clone()).collect();
        roots.push(root.clone());
        roots.sort_by_key(|p| std::cmp::Reverse(p.as_os_str().len()));
        roots.dedup();
        let common = self.watch.common_dir.clone();
        let (mut git_changed, mut rules_changed, mut cowork_changed) = (false, false, false);
        let mut files: HashMap<PathBuf, Vec<String>> = HashMap::new();
        for p in paths {
            let s = p.to_string_lossy();
            if s.contains("/.git/objects/") || s.ends_with(".lock") || s.contains("/.git/logs/") || s.ends_with("/FETCH_HEAD") {
                continue;
            }
            if s.contains("/refs/cowork/") {
                cowork_changed = true;
                continue;
            }
            // Packed refs of the cowork ref land in packed-refs too: that's a git change.
            if common.as_ref().is_some_and(|c| p.starts_with(c)) {
                // Objects and logs inside a separate common dir (linked worktrees' view).
                let rel = common.as_ref().and_then(|c| p.strip_prefix(c).ok()).map(|r| r.to_string_lossy().into_owned()).unwrap_or_default();
                if rel.starts_with("objects") || rel.starts_with("logs") {
                    continue;
                }
                git_changed = true;
                continue;
            }
            let Some(wt) = roots.iter().find(|r| p.starts_with(r)) else {
                git_changed = true;
                continue;
            };
            if s.ends_with("/.gitignore") {
                rules_changed = true;
            }
            files.entry(wt.clone()).or_default().push(s.into_owned());
        }
        if git_changed || rules_changed {
            self.forget_ignored();
        }
        if cowork_changed && self.cowork.loaded {
            self.reload_cowork(false, cx);
        }
        if git_changed {
            // The refresh reads this worktree's files anyway.
            files.remove(&root);
            self.schedule_refresh(cx);
        }
        for (wt, paths) in files {
            self.sort_out(wt, paths, cx);
        }
    }

    /// hasRelevantChange: refresh unless git ignores every one of `paths`;
    /// asks `git check-ignore` about the ones it hasn't seen yet.
    fn sort_out(&mut self, wt: PathBuf, paths: Vec<String>, cx: &mut Context<Self>) {
        let wt_s = wt.to_string_lossy().into_owned();
        let mut unknown = Vec::new();
        for p in &paths {
            match if *p == wt_s { Answer::Relevant } else { self.watch.ignored.answer(p) } {
                Answer::Relevant => {
                    self.changed_in(&wt, cx);
                    return;
                }
                Answer::Ignored => {}
                Answer::Unknown => unknown.push(p.clone()),
            }
        }
        if unknown.is_empty() {
            return;
        }
        unknown.truncate(200);
        let asked = IgnoredPaths::questions(&unknown, &wt_s);
        let epoch = self.watch.epoch;
        cx.spawn(async move |this, cx| {
            let (w, a) = (wt.clone(), asked.clone());
            let reply = cx
                .background_executor()
                .spawn(async move {
                    let input = a.join("\0") + "\0";
                    git_cowork_core::run::execute(&w, &["check-ignore", "-z", "--stdin"], Some(input.as_bytes()))
                })
                .await;
            this.update(cx, |this, cx| {
                // 0: some are ignored, 1: none is. Anything else: can't tell, so refresh.
                if reply.code != 0 && reply.code != 1 {
                    this.changed_in(&wt, cx);
                    return;
                }
                let ignored: Vec<String> = reply.text().split('\0').filter(|s| !s.is_empty()).map(str::to_string).collect();
                let mut learned = this.watch.ignored.clone();
                learned.learn(&asked, &ignored);
                let relevant = unknown.iter().any(|p| learned.answer(p) != Answer::Ignored);
                if epoch == this.watch.epoch {
                    this.watch.ignored = learned;
                }
                if relevant {
                    this.changed_in(&wt, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// A relevant change in `wt`: this worktree is read again; another one's
    /// counts come with the same read (Repo::load reads every worktree).
    fn changed_in(&mut self, _wt: &Path, cx: &mut Context<Self>) {
        self.schedule_refresh(cx);
    }

    /// scheduleRefresh: one change shows after a short settle time; while
    /// changes keep coming, pacing spaces the reads out. The one waiting
    /// covers every change until it runs.
    fn schedule_refresh(&mut self, cx: &mut Context<Self>) {
        self.watch.changed_at = Some(Instant::now());
        if self.watch.due.is_some() {
            return;
        }
        let wait = pacing::wait(self.watch.last_refresh.map(|t| t.elapsed().as_secs_f64()), self.watch.last_duration, self.watch.active);
        self.watch.due = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs_f64(wait)).await;
            this.update(cx, |this, cx| {
                this.watch.due = None;
                // An action's own refresh has read the repository since: nothing new to see.
                if let (Some(pass), Some(changed)) = (this.watch.pass_start, this.watch.changed_at)
                    && pass >= changed
                {
                    return;
                }
                // Not while a git action runs: its own refresh follows.
                if this.busy {
                    this.schedule_refresh(cx);
                    return;
                }
                this.watch.last_refresh = Some(Instant::now());
                this.refresh(Refresh::All, cx);
            })
            .ok();
        }));
    }

    /// How long the last read took, for pacing.
    pub(super) fn note_refresh_duration(&mut self, secs: f64) {
        self.watch.last_duration = secs;
    }
}

#[cfg(test)]
mod tests {
    use super::watch_roots;
    use std::path::PathBuf;

    #[test]
    fn roots_drop_nested_and_duplicate_folders() {
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(watch_roots(vec![p("/r"), p("/r/.git"), p("/r-wt"), p("/r"), p("/r/.claude/wt")]), vec![p("/r"), p("/r-wt")]);
    }
}
