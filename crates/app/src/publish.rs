//! Publish Repository (this app's own; the Mac app has none): a new, empty
//! repository on a signed-in account's server, added as a remote of a
//! local repository, which is then pushed there. Blocking: call these off
//! the main thread.

use git_cowork_core::i18n::trf;
use std::path::Path;
use std::sync::Mutex;

use git_cowork_core::host::create_repo::{self, CreateRepoResult, CreatedRepo, NewHostRepo, RepoOwner};
use git_cowork_core::host::{HostAccount, Request};
use git_cowork_core::run::GitError;

use crate::accounts;
use crate::net::Response;

/// The account's organizations (GitHub, Gitea) or groups (GitLab), without
/// the account itself.
pub fn owners(account: &HostAccount) -> Result<Vec<RepoOwner>, String> {
    let token = accounts::tokens(account)?.ok_or_else(|| accounts::no_token(&account.host))?.access;
    owners_with(account, &token, crate::net::send)
}

fn owners_with(account: &HostAccount, token: &str, send: impl Fn(&Request) -> Result<Response, String>) -> Result<Vec<RepoOwner>, String> {
    let h = account.host.as_str();
    let request = create_repo::owners_request(account.kind, h, token).ok_or_else(|| accounts::no_token(h))?;
    let r = send(&request).map_err(|e| trf("Couldn't reach %@: %@", &[&h, &e]))?;
    if r.status == 401 {
        return Err(accounts::token_rejected(h));
    }
    (200..300)
        .contains(&r.status)
        .then(|| create_repo::parse_owners(&r.body, account.kind))
        .flatten()
        .ok_or_else(|| git_cowork_core::host::error_message(&r.body).unwrap_or_else(|| format!("HTTP {}", r.status)))
}

/// Makes the repository on the account's server.
pub fn create(account: &HostAccount, owner: &RepoOwner, repo: &NewHostRepo) -> Result<CreatedRepo, String> {
    let token = accounts::tokens(account)?.ok_or_else(|| accounts::no_token(&account.host))?.access;
    create_with(account, &token, owner, repo, crate::net::send)
}

fn create_with(account: &HostAccount, token: &str, owner: &RepoOwner, repo: &NewHostRepo, send: impl Fn(&Request) -> Result<Response, String>) -> Result<CreatedRepo, String> {
    let h = account.host.as_str();
    let request = create_repo::create_repo_request(account.kind, h, token, owner, repo).ok_or_else(|| trf("%@ can't make a repository for %@.", &[&h, &owner.path]))?;
    let r = send(&request).map_err(|e| trf("Couldn't reach %@: %@", &[&h, &e]))?;
    match create_repo::parse_created_repo(r.status, &r.body, account.kind, h) {
        CreateRepoResult::Created(c) => Ok(c),
        CreateRepoResult::SignedOut => Err(accounts::token_rejected(h)),
        CreateRepoResult::Failed(m) => Err(m),
    }
}

pub enum Failure {
    /// The server refused or couldn't be reached: its own words.
    Server(String),
    Git(GitError),
}

/// Where Publish puts the new repository.
pub struct Target<'a> {
    pub root: &'a Path,
    pub account: &'a HostAccount,
    /// All signed-in accounts (for `link`).
    pub accounts: &'a [HostAccount],
    pub remote: &'a str,
    /// Pushed there, with upstream; None: nothing to push yet.
    pub branch: Option<&'a str>,
}

/// What an earlier try made, by account id.
pub type Made = Mutex<Option<(String, CreatedRepo)>>;

/// Publish: `create` the repository unless an earlier try with this
/// account made it already (its push failed, say), add it as the remote,
/// push the branch. A retry never makes a second repository on the server.
pub fn publish(t: &Target, made: &Made, create: impl FnOnce() -> Result<CreatedRepo, String>) -> Result<CreatedRepo, Failure> {
    let id = t.account.id();
    let earlier = made.lock().ok().and_then(|m| m.as_ref().filter(|(a, _)| *a == id).map(|(_, c)| c.clone()));
    let created = match earlier {
        Some(c) => c,
        None => {
            let c = create().map_err(Failure::Server)?;
            if let Ok(mut m) = made.lock() {
                *m = Some((id, c.clone()));
            }
            c
        }
    };
    link(t.root, t.remote, &created.repo.clone_url, t.account, t.accounts).map_err(Failure::Git)?;
    if let Some(b) = t.branch {
        git_cowork_core::remote::push_to(t.root, b, t.remote, b).map_err(Failure::Git)?;
    }
    Ok(created)
}

