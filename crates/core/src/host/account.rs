//! HostAccount.swift: what git-cowork asks each kind of server for, the
//! signed-in accounts, and their tokens.
//!
//! The Mac stores accounts as JSON in its settings and tokens in the
//! Keychain; here both have a JSON form (`accounts_to_json`,
//! `TokenSet::to_json`) for whatever store the app uses.

use serde_json::{Map, Value, json};

use crate::remote_links::HostKind;
use crate::semantic_version::trim_spaces;

/// What git-cowork asks each kind of server for. One list per kind, used for
/// browser sign-in, the "create a token" link and the hints in Settings.
impl HostKind {
    /// Token scopes. GitHub needs `workflow` to push changes to
    /// .github/workflows; `read:org` lists org repos; `write:public_key` adds
    /// an SSH key. GitLab has no scope narrower than `api` that can add an
    /// SSH key (and creating merge requests needs it too). Gitea and Forgejo
    /// only take pasted tokens.
    pub fn scopes(self) -> &'static [&'static str] {
        match self {
            HostKind::Github => &["repo", "workflow", "read:org", "write:public_key"],
            HostKind::Gitlab => &["read_user", "api", "write_repository"],
            HostKind::Gitea => &["read:user", "write:repository"],
        }
    }

    /// The scope that lets the API add an SSH key; None where git-cowork
    /// can't add one (Gitea and Forgejo).
    pub fn ssh_key_scope(self) -> Option<&'static str> {
        match self {
            HostKind::Github => Some("write:public_key"),
            HostKind::Gitlab => Some("api"),
            HostKind::Gitea => None,
        }
    }

    /// GitHub and GitLab can take an SSH key through their API.
    pub fn can_add_ssh_key(self) -> bool {
        self.ssh_key_scope().is_some()
    }

    /// The public server of each kind, suggested when signing in.
    pub fn default_host(self) -> &'static str {
        match self {
            HostKind::Github => "github.com",
            HostKind::Gitlab => "gitlab.com",
            HostKind::Gitea => "codeberg.org",
        }
    }

    /// The Swift raw value: "github", "gitlab", "gitea".
    pub fn raw(self) -> &'static str {
        match self {
            HostKind::Github => "github",
            HostKind::Gitlab => "gitlab",
            HostKind::Gitea => "gitea",
        }
    }

    pub fn from_raw(s: &str) -> Option<Self> {
        match s {
            "github" => Some(HostKind::Github),
            "gitlab" => Some(HostKind::Gitlab),
            "gitea" => Some(HostKind::Gitea),
            _ => None,
        }
    }
}

/// How an account signed in (Swift `HostAccount.Method`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuthMethod {
    /// Browser sign-in.
    Oauth,
    /// Pasted personal access token.
    Token,
    /// The GitHub CLI's sign-in (Linux only): no token of its own, `gh`
    /// hands out its current one on every use (see `gh_cli`).
    GhCli,
}

impl AuthMethod {
    pub fn raw(self) -> &'static str {
        match self {
            AuthMethod::Oauth => "oauth",
            AuthMethod::Token => "token",
            AuthMethod::GhCli => "gh-cli",
        }
    }

    pub fn from_raw(s: &str) -> Option<Self> {
        match s {
            "oauth" => Some(AuthMethod::Oauth),
            "token" => Some(AuthMethod::Token),
            "gh-cli" => Some(AuthMethod::GhCli),
            _ => None,
        }
    }
}

/// A signed-in account on one host. A host can have several; `RepoAccounts`
/// says which one a repository uses. The token itself lives elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HostAccount {
    /// Lowercased, may include a port: "git.example.com:8443".
    pub host: String,
    pub kind: HostKind,
    pub username: String,
    pub method: AuthMethod,
    /// Private key made by "Create SSH Key…" and added to this account on
    /// the host. None when there is none (older saved accounts have no such
    /// field).
    pub ssh_key: Option<String>,
}

impl HostAccount {
    pub fn new(host: &str, kind: HostKind, username: &str, method: AuthMethod, ssh_key: Option<String>) -> Self {
        Self { host: host.to_lowercase(), kind, username: username.to_string(), method, ssh_key }
    }

    /// "user@host".
    pub fn id(&self) -> String {
        format!("{}@{}", self.username, self.host)
    }

    pub fn can_add_ssh_key(&self) -> bool {
        self.kind.can_add_ssh_key()
    }

    /// Username git sends over HTTPS. GitLab wants "oauth2" with OAuth
    /// tokens; everywhere else the account name works with the token as
    /// password.
    pub fn git_username(&self) -> &str {
        if self.kind == HostKind::Gitlab && self.method == AuthMethod::Oauth { "oauth2" } else { &self.username }
    }

