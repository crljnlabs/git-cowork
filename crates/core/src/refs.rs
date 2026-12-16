//! Branches, tags, worktrees and remotes (RepoActions.swift), each one
//! logged git command. Names come from the sheets, which check them with
//! `names::is_valid` first; `--end-of-options` keeps the rest from being
//! read as options anyway.

use std::path::Path;

use crate::log;
use crate::run::GitError;

fn perform(root: &Path, args: &[&str]) -> Result<(), GitError> {
    log::run(root, args, None).map(|_| ())
}

pub fn create_branch(root: &Path, name: &str, start: &str, checkout: bool) -> Result<(), GitError> {
    if checkout {
        perform(root, &["switch", "--no-track", "-c", name, "--end-of-options", start])
    } else {
        perform(root, &["branch", "--no-track", "--end-of-options", name, start])
    }
}

pub fn rename_branch(root: &Path, old: &str, new: &str) -> Result<(), GitError> {
    perform(root, &["branch", "-m", old, new])
}

/// Lightweight without a message, annotated with one.
pub fn create_tag(root: &Path, name: &str, sha: &str, message: &str) -> Result<(), GitError> {
    if message.is_empty() {
        perform(root, &["tag", name, sha])
    } else {
        perform(root, &["tag", "-a", name, "-m", message, sha])
    }
}

/// A new branch started from a remote branch doesn't track it (a bare
/// `git push` would go there), unless it's that same branch (`track`).
pub fn add_worktree(root: &Path, path: &str, new_branch: Option<&str>, base: &str, track: bool) -> Result<(), GitError> {
    match new_branch {
        Some(b) => perform(root, &["worktree", "add", if track { "--track" } else { "--no-track" }, "-b", b, "--end-of-options", path, base]),
        None => perform(root, &["worktree", "add", "--end-of-options", path, base]),
    }
}

pub fn add_remote(root: &Path, name: &str, url: &str) -> Result<(), GitError> {
    perform(root, &["remote", "add", "--", name, url])
}

pub fn fetch_remote(root: &Path, name: &str) -> Result<(), GitError> {
    perform(root, &["fetch", "--prune", "--", name])
}

/// RemoteURL.isUsable: not empty, one line, not something git reads as an option.
pub fn is_usable_url(url: &str) -> bool {
    !url.is_empty() && !url.starts_with('-') && !url.contains(['\n', '\r'])
}

/// WorktreePath.suggest: "<repo>-<branch>" in a "worktrees" folder next to the
/// main checkout ("/src/app" + "feat/x" -> "/src/worktrees/app-feat-x"), which
/// `git worktree add` creates when it's missing. The Mac app puts it right
/// next to the checkout. Joined with the separator the path already uses: git
/// gives Windows paths with "/" (C:/src/app), and Path::join would add a "\\"
/// to those.
pub fn suggest_worktree_path(main: &Path, branch: &str) -> String {
    let safe = branch.replace('/', "-");
    let name = main.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let parent = main.parent().unwrap_or(Path::new("/")).to_string_lossy().into_owned();
    let sep = if parent.contains('\\') && !parent.contains('/') { '\\' } else { '/' };
    format!("{}{sep}worktrees{sep}{name}-{safe}", parent.trim_end_matches(sep))
}

/// WorktreePath.unique: `path`, or `path-2`, `path-3` … when that exists.
pub fn unique_path(path: &str, exists: impl Fn(&str) -> bool) -> String {
    if !exists(path) {
        return path.to_string();
    }
    let mut n = 2;
    while exists(&format!("{path}-{n}")) {
        n += 1;
    }
    format!("{path}-{n}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_a_worktrees_folder_next_to_the_checkout() {
        assert_eq!(suggest_worktree_path(Path::new("/src/app"), "feat/x"), "/src/worktrees/app-feat-x");
        assert_eq!(suggest_worktree_path(Path::new("/app"), "x"), "/worktrees/app-x");
        // Windows, as git writes it, and as Windows does.
        assert_eq!(suggest_worktree_path(Path::new("C:/src/app"), "x"), "C:/src/worktrees/app-x");
        if cfg!(windows) {
            assert_eq!(suggest_worktree_path(Path::new(r"C:\src\app"), "x"), r"C:\src\worktrees\app-x");
        }
    }

    #[test]
    fn unique_adds_suffix() {
        assert_eq!(unique_path("/a/b", |_| false), "/a/b");
        assert_eq!(unique_path("/a/b", |p| p == "/a/b"), "/a/b-2");
        assert_eq!(unique_path("/a/b", |p| ["/a/b", "/a/b-2"].contains(&p)), "/a/b-3");
    }

    #[test]
    fn usable_urls() {
        assert!(is_usable_url("git@github.com:o/r.git"));
        assert!(is_usable_url("/home/me/my repo"));
        assert!(!is_usable_url(""));
        assert!(!is_usable_url("--upload-pack=x"));
        assert!(!is_usable_url("a\nb"));
    }

    #[test]
    fn branch_tag_worktree_in_a_temp_repo() {
        let dir = std::env::temp_dir().join(format!("gc-refs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let repo = dir.join("r");
        let g = |args: &[&str]| crate::run::run(&dir, args, None).unwrap();
        g(&["init", "-q", "-b", "main", repo.to_str().unwrap()]);
        let r = |args: &[&str]| crate::run::run(&repo, args, None).unwrap();
        r(&["config", "user.name", "T"]);
        r(&["config", "user.email", "t@example.com"]);
        r(&["config", "commit.gpgsign", "false"]);
        r(&["config", "tag.gpgsign", "false"]);
        std::fs::write(repo.join("a"), "1").unwrap();
        r(&["add", "."]);
        r(&["commit", "-qm", "one"]);
        create_branch(&repo, "feat/x", "main", false).unwrap();
        create_branch(&repo, "feat/y", "main", true).unwrap();
        assert_eq!(r(&["branch", "--show-current"]).text().trim(), "feat/y");
        rename_branch(&repo, "feat/x", "feat/z").unwrap();
        create_tag(&repo, "v1", "HEAD", "").unwrap();
        create_tag(&repo, "v2", "HEAD", "Release").unwrap();
        assert_eq!(r(&["cat-file", "-t", "v2"]).text().trim(), "tag");
        let wt = suggest_worktree_path(&repo, "feat/w");
        add_worktree(&repo, &wt, Some("feat/w"), "main", false).unwrap();
        assert!(Path::new(&wt).join("a").exists());
        assert!(create_branch(&repo, "feat/z", "main", false).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
