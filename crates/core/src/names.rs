//! Names.swift: valid ref names, slugs, branch names for tasks, and the
//! checks that keep teammate-written branch fields away from git unless
//! they are plain branch names.

use crate::cowork::{CoworkTask, ReviewRequest};

/// Whether `name` is a valid branch or tag name (RefName.isValid).
pub fn is_valid(name: &str) -> bool {
    let n = name;
    if n.is_empty() || n == "@" || n.starts_with('-') || n.starts_with('/') || n.ends_with('/') || n.ends_with('.') {
        return false;
    }
    for bad in ["..", "~", "^", ":", "?", "*", "[", "\\", " ", "@{", "//"] {
        if n.contains(bad) {
            return false;
        }
    }
    if n.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7F) {
        return false;
    }
    // Each "/"-separated part: not starting with "." and not ending in ".lock".
    !n.split('/').filter(|p| !p.is_empty()).any(|p| p.starts_with('.') || p.ends_with(".lock"))
}

/// "Cache user sessions!" -> "cache-user-sessions", at most `max` characters.
pub fn slug(title: &str, max: usize) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in title.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            out.push(ch);
            dash = false;
        } else {
            dash = true;
        }
        if out.chars().count() >= max {
            break;
        }
    }
    out
}

/// Branch for "Start Task": "CW-a3f9-cache-user-sessions".
pub fn task_branch(task: &CoworkTask) -> String {
    let s = slug(&task.title, 40);
    if s.is_empty() { task.id.clone() } else { format!("{}-{s}", task.id) }
}

/// "origin/feature/x" -> ("origin", "feature/x"). Remote names may contain
/// "/", so the longest known remote wins; without one, the part before the
/// first "/". None without a "/".
pub fn split_remote<'a>(name: &'a str, remotes: &[String]) -> Option<(&'a str, &'a str)> {
    if let Some(r) = remotes
        .iter()
        .filter(|r| name.len() > r.len() + 1 && name.starts_with(r.as_str()) && name.as_bytes()[r.len()] == b'/')
        .max_by_key(|r| r.len())
    {
        return Some((&name[..r.len()], &name[r.len() + 1..]));
    }
    let slash = name.find('/')?;
    if slash == 0 || slash + 1 == name.len() {
        return None;
    }
    Some((&name[..slash], &name[slash + 1..]))
}

/// The task's linked branch, if it's a valid branch name. Tasks are written
/// by teammates, so the field is checked before git ever sees it.
pub fn linked_branch(task: &CoworkTask) -> Option<&str> {
    task.branch.as_deref().filter(|b| is_valid(b))
}

/// A review's branch and base, when both are valid branch names.
pub fn valid_branches(r: &ReviewRequest) -> Option<(&str, &str)> {
    (is_valid(&r.branch) && is_valid(&r.base)).then_some((r.branch.as_str(), r.base.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ref_names() {
        for ok in ["main", "feature/login", "CW-a3f9-cache", "release-1.8.6"] {
            assert!(is_valid(ok), "{ok}");
        }
        for bad in ["", "@", "-x", "a..b", "a b", "x.lock", "a/.hidden", "a/b.lock/c", "a~1", "a^", "a:b", "x/", "a@{1}", "tab\tname"] {
            assert!(!is_valid(bad), "{bad}");
        }
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Cache user sessions!", 40), "cache-user-sessions");
        assert_eq!(slug("  Ümlaut & émoji 🎉 ok ", 40), "mlaut-moji-ok");
    }

    #[test]
    fn longest_known_remote_wins() {
        assert_eq!(split_remote("origin/feature/x", &["origin".into()]), Some(("origin", "feature/x")));
        assert_eq!(split_remote("team/a/main", &["team".into(), "team/a".into()]), Some(("team/a", "main")));
    }

    #[test]
    fn first_slash_without_known_remote() {
        assert_eq!(split_remote("up/feat/y", &[]), Some(("up", "feat/y")));
        assert_eq!(split_remote("main", &["origin".into()]), None);
        assert_eq!(split_remote("origin/", &[]), None);
    }
}
