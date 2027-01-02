//! Prefs.swift: the user's settings, in `$XDG_CONFIG_HOME/git-cowork/settings`
//! as "key = value" lines. Read once at start; every window reads the
//! current values through `current()`.

use std::path::PathBuf;
use std::sync::RwLock;

use crate::file_tree::{FileSortMode, FileViewMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Appearance {
    /// Follow the desktop.
    #[default]
    System,
    Light,
    Dark,
}

/// AppLanguage: the UI language, used from the next launch on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    /// The system's (LANG and friends).
    #[default]
    System,
    En,
    De,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub appearance: Appearance,
    /// Editor and terminal commands; empty: the first one installed.
    pub editor: String,
    pub terminal: String,
    /// "host = github | gitlab | gitea | forgejo" lines (RemoteLinks.parseOverrides).
    pub host_overrides: String,
    /// Fetch/push refs/cowork/main about once a minute while the app is in front.
    pub cowork_auto_sync: bool,
    /// `git fetch --all --prune` every 5 minutes while the app is in front.
    pub auto_fetch: bool,
    /// Ask GitHub for a newer release every half hour (Prefs.checkForUpdates).
    pub check_updates: bool,
    /// Changed files as paths or a tree, and their order (FileViewControls;
    /// shared by every file list, like the Mac's inspector.fileView/fileSort).
    pub file_view: FileViewMode,
    pub file_sort: FileSortMode,
    /// Open the last session's tabs when started without a folder (Prefs.reopenRepos).
    pub reopen_repos: bool,
    /// The workspace tree beside a workspace tab's repository, and its width
    /// (Prefs.workspaceVisible / workspaceWidth; shared by every tab). Hidden
    /// until asked for: every repository has its own tab here. Saved as
    /// `workspace_list`, so an old `workspace_visible = true` that nobody
    /// picked doesn't count.
    pub workspace_visible: bool,
    pub workspace_width: f32,
    /// The sidebar, the panel on the right and the command log, shown or
    /// hidden in every tab (the Mac app forgets the sidebar's per tab).
    pub sidebar_visible: bool,
    pub inspector_visible: bool,
    pub log_visible: bool,
    /// The command log also lists what the app runs by itself.
    pub log_all: bool,
    /// How deep Scan Folder and Add Repository look (Prefs.scanDepth).
    pub scan_depth: usize,
    /// The checked-out branch as a badge on each row of the workspace tree
    /// (Prefs.workspaceShowBranch, git-cowork PR #45).
    pub workspace_show_branch: bool,
    /// Prefs.language.
    pub language: Language,
    /// The widths the dividers were dragged to (Prefs.sidebarWidth /
    /// inspectorWidth; shared by every tab).
    pub sidebar_width: f32,
    pub inspector_width: f32,
    /// The history's Branch / tag column, dragged in its header (this app's
    /// own: the Mac doesn't save it).
    pub branch_column: f32,
    /// The height the command log's top line was dragged to
    /// (Prefs.commandLogHeight; shared by every tab).
    pub command_log_height: f32,
    /// History columns the user hid from the header menu: "author", "date",
    /// "sha" (Prefs.historyHiddenColumns; Author and SHA when never set).
    pub history_hidden_columns: Vec<String>,
    /// The folder the last clone went into; empty: none yet. Linux: the
    /// clone sheet offers it again (git-cowork starts at ~/Documents/GitHub
    /// or home every time).
    pub clone_parent: String,
    /// Keyboard shortcuts the user changed (shortcuts::Overrides); lines
    /// like "shortcut.ctrl-j = cmd-l". Used from the next launch on.
    pub shortcuts: crate::shortcuts::Overrides,
    /// Minutes between automatic fetches (auto_fetch::MINUTES).
    pub fetch_minutes: u64,
    /// Which SSH agent git-cowork's git uses: "" (the system's),
    /// "1password", or a socket's path.
    pub ssh_agent: String,
    /// Project groups closed in the overview: workspace ids, "" for the
    /// repositories in none.
    pub closed_projects: Vec<String>,
    /// macOS: git-cowork's icon in the menu bar.
    pub menu_bar: bool,
    /// Sidebar sections and groups that are closed (git::SIDEBAR_SECTIONS).
    pub sidebar_collapsed: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { appearance: Appearance::System, editor: String::new(), terminal: String::new(), host_overrides: String::new(), cowork_auto_sync: true, auto_fetch: true, check_updates: true, file_view: FileViewMode::Path, file_sort: FileSortMode::Path, reopen_repos: true, workspace_visible: false, workspace_width: 260., sidebar_visible: true, inspector_visible: true, log_visible: false, log_all: false, scan_depth: 1, workspace_show_branch: true, language: Language::System, sidebar_width: 300., inspector_width: 440., branch_column: 180., command_log_height: crate::command_log_height::IDEAL, history_hidden_columns: vec!["author".into(), "sha".into()], clone_parent: String::new(), shortcuts: Default::default(), fetch_minutes: 5, ssh_agent: String::new(), closed_projects: vec![], menu_bar: true, sidebar_collapsed: ["stashes", "tags", "team"].map(String::from).into() }
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n")
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some(o) => out.push(o),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

impl Settings {
    /// Unknown keys and bad values are skipped: their defaults stay.
    pub fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), unescape(v.trim()));
            let flag = |v: &str| match v {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            };
            match k {
                "appearance" => {
                    s.appearance = match v.as_str() {
                        "light" => Appearance::Light,
                        "dark" => Appearance::Dark,
                        _ => Appearance::System,
                    }
                }
                "editor" => s.editor = v,
                "clone_parent" => s.clone_parent = v,
                "terminal" => s.terminal = v,
                "host_overrides" => s.host_overrides = v,
                "cowork_auto_sync" => s.cowork_auto_sync = flag(&v).unwrap_or(true),
                "auto_fetch" => s.auto_fetch = flag(&v).unwrap_or(true),
                "check_updates" => s.check_updates = flag(&v).unwrap_or(true),
                "reopen_repos" => s.reopen_repos = flag(&v).unwrap_or(true),
                "workspace_list" => s.workspace_visible = flag(&v).unwrap_or(false),
                "sidebar_visible" => s.sidebar_visible = flag(&v).unwrap_or(true),
                "inspector_visible" => s.inspector_visible = flag(&v).unwrap_or(true),
                "log_visible" => s.log_visible = flag(&v).unwrap_or(false),
                "log_all" => s.log_all = flag(&v).unwrap_or(false),
                "workspace_width" => s.workspace_width = v.parse().unwrap_or(260.),
                "sidebar_width" => s.sidebar_width = v.parse().unwrap_or(300.),
                "inspector_width" => s.inspector_width = v.parse().unwrap_or(440.),
                "branch_column" => s.branch_column = v.parse().unwrap_or(180.),
                "sidebar_collapsed" => s.sidebar_collapsed = v.split(',').map(str::trim).filter(|k| !k.is_empty()).map(str::to_string).collect(),
                "command_log_height" => s.command_log_height = v.parse().unwrap_or(crate::command_log_height::IDEAL),
                "history_hidden_columns" => {
                    s.history_hidden_columns = v.split(',').map(str::trim).filter(|c| ["author", "date", "sha"].contains(c)).map(str::to_string).collect()
                }
                "language" => {
                    s.language = match v.as_str() {
                        "en" => Language::En,
                        "de" => Language::De,
                        _ => Language::System,
                    }
                }
                "workspace_show_branch" => s.workspace_show_branch = flag(&v).unwrap_or(true),
                "scan_depth" => s.scan_depth = v.parse::<usize>().map(|d| d.clamp(1, 5)).unwrap_or(1),
                "file_view" => s.file_view = if v == "tree" { FileViewMode::Tree } else { FileViewMode::Path },
                "file_sort" => {
                    s.file_sort = match v.as_str() {
                        "name" => FileSortMode::Name,
                        "status" => FileSortMode::Status,
                        _ => FileSortMode::Path,
                    }
                }
                "fetch_minutes" => {
                    if let Some(m) = v.parse().ok().filter(|m| crate::auto_fetch::MINUTES.contains(m)) {
                        s.fetch_minutes = m
                    }
                }
                "ssh_agent" => s.ssh_agent = v,
                "menu_bar" => s.menu_bar = flag(&v).unwrap_or(true),
                "closed_project" => s.closed_projects.push(v),
                _ => {
                    // An unreadable one would stop the app at launch.
                    if let Some(default) = k.strip_prefix("shortcut.")
                        && crate::shortcuts::valid(&v)
                    {
                        s.shortcuts.insert(default.to_string(), v);
                    }
                }
            }
        }
        s
    }

    pub fn serialize(&self) -> String {
        let a = match self.appearance {
            Appearance::System => "system",
            Appearance::Light => "light",
            Appearance::Dark => "dark",
        };
        let view = match self.file_view {
            FileViewMode::Path => "path",
            FileViewMode::Tree => "tree",
        };
        let lang = match self.language {
            Language::System => "system",
            Language::En => "en",
            Language::De => "de",
        };
        let sort = match self.file_sort {
            FileSortMode::Path => "path",
            FileSortMode::Name => "name",
            FileSortMode::Status => "status",
        };
        format!(
            "appearance = {a}\neditor = {}\nterminal = {}\nhost_overrides = {}\ncowork_auto_sync = {}\nauto_fetch = {}\ncheck_updates = {}\nfile_view = {view}\nfile_sort = {sort}\nreopen_repos = {}\nworkspace_list = {}\nworkspace_width = {}\nsidebar_visible = {}\ninspector_visible = {}\nlog_visible = {}\nscan_depth = {}\nworkspace_show_branch = {}\nlanguage = {lang}\nsidebar_width = {}\ninspector_width = {}\ncommand_log_height = {}\nhistory_hidden_columns = {}\nclone_parent = {}\n",
            escape(&self.editor),
            escape(&self.terminal),
            escape(&self.host_overrides),
            self.cowork_auto_sync,
            self.auto_fetch,
            self.check_updates,
            self.reopen_repos,
            self.workspace_visible,
            self.workspace_width,
            self.sidebar_visible,
            self.inspector_visible,
            self.log_visible,
            self.scan_depth,
            self.workspace_show_branch,
            self.sidebar_width,
            self.inspector_width,
            self.command_log_height,
            {
                let mut h = self.history_hidden_columns.clone();
                h.sort();
                h.join(",")
            },
            escape(&self.clone_parent)
        ) + &format!("fetch_minutes = {}\nssh_agent = {}\nmenu_bar = {}\nlog_all = {}\nbranch_column = {}\nsidebar_collapsed = {}\n", self.fetch_minutes, escape(&self.ssh_agent), self.menu_bar, self.log_all, self.branch_column, self.sidebar_collapsed.join(","))
            + &self.closed_projects.iter().map(|id| format!("closed_project = {id}\n")).collect::<String>()
            + &self.shortcuts.iter().map(|(d, own)| format!("shortcut.{d} = {own}\n")).collect::<String>()
    }
}