/// Adds `url` as `remote` (unless it is that already, from an earlier
/// try), and, when the server has several signed-in accounts, says which
/// one this repository uses, as Clone does, so the push gets its token.
pub fn link(root: &Path, remote: &str, url: &str, account: &HostAccount, accounts: &[HostAccount]) -> Result<(), GitError> {
    let current = git_cowork_core::run::text(root, &["remote", "get-url", "--", remote]);
    if current.trim() != url {
        git_cowork_core::refs::add_remote(root, remote, url)?;
    }
    if accounts.iter().filter(|a| a.host == account.host).count() > 1 {
        let key = git_cowork_core::host::repo_accounts::config_key(&account.host);
        git_cowork_core::log::run(root, &["config", "--", &key, &account.username], None)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use git_cowork_core::host::{AuthMethod, HostKind};
    use std::cell::RefCell;
    use std::process::Command;

    fn answer(status: u16, body: &str) -> Response {
        Response { status, headers: Vec::new(), body: body.as_bytes().to_vec() }
    }

    fn gitlab() -> HostAccount {
        HostAccount::new("git.example.com", HostKind::Gitlab, "anna", AuthMethod::Token, None)
    }

    #[test]
    fn creates_with_the_servers_answer() {
        let sent = RefCell::new(Vec::new());
        let send = |r: &Request| {
            sent.borrow_mut().push(r.clone());
            Ok(answer(201, r#"{"path":"app","path_with_namespace":"team/app","visibility":"private","http_url_to_repo":"https://git.example.com/team/app.git","web_url":"https://git.example.com/team/app"}"#))
        };
        let group = RepoOwner { path: "team".into(), group_id: Some(5), is_user: false };
        let repo = NewHostRepo { name: "app".into(), description: String::new(), private: true };
        let made = create_with(&gitlab(), "t", &group, &repo, send).unwrap();
        assert_eq!(made.repo.clone_url, "https://git.example.com/team/app.git");
        let sent = sent.into_inner();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].url, "https://git.example.com/api/v4/projects");
        assert!(sent[0].body_text().contains("\"namespace_id\":5"));
    }

    #[test]
    fn says_what_went_wrong() {
        let user = RepoOwner::user("anna");
        let repo = NewHostRepo { name: "app".into(), description: String::new(), private: true };
        let taken = |_: &Request| Ok(answer(400, r#"{"message":{"name":["has already been taken"]}}"#));
        assert_eq!(create_with(&gitlab(), "t", &user, &repo, taken).unwrap_err(), "name has already been taken");
        let signed_out = |_: &Request| Ok(answer(401, r#"{"message":"401 Unauthorized"}"#));
        assert!(create_with(&gitlab(), "t", &user, &repo, signed_out).unwrap_err().contains("git.example.com"));
        let offline = |_: &Request| Err("Couldn't connect to the server.".to_string());
        assert!(create_with(&gitlab(), "t", &user, &repo, offline).unwrap_err().contains("Couldn't connect"));
    }

    #[test]
    fn reads_owners() {
        let send = |_: &Request| Ok(answer(200, r#"[{"id":5,"full_path":"team"}]"#));
        assert_eq!(owners_with(&gitlab(), "t", send).unwrap(), [RepoOwner { path: "team".into(), group_id: Some(5), is_user: false }]);
        let refused = |_: &Request| Ok(answer(403, r#"{"error":"insufficient_scope"}"#));
        assert_eq!(owners_with(&gitlab(), "t", refused).unwrap_err(), "insufficient_scope");
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git").args(args).current_dir(dir).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    /// link + push against a bare repository standing in for the server.
    #[test]
    fn links_and_pushes() {
        let base = std::env::temp_dir().join(format!("gc-publish-{}-{:x}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos()));
        let (repo, server) = (base.join("repo"), base.join("server.git"));
        std::fs::create_dir_all(&repo).unwrap();
        git(&base, &["init", "-q", "--bare", "-b", "main", server.to_str().unwrap()]);
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "first"]);
        let url = server.to_str().unwrap();
        let a = gitlab();
        link(&repo, "origin", url, &a, std::slice::from_ref(&a)).unwrap();
        // An earlier try that added it already: fine, nothing changes.
        link(&repo, "origin", url, &a, std::slice::from_ref(&a)).unwrap();
        assert_eq!(git(&repo, &["remote", "get-url", "origin"]), url);
        // One account on the server: no account noted.
        assert!(Command::new("git").args(["config", "--get", "cowork.git.example.com.account"]).current_dir(&repo).output().unwrap().stdout.is_empty());
        git_cowork_core::remote::push_to(&repo, "main", "origin", "main").unwrap();
        assert_eq!(git(&server, &["rev-parse", "main"]), git(&repo, &["rev-parse", "main"]));
        assert_eq!(git(&repo, &["rev-parse", "--abbrev-ref", "main@{upstream}"]), "origin/main");

        // Two accounts on that server: this repository uses the one picked.
        let other = HostAccount::new("git.example.com", HostKind::Gitlab, "bob", AuthMethod::Token, None);
        link(&repo, "origin", url, &a, &[a.clone(), other]).unwrap();
        assert_eq!(git(&repo, &["config", "--get", "cowork.git.example.com.account"]), "anna");
        // A remote of that name with another URL: git says so.
        assert!(link(&repo, "origin", "https://elsewhere.example/x.git", &a, std::slice::from_ref(&a)).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A push that fails keeps what was made: the next try only adds and
    /// pushes, and asks the server for nothing.
    #[test]
    fn a_retry_never_makes_it_twice() {
        let base = std::env::temp_dir().join(format!("gc-publish-retry-{}-{:x}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos()));
        let (repo, server) = (base.join("repo"), base.join("server.git"));
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "first"]);
        let a = gitlab();
        let made_on_server = |url: &str| match create_repo::parse_created_repo(201, format!(r#"{{"path":"app","path_with_namespace":"anna/app","http_url_to_repo":"{url}"}}"#).as_bytes(), HostKind::Gitlab, "git.example.com") {
            // The app builds the URL from host and path; here it's a
            // bare repository on disk standing in for the server.
            CreateRepoResult::Created(mut c) => {
                c.repo.clone_url = url.to_string();
                c
            }
            _ => panic!("not made"),
        };
        let url = server.to_str().unwrap().to_string();
        let target = Target { root: &repo, account: &a, accounts: std::slice::from_ref(&a), remote: "origin", branch: Some("main") };
        let made = Made::default();
        let calls = std::cell::Cell::new(0);
        // The server "made" it, but nothing is there to push to yet.
        let first = publish(&target, &made, || {
            calls.set(calls.get() + 1);
            Ok(made_on_server(&url))
        });
        assert!(matches!(first, Err(Failure::Git(_))));
        assert_eq!(calls.get(), 1);
        git(&base, &["init", "-q", "--bare", "-b", "main", &url]);
        let second = publish(&target, &made, || {
            calls.set(calls.get() + 1);
            Err("made twice".into())
        });
        assert!(second.is_ok());
        assert_eq!(calls.get(), 1);
        assert_eq!(git(&server, &["rev-parse", "main"]), git(&repo, &["rev-parse", "main"]));
        // Another account: that's a new repository, so it asks again.
        let b = HostAccount::new("github.com", HostKind::Github, "anna", AuthMethod::Token, None);
        let other = Target { account: &b, accounts: std::slice::from_ref(&b), ..target };
        assert!(matches!(publish(&other, &made, || Err("no".into())), Err(Failure::Server(m)) if m == "no"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
