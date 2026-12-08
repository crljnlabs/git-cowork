//! WorktreeCheckout (git-cowork PR #57): where checking out a local branch
//! goes when the repository has more than one worktree. Git allows a branch
//! in one worktree at a time, so a branch once checked out in a linked
//! worktree stays there: checking it out from the main worktree used to open
//! that worktree every time. A linked worktree is meant for its own branch,
//! so switching branches in one asks first.

use std::path::{Path, PathBuf};

use crate::git::Worktree;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeCheckout {
    /// Check it out in this worktree.
    Here,
    /// The main worktree has it checked out and this tab shows a linked one:
    /// go back to the main worktree (that leaves this one).
    OpenMain(PathBuf),
    /// A linked worktree has it checked out. Ask: check it out here, and that
    /// worktree lets go of it (`switch --detach`: same commit, files and
    /// changes untouched), or open that worktree.
    AskTakeOrOpen(PathBuf),
    /// This tab shows a linked worktree and no worktree has the branch. Ask:
    /// check it out in the main worktree (and go there), or here.
    AskMainOrHere { main: PathBuf },
}

/// `branch`: the local branch to check out (for a remote branch, the local
/// branch it would check out). `here`: this tab's worktree path.
/// `worktrees`: all of the repository's (`git worktree list`).
pub fn resolve(branch: &str, here: &Path, worktrees: &[Worktree]) -> WorktreeCheckout {
    let current = worktrees.iter().find(|w| w.path == here);
    // Already checked out here: nothing to ask.
    if current.is_some_and(|w| w.branch.as_deref() == Some(branch)) {
        return WorktreeCheckout::Here;
    }
    if let Some(holder) = worktrees.iter().find(|w| w.branch.as_deref() == Some(branch) && w.path != here) {
        // Taking it from the main worktree into a linked one is how a branch
        // gets stuck in a worktree by accident: go there instead.
        return if holder.is_main { WorktreeCheckout::OpenMain(holder.path.clone()) } else { WorktreeCheckout::AskTakeOrOpen(holder.path.clone()) };
    }
    match (current, worktrees.iter().find(|w| w.is_main && !w.is_bare)) {
        (Some(c), Some(main)) if !c.is_main => WorktreeCheckout::AskMainOrHere { main: main.path.clone() },
        _ => WorktreeCheckout::Here,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wt(path: &str, branch: Option<&str>, main: bool, bare: bool) -> Worktree {
        Worktree { path: path.into(), head: Some("abc".into()), branch: branch.map(Into::into), is_bare: bare, is_main: main, ..Default::default() }
    }

    fn main_wt() -> Worktree {
        wt("/repo", Some("main"), true, false)
    }

    fn linked() -> Worktree {
        wt("/repo-wt/deeplink", Some("development"), false, false)
    }

    fn p(s: &str) -> &Path {
        Path::new(s)
    }

    // The same cases as WorktreeCheckoutTests.swift.

    #[test]
    fn only_the_main_worktree() {
        assert_eq!(resolve("dev", p("/repo"), &[main_wt()]), WorktreeCheckout::Here);
        assert_eq!(resolve("dev", p("/repo"), &[]), WorktreeCheckout::Here);
    }

    #[test]
    fn free_branch_from_the_main_worktree() {
        assert_eq!(resolve("feature", p("/repo"), &[main_wt(), linked()]), WorktreeCheckout::Here);
    }

    /// The bug: development, checked out once in a linked worktree, stayed
    /// there, and checking it out from the main worktree only opened that
    /// worktree again.
    #[test]
    fn branch_held_by_a_linked_worktree_can_be_taken_back() {
        let l = linked();
        assert_eq!(resolve("development", p("/repo"), &[main_wt(), l.clone()]), WorktreeCheckout::AskTakeOrOpen(l.path.clone()));
        let other = wt("/repo-wt/other", Some("other"), false, false);
        assert_eq!(resolve("development", &other.path.clone(), &[main_wt(), l.clone(), other]), WorktreeCheckout::AskTakeOrOpen(l.path));
    }

    /// In a linked worktree, picking another branch is how one lands there by
    /// accident: ask whether the main worktree was meant.
    #[test]
    fn switching_in_a_linked_worktree_asks() {
        assert_eq!(resolve("feature", &linked().path, &[main_wt(), linked()]), WorktreeCheckout::AskMainOrHere { main: "/repo".into() });
    }

    #[test]
    fn branch_of_the_main_worktree_from_a_linked_one_goes_there() {
        assert_eq!(resolve("main", &linked().path, &[main_wt(), linked()]), WorktreeCheckout::OpenMain("/repo".into()));
    }

    #[test]
    fn the_branch_already_checked_out_here() {
        assert_eq!(resolve("development", &linked().path, &[main_wt(), linked()]), WorktreeCheckout::Here);
        assert_eq!(resolve("main", p("/repo"), &[main_wt(), linked()]), WorktreeCheckout::Here);
    }

    /// A bare main repository has no files to check a branch out in.
    #[test]
    fn bare_main_repository() {
        let bare = wt("/repo.git", None, true, true);
        assert_eq!(resolve("feature", &linked().path, &[bare, linked()]), WorktreeCheckout::Here);
    }

    /// A linked worktree on a detached HEAD still is a linked worktree.
    #[test]
    fn detached_linked_worktree_asks() {
        let detached = wt("/repo-wt/detached", None, false, false);
        assert_eq!(resolve("feature", &detached.path.clone(), &[main_wt(), detached]), WorktreeCheckout::AskMainOrHere { main: "/repo".into() });
    }
}
