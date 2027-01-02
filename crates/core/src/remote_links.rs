//! RemoteLinks.swift: web links for a git remote on GitHub, GitLab and
//! Gitea/Forgejo (commit, branch, new pull/merge request, new release).

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HostKind {
    Github,
    Gitlab,
    /// Also Forgejo and Codeberg.
    Gitea,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteLinks {
    pub host: String,
    /// "org/repo" (GitLab may have subgroups: "group/sub/repo").
    pub path: String,
    pub kind: Option<HostKind>,
}

/// "C" in "C:/repos/x.git": a Windows drive, not a host.
fn is_drive(before_colon: &str) -> bool {
    before_colon.len() == 1 && before_colon.as_bytes()[0].is_ascii_alphabetic()
}

impl RemoteLinks {
    /// Parses ssh (`git@host:org/repo.git`, `ssh://git@host:22/org/repo.git`)
    /// and http(s) remote URLs. `overrides` maps host name → kind for
    /// self-hosted servers whose name doesn't give it away. None for a local path.
    pub fn new(remote_url: &str, overrides: &HashMap<String, HostKind>) -> Option<Self> {
        let s = remote_url.trim();
        let (mut host, mut path);
        let ssh = !s.contains("://") || s.starts_with("ssh://") || s.starts_with("git+ssh://");
        if let Some(i) = s.find("://") {
            let mut rest = &s[i + 3..];
            if let Some(at) = rest.find('@') {
                let user = &rest[..at];
                if user.chars().any(|c| c != '/') && !user.contains('/') {
                    rest = &rest[at + 1..];
                }
            }
            let slash = rest.find('/')?;
            host = rest[..slash].to_string();
            path = rest[slash + 1..].to_string();
            if let Some(c) = host.find(':') {
                host.truncate(c); // the port
            }
        } else if let Some(colon) = s.find(':').filter(|&c| !s.starts_with('/') && !s[..c].contains(['/', '\\']) && !is_drive(&s[..c])) {
            // scp-like: git@host:org/repo.git. As in git, not when a slash
            // comes before the colon or it follows a drive letter (C:/x):
            // those are local paths. The Mac checks only for a leading "/".
            let mut h = &s[..colon];
            if let Some(at) = h.find('@') {
                h = &h[at + 1..];
            }
            host = h.to_string();
            path = s[colon + 1..].to_string();
        } else {
            return None;
        }
        while path.ends_with('/') {
            path.pop();
        }
        if let Some(p) = path.strip_suffix(".git") {
            path = p.to_string();
        }
        let path = path.trim_start_matches('/').to_string();
        if ssh && let Some(real) = real_ssh_host(&host) {
            host = real;
        }
        if host.is_empty() || path.is_empty() {
            return None;
        }
        let kind = overrides.get(&host.to_lowercase()).copied().or_else(|| guess_kind(&host));
        Some(Self { host, path, kind })
    }

    pub fn web_base(&self) -> String {
        format!("https://{}/{}", self.host, self.path)
    }

    pub fn commit_url(&self, sha: &str) -> String {
        match self.kind {
            Some(HostKind::Gitlab) => format!("{}/-/commit/{sha}", self.web_base()),
            _ => format!("{}/commit/{sha}", self.web_base()),
        }
    }

    pub fn branch_url(&self, branch: &str) -> String {
        let b = escape(branch);
        match self.kind {
            Some(HostKind::Gitlab) => format!("{}/-/tree/{b}", self.web_base()),
            Some(HostKind::Gitea) => format!("{}/src/branch/{b}", self.web_base()),
            _ => format!("{}/tree/{b}", self.web_base()),
        }
    }

    /// The page with the open pull/merge requests.
    pub fn pulls_url(&self) -> String {
        let page = if self.kind == Some(HostKind::Gitlab) { "-/merge_requests" } else { "pulls" };
        format!("{}/{page}", self.web_base())
    }

    /// Page for opening a pull/merge request from `branch` into `base`.
    pub fn new_pull_request_url(&self, branch: &str, base: Option<&str>) -> String {
        let (w, b) = (self.web_base(), escape(branch));
        match self.kind {
            Some(HostKind::Gitlab) => {
                let mut s = format!("{w}/-/merge_requests/new?merge_request%5Bsource_branch%5D={b}");
                if let Some(base) = base {
                    s += &format!("&merge_request%5Btarget_branch%5D={}", escape(base));
                }
                s
            }
            Some(HostKind::Gitea) => format!("{w}/compare/{}...{b}", escape(base.unwrap_or("main"))),
            _ => match base {
                Some(base) => format!("{w}/compare/{}...{b}?expand=1", escape(base)),
                None => format!("{w}/compare/{b}?expand=1"),
            },
        }
    }

    /// The host's page for a new release of `tag`.
    pub fn new_release_url(&self, tag: &str) -> String {
        let t = escape(tag);
        match self.kind {
            Some(HostKind::Gitlab) => format!("{}/-/releases/new?tag_name={t}", self.web_base()),
            _ => format!("{}/releases/new?tag={t}", self.web_base()),
        }
    }

    pub fn pull_request_term(&self) -> &'static str {
        if self.kind == Some(HostKind::Gitlab) { "Merge Request" } else { "Pull Request" }
    }

    /// RepoModel.links(for:): a host's kind comes from Settings, else from a
    /// signed-in account on that host (a self-hosted server such as GitHub
    /// Enterprise at git.corp.com), else its name. `accounts` are (host, kind);
    /// a port on the account's host is dropped, as remote hosts have none.
    pub fn overrides_with_accounts<'a>(accounts: impl IntoIterator<Item = (&'a str, HostKind)>, settings: &str) -> HashMap<String, HostKind> {
        let mut out: HashMap<String, HostKind> = HashMap::new();
        for (host, kind) in accounts {
            let host = host.split(':').next().unwrap_or(host).to_lowercase();
            out.insert(host, kind);
        }
        out.extend(Self::parse_overrides(settings));
        out
    }

    /// Parses "git.example.com = gitlab" lines from settings.
    pub fn parse_overrides(text: &str) -> HashMap<String, HostKind> {
        let mut out = HashMap::new();
        for line in text.lines() {
            let Some((h, k)) = line.split_once('=') else { continue };
            let (h, k) = (h.trim().to_lowercase(), k.trim().to_lowercase());
            let kind = match k.as_str() {
                "github" => HostKind::Github,
                "gitlab" => HostKind::Gitlab,
                "gitea" | "forgejo" | "codeberg" => HostKind::Gitea,
                _ => continue,
            };
            if !h.is_empty() {
                out.insert(h, kind);
            }
        }
        out
    }

    /// Folder `git clone` makes for a URL: the repo path's last part without
    /// ".git" ("git@host:org/app.git" → "app"). Works for local paths too.
    pub fn clone_folder_name(url: &str) -> String {
        if let Some(l) = Self::new(url, &HashMap::new())
            && let Some(last) = l.path.rsplit('/').next()
        {
            return last.to_string();
        }
        let mut s = url.trim();
        while let Some(t) = s.strip_suffix('/') {
            s = t;
        }
        let s = s.strip_suffix(".git").unwrap_or(s);
        s.rsplit(['/', ':']).find(|p| !p.is_empty()).unwrap_or("").to_string()
    }
}

