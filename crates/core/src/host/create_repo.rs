//! Publish Repository (this app's own; the Mac app has none): a new, empty
//! repository on the account's server, made through its API, for a local
//! repository to push to. GitHub (`POST /user/repos`, `/orgs/{org}/repos`),
//! GitLab (`POST /projects`, a group by `namespace_id`) and Gitea/Forgejo
//! (as GitHub, under /api/v1).

use serde_json::Map;
#[cfg(test)]
use serde_json::Value;

use super::api::{api_base, authorized, error_message, host_url, int, json, json_object, objects, percent_encode, string, Request};
use super::repos::{repo_from, HostRepo};
use crate::i18n::{tr, trf};
use crate::remote_links::HostKind;

/// Where the new repository goes: the account itself, or one of its
/// organizations (GitHub, Gitea) or groups (GitLab).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RepoOwner {
    /// "anna", "acme", "team/sub": shown, and the path on GitHub and Gitea.
    pub path: String,
    /// GitLab's group id (`namespace_id`); None for the account itself and
    /// on GitHub and Gitea.
    pub group_id: Option<i64>,
    /// The signed-in account itself.
    pub is_user: bool,
}

impl RepoOwner {
    pub fn user(username: &str) -> Self {
        Self { path: username.to_string(), group_id: None, is_user: true }
    }
}

/// The account's organizations (GitHub, Gitea) or the groups it can make
/// projects in (GitLab: Developer or more; a group may still ask for more).
/// One page of 100 (Gitea: 50), which is plenty for a menu.
pub fn owners_request(kind: HostKind, host: &str, token: &str) -> Option<Request> {
    let path = match kind {
        HostKind::Github => "/user/orgs?per_page=100",
        HostKind::Gitlab => "/groups?min_access_level=30&per_page=100",
        HostKind::Gitea => "/user/orgs?limit=50",
    };
    let url = host_url(host, api_base(kind, host) + path)?;
    Some(authorized(url, kind, token))
}

/// The organizations or groups of an `owners_request` answer, sorted by
/// path. None when it isn't a list.
pub fn parse_owners(data: &[u8], kind: HostKind) -> Option<Vec<RepoOwner>> {
    let v = json(data)?;
    let mut owners: Vec<RepoOwner> = objects(&v)?
        .into_iter()
        .filter_map(|o| {
            let (path, group_id) = match kind {
                HostKind::Github => (string(o, "login")?, None),
                // `username` is the older, now deprecated name of `name`.
                HostKind::Gitea => (string(o, "name").or_else(|| string(o, "username"))?, None),
                HostKind::Gitlab => (string(o, "full_path")?, Some(int(o.get("id"))?)),
            };
            (!path.is_empty()).then(|| RepoOwner { path: path.to_string(), group_id, is_user: false })
        })
        .collect();
    owners.sort_by_key(|o| o.path.to_lowercase());
    Some(owners)
}

/// What to make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewHostRepo {
    pub name: String,
    pub description: String,
    pub private: bool,
}

/// A name the hosts take as it is, from a folder name: spaces become "-",
/// and only letters, digits, ".", "_" and "-" stay (GitHub would replace
/// the rest itself; GitLab would refuse a path with them).
pub fn suggested_name(folder: &str) -> String {
    let mut out = String::new();
    for c in folder.trim().chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_') {
            out.push(c);
        } else if (c.is_whitespace() || c == '-') && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// Why `name` can't be a repository's name; None when it can.
pub fn name_problem(name: &str) -> Option<&'static str> {
    let n = name.trim();
    if n.is_empty() {
        return Some(tr("Enter a name."));
    }
    if n == "." || n == ".." || !n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) {
        return Some(tr("Use only letters, digits, - _ and . in the name."));
    }
    None
}

