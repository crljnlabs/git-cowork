//! Stashes: list, contents, and the stash actions. Ports StashParts.swift,
//! Parsers.parseStashes, RepoModel.stashContents and the stash part of
//! RepoActions.swift.

use std::collections::HashSet;
use std::path::Path;

use crate::git::details;
use crate::run::{self, GitError};
use crate::status::FileChange;

/// `git stash list` format: Parsers.stashFormat plus a short date for the row.
pub const FORMAT: &str = "--format=%H%x1f%gd%x1f%P%x1f%ct%x1f%cd%x1f%s";
const SHORT_DATE: &str = "--date=format-local:%e %b %y";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stash {
    pub sha: String,
    /// stash@{0}
    pub selector: String,
    pub message: String,
    /// The commit it was made on (its first parent), where the history draws it.
    pub parent: Option<String>,
    /// Unix seconds.
    pub time: Option<i64>,
    /// "27 Nov 26", for rows older than a week.
    pub short_date: String,
}

impl Stash {
    /// "On main: fix login" → ("main", "fix login"). Branch names can't hold a colon.
    fn message_parts(&self) -> Option<(&str, &str)> {
        let body = self.message.strip_prefix("WIP on ").or_else(|| self.message.strip_prefix("On "))?;
        body.split_once(": ")
    }

    /// The branch the stash was made on, nil on a detached HEAD.
    pub fn branch(&self) -> Option<&str> {
        self.message_parts().map(|(b, _)| b).filter(|b| *b != "(no branch)")
    }

    /// The message given when stashing. None for git's own
    /// "WIP on main: 3b629a8 Subject", which only repeats the last commit.
    pub fn title(&self) -> Option<&str> {
        match self.message_parts() {
            None => (!self.message.is_empty()).then_some(self.message.as_str()),
            Some((_, rest)) => (!self.message.starts_with("WIP on ") && !rest.is_empty()).then_some(rest),
        }
    }
}

pub fn parse(output: &str) -> Vec<Stash> {
    output
        .lines()
        .filter(|l| !l.is_empty())
        .enumerate()
        .filter_map(|(i, line)| {
            let f: Vec<&str> = line.splitn(6, '\u{1f}').collect();
            (f.len() == 6).then(|| Stash {
                sha: f[0].to_string(),
                // `--date` also reformats %gd ("stash@{5 Dec 26}"); the list is
                // in stack order, so the index is the selector.
                selector: format!("stash@{{{i}}}"),
                message: f[5].to_string(),
                parent: f[2].split(' ').next().filter(|p| !p.is_empty()).map(str::to_string),
                time: f[3].parse().ok(),
                short_date: f[4].trim().to_string(),
            })
        })
        .collect()
}

pub fn load(root: &Path) -> Vec<Stash> {
    parse(&run::text(root, &["stash", "list", SHORT_DATE, FORMAT]))
}

/// The commits a stash is made of: first parent = the commit it was made on,
/// third (only with --include-untracked) = a parentless commit with the
/// untracked files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StashParts {
    pub base: String,
    pub untracked: Option<String>,
}

impl StashParts {
    pub fn new(parents: &[String]) -> Option<StashParts> {
        (parents.len() >= 2).then(|| StashParts { base: parents[0].clone(), untracked: parents.get(2).cloned() })
    }
}

/// What a stash holds, for its panel (RepoQueries.StashContents).
#[derive(Clone, Debug)]
pub struct StashContents {
    pub sha: String,
    pub parts: StashParts,
    /// Changed files first, then the untracked ones.
    pub files: Vec<FileChange>,
    pub untracked_paths: HashSet<String>,
    pub author: String,
    pub email: String,
    /// "05.12.2026, 04:10" like Commit::stamp.
    pub stamp: String,
}

impl StashContents {
    /// (commit, parent) the diff of `file` is taken from.
    pub fn source(&self, file: &FileChange) -> (String, Option<String>) {
        match &self.parts.untracked {
            Some(u) if self.untracked_paths.contains(&file.path) => (u.clone(), None),
            _ => (self.sha.clone(), Some(self.parts.base.clone())),
        }
    }
}

