//! RepoModel.links(for:) and the menu items built on it (SidebarMenu's
//! pullLink/branchLink, the history menu's links): the host's web pages for
//! a remote. Without accounts (not ported), a pull request is always made on
//! the host's page. Self-hosted servers' kinds come from Settings.

use git_cowork_core::i18n::{tr, trf};
use gpui_kit::*;

use git_cowork_core::host::HostPull;
use git_cowork_core::remote_links::RemoteLinks;

use super::HistoryView;
use super::menu::MenuItem;
use super::sheets::SheetKind;
use crate::external;

pub(super) fn browse_item(title: String, url: String) -> MenuItem {
    MenuItem::new(title, move |_, _, _| {
        let _ = external::open(&url);
    })
}

pub(super) fn copy_link_item(title: String, url: String) -> MenuItem {
    MenuItem::new(title, move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url)))
}

impl HistoryView {
    /// Web links for a remote (the default remote for None).
    pub(super) fn links(&self, remote: Option<&str>) -> Option<RemoteLinks> {
        let name = remote.map(str::to_string).or_else(|| self.default_remote())?;
        let url = self.repo.remote_urls.iter().find(|(n, _)| *n == name).map(|(_, u)| u)?;
        let accounts = crate::accounts::all();
        let overrides = RemoteLinks::overrides_with_accounts(
            accounts.iter().map(|a| (a.host.as_str(), a.kind)),
            &git_cowork_core::settings::current().host_overrides,
        );
        RemoteLinks::new(url, &overrides)
    }

    /// RepoModel.pull(forBranch:): the branch's open pull request, not one from a fork.
    pub(super) fn menu_pull(&self, branch: &str) -> Option<&HostPull> {
        self.host_menu.pulls.iter().find(|p| !p.is_from_fork && p.branch == branch)
    }

    /// RepoModel.canCreatePull(remote:): signed in, and the remote the pull
    /// requests are read from.
    fn can_create_pull(&self, remote: Option<&str>) -> bool {
        self.host_menu.can_create && (remote.is_none() || remote.map(str::to_string) == self.default_remote())
    }

    /// pullLink: the branch's pull request, creating one in the app when
    /// signed in, else on the host's page. Nothing for the base branch.
    pub(super) fn pull_link_items(&self, branch: &str, remote: Option<&str>) -> Vec<MenuItem> {
        let Some(l) = self.links(remote) else { return Vec::new() };
        let term = l.pull_request_term();
        let on_default = remote.is_none() || remote.map(str::to_string) == self.default_remote();
        if on_default && let Some(pull) = self.menu_pull(branch) {
            let open = pull.web_url.clone().map(|u| browse_item(trf("Open %@ #%lld on %@", &[&term, &pull.number, &l.host]), u));
            return self.merge_item(pull, trf("Merge %@ #%lld…", &[&term, &pull.number])).into_iter().chain(open).collect();
        }
        let base = self.base_branch_name();
        if branch == base {
            return Vec::new();
        }
        if self.can_create_pull(remote) {
            return vec![self.create_pull_item(branch, term)];
        }
        vec![browse_item(trf("Create %@ on %@", &[&term, &l.host]), l.new_pull_request_url(branch, Some(&base)))]
    }

    /// This app's own: merge the pull request here, on GitHub and signed in.
    fn merge_item(&self, pull: &HostPull, title: String) -> Option<MenuItem> {
        let number = pull.number;
        self.host_menu.can_merge.then(|| MenuItem::new(title, move |this, window, cx| this.open_sheet(SheetKind::MergePull { number }, window, cx)))
    }

    fn create_pull_item(&self, branch: &str, term: &str) -> MenuItem {
        let b = branch.to_string();
        MenuItem::new(trf("Create %@…", &[&term]), move |this, window, cx| this.open_sheet(SheetKind::CreatePull { branch: b.clone() }, window, cx))
    }

