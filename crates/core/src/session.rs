//! OpenSession.swift: the repositories open in tabs, in tab order, so the
//! next launch opens them again (Settings › Reopen repositories at launch).
//! Kept in $XDG_STATE_HOME/git-cowork/session, one path per line; the
//! selected tab's line starts with "* ".

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Session {
    pub tabs: Vec<PathBuf>,
    pub selected: Option<PathBuf>,
}

impl Session {
    pub fn parse(text: &str) -> Self {
        let mut s = Session::default();
        for line in text.lines() {
            let (selected, path) = match line.strip_prefix("* ") {
                Some(p) => (true, p),
                None => (false, line),
            };
            if path.trim().is_empty() {
                continue;
            }
            let path = PathBuf::from(path);
            if s.tabs.contains(&path) {
                continue;
            }
            if selected {
                s.selected = Some(path.clone());
            }
            s.tabs.push(path);
        }
        s
    }

    pub fn serialize(&self) -> String {
        self.tabs
            .iter()
            .map(|p| {
                let mark = if self.selected.as_ref() == Some(p) { "* " } else { "" };
                format!("{mark}{}\n", p.display())
            })
            .collect()
    }

    /// Only folders that are still there; the selected one falls back to the first.
    pub fn existing(mut self) -> Self {
        self.tabs.retain(|p| p.is_dir());
        if !self.selected.as_ref().is_some_and(|s| self.tabs.contains(s)) {
            self.selected = self.tabs.first().cloned();
        }
        self
    }
}

pub fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("git-cowork").join("session"))
}

pub fn load() -> Session {
    path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| Session::parse(&t)).unwrap_or_default()
}

/// Saves the open tabs. An empty list isn't saved: closing the last window
/// keeps its tabs for the next launch, as on the Mac.
pub fn save(session: &Session) -> std::io::Result<()> {
    if session.tabs.is_empty() {
        return Ok(());
    }
    let Some(file) = path() else { return Ok(()) };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, session.serialize())?;
    std::fs::rename(tmp, &file)
}

/// For tests and comparisons: the same folder however it was written.
pub fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let s = Session { tabs: vec!["/a/x".into(), "/b/y z".into()], selected: Some("/b/y z".into()) };
        assert_eq!(s.serialize(), "/a/x\n* /b/y z\n");
        assert_eq!(Session::parse(&s.serialize()), s);
    }

    #[test]
    fn skips_blank_and_repeated_lines() {
        let s = Session::parse("/a\n\n/a\n* /b\n");
        assert_eq!(s.tabs, [PathBuf::from("/a"), PathBuf::from("/b")]);
        assert_eq!(s.selected, Some("/b".into()));
    }

    #[test]
    fn missing_folders_are_dropped() {
        let dir = std::env::temp_dir();
        let s = Session { tabs: vec!["/no/such/folder".into(), dir.clone()], selected: Some("/no/such/folder".into()) }.existing();
        assert_eq!(s.tabs, [dir.clone()]);
        assert_eq!(s.selected, Some(dir));
    }
}
