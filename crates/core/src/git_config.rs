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
pub const TAG_SIGN: &str = "tag.gpgsign";
pub const SIGNING_KEY: &str = "user.signingkey";
pub const SIGNING_FORMAT: &str = "gpg.format";
/// No commit without an email set here, instead of one made up from the
/// computer's name.
pub const USE_CONFIG_ONLY: &str = "user.useConfigOnly";
/// How a conflict was solved is remembered, and the result staged when the
/// same one comes up again.
pub const REUSE_SOLVED: &str = "rerere.enabled";
pub const REUSE_STAGES: &str = "rerere.autoUpdate";
/// What git writes into a file with a conflict.
pub const CONFLICT_STYLE: &str = "merge.conflictStyle";
pub const LINE_ENDINGS: &str = "core.autocrlf";
pub const EDITOR: &str = "core.editor";
pub const DIFF_TOOL: &str = "diff.tool";
pub const MERGE_TOOL: &str = "merge.tool";
pub const IGNORE_FILE: &str = "core.excludesFile";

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
pub fn same_key(a: &str, b: &str) -> bool {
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

/// Adds `key` at the end of the file, next to values it has already.
pub fn add(scope: Scope, key: &str, value: &str) -> Result<(), String> {
    done(git(scope, &["--add", key, value]), &[])
}

/// Removes `key` where it has exactly this value.
pub fn remove(scope: Scope, key: &str, value: &str) -> Result<(), String> {
    // A pattern, not --fixed-value: that needs git 2.30.
    let mut pattern = String::from("^");
    for c in value.chars() {
        if r"\.[{()*+?^$|".contains(c) {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    done(git(scope, &["--unset-all", key, &(pattern + "$")]), &[5])
}

fn done(mut c: Command, fine: &[i32]) -> Result<(), String> {
    let out = c.output().map_err(|e| e.to_string())?;
    if out.status.success() || out.status.code().is_some_and(|c| fine.contains(&c)) { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

/// What a signing key is, for gpg.format: an SSH key (itself, or the path
/// of its file) or one of GPG's.
pub fn signing_format(key: &str) -> &'static str {
    let ssh = ["ssh-", "key::", "ecdsa-", "sk-"].iter().any(|p| key.starts_with(p)) || key.ends_with(".pub") || key.contains(".ssh/") || key.contains(".ssh\\");
    if ssh { "ssh" } else { "openpgp" }
}

/// Whether a conflict also shows the text before both sides changed it.
pub fn shows_before(config: &Config) -> bool {
    matches!(config.text(CONFLICT_STYLE), "diff3" | "zdiff3")
}

/// The style for that: zdiff3 keeps lines both sides changed alike out of
/// the conflict. git before 2.35 stops at a style it doesn't know, so there
/// it is diff3. Starts git.
pub fn style_with_before() -> &'static str {
    let out = crate::run::program("git").arg("--version").stdin(Stdio::null()).output();
    if out.is_ok_and(|o| version(&String::from_utf8_lossy(&o.stdout)) >= (2, 35)) { "zdiff3" } else { "diff3" }
}

/// "git version 2.54.0 (Apple Git-157)": 2 and 54.
fn version(out: &str) -> (u32, u32) {
    let mut numbers = out.split_whitespace().nth(2).unwrap_or("").split('.').map(|n| n.parse().unwrap_or(0));
    (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0))
}

/// "The same line endings for everyone", as git has it on this system: text
/// is stored with LF. Windows gets its own line ends in the files, and back
/// to LF in a commit; elsewhere only a stray CRLF is turned into LF.
pub const SAME_LINE_ENDINGS: &str = if cfg!(windows) { "true" } else { "input" };

/// Whether that is on. Git for Windows sets it for the whole computer.
/// Asks git when the user's config doesn't say: not for the UI's thread.
pub fn same_line_endings(config: &Config) -> bool {
    if config.get(LINE_ENDINGS).is_some() {
        return config.on(LINE_ENDINGS);
    }
    let mut c = crate::run::program("git");
    c.args(["config", "--system", "--get", LINE_ENDINGS]).stdin(Stdio::null());
    c.output().is_ok_and(|o| o.status.success() && !is_false(&String::from_utf8_lossy(&o.stdout)))
}

/// The ignore file for every repository: the one set, else git's default.
pub fn ignore_file(config: &Config) -> Option<PathBuf> {
    let set = config.text(IGNORE_FILE);
    if !set.is_empty() {
        return Some(crate::dirs::untilde(set));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| crate::dirs::home().map(|h| h.join(".config")))?;
    Some(base.join("git").join("ignore"))
}

/// The tools `git difftool` or `git mergetool` (`which`) can start here.
/// git asks each of them, which takes seconds: not for the UI's thread.
pub fn tools(which: &str) -> Vec<String> {
    let mut c = crate::run::program("git");
    c.args([which, "--tool-help"]).env("LC_ALL", "C.UTF-8").stdin(Stdio::null());
    if let Some(home) = crate::dirs::home() {
        c.current_dir(home);
    }
    c.output().map(|o| parse_tools(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

fn parse_tools(help: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    // First those that can run, then a second list of those that can't.
    for line in help.lines().take_while(|l| !l.contains("not currently available")) {
        let Some(name) = line.strip_prefix("\t\t").and_then(|l| l.split_whitespace().next()) else { continue };
        let name = name.strip_suffix(".cmd").unwrap_or(name).to_string();
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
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
    fn only_tools_that_can_run_are_offered() {
        let help = "'git mergetool --tool=<tool>' may be set to one of the following:\n\t\tmeld             Use Meld\n\t\tvimdiff          Use Vim\n\n\tuser-defined:\n\t\tmine.cmd echo hi\n\nThe following tools are valid, but not currently available:\n\t\taraxis           Use Araxis Merge\n";
        assert_eq!(parse_tools(help), ["meld", "vimdiff", "mine"]);
    }

    #[test]
    fn signing_keys_say_what_they_are() {
        for (key, format) in [("ssh-ed25519 AAAA", "ssh"), ("~/.ssh/id_ed25519.pub", "ssh"), ("~/.ssh/work", "ssh"), (r"C:\Users\Sam\.ssh\id", "ssh"), ("key::sk-ssh AAAA", "ssh"), ("0A1B2C3D4E5F", "openpgp"), ("", "openpgp")] {
            assert_eq!(signing_format(key), format, "{key}");
        }
    }

    /// A throwaway repository with these settings of its own.
    fn repo(name: &str, config: &[(&str, &str)]) -> (TempDir, impl Fn(&[&str]) -> String) {
        let t = TempDir::new(name);
        let dir = t.path.clone();
        let git = move |args: &[&str]| {
            let o = crate::run::program("git").arg("-C").arg(&dir).args(args).env("GIT_EDITOR", "true").output().unwrap();
            String::from_utf8_lossy(&o.stdout).into_owned()
        };
        git(&["init", "-q"]);
        git(&["symbolic-ref", "HEAD", "refs/heads/main"]);
        for (k, v) in [("user.name", "T"), ("user.email", "t@example.com"), ("commit.gpgsign", "false"), ("core.hooksPath", "/dev/null"), ("core.autocrlf", "false")].iter().chain(config) {
            git(&["config", k, v]);
        }
        (t, git)
    }

    #[test]
    fn windows_line_ends_are_stored_like_everyones() {
        let (t, git) = repo("lineends", &[]);
        let file = |name: &str, text: &str| std::fs::write(t.path.join(name), text).unwrap();
        file("old.txt", "one\r\ntwo\r\n");
        git(&["add", "."]);
        git(&["commit", "-qm", "before"]);
        git(&["config", LINE_ENDINGS, SAME_LINE_ENDINGS]);

        file("new.txt", "one\r\ntwo\r\n");
        file("picture.bin", "\0\r\n\0");
        git(&["add", "."]);
        assert_eq!(git(&["cat-file", "blob", ":new.txt"]), "one\ntwo\n");
        assert_eq!(git(&["cat-file", "blob", ":picture.bin"]), "\0\r\n\0");
        // One stored with them before doesn't turn up as changed.
        file("old.txt", "one\r\ntwo\r\nthree\r\n");
        git(&["add", "."]);
        assert_eq!(git(&["diff", "--cached", "--numstat", "old.txt"]).split_whitespace().take(2).collect::<Vec<_>>(), ["1", "0"]);
    }

    #[test]
    fn the_style_fits_the_git_there_is() {
        assert_eq!(version("git version 2.54.0 (Apple Git-157)\n"), (2, 54));
        assert_eq!(version("git version 2.34.1.windows.1\n"), (2, 34));
        assert_eq!(version(""), (0, 0));
        // The one here takes what it gets.
        let (t, git) = repo("style", &[]);
        git(&["config", CONFLICT_STYLE, style_with_before()]);
        let commit = |text: &str| {
            std::fs::write(t.path.join("a.txt"), text).unwrap();
            git(&["add", "."]);
            git(&["commit", "-qm", text.trim()]);
        };
        commit("start\n");
        git(&["checkout", "-qb", "feature"]);
        commit("theirs\n");
        git(&["checkout", "-q", "main"]);
        commit("mine\n");
        git(&["merge", "feature"]);
        let now = std::fs::read_to_string(t.path.join("a.txt")).unwrap();
        assert!(now.contains("\nmine\n|||||||") && now.contains("\nstart\n=======\ntheirs\n"), "{now}");
    }

    #[test]
    fn a_conflict_solved_once_is_solved_again() {
        let (t, git) = repo("rerere", &[(REUSE_SOLVED, "true"), (REUSE_STAGES, "true")]);
        let file = t.path.join("a.txt");
        let commit = |text: &str| {
            std::fs::write(&file, text).unwrap();
            git(&["add", "."]);
            git(&["commit", "-qm", text.trim()]);
        };
        commit("start\n");
        git(&["checkout", "-qb", "feature"]);
        commit("theirs\n");
        git(&["checkout", "-q", "main"]);
        commit("mine\n");

        git(&["merge", "feature"]);
        assert!(!git(&["ls-files", "-u"]).is_empty());
        commit("both\n");

        // The same merge again: it stops, with nothing left to solve.
        git(&["reset", "-q", "--hard", "HEAD~1"]);
        git(&["merge", "feature"]);
        assert!(git(&["ls-files", "-u"]).is_empty());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "both\n");
        assert!(t.path.join(".git/MERGE_HEAD").exists());
        git(&["merge", "--abort"]);

        // And in a rebase.
        git(&["checkout", "-q", "feature"]);
        git(&["rebase", "main"]);
        assert!(git(&["ls-files", "-u"]).is_empty());
        assert!(t.path.join(".git/rebase-merge").exists());
        git(&["rebase", "--continue"]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "both\n");
        assert_eq!(git(&["rev-list", "--count", "main..feature"]).trim(), "1");
    }

    #[test]
    fn a_value_is_removed_by_itself() {
        let t = TempDir::new("gitconfig");
        let file = t.path.join("config");
        let scope = Scope::File(&file);
        for v in ["~/a (1)/b.c", "~/a (1)/bxc"] {
            add(scope, "include.path", v).unwrap();
        }
        remove(scope, "include.path", "~/a (1)/b.c").unwrap();
        remove(scope, "include.path", "not there").unwrap();
        assert_eq!(read(scope).unwrap().entries.iter().filter_map(|e| e.value.as_deref()).collect::<Vec<_>>(), ["~/a (1)/bxc"]);
    }

    #[test]
    fn a_bad_key_is_an_error() {
        let t = TempDir::new("gitconfig");
        let file = t.path.join("config");
        assert!(write(Scope::File(&file), "no-section", "x").is_err());
    }
}