pub fn path() -> Option<PathBuf> {
    Some(crate::dirs::config()?.join("settings"))
}

static CURRENT: RwLock<Option<Settings>> = RwLock::new(None);

/// The settings in effect (read from disk the first time).
pub fn current() -> Settings {
    if let Some(s) = CURRENT.read().ok().and_then(|g| g.clone()) {
        return s;
    }
    let s = path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| Settings::parse(&t)).unwrap_or_default();
    if let Ok(mut g) = CURRENT.write() {
        *g = Some(s.clone());
    }
    s
}

/// Changes the settings in effect and saves them. The file is read again
/// first, so a change another git-cowork process saved meanwhile stays.
pub fn update(change: impl FnOnce(&mut Settings)) -> std::io::Result<()> {
    let mut s = path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| Settings::parse(&t)).unwrap_or_else(current);
    change(&mut s);
    if let Ok(mut g) = CURRENT.write() {
        *g = Some(s.clone());
    }
    let Some(p) = path() else { return Ok(()) };
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(p, s.serialize())
}

/// Changes the settings in effect without saving (while a divider moves);
/// `update` saves them later.
pub fn preview(change: impl FnOnce(&mut Settings)) {
    if let Ok(mut g) = CURRENT.write() {
        let mut s = g.clone().unwrap_or_else(|| {
            path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| Settings::parse(&t)).unwrap_or_default()
        });
        change(&mut s);
        *g = Some(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let s = Settings {
            appearance: Appearance::Dark,
            editor: "code".into(),
            terminal: "kitty".into(),
            host_overrides: "git.a.com = gitlab\nforge.b = forgejo\\x".into(),
            cowork_auto_sync: false,
            auto_fetch: true,
            check_updates: false,
            file_view: FileViewMode::Tree,
            file_sort: FileSortMode::Status,
            reopen_repos: false,
            workspace_visible: true,
            workspace_width: 312.5,
            sidebar_visible: false,
            inspector_visible: false,
            log_visible: true,
            log_all: true,
            scan_depth: 3,
            workspace_show_branch: false,
            language: Language::De,
            sidebar_width: 250.5,
            inspector_width: 600.,
            branch_column: 333.,
            sidebar_collapsed: vec!["local".into(), "group:more".into()],
            command_log_height: 320.5,
            history_hidden_columns: vec!["date".into()],
            clone_parent: "C:\\new\\repos".into(),
            fetch_minutes: 15,
            ssh_agent: "/run/user/1/my agent.sock".into(),
            closed_projects: vec![String::new(), "6F1C".into()],
            menu_bar: false,
            shortcuts: [("ctrl-,".to_string(), "f2".to_string()), ("ctrl-j".to_string(), "alt-cmd-l".to_string())].into(),
        };
        assert_eq!(Settings::parse(&s.serialize()), s);
        let open = Settings { sidebar_collapsed: vec![], ..Settings::default() };
        assert_eq!(Settings::parse(&open.serialize()), open);
        // All shown is kept, not mistaken for "never set".
        let all = Settings { history_hidden_columns: Vec::new(), ..Settings::default() };
        assert_eq!(Settings::parse(&all.serialize()).history_hidden_columns, Vec::<String>::new());
        assert_eq!(Settings::default().history_hidden_columns, ["author", "sha"]);
    }

    #[test]
    fn defaults_for_missing_or_bad_values() {
        let s = Settings::parse("shortcut.ctrl-j = cmd-shift\nauto_fetch = maybe\nunknown = 1\nappearance = light\n");
        assert_eq!(s, Settings { appearance: Appearance::Light, ..Settings::default() });
    }
}
