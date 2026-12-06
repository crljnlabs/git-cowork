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


/// CoworkHub.startTask's git arguments for a repository that isn't loaded:
/// the branch without switching that checkout, or with `worktree_path` a
/// worktree on it. None when there's nothing to do (the branch exists and
/// no worktree is wanted).
pub fn plan_elsewhere(branch: &str, has_local: bool, remote_branch: Option<&str>, base: &str, worktree_path: Option<&str>) -> Option<Vec<String>> {
    if worktree_path.is_some() {
        return Some(plan(branch, has_local, remote_branch, base, worktree_path));
    }
    let v: Vec<&str> = match (has_local, remote_branch) {
        (true, _) => return None,
        (false, Some(remote)) => vec!["branch", "--track", "--end-of-options", branch, remote],
        (false, None) => vec!["branch", "--no-track", "--end-of-options", branch, base],
    };
    Some(v.into_iter().map(str::to_string).collect())
}

/// CoworkHub.startTask: starts a shared task in a repository that isn't
/// loaded here. Returns the worktree's folder (or the repository's).
pub fn start_elsewhere(root: &std::path::Path, branch: &str, worktree: bool) -> Result<std::path::PathBuf, String> {
    use crate::run::text;
    let ok = |args: &[&str]| !text(root, args).trim().is_empty();
    let has_local = ok(&["rev-parse", "--verify", "-q", &format!("refs/heads/{branch}")]);
    let remotes: Vec<String> = text(root, &["remote"]).lines().map(str::to_string).filter(|l| !l.is_empty()).collect();
    let remote = remotes.iter().find(|r| *r == "origin").or(remotes.first()).cloned();
    let remote_branch = remote.as_ref().filter(|r| ok(&["rev-parse", "--verify", "-q", &format!("refs/remotes/{r}/{branch}")])).map(|r| format!("{r}/{branch}"));
    let mut base = "HEAD".to_string();
    if let Some(r) = &remote {
        let head = text(root, &["rev-parse", "--abbrev-ref", &format!("{r}/HEAD")]).trim().to_string();
        if !head.is_empty() && head != format!("{r}/HEAD") {
            base = head;
        }
    }
    let mut folder = root.to_path_buf();
    let target = worktree.then(|| {
        let suggested = crate::refs::suggest_worktree_path(root, branch);
        crate::refs::unique_path(&suggested, |p| std::path::Path::new(p).exists())
    });
    if let Some(t) = &target {
        folder = std::path::PathBuf::from(t);
    }
    let Some(args) = plan_elsewhere(branch, has_local, remote_branch.as_deref(), &base, target.as_deref()) else { return Ok(folder) };
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    crate::remote::perform(root, &a).map_err(|e| e.to_string())?;
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CoworkHub.startTask: a branch only, never a switch, in a repository not loaded here.
    #[test]
    fn plans_elsewhere_without_switching() {
        assert_eq!(plan_elsewhere("b", true, None, "HEAD", None), None);
        assert_eq!(plan_elsewhere("b", false, Some("origin/b"), "HEAD", None).unwrap(), ["branch", "--track", "--end-of-options", "b", "origin/b"]);
        assert_eq!(plan_elsewhere("b", false, None, "origin/main", None).unwrap(), ["branch", "--no-track", "--end-of-options", "b", "origin/main"]);
        assert_eq!(plan_elsewhere("b", true, None, "HEAD", Some("/w")).unwrap(), plan("b", true, None, "HEAD", Some("/w")));
    }
}
