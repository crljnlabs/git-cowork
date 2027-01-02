//! Where git-cowork keeps its files. On Linux the XDG folders
//! (`$XDG_CONFIG_HOME`, else `~/.config`; `$XDG_STATE_HOME`, else
//! `~/.local/state`). On Windows the usual AppData folders: settings and
//! workspaces roam (`%APPDATA%`), the session and the inbox stay on this
//! machine (`%LOCALAPPDATA%`). On macOS both in
//! `~/Library/Application Support/git-cowork` (the Mac app keeps them in
//! UserDefaults); `$XDG_CONFIG_HOME` / `$XDG_STATE_HOME` still win there, so
//! scripts and tests can point them elsewhere.

use std::path::PathBuf;

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The home folder: `$HOME`, else (Windows) `%USERPROFILE%`.
pub fn home() -> Option<PathBuf> {
    var("HOME").or_else(|| if cfg!(windows) { var("USERPROFILE") } else { None })
}

/// The folder for settings, workspaces and recent repositories.
pub fn config() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("XDG_CONFIG_HOME").or_else(application_support)
    } else {
        var("XDG_CONFIG_HOME").or_else(|| home().map(|h| h.join(".config")))
    };
    base.map(|b| b.join("git-cowork"))
}

/// The folder for what this machine remembers: the open tabs, the inbox.
pub fn state() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("XDG_STATE_HOME").or_else(application_support)
    } else {
        var("XDG_STATE_HOME").or_else(|| home().map(|h| h.join(".local").join("state")))
    };
    base.map(|b| b.join("git-cowork"))
}

/// macOS: `~/Library/Application Support`.
fn application_support() -> Option<PathBuf> {
    home().map(|h| h.join("Library").join("Application Support"))
}

/// The path a git config means: `~/` is the home folder.
pub fn untilde(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), home()) {
        (Some(rest), Some(h)) => h.join(rest),
        _ => PathBuf::from(path),
    }
}

/// `path` with the home folder shown as `~`.
pub fn tilde(path: &str) -> String {
    match home() {
        Some(h) => {
            let h = h.to_string_lossy();
            match path.strip_prefix(h.as_ref()) {
                Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("~{rest}"),
                _ => path.to_string(),
            }
        }
        None => path.to_string(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tilde_only_at_a_folder_boundary() {
        let Some(h) = super::home() else { return };
        let h = h.to_string_lossy().into_owned();
        assert_eq!(super::tilde(&format!("{h}/code/x")), "~/code/x");
        assert_eq!(super::tilde(&h), "~");
        assert_eq!(super::tilde(&format!("{h}other/x")), format!("{h}other/x"));
        assert_eq!(super::tilde("/elsewhere"), "/elsewhere");
    }
}
