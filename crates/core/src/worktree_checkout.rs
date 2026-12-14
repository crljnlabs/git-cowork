//! WorktreeCheckout (git-cowork PR #61, replacing the questions of #57):
//! where checking out a local branch goes when the repository has more than
//! one worktree. Git allows a branch in one worktree at a time. A linked
//! worktree keeps its own branch: checking out a branch never moves one, and
//! never asks. The main worktree is where branches are switched.

use std::path::{Path, PathBuf};

use crate::git::Worktree;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeCheckout {
    /// Check it out in this worktree.
    Here,
    /// Another worktree, the main one or a linked one, has it checked out:
    /// go there. That worktree stays as it is.
    Open(PathBuf),
    /// This tab shows a linked worktree and no worktree has the branch: check
    /// it out in the main worktree and go there. This one keeps its branch.
    InMain(PathBuf),
}

/// `branch`: the local branch to check out (for a remote branch, the local
/// branch it would check out). `here`: this tab's worktree path.
/// `worktrees`: all of the repository's (`git worktree list`).
pub fn resolve(branch: &str, here: &Path, worktrees: &[Worktree]) -> WorktreeCheckout {
    let current = worktrees.iter().find(|w| w.path == here);
    // Already checked out here: nothing to switch.
    if current.is_some_and(|w| w.branch.as_deref() == Some(branch)) {
        return WorktreeCheckout::Here;
    }
    // A worktree whose stopped rebase rebuilds the branch has it too.
    if let Some(holder) = worktrees.iter().find(|w| w.holds(branch) && w.path != here) {
        return WorktreeCheckout::Open(holder.path.clone());
    }
    match (current, worktrees.iter().find(|w| w.is_main && !w.is_bare)) {
        (Some(c), Some(main)) if !c.is_main => WorktreeCheckout::InMain(main.path.clone()),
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

    /// A linked worktree keeps its branch: checking that branch out from
    /// elsewhere opens the worktree, without asking.
    #[test]
    fn branch_held_by_a_linked_worktree_opens_it() {
        let l = linked();
        assert_eq!(resolve("development", p("/repo"), &[main_wt(), l.clone()]), WorktreeCheckout::Open(l.path.clone()));
        let other = wt("/repo-wt/other", Some("other"), false, false);
        assert_eq!(resolve("development", &other.path.clone(), &[main_wt(), l.clone(), other]), WorktreeCheckout::Open(l.path));
    }

    /// In a linked worktree, another branch goes to the main worktree, so
    /// the linked one stays where it was.
    #[test]
    fn switching_in_a_linked_worktree_goes_to_the_main_one() {
        assert_eq!(resolve("feature", &linked().path, &[main_wt(), linked()]), WorktreeCheckout::InMain("/repo".into()));
    }

    #[test]
    fn branch_of_the_main_worktree_from_a_linked_one_goes_there() {
        assert_eq!(resolve("main", &linked().path, &[main_wt(), linked()]), WorktreeCheckout::Open("/repo".into()));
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

    /// A stopped rebase leaves its worktree on a detached HEAD, but the
    /// branch stays the worktree's: git refuses to check it out elsewhere
    /// ("already used by worktree"), so the worktree opens instead.
    #[test]
    fn branch_being_rebased_opens_its_worktree() {
        let mut rebasing = wt("/repo-wt/feature", None, false, false);
        rebasing.in_progress = Some(crate::status::InProgress { operation: crate::status::RepoOperation::Rebase, branch: Some("feature".into()), step: Some((65, 77)) });
        assert_eq!(resolve("feature", p("/repo"), &[main_wt(), rebasing.clone()]), WorktreeCheckout::Open(rebasing.path.clone()));
        assert_eq!(resolve("other", p("/repo"), &[main_wt(), rebasing]), WorktreeCheckout::Here);
    }

    /// A linked worktree on a detached HEAD still is a linked worktree.
    #[test]
    fn detached_linked_worktree_goes_to_the_main_one() {
        let detached = wt("/repo-wt/detached", None, false, false);
        assert_eq!(resolve("feature", &detached.path.clone(), &[main_wt(), detached]), WorktreeCheckout::InMain("/repo".into()));
    }
}
