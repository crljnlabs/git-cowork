//! Submodules in the sidebar: their menu, Update, Update to Newest, Sync,
//! Remove, going in and back out, and what a fetch, pull or clone does to
//! them. This app's own: the Mac app has no submodule support.

use git_cowork_core::i18n::{tr, trf};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::*;

use git_cowork_core::run::GitError;
use git_cowork_core::submodule::{self, SubState, Submodule};

use super::HistoryView;
use super::changes::Refresh;
use super::menu::{MenuItem, sections};
use crate::external;

/// A background fetch must never ask for a password (auto_fetch.rs).
const QUIET: &[(&str, &str)] = &[("GCM_INTERACTIVE", "never"), ("SSH_ASKPASS_REQUIRE", "never")];

impl HistoryView {
    fn submodule(&self, path: &str) -> Option<Submodule> {
        self.repo.submodules.iter().find(|s| s.path == path).cloned()
    }

    pub(super) fn sidebar_submodule_menu(&self, path: String) -> Vec<MenuItem> {
        let Some(sub) = self.submodule(&path) else { return vec![] };
        let dir = self.repo.path.join(&sub.path);
        let newer = self.sub_newer.get(&path).copied().unwrap_or(0);
        let p = || vec![path.clone()];
        let (a, b, c, d) = (p(), p(), p(), path.clone());
        let update = MenuItem::new(if sub.loaded() { tr("Update") } else { tr("Load") }, move |this, window, cx| this.update_submodules(a.clone(), window, cx));
        let newest_title = if newer > 0 { trf("Update to Newest (%lld new)", &[&newer]) } else { tr("Update to Newest").to_string() };
        let newest = MenuItem::new(newest_title, move |this, window, cx| this.update_submodules_to_newest(b.clone(), window, cx));
        let mut open = vec![];
        if sub.loaded() {
            let (o1, o2) = (dir.clone(), dir.clone());
            open.push(MenuItem::new(tr("Open Here"), move |this, _, cx| this.open_here(o1.clone(), cx)));
            open.push(MenuItem::new(tr("Open in New Tab"), move |this, _, cx| this.open_in_tab(o2.clone(), cx)));
            let (t, e) = (dir.clone(), dir.clone());
            open.push(MenuItem::new(tr("Open in Terminal"), move |_, _, _| {
                let _ = external::open_terminal(&t);
            }));
            open.push(MenuItem::new(tr("Show in Files"), move |_, _, _| {
                let _ = external::open(&e.to_string_lossy());
            }));
        }
        let url = sub.url.clone();
        sections(vec![
            vec![update, newest],
            open,
            vec![
                MenuItem::new(tr("Sync URL"), move |this, window, cx| {
                    let paths = c.clone();
                    this.run_git(tr("Sync URL"), Refresh::All, move |root| submodule::sync(root, &paths), |_, _, _, _| {}, window, cx)
                }),
                super::context::copy_item(tr("Copy URL"), url),
                super::context::copy_item(tr("Copy Path"), dir.to_string_lossy().into_owned()),
            ],
            vec![MenuItem::new(tr("Remove Submodule…"), move |this, _, cx| this.ask_remove_submodule(d, cx))],
        ])
    }

    pub(super) fn sidebar_superproject_menu(&self, path: PathBuf) -> Vec<MenuItem> {
        let (a, b) = (path.clone(), path);
        vec![
            MenuItem::new(tr("Open Here"), move |this, _, cx| this.open_here(a.clone(), cx)),
            MenuItem::new(tr("Open in New Tab"), move |this, _, cx| this.open_in_tab(b.clone(), cx)),
        ]
    }