pub fn contents(root: &Path, stash: &Stash) -> Option<StashContents> {
    let head = run::text(root, &["show", "-s", "--date=format-local:%d.%m.%Y, %H:%M", "--format=%P%x1f%an%x1f%ae%x1f%ad", &stash.sha]);
    let f: Vec<&str> = head.trim_end().splitn(4, '\u{1f}').collect();
    if f.len() != 4 {
        return None;
    }
    let parents: Vec<String> = f[0].split(' ').filter(|p| !p.is_empty()).map(str::to_string).collect();
    let parts = StashParts::new(&parents)?;
    let mut files = details(root, &stash.sha, Some(&parts.base)).files;
    let mut untracked_paths = HashSet::new();
    if let Some(u) = &parts.untracked {
        let added = details(root, u, None).files;
        untracked_paths = added.iter().map(|f| f.path.clone()).collect();
        files.extend(added);
    }
    Some(StashContents {
        sha: stash.sha.clone(),
        parts,
        files,
        untracked_paths,
        author: f[1].to_string(),
        email: f[2].to_string(),
        stamp: f[3].trim().to_string(),
    })
}

/// `git stash push --include-untracked [-m message]` (RepoActions.stash).
pub fn push(root: &Path, message: &str) -> Result<(), GitError> {
    let mut args = vec!["stash", "push", "--include-untracked"];
    if !message.is_empty() {
        args.extend(["-m", message]);
    }
    crate::log::run(root, &args, None).map(|_| ())
}

/// Pop the given stash, or the newest one.
pub fn pop(root: &Path, selector: Option<&str>) -> Result<(), GitError> {
    let mut args = vec!["stash", "pop"];
    args.extend(selector);
    crate::log::run(root, &args, None).map(|_| ())
}

pub fn apply(root: &Path, selector: &str) -> Result<(), GitError> {
    crate::log::run(root, &["stash", "apply", selector], None).map(|_| ())
}

pub fn drop(root: &Path, selector: &str) -> Result<(), GitError> {
    crate::log::run(root, &["stash", "drop", selector], None).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stash(message: &str) -> Stash {
        Stash { sha: "a".into(), selector: "stash@{0}".into(), message: message.into(), parent: None, time: None, short_date: String::new() }
    }

    #[test]
    fn message_parts_like_the_mac() {
        // StashPartsTests
        let s = stash("On main: fix login");
        assert_eq!((s.branch(), s.title()), (Some("main"), Some("fix login")));
        let s = stash("WIP on feature/x: 3b629a8 Subject");
        assert_eq!((s.branch(), s.title()), (Some("feature/x"), None));
        let s = stash("WIP on (no branch): 3b629a8 Subject");
        assert_eq!((s.branch(), s.title()), (None, None));
        let s = stash("something else");
        assert_eq!((s.branch(), s.title()), (None, Some("something else")));
        assert_eq!(stash("").title(), None);
    }

    #[test]
    fn parts_need_two_parents() {
        assert_eq!(StashParts::new(&["a".into()]), None);
        assert_eq!(StashParts::new(&["a".into(), "b".into()]), Some(StashParts { base: "a".into(), untracked: None }));
        assert_eq!(
            StashParts::new(&["a".into(), "b".into(), "c".into()]),
            Some(StashParts { base: "a".into(), untracked: Some("c".into()) })
        );
    }

    #[test]
    fn parse_list() {
        let out = "abc\u{1f}stash@{0}\u{1f}p1 p2 p3\u{1f}1700000000\u{1f}14 Nov 23\u{1f}On main: x\nbad line\n";
        let s = parse(out);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].parent.as_deref(), Some("p1"));
        assert_eq!(s[0].time, Some(1_700_000_000));
        assert_eq!(s[0].title(), Some("x"));
    }

    #[test]
    fn push_list_contents_pop_in_a_temp_repo() {
        let dir = std::env::temp_dir().join(format!("gc-stash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let g = |args: &[&str]| run::run(&dir, args, None).unwrap();
        g(&["init", "-q", "-b", "main"]);
        g(&["config", "user.name", "T"]);
        g(&["config", "user.email", "t@example.com"]);
        g(&["config", "commit.gpgsign", "false"]);
        std::fs::write(dir.join("a.txt"), "1\n").unwrap();
        g(&["add", "."]);
        g(&["commit", "-qm", "init"]);
        std::fs::write(dir.join("a.txt"), "2\n").unwrap();
        std::fs::write(dir.join("new.txt"), "n\n").unwrap();
        push(&dir, "my work").unwrap();
        let list = load(&dir);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title(), Some("my work"));
        assert_eq!(list[0].branch(), Some("main"));
        let c = contents(&dir, &list[0]).unwrap();
        let paths: Vec<&str> = c.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["a.txt", "new.txt"]);
        assert!(c.untracked_paths.contains("new.txt"));
        assert_eq!(c.source(&c.files[1]).1, None);
        pop(&dir, None).unwrap();
        assert!(load(&dir).is_empty());
        // Git for Windows checks out with CRLF (core.autocrlf in its system config).
        assert_eq!(std::fs::read_to_string(dir.join("new.txt")).unwrap().replace("\r\n", "\n"), "n\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
