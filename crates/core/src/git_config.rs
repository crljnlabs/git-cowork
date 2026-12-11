//! Settings › Git: the user's own git config, the one `git config --global`
//! reads and writes (this app's own page, asked for by the user; the Mac
//! app has none). git itself reads and writes it, so where the file is
//! (~/.gitconfig, ~/.config/git/config, $GIT_CONFIG_GLOBAL), its includes
//! and its quoting stay git's business.
//!
//! Not `run::command`: that adds git-cowork's own `-c` options, which a
//! listing would report as the user's.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Which config: the user's global one, or a file (tests).
#[derive(Clone, Copy)]
pub enum Scope<'a> {
    Global,
    File(&'a Path),
}

/// The settings the page shows as fields and switches, in its order.
pub const NAME: &str = "user.name";
pub const EMAIL: &str = "user.email";
pub const DEFAULT_BRANCH: &str = "init.defaultBranch";
pub const PULL_REBASE: &str = "pull.rebase";
pub const PUSH_AUTO_SETUP_REMOTE: &str = "push.autoSetupRemote";
pub const FETCH_PRUNE: &str = "fetch.prune";
pub const COMMIT_SIGN: &str = "commit.gpgsign";

/// One `key=value` line; `value` is None for a bare `key` (true to git).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub key: String,
    pub value: Option<String>,
}

/// The settings in the file, in file order (a key may repeat).
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub entries: Vec<Entry>,
}

impl Config {
    /// The value git uses: the last one. Keys compare without case in the
    /// section and the name (git's rule; subsections keep their case).
    pub fn get(&self, key: &str) -> Option<&Entry> {
        self.entries.iter().rev().find(|e| same_key(&e.key, key))
    }

    /// The text of `key`, "" when unset or bare.
    pub fn text(&self, key: &str) -> &str {
        self.get(key).and_then(|e| e.value.as_deref()).unwrap_or("")
    }

    /// `key` as a switch: git's true (bare, true/yes/on, a number not 0)
    /// or anything else that isn't false, like pull.rebase=merges.
    pub fn on(&self, key: &str) -> bool {
        match self.get(key) {
            None => false,
            Some(Entry { value: None, .. }) => true,
            Some(Entry { value: Some(v), .. }) => !is_false(v),
        }
    }
}

fn is_false(v: &str) -> bool {
    let v = v.trim().to_ascii_lowercase();
    matches!(v.as_str(), "false" | "no" | "off" | "") || v.parse::<i64>().is_ok_and(|n| n == 0)
}

/// git's key equality: section and name without case, a subsection
/// (between the first and the last dot) as written.
fn same_key(a: &str, b: &str) -> bool {
    let split = |k: &str| -> (String, String, String) {
        match (k.find('.'), k.rfind('.')) {
            (Some(i), Some(j)) if i < j => (k[..i].to_ascii_lowercase(), k[i + 1..j].to_string(), k[j + 1..].to_ascii_lowercase()),
            (Some(i), _) => (k[..i].to_ascii_lowercase(), String::new(), k[i + 1..].to_ascii_lowercase()),
            _ => (k.to_ascii_lowercase(), String::new(), String::new()),
        }
    };
    split(a) == split(b)
}

/// `git config --list --null`: entries end in NUL, a key is followed by
/// a newline and its value, or by nothing when it has none.
pub fn parse(out: &str) -> Config {
    let entries = out
        .split('\0')
        .filter(|e| !e.is_empty())
        .map(|e| match e.split_once('\n') {
            Some((k, v)) => Entry { key: k.to_string(), value: Some(v.to_string()) },
            None => Entry { key: e.to_string(), value: None },
        })
        .collect();
    Config { entries }
}

fn git(scope: Scope, args: &[&str]) -> Command {
    let mut c = crate::run::program("git");
    c.arg("config");
    match scope {
        Scope::Global => c.arg("--global"),
        Scope::File(f) => c.arg("--file").arg(f),
    };
    c.args(args).env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C.UTF-8").stdin(Stdio::null());
    // Nowhere near a repository: a relative include must not resolve
    // against whatever folder the app was started in.
    if let Some(home) = crate::dirs::home() {
        c.current_dir(home);
    }
    c
}

/// The file `--global` writes to, as git picks it: $GIT_CONFIG_GLOBAL,
/// else ~/.gitconfig, unless only the XDG one (~/.config/git/config)
/// exists.
pub fn global_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("GIT_CONFIG_GLOBAL").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let home = crate::dirs::home()?;
    let dot = home.join(".gitconfig");
    let xdg = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".config")).join("git").join("config");
    Some(if !dot.exists() && xdg.exists() { xdg } else { dot })
}

