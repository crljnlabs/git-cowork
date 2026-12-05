//! CommandLog: every git command the app ran that changed something, with
//! its output, for the command log panel and the status bar.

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
}

impl Entry {
    /// "git fetch --all --prune"
    pub fn command_line(&self) -> String {
        let mut s = String::from("git");
        for a in &self.args {
            s.push(' ');
            if a.is_empty() || a.contains(char::is_whitespace) {
                s.push('"');
                s.push_str(a);
                s.push('"');
            } else {
                s.push_str(a);
            }
        }
        s
    }
}

struct Log {
    next: u64,
    entries: Vec<Entry>,
}

static LOG: Mutex<Log> = Mutex::new(Log { next: 0, entries: Vec::new() });

/// The log keeps the newest entries only.
const LIMIT: usize = 500;

pub fn entries() -> Vec<Entry> {
    LOG.lock().map(|l| l.entries.clone()).unwrap_or_default()
}

/// Number of entries ever logged: changes whenever a command finishes.
pub fn version() -> u64 {
    LOG.lock().map(|l| l.next).unwrap_or(0)
}

pub fn clear() {
    if let Ok(mut l) = LOG.lock() {
        l.entries.clear();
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
    if let Ok(mut l) = LOG.lock() {
        l.next += 1;
        let id = l.next;
        l.entries.push(Entry {
            id,
            directory: dir.to_path_buf(),
            args: args.iter().map(|s| s.to_string()).collect(),
            start,
            duration: took,
            succeeded: o.ok(),
            output,
        });
        let n = l.entries.len();
        if n > LIMIT {
            l.entries.drain(..n - LIMIT);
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
    let o = run::execute_env(dir, args, input, env);
    record(dir, args, start, t.elapsed(), &o);
    if o.ok() {
        Ok(o)
    } else {
        let message = if o.stderr.is_empty() { format!("exit code {}", o.code) } else { o.stderr.clone() };
        Err(GitError { args: args.iter().map(|s| s.to_string()).collect(), message })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_arguments_with_spaces() {
        let e = Entry {
            id: 1,
            directory: "/r".into(),
            args: vec!["commit".into(), "-m".into(), "Fix it".into()],
            start: SystemTime::now(),
            duration: Duration::ZERO,
            succeeded: true,
            output: String::new(),
        };
        assert_eq!(e.command_line(), "git commit -m \"Fix it\"");
    }
}