/// The server behind a name from ~/.ssh/config (`Host github-work` with
/// `HostName github.com`), as people with two accounts have them. Asks ssh
/// itself, once per name.
fn real_ssh_host(host: &str) -> Option<String> {
    static KNOWN: Mutex<BTreeMap<String, Option<String>>> = Mutex::new(BTreeMap::new());
    let plain = !host.starts_with('-') && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c));
    if !plain || matches!(host.to_lowercase().as_str(), "github.com" | "gitlab.com" | "codeberg.org") {
        return None;
    }
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(real) = known.get(host) {
        return real.clone();
    }
    let out = crate::run::program("ssh").args(["-G", "--", host]).stdin(std::process::Stdio::null()).output();
    let real = out.ok().and_then(|o| server_behind(host, &String::from_utf8_lossy(&o.stdout)));
    known.insert(host.to_string(), real.clone());
    real
}

/// `ssh -G`'s answer for `host`. A full name keeps standing for itself (its
/// HostName may be an address inside the network), unless it leads to one of
/// the public servers.
fn server_behind(host: &str, answer: &str) -> Option<String> {
    let real = answer.lines().find_map(|l| l.strip_prefix("hostname "))?.trim().to_lowercase();
    // Their SSH over port 443.
    let real = match real.as_str() {
        "ssh.github.com" => "github.com".to_string(),
        "altssh.gitlab.com" => "gitlab.com".to_string(),
        _ => real,
    };
    let public = matches!(real.as_str(), "github.com" | "gitlab.com" | "codeberg.org");
    (real != host.to_lowercase() && real.contains('.') && (public || !host.contains('.'))).then_some(real)
}

fn guess_kind(host: &str) -> Option<HostKind> {
    let h = host.to_lowercase();
    if h.contains("github") {
        Some(HostKind::Github)
    } else if h.contains("gitlab") {
        Some(HostKind::Gitlab)
    } else if h.contains("gitea") || h.contains("forgejo") || h.contains("codeberg") {
        Some(HostKind::Gitea)
    } else {
        None
    }
}

