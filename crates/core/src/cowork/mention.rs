//! MentionCompletion (CommentThread.swift): completing the "@par" being
//! typed at the end of a text.

use super::models::TeamMember;

fn handle_char(c: char) -> bool {
    c.is_alphanumeric() || c == '.' || c == '_' || c == '-'
}

/// TeamMember.mentionHandle: the handle, else the email's local part.
pub fn handle(p: &TeamMember) -> String {
    if p.handle.is_empty() { p.email.split('@').next().unwrap_or("").to_string() } else { p.handle.clone() }
}

/// The handle prefix after a trailing "@" (may be empty), or None when the
/// text doesn't end in a mention being typed.
pub fn pending_query(text: &str) -> Option<&str> {
    let at = text.rfind('@')?;
    if let Some(before) = text[..at].chars().last()
        && !(before.is_whitespace() || before == '(')
    {
        return None;
    }
    let q = &text[at + 1..];
    (q.chars().count() <= 32 && q.chars().all(handle_char)).then_some(q)
}

/// People whose handle, email or a word of their name starts with the query.
pub fn candidates(query: &str, people: &[TeamMember], limit: usize) -> Vec<TeamMember> {
    let q = query.to_lowercase();
    let matches: Vec<&TeamMember> = people
        .iter()
        .filter(|p| {
            q.is_empty()
                || handle(p).to_lowercase().starts_with(&q)
                || p.email.to_lowercase().starts_with(&q)
                || p.name.to_lowercase().split(' ').any(|w| w.starts_with(&q))
        })
        .collect();
    // An exact, complete handle needs no suggestion.
    if matches.len() == 1 && handle(matches[0]).to_lowercase() == q {
        return Vec::new();
    }
    matches.into_iter().take(limit).cloned().collect()
}

/// Replaces the trailing "@par" with "@handle ".
pub fn complete(text: &str, person: &TeamMember) -> String {
    match text.rfind('@') {
        Some(at) => format!("{}@{} ", &text[..at], handle(person)),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn people() -> Vec<TeamMember> {
        vec![TeamMember::new("kim", "Kim Tanaka", "kim@x.com"), TeamMember::new("", "Sam Rivera", "sam@x.com"), TeamMember::new("alex", "Alex Doe", "a@x.com")]
    }

    #[test]
    fn pending() {
        assert_eq!(pending_query("hi @ki"), Some("ki"));
        assert_eq!(pending_query("@"), Some(""));
        assert_eq!(pending_query("(@s"), Some("s"));
        assert_eq!(pending_query("mail a@b"), None);
        assert_eq!(pending_query("hi @kim done"), None);
        assert_eq!(pending_query("no mention"), None);
    }

    #[test]
    fn matching_and_completing() {
        let p = people();
        let names = |v: Vec<TeamMember>| v.into_iter().map(|m| m.name).collect::<Vec<_>>();
        assert_eq!(names(candidates("ri", &p, 5)), ["Sam Rivera"]);
        assert_eq!(names(candidates("", &p, 2)).len(), 2);
        assert!(candidates("kim", &p, 5).is_empty());
        assert_eq!(names(candidates("sa", &p, 5)), ["Sam Rivera"]);
        assert_eq!(complete("thanks @ri", &p[1]), "thanks @sam ");
    }
}
