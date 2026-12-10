//! The first-launch setup (Linux addition: git-cowork has no onboarding).
//! It opens by itself once, on a fresh install, and never again; Settings
//! can open it any time.
//!
//! A fresh install is one where no earlier run left anything behind: no
//! settings, accounts, recent repositories or open tabs. So an update never
//! brings it up for someone who already uses the app. The marker file
//! `onboarding` in the state folder records that the decision was made, so
//! a later change to those files doesn't bring it up either.

use std::path::Path;

/// The marker in the state folder.
pub const MARKER: &str = "onboarding";

/// What an earlier run leaves in the config folder (settings, accounts,
/// pickers' recents) and in the state folder (session).
const CONFIG_FILES: [&str; 3] = ["settings", "accounts.json", "recent-repositories"];
const STATE_FILES: [&str; 1] = ["session"];

/// Whether this is the first launch: nothing from an earlier run, and the
/// setup wasn't shown yet. Reads only; `at_launch` records the answer.
pub fn should_show(config: &Path, state: &Path) -> bool {
    if state.join(MARKER).exists() {
        return false;
    }
    let used_before = CONFIG_FILES.iter().any(|f| config.join(f).exists()) || STATE_FILES.iter().any(|f| state.join(f).exists());
    !used_before
}

/// Records that it opened (or wasn't needed), so it doesn't open by itself again.
pub fn mark_shown(state: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(state)?;
    std::fs::write(state.join(MARKER), "1\n")
}

/// At launch: whether to open the setup now. The first answer is recorded
/// before the window opens, so closing or quitting from it counts as seen.
/// A marker that can't be written means it may open again next time; that
/// beats never showing it.
pub fn at_launch(config: &Path, state: &Path) -> bool {
    if state.join(MARKER).exists() {
        return false;
    }
    let show = should_show(config, state);
    if let Err(e) = mark_shown(state) {
        eprintln!("could not record the first-launch setup: {e}");
    }
    show
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Empty config and state folders of their own (the XDG variables are
    /// the whole process's, and tests run in parallel).
    struct Dirs(PathBuf);

    impl Dirs {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("git-cowork-onboarding-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("config")).unwrap();
            Dirs(root)
        }
        fn config(&self) -> PathBuf {
            self.0.join("config")
        }
        /// Not made yet, as on a fresh install.
        fn state(&self) -> PathBuf {
            self.0.join("state")
        }
    }

    impl Drop for Dirs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn fresh_install_shows_it_once() {
        let d = Dirs::new("fresh");
        assert!(should_show(&d.config(), &d.state()));
        assert!(at_launch(&d.config(), &d.state()));
        assert!(d.state().join(MARKER).exists(), "recorded before the window opens");
        assert!(!at_launch(&d.config(), &d.state()), "never by itself a second time");
        assert!(!should_show(&d.config(), &d.state()));
    }

    #[test]
    fn existing_install_never_gets_it() {
        for (file, in_state) in [("settings", false), ("accounts.json", false), ("recent-repositories", false), ("session", true)] {
            let d = Dirs::new(&format!("existing-{file}"));
            let dir = if in_state { d.state() } else { d.config() };
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(file), "x").unwrap();
            assert!(!should_show(&d.config(), &d.state()), "{file}");
            assert!(!at_launch(&d.config(), &d.state()), "{file}");
            // Decided once: the marker stays even if the file goes away.
            std::fs::remove_file(dir.join(file)).unwrap();
            assert!(!at_launch(&d.config(), &d.state()), "{file} removed later");
        }
    }

    #[test]
    fn shown_before_stays_shown_after_a_reset_of_settings() {
        let d = Dirs::new("reset");
        assert!(at_launch(&d.config(), &d.state()));
        // The user deletes the settings file; the state folder remembers.
        let _ = std::fs::remove_file(d.config().join("settings"));
        assert!(!at_launch(&d.config(), &d.state()));
    }

    #[test]
    fn a_marker_that_cant_be_written_still_shows_it() {
        let d = Dirs::new("readonly");
        // A file where the state folder should be: the marker can't go in.
        std::fs::write(d.state(), "not a folder").unwrap();
        assert!(at_launch(&d.config(), &d.state()));
    }
}
