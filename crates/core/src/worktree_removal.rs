//! WorktreeRemoval (git-cowork PR #59, `Sources/CoworkKit/WorktreeRemoval.swift`
//! and the plan in `RepoActions.swift`): what removing a linked worktree
//! would throw away, looked at right before asking and again right before
//! removing.
//!
//! `git worktree remove` refuses every worktree that holds a submodule, even
//! a clean one ("working trees containing submodules cannot be moved or
//! removed"): the submodule's repository lives in the worktree's own git dir
//! (`.git/worktrees/<name>/modules`) and goes away with it, and git doesn't
//! look inside. Only `--force` gets past that, and `--force` also deletes
//! uncommitted changes and untracked files without a word. So this looks
//! inside, the way git would: a worktree whose files and submodules have
//! nothing to lose can go with `--force`, anything else asks first.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::i18n::trf;
use crate::run;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeRemoval {
    /// It holds submodules (checked out, or their repositories in its git
    /// dir), so git removes it only with `--force`.
    pub has_submodules: bool,
    /// Uncommitted changes or untracked files, in the worktree or in any of
    /// its submodules. Ignored files (build output) don't count, as for git.
    pub has_changes: bool,
    /// Submodules whose repository has commits no remote branch has (a
    /// local branch, a tag, a stash): their only copy goes with the worktree.
    pub commits_only_here: Vec<String>,
}

const ONLY_HERE: [&str; 5] = ["rev-list", "--count", "--all", "--not", "--remotes"];

impl WorktreeRemoval {
    /// Nothing but ignored files would be lost.
    pub fn loses_nothing(&self) -> bool {
        !self.has_changes && self.commits_only_here.is_empty()
    }

