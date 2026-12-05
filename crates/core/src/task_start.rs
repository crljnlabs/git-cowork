//! TaskStart.swift: which branch a task starts on and the git arguments
//! that put it in place. Shared by the app's Start Task and `git cowork start`.

use crate::cowork::CoworkTask;
use crate::names;

/// The task's linked branch (if it's a valid name: tasks are written by
/// teammates), else one named after it ("CW-a3f9-cache-sessions"). None when
/// neither is a valid branch name.
pub fn branch_name(task: &CoworkTask) -> Option<String> {
    if let Some(b) = names::linked_branch(task) {
        return Some(b.to_string());
    }
    let made = names::task_branch(task);
    names::is_valid(&made).then_some(made)
}

/// Git arguments that put `branch` in place:
/// - it exists locally: switch to it (or add a worktree on it);
/// - only `remote_branch` ("origin/x") exists: a local branch tracking it;
/// - neither: a new branch from `base` that tracks nothing, so a bare
///   `git push` can't go to the base branch.
///
/// With `worktree_path` it's `git worktree add`, else `git switch`.
pub fn plan(branch: &str, has_local: bool, remote_branch: Option<&str>, base: &str, worktree_path: Option<&str>) -> Vec<String> {
    let v: Vec<&str> = match (worktree_path, has_local, remote_branch) {
        (Some(path), true, _) => vec!["worktree", "add", "--end-of-options", path, branch],
        (Some(path), false, Some(remote)) => vec!["worktree", "add", "--track", "-b", branch, "--end-of-options", path, remote],
        (Some(path), false, None) => vec!["worktree", "add", "--no-track", "-b", branch, "--end-of-options", path, base],
        (None, true, _) => vec!["switch", "--end-of-options", branch],
        (None, false, Some(remote)) => vec!["switch", "--track", "-c", branch, "--end-of-options", remote],
        (None, false, None) => vec!["switch", "--no-track", "-c", branch, "--end-of-options", base],
    };
    v.into_iter().map(str::to_string).collect()
}

