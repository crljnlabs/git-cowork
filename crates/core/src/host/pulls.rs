//! HostPulls.swift: listing and creating pull requests (merge requests on
//! GitLab). Builds requests and reads responses; the app does the actual
//! networking.

use serde_json::{Map, Value};

use super::api::{api_base, authorized, error_message, host_url, int, json, json_object, object, objects, percent_encode, string, web_url, Request};
use crate::remote_links::HostKind;

/// An open pull request (merge request on GitLab), from the host's API.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HostPull {
    pub number: i64,
    pub title: String,
    pub author: String,
    pub branch: String,
    pub base: String,
    pub head_sha: String,
    pub web_url: Option<String>,
    pub is_draft: bool,
    /// Comes from another repository, so `branch` says nothing about ours.
    pub is_from_fork: bool,
}

impl HostPull {
    pub fn id(&self) -> i64 {
        self.number
    }
}

/// Most pages followed when listing (100 per page, Gitea 50).
pub const MAX_PULL_PAGES: usize = 5;

/// "/repos/org/repo" or "/projects/group%2Frepo". None when the path isn't a
/// plain repo path: it comes from the remote URL in the repo's config, and
/// must not be able to reach any other API endpoint with the token.
pub fn repo_prefix(kind: HostKind, path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() < 2 || parts.iter().any(|p| p.is_empty() || *p == "." || *p == "..") {
        return None;
    }
    let encoded: Vec<String> = parts.iter().map(|p| percent_encode(p)).collect();
    Some(if kind == HostKind::Gitlab {
        format!("/projects/{}", encoded.join("%2F"))
    } else {
        format!("/repos/{}", encoded.join("/"))
    })
}

/// API base + repo prefix + `suffix`, or None for a bad host or repo path.
pub fn api_url(kind: HostKind, host: &str, path: &str, suffix: &str) -> Option<String> {
    let prefix = repo_prefix(kind, path)?;
    host_url(host, api_base(kind, host) + &prefix + suffix)
}

/// First page of the open pull/merge requests of a repo.
pub fn pulls_request(kind: HostKind, host: &str, path: &str, token: &str) -> Option<Request> {
    let suffix = match kind {
        HostKind::Github => "/pulls?state=open&per_page=100",
        HostKind::Gitlab => "/merge_requests?state=opened&per_page=100",
        HostKind::Gitea => "/pulls?state=open&limit=50",
    };
    api_url(kind, host, path, suffix).map(|url| authorized(url, kind, token))
}

/// Whether the answer to `pulls_request` says that the repo has no pull
/// requests at all: Gitea and Forgejo answer 404 where they are switched
/// off, and so does a server that only answers like one.
pub fn pulls_are_off(kind: HostKind, status: u16) -> bool {
    kind == HostKind::Gitea && status == 404
}

/// Requests in one page. None when the response isn't a list.
pub fn parse_pulls(data: &[u8], kind: HostKind) -> Option<Vec<HostPull>> {
    let v = json(data)?;
    Some(objects(&v)?.into_iter().filter_map(|o| pull_from(o, kind)).collect())
}

fn pull_from(obj: &Map<String, Value>, kind: HostKind) -> Option<HostPull> {
    let title = string(obj, "title").unwrap_or("").to_string();
    let bool_at = |key: &str| obj.get(key).and_then(Value::as_bool);
    let (number, branch, base, sha, author, url, draft, fork);
    match kind {
        HostKind::Github | HostKind::Gitea => {
            let head = object(obj, "head");
            let target = object(obj, "base");
            number = int(obj.get("number"));
            branch = head.and_then(|h| string(h, "ref"));
            base = target.and_then(|t| string(t, "ref"));
            sha = head.and_then(|h| string(h, "sha"));
            author = object(obj, "user").and_then(|u| string(u, "login"));
            url = string(obj, "html_url");
            draft = bool_at("draft").unwrap_or_else(|| has_draft_prefix(&title));
            let head_repo = head.and_then(|h| object(h, "repo")).and_then(|r| string(r, "full_name"));
            let base_repo = target.and_then(|t| object(t, "repo")).and_then(|r| string(r, "full_name"));
            // No head repo: the fork was deleted.
            fork = match head_repo {
                None => true,
                Some(h) => Some(h.to_lowercase()) != base_repo.map(str::to_lowercase),
            };
        }
        HostKind::Gitlab => {
            number = int(obj.get("iid"));
            branch = string(obj, "source_branch");
            base = string(obj, "target_branch");
            sha = string(obj, "sha");
            author = object(obj, "author").and_then(|a| string(a, "username"));
            url = string(obj, "web_url");
            draft = bool_at("draft").or_else(|| bool_at("work_in_progress")).unwrap_or_else(|| has_draft_prefix(&title));
            fork = int(obj.get("source_project_id")) != int(obj.get("target_project_id"));
        }
    }
    let branch = branch.filter(|b| !b.is_empty())?;
    Some(HostPull {
        number: number?,
        title,
        author: author.unwrap_or("").to_string(),
        branch: branch.to_string(),
        base: base?.to_string(),
        head_sha: sha.unwrap_or("").to_string(),
        web_url: url.and_then(web_url),
        is_draft: draft,
        is_from_fork: fork,
    })
}

