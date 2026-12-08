//! What double-clicking a commit's branch in the history does
//! (BranchDoubleClick.swift, from git-cowork PR #53).

use crate::git::Badge;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoubleClick {
    /// The checked-out branch, or no branch: nothing to do.
    None,
    /// A local branch: check it out.
    Checkout(String),
    /// A remote branch without a local one on this commit: check out its
    /// local branch (a new tracking one if there is none) and pull.
    CheckoutAndPull(String),
}

/// `badges`: everything on the commit. `clicked`: the badge that was
/// double-clicked in the expanded list, None when the click hit the row
/// elsewhere. A clicked badge counts on its own, so "origin/development"
/// pulls development even when the checked-out branch or another local
/// branch sits on the same commit.
pub fn resolve(badges: &[Badge], clicked: Option<&str>) -> DoubleClick {
    let candidates: Vec<&Badge> = badges.iter().filter(|b| !b.tag && clicked.is_none_or(|c| b.name == c)).collect();
    if candidates.iter().any(|b| b.head) {
        return DoubleClick::None;
    }
    if let Some(local) = candidates.iter().find(|b| b.local) {
        return DoubleClick::Checkout(local.name.clone());
    }
    match candidates.iter().find(|b| b.remote && !b.name.ends_with("/HEAD")) {
        Some(remote) => DoubleClick::CheckoutAndPull(remote.name.clone()),
        None => DoubleClick::None,
    }
}

#[cfg(test)]
mod tests {
    //! BranchDoubleClickTests. A local branch and its remote twin share a
    //! badge here, as in the history's badge column.
    use super::*;

    fn local(name: &str, head: bool) -> Badge {
        Badge { name: name.into(), local: true, remote: false, tag: false, head }
    }
    fn remote(name: &str) -> Badge {
        Badge { name: name.into(), local: false, remote: true, tag: false, head: false }
    }

    #[test]
    fn remote_only_tip_pulls() {
        let dev = remote("origin/development");
        assert_eq!(resolve(std::slice::from_ref(&dev), None), DoubleClick::CheckoutAndPull("origin/development".into()));
        assert_eq!(resolve(&[dev], Some("origin/development")), DoubleClick::CheckoutAndPull("origin/development".into()));
    }

    #[test]
    fn row_prefers_head_then_local() {
        let dev = remote("origin/development");
        assert_eq!(resolve(&[local("feature", true), dev.clone()], None), DoubleClick::None);
        assert_eq!(resolve(&[local("feature", false), dev], None), DoubleClick::Checkout("feature".into()));
        assert_eq!(resolve(&[remote("origin/HEAD")], None), DoubleClick::None);
    }

    /// The bug: origin/development's tip also carries the checked-out branch
    /// or another local branch.
    #[test]
    fn clicked_remote_badge_pulls_even_with_local_branches_on_the_commit() {
        let dev = remote("origin/development");
        let c = Some("origin/development");
        assert_eq!(resolve(&[local("feature", true), dev.clone()], c), DoubleClick::CheckoutAndPull("origin/development".into()));
        assert_eq!(resolve(&[local("feature", false), dev], c), DoubleClick::CheckoutAndPull("origin/development".into()));
    }

    #[test]
    fn clicked_local_badge() {
        let mut main = local("main", false);
        main.remote = true;
        let feature = local("feature", false);
        assert_eq!(resolve(&[main.clone(), feature.clone()], Some("feature")), DoubleClick::Checkout("feature".into()));
        // "main ☁" (local and remote twin): check out the local one.
        assert_eq!(resolve(&[main.clone(), feature], Some("main")), DoubleClick::Checkout("main".into()));
        main.head = true;
        assert_eq!(resolve(&[main], Some("main")), DoubleClick::None);
    }
}
