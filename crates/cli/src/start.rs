//! Which branch a task starts on and how it's put in place, and the base
//! branch (TaskStart.swift: TaskStart, BranchLookup, BaseBranch; plus the
//! refs part of Parsers.parseRefs). Pure functions, ported here because
//! git-cowork-core doesn't have them yet; they could move there when the
//! app gets Start Task.

use git_cowork_core::cowork::CoworkTask;
use git_cowork_core::names;
use std::collections::HashMap;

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

/// Remote that new work defaults to: the current branch's upstream remote,
/// else origin, else the first remote (BranchLookup.defaultRemote).
pub fn default_remote(upstream: Option<&str>, remotes: &[String]) -> Option<String> {
    if let Some((r, _)) = upstream.and_then(|up| names::split_remote(up, remotes))
        && remotes.iter().any(|x| x == r)
    {
        return Some(r.to_string());
    }
    if remotes.iter().any(|r| r == "origin") {
        return Some("origin".into());
    }
    remotes.first().cloned()
}

/// Remote-tracking branch ("origin/x") for a branch name: on `preferred`,
/// else on any remote (BranchLookup.remote(named:)).
pub fn remote_named(name: &str, remote_branches: &[String], preferred: Option<&str>, remotes: &[String]) -> Option<String> {
    if let Some(p) = preferred
        && let Some(r) = remote_branches.iter().find(|r| **r == format!("{p}/{name}"))
    {
        return Some(r.clone());
    }
    remote_branches
        .iter()
        .find(|r| names::split_remote(r, remotes).is_some_and(|(_, b)| b == name && b != "HEAD"))
        .cloned()
}

/// The branch new work starts from and reviews compare against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseBranch {
    /// What to start from: "origin/main", or a local "main".
    pub git_ref: String,
    /// The plain name ("main"), for review bases.
    pub name: String,
}

/// Review base when the repo gives no hint.
pub const FALLBACK_BASE: &str = "main";

/// The remote's default branch (`remote_head`, from refs/remotes/<remote>/HEAD)
/// if it's fetched, else that name or main/master as a local branch.
/// `remote_branches` are "origin/main" style names.
pub fn resolve_base(
    remote: Option<&str>,
    remote_head: Option<&str>,
    remote_branches: &[String],
    local_branches: &[String],
) -> Option<BaseBranch> {
    if let (Some(remote), Some(d)) = (remote, remote_head) {
        let full = format!("{remote}/{d}");
        if remote_branches.contains(&full) {
            return Some(BaseBranch { git_ref: full, name: d.to_string() });
        }
    }
    let name = remote_head.map(str::to_string).or_else(|| {
        ["main", "master"].into_iter().find(|n| local_branches.iter().any(|b| b == n)).map(str::to_string)
    })?;
    local_branches.contains(&name).then(|| BaseBranch { git_ref: name.clone(), name })
}

/// Local and remote branches, and each remote's default branch, from
/// `git for-each-ref --format=%(refname)%1f%(symref) refs/heads refs/remotes`
/// (the refs part of Parsers.parseRefs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Refs {
    pub local: Vec<String>,
    /// "origin/main" style.
    pub remote: Vec<String>,
    /// remote -> default branch, e.g. "origin" -> "main".
    pub remote_defaults: HashMap<String, String>,
}

pub const REF_FORMAT: &str = "--format=%(refname)%1f%(symref)";

pub fn parse_refs(output: &str) -> Refs {
    let mut out = Refs::default();
    for line in output.split('\n').filter(|l| !l.is_empty()) {
        let mut f = line.split('\u{1f}');
        let (Some(full), Some(symref)) = (f.next(), f.next()) else { continue };
        if !symref.is_empty() {
            // refs/remotes/origin/HEAD -> refs/remotes/origin/main
            if let Some(remote) = full.strip_prefix("refs/remotes/").and_then(|r| r.strip_suffix("/HEAD"))
                && let Some(d) = symref.strip_prefix(&format!("refs/remotes/{remote}/"))
            {
                out.remote_defaults.insert(remote.to_string(), d.to_string());
            }
            continue;
        }
        if let Some(n) = full.strip_prefix("refs/heads/") {
            out.local.push(n.to_string());
        } else if let Some(n) = full.strip_prefix("refs/remotes/") {
            out.remote.push(n.to_string());
        }
    }
    out
}