    /// Accepts "github.com", "https://gitlab.example.com/",
    /// "Git.Example.com:8443". None for anything that isn't a plain host name
    /// (with optional port).
    pub fn normalize_host(input: &str) -> Option<String> {
        let mut s = trim_spaces(input).to_lowercase();
        for prefix in ["https://", "http://"] {
            if let Some(rest) = s.strip_prefix(prefix) {
                s = rest.to_string();
            }
        }
        while s.ends_with('/') {
            s.pop();
        }
        let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | ':');
        if s.is_empty() || !s.chars().all(allowed) || s.starts_with(['.', '-', ':']) {
            return None;
        }
        Some(s)
    }

    fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("host".into(), json!(self.host));
        m.insert("kind".into(), json!(self.kind.raw()));
        m.insert("username".into(), json!(self.username));
        m.insert("method".into(), json!(self.method.raw()));
        if let Some(key) = &self.ssh_key {
            m.insert("sshKey".into(), json!(key));
        }
        Value::Object(m)
    }

    fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        let ssh_key = match o.get("sshKey") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => return None,
        };
        Some(Self {
            host: o.get("host")?.as_str()?.to_string(),
            kind: HostKind::from_raw(o.get("kind")?.as_str()?)?,
            username: o.get("username")?.as_str()?.to_string(),
            method: AuthMethod::from_raw(o.get("method")?.as_str()?)?,
            ssh_key,
        })
    }
}

/// The list with `account` added, or updated if it's already there. Hosts
/// stay sorted. Within a host the order is the order of adding, so a new
/// account never takes over from the one repositories already use.
pub fn adding(accounts: &[HostAccount], account: HostAccount) -> Vec<HostAccount> {
    let mut list = accounts.to_vec();
    let id = account.id();
    if let Some(i) = list.iter().position(|a| a.id() == id) {
        list[i] = account;
    } else {
        let at = list.iter().rposition(|a| a.host <= account.host).map_or(0, |i| i + 1);
        list.insert(at, account);
    }
    list
}

/// JSON array of accounts, with the Mac's keys: host, kind, username,
/// method, sshKey (left out when there is none).
pub fn accounts_to_json(accounts: &[HostAccount]) -> String {
    Value::Array(accounts.iter().map(HostAccount::to_value).collect()).to_string()
}

/// Reads `accounts_to_json`. Entries it can't read are skipped; anything
/// that isn't a JSON array gives an empty list.
pub fn accounts_from_json(text: &str) -> Vec<HostAccount> {
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Array(items)) => items.iter().filter_map(HostAccount::from_value).collect(),
        _ => Vec::new(),
    }
}

/// An access token and, for hosts whose tokens expire (GitLab), how to
/// renew it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TokenSet {
    pub access: String,
    pub refresh: Option<String>,
    /// Unix seconds.
    pub expires_at: Option<i64>,
}

impl TokenSet {
    pub fn new(access: &str) -> Self {
        Self { access: access.to_string(), refresh: None, expires_at: None }
    }

    /// True when the token runs out within `margin` seconds (the Mac's
    /// default margin is 300).
    pub fn expires_soon(&self, now: i64, margin: i64) -> bool {
        self.expires_at.is_some_and(|at| at - now < margin)
    }

    /// `{"access": …, "refresh": …, "expiresAt": <unix seconds>}`, the
    /// optional keys left out when empty.
    pub fn to_json(&self) -> String {
        let mut m = Map::new();
        m.insert("access".into(), json!(self.access));
        if let Some(r) = &self.refresh {
            m.insert("refresh".into(), json!(r));
        }
        if let Some(at) = self.expires_at {
            m.insert("expiresAt".into(), json!(at));
        }
        Value::Object(m).to_string()
    }

