//! macOS only. Apps started from Finder or the Dock get launchd's PATH
//! (/usr/bin:/bin:/usr/sbin:/sbin), so gpg for signed commits, git-lfs and
//! the tools hooks call (node for husky, lint-staged) aren't found. As the
//! Mac app does (GitRunner.swift): the usual Homebrew places go after the
//! inherited PATH, and the login shell's PATH goes in front of both.
//! Linux desktops start apps with the session's PATH, so nothing to do there.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const BASE: &str = "/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin";

/// Don't let a slow shell profile hold up the window for long.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Sets PATH for this process and all it starts. Call first thing in main:
/// changing the environment isn't safe once other threads exist.
pub fn apply() {
    let current = std::env::var("PATH").unwrap_or_default();
    let path = merged(login_shell_path().as_deref(), &current);
    // SAFETY: main calls this before the app starts any thread.
    unsafe { std::env::set_var("PATH", path) };
}

/// Login shell's PATH, then the inherited one, then BASE, each folder once.
fn merged(login: Option<&str>, current: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for dir in [login.unwrap_or(""), current, BASE].iter().flat_map(|p| p.split(':')) {
        if !dir.is_empty() && !out.contains(&dir) {
            out.push(dir);
        }
    }
    out.join(":")
}

/// `$SHELL -l -c 'printf %s "$PATH"'`, or None when the shell fails, takes
/// too long or prints no path.
fn login_shell_path() -> Option<String> {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into());
    let mut child = Command::new(shell)
        .args(["-l", "-c", "printf %s \"$PATH\""])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().ok()? {
            break status;
        }
        if start.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    status.success().then(|| last_line(&out)).flatten()
}

/// The PATH is printed last and without a newline; anything a profile
/// prints comes before it.
fn last_line(out: &str) -> Option<String> {
    let line = out.rsplit('\n').next()?.trim();
    line.contains('/').then(|| line.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_path_first_then_inherited_then_base_each_once() {
        let path = merged(Some("/Users/me/.cargo/bin:/opt/homebrew/bin:/usr/bin"), "/usr/bin:/bin");
        assert_eq!(
            path,
            "/Users/me/.cargo/bin:/opt/homebrew/bin:/usr/bin:/bin:/opt/homebrew/sbin:/usr/local/bin:/usr/sbin:/sbin"
        );
    }

    #[test]
    fn without_a_login_path_the_homebrew_folders_still_come_in() {
        assert_eq!(merged(None, "/usr/bin:/bin:/usr/sbin:/sbin"), "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin");
        assert_eq!(merged(None, ""), BASE);
    }

    #[test]
    fn profile_output_before_the_path_is_skipped() {
        assert_eq!(last_line("Welcome!\n/opt/homebrew/bin:/usr/bin").as_deref(), Some("/opt/homebrew/bin:/usr/bin"));
        assert_eq!(last_line("no path here"), None);
        assert_eq!(last_line(""), None);
    }

    #[test]
    fn the_real_login_shell_gives_a_path() {
        let path = login_shell_path().expect("login shell PATH");
        assert!(path.contains("/usr/bin"), "{path}");
    }
}
