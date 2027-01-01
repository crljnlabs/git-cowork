//! CommandLog: every git command the app ran that changed something, with
//! its output, for the command log panel and the status bar; and, without
//! output, those it ran by itself (git status, git log…).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use crate::run::{self, GitError, Output};

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: u64,
    pub directory: PathBuf,
    pub args: Vec<String>,
    pub start: SystemTime,
    pub duration: Duration,
    pub succeeded: bool,
    /// stdout and stderr, trimmed.
    pub output: String,
    /// The app ran it by itself; a failure is often just a "no".
    pub background: bool,
}

impl Entry {
    /// "git fetch --all --prune", as it can be pasted into a shell.
    pub fn command_line(&self) -> String {
        let mut s = String::from("git");
        for a in &self.args {
            s.push(' ');
            s.push_str(&quoted(&without_login(a)));
        }
        s
    }

    /// The command and what git said, as in a terminal: for the clipboard.
    fn transcript(&self) -> String {
        let mut s = format!("$ {}", self.command_line());
        for line in self.output.lines() {
            s.push('\n');
            s.push_str(&without_login(line));
        }
        if !self.succeeded && self.output.is_empty() {
            s.push_str("\n(failed)");
        }
        s
    }
}

/// Several commands as one text to paste.
pub fn transcript(entries: &[Entry]) -> String {
    entries.iter().map(Entry::transcript).collect::<Vec<_>>().join("\n\n")
}

fn quoted(a: &str) -> String {
    if !a.is_empty() && a.chars().all(|c| c.is_alphanumeric() || "-_./:=@%+,".contains(c)) {
        a.to_string()
    } else if a.contains(['"', '$', '`', '\\', '!']) {
        format!("'{}'", a.replace('\'', r"'\''"))
    } else {
        format!("\"{a}\"")
    }
}

/// "https://name:token@host/x" → "https://***@host/x": the line gets copied
/// and shown to others.
fn without_login(a: &str) -> String {
    let Some(at) = ["https://", "http://"].iter().find_map(|s| a.find(s).map(|i| i + s.len())) else { return a.to_string() };
    let host = a[at..].split('/').next().unwrap_or_default();
    match host.rfind('@') {
        Some(end) => format!("{}***{}", &a[..at], &a[at + end..]),
        None => a.to_string(),
    }
}

struct Log {
    next: u64,
    entries: Vec<Entry>,
    /// Apart, so the many reads never push out what the user did.
    background: Vec<Entry>,
}

static LOG: Mutex<Log> = Mutex::new(Log { next: 0, entries: Vec::new(), background: Vec::new() });

/// The log keeps the newest entries only (of each kind).
const LIMIT: usize = 500;

pub fn entries() -> Vec<Entry> {
    LOG.lock().map(|l| l.entries.clone()).unwrap_or_default()
}

/// `entries` and what the app ran by itself, in the order they finished.
pub fn all_entries() -> Vec<Entry> {
    let mut all = LOG.lock().map(|l| [&l.entries[..], &l.background[..]].concat()).unwrap_or_default();
    all.sort_by_key(|e| e.id);
    all
}

/// Number of entries ever logged: changes whenever a command finishes.
pub fn version() -> u64 {
    LOG.lock().map(|l| l.next).unwrap_or(0)
}

pub fn clear() {
    if let Ok(mut l) = LOG.lock() {
        l.entries.clear();
        l.background.clear();
        l.next += 1;
    }
}

fn record(dir: &Path, args: &[&str], start: SystemTime, took: Duration, o: &Output) {
    let mut output = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if !o.stderr.is_empty() {
        if !output.is_empty() {
            output.push('\n');
        }
        output.push_str(&o.stderr);
    }
    push(dir, args, start, took, o.ok(), output, false);
}

/// A command the app ran by itself. Its output can be the whole history, so
/// only git's message is kept.
pub(crate) fn record_background(dir: &Path, args: &[&str], start: SystemTime, took: Duration, o: &Output) {
    push(dir, args, start, took, o.ok(), o.stderr.clone(), true);
}