/// `path` made absolute against `cwd` and with `.`/`..` removed, without
/// touching the disk (Foundation's `standardizedFileURL.path`).
pub fn standardize(path: &str, cwd: &std::path::Path) -> String {
    use std::path::{Component, PathBuf};
    let joined = cwd.join(path);
    let mut out = PathBuf::from("/");
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(p) => out.push(p),
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    out.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use git_cowork_core::cowork::Date;

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn branch_names() {
        let mut t = CoworkTask::new("CW-a3f9", "Cache user sessions!", "a@x.com", Date::from_unix(0.0), Date::from_unix(0.0));
        assert_eq!(branch_name(&t).as_deref(), Some("CW-a3f9-cache-user-sessions"));
        t.branch = Some("feature/x".into());
        assert_eq!(branch_name(&t).as_deref(), Some("feature/x"));
        // A teammate's bad branch field is ignored, not handed to git.
        t.branch = Some("--upload-pack=evil".into());
        assert_eq!(branch_name(&t).as_deref(), Some("CW-a3f9-cache-user-sessions"));
        t.id = "-x".into();
        t.title = "".into();
        assert_eq!(branch_name(&t), None);
    }

    #[test]
    fn plans() {
        assert_eq!(plan("b", true, None, "main", None), strs(&["switch", "--end-of-options", "b"]));
        assert_eq!(plan("b", false, Some("origin/b"), "main", None), strs(&["switch", "--track", "-c", "b", "--end-of-options", "origin/b"]));
        assert_eq!(plan("b", false, None, "origin/main", None), strs(&["switch", "--no-track", "-c", "b", "--end-of-options", "origin/main"]));
        assert_eq!(plan("b", true, None, "main", Some("/w")), strs(&["worktree", "add", "--end-of-options", "/w", "b"]));
        assert_eq!(
            plan("b", false, Some("up/b"), "main", Some("/w")),
            strs(&["worktree", "add", "--track", "-b", "b", "--end-of-options", "/w", "up/b"])
        );
        assert_eq!(
            plan("b", false, None, "HEAD", Some("/w")),
            strs(&["worktree", "add", "--no-track", "-b", "b", "--end-of-options", "/w", "HEAD"])
        );
    }

    #[test]
    fn remotes_and_base() {
        let remotes = strs(&["origin", "up"]);
        assert_eq!(default_remote(Some("up/main"), &remotes).as_deref(), Some("up"));
        assert_eq!(default_remote(None, &remotes).as_deref(), Some("origin"));
        assert_eq!(default_remote(None, &strs(&["fork"])).as_deref(), Some("fork"));
        assert_eq!(default_remote(None, &[]), None);

        let rb = strs(&["up/b", "origin/HEAD", "origin/c"]);
        assert_eq!(remote_named("b", &rb, Some("origin"), &remotes).as_deref(), Some("up/b"));
        assert_eq!(remote_named("c", &rb, Some("origin"), &remotes).as_deref(), Some("origin/c"));
        assert_eq!(remote_named("HEAD", &rb, None, &remotes), None);

        let base = resolve_base(Some("origin"), Some("dev"), &strs(&["origin/dev"]), &[]);
        assert_eq!(base, Some(BaseBranch { git_ref: "origin/dev".into(), name: "dev".into() }));
        let base = resolve_base(None, None, &[], &strs(&["master", "x"]));
        assert_eq!(base, Some(BaseBranch { git_ref: "master".into(), name: "master".into() }));
        assert_eq!(resolve_base(Some("origin"), None, &[], &strs(&["x"])), None);
    }

    #[test]
    fn refs_and_paths() {
        let out = "refs/heads/main\x1f\nrefs/remotes/origin/HEAD\x1frefs/remotes/origin/main\nrefs/remotes/origin/main\x1f\n";
        let r = parse_refs(out);
        assert_eq!(r.local, strs(&["main"]));
        assert_eq!(r.remote, strs(&["origin/main"]));
        assert_eq!(r.remote_defaults.get("origin").map(String::as_str), Some("main"));
        let cwd = std::path::Path::new("/src/app/sub");
        assert_eq!(standardize("../wt/./x", cwd), "/src/app/wt/x");
        assert_eq!(standardize("/abs/../y", cwd), "/y");
    }
}
