//! WorktreeRemovals.swift: worktrees being removed right now, app-wide.
//! Removing one deletes its whole folder, which can take a while
//! (node_modules, build output). It runs in the background so every tab
//! stays usable, and each tab of the repository shows the row as
//! "Removing…" until git is done.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui_kit::*;

#[derive(Default)]
pub struct WorktreeRemovals(HashSet<PathBuf>);

impl Global for WorktreeRemovals {}

pub fn contains(path: &Path, cx: &App) -> bool {
    cx.try_global::<WorktreeRemovals>().is_some_and(|r| r.0.contains(path))
}

/// False when it's already being removed.
pub fn begin(path: &Path, cx: &mut App) -> bool {
    cx.default_global::<WorktreeRemovals>().0.insert(path.to_path_buf())
}

pub fn end(path: &Path, cx: &mut App) {
    cx.default_global::<WorktreeRemovals>().0.remove(path);
}