/// POST the new repository. Never with a README or other first commit: the
/// local repository's history goes there by the push that follows.
pub fn create_repo_request(kind: HostKind, host: &str, token: &str, owner: &RepoOwner, repo: &NewHostRepo) -> Option<Request> {
    let mut body = Map::new();
    body.insert("name".into(), repo.name.trim().into());
    let description = repo.description.trim();
    if !description.is_empty() {
        body.insert("description".into(), description.into());
    }
    let path = match kind {
        HostKind::Github | HostKind::Gitea => {
            body.insert("private".into(), repo.private.into());
            body.insert("auto_init".into(), false.into());
            if owner.is_user { "/user/repos".to_string() } else { format!("/orgs/{}/repos", percent_encode(&owner.path)) }
        }
        HostKind::Gitlab => {
            body.insert("visibility".into(), if repo.private { "private" } else { "public" }.into());
            body.insert("initialize_with_readme".into(), false.into());
            if !owner.is_user {
                body.insert("namespace_id".into(), owner.group_id?.into());
            }
            "/projects".to_string()
        }
    };
    let url = host_url(host, api_base(kind, host) + &path)?;
    Some(authorized(url, kind, token).post_json(body))
}

/// The repository the server made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedRepo {
    pub repo: HostRepo,
    /// Its page, when the answer has one (http or https only).
    pub page: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateRepoResult {
    Created(CreatedRepo),
    /// The token is no longer valid.
    SignedOut,
    Failed(String),
}