    /// Double click: in, or a submodule not loaded yet is loaded first.
    pub(super) fn open_submodule(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sub) = self.submodule(&path) else { return };
        let dir = self.repo.path.join(&sub.path);
        if sub.loaded() {
            self.open_here(dir, cx);
            return;
        }
        self.run_git(
            tr("Update Submodules"),
            Refresh::All,
            move |root| submodule::update(root, &[path], &[]),
            move |this, ok, _, cx| {
                if ok.is_some() {
                    this.open_here(dir, cx);
                }
            },
            window,
            cx,
        );
    }

    /// Another repository in this tab: a submodule or the one above it. A
    /// new view, not open_worktree_here: it has its own tasks and reviews,
    /// remotes, server and folder to watch.
    pub(super) fn open_here(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        cx.emit(super::tabs::TabEvent::OpenHere(path));
    }

    /// `paths` empty: all of them.
    pub(super) fn update_submodules(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git(
            tr("Update Submodules"),
            Refresh::All,
            move |root| submodule::update(root, &paths, &[]),
            |this, _, _, cx| this.count_submodule_news(false, cx),
            window,
            cx,
        );
    }

    pub(super) fn update_submodules_to_newest(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git(
            tr("Update to Newest"),
            Refresh::All,
            move |root| submodule::update_to_newest(root, &paths, &[]),
            |this, _, _, cx| this.count_submodule_news(false, cx),
            window,
            cx,
        );
    }

    /// Remove Submodule…: what its folder holds that isn't anywhere else is
    /// named first.
    fn ask_remove_submodule(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(sub) = self.submodule(&path) else { return };
        let root = self.repo.path.clone();
        cx.spawn(async move |this, cx| {
            let s = sub.clone();
            let work = cx.background_executor().spawn(async move { submodule::local_work(&root, &s) }).await;
            this.update(cx, |this, cx| {
                let mut message = tr("Its folder and its local git data are deleted, and the removal is staged: commit it to remove the submodule for everyone.").to_string();
                let lost = match (work.commits, work.changes) {
                    (0, false) => None,
                    (0, true) => Some(tr("It has uncommitted changes. They will be lost.").to_string()),
                    (1, changes) => Some(format!("{}{}", tr("It has 1 commit that isn't on its server. It will be lost."), if changes { format!(" {}", tr("So will its uncommitted changes.")) } else { String::new() })),
                    (n, changes) => Some(format!(
                        "{}{}",
                        trf("It has %lld commits that aren't on its server. They will be lost.", &[&n]),
                        if changes { format!(" {}", tr("So will its uncommitted changes.")) } else { String::new() }
                    )),
                };
                if let Some(l) = lost {
                    message = format!("{l}\n\n{message}");
                }
                this.ask(
                    trf("Remove submodule %@?", &[&sub.path]),
                    message,
                    tr("Remove"),
                    move |this, window, cx| {
                        this.run_git(tr("Remove Submodule"), Refresh::All, move |root| submodule::remove(root, &sub), |_, _, _, _| {}, window, cx)
                    },
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    /// What is newer on each submodule's server ("↓3"), with `fetch` after
    /// fetching them first (after the repository's own fetch). Nothing
    /// moves; a submodule that can't be fetched only stays in the log.
    pub(super) fn count_submodule_news(&mut self, fetch: bool, cx: &mut Context<Self>) {
        let subs = self.repo.submodules.clone();
        if subs.iter().all(|s| !s.loaded()) {
            if !self.sub_newer.is_empty() {
                self.sub_newer.clear();
                cx.notify();
            }
            return;
        }
        let root = self.repo.path.clone();
        let branch = self.repo.status.branch.clone();
        self.sub_newer_task = Some(cx.spawn(async move |this, cx| {
            let counts: HashMap<String, usize> = cx
                .background_executor()
                .spawn(async move {
                    if fetch {
                        submodule::fetch(&root, &subs, QUIET);
                    }
                    submodule::newer(&root, &subs, branch.as_deref())
                })
                .await;
            this.update(cx, |this, cx| {
                this.sub_newer = counts;
                cx.notify();
            })
            .ok();
        }));
    }

    /// run_git for a pull, or the merge or rebase it asked for: afterwards
    /// the submodules nobody works on follow the new commit, and new ones
    /// are loaded (submodule::follow), unless `pulled` says nothing came
    /// in. If that fails, the pull still went through: that is said apart.
    pub(super) fn run_pull<T: Send + 'static>(
        &mut self,
        job: impl FnOnce(&Path) -> Result<T, GitError> + Send + 'static,
        pulled: fn(&T) -> bool,
        after: impl FnOnce(&mut HistoryView, Option<T>, &mut Window, &mut Context<HistoryView>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.repo.submodules.clone();
        self.run_git(
            tr("Pull"),
            Refresh::All,
            move |root| {
                let v = job(root)?;
                let failed = if pulled(&v) { submodule::follow(root, &before, &[]).err() } else { None };
                Ok((v, failed))
            },
            move |this, r, window, cx| {
                let (v, failed) = match r {
                    Some((v, f)) => (Some(v), f),
                    None => (None, None),
                };
                if let Some(e) = failed {
                    this.inform(tr("Pulled, but the submodules weren't updated").to_string(), e.message.trim().to_string(), cx);
                }
                if v.is_some() {
                    this.count_submodule_news(false, cx);
                }
                after(this, v, window, cx);
            },
            window,
            cx,
        );
    }
}

/// The sidebar row's help: path, URL and what its state means.
pub(super) fn row_help(s: &Submodule, newer: usize) -> String {
    let mut lines = vec![s.path.clone(), s.url.clone()];
    lines.push(
        match s.state {
            SubState::NotLoaded => tr("Not loaded yet: Update fetches it."),
            SubState::UpToDate => tr("On the commit this repository records."),
            SubState::OtherCommit => tr("On another commit than this repository records. Update goes back to it; to keep this one, commit the submodule."),
            SubState::Conflict => tr("In conflict: both sides moved it. Pick a commit inside it, then stage it."),
        }
        .to_string(),
    );
    if s.changes {
        lines.push(tr("Has uncommitted changes.").to_string());
    }
    if newer > 0 {
        lines.push(trf("%lld newer commits on its server: Update to Newest takes them.", &[&newer]));
    }
    lines.push(tr("Double-click to open it.").to_string());
    lines.join("\n")
}
