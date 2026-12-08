//! IgnoredPaths.swift: which changed paths git ignores, so file events from
//! build folders, dependencies and logs are dropped without running git
//! again; and RefreshPacing, how soon a change on disk is shown.
//!
//! What IgnoredPaths holds is only as good as the ignore rules and the index
//! it was asked under: `forget()` whenever either may have changed.

use std::collections::{HashMap, HashSet};

const PATH_LIMIT: usize = 4096;
const FOLDER_LIMIT: usize = 256;

#[derive(Debug, Clone, Default)]
pub struct IgnoredPaths {
    /// Ignored folders, each with a trailing "/", none inside another.
    folders: Vec<String>,
    /// Single paths git was asked about: true when ignored.
    paths: HashMap<String, bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Ignored: a change there shows nowhere.
    Ignored,
    /// Tracked, or new and not ignored: worth a refresh.
    Relevant,
    /// Not asked yet.
    Unknown,
}

impl IgnoredPaths {
    pub fn answer(&self, path: &str) -> Answer {
        if let Some(&known) = self.paths.get(path) {
            return if known { Answer::Ignored } else { Answer::Relevant };
        }
        if self.folders.iter().any(|f| path.starts_with(f.as_str())) {
            return Answer::Ignored;
        }
        Answer::Unknown
    }

    /// What to pass to `git check-ignore -z --stdin` to learn about `changed`
    /// (absolute paths inside the worktree at `root`): each path, and every
    /// folder above it with a trailing "/". The slash makes git treat it as a
    /// folder even when it is gone again, and a whole ignored folder is worth
    /// far more than one file in it.
    pub fn questions(changed: &[String], root: &str) -> Vec<String> {
        let prefix = if root.ends_with('/') { root.to_string() } else { format!("{root}/") };
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for path in changed.iter().filter(|p| p.starts_with(&prefix)) {
            let mut end = prefix.len();
            while let Some(i) = path[end..].find('/') {
                end += i + 1;
                let folder = path[..end].to_string();
                if seen.insert(folder.clone()) {
                    out.push(folder);
                }
            }
            if !path.ends_with('/') && seen.insert(path.clone()) {
                out.push(path.clone());
            }
        }
        out
    }

    /// Takes in git's reply: `ignored` is the part of `asked` it printed back.
    pub fn learn(&mut self, asked: &[String], ignored: &[String]) {
        let hit: HashSet<&String> = ignored.iter().collect();
        // Shortest first, so a folder inside an ignored one isn't kept as well.
        let mut folders: Vec<&String> = hit.iter().copied().filter(|f| f.ends_with('/')).collect();
        folders.sort_by_key(|f| f.len());
        for folder in folders {
            if self.folders.iter().any(|f| folder.starts_with(f.as_str())) {
                continue;
            }
            if self.folders.len() >= FOLDER_LIMIT {
                self.folders.clear();
            }
            self.folders.push(folder.clone());
        }
        if self.paths.len() + asked.len() > PATH_LIMIT {
            self.paths.clear();
        }
        for path in asked.iter().filter(|p| !p.ends_with('/')) {
            self.paths.insert(path.clone(), hit.contains(path));
        }
    }

    /// The ignore rules or the tracked files may have changed: ask again.
    pub fn forget(&mut self) {
        self.folders.clear();
        self.paths.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.paths.is_empty()
    }
}

/// How soon a change on disk is shown. One save shows right away; while
/// files keep changing (a build, an agent at work) the repository is read at
/// most once per gap, so git doesn't run back to back for as long as that lasts.
pub mod pacing {
    /// Lets the rest of a save arrive: editors write several files at once.
    pub const SETTLE: f64 = 0.15;
    /// Between two reads while changes keep coming and the window is watched.
    pub const WATCHED_GAP: f64 = 1.0;
    /// The same when nobody looks: the window isn't focused.
    pub const UNWATCHED_GAP: f64 = 3.0;
    /// A slow repository gets a longer gap, up to this.
    pub const LONGEST_GAP: f64 = 15.0;
    /// A read may take this share of the time.
    const DUTY_CYCLE: f64 = 0.25;