fn push(dir: &Path, args: &[&str], start: SystemTime, duration: Duration, succeeded: bool, output: String, background: bool) {
    if let Ok(mut l) = LOG.lock() {
        l.next += 1;
        let id = l.next;
        let list = if background { &mut l.background } else { &mut l.entries };
        list.push(Entry { id, directory: dir.to_path_buf(), args: args.iter().map(|s| s.to_string()).collect(), start, duration, succeeded, output, background });
        let n = list.len();
        if n > LIMIT {
            list.drain(..n - LIMIT);
        }
    }
}

/// run::run, logged (git.run(..., logged: true) on the Mac).
pub fn run(dir: &Path, args: &[&str], input: Option<&[u8]>) -> Result<Output, GitError> {
    run_env(dir, args, input, &[])
}

/// `run` with extra environment variables.
pub fn run_env(dir: &Path, args: &[&str], input: Option<&[u8]>, env: &[(&str, &str)]) -> Result<Output, GitError> {
    let start = SystemTime::now();
    let t = Instant::now();
    let o = run::execute_unlogged(dir, args, input, env);
    record(dir, args, start, t.elapsed(), &o);
    if o.ok() {
        Ok(o)
    } else {
        let message = o.failure_text();
        Err(GitError { args: args.iter().map(|s| s.to_string()).collect(), message })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_line_can_be_pasted() {
        let line = |args: &[&str]| {
            Entry {
                id: 1,
                directory: "/r".into(),
                args: args.iter().map(|s| s.to_string()).collect(),
                start: SystemTime::now(),
                duration: Duration::ZERO,
                succeeded: true,
                output: String::new(),
                background: false,
            }
            .command_line()
        };
        assert_eq!(line(&["commit", "-m", "Fix it"]), "git commit -m \"Fix it\"");
        assert_eq!(line(&["commit", "-m", "Don't run `x` $HOME"]), r"git commit -m 'Don'\''t run `x` $HOME'");
        assert_eq!(line(&["stash", "drop", "stash@{0}"]), "git stash drop \"stash@{0}\"");
        assert_eq!(line(&["add", "--", "a;b", ""]), "git add -- \"a;b\" \"\"");
        assert_eq!(line(&["clone", "https://me:secret@host.example/x/y.git"]), "git clone \"https://***@host.example/x/y.git\"");
        assert_eq!(line(&["clone", "https://host.example/@me/y.git"]), "git clone https://host.example/@me/y.git");
    }

    #[test]
    fn a_transcript_has_the_output_without_logins() {
        let e = |args: &[&str], succeeded, output: &str| Entry {
            id: 1,
            directory: "/r".into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            start: SystemTime::now(),
            duration: Duration::ZERO,
            succeeded,
            output: output.into(),
            background: false,
        };
        let all = [e(&["fetch"], false, "one\nfatal: unable to access 'https://me:secret@host.example/x/'"), e(&["diff", "--quiet"], false, ""), e(&["status"], true, "")];
        assert_eq!(transcript(&all), "$ git fetch\none\nfatal: unable to access 'https://***@host.example/x/'\n\n$ git diff --quiet\n(failed)\n\n$ git status");
    }

    /// A folder of its own: the log is shared with the other tests.
    #[test]
    fn reads_are_kept_apart_and_without_output() {
        let dir = std::env::temp_dir().join("git-cowork-log-test");
        std::fs::create_dir_all(&dir).unwrap();
        run::text(&dir, &["--version"]);
        run(&dir, &["--version"], None).unwrap();
        let here = |l: Vec<Entry>| l.into_iter().filter(|e| e.directory == dir).map(|e| e.output.is_empty()).collect::<Vec<_>>();
        assert_eq!(here(entries()), [false]);
        assert_eq!(here(all_entries()), [true, false]);
    }
}
