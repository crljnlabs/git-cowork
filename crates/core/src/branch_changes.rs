//! RepoModel.branchChanges (RepoQueries.swift): the files a branch changed
//! since its merge base with `base`, for the review panel.

use std::path::Path;

use crate::git::parse_name_status;
use crate::status::FileChange;
use crate::names;
use crate::run;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BranchChanges {
    pub files: Vec<FileChange>,
    /// The branch tip and the merge base the files compare (for the diff).
    pub tip: String,
    pub merge_base: String,
    pub error: Option<String>,
}

pub(crate) fn sha(dir: &Path, rev: &str) -> Option<String> {
    let spec = format!("{rev}^{{commit}}");
    let o = run::execute(dir, &["rev-parse", "--verify", "--quiet", "--end-of-options", &spec], None);
    let s = o.text().trim().to_string();
    (o.ok() && !s.is_empty()).then_some(s)
}

pub(crate) fn is_ancestor(dir: &Path, a: &str, b: &str) -> bool {
    run::execute(dir, &["merge-base", "--is-ancestor", a, b], None).ok()
}

/// RepoQueries.resolvedTip: the local branch, or its remote-tracking copy
/// when that is ahead (`preferred` remote first, then the others).
pub fn resolved_tip(dir: &Path, name: &str, remotes: &[String], preferred: &str) -> Option<String> {
    let local = sha(dir, &format!("refs/heads/{name}"));
    let mut order: Vec<&str> = remotes.iter().map(String::as_str).filter(|r| *r == preferred).collect();
    order.extend(remotes.iter().map(String::as_str).filter(|r| *r != preferred));
    let remote = order.iter().find_map(|r| sha(dir, &format!("refs/remotes/{r}/{name}")));
    match (local, remote) {
        (Some(l), Some(r)) => Some(if is_ancestor(dir, &r, &l) { l } else { r }),
        (Some(l), None) => Some(l),
        (None, Some(r)) => Some(r),
        (None, None) => None,
    }
}

/// The review's branch against its base. Runs git: call off the UI thread.
/// Both names come from a review file, so they are checked first.
pub fn branch_changes(dir: &Path, branch: &str, base: &str, remotes: &[String], preferred: &str) -> BranchChanges {
    let fail = |e: String| BranchChanges { error: Some(e), ..Default::default() };
    for name in [branch, base] {
        if !names::is_valid(name) {
            return fail(format!("{name} isn't a valid branch name."));
        }
    }
    let Some(tip) = resolved_tip(dir, branch, remotes, preferred) else {
        return fail(format!("Branch {branch} isn't here yet. Fetch to get it."));
    };
    let Some(base_tip) = resolved_tip(dir, base, remotes, preferred) else {
        return fail(format!("Base branch {base} not found."));
    };
    let mb = run::execute(dir, &["merge-base", &base_tip, &tip], None);
    let mb = mb.text().trim().to_string();
    if mb.is_empty() {
        return fail(format!("{branch} and {base} have no common history."));
    }
    let files = parse_name_status(&run::text(dir, &["diff", "--name-status", "-z", "-M", &mb, &tip]));
    BranchChanges { files, tip, merge_base: mb, error: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sh(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@x", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {}", args.join(" "));
    }

    #[test]
    fn files_since_merge_base() {
        let dir: PathBuf = std::env::temp_dir().join(format!("gc-branch-changes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        sh(&dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        sh(&dir, &["add", "."]);
        sh(&dir, &["commit", "-qm", "one"]);
        sh(&dir, &["switch", "-qc", "feature"]);
        std::fs::write(dir.join("b.txt"), "b").unwrap();
        std::fs::write(dir.join("a.txt"), "a2").unwrap();
        sh(&dir, &["add", "."]);
        sh(&dir, &["commit", "-qm", "two"]);
        sh(&dir, &["switch", "-q", "main"]);
        // A later commit on main doesn't show up as a change of the branch.
        std::fs::write(dir.join("c.txt"), "c").unwrap();
        sh(&dir, &["add", "."]);
        sh(&dir, &["commit", "-qm", "three"]);

        let c = branch_changes(&dir, "feature", "main", &[], "origin");
        assert_eq!(c.error, None);
        let mut paths: Vec<_> = c.files.iter().map(|f| f.path.as_str()).collect();
        paths.sort();
        assert_eq!(paths, ["a.txt", "b.txt"]);
        assert!(branch_changes(&dir, "nope", "main", &[], "origin").error.unwrap().contains("isn't here yet"));
        assert!(branch_changes(&dir, "--upload-pack=x", "main", &[], "origin").error.unwrap().contains("valid branch name"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
