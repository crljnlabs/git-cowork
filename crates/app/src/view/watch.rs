//! RepoModel's file watching (FileWatcher.swift, handleFileEvents,
//! RefreshPacing) with inotify through the `notify` crate: the worktrees
//! and git's common folder are watched; git's own files mean a refresh,
//! files in a worktree only when git doesn't ignore them, and the cowork
//! ref means re-reading tasks. Changes are picked up in batches every
//! 0.3 s, like FSEvents' latency.

use std::collections::{HashMap, HashSet};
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
    /// A watcher for `roots` is being started in the background.
    setting_up: bool,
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
    /// Other worktrees whose files changed: their counts are read again
    /// (scheduleWorktreeInfo), not the whole repository.
    due_worktrees: HashSet<PathBuf>,
    worktree_info: Option<Task<()>>,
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

/// A watcher on `roots` that sends every changed path to `tx`. Like
/// FSEvents in FileWatcher.swift it sees the folders themselves: symlinks
/// aren't followed (a pnpm node_modules links each package folder from
/// several places, and walking them all again took minutes), and reads are
/// filtered out in the kernel, since nothing we show depends on them and
/// walking the folders to add the watches would report each one as read.
/// None if inotify can't start; a root that can't be watched (gone, or too
/// many watches) is skipped.
fn start_watcher(roots: &[PathBuf], tx: mpsc::Sender<PathBuf>) -> Option<notify::RecommendedWatcher> {
    let config = notify::Config::default().with_follow_symlinks(false).with_event_kinds(notify::EventKindMask::CORE);
    let mut watcher = notify::RecommendedWatcher::new(
        move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res {
                if matches!(ev.kind, notify::EventKind::Access(_)) {
                    return;
                }
                for p in ev.paths {
                    let _ = tx.send(p);
                }
            }
        },
        config,
    )
    .ok()?;
    for r in roots {
        let _ = watcher.watch(r, RecursiveMode::Recursive);
    }
    Some(watcher)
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
            let Ok(Some(roots)) = this.update(cx, |this, _| {
                let mut paths = vec![root.clone()];
                paths.extend(common.clone());
                paths.extend(worktrees.into_iter().filter(|p| p.exists()));
                let roots = watch_roots(paths);
                // Already watched, or being set up for the same folders.
                if roots == this.watch.roots && (this.watch.watcher.is_some() || this.watch.setting_up) {
                    return None;
                }
                this.watch.common_dir = common;
                this.watch.roots = roots.clone();
                this.watch.setting_up = true;
                this.forget_ignored();
                Some(roots)
            }) else {
                return;
            };
            // Adding the watches walks every folder below the roots (inotify
            // has one watch per folder): tens of thousands with node_modules,
            // so off the UI thread.
            let (tx, rx) = mpsc::channel::<PathBuf>();
            let watched = roots.clone();
            let watcher = cx.background_executor().spawn(async move { start_watcher(&watched, tx) }).await;
            this.update(cx, |this, cx| {
                if this.watch.roots != roots {
                    // The folders changed meanwhile; that setup is the current one.
                    return;
                }
                this.watch.setting_up = false;
                this.watch.watcher = watcher;
                if this.watch.watcher.is_none() {
                    return;
                }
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

    /// sortOut: a relevant change in this worktree is read again with the
    /// whole repository; in another one only its counts are.
    fn changed_in(&mut self, wt: &Path, cx: &mut Context<Self>) {
        if wt == self.repo.path {
            self.schedule_refresh(cx);
        } else {
            self.schedule_worktree_info(wt.to_path_buf(), cx);
        }
    }

    /// scheduleWorktreeInfo: another worktree's files changed: its counts
    /// are read after a gap, once for every change that arrives meanwhile.
    /// Nobody acts on these counts, so there is no hurry.
    fn schedule_worktree_info(&mut self, wt: PathBuf, cx: &mut Context<Self>) {
        self.watch.due_worktrees.insert(wt);
        if self.watch.worktree_info.is_some() {
            return;
        }
        self.watch.worktree_info = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(active) = this.update(cx, |this, _| this.watch.active) else { return };
                let gap = if active { pacing::WATCHED_GAP } else { pacing::UNWATCHED_GAP };
                cx.background_executor().timer(Duration::from_secs_f64(gap)).await;
                let Ok(paths) = this.update(cx, |this, _| std::mem::take(&mut this.watch.due_worktrees)) else { return };
                if !paths.is_empty() {
                    let asked: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
                    let infos = cx
                        .background_executor()
                        .spawn(async move {
                            let found = git_cowork_core::workspace::each(&asked, git_cowork_core::workspace::status_of);
                            (asked, found)
                        })
                        .await;
                    if this.update(cx, |this, cx| this.apply_worktree_info(infos.0, infos.1, cx)).is_err() {
                        return;
                    }
                }
                // Done when nothing came in while reading; checked and
                // cleared in one step, so no change is left waiting.
                let done = this.update(cx, |this, _| {
                    let done = this.watch.due_worktrees.is_empty();
                    if done {
                        this.watch.worktree_info = None;
                    }
                    done
                });
                if done.unwrap_or(true) {
                    return;
                }
            }
        }));
    }

    /// refreshWorktreeInfo: new counts for the "// WIP" rows of other
    /// worktrees (none where git failed, as Repo::load), and the open
    /// worktree panel reads its files again (WorktreePanel's reloadKey).
    fn apply_worktree_info(
        &mut self,
        asked: Vec<String>,
        found: HashMap<String, git_cowork_core::workspace::WorktreeInfo>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        for path in &asked {
            let counts = found.get(path).map(|i| (i.changes, i.ahead, i.behind, i.conflicts, i.in_progress.clone())).unwrap_or((0, 0, 0, 0, None));
            let Some(w) = self.repo.worktrees.iter_mut().find(|w| w.path.to_string_lossy() == path.as_str()) else { continue };
            // A rebase step taken there changes its step and conflicts.
            if (w.changes, w.ahead, w.behind, w.conflicts, &w.in_progress) != (counts.0, counts.1, counts.2, counts.3, &counts.4) {
                (w.changes, w.ahead, w.behind, w.conflicts, w.in_progress) = counts;
                changed = true;
            }
        }
        let shown = self.selected.and_then(|r| match self.rows.rows.get(r) {
            Some(super::HistoryRow::OtherWip(w)) => Some(*w),
            _ => None,
        });
        if changed {
            self.rebuild_rows();
        }
        // The selection may have moved (a WIP row came or went).
        let now = self.selected.and_then(|r| match self.rows.rows.get(r) {
            Some(super::HistoryRow::OtherWip(w)) => Some(*w),
            _ => None,
        });
        if let Some(w) = now
            && self.repo.worktrees.get(w).is_some_and(|x| asked.iter().any(|a| x.path.to_string_lossy() == a.as_str()))
        {
            self.load_worktree_status(w, cx);
        } else if shown.is_some() && now.is_none() && self.selected.is_some() {
            // Its WIP row is gone (all committed or discarded): HEAD is selected now.
            if let Some(r) = self.selected.take() {
                self.select_row(r, false, cx);
            }
        }
        if changed {
            cx.notify();
        }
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
