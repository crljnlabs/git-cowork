//! RepoModel.links(for:) and the menu items built on it (SidebarMenu's
//! pullLink/branchLink, the history menu's links): the host's web pages for
//! a remote. Without accounts (not ported), a pull request is always made on
//! the host's page. Self-hosted servers' kinds come from Settings.

use gpui_kit::*;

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
        let overrides = RemoteLinks::parse_overrides(&git_cowork_core::settings::current().host_overrides);
        RemoteLinks::new(url, &overrides)
    }

    /// pullLink: "Create Pull Request on github.com" for a branch other than the base.
    pub(super) fn pull_link_items(&self, branch: &str, remote: Option<&str>) -> Vec<MenuItem> {
        let Some(l) = self.links(remote) else { return Vec::new() };
        let base = self.base_branch_name();
        if branch == base {
            return Vec::new();
        }
        vec![browse_item(format!("Create {} on {}", l.pull_request_term(), l.host), l.new_pull_request_url(branch, Some(&base)))]
    }

    /// branchLink: "Open Branch on github.com".
    pub(super) fn branch_link_items(&self, branch: &str, remote: Option<&str>) -> Vec<MenuItem> {
        self.links(remote).map(|l| vec![browse_item(format!("Open Branch on {}", l.host), l.branch_url(branch))]).unwrap_or_default()
    }

    /// SidebarMenu.cowork(branch:): "Request Review…" and "Open Task CW-…"
    /// for each task linked to the branch.
    pub(super) fn branch_cowork_items(&self, branch: &str, request_title: &str) -> Vec<MenuItem> {
        let b = branch.to_string();
        let mut items = vec![MenuItem::new(request_title, move |this, window, cx| this.open_sheet(SheetKind::RequestReview { branch: b.clone() }, window, cx))];
        for t in self.cowork.snapshot.tasks.iter().filter(|t| git_cowork_core::names::linked_branch(t) == Some(branch)) {
            let id = t.id.clone();
            items.push(MenuItem::new(format!("Open Task {id}"), move |this, _, cx| this.show_task(&id, cx)));
        }
        items
    }
}
