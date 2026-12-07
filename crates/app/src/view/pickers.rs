//! RepoToolbar.swift's stacked pickers: "repository ▾", "worktree ▾"
//! (only with more than one worktree) and "branch ▾".

use git_cowork_core::i18n::{tr, trf};
use std::path::{Path, PathBuf};

use gpui_kit::*;

use git_cowork_core::branch;

use super::HistoryView;
use super::menu::{MenuItem, sections};
use super::sheets::SheetKind;
use crate::external;

/// Recently opened repositories, newest first (Prefs.recentRepos).
fn recent_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("git-cowork").join("recent-repositories"))
}

pub fn recent_repos() -> Vec<PathBuf> {
    recent_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| s.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect()).unwrap_or_default()
}

/// Prefs.visibleRecents: still on disk and not in the temporary folder
/// (throwaway repositories from scripts and test runs).
pub fn visible_recents() -> Vec<PathBuf> {
    let temp = std::env::temp_dir();
    recent_repos().into_iter().filter(|p| p.is_dir() && !p.starts_with(&temp)).collect()
}

/// "Remove from Recents".
pub fn remove_recent(path: &Path) {
    let Some(file) = recent_file() else { return };
    let list: Vec<String> = recent_repos().into_iter().filter(|p| p != path).map(|p| p.to_string_lossy().into_owned()).collect();
    let _ = std::fs::write(file, list.join("\n") + "\n");
}

/// Puts `path` first in the recent list (at most 20).
pub fn remember_repo(path: &Path) {
    let Some(file) = recent_file() else { return };
    let mut list = recent_repos();
    list.retain(|p| p != path);
    list.insert(0, path.to_path_buf());
    list.truncate(20);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text: Vec<String> = list.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let _ = std::fs::write(file, text.join("\n") + "\n");
}

impl HistoryView {
    fn main_path(&self) -> PathBuf {
        self.repo.worktrees.iter().find(|w| w.is_main).map(|w| w.path.clone()).unwrap_or_else(|| self.repo.path.clone())
    }

    pub(super) fn repository_menu(&self) -> Vec<MenuItem> {
        let own: Vec<PathBuf> = self.repo.worktrees.iter().map(|w| w.path.clone()).chain([self.repo.path.clone()]).collect();
        let recents: Vec<MenuItem> = recent_repos()
            .into_iter()
            .filter(|p| !own.contains(p) && p.exists())
            .take(10)
            .map(|p| {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                MenuItem::new(name, move |this, _, cx| this.open_in_tab(p, cx))
            })
            .collect();
        let mut top = vec![MenuItem::new(self.repo.name.clone(), |_, _, _| {}).checked(true)];
        if !recents.is_empty() {
            top.push(MenuItem::Header(tr("Recent").into()));
            top.extend(recents);
        }
        let root = self.repo.path.clone();
        // File › Open Workspace.
        let workspaces: Vec<MenuItem> = git_cowork_core::workspace::sorted(git_cowork_core::workspace::load())
            .into_iter()
            .map(|w| {
                let id = w.id.clone();
                MenuItem::new(w.name, move |_, _, cx| cx.emit(super::tabs::TabEvent::OpenWorkspace(id)))
            })
            .collect();
        let open_workspace = if workspaces.is_empty() { MenuItem::disabled(tr("Open Workspace")) } else { MenuItem::Submenu { title: tr("Open Workspace").into(), items: workspaces } };
        sections(vec![
            top,
            vec![
                MenuItem::new(tr("Open Repository…"), |this, _, cx| this.choose_repository(cx)),
                MenuItem::new(tr("Clone Repository…"), |_, _, cx| cx.emit(super::tabs::TabEvent::ShowClone)),
                MenuItem::new(tr("Scan Folder…"), |_, window, cx| window.dispatch_action(Box::new(super::tabs::ScanFolder), cx)),
                open_workspace,
                MenuItem::new(tr("Settings…"), |this, _, cx| super::settings_window::open_settings(this.force_dark, cx)),
            ],
            vec![MenuItem::new(tr("Show in Files"), move |_, _, _| {
                let _ = external::open(&root.to_string_lossy());
            })],
        ])
    }