    pub fn from_json(text: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(text).ok()?;
        let o = v.as_object()?;
        let refresh = match o.get("refresh") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_str()?.to_string()),
        };
        let expires_at = match o.get("expiresAt") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))?),
        };
        Some(Self { access: o.get("access")?.as_str()?.to_string(), refresh, expires_at })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_hosts() {
        assert_eq!(HostAccount::normalize_host("github.com").as_deref(), Some("github.com"));
        assert_eq!(HostAccount::normalize_host(" https://GitLab.Example.com/ ").as_deref(), Some("gitlab.example.com"));
        assert_eq!(HostAccount::normalize_host("git.example.com:8443").as_deref(), Some("git.example.com:8443"));
        assert_eq!(HostAccount::normalize_host(""), None);
        assert_eq!(HostAccount::normalize_host("evil.com/path"), None);
        assert_eq!(HostAccount::normalize_host("a.com\n[core]"), None);
        assert_eq!(HostAccount::normalize_host("a b.com"), None);
        // Line breaks aren't trimmed like spaces.
        assert_eq!(HostAccount::normalize_host("github.com\n"), None);
    }

    #[test]
    fn git_username() {
        assert_eq!(HostAccount::new("gitlab.com", HostKind::Gitlab, "anna", AuthMethod::Oauth, None).git_username(), "oauth2");
        assert_eq!(HostAccount::new("gitlab.com", HostKind::Gitlab, "anna", AuthMethod::Token, None).git_username(), "anna");
        assert_eq!(HostAccount::new("github.com", HostKind::Github, "octo", AuthMethod::Oauth, None).git_username(), "octo");
    }

    #[test]
    fn token_expiry() {
        let now = 1000;
        assert!(!TokenSet::new("a").expires_soon(now, 300));
        assert!(TokenSet { expires_at: Some(now + 60), ..TokenSet::new("a") }.expires_soon(now, 300));
        assert!(!TokenSet { expires_at: Some(now + 3600), ..TokenSet::new("a") }.expires_soon(now, 300));
    }

    fn account(name: &str, host: &str, key: Option<&str>) -> HostAccount {
        HostAccount::new(host, HostKind::Github, name, AuthMethod::Token, key.map(str::to_string))
    }

    #[test]
    fn adding_keeps_accounts_of_one_host_in_order_added() {
        let list = adding(&adding(&adding(&[], account("zed", "github.com", None)), account("anna", "codeberg.org", None)), account("bob", "github.com", None));
        let ids: Vec<String> = list.iter().map(HostAccount::id).collect();
        assert_eq!(ids, ["anna@codeberg.org", "zed@github.com", "bob@github.com"]);
        // Signing in again updates in place and stays the default.
        let again = adding(&list, account("zed", "github.com", Some("/k")));
        assert_eq!(again.iter().map(HostAccount::id).collect::<Vec<_>>(), ids);
        assert_eq!(again[1].ssh_key.as_deref(), Some("/k"));
    }

    /// `oldAccountsDecodeWithoutKey`, through the JSON form.
    #[test]
    fn old_accounts_decode_without_key() {
        let json = r#"[{"host":"github.com","kind":"github","username":"octo","method":"oauth"}]"#;
        let accounts = accounts_from_json(json);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].ssh_key, None);
        assert!(accounts[0].can_add_ssh_key());
        assert!(!HostAccount::new("codeberg.org", HostKind::Gitea, "a", AuthMethod::Token, None).can_add_ssh_key());
    }

    #[test]
    fn accounts_json_round_trip_skips_bad_entries() {
        let list = vec![
            account("a", "github.com", Some("/k")),
            HostAccount::new("gitlab.com", HostKind::Gitlab, "b", AuthMethod::Oauth, None),
            HostAccount::new("github.com", HostKind::Github, "c", AuthMethod::GhCli, None),
        ];
        assert_eq!(accounts_from_json(&accounts_to_json(&list)), list);
        let mixed = r#"[{"host":"x.org","kind":"svn","username":"a","method":"token"},
                        {"host":"c.org","kind":"gitea","username":"c","method":"token","sshKey":null}, 3]"#;
        assert_eq!(accounts_from_json(mixed), vec![HostAccount::new("c.org", HostKind::Gitea, "c", AuthMethod::Token, None)]);
        assert!(accounts_from_json("{}").is_empty());
        assert!(accounts_from_json("nope").is_empty());
    }

    #[test]
    fn token_set_json_round_trip() {
        let t = TokenSet { access: "a".into(), refresh: Some("r".into()), expires_at: Some(7200) };
        assert_eq!(TokenSet::from_json(&t.to_json()), Some(t));
        assert_eq!(TokenSet::from_json(&TokenSet::new("x").to_json()), Some(TokenSet::new("x")));
        assert_eq!(TokenSet::from_json(r#"{"refresh":"r"}"#), None);
    }

    #[test]
    fn kinds() {
        assert_eq!(HostKind::Github.default_host(), "github.com");
        assert!(HostKind::Gitlab.can_add_ssh_key() && !HostKind::Gitea.can_add_ssh_key());
        for k in [HostKind::Github, HostKind::Gitlab, HostKind::Gitea] {
            assert_eq!(HostKind::from_raw(k.raw()), Some(k));
        }
    }
}