/// Every file `--global` reads (git reads the XDG one and ~/.gitconfig).
fn global_files() -> Vec<PathBuf> {
    if let Some(p) = std::env::var_os("GIT_CONFIG_GLOBAL").filter(|v| !v.is_empty()) {
        return vec![PathBuf::from(p)];
    }
    let Some(home) = crate::dirs::home() else { return Vec::new() };
    let xdg = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".config")).join("git").join("config");
    vec![xdg, home.join(".gitconfig")]
}

/// Reads the config. No file yet is an empty config, not an error.
pub fn read(scope: Scope) -> Result<Config, String> {
    let exists = match scope {
        Scope::Global => global_files().iter().any(|f| f.exists()),
        Scope::File(f) => f.exists(),
    };
    if !exists {
        return Ok(Config::default());
    }
    let out = git(scope, &["--list", "--null"]).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(parse(&String::from_utf8_lossy(&out.stdout)))
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Sets `key` (every earlier value of it goes); "" removes it. Removing a
/// key that isn't there is fine.
pub fn write(scope: Scope, key: &str, value: &str) -> Result<(), String> {
    let out = if value.is_empty() { git(scope, &["--unset-all", key]) } else { git(scope, &["--replace-all", key, value]) }.output().map_err(|e| e.to_string())?;
    // 5: "you try to unset an option which does not exist".
    if out.status.success() || (value.is_empty() && out.status.code() == Some(5)) {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if msg.is_empty() { format!("git config {key}: exit code {:?}", out.status.code()) } else { msg })
    }
}

/// A switch: "true" or "false" (written out, so a true from the system
/// config can be turned off here).
pub fn write_on(scope: Scope, key: &str, on: bool) -> Result<(), String> {
    write(scope, key, if on { "true" } else { "false" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::credentials::tests::TempDir;

    #[test]
    fn listing_keeps_bare_keys_and_newlines_out_of_values() {
        let c = parse("user.name\nSam Doe\0core.bare\0alias.lg\nlog --graph\n--oneline\0");
        assert_eq!(c.text(NAME), "Sam Doe");
        assert_eq!(c.get("core.bare"), Some(&Entry { key: "core.bare".into(), value: None }));
        assert!(c.on("core.bare"));
        assert_eq!(c.text("alias.lg"), "log --graph\n--oneline");
    }

    #[test]
    fn the_last_value_wins_and_keys_ignore_case_outside_subsections() {
        let c = parse("pull.rebase\ntrue\0Pull.Rebase\nfalse\0url.Git@Host.insteadOf\nx\0");
        assert!(!c.on(PULL_REBASE));
        assert_eq!(c.text("url.Git@Host.insteadof"), "x");
        assert_eq!(c.get("url.git@host.insteadOf"), None);
    }

    #[test]
    fn switches_read_like_git() {
        for (v, on) in [("true", true), ("yes", true), ("On", true), ("1", true), ("merges", true), ("false", false), ("no", false), ("off", false), ("0", false), ("", false)] {
            assert_eq!(parse(&format!("fetch.prune\n{v}\0")).on(FETCH_PRUNE), on, "{v:?}");
        }
        assert!(!Config::default().on(FETCH_PRUNE));
    }

    #[test]
    fn writes_go_through_git_and_read_back() {
        let t = TempDir::new("gitconfig");
        let file = t.path.join("config");
        let scope = Scope::File(&file);
        // No file yet: nothing set, and removing is fine.
        assert!(read(scope).unwrap().entries.is_empty());
        write(scope, NAME, "").unwrap();

        write(scope, NAME, "Sam \"S\" Doe").unwrap();
        write(scope, EMAIL, "sam@example.com").unwrap();
        write_on(scope, PUSH_AUTO_SETUP_REMOTE, true).unwrap();
        let c = read(scope).unwrap();
        assert_eq!(c.text(NAME), "Sam \"S\" Doe");
        assert_eq!(c.text(EMAIL), "sam@example.com");
        assert!(c.on(PUSH_AUTO_SETUP_REMOTE));

        // A key set twice by hand is replaced as a whole.
        std::fs::write(&file, std::fs::read_to_string(&file).unwrap() + "[user]\n\temail = other@example.com\n").unwrap();
        write(scope, EMAIL, "new@example.com").unwrap();
        let c = read(scope).unwrap();
        assert_eq!(c.entries.iter().filter(|e| e.key == EMAIL).count(), 1);
        assert_eq!(c.text(EMAIL), "new@example.com");

        write_on(scope, PUSH_AUTO_SETUP_REMOTE, false).unwrap();
        write(scope, NAME, "").unwrap();
        let c = read(scope).unwrap();
        assert!(!c.on(PUSH_AUTO_SETUP_REMOTE));
        assert_eq!(c.get(NAME), None);
    }

    #[test]
    fn a_bad_key_is_an_error() {
        let t = TempDir::new("gitconfig");
        let file = t.path.join("config");
        assert!(write(Scope::File(&file), "no-section", "x").is_err());
    }
}