    /// Seconds to wait before reading the repository after a file changed.
    /// `since_last`: since the last such read started, None when there was
    /// none; `last_duration`: how long that read took; `watched`: the window
    /// is focused.
    pub fn wait(since_last: Option<f64>, last_duration: f64, watched: bool) -> f64 {
        let Some(since_last) = since_last else { return SETTLE };
        let gap = LONGEST_GAP.min((if watched { WATCHED_GAP } else { UNWATCHED_GAP }).max(last_duration / DUTY_CYCLE));
        SETTLE.max(gap - since_last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn asks_about_each_path_and_the_folders_above_it() {
        let q = IgnoredPaths::questions(&s(&["/r/build/sub/a.o", "/r/build/b.o", "/r/top.txt"]), "/r");
        assert_eq!(q, s(&["/r/build/", "/r/build/sub/", "/r/build/sub/a.o", "/r/build/b.o", "/r/top.txt"]));
    }

    #[test]
    fn skips_paths_outside_the_worktree() {
        assert!(IgnoredPaths::questions(&s(&["/other/x", "/r", "/rr/x"]), "/r").is_empty());
    }

    #[test]
    fn an_ignored_folder_covers_everything_in_it() {
        let mut cache = IgnoredPaths::default();
        assert_eq!(cache.answer("/r/build/a.o"), Answer::Unknown);
        let asked = IgnoredPaths::questions(&s(&["/r/build/sub/a.o"]), "/r");
        cache.learn(&asked, &s(&["/r/build/", "/r/build/sub/", "/r/build/sub/a.o"]));
        assert_eq!(cache.answer("/r/build/sub/a.o"), Answer::Ignored);
        assert_eq!(cache.answer("/r/build/never/asked.o"), Answer::Ignored);
        // A folder that only starts with the same letters is another folder.
        assert_eq!(cache.answer("/r/builder/x.swift"), Answer::Unknown);
    }

    #[test]
    fn remembers_what_is_not_ignored() {
        let mut cache = IgnoredPaths::default();
        let asked = IgnoredPaths::questions(&s(&["/r/src/a.swift", "/r/src/debug.log"]), "/r");
        cache.learn(&asked, &s(&["/r/src/debug.log"]));
        assert_eq!(cache.answer("/r/src/a.swift"), Answer::Relevant);
        assert_eq!(cache.answer("/r/src/debug.log"), Answer::Ignored);
        assert_eq!(cache.answer("/r/src/b.swift"), Answer::Unknown);
    }

    #[test]
    fn a_tracked_file_in_an_ignored_folder_stays_relevant() {
        let mut cache = IgnoredPaths::default();
        let asked = IgnoredPaths::questions(&s(&["/r/vendor/kept.c", "/r/vendor/junk.o"]), "/r");
        cache.learn(&asked, &s(&["/r/vendor/junk.o"]));
        assert_eq!(cache.answer("/r/vendor/kept.c"), Answer::Relevant);
        assert_eq!(cache.answer("/r/vendor/junk.o"), Answer::Ignored);
    }

    #[test]
    fn forgets_everything() {
        let mut cache = IgnoredPaths::default();
        cache.learn(&s(&["/r/build/", "/r/build/a.o", "/r/a.swift"]), &s(&["/r/build/", "/r/build/a.o"]));
        assert!(!cache.is_empty());
        cache.forget();
        assert!(cache.is_empty());
        assert_eq!(cache.answer("/r/build/a.o"), Answer::Unknown);
    }

    #[test]
    fn pacing() {
        assert_eq!(pacing::wait(None, 0., true), pacing::SETTLE);
        assert_eq!(pacing::wait(Some(30.), 0.05, true), pacing::SETTLE);
        assert_eq!(pacing::wait(Some(30.), 0.05, false), pacing::SETTLE);
        assert!((pacing::wait(Some(0.3), 0.05, true) - 0.7).abs() < 0.001);
        assert!((pacing::wait(Some(0.3), 0.05, false) - 2.7).abs() < 0.001);
        assert!((pacing::wait(Some(1.), 1., true) - 3.).abs() < 0.001);
        assert_eq!(pacing::wait(Some(0.), 60., true), pacing::LONGEST_GAP);
    }
}