    pub(super) fn choose_repository(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(tr("Open").into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| this.open_in_tab(path, cx)).ok();
        })
        .detach();
    }

    /// "main worktree", or a linked one's folder name.
    fn worktree_name(&self, w: &git_cowork_core::git::Worktree) -> String {
        if w.is_main { tr("main worktree").into() } else { w.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }
    }

    pub(super) fn worktree_title(&self) -> String {
        self.repo.worktrees.iter().find(|w| w.path == self.repo.path).map(|w| self.worktree_name(w)).unwrap_or_else(|| self.repo.name.clone())
    }

    /// "folder — branch", or just the folder when it is named like its branch.
    fn worktree_label(&self, w: &git_cowork_core::git::Worktree) -> String {
        let b = w.branch.clone().unwrap_or_else(|| "detached".into());
        let n = self.worktree_name(w);
        if n == b { n } else { format!("{n} — {b}") }
    }

    pub(super) fn worktree_menu(&self) -> Vec<MenuItem> {
        let list: Vec<_> = self.repo.worktrees.iter().filter(|w| !w.is_bare).cloned().collect();
        let mut top: Vec<MenuItem> = list
            .iter()
            .map(|w| {
                let here = w.path == self.repo.path;
                let p = w.path.clone();
                MenuItem::new(self.worktree_label(w), move |this, _, cx| {
                    if !here {
                        this.open_worktree_here(p, cx)
                    }
                })
                .checked(here)
                .help(w.path.to_string_lossy().into_owned())
            })
            .collect();
        let others: Vec<MenuItem> = list
            .iter()
            .filter(|w| w.path != self.repo.path)
            .map(|w| {
                let p = w.path.clone();
                MenuItem::new(self.worktree_label(w), move |this, _, cx| this.open_in_tab(p, cx))
            })
            .collect();
        if !others.is_empty() {
            top.push(MenuItem::Submenu { title: tr("Open in New Tab").into(), items: others });
        }
        let base = self.repo.status.branch.clone();
        sections(vec![top, vec![MenuItem::new(tr("Add Worktree…"), move |this, window, cx| this.open_sheet(SheetKind::AddWorktree { base }, window, cx))]])
    }

    pub(super) fn branch_title(&self) -> String {
        match &self.repo.status.branch {
            Some(b) => b.clone(),
            None if !self.repo.head_id.is_empty() => trf("detached at %@", &[&&self.repo.head_id[..7.min(self.repo.head_id.len())]]),
            None => tr("no commits").into(),
        }
    }

    fn branch_item(&self, name: &str, label: String) -> MenuItem {
        if let Some(w) = self.repo.worktrees.iter().find(|w| w.branch.as_deref() == Some(name) && w.path != self.repo.path) {
            let p = w.path.clone();
            let folder = self.worktree_name(w);
            let help = trf("Checked out in worktree %@", &[&w.path.to_string_lossy()]);
            return MenuItem::new(trf("%@ — in %@", &[&label, &folder]), move |this, _, cx| this.open_worktree_here(p, cx)).help(help);
        }
        let head = self.repo.status.branch.as_deref() == Some(name);
        let n = name.to_string();
        MenuItem::new(label, move |this, window, cx| {
            if !head {
                this.run_git(
                    tr("Checkout"),
                    super::changes::Refresh::All,
                    move |root| branch::checkout_local(root, &n),
                    |this, rec, _, _| {
                        if let Some(Some(r)) = rec {
                            this.last_undo = Some(r);
                        }
                    },
                    window,
                    cx,
                )
            }
        })
        .checked(head)
    }

    /// Local branches: top-level ones, then one submenu per "folder/".
    pub(super) fn branch_menu(&self) -> Vec<MenuItem> {
        let mut locals = self.repo.locals.clone();
        locals.sort_by(|a, b| git_cowork_core::git::natural_cmp(a, b));
        let mut top = Vec::new();
        let mut folders: Vec<(String, Vec<MenuItem>)> = Vec::new();
        for name in &locals {
            match name.split_once('/') {
                None => top.push(self.branch_item(name, name.clone())),
                Some((dir, rest)) => {
                    let item = self.branch_item(name, rest.to_string());
                    match folders.iter_mut().find(|(d, _)| d == dir) {
                        Some((_, items)) => items.push(item),
                        None => folders.push((dir.to_string(), vec![item])),
                    }
                }
            }
        }
        top.extend(folders.into_iter().map(|(title, items)| MenuItem::Submenu { title, items }));
        let from = self.repo.status.branch.clone().unwrap_or_else(|| "HEAD".into());
        sections(vec![
            top,
            vec![MenuItem::new(tr("New Branch…"), move |this, window, cx| {
                this.open_sheet(SheetKind::NewBranch { from: from.clone(), label: from }, window, cx)
            })],
        ])
    }
}