    /// Looks at the worktree at `path`. None when its folder is gone or a
    /// check failed: then nothing is known, and only git's own check (plain
    /// `worktree remove`, no `--force`) may decide.
    pub fn check(path: &Path) -> Option<WorktreeRemoval> {
        if !path.exists() {
            return None;
        }
        let line = |dir: &Path, args: &[&str]| {
            let o = run::execute(dir, args, None);
            o.ok().then(|| o.text().trim().to_string())
        };
        let git_dir = PathBuf::from(line(path, &["rev-parse", "--absolute-git-dir"]).filter(|l| !l.is_empty())?);
        // Checked-out submodules, nested ones too, as paths below the worktree.
        let listed = run::execute(path, &["submodule", "foreach", "--quiet", "--recursive", r#"printf '%s\0' "$displaypath""#], None);
        if !listed.ok() {
            return None;
        }
        let submodules: Vec<String> = listed.text().split('\0').filter(|s| !s.is_empty()).map(String::from).collect();
        // Git refuses as soon as this folder exists, even when nothing is
        // checked out any more (after `submodule deinit`, or on a branch
        // without the submodule). Its repositories go with the worktree too.
        let modules = git_dir.join("modules");
        let mut result = WorktreeRemoval { has_submodules: !submodules.is_empty() || modules.exists(), ..Default::default() };

        // The question git itself asks before removing, with untracked files
        // shown whatever status.showUntrackedFiles says. In each submodule
        // too, since `.gitmodules` (ignore = all) can tell status to look away.
        let folders = std::iter::once(path.to_path_buf()).chain(submodules.iter().map(|s| path.join(s)));
        for folder in folders {
            let status = run::execute(&folder, &["status", "--porcelain", "--ignore-submodules=none", "--untracked-files=normal"], None);
            if !status.ok() {
                return None;
            }
            if !status.stdout.is_empty() {
                result.has_changes = true;
            }
        }

        // Commits that only these repositories have. Status doesn't see a
        // local branch or a stash once HEAD is back on the recorded commit.
        let mut seen = HashSet::new();
        for sub in &submodules {
            let folder = path.join(sub);
            let own = line(&folder, &["rev-parse", "--absolute-git-dir"])?;
            let n: usize = line(&folder, &ONLY_HERE)?.parse().ok()?;
            seen.insert(canonical(Path::new(&own)));
            if n > 0 {
                result.commits_only_here.push(sub.clone());
            }
        }
        for repo in repositories(&modules) {
            if seen.contains(&canonical(&repo)) {
                continue;
            }
            // --work-tree: its core.worktree may name a folder that is gone
            // (the branch no longer has the submodule), and git would stop at
            // it ("cannot chdir"). --bare doesn't keep older gits (2.54, the
            // one of Xcode) from going there. Counting commits needs no
            // files, so any folder will do.
            let (git_dir_arg, work_tree_arg) = (format!("--git-dir={}", repo.display()), format!("--work-tree={}", repo.display()));
            let args: Vec<&str> = [git_dir_arg.as_str(), work_tree_arg.as_str()].into_iter().chain(ONLY_HERE).collect();
            let n: usize = line(path, &args)?.parse().ok()?;
            if n > 0 {
                let name = repo.strip_prefix(&modules).unwrap_or(&repo);
                let name: Vec<String> = name.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                result.commits_only_here.push(name.join("/"));
            }
        }
        Some(result)
    }
}

/// The git repositories below a worktree's `modules` folder. A submodule's
/// name may hold slashes, and a nested submodule's repository sits in its
/// parent's own `modules`.
fn repositories(dir: &Path) -> Vec<PathBuf> {
    if !dir.is_dir() {
        return Vec::new();
    }
    if dir.join("HEAD").is_file() && dir.join("objects").is_dir() {
        let mut found = vec![dir.to_path_buf()];
        found.extend(repositories(&dir.join("modules")));
        return found;
    }
    let mut children: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    children.sort();
    children.iter().flat_map(|c| repositories(c)).collect()
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// RepoActions' WorktreeRemovalPlan: how a worktree is removed, and what its
/// question has to say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemovalPlan {
    /// Uncommitted changes or untracked files (in its submodules too) go with it.
    pub changes: bool,
    /// Submodules whose commits exist only in this worktree.
    pub commits_only_in: Vec<String>,
    /// `--force` (once, so a locked worktree is still refused): something
    /// gets lost and the question says so, or git refuses the worktree's
    /// submodules without it.
    pub force: bool,
}

impl RemovalPlan {
    /// RepoActions.removalPlan: from a fresh look at the worktree rather
    /// than the changes counted at the last refresh (`counted`). When that
    /// look fails, those counted changes decide, as before: a worktree with
    /// submodules then gets git's own refusal, and nothing is lost.
    pub fn look(path: &Path, counted: bool) -> RemovalPlan {
        match WorktreeRemoval::check(path) {
            Some(r) => RemovalPlan {
                force: r.has_submodules || !r.loses_nothing(),
                changes: r.has_changes,
                commits_only_in: r.commits_only_here,
            },
            None => RemovalPlan { changes: counted, commits_only_in: Vec::new(), force: counted },
        }
    }

    pub fn loses_nothing(&self) -> bool {
        !self.changes && self.commits_only_in.is_empty()
    }

    /// RepoActions.stillLosesNothing: right before a `--force` whose question
    /// said nothing gets lost, is that still so? Something could have been
    /// written since it was asked.
    pub fn still_loses_nothing(&self, path: &Path) -> bool {
        if !self.force || !self.loses_nothing() {
            return true;
        }
        WorktreeRemoval::check(path).is_some_and(|r| r.loses_nothing())
    }

    pub fn submodule_commits_message(&self) -> Option<String> {
        let list = match self.commits_only_in.as_slice() {
            [] => return None,
            [one] => return Some(trf("Its submodule %@ has commits that exist only in this worktree. They will be lost.", &[one])),
            [rest @ .., last] => trf("%@ and %@", &[&rest.join(", "), last]),
        };
        Some(trf("Its submodules %@ have commits that exist only in this worktree. They will be lost.", &[&list]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway superproject with the submodule `lib` (from a local bare
    /// remote) and a linked worktree `wt` with that submodule checked out:
    /// the layout git refuses to remove without --force
    /// (WorktreeRemovalTests in git-cowork PR #59).
    struct Fixture {
        dir: PathBuf,
        main: PathBuf,
        wt: PathBuf,
    }

    /// For every call: local submodule URLs need protocol.file, and the
    /// commits here must not ask for a signature.
    const CONFIG: &[&str] = &[
        "-c",
        "protocol.file.allow=always",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "tag.gpgsign=false",
        "-c",
        "user.name=T",
        "-c",
        "user.email=t@example.com",
    ];

    fn g(dir: &Path, args: &[&str]) -> String {
        let all: Vec<&str> = CONFIG.iter().copied().chain(args.iter().copied()).collect();
        let o = run::execute(dir, &all, None);
        assert!(o.ok(), "git {}: {}", args.join(" "), o.stderr);
        o.text().trim().to_string()
    }

    fn write(dir: &Path, name: &str, text: &str) {
        let file = dir.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    impl Fixture {
        fn new(name: &str, submodule: bool) -> Fixture {
            let dir = std::env::temp_dir().join(format!("gc-wt-remove-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let (lib, main, wt) = (dir.join("lib"), dir.join("main"), dir.join("wt"));
            g(&dir, &["init", "-q", "-b", "main", lib.to_str().unwrap()]);
            write(&lib, "lib.txt", "lib\n");
            g(&lib, &["add", "."]);
            g(&lib, &["commit", "-qm", "lib"]);
            g(&dir, &["clone", "-q", "--bare", lib.to_str().unwrap(), dir.join("lib.git").to_str().unwrap()]);
            g(&dir, &["init", "-q", "-b", "main", main.to_str().unwrap()]);
            write(&main, "a.txt", "a\n");
            write(&main, ".gitignore", "target/\n");
            g(&main, &["add", "."]);
            g(&main, &["commit", "-qm", "one"]);
            if submodule {
                g(&main, &["submodule", "add", "-q", dir.join("lib.git").to_str().unwrap(), "lib"]);
                g(&main, &["commit", "-qm", "lib"]);
            }
            g(&main, &["worktree", "add", "-q", "-b", "side", wt.to_str().unwrap()]);
            if submodule {
                g(&wt, &["submodule", "update", "--init", "-q"]);
            }
            Fixture { dir, main, wt }
        }

        fn lib(&self) -> PathBuf {
            self.wt.join("lib")
        }

        fn check(&self) -> Option<WorktreeRemoval> {
            WorktreeRemoval::check(&self.wt)
        }

        /// Removes `wt` the way the app does, from the main worktree.
        fn remove(&self, force: bool) -> Result<(), run::GitError> {
            crate::branch::remove_worktree(&self.main, &self.wt, force)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn with_submodules(changes: bool, commits: &[&str]) -> Option<WorktreeRemoval> {
        Some(WorktreeRemoval { has_submodules: true, has_changes: changes, commits_only_here: commits.iter().map(|s| s.to_string()).collect() })
    }

    fn refused_for_submodules(r: Result<(), run::GitError>) -> bool {
        r.is_err_and(|e| e.message.contains("submodules cannot be moved or removed"))
    }

    #[test]
    fn clean_worktree_with_submodule_goes_with_force() {
        let f = Fixture::new("clean", true);
        // Build output is ignored, in the worktree and in the submodule.
        write(&f.wt, "target/app", "bin\n");
        let lib_git_dir = PathBuf::from(g(&f.lib(), &["rev-parse", "--absolute-git-dir"]));
        write(&lib_git_dir, "info/exclude", "target/\n");
        write(&f.lib(), "target/lib.o", "bin\n");

        assert!(refused_for_submodules(f.remove(false)), "the bug: git refuses even a clean one");
        assert!(f.wt.exists());

        assert_eq!(f.check(), with_submodules(false, &[]));
        let plan = RemovalPlan::look(&f.wt, false);
        assert_eq!(plan, RemovalPlan { changes: false, commits_only_in: vec![], force: true });
        assert!(plan.still_loses_nothing(&f.wt));
        f.remove(plan.force).unwrap();
        assert!(!f.wt.exists());
    }

    #[test]
    fn untracked_file_in_submodule_is_a_loss() {
        let f = Fixture::new("untracked", true);
        // Even when .gitmodules tells status to look away from the submodule.
        g(&f.wt, &["config", "-f", ".gitmodules", "submodule.lib.ignore", "all"]);
        g(&f.wt, &["commit", "-qam", "ignore lib"]);
        let plan = RemovalPlan::look(&f.wt, false);
        write(&f.lib(), "notes.txt", "draft\n");
        assert_eq!(g(&f.wt, &["status", "--porcelain"]), "", "plain status sees nothing");

        assert_eq!(f.check(), with_submodules(true, &[]));
        // Asked while it was clean, written before the answer: no --force.
        assert!(plan.force && plan.loses_nothing());
        assert!(!plan.still_loses_nothing(&f.wt));
        let again = RemovalPlan::look(&f.wt, false);
        assert!(again.changes && again.force);
    }

    #[test]
    fn changed_file_in_worktree_is_a_loss() {
        let f = Fixture::new("changed", true);
        write(&f.wt, "a.txt", "edited\n");
        assert_eq!(f.check(), with_submodules(true, &[]));
        g(&f.wt, &["checkout", "--", "a.txt"]);
        write(&f.wt, "new.txt", "new\n");
        assert_eq!(f.check(), with_submodules(true, &[]));
    }

    #[test]
    fn commit_only_in_submodule_is_a_loss() {
        let f = Fixture::new("commit", true);
        g(&f.lib(), &["switch", "-q", "-c", "fix"]);
        write(&f.lib(), "lib.txt", "fixed\n");
        g(&f.lib(), &["commit", "-qam", "fix"]);
        g(&f.lib(), &["switch", "-q", "--detach", "origin/main"]);
        // Back on the recorded commit: status has nothing to say.
        assert_eq!(g(&f.wt, &["status", "--porcelain", "--ignore-submodules=none"]), "");
        assert_eq!(f.check(), with_submodules(false, &["lib"]));
        let plan = RemovalPlan::look(&f.wt, false);
        assert!(plan.force && !plan.loses_nothing());
        assert!(plan.submodule_commits_message().is_some_and(|m| m.contains("lib")));
    }

    #[test]
    fn stash_in_submodule_is_a_loss() {
        let f = Fixture::new("stash", true);
        write(&f.lib(), "lib.txt", "half done\n");
        g(&f.lib(), &["stash", "-q"]);
        assert_eq!(f.check(), with_submodules(false, &["lib"]));
    }

    #[test]
    fn repository_of_a_deinitialized_submodule_is_checked() {
        let f = Fixture::new("deinit", true);
        let lib_git_dir = g(&f.lib(), &["rev-parse", "--absolute-git-dir"]);
        write(&f.lib(), "lib.txt", "x\n");
        g(&f.lib(), &["commit", "-qam", "local"]);
        g(&f.lib(), &["tag", "mine"]);
        g(&f.lib(), &["switch", "-q", "--detach", "origin/main"]);
        g(&f.wt, &["submodule", "deinit", "-q", "lib"]);
        // Nothing checked out, yet git still refuses: the repository is in the worktree's git dir.
        assert!(refused_for_submodules(f.remove(false)));
        assert_eq!(f.check(), with_submodules(false, &["lib"]));

        g(&f.dir, &[&format!("--git-dir={lib_git_dir}"), "tag", "-d", "mine"]);
        assert_eq!(f.check(), with_submodules(false, &[]));
        f.remove(true).unwrap();
        assert!(!f.wt.exists());
    }

    #[test]
    fn submodule_dropped_by_the_branch() {
        // The branch in the worktree no longer has the submodule (it was
        // removed on main and the branch rebased): its folder is gone, its
        // repository stays in the worktree's git dir, and that repository's
        // core.worktree names the missing folder. The check stopped there,
        // and the app then ran git without --force, which refuses.
        let f = Fixture::new("dropped", true);
        g(&f.wt, &["rm", "-q", "lib"]);
        g(&f.wt, &["commit", "-qm", "drop lib"]);
        assert!(!f.lib().exists());
        assert!(refused_for_submodules(f.remove(false)));

        assert_eq!(f.check(), with_submodules(false, &[]));
        let plan = RemovalPlan::look(&f.wt, false);
        assert!(plan.force && plan.loses_nothing());
        assert!(plan.still_loses_nothing(&f.wt));
        f.remove(plan.force).unwrap();
        assert!(!f.wt.exists());
    }

    #[test]
    fn worktree_without_submodules() {
        let f = Fixture::new("plain", false);
        assert_eq!(f.check(), Some(WorktreeRemoval::default()));
        assert_eq!(RemovalPlan::look(&f.wt, true), RemovalPlan::default(), "the fresh look beats the counted changes");
        write(&f.wt, "new.txt", "new\n");
        assert_eq!(f.check(), Some(WorktreeRemoval { has_changes: true, ..Default::default() }));
    }

    #[test]
    fn missing_folder_is_unknown() {
        let f = Fixture::new("missing", true);
        std::fs::remove_dir_all(&f.wt).unwrap();
        assert_eq!(f.check(), None);
        // The counted changes decide, as before.
        assert_eq!(RemovalPlan::look(&f.wt, false), RemovalPlan::default());
        assert_eq!(RemovalPlan::look(&f.wt, true), RemovalPlan { changes: true, commits_only_in: vec![], force: true });
    }

    #[test]
    fn names_the_submodules() {
        let plan = |c: &[&str]| RemovalPlan { commits_only_in: c.iter().map(|s| s.to_string()).collect(), force: true, ..Default::default() };
        assert_eq!(plan(&[]).submodule_commits_message(), None);
        assert_eq!(
            plan(&["lib"]).submodule_commits_message().unwrap(),
            "Its submodule lib has commits that exist only in this worktree. They will be lost."
        );
        assert_eq!(
            plan(&["a", "b", "c"]).submodule_commits_message().unwrap(),
            "Its submodules a, b and c have commits that exist only in this worktree. They will be lost."
        );
    }
}
