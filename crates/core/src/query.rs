//! CommitQuery.swift: what the history's search field holds. Plain words
//! filter the loaded commits (message, first body line, author, sha). Two
//! terms ask git instead, over the whole history of every branch:
//!
//! ```text
//! file:Parsers        commits that changed a file whose path contains "Parsers"
//! change:"old name"   commits that added or removed that text (git log -S)
//! ```
//!
//! Both ignore case. Quotes keep a value with spaces together.

use std::collections::HashSet;
use std::path::Path;

use crate::git::Commit;
use crate::run;

/// Most commits a `file:` / `change:` search finds (the newest ones).
pub const HISTORY_SEARCH_LIMIT: usize = 2000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitQuery {
    /// The plain words, lowercased, one space between them.
    pub text: String,
    pub file: Option<String>,
    pub change: Option<String>,
}

impl CommitQuery {
    pub fn new(input: &str) -> CommitQuery {
        let mut q = CommitQuery::default();
        let mut words: Vec<&str> = Vec::new();
        let mut rest = input;
        loop {
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }
            if let Some((is_file, value, after)) = term(rest) {
                // A term without a value is still being typed: it filters nothing yet.
                if !value.is_empty() {
                    if is_file { q.file = Some(value) } else { q.change = Some(value) }
                }
                rest = after;
                continue;
            }
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            words.push(&rest[..end]);
            rest = &rest[end..];
        }
        q.text = words.join(" ").to_lowercase();
        q
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && !self.searches_history()
    }

    /// Has a `file:` or `change:` term: the commits come from `git log`.
    pub fn searches_history(&self) -> bool {
        self.file.is_some() || self.change.is_some()
    }

    /// Identifies the `git log` this query needs; equal keys give the same commits.
    pub fn history_key(&self) -> Option<String> {
        self.searches_history().then(|| format!("{}\u{1f}{}", self.file.as_deref().unwrap_or(""), self.change.as_deref().unwrap_or("")))
    }

    /// Whether the plain words match: subject, first body line, author, start of the sha.
    pub fn matches(&self, c: &Commit) -> bool {
        let t = &self.text;
        t.is_empty() || c.subject.to_lowercase().contains(t) || c.author.to_lowercase().contains(t) || c.id.starts_with(t.as_str()) || c.body.to_lowercase().contains(t)
    }

    pub fn log_options(&self) -> Vec<String> {
        self.change.as_ref().map(|c| vec!["-i".to_string(), format!("-S{c}")]).unwrap_or_default()
    }

    /// Pathspecs for `file:`: any path that contains the text; `*` and `?` stay wildcards.
    pub fn log_pathspecs(&self) -> Vec<String> {
        let Some(file) = &self.file else { return vec![] };
        let mut escaped = String::new();
        for c in file.chars() {
            if c == '\\' || c == '[' {
                escaped.push('\\');
            }
            escaped.push(c);
        }
        vec![format!(":(top,icase)*{escaped}*")]
    }
}

/// "file:" or "change:" at the start of `s`: (is_file, value, rest).
fn term(s: &str) -> Option<(bool, String, &str)> {
    let lower: String = s.chars().take(7).collect::<String>().to_lowercase();
    let (is_file, skip) = if lower.starts_with("file:") {
        (true, 5)
    } else if lower.starts_with("change:") {
        (false, 7)
    } else {
        return None;
    };
    let value = &s[s.char_indices().nth(skip).map(|(i, _)| i).unwrap_or(s.len())..];
    if let Some(v) = value.strip_prefix('"') {
        let end = v.find('"').unwrap_or(v.len());
        let rest = if end < v.len() { &v[end + 1..] } else { &v[end..] };
        return Some((is_file, v[..end].trim().to_string(), rest));
    }
    let end = value.find(char::is_whitespace).unwrap_or(value.len());
    Some((is_file, value[..end].to_string(), &value[end..]))
}

/// The ids of the commits a history query finds, newest first, over every
/// branch and the whole history. Runs git; call it off the UI thread.
pub fn search_history(root: &Path, q: &CommitQuery) -> Vec<String> {
    let limit = format!("-n{HISTORY_SEARCH_LIMIT}");
    let mut args: Vec<String> = vec!["log".into(), "--date-order".into(), limit, "--format=%H".into()];
    args.extend(q.log_options());
    args.extend(["--branches", "--remotes", "--tags"].map(String::from));
    if !run::text(root, &["rev-parse", "-q", "--verify", "HEAD"]).trim().is_empty() {
        args.push("HEAD".into());
    }
    args.push("--".into());
    args.extend(q.log_pathspecs());
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    run::text(root, &a).lines().map(str::to_string).filter(|l| !l.is_empty()).collect()
}

/// Which loaded commits a query shows. `found` is the history search result, if any.
pub fn filter(commits: &[Commit], q: &CommitQuery, found: Option<&HashSet<String>>) -> Vec<usize> {
    commits
        .iter()
        .enumerate()
        .filter(|(_, c)| q.matches(c) && (!q.searches_history() || found.is_some_and(|f| f.contains(&c.id))))
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_words_and_terms() {
        let q = CommitQuery::new("Fix  file:Parsers change:\"old name\" Login");
        assert_eq!(q.text, "fix login");
        assert_eq!(q.file.as_deref(), Some("Parsers"));
        assert_eq!(q.change.as_deref(), Some("old name"));
        assert!(q.searches_history());

        let typing = CommitQuery::new("file:");
        assert!(typing.file.is_none() && typing.is_empty());
        assert_eq!(CommitQuery::new("FILE:a b").file.as_deref(), Some("a"));
        assert_eq!(CommitQuery::new("change:\"open").change.as_deref(), Some("open"));
    }

    #[test]
    fn pathspecs_escape_brackets() {
        assert_eq!(CommitQuery::new("file:a[1]").log_pathspecs(), vec![":(top,icase)*a\\[1]*"]);
        assert_eq!(CommitQuery::new("change:x").log_options(), vec!["-i", "-Sx"]);
    }
}
