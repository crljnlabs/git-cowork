//! OpenSession.swift: the repositories open in tabs, in tab order, so the
//! next launch opens them again (Settings › Reopen repositories at launch).
//! Kept in $XDG_STATE_HOME/git-cowork/session, one tab per line (a path,
//! then a tab and "@workspace-id" for a workspace tab); the
//! selected tab's line starts with "* ".

use std::path::{Path, PathBuf};

/// TabTarget: what a tab shows. A repository folder, a workspace, or a
/// workspace's repository (the same folder may be open in both kinds of tab).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabTarget {
    pub path: Option<PathBuf>,
    pub workspace: Option<String>,
}

impl TabTarget {
    pub fn path(p: impl Into<PathBuf>) -> Self {
        TabTarget { path: Some(p.into()), workspace: None }
    }

    pub fn is_empty(&self) -> bool {
        self.path.is_none() && self.workspace.is_none()
    }

    /// "path", "path\t@workspace" or "\t@workspace".
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let (path, workspace) = match line.split_once("\t@") {
            Some((p, w)) => (p, Some(w.trim().to_string()).filter(|w| !w.is_empty())),
            None => (line, None),
        };
        let path = Some(path).filter(|p| !p.trim().is_empty()).map(PathBuf::from);
        let t = TabTarget { path, workspace };
        (!t.is_empty()).then_some(t)
    }

    pub(crate) fn line(&self) -> String {
        let mut out = self.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        if let Some(w) = &self.workspace {
            out.push_str(&format!("\t@{w}"));
        }
        out
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Session {
    pub tabs: Vec<TabTarget>,
    pub selected: Option<TabTarget>,
}

impl Session {
    pub fn parse(text: &str) -> Self {
        let mut s = Session::default();
        for line in text.lines() {
            let (selected, rest) = match line.strip_prefix("* ") {
                Some(p) => (true, p),
                None => (false, line),
            };
            let Some(tab) = TabTarget::parse(rest) else { continue };
            if s.tabs.contains(&tab) {
                continue;
            }
            if selected {
                s.selected = Some(tab.clone());
            }
            s.tabs.push(tab);
        }
        s
    }

    pub fn serialize(&self) -> String {
        self.tabs
            .iter()
            .map(|t| {
                let mark = if self.selected.as_ref() == Some(t) { "* " } else { "" };
                format!("{mark}{}\n", t.line())
            })
            .collect()
    }

    /// Only tabs whose folder is still there (a workspace tab without one
    /// stays); the selected one falls back to the first.
    pub fn existing(mut self) -> Self {
        self.tabs.retain(|t| t.path.as_ref().map_or(t.workspace.is_some(), |p| p.is_dir()));
        if !self.selected.as_ref().is_some_and(|s| self.tabs.contains(s)) {
            self.selected = self.tabs.first().cloned();
        }
        self
    }
}

/// Each folder once, where it came first; with its workspace, if one of its
/// tabs had one (this app's own: sessions saved before could have two).
pub fn one_per_folder(tabs: &[TabTarget]) -> Vec<TabTarget> {
    let mut out: Vec<TabTarget> = vec![];
    for t in tabs {
        match out.iter_mut().find(|o| o.path.is_some() && o.path == t.path) {
            Some(o) => o.workspace = o.workspace.take().or_else(|| t.workspace.clone()),
            None => out.push(t.clone()),
        }
    }
    out
}

pub fn path() -> Option<PathBuf> {
    Some(crate::dirs::state()?.join("session"))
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

/// SessionRestore.plan: what to open at launch. The saved tabs in tab order,
/// then folders from the command line, leaving out those already open or
/// gone; a folder named on the command line comes to the front.
pub fn plan<T: Clone + PartialEq>(saved: &[T], selected: Option<&T>, command_line: &[T], already_open: &[T], exists: impl Fn(&T) -> bool) -> (Vec<T>, Option<T>) {
    let mut seen: Vec<T> = already_open.to_vec();
    let mut open = Vec::new();
    for tab in saved.iter().chain(command_line) {
        if !seen.contains(tab) && exists(tab) {
            seen.push(tab.clone());
            open.push(tab.clone());
        }
    }
    let front = command_line.iter().rev().find(|t| seen.contains(t)).cloned().or_else(|| selected.filter(|s| seen.contains(s)).cloned());
    (open, front)
}

/// For tests and comparisons: the same folder however it was written.
pub fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    // SessionRestoreTests.swift
    fn all(_: &&str) -> bool {
        true
    }

    #[test]
    fn reopens_in_tab_order() {
        assert_eq!(plan(&["/a", "/b", "/c"], Some(&"/b"), &[], &[], all), (vec!["/a", "/b", "/c"], Some("/b")));
    }

    #[test]
    fn skips_restored_and_missing() {
        assert_eq!(plan(&["/a", "/b", "/gone"], Some(&"/gone"), &[], &["/a"], |t| *t != "/gone"), (vec!["/b"], None));
    }

    #[test]
    fn command_line_comes_last_and_in_front() {
        assert_eq!(plan(&["/a", "/b"], Some(&"/a"), &["/b", "/x"], &[], all), (vec!["/a", "/b", "/x"], Some("/x")));
    }

    #[test]
    fn nothing_saved() {
        assert_eq!(plan::<&str>(&[], None, &[], &[], all), (vec![], None));
    }

    /// TabTargetTests.restoresWorkspaceTabsBesideTheSameRepository
    #[test]
    fn restores_workspace_tabs_beside_the_same_repository() {
        let plain = TabTarget::path("/a");
        let in_ws = TabTarget { path: Some("/a".into()), workspace: Some("W".into()) };
        let (open, front) = plan(&[plain.clone(), in_ws.clone(), plain.clone()], Some(&in_ws), &[], &[], |_| true);
        assert_eq!(open, vec![plain, in_ws.clone()]);
        assert_eq!(front, Some(in_ws));
    }

    #[test]
    fn a_folder_gets_one_tab() {
        let ws = |p: &str| TabTarget { path: Some(p.into()), workspace: Some("W".into()) };
        let tree = TabTarget { path: None, workspace: Some("W".into()) };
        assert_eq!(one_per_folder(&[TabTarget::path("/a"), TabTarget::path("/b"), ws("/a"), tree.clone()]), [ws("/a"), TabTarget::path("/b"), tree]);
    }

    #[test]
    fn round_trip() {
        let ws = TabTarget { path: Some("/b/y z".into()), workspace: Some("W1".into()) };
        let empty_ws = TabTarget { path: None, workspace: Some("W2".into()) };
        let s = Session { tabs: vec![TabTarget::path("/a/x"), ws.clone(), empty_ws], selected: Some(ws) };
        assert_eq!(s.serialize(), "/a/x\n* /b/y z\t@W1\n\t@W2\n");
        assert_eq!(Session::parse(&s.serialize()), s);
    }

    #[test]
    fn skips_blank_and_repeated_lines() {
        let s = Session::parse("/a\n\n/a\n* /b\n");
        assert_eq!(s.tabs, [TabTarget::path("/a"), TabTarget::path("/b")]);
        assert_eq!(s.selected, Some(TabTarget::path("/b")));
    }

    #[test]
    fn missing_folders_are_dropped() {
        let dir = std::env::temp_dir();
        let gone = TabTarget::path("/no/such/folder");
        let s = Session { tabs: vec![gone.clone(), TabTarget::path(&dir)], selected: Some(gone) }.existing();
        assert_eq!(s.tabs, [TabTarget::path(&dir)]);
        assert_eq!(s.selected, Some(TabTarget::path(dir)));
    }
}
