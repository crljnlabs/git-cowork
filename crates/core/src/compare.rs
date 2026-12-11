//! Compare (this app's own; the Mac app has none): what differs between
//! two states of the repository, two commits, branches or tags, as a list
//! of files whose diffs the diff view shows.

use std::path::Path;

use crate::branch_changes::{is_ancestor, sha};
use crate::git::parse_name_status;
use crate::i18n::trf;
use crate::run;
use crate::status::FileChange;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Comparison {
    /// The two sides as shas: the diff goes from `from` to `to`.
    pub from: String,
    pub to: String,
    /// What the files are measured from: `from`, or with `since_base` the
    /// commit both sides share.
    pub base: String,
    pub files: Vec<FileChange>,
    /// Commits only on `from`, and only on `to`.
    pub only_from: usize,
    pub only_to: usize,
    /// The sides came the other way round and were turned: the older one,
    /// an ancestor of the other, is `from`, so what was added shows as added.
    pub swapped: bool,
}

/// Compares `a` with `b` (any revisions: names or shas). With `auto_order`
/// an ancestor of the other side becomes `from`. With `since_base` the
/// files are what `to` changed since the commit both share (what a pull
/// request shows), else the plain difference between the two. Runs git:
/// call off the UI thread.
pub fn compare(dir: &Path, a: &str, b: &str, auto_order: bool, since_base: bool) -> Result<Comparison, String> {
    let resolve = |rev: &str| sha(dir, rev).ok_or_else(|| trf("Couldn't find %@.", &[&rev]));
    let (mut from, mut to) = (resolve(a)?, resolve(b)?);
    let swapped = auto_order && from != to && is_ancestor(dir, &to, &from);
    if swapped {
        std::mem::swap(&mut from, &mut to);
    }
    let base = if since_base {
        let mb = run::text(dir, &["merge-base", &from, &to]).trim().to_string();
        if mb.is_empty() {
            return Err(trf("%@ and %@ have no commit in common.", &[&a, &b]));
        }
        mb
    } else {
        from.clone()
    };
    let files = parse_name_status(&run::text(dir, &["diff-tree", "-r", "-z", "-M", "--name-status", "--no-commit-id", &base, &to]));
    let counts = run::text(dir, &["rev-list", "--left-right", "--count", &format!("{from}...{to}")]);
    let mut n = counts.split_whitespace().map(|c| c.parse::<usize>().unwrap_or(0));
    let (only_from, only_to) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
    Ok(Comparison { from, to, base, files, only_from, only_to, swapped })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::credentials::tests::TempDir;
    use crate::status::FileStatus;

    fn git(dir: &Path, args: &[&str]) -> String {
        let o = std::process::Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn commit(dir: &Path, file: &str, text: &str, message: &str) {
        std::fs::write(dir.join(file), text).unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", message]);
    }

    /// main: base, then "main work"; feature (from base): renames a.txt and
    /// adds b.txt in two commits.
    fn repo() -> TempDir {
        let t = TempDir::new("compare");
        let d = t.path.as_path();
        git(d, &["init", "-q"]);
        commit(d, "a.txt", "one\ntwo\nthree\nfour\nfive\n", "base");
        git(d, &["switch", "-q", "-c", "feature"]);
        git(d, &["mv", "a.txt", "renamed.txt"]);
        git(d, &["commit", "-q", "-m", "rename"]);
        commit(d, "b.txt", "new\n", "add b");
        git(d, &["switch", "-q", "main"]);
        commit(d, "main.txt", "main\n", "main work");
        t
    }

    fn paths(c: &Comparison) -> Vec<(&str, FileStatus)> {
        c.files.iter().map(|f| (f.path.as_str(), f.status)).collect()
    }

    #[test]
    fn direct_and_since_the_common_base() {
        let t = repo();
        let d = t.path.as_path();
        let direct = compare(d, "main", "feature", true, false).unwrap();
        assert!(!direct.swapped);
        assert_eq!(direct.base, direct.from);
        assert_eq!((direct.only_from, direct.only_to), (1, 2));
        let mut p = paths(&direct);
        p.sort_by_key(|(path, _)| *path);
        // main's own file shows as removed: the plain difference.
        assert_eq!(p, [("b.txt", FileStatus::Added), ("main.txt", FileStatus::Deleted), ("renamed.txt", FileStatus::Renamed)]);
        assert_eq!(direct.files.iter().find(|f| f.path == "renamed.txt").unwrap().old_path.as_deref(), Some("a.txt"));

        // Since the base: only what feature did, as a pull request shows it.
        let since = compare(d, "main", "feature", true, true).unwrap();
        assert_eq!(since.base, git(d, &["rev-parse", "main~1"]));
        let mut p = paths(&since);
        p.sort_by_key(|(path, _)| *path);
        assert_eq!(p, [("b.txt", FileStatus::Added), ("renamed.txt", FileStatus::Renamed)]);
    }

    #[test]
    fn the_older_side_comes_first() {
        let t = repo();
        let d = t.path.as_path();
        // feature~2 is base, an ancestor of feature: picked second, still `from`.
        let c = compare(d, "feature", "feature~2", true, false).unwrap();
        assert!(c.swapped);
        assert_eq!(c.from, git(d, &["rev-parse", "feature~2"]));
        assert_eq!(c.to, git(d, &["rev-parse", "feature"]));
        assert_eq!((c.only_from, c.only_to), (0, 2));
        assert!(c.files.iter().all(|f| f.status != FileStatus::Deleted || f.path == "a.txt"));
        // As given, when asked: the other way round.
        let r = compare(d, "feature", "feature~2", false, false).unwrap();
        assert!(!r.swapped);
        assert_eq!(r.from, c.to);
        assert!(r.files.iter().any(|f| f.path == "b.txt" && f.status == FileStatus::Deleted));
    }

    #[test]
    fn same_missing_and_unrelated() {
        let t = repo();
        let d = t.path.as_path();
        let same = compare(d, "main", "main", true, true).unwrap();
        assert!(same.files.is_empty() && !same.swapped);
        assert_eq!((same.only_from, same.only_to), (0, 0));

        assert_eq!(compare(d, "main", "nope", true, false).unwrap_err(), "Couldn't find nope.");
        // An option can't sneak in as a revision.
        assert!(compare(d, "--output=x", "main", true, false).is_err());

        git(d, &["switch", "-q", "--orphan", "other"]);
        commit(d, "x.txt", "x\n", "unrelated");
        let unrelated = compare(d, "main", "other", true, false).unwrap();
        assert!(unrelated.files.iter().any(|f| f.path == "x.txt" && f.status == FileStatus::Added));
        assert_eq!(compare(d, "main", "other", true, true).unwrap_err(), "main and other have no commit in common.");
    }
}