/// urlPathAllowed without "?#&=": "/" stays, so "feat/x" reads as a path.
fn escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        let keep = b.is_ascii_alphanumeric() || b"-._~/!$'()*+,;:@".contains(&b);
        if keep { out.push(b as char) } else { out += &format!("%{b:02X}") }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_the_ssh_config_stands_for_its_server() {
        let real = |host: &str, name: &str| super::server_behind(host, &format!("user git\nhostname {name}\nport 22\n"));
        assert_eq!(real("github-work", "github.com").as_deref(), Some("github.com"));
        assert_eq!(real("github.com-work", "ssh.github.com").as_deref(), Some("github.com"));
        assert_eq!(real("corp", "git.corp.com").as_deref(), Some("git.corp.com"));
        // No entry, and a server whose HostName is only its address.
        assert_eq!(real("github-work", "github-work"), None);
        assert_eq!(real("git.corp.com", "10.0.0.5"), None);
        assert_eq!(super::real_ssh_host("-oProxyCommand=x"), None);
    }

    #[test]
    fn local_paths_are_not_hosts() {
        let none = HashMap::new();
        for url in ["C:/Users/me/origin.git", "c:\\repos\\x.git", "./dir:with/colon", "../up:x", "/abs/path.git", "dir/sub:x"] {
            assert!(RemoteLinks::new(url, &none).is_none(), "{url}");
        }
        assert_eq!(RemoteLinks::new("git@github.com:org/repo.git", &none).map(|l| l.host), Some("github.com".to_string()));
    }

    #[test]
    fn parses_remote_urls() {
        let none = HashMap::new();
        let a = RemoteLinks::new("git@github.com:org/repo.git", &none).unwrap();
        assert_eq!((a.host.as_str(), a.path.as_str(), a.kind), ("github.com", "org/repo", Some(HostKind::Github)));

        let b = RemoteLinks::new("ssh://git@gitlab.example.com:2222/group/sub/repo.git", &none).unwrap();
        assert_eq!((b.host.as_str(), b.path.as_str(), b.kind), ("gitlab.example.com", "group/sub/repo", Some(HostKind::Gitlab)));
        assert_eq!(
            b.new_pull_request_url("feat/x", Some("main")),
            "https://gitlab.example.com/group/sub/repo/-/merge_requests/new?merge_request%5Bsource_branch%5D=feat/x&merge_request%5Btarget_branch%5D=main"
        );

        let o = HashMap::from([("git.company.io".to_string(), HostKind::Gitea)]);
        let c = RemoteLinks::new("https://user@git.company.io/team/app", &o).unwrap();
        assert_eq!((c.host.as_str(), c.kind), ("git.company.io", Some(HostKind::Gitea)));
        assert_eq!(c.branch_url("dev"), "https://git.company.io/team/app/src/branch/dev");

        assert_eq!(RemoteLinks::new("/local/path/repo.git", &none), None);
        assert_eq!(a.new_pull_request_url("a b", Some("main")), "https://github.com/org/repo/compare/main...a%20b?expand=1");
        assert_eq!(a.new_release_url("v1.0"), "https://github.com/org/repo/releases/new?tag=v1.0");
    }

    #[test]
    fn overrides() {
        let o = RemoteLinks::parse_overrides("git.a.com = gitlab\n bad line\nforge.b = forgejo");
        assert_eq!(o, HashMap::from([("git.a.com".to_string(), HostKind::Gitlab), ("forge.b".to_string(), HostKind::Gitea)]));
    }

    #[test]
    fn account_hosts_give_the_kind() {
        let accounts = [("git.corp.com", HostKind::Github), ("Code.Corp:8443", HostKind::Gitlab), ("both.corp", HostKind::Github)];
        let o = RemoteLinks::overrides_with_accounts(accounts, "both.corp = gitea");
        // GitHub Enterprise on a name that doesn't say so.
        let ghe = RemoteLinks::new("git@git.corp.com:team/app.git", &o).unwrap();
        assert_eq!(ghe.kind, Some(HostKind::Github));
        assert_eq!(RemoteLinks::new("https://code.corp/g/app", &o).unwrap().kind, Some(HostKind::Gitlab));
        // Settings win over an account.
        assert_eq!(RemoteLinks::new("https://both.corp/o/r", &o).unwrap().kind, Some(HostKind::Gitea));
        // Without an account the name decides, or nothing.
        assert_eq!(RemoteLinks::new("https://other.corp/o/r", &o).unwrap().kind, None);
        assert_eq!(crate::host::api::api_base(HostKind::Github, "git.corp.com"), "https://git.corp.com/api/v3");
    }

    #[test]
    fn clone_folder_names() {
        assert_eq!(RemoteLinks::clone_folder_name("git@github.com:org/repo.git"), "repo");
        assert_eq!(RemoteLinks::clone_folder_name("https://gitlab.com/a/b/tool/"), "tool");
        assert_eq!(RemoteLinks::clone_folder_name("/home/me/src/app.git"), "app");
        assert_eq!(RemoteLinks::clone_folder_name(""), "");
    }
}
