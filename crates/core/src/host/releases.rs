//! HostReleases.swift: creating a release for a tag (GitHub, GitLab,
//! Gitea/Forgejo), and what a new release is called and says. Builds the
//! request and reads the answer; the app does the actual networking.

use serde_json::{Map, Value};

use super::api::{authorized, error_message, json_object, object, objects, string, web_url, Request};
use super::pulls::api_url;
use crate::remote_links::HostKind;
use crate::semantic_version::{SemanticVersion, trim_spaces};

/// GitLab has no drafts or pre-releases.
pub fn release_has_draft_and_prerelease(kind: HostKind) -> bool {
    kind != HostKind::Gitlab
}

/// A release for `tag`, which must already be on the server.
#[allow(clippy::too_many_arguments)]
pub fn create_release_request(
    kind: HostKind,
    host: &str,
    path: &str,
    token: &str,
    tag: &str,
    title: &str,
    notes: &str,
    draft: bool,
    prerelease: bool,
) -> Option<Request> {
    let url = api_url(kind, host, path, "/releases")?;
    let mut body = Map::new();
    body.insert("tag_name".into(), tag.into());
    body.insert("name".into(), title.into());
    match kind {
        HostKind::Github | HostKind::Gitea => {
            body.insert("body".into(), notes.into());
            body.insert("draft".into(), draft.into());
            body.insert("prerelease".into(), prerelease.into());
        }
        HostKind::Gitlab => {
            body.insert("description".into(), notes.into());
        }
    }
    Some(authorized(url, kind, token).post_json(body))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateReleaseResult {
    /// The release's page, if the answer has one.
    Created(Option<String>),
    /// The tag has a release already.
    AlreadyExists,
    SignedOut,
    Failed(String),
}

/// Reads the answer to `create_release_request`. The host's own message
/// says what's wrong ("Release already exists").
pub fn parse_created_release(status: u16, data: &[u8], kind: HostKind) -> CreateReleaseResult {
    if status == 401 {
        return CreateReleaseResult::SignedOut;
    }
    let obj = json_object(data);
    // GitHub says only "Validation Failed", with the reason as a code;
    // GitLab and Gitea answer 409 Conflict.
    let codes: Vec<&str> = obj
        .as_ref()
        .and_then(|o| o.get("errors"))
        .and_then(objects)
        .map(|errors| errors.into_iter().filter_map(|e| e.get("code").and_then(Value::as_str)).collect())
        .unwrap_or_default();
    if status == 409 || (status == 422 && codes.contains(&"already_exists")) {
        return CreateReleaseResult::AlreadyExists;
    }
    if !(200..300).contains(&status) {
        return CreateReleaseResult::Failed(error_message(data).unwrap_or_else(|| format!("HTTP {status}")));
    }
    let page = obj.as_ref().and_then(|o| match kind {
        HostKind::Github | HostKind::Gitea => string(o, "html_url"),
        HostKind::Gitlab => object(o, "_links").and_then(|l| string(l, "self")),
    });
    CreateReleaseResult::Created(page.and_then(web_url))
}

/// What a new release is called and says, before the user changes it.
pub struct ReleaseDraft;

impl ReleaseDraft {
    /// The next patch version after the newest version tag, keeping its
    /// "v": v0.6.3 → v0.6.4. None when no tag is a version.
    pub fn next_tag<S: AsRef<str>>(tags: &[S]) -> Option<String> {
        let mut newest: Option<(&str, SemanticVersion)> = None;
        for tag in tags {
            let tag = tag.as_ref();
            let Some(v) = SemanticVersion::new(tag).filter(|v| v.prerelease.is_empty()) else { continue };
            // Like Swift's max(by:): the first of equal versions wins.
            if newest.as_ref().is_none_or(|(_, n)| *n < v) {
                newest = Some((tag, v));
            }
        }
        let (tag, v) = newest?;
        let prefix = match tag.chars().next() {
            Some(c @ ('v' | 'V')) => c.to_string(),
            _ => String::new(),
        };
        Some(format!("{prefix}{}.{}.{}", v.major, v.minor, v.patch + 1))
    }

    /// One line per commit, oldest first: "- Fix the tab bar".
    pub fn notes<S: AsRef<str>>(subjects: &[S]) -> String {
        subjects
            .iter()
            .map(|s| trim_spaces(s.as_ref()))
            .filter(|s| !s.is_empty())
            .map(|s| format!("- {s}"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote_links::RemoteLinks;
    use std::collections::HashMap;

    fn body(r: &Request) -> Value {
        serde_json::from_slice(r.body.as_deref().unwrap()).unwrap()
    }

    #[test]
    fn github_request() {
        let r = create_release_request(HostKind::Github, "github.com", "org/app", "t", "v1.2.0", "1.2.0", "- Fix", true, false).unwrap();
        assert_eq!(r.url, "https://api.github.com/repos/org/app/releases");
        assert_eq!(r.method, "POST");
        assert_eq!(r.header("Authorization"), Some("Bearer t"));
        let b = body(&r);
        assert_eq!(b["tag_name"], "v1.2.0");
        assert_eq!(b["name"], "1.2.0");
        assert_eq!(b["body"], "- Fix");
        assert_eq!(b["draft"], true);
        assert_eq!(b["prerelease"], false);
    }

    #[test]
    fn gitlab_request_has_no_draft() {
        let r = create_release_request(HostKind::Gitlab, "gitlab.com", "group/sub/app", "t", "v1", "v1", "n", true, true).unwrap();
        assert_eq!(r.url, "https://gitlab.com/api/v4/projects/group%2Fsub%2Fapp/releases");
        let b = body(&r);
        assert_eq!(b["description"], "n");
        assert!(b.get("draft").is_none() && b.get("prerelease").is_none() && b.get("body").is_none());
        assert!(!release_has_draft_and_prerelease(HostKind::Gitlab));
        assert!(release_has_draft_and_prerelease(HostKind::Github) && release_has_draft_and_prerelease(HostKind::Gitea));
    }

    #[test]
    fn gitea_request() {
        let r = create_release_request(HostKind::Gitea, "codeberg.org", "org/app", "t", "v1", "v1", "", false, true).unwrap();
        assert_eq!(r.url, "https://codeberg.org/api/v1/repos/org/app/releases");
        assert_eq!(r.header("Authorization"), Some("token t"));
        assert_eq!(body(&r)["prerelease"], true);
    }

    #[test]
    fn repo_path_cannot_reach_other_endpoints() {
        assert_eq!(create_release_request(HostKind::Github, "github.com", "../../user", "t", "v1", "", "", false, false), None);
    }

    #[test]
    fn parses_answers() {
        let gh = br#"{"html_url":"https://github.com/org/app/releases/tag/v1"}"#;
        assert_eq!(
            parse_created_release(201, gh, HostKind::Github),
            CreateReleaseResult::Created(Some("https://github.com/org/app/releases/tag/v1".into()))
        );
        let gl = br#"{"_links":{"self":"https://gitlab.com/g/app/-/releases/v1"}}"#;
        assert_eq!(
            parse_created_release(201, gl, HostKind::Gitlab),
            CreateReleaseResult::Created(Some("https://gitlab.com/g/app/-/releases/v1".into()))
        );
        // A page that isn't http(s) isn't opened.
        let odd = br#"{"html_url":"file:///etc/passwd"}"#;
        assert_eq!(parse_created_release(201, odd, HostKind::Github), CreateReleaseResult::Created(None));
        assert_eq!(parse_created_release(401, b"", HostKind::Github), CreateReleaseResult::SignedOut);
        let taken = br#"{"message":"Validation Failed","errors":[{"resource":"Release","code":"already_exists","field":"tag_name"}]}"#;
        assert_eq!(parse_created_release(422, taken, HostKind::Github), CreateReleaseResult::AlreadyExists);
        assert_eq!(parse_created_release(409, br#"{"message":"Release already exists"}"#, HostKind::Gitlab), CreateReleaseResult::AlreadyExists);
        // Other validation errors keep the host's message.
        let other = br#"{"message":"Validation Failed","errors":[{"code":"custom","message":"tag_name is not a valid tag"}]}"#;
        assert_eq!(parse_created_release(422, other, HostKind::Github), CreateReleaseResult::Failed("tag_name is not a valid tag".into()));
    }

    #[test]
    fn next_tag() {
        assert_eq!(ReleaseDraft::next_tag(&["v0.6.2", "v0.6.10", "v0.6.3"]).as_deref(), Some("v0.6.11"));
        assert_eq!(ReleaseDraft::next_tag(&["1.2", "nightly"]).as_deref(), Some("1.2.1"));
        // Pre-releases don't count.
        assert_eq!(ReleaseDraft::next_tag(&["v1.0.0", "v2.0.0-beta.1"]).as_deref(), Some("v1.0.1"));
        assert_eq!(ReleaseDraft::next_tag(&["nightly"]), None);
        assert_eq!(ReleaseDraft::next_tag::<&str>(&[]), None);
        // Of two equal versions the first one's prefix is kept.
        assert_eq!(ReleaseDraft::next_tag(&["v1.2.3", "1.2.3"]).as_deref(), Some("v1.2.4"));
    }

    #[test]
    fn release_page_links() {
        let none = HashMap::new();
        let gh = RemoteLinks::new("git@github.com:org/app.git", &none).unwrap();
        assert_eq!(gh.new_release_url("v1.0"), "https://github.com/org/app/releases/new?tag=v1.0");
        let gl = RemoteLinks::new("https://gitlab.com/group/app.git", &none).unwrap();
        assert_eq!(gl.new_release_url("v1.0"), "https://gitlab.com/group/app/-/releases/new?tag_name=v1.0");
        // A tag can't break out of the query.
        assert_eq!(gh.new_release_url("a&b=c"), "https://github.com/org/app/releases/new?tag=a%26b%3Dc");
    }

    #[test]
    fn notes() {
        assert_eq!(ReleaseDraft::notes(&["Fix tabs", "  ", " Add menu "]), "- Fix tabs\n- Add menu");
        assert_eq!(ReleaseDraft::notes::<&str>(&[]), "");
    }
}