    /// The checked-out branch's pull request: its page, or a new one.
    pub(super) fn branch_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(branch) = self.repo.status.branch.clone() else { return };
        let Some(l) = self.links(None) else { return };
        if let Some(url) = self.menu_pull(&branch).and_then(|p| p.web_url.clone()) {
            let _ = crate::external::open(&url);
        } else if branch == self.base_branch_name() {
            // Nothing to ask for: the list of all of them.
            let _ = crate::external::open(&l.pulls_url());
        } else if self.can_create_pull(None) {
            self.open_sheet(SheetKind::CreatePull { branch }, window, cx);
        } else {
            let _ = crate::external::open(&l.new_pull_request_url(&branch, Some(&self.base_branch_name())));
        }
    }

    /// The history menu's pull request item: open it, or create one in the app.
    pub(super) fn history_pull_items(&self, branch: &str) -> Vec<MenuItem> {
        let Some(l) = self.links(None) else { return Vec::new() };
        let term = l.pull_request_term();
        if let Some(pull) = self.menu_pull(branch) {
            let open = pull.web_url.clone().map(|u| browse_item(trf("Open %@ #%lld on %@", &[&term, &pull.number, &l.host]), u));
            return self.merge_item(pull, trf("Merge %@ #%lld…", &[&term, &pull.number])).into_iter().chain(open).collect();
        }
        if branch != self.base_branch_name() && self.can_create_pull(None) {
            return vec![self.create_pull_item(branch, term)];
        }
        Vec::new()
    }

    /// "Copy Link to Pull Request #12".
    pub(super) fn copy_pull_items(&self, branch: &str) -> Vec<MenuItem> {
        let Some(l) = self.links(None) else { return Vec::new() };
        let Some(pull) = self.menu_pull(branch) else { return Vec::new() };
        pull.web_url.clone().map(|u| vec![copy_link_item(trf("Copy Link to %@ #%lld", &[&l.pull_request_term(), &pull.number]), u)]).unwrap_or_default()
    }

    /// SidebarMenu.pullMenu: merge it (this app's own), open it, check out or open its branch, copy its link.
    pub(super) fn sidebar_pull_menu(&self, number: i64) -> Vec<MenuItem> {
        let Some(pull) = self.host_menu.pulls.iter().find(|p| p.number == number).cloned() else { return Vec::new() };
        let Some(l) = self.links(None) else { return Vec::new() };
        let mut first: Vec<MenuItem> = self.merge_item(&pull, tr("Merge…").into()).into_iter().collect();
        if let Some(u) = pull.web_url.clone() {
            first.push(browse_item(trf("Open on %@", &[&l.host]), u));
        }
        // Only by a ref that exists: the name comes from the host.
        if !pull.is_from_fork {
            let b = pull.branch.clone();
            if let Some(wt) = self.repo.worktrees.iter().find(|w| w.holds(b.as_str()) && w.path != self.repo.path) {
                let path = wt.path.clone();
                first.push(MenuItem::new(trf("Open Worktree for %@", &[&b]), move |this, _, cx| this.open_worktree_here(path.clone(), cx)));
            } else if self.repo.locals.contains(&b) {
                if self.repo.status.branch.as_deref() != Some(b.as_str()) {
                    let n = b.clone();
                    first.push(MenuItem::new(trf("Checkout %@", &[&b]), move |this, window, cx| this.checkout_local(n.clone(), window, cx)));
                }
            } else if let Some(r) = self.repo.remotes.iter().find(|r| git_cowork_core::names::split_remote(r, &self.repo.remote_names).is_some_and(|(_, n)| n == b)) {
                let r = r.clone();
                first.push(MenuItem::new(trf("Checkout %@", &[&b]), move |this, window, cx| this.checkout_remote(r.clone(), window, cx)));
            }
        }
        let mut copy = Vec::new();
        if let Some(u) = pull.web_url {
            copy.push(copy_link_item(tr("Copy Link").into(), u));
        }
        super::menu::sections(vec![first, copy])
    }

    /// branchLink: "Open Branch on github.com".
    pub(super) fn branch_link_items(&self, branch: &str, remote: Option<&str>) -> Vec<MenuItem> {
        self.links(remote).map(|l| vec![browse_item(trf("Open Branch on %@", &[&l.host]), l.branch_url(branch))]).unwrap_or_default()
    }

    /// SidebarMenu.cowork(branch:): "Request Review…" and "Open Task CW-…"
    /// for each task linked to the branch.
    pub(super) fn branch_cowork_items(&self, branch: &str, request_title: &str) -> Vec<MenuItem> {
        let b = branch.to_string();
        let mut items = vec![MenuItem::new(request_title, move |this, window, cx| this.open_sheet(SheetKind::RequestReview { branch: b.clone() }, window, cx))];
        for t in self.cowork.snapshot.tasks.iter().filter(|t| git_cowork_core::names::linked_branch(t) == Some(branch)) {
            let id = t.id.clone();
            items.push(MenuItem::new(trf("Open Task %@", &[&id]), move |this, _, cx| this.show_task(&id, cx)));
        }
        items
    }
}