/// Reads the answer to `create_repo_request`. A taken name or a visibility
/// the server doesn't allow comes back as the server's own words.
pub fn parse_created_repo(status: u16, data: &[u8], kind: HostKind, host: &str) -> CreateRepoResult {
    match status {
        200..=299 => {
            let made = json_object(data).and_then(|o| {
                let repo = repo_from(&o, kind, host)?;
                let page = string(&o, if kind == HostKind::Gitlab { "web_url" } else { "html_url" }).and_then(super::api::web_url);
                Some(CreatedRepo { repo, page })
            });
            match made {
                Some(m) => CreateRepoResult::Created(m),
                None => CreateRepoResult::Failed(trf("%@ made the repository but didn't say where it is. Look for it on the website.", &[&host])),
            }
        }
        401 => CreateRepoResult::SignedOut,
        _ => {
            let why = error_message(data).filter(|m| !m.trim().is_empty()).unwrap_or_else(|| format!("HTTP {status}"));
            CreateRepoResult::Failed(match status {
                // No permission for that owner (GitHub answers 404 for an
                // organization the token can't create in), or the token
                // lacks a scope: say what it needs, the server's words first.
                403 | 404 => format!(
                    "{}\n{}",
                    trf("%@ didn't allow it: %@", &[&host, &why]),
                    trf("Check that the account may make repositories there, and that its token has %@.", &[&kind.scopes().join(", ")])
                ),
                _ => why,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(r: &Request) -> Value {
        serde_json::from_slice(r.body.as_deref().unwrap()).unwrap()
    }

    fn new(name: &str, private: bool) -> NewHostRepo {
        NewHostRepo { name: name.into(), description: String::new(), private }
    }

    #[test]
    fn owner_requests() {
        assert_eq!(owners_request(HostKind::Github, "github.com", "t").unwrap().url, "https://api.github.com/user/orgs?per_page=100");
        let gl = owners_request(HostKind::Gitlab, "git.example.com", "t").unwrap();
        assert_eq!(gl.url, "https://git.example.com/api/v4/groups?min_access_level=30&per_page=100");
        assert_eq!(gl.header("Authorization"), Some("Bearer t"));
        assert_eq!(owners_request(HostKind::Gitea, "codeberg.org", "t").unwrap().url, "https://codeberg.org/api/v1/user/orgs?limit=50");
        assert_eq!(owners_request(HostKind::Gitlab, "evil.com/x?", "t"), None);
    }

    #[test]
    fn parses_owners() {
        let gh = parse_owners(br#"[{"login":"zeta","id":2},{"login":"Acme","id":1},{"id":3}]"#, HostKind::Github).unwrap();
        assert_eq!(gh, [RepoOwner { path: "Acme".into(), group_id: None, is_user: false }, RepoOwner { path: "zeta".into(), group_id: None, is_user: false }]);
        let gl = parse_owners(br#"[{"id":7,"name":"Sub","path":"sub","full_path":"team/sub"},{"id":5,"full_path":"team"}]"#, HostKind::Gitlab).unwrap();
        assert_eq!(gl.iter().map(|o| (o.path.as_str(), o.group_id)).collect::<Vec<_>>(), [("team", Some(5)), ("team/sub", Some(7))]);
        let gitea = parse_owners(br#"[{"id":1,"name":"org","full_name":"The Org"},{"id":2,"username":"old"}]"#, HostKind::Gitea).unwrap();
        assert_eq!(gitea.iter().map(|o| o.path.as_str()).collect::<Vec<_>>(), ["old", "org"]);
        assert_eq!(parse_owners(br#"{"message":"Bad credentials"}"#, HostKind::Github), None);
        assert_eq!(parse_owners(b"[]", HostKind::Gitlab), Some(vec![]));
    }

    #[test]
    fn names() {
        assert_eq!(suggested_name("My Project"), "My-Project");
        assert_eq!(suggested_name(" a  b - c "), "a-b-c");
        assert_eq!(suggested_name("Übung (2)"), "bung-2");
        assert_eq!(suggested_name("git-cowork.rs"), "git-cowork.rs");
        assert_eq!(name_problem("app_1.x-y"), None);
        assert!(name_problem("").is_some());
        assert!(name_problem("a b").is_some());
        assert!(name_problem("a/b").is_some());
        assert!(name_problem("..").is_some());
    }

    #[test]
    fn github_requests() {
        let user = RepoOwner::user("anna");
        let r = create_repo_request(HostKind::Github, "github.com", "t1", &user, &NewHostRepo { name: " app ".into(), description: " A tool ".into(), private: true }).unwrap();
        assert_eq!((r.method, r.url.as_str()), ("POST", "https://api.github.com/user/repos"));
        assert_eq!(r.header("Authorization"), Some("Bearer t1"));
        assert_eq!(body(&r), serde_json::json!({"name": "app", "description": "A tool", "private": true, "auto_init": false}));

        let org = RepoOwner { path: "acme corp".into(), group_id: None, is_user: false };
        let r = create_repo_request(HostKind::Github, "ghe.corp", "t", &org, &new("app", false)).unwrap();
        assert_eq!(r.url, "https://ghe.corp/api/v3/orgs/acme%20corp/repos");
        assert_eq!(body(&r), serde_json::json!({"name": "app", "private": false, "auto_init": false}));
    }

    #[test]
    fn gitlab_requests() {
        let r = create_repo_request(HostKind::Gitlab, "git.example.com", "t", &RepoOwner::user("anna"), &new("app", true)).unwrap();
        assert_eq!((r.method, r.url.as_str()), ("POST", "https://git.example.com/api/v4/projects"));
        assert_eq!(body(&r), serde_json::json!({"name": "app", "visibility": "private", "initialize_with_readme": false}));

        let group = RepoOwner { path: "team/sub".into(), group_id: Some(7), is_user: false };
        let r = create_repo_request(HostKind::Gitlab, "git.example.com", "t", &group, &NewHostRepo { name: "app".into(), description: "x".into(), private: false }).unwrap();
        assert_eq!(body(&r), serde_json::json!({"name": "app", "description": "x", "visibility": "public", "initialize_with_readme": false, "namespace_id": 7}));
        // A group without its id can't be addressed.
        let no_id = RepoOwner { path: "team".into(), group_id: None, is_user: false };
        assert_eq!(create_repo_request(HostKind::Gitlab, "git.example.com", "t", &no_id, &new("app", true)), None);
    }

    #[test]
    fn gitea_requests() {
        let r = create_repo_request(HostKind::Gitea, "codeberg.org", "t", &RepoOwner::user("anna"), &new("app", true)).unwrap();
        assert_eq!(r.url, "https://codeberg.org/api/v1/user/repos");
        assert_eq!(r.header("Authorization"), Some("token t"));
        let org = RepoOwner { path: "org".into(), group_id: None, is_user: false };
        assert_eq!(create_repo_request(HostKind::Gitea, "codeberg.org", "t", &org, &new("app", true)).unwrap().url, "https://codeberg.org/api/v1/orgs/org/repos");
    }

    #[test]
    fn parses_created_repos() {
        let gh = br#"{"name":"app","full_name":"anna/app","private":true,"clone_url":"https://github.com/anna/app.git",
            "ssh_url":"git@github.com:anna/app.git","html_url":"https://github.com/anna/app","pushed_at":null}"#;
        match parse_created_repo(201, gh, HostKind::Github, "github.com") {
            CreateRepoResult::Created(c) => {
                assert_eq!(c.repo.full_path, "anna/app");
                assert_eq!(c.repo.clone_url, "https://github.com/anna/app.git");
                assert!(c.repo.is_private);
                assert_eq!(c.page.as_deref(), Some("https://github.com/anna/app"));
            }
            other => panic!("{other:?}"),
        }
        let gl = br#"{"id":42,"path":"app","path_with_namespace":"team/app","visibility":"private",
            "http_url_to_repo":"https://git.example.com/team/app.git","ssh_url_to_repo":"git@git.example.com:team/app.git",
            "web_url":"https://git.example.com/team/app"}"#;
        match parse_created_repo(201, gl, HostKind::Gitlab, "git.example.com") {
            CreateRepoResult::Created(c) => {
                assert_eq!(c.repo.clone_url, "https://git.example.com/team/app.git");
                assert_eq!(c.page.as_deref(), Some("https://git.example.com/team/app"));
            }
            other => panic!("{other:?}"),
        }
        // A page link that isn't http(s) is dropped.
        let odd = br#"{"full_name":"a/b","clone_url":"https://codeberg.org/a/b.git","html_url":"javascript:x"}"#;
        assert!(matches!(parse_created_repo(201, odd, HostKind::Gitea, "codeberg.org"), CreateRepoResult::Created(CreatedRepo { page: None, .. })));
        assert!(matches!(parse_created_repo(201, b"{}", HostKind::Github, "github.com"), CreateRepoResult::Failed(_)));
    }

    #[test]
    fn reads_refusals() {
        let gh_taken = br#"{"message":"Repository creation failed.","errors":[{"resource":"Repository","code":"custom","field":"name","message":"name already exists on this account"}]}"#;
        assert_eq!(parse_created_repo(422, gh_taken, HostKind::Github, "github.com"), CreateRepoResult::Failed("name already exists on this account".into()));
        let gl_taken = br#"{"message":{"name":["has already been taken"],"path":["has already been taken"]}}"#;
        assert_eq!(parse_created_repo(400, gl_taken, HostKind::Gitlab, "git.example.com"), CreateRepoResult::Failed("name has already been taken; path has already been taken".into()));
        let gl_public = br#"{"message":{"visibility_level":["public has been restricted by your GitLab administrator"]}}"#;
        assert_eq!(
            parse_created_repo(400, gl_public, HostKind::Gitlab, "git.example.com"),
            CreateRepoResult::Failed("visibility_level public has been restricted by your GitLab administrator".into())
        );
        assert_eq!(parse_created_repo(409, br#"{"message":"The repository with the same name already exists."}"#, HostKind::Gitea, "codeberg.org"), CreateRepoResult::Failed("The repository with the same name already exists.".into()));
        assert_eq!(parse_created_repo(401, br#"{"message":"Bad credentials"}"#, HostKind::Github, "github.com"), CreateRepoResult::SignedOut);
        match parse_created_repo(404, br#"{"message":"Not Found"}"#, HostKind::Github, "github.com") {
            CreateRepoResult::Failed(m) => assert!(m.contains("Not Found") && m.contains("github.com") && m.contains("repo, workflow, read:org")),
            other => panic!("{other:?}"),
        }
        assert_eq!(parse_created_repo(500, b"oops", HostKind::Github, "github.com"), CreateRepoResult::Failed("HTTP 500".into()));
    }
}
