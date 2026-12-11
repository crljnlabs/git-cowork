//! HostRepos.swift: listing the account's repos, newest activity first: the
//! user's own, the ones shared with them, and their orgs' or groups' repos.

use serde_json::{Map, Value};

use super::api::{api_base, authorized, host_url, json, objects, string, Request, UrlParts};
use crate::cowork::date::Date;
use crate::remote_links::HostKind;
use crate::semantic_version::trim_spaces;

/// A repository the signed-in account can clone, from the host's API.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HostRepo {
    /// "repo"
    pub name: String,
    /// "org/repo", or "group/sub/repo" on GitLab.
    pub full_path: String,
    /// Always https://.
    pub clone_url: String,
    pub is_private: bool,
    /// Unix seconds.
    pub updated_at: Option<i64>,
}

impl HostRepo {
    pub fn id(&self) -> &str {
        &self.full_path
    }

    /// Case-insensitive match on the full path ("org/repo"). Empty matches all.
    pub fn matches(&self, query: &str) -> bool {
        let q = trim_spaces(query);
        q.is_empty() || self.full_path.to_lowercase().contains(&q.to_lowercase())
    }
}

/// Most pages the repo list follows (GitHub/GitLab: 100 per page, Gitea: 50).
pub const MAX_REPO_PAGES: usize = 10;

/// First page of the account's repos.
pub fn repos_request(kind: HostKind, host: &str, token: &str) -> Option<Request> {
    let path = match kind {
        HostKind::Github => "/user/repos?per_page=100&sort=pushed",
        HostKind::Gitlab => "/projects?membership=true&order_by=last_activity_at&per_page=100",
        HostKind::Gitea => "/user/repos?limit=50",
    };
    let url = host_url(host, api_base(kind, host) + path)?;
    Some(authorized(url, kind, token))
}

/// A later page, from the `next` link of the previous response. None when
/// the link points anywhere but this host's API, so the token stays there.
pub fn next_page_request(link_header: Option<&str>, kind: HostKind, host: &str, token: &str) -> Option<Request> {
    let next_url = next_page_url(link_header)?;
    let next = UrlParts::parse(&next_url)?;
    let base = UrlParts::parse(&host_url(host, api_base(kind, host))?)?;
    let same = next.scheme == "https" && next.host == base.host && next.port == base.port && next.path.starts_with(&base.path);
    same.then(|| authorized(next_url, kind, token))
}

/// The `rel="next"` URL of an RFC 8288 Link header, as GitHub, GitLab and
/// Gitea send it:
/// `<https://api.github.com/user/repos?page=2>; rel="next", <…>; rel="last"`.
pub fn next_page_url(link_header: Option<&str>) -> Option<String> {
    for part in link_header?.split(',').filter(|p| !p.is_empty()) {
        let mut pieces = part.split(';').filter(|p| !p.is_empty()).map(trim_spaces);
        let Some(target) = pieces.next() else { continue };
        let Some(url) = target.strip_prefix('<').and_then(|t| t.strip_suffix('>')) else { continue };
        let is_next = pieces.any(|param| {
            let p = param.replace(' ', "").to_lowercase();
            p == "rel=\"next\"" || p == "rel=next"
        });
        if is_next {
            return UrlParts::parse(url).map(|_| url.to_string());
        }
    }
    None
}

/// Repos in one page of a listing. None when the response isn't a list (an
/// error object, say). Entries without a usable path are skipped.
pub fn parse_repos(data: &[u8], kind: HostKind, host: &str) -> Option<Vec<HostRepo>> {
    let v = json(data)?;
    Some(objects(&v)?.into_iter().filter_map(|o| repo_from(o, kind, host)).collect())
}

pub(crate) fn repo_from(obj: &Map<String, Value>, kind: HostKind, host: &str) -> Option<HostRepo> {
    let (full_path, name, clone_url, is_private, updated);
    match kind {
        HostKind::Github | HostKind::Gitea => {
            full_path = string(obj, "full_name");
            name = string(obj, "name");
            clone_url = string(obj, "clone_url");
            is_private = obj.get("private").and_then(Value::as_bool).unwrap_or(false);
            updated = string(obj, "pushed_at").or_else(|| string(obj, "updated_at"));
        }
        HostKind::Gitlab => {
            full_path = string(obj, "path_with_namespace");
            name = string(obj, "path");
            clone_url = string(obj, "http_url_to_repo");
            is_private = string(obj, "visibility").is_none_or(|v| v != "public");
            updated = string(obj, "last_activity_at");
        }
    }
    let full_path = full_path.filter(|p| !p.is_empty())?;
    // Use the server's HTTPS URL; build one if it gave http:// or nothing,
    // so git finds the token stored for https://<host>.
    let url = clone_url
        .filter(|u| u.to_lowercase().starts_with("https://"))
        .map(str::to_string)
        .unwrap_or_else(|| format!("https://{host}/{full_path}.git"));
    let short_name = name
        .filter(|n| !n.is_empty())
        .or_else(|| full_path.split('/').rfind(|p| !p.is_empty()))
        .unwrap_or(full_path);
    Some(HostRepo {
        name: short_name.to_string(),
        full_path: full_path.to_string(),
        clone_url: url,
        is_private,
        updated_at: updated.and_then(parse_date),
    })
}

