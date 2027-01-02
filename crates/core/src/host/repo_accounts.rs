//! RepoAccounts.swift: which signed-in account a repository uses on each
//! server.
//!
//! A server can have several accounts (personal and work on github.com). For
//! each repository the app takes, in this order: the account picked for it,
//! saved as `git config cowork.<host>.account` in the repository; the account
//! named like the owner in a remote's URL (`alice` for `alice/app`, `origin`
//! first); the account added first on that server.

use std::collections::HashMap;

use super::account::HostAccount;
use super::ssh_key::ssh_host;
use crate::remote_links::RemoteLinks;

/// One server's accounts and the one this repository uses.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Choice {
    pub host: String,
    pub accounts: Vec<HostAccount>,
    pub current: HostAccount,
    /// Whether one of the repository's remotes is on this server.
    pub has_remote: bool,
}

impl Choice {
    pub fn shows_picker(&self) -> bool {
        self.has_remote && self.accounts.len() > 1
    }

    /// The accounts to try when the current one can't see the repository.
    /// None once the user picked one: then only that one counts.
    pub fn untried(&self, config: &str) -> Vec<HostAccount> {
        if picked(config, &self.host).is_some_and(|name| self.accounts.iter().any(|a| a.username.eq_ignore_ascii_case(name))) {
            return Vec::new();
        }
        self.accounts.iter().filter(|a| a.id() != self.current.id()).cloned().collect()
    }
}

/// Where a repository remembers its pick. Git ignores the key, so git in the
/// terminal is unaffected.
pub fn config_key(host: &str) -> String {
    format!("cowork.{host}.account")
}

/// The name picked for `host` in what CONFIG_PATTERN printed.
pub fn picked<'a>(config: &'a str, host: &str) -> Option<&'a str> {
    let key = config_key(host);
    config.lines().rev().filter_map(|l| l.split_once(' ')).find(|(k, _)| *k == key).map(|(_, name)| name)
}

/// For `git config --get-regexp`: everything `choices` needs, in one call.
pub const CONFIG_PATTERN: &str = r"^(cowork\..+\.account|remote\..+\.url)$";

/// One entry per server, in the order of `accounts`. `config` is what
/// `git config --get-regexp CONFIG_PATTERN` printed.
pub fn choices(accounts: &[HostAccount], config: &str) -> Vec<Choice> {
    let mut picks: HashMap<&str, &str> = HashMap::new();
    let mut remotes: Vec<(bool, RemoteLinks)> = Vec::new();
    let no_overrides = HashMap::new();
    for line in config.split(['\n', '\r']) {
        let Some((key, value)) = line.split_once(' ') else { continue };
        if let Some(host) = key.strip_prefix("cowork.").and_then(|k| k.strip_suffix(".account")) {
            picks.insert(host, value);
        } else if key.starts_with("cowork.") && key.ends_with(".account") {
            // "cowork.account": the two dots overlap; Swift reads an empty host.
            picks.insert("", value);
        } else if let Some(links) = RemoteLinks::new(value, &no_overrides) {
            remotes.push((key == "remote.origin.url", links));
        }
    }
    let origin_first: Vec<&RemoteLinks> =
        remotes.iter().filter(|r| r.0).chain(remotes.iter().filter(|r| !r.0)).map(|r| &r.1).collect();

    let mut hosts: Vec<&str> = Vec::new();
    for account in accounts {
        if !hosts.contains(&account.host.as_str()) {
            hosts.push(&account.host);
        }
    }
    hosts
        .into_iter()
        .map(|host| {
            let own: Vec<HostAccount> = accounts.iter().filter(|a| a.host == host).cloned().collect();
            let owners: Vec<&str> = origin_first
                .iter()
                .filter(|l| l.host.to_lowercase() == ssh_host(host))
                .filter_map(|l| l.path.split('/').find(|p| !p.is_empty()))
                .collect();
            let named = picks.get(host).copied().into_iter().chain(owners.iter().copied());
            let current = named
                .filter_map(|name| own.iter().find(|a| a.username.to_lowercase() == name.to_lowercase()))
                .next()
                .unwrap_or(&own[0])
                .clone();
            Choice { host: host.to_string(), current, has_remote: !owners.is_empty(), accounts: own }
        })
        .collect()
}

