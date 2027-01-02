//! AutoFetch.swift: when to run the background `git fetch --all --prune`.
//! How its failures are read is `failure::classify_fetch`.

use std::time::{Duration, SystemTime};

/// Minutes between fetches while the app is in front, as Settings offers
/// them (this app's own; the Mac has 5).
pub const MINUTES: [u64; 4] = [1, 5, 15, 30];
/// First fetch after a window opens.
pub const FIRST_DELAY: Duration = Duration::from_secs(10);
/// How often the timer wakes up to check. Same tick as the task sync.
pub const TICK: Duration = Duration::from_secs(30);

/// Everything the decision depends on, read fresh on every tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conditions {
    /// Settings › Fetch automatically.
    pub enabled: bool,
    /// The app is in front. Nothing runs in the background.
    pub app_active: bool,
    pub has_remotes: bool,
    /// A git action the user started is running.
    pub action_running: bool,
    /// The last automatic fetch failed to sign in: retrying with the same
    /// wrong credentials can lock the account, so wait for one of the user's.
    pub paused_for_sign_in: bool,
    pub interval: Duration,
    pub opened_at: SystemTime,
    /// Last fetch of this repository, automatic or not.
    pub last_fetch: Option<SystemTime>,
}

pub fn is_due(c: &Conditions, now: SystemTime) -> bool {
    if !c.enabled || !c.app_active || !c.has_remotes || c.action_running || c.paused_for_sign_in {
        return false;
    }
    let since = |t: SystemTime| now.duration_since(t).unwrap_or(Duration::ZERO);
    // A recent fetch from anywhere (toolbar, another window, the terminal)
    // counts, even if it came before this window opened.
    match c.last_fetch {
        Some(last) => since(last) >= c.interval,
        None => since(c.opened_at) >= FIRST_DELAY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::failure::{FetchFailure, classify_fetch};

    const INTERVAL: Duration = Duration::from_secs(5 * 60);

    fn opened() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000)
    }

    fn conditions(change: impl FnOnce(&mut Conditions)) -> Conditions {
        let mut c = Conditions {
            enabled: true,
            app_active: true,
            has_remotes: true,
            action_running: false,
            paused_for_sign_in: false,
            interval: INTERVAL,
            opened_at: opened(),
            last_fetch: None,
        };
        change(&mut c);
        c
    }

    #[test]
    fn first_fetch_shortly_after_opening() {
        let c = conditions(|_| {});
        assert!(!is_due(&c, opened()));
        assert!(!is_due(&c, opened() + FIRST_DELAY - Duration::from_secs(1)));
        assert!(is_due(&c, opened() + FIRST_DELAY));
    }

    #[test]
    fn then_every_interval() {
        let last = opened() + Duration::from_secs(60);
        let c = conditions(|c| c.last_fetch = Some(last));
        assert!(!is_due(&c, last + INTERVAL - Duration::from_secs(1)));
        assert!(is_due(&c, last + INTERVAL));
        let c = conditions(|c| (c.last_fetch, c.interval) = (Some(last), INTERVAL * 3));
        assert!(!is_due(&c, last + INTERVAL));
        assert!(is_due(&c, last + INTERVAL * 3));
    }

    #[test]
    fn recent_fetch_before_opening_counts() {
        let last = opened() - Duration::from_secs(60);
        let c = conditions(|c| c.last_fetch = Some(last));
        assert!(!is_due(&c, opened() + FIRST_DELAY));
        assert!(is_due(&c, last + INTERVAL));
    }

    #[test]
    fn blockers() {
        let later = opened() + INTERVAL * 10;
        assert!(!is_due(&conditions(|c| c.enabled = false), later));
        assert!(!is_due(&conditions(|c| c.app_active = false), later));
        assert!(!is_due(&conditions(|c| c.has_remotes = false), later));
        assert!(!is_due(&conditions(|c| c.action_running = true), later));
        assert!(!is_due(&conditions(|c| c.paused_for_sign_in = true), later));
        assert!(is_due(&conditions(|_| {}), later));
    }

    #[test]
    fn classifies_failures() {
        for c in [
            "fatal: could not read Username for 'https://gitlab.example.de': terminal prompts disabled",
            "remote: HTTP Basic: Access denied\nfatal: Authentication failed for 'https://gitlab.example.de/team/app.git/'",
            "git@gitea.example.de: Permission denied (publickey).\nfatal: Could not read from remote repository.",
            "fatal: unable to access 'https://git.example.de/x.git/': The requested URL returned error: 403",
            "Host key verification failed.\nfatal: Could not read from remote repository.",
        ] {
            assert_eq!(classify_fetch(c), FetchFailure::SignIn, "{c}");
        }
        for c in [
            "fatal: unable to access 'https://github.com/a/b.git/': Could not resolve host: github.com",
            "ssh: connect to host gitlab.example.de port 22: Operation timed out",
            "ssh: Could not resolve hostname gitea.local: nodename nor servname provided, or not known",
            "fatal: unable to access 'https://x/': Failed to connect to x port 443: Connection refused",
        ] {
            assert_eq!(classify_fetch(c), FetchFailure::Network, "{c}");
        }
        assert_eq!(classify_fetch("fatal: 'upstream' does not appear to be a git repository"), FetchFailure::Other);
    }
}