fn has_draft_prefix(title: &str) -> bool {
    let t = title.to_lowercase();
    t.starts_with("wip:") || t.starts_with("[wip]") || t.starts_with("draft:")
}

/// Opens a request from `branch` into `base`, both on the repo itself.
/// GitLab and Gitea mark drafts with a title prefix.
#[allow(clippy::too_many_arguments)]
pub fn create_pull_request(
    kind: HostKind,
    host: &str,
    path: &str,
    token: &str,
    title: &str,
    description: &str,
    branch: &str,
    base: &str,
    draft: bool,
) -> Option<Request> {
    let url = api_url(kind, host, path, if kind == HostKind::Gitlab { "/merge_requests" } else { "/pulls" })?;
    let mut body = Map::new();
    match kind {
        HostKind::Github => {
            body.insert("title".into(), title.into());
            body.insert("body".into(), description.into());
            body.insert("head".into(), branch.into());
            body.insert("base".into(), base.into());
            body.insert("draft".into(), draft.into());
        }
        HostKind::Gitlab => {
            body.insert("title".into(), if draft { format!("Draft: {title}") } else { title.to_string() }.into());
            body.insert("description".into(), description.into());
            body.insert("source_branch".into(), branch.into());
            body.insert("target_branch".into(), base.into());
        }
        HostKind::Gitea => {
            body.insert("title".into(), if draft { format!("WIP: {title}") } else { title.to_string() }.into());
            body.insert("body".into(), description.into());
            body.insert("head".into(), branch.into());
            body.insert("base".into(), base.into());
        }
    }
    Some(authorized(url, kind, token).post_json(body))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreatePullResult {
    Created(HostPull),
    SignedOut,
    Failed(String),
}

/// Reads the answer to `create_pull_request`. The host's own message says
/// what's wrong ("A pull request already exists…").
pub fn parse_created_pull(status: u16, data: &[u8], kind: HostKind) -> CreatePullResult {
    if status == 401 {
        return CreatePullResult::SignedOut;
    }
    if !(200..300).contains(&status) {
        return CreatePullResult::Failed(error_message(data).unwrap_or_else(|| format!("HTTP {status}")));
    }
    match json_object(data).and_then(|o| pull_from(&o, kind)) {
        Some(p) => CreatePullResult::Created(p),
        None => CreatePullResult::Failed(format!("HTTP {status}")),
    }
}

/// The host says to slow down (GitHub: 403 or 429 with no calls left).
pub fn is_rate_limited(status: u16, remaining: Option<&str>, retry_after: Option<&str>) -> bool {
    status == 429 || (status == 403 && (remaining == Some("0") || retry_after.is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gitea_without_pull_requests_is_no_problem() {
        assert!(pulls_are_off(HostKind::Gitea, 404));
        assert!(!pulls_are_off(HostKind::Gitea, 500) && !pulls_are_off(HostKind::Github, 404));
    }

    fn body(r: &Request) -> Value {
        serde_json::from_slice(r.body.as_deref().unwrap()).unwrap()
    }

    #[test]
    fn list_requests() {
        let gh = pulls_request(HostKind::Github, "github.com", "org/app", "t").unwrap();
        assert_eq!(gh.url, "https://api.github.com/repos/org/app/pulls?state=open&per_page=100");
        let gl = pulls_request(HostKind::Gitlab, "gitlab.com", "group/sub/app", "t").unwrap();
        assert_eq!(gl.url, "https://gitlab.com/api/v4/projects/group%2Fsub%2Fapp/merge_requests?state=opened&per_page=100");
        let gt = pulls_request(HostKind::Gitea, "codeberg.org", "org/app", "t").unwrap();
        assert_eq!(gt.url, "https://codeberg.org/api/v1/repos/org/app/pulls?state=open&limit=50");
    }

    #[test]
    fn repo_path_cannot_reach_other_endpoints() {
        for bad in ["../../user", "org/..", "org//app", "app", "org/./app"] {
            assert_eq!(pulls_request(HostKind::Github, "github.com", bad, "t"), None, "{bad}");
        }
        let odd = pulls_request(HostKind::Github, "github.com", "org/a?b#c", "t");
        assert_eq!(odd.map(|r| r.url).as_deref(), Some("https://api.github.com/repos/org/a%3Fb%23c/pulls?state=open&per_page=100"));
    }

    #[test]
    fn create_request_bodies() {
        let gh = create_pull_request(HostKind::Github, "github.com", "o/r", "t", "T", "D", "feat", "main", true).unwrap();
        assert_eq!(gh.method, "POST");
        assert_eq!(gh.url, "https://api.github.com/repos/o/r/pulls");
        let g = body(&gh);
        assert!(g["head"] == "feat" && g["base"] == "main" && g["draft"] == true && g["body"] == "D");

        let lab = body(&create_pull_request(HostKind::Gitlab, "gitlab.com", "o/r", "t", "T", "D", "feat", "main", true).unwrap());
        assert!(lab["title"] == "Draft: T" && lab["source_branch"] == "feat" && lab["target_branch"] == "main" && lab["description"] == "D");

        let tea = body(&create_pull_request(HostKind::Gitea, "c.org", "o/r", "t", "T", "", "feat", "main", true).unwrap());
        assert!(tea["title"] == "WIP: T" && tea["head"] == "feat");
    }

    #[test]
    fn reads_git_hub_pulls() {
        let data = br#"
        [{"number": 12, "title": "Cache sessions", "draft": false, "html_url": "https://github.com/o/r/pull/12",
          "user": {"login": "anna"},
          "head": {"ref": "feat/x", "sha": "abc1234", "repo": {"full_name": "O/r"}},
          "base": {"ref": "main", "repo": {"full_name": "o/r"}}},
         {"number": 13, "title": "From a fork", "draft": true, "html_url": "javascript:alert(1)",
          "user": {"login": "ben"},
          "head": {"ref": "main", "sha": "def5678", "repo": {"full_name": "ben/r"}},
          "base": {"ref": "main", "repo": {"full_name": "o/r"}}},
         {"number": 14, "title": "Deleted fork", "user": {"login": "c"},
          "head": {"ref": "x", "sha": "aaa1111", "repo": null},
          "base": {"ref": "main", "repo": {"full_name": "o/r"}}},
         {"title": "Broken"}]
        "#;
        let pulls = parse_pulls(data, HostKind::Github).unwrap();
        assert_eq!(pulls.iter().map(|p| p.number).collect::<Vec<_>>(), [12, 13, 14]);
        assert_eq!(
            pulls[0],
            HostPull {
                number: 12,
                title: "Cache sessions".into(),
                author: "anna".into(),
                branch: "feat/x".into(),
                base: "main".into(),
                head_sha: "abc1234".into(),
                web_url: Some("https://github.com/o/r/pull/12".into()),
                is_draft: false,
                is_from_fork: false,
            }
        );
        assert!(pulls[1].is_from_fork && pulls[1].is_draft && pulls[1].web_url.is_none());
        assert!(pulls[2].is_from_fork);
    }

    #[test]
    fn reads_git_lab_merge_requests() {
        let data = br#"
        [{"iid": 7, "title": "Draft: Fix", "draft": true, "web_url": "https://gitlab.com/o/r/-/merge_requests/7",
          "author": {"username": "anna"}, "source_branch": "fix", "target_branch": "main", "sha": "abc1234",
          "source_project_id": 1, "target_project_id": 1},
         {"iid": 8, "title": "Forked", "source_branch": "fix", "target_branch": "main", "sha": "b",
          "source_project_id": 2, "target_project_id": 1}]
        "#;
        let pulls = parse_pulls(data, HostKind::Gitlab).unwrap();
        assert!(pulls[0].number == 7 && pulls[0].branch == "fix" && pulls[0].is_draft && !pulls[0].is_from_fork && pulls[0].author == "anna");
        assert!(pulls[1].is_from_fork && !pulls[1].is_draft);
    }

    #[test]
    fn reads_gitea_pulls_and_wip_titles() {
        let data = br#"
        [{"number": 3, "title": "WIP: thing", "html_url": "https://codeberg.org/o/r/pulls/3", "user": {"login": "a"},
          "head": {"ref": "x", "sha": "abc", "repo": {"full_name": "o/r"}}, "base": {"ref": "main", "repo": {"full_name": "o/r"}}}]
        "#;
        assert_eq!(parse_pulls(data, HostKind::Gitea).and_then(|p| p.first().map(|p| p.is_draft)), Some(true));
        assert_eq!(parse_pulls(br#"{"message": "Not Found"}"#, HostKind::Github), None);
    }

    #[test]
    fn reads_create_answers() {
        let ok = br#"{"number": 5, "title": "T", "head": {"ref": "b", "sha": "a", "repo": {"full_name": "o/r"}}, "base": {"ref": "main", "repo": {"full_name": "o/r"}}}"#;
        match parse_created_pull(201, ok, HostKind::Github) {
            CreatePullResult::Created(p) => assert_eq!(p.number, 5),
            other => panic!("not created: {other:?}"),
        }
        assert_eq!(parse_created_pull(401, b"", HostKind::Github), CreatePullResult::SignedOut);
        let exists = br#"{"message": "Validation Failed", "errors": [{"message": "A pull request already exists for o:b."}]}"#;
        assert_eq!(parse_created_pull(422, exists, HostKind::Github), CreatePullResult::Failed("A pull request already exists for o:b.".into()));
        let lab = br#"{"message": ["Another open merge request already exists"]}"#;
        assert_eq!(parse_created_pull(409, lab, HostKind::Gitlab), CreatePullResult::Failed("Another open merge request already exists".into()));
    }

    #[test]
    fn spots_rate_limits() {
        assert!(is_rate_limited(403, Some("0"), None));
        assert!(is_rate_limited(403, Some("12"), Some("60")));
        assert!(is_rate_limited(429, None, None));
        assert!(!is_rate_limited(403, Some("12"), None));
    }
}