/// The account for a URL that isn't a remote yet (cloning).
pub fn account_for_url(url: &str, accounts: &[HostAccount]) -> Option<HostAccount> {
    choices(accounts, &format!("remote.origin.url {url}")).into_iter().find(|c| c.has_remote).map(|c| c.current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::account::AuthMethod;
    use crate::host::credentials::tests::{git, TempDir};
    use crate::remote_links::HostKind;

    fn account(name: &str, host: &str) -> HostAccount {
        HostAccount::new(host, HostKind::Github, name, AuthMethod::Token, None)
    }

    #[test]
    fn repo_uses_pick_then_owner_then_first_account() {
        let accounts = [account("Alice", "github.com"), account("work", "github.com")];
        let current = |config: &str| choices(&accounts, config).first().map(|c| c.current.username.clone());
        assert_eq!(current("").as_deref(), Some("Alice"));
        assert_eq!(current("remote.origin.url https://github.com/acme/app.git").as_deref(), Some("Alice"));
        assert_eq!(current("remote.origin.url git@github.com:WORK/app.git").as_deref(), Some("work"));
        // origin wins over other remotes, whatever the config's order.
        assert_eq!(current("remote.fork.url https://github.com/alice/app\nremote.origin.url https://github.com/work/app").as_deref(), Some("work"));
        // A pick beats the owner; a pick of an account that's gone doesn't count.
        assert_eq!(current("remote.origin.url https://github.com/work/app\ncowork.github.com.account Alice").as_deref(), Some("Alice"));
        assert_eq!(current("remote.origin.url https://github.com/work/app\ncowork.github.com.account gone").as_deref(), Some("work"));
        // A remote on another server says nothing about this one.
        assert_eq!(current("remote.origin.url https://gitlab.com/work/app").as_deref(), Some("Alice"));
        // Odd keys don't trip it up.
        assert_eq!(current("cowork.account x\ncowork.github.com.account work").as_deref(), Some("work"));
    }

    #[test]
    fn other_accounts_are_tried_until_one_is_picked() {
        let accounts = [account("alice", "github.com"), account("work", "github.com"), account("lab", "gitlab.com")];
        let others = |config: &str| choices(&accounts, config)[0].untried(config).into_iter().map(|a| a.username).collect::<Vec<_>>();
        assert_eq!(others("remote.origin.url git@github.com:acme/app.git"), ["work"]);
        assert!(others("remote.origin.url git@github.com:acme/app.git\ncowork.github.com.account Alice").is_empty());
        // A pick of an account that's gone doesn't count.
        assert_eq!(others("cowork.github.com.account gone"), ["work"]);
    }

    #[test]
    fn picker_only_for_servers_with_several_accounts_and_a_remote() {
        let accounts = [
            account("a", "github.com"),
            account("b", "github.com"),
            account("c", "gitlab.com"),
            account("d", "git.corp:8443"),
            account("e", "git.corp:8443"),
        ];
        let config = "remote.origin.url https://github.com/x/y\nremote.lab.url https://gitlab.com/x/y";
        let pickers: Vec<String> = choices(&accounts, config).into_iter().filter(Choice::shows_picker).map(|c| c.host).collect();
        assert_eq!(pickers, ["github.com"]);
        // Remote URLs carry no port in RemoteLinks; the account's host may.
        let corp = choices(&accounts, "remote.origin.url https://git.corp:8443/e/y");
        assert_eq!(corp.iter().find(|c| c.host == "git.corp:8443").map(|c| c.current.username.as_str()), Some("e"));
    }

    #[test]
    fn account_for_clone_url() {
        let accounts = [account("a", "github.com"), account("b", "github.com"), account("c", "gitlab.com")];
        let name = |url: &str| account_for_url(url, &accounts).map(|a| a.username);
        assert_eq!(name("https://github.com/b/app.git").as_deref(), Some("b"));
        assert_eq!(name("https://github.com/org/app.git").as_deref(), Some("a"));
        assert_eq!(name("git@gitlab.com:org/app.git").as_deref(), Some("c"));
        assert_eq!(name("https://example.org/org/app.git"), None);
        assert_eq!(name("/local/path"), None);
    }

    /// The Swift test matches the key against the pattern with a regex; here
    /// git itself does, which is what the app relies on.
    #[test]
    fn config_key_is_read_back_by_choices() {
        let dir = TempDir::new("acct");
        let key = config_key("git.corp:8443");
        git(&dir.path, &["init", "-q", "."], b"");
        git(&dir.path, &["config", &key, "b"], b"");
        git(&dir.path, &["config", "remote.origin.url", "https://github.com/x/y"], b"");
        let config = git(&dir.path, &["config", "--get-regexp", CONFIG_PATTERN], b"");
        assert!(config.contains(&format!("{key} b")), "{config}");
        assert!(config.contains("remote.origin.url https://github.com/x/y"), "{config}");

        let accounts = [account("a", "git.corp:8443"), account("b", "git.corp:8443")];
        assert_eq!(choices(&accounts, &config).first().map(|c| c.current.username.as_str()), Some("b"));
    }
}