/// ISO 8601 with or without fractional seconds ("2024-05-01T10:00:00Z",
/// "2024-05-01T10:00:00.123+02:00"), as Unix seconds (fractions dropped).
pub fn parse_date(s: &str) -> Option<i64> {
    // Take out ".123" after the seconds; the rest is the strict internet
    // date-time `Date::parse_iso` reads.
    let whole = match s.get(19..) {
        Some(rest) if rest.starts_with('.') => {
            let digits = rest[1..].bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return None;
            }
            format!("{}{}", &s[..19], &rest[1 + digits..])
        }
        _ => s.to_string(),
    };
    Date::parse_iso(&whole).map(|d| d.unix().floor() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_page_requests() {
        let gh = repos_request(HostKind::Github, "github.com", "t1").unwrap();
        assert_eq!(gh.url, "https://api.github.com/user/repos?per_page=100&sort=pushed");
        assert_eq!(gh.header("Authorization"), Some("Bearer t1"));
        assert_eq!(gh.header("Accept"), Some("application/vnd.github+json"));

        let gl = repos_request(HostKind::Gitlab, "gitlab.example.com", "t2").unwrap();
        assert_eq!(gl.url, "https://gitlab.example.com/api/v4/projects?membership=true&order_by=last_activity_at&per_page=100");
        assert_eq!(gl.header("Authorization"), Some("Bearer t2"));

        let gitea = repos_request(HostKind::Gitea, "codeberg.org", "t3").unwrap();
        assert_eq!(gitea.url, "https://codeberg.org/api/v1/user/repos?limit=50");
        assert_eq!(gitea.header("Authorization"), Some("token t3"));
    }

    #[test]
    fn reads_next_link() {
        let header = r#"<https://api.github.com/user/repos?per_page=100&page=2>; rel="next", <https://api.github.com/user/repos?per_page=100&page=5>; rel="last""#;
        assert_eq!(next_page_url(Some(header)).as_deref(), Some("https://api.github.com/user/repos?per_page=100&page=2"));
        let last_page = r#"<https://api.github.com/user/repos?page=1>; rel="first", <https://api.github.com/user/repos?page=4>; rel="prev""#;
        assert_eq!(next_page_url(Some(last_page)), None);
        assert_eq!(next_page_url(None), None);
        assert_eq!(next_page_url(Some("")), None);
        // GitLab puts rel first-ish and spaces differently.
        assert_eq!(
            next_page_url(Some("<https://gitlab.com/api/v4/projects?page=3>; rel=next")).as_deref(),
            Some("https://gitlab.com/api/v4/projects?page=3")
        );
    }

    #[test]
    fn next_page_stays_on_the_host_api() {
        let next = |url: &str, kind, host: &str| next_page_request(Some(&format!("<{url}>; rel=\"next\"")), kind, host, "t");
        let gh = |url: &str| next(url, HostKind::Github, "github.com");
        let ok = gh("https://api.github.com/user/repos?page=2").unwrap();
        assert_eq!(ok.header("Authorization"), Some("Bearer t"));
        assert_eq!(gh("https://evil.example/user/repos?page=2"), None);
        assert_eq!(gh("http://api.github.com/user/repos?page=2"), None);
        assert_eq!(gh("https://api.github.com.evil.example/user/repos"), None);
        assert_eq!(gh("https://api.github.com@evil.example/user/repos"), None);
        assert!(next("https://git.corp:8443/api/v4/projects?page=2", HostKind::Gitlab, "git.corp:8443").is_some());
        assert_eq!(next("https://git.corp/api/v4/projects?page=2", HostKind::Gitlab, "git.corp:8443"), None);
        assert_eq!(next("https://git.corp/other/projects?page=2", HostKind::Gitlab, "git.corp"), None);
    }

    #[test]
    fn parses_git_hub_repos() {
        let json = br#"
        [{"name":"app","full_name":"octo/app","clone_url":"https://github.com/octo/app.git",
          "private":true,"pushed_at":"2026-10-01T12:00:00Z","updated_at":"2025-01-01T00:00:00Z"},
         {"name":"lib","full_name":"acme/lib","clone_url":"https://github.com/acme/lib.git",
          "private":false,"pushed_at":null,"updated_at":"2026-09-01T08:30:00Z"}]
        "#;
        let repos = parse_repos(json, HostKind::Github, "github.com").unwrap();
        assert_eq!(repos.len(), 2);
        assert_eq!(
            repos[0],
            HostRepo {
                name: "app".into(),
                full_path: "octo/app".into(),
                clone_url: "https://github.com/octo/app.git".into(),
                is_private: true,
                updated_at: Some(1_790_856_000),
            }
        );
        assert!(!repos[1].is_private);
        assert_eq!(repos[1].updated_at, parse_date("2026-09-01T08:30:00Z"));
    }

    #[test]
    fn parses_git_lab_projects() {
        let json = br#"
        [{"path":"web","name":"Web App","path_with_namespace":"team/sub/web",
          "http_url_to_repo":"https://gitlab.example.com/team/sub/web.git","visibility":"internal",
          "last_activity_at":"2026-10-02T09:15:30.123+02:00"},
         {"path":"docs","name":"Docs","path_with_namespace":"anna/docs",
          "http_url_to_repo":"http://gitlab.example.com/anna/docs.git","visibility":"public",
          "last_activity_at":"2026-10-01T00:00:00Z"}]
        "#;
        let repos = parse_repos(json, HostKind::Gitlab, "gitlab.example.com").unwrap();
        assert_eq!(repos.iter().map(|r| r.full_path.as_str()).collect::<Vec<_>>(), ["team/sub/web", "anna/docs"]);
        assert_eq!(repos[0].name, "web");
        assert!(repos[0].is_private);
        assert!(repos[0].updated_at.is_some());
        assert!(!repos[1].is_private);
        // An http:// URL from the server becomes https, so the signed-in token applies.
        assert_eq!(repos[1].clone_url, "https://gitlab.example.com/anna/docs.git");
    }

    #[test]
    fn parses_gitea_repos() {
        let json = br#"[{"name":"tool","full_name":"org/tool","clone_url":"https://codeberg.org/org/tool.git","private":false,"updated_at":"2026-08-08T08:08:08+00:00"}]"#;
        let repos = parse_repos(json, HostKind::Gitea, "codeberg.org").unwrap();
        assert_eq!(
            repos,
            [HostRepo {
                name: "tool".into(),
                full_path: "org/tool".into(),
                clone_url: "https://codeberg.org/org/tool.git".into(),
                is_private: false,
                updated_at: parse_date("2026-08-08T08:08:08Z"),
            }]
        );
    }

    #[test]
    fn skips_broken_entries_and_rejects_errors() {
        let repos = parse_repos(br#"[{"name":"x"},{"full_name":"a/b"}]"#, HostKind::Github, "github.com").unwrap();
        assert_eq!(repos.iter().map(|r| r.full_path.as_str()).collect::<Vec<_>>(), ["a/b"]);
        assert_eq!(repos[0].name, "b");
        assert_eq!(repos[0].clone_url, "https://github.com/a/b.git");
        assert_eq!(parse_repos(br#"{"message":"Bad credentials"}"#, HostKind::Github, "github.com"), None);
        assert_eq!(parse_repos(b"[]", HostKind::Gitea, "codeberg.org"), Some(vec![]));
    }

    #[test]
    fn filters() {
        let repo = HostRepo { name: "app".into(), full_path: "Acme/App".into(), clone_url: String::new(), is_private: false, updated_at: None };
        assert!(repo.matches(""));
        assert!(repo.matches("acme/a"));
        assert!(repo.matches(" APP "));
        assert!(!repo.matches("lib"));
    }

    #[test]
    fn parses_dates() {
        assert_eq!(parse_date("2026-10-01T12:00:00Z"), Some(1_790_856_000));
        assert_eq!(parse_date("2026-10-01T14:00:00.750+02:00"), Some(1_790_856_000));
        assert_eq!(parse_date("2026-10-01T12:00:00.Z"), None);
        assert_eq!(parse_date("2026-10-01"), None);
    }
}
