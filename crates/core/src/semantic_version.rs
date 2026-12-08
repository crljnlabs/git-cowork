//! SemanticVersion.swift: "1.2.3" (optionally "v1.2.3" or "1.2.3-beta.1"),
//! compared the semver way: numbers numerically, and a pre-release sorts
//! before its release.

use std::cmp::Ordering;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SemanticVersion {
    pub major: i64,
    pub minor: i64,
    pub patch: i64,
    /// "beta.1" in "1.2.3-beta.1"; empty for a release.
    pub prerelease: String,
}

impl SemanticVersion {
    pub fn new(text: &str) -> Option<Self> {
        let mut s = trim_spaces(text);
        if let Some(rest) = s.strip_prefix(['v', 'V']) {
            s = rest;
        }
        let (core, prerelease) = match s.split_once('-') {
            Some((c, p)) => (c, p),
            None => (s, ""),
        };
        let parts: Vec<Option<i64>> = core.split('.').map(|p| p.parse::<i64>().ok().filter(|n| *n >= 0)).collect();
        if !(1..=3).contains(&parts.len()) || parts.iter().any(Option::is_none) {
            return None;
        }
        let n = |i: usize| parts.get(i).copied().flatten().unwrap_or(0);
        Some(Self { major: n(0), minor: n(1), patch: n(2), prerelease: prerelease.to_string() })
    }
}

impl fmt::Display for SemanticVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.prerelease.is_empty() {
            write!(f, "-{}", self.prerelease)?;
        }
        Ok(())
    }
}

impl Ord for SemanticVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        let core = (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch));
        if core != Ordering::Equal {
            return core;
        }
        // 1.2.3-beta < 1.2.3; between two pre-releases, compare identifiers.
        match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            // Ties ("01" vs "1") fall back to the text, so Ord agrees with Eq.
            (false, false) => numeric_cmp(&self.prerelease, &other.prerelease)
                .then_with(|| self.prerelease.cmp(&other.prerelease)),
        }
    }
}

impl PartialOrd for SemanticVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// `String.compare(_:options: .numeric)`: digit runs compared as numbers,
/// everything else character by character, case-sensitive.
fn numeric_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n = String::new();
                while let Some(c) = x.peek().copied().filter(char::is_ascii_digit) {
                    n.push(c);
                    x.next();
                }
                let mut m = String::new();
                while let Some(d) = y.peek().copied().filter(char::is_ascii_digit) {
                    m.push(d);
                    y.next();
                }
                let (n, m) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
                let o = n.len().cmp(&m.len()).then_with(|| n.cmp(m));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                if c != d {
                    return c.cmp(&d);
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Swift's `trimmingCharacters(in: .whitespaces)`: spaces and tabs, but not
/// line breaks.
pub(crate) fn trim_spaces(s: &str) -> &str {
    s.trim_matches(|c: char| {
        c == '\t' || (c.is_whitespace() && !matches!(c, '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> SemanticVersion {
        SemanticVersion::new(s).unwrap()
    }

    #[test]
    fn parses() {
        assert_eq!(SemanticVersion::new("v1.2.3").map(|v| v.to_string()).as_deref(), Some("1.2.3"));
        assert_eq!(SemanticVersion::new("0.10").map(|v| v.to_string()).as_deref(), Some("0.10.0"));
        assert_eq!(SemanticVersion::new("2.0.0-beta.2").map(|v| v.prerelease).as_deref(), Some("beta.2"));
        assert_eq!(SemanticVersion::new(""), None);
        assert_eq!(SemanticVersion::new("1.x.3"), None);
        assert_eq!(SemanticVersion::new("1.2.3.4"), None);
    }

    #[test]
    fn orders() {
        assert!(v("0.9.2") < v("0.10.0"));
        assert!(v("0.1.0") < v("0.1.1"));
        assert!(v("1.0.0-beta.2") < v("1.0.0-beta.10"));
        assert!(v("1.0.0-beta") < v("1.0.0"));
        assert!(!(v("1.0.0") < v("1.0.0-rc.1")));
        assert_eq!(v("v1.2.3"), v("1.2.3"));
    }
}
