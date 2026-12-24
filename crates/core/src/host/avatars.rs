//! Profile pictures of the people in a repository (Linux addition: the Mac
//! draws initials only). Which host to ask, the requests, reading the
//! answers, and which picture addresses may be loaded. No networking here:
//! the app sends the requests and keeps the pictures (`avatar_cache`).
//!
//! Where a picture comes from, by the repository's host:
//! - github.com: GitHub's no-reply address with an account id names the
//!   picture outright. Otherwise the repository's commit list links commits
//!   to accounts and their `avatar_url`: the recent commits in one call for
//!   many people, then the person's own commit by SHA, then their commits by
//!   email.
//! - GitHub Enterprise: the same through its API, without the shortcut.
//! - GitLab, any server: the commit's author through GraphQL (GitLab maps
//!   commit emails to accounts as its web pages do, private emails too),
//!   then `/api/v4/avatar?email=`, which knows public emails only.
//! - Gitea/Forgejo, any server: the repository's commit list again, whose
//!   `author` is the account with the commit's email: the recent commits in
//!   one call, then the person's own commit by SHA. There is no list by
//!   email.
//! - Unknown hosts: nothing, so initials.
//!
//! Gravatar and Libravatar are never asked. GitLab and Forgejo answer with
//! such an address for people without a picture of their own, and loading it
//! would tell a third party whose email hashes are being looked at.
//!
//! Pictures are loaded without the token, except from a Gitea/Forgejo or a
//! server that answers like one (`Download`): theirs may want the sign-in
//! their API wants. It goes to the repository's own host only.

use serde_json::{Map, Value};

use super::account::HostAccount;
use super::api::{UrlParts, api_base, authorization, authorized, host_url, json, json_object, objects, percent_encode, string};
use super::pulls::api_url;
use super::Request;
use crate::remote_links::HostKind;

/// Pixels asked for and kept: a 40 pt avatar at scale 2, with room.
pub const PIXELS: u32 = 96;
/// Commits in the one-call list of recent commits.
pub const RECENT_COMMITS: usize = 100;
/// The same on Gitea and Forgejo, which give no more in one call.
pub const RECENT_COMMITS_GITEA: usize = 50;
/// What Gitea and Forgejo would work out for every commit of a list, and
/// nobody reads here: changed lines, signatures and files.
const GITEA_PLAIN: &str = "stat=false&verification=false&files=false";
/// Newer Forgejos (Codeberg's 17, not 15) resize to 64 or 128 pixels and
/// answer 404 for any other size.
const FORGEJO_PIXELS: u32 = 128;
/// Redirects followed when loading a picture.
pub const MAX_REDIRECTS: usize = 3;
/// A picture bigger than this isn't one.
pub const MAX_BYTES: usize = 2_000_000;

/// The repository on its host: where the API calls go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub kind: HostKind,
    /// As in `HostAccount::host`: lower case, may carry a port.
    pub host: String,
    /// "org/repo" (GitLab: "group/sub/repo").
    pub path: String,
}

impl Place {
    pub fn new(kind: HostKind, host: &str, path: &str) -> Self {
        Self { kind, host: host.to_lowercase(), path: path.to_string() }
    }

    fn is_github_com(&self) -> bool {
        self.kind == HostKind::Github && self.host == "github.com"
    }
}

/// One step towards a person's picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Load this picture; no API call needed.
    Picture(String),
    /// Ask the API, and read the answer as said.
    Ask(Request, Reading),
}

/// How to read an API answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    /// GitHub, Gitea and Forgejo: a commit list; the person's commit links
    /// to their account.
    Commits,
    /// GitHub: a user, with `avatar_url`.
    User,
    /// GitLab GraphQL: the author of this commit (full SHA), with `avatarUrl`.
    Commit(String),
    /// GitLab: `{"avatar_url": …}`.
    Avatar,
}

/// GitLab GraphQL: the tree at a commit has that commit as its last one,
/// and GitLab resolves its author to an account.
const GITLAB_COMMIT_QUERY: &str = "query($path: ID!, $ref: String!) { project(fullPath: $path) { repository { tree(ref: $ref) { lastCommit { sha author { avatarUrl } } } } } }";

/// What one answer says about the person's picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// Load this address.
    Picture(String),
    /// No picture: the host doesn't know the person, or they have none.
    Nothing,
    /// This step can't tell (the commit isn't on the host): try the next.
    Next,
    /// The host says to slow down: stop asking it for a while.
    RateLimited,
    /// Offline, a server error, a refused token: ask again later and keep
    /// nothing, so a short outage doesn't stick as "no picture".
    Failed,
}

/// GitHub's no-reply address: the account id (newer form,
/// "123+login@users.noreply.github.com") and the login.
pub fn noreply(email: &str, host: &str) -> Option<(Option<u64>, String)> {
    let email = email.trim().to_lowercase();
    let (local, domain) = email.rsplit_once('@')?;
    if domain != format!("users.noreply.{}", host.to_lowercase()) {
        return None;
    }
    let (id, login) = match local.split_once('+') {
        Some((id, login)) => (Some(id.parse::<u64>().ok()?), login),
        None => (None, local),
    };
    let ok = !login.is_empty() && login.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '[' | ']'));
    ok.then(|| (id, login.to_string()))
}

/// A request to the API, with the token when there is one. Without one,
/// public repositories still answer (github.com allows a few calls an hour).
fn ask(url: String, place: &Place, token: Option<&str>) -> Request {
    match token.filter(|t| !t.is_empty()) {
        Some(t) => authorized(url, place.kind, t),
        None => {
            let mut r = Request::get(url);
            r.set_header("Accept", if place.kind == HostKind::Github { "application/vnd.github+json" } else { "application/json" });
            r.timeout_secs = 20;
            r
        }
    }
}

/// GitHub, Gitea and Forgejo: the recent commits of the default branch,
/// which link many people to their accounts in one call. None on GitLab,
/// and where asking for the `people` one by one is cheaper: for one or two
/// (a commit's co-authors) on GitHub. Gitea and Forgejo have no list by
/// email, so there it's the only way to someone whose newest commit isn't
/// pushed yet.
pub fn recent_commits_request(place: &Place, people: usize, token: Option<&str>) -> Option<Request> {
    let suffix = match place.kind {
        HostKind::Github if people > 2 => format!("/commits?per_page={RECENT_COMMITS}"),
        HostKind::Gitea if people > 0 => format!("/commits?limit={RECENT_COMMITS_GITEA}&{GITEA_PLAIN}"),
        _ => return None,
    };
    Some(ask(api_url(place.kind, &place.host, &place.path, &suffix)?, place, token))
}

/// Whether the answer to `recent_commits_request` says that asking for
/// single commits is no use either: the repository can't be seen, and on
/// Gitea and Forgejo also that it's empty or the token is refused. A server
/// may shut out an address that keeps sending a wrong token, git included.
pub fn closed(place: &Place, status: u16) -> bool {
    status == 404 || (place.kind == HostKind::Gitea && matches!(status, 401 | 403 | 409))
}

/// The pictures a commit list gives, by lower-cased author email.
/// None for a commit whose email belongs to no account. The first commit
/// of each person counts.
pub fn commit_authors(data: &[u8]) -> Vec<(String, Option<String>)> {
    let Some(v) = json(data) else { return Vec::new() };
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    for c in objects(&v).unwrap_or_default() {
        let Some(email) = commit_email(c) else { continue };
        if out.iter().any(|(e, _)| *e == email) {
            continue;
        }
        out.push((email, account_picture(c)));
    }
    out
}

fn commit_email(c: &Map<String, Value>) -> Option<String> {
    let commit = c.get("commit")?.as_object()?;
    let author = commit.get("author")?.as_object()?;
    Some(string(author, "email")?.trim().to_lowercase()).filter(|e| !e.is_empty())
}

/// The linked account's `avatar_url`; None when the host knows no account
/// for the commit (`"author": null`).
fn account_picture(c: &Map<String, Value>) -> Option<String> {
    let account = c.get("author")?.as_object()?;
    string(account, "avatar_url").filter(|u| !u.is_empty()).map(str::to_string)
}

/// The steps for `email`, in order. `sha` is a commit of theirs in the
/// repository, if there is one.
pub fn steps(place: &Place, email: &str, sha: Option<&str>, token: Option<&str>) -> Vec<Step> {
    let email = email.trim();
    if email.is_empty() || !email.contains('@') {
        return Vec::new();
    }
    let sha = sha.filter(|s| s.len() >= 7 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    let mut out = Vec::new();
    match place.kind {
        HostKind::Github => {
            if let Some((id, login)) = noreply(email, &place.host) {
                match id {
                    Some(id) if place.is_github_com() => out.push(Step::Picture(format!("https://avatars.githubusercontent.com/u/{id}?v=4"))),
                    _ => {
                        if let Some(url) = host_url(&place.host, format!("{}/users/{}", api_base(place.kind, &place.host), percent_encode(&login))) {
                            out.push(Step::Ask(ask(url, place, token), Reading::User));
                        }
                    }
                }
                return out;
            }
            if let Some(sha) = sha
                && let Some(url) = api_url(place.kind, &place.host, &place.path, &format!("/commits?sha={sha}&per_page=1"))
            {
                out.push(Step::Ask(ask(url, place, token), Reading::Commits));
            }
            if let Some(url) = api_url(place.kind, &place.host, &place.path, &format!("/commits?author={}&per_page=1", percent_encode(email))) {
                out.push(Step::Ask(ask(url, place, token), Reading::Commits));
            }
        }
        HostKind::Gitlab => {
            if let Some(sha) = sha
                && let Some(url) = host_url(&place.host, format!("https://{}/api/graphql", place.host))
            {
                let mut body = Map::new();
                body.insert("query".into(), GITLAB_COMMIT_QUERY.into());
                body.insert("variables".into(), serde_json::json!({ "path": place.path, "ref": sha }));
                out.push(Step::Ask(ask(url, place, token).post_json(body), Reading::Commit(sha.to_lowercase())));
            }
            let url = format!("{}/avatar?email={}&size={PIXELS}", api_base(place.kind, &place.host), percent_encode(email));
            if let Some(url) = host_url(&place.host, url) {
                out.push(Step::Ask(ask(url, place, token), Reading::Avatar));
            }
        }
        HostKind::Gitea => {
            if let Some(sha) = sha
                && let Some(url) = api_url(place.kind, &place.host, &place.path, &format!("/commits?sha={sha}&limit=1&{GITEA_PLAIN}"))
            {
                out.push(Step::Ask(ask(url, place, token), Reading::Commits));
            }
        }
    }
    out
}

/// Reads one API answer. `rate_limited` is `is_rate_limited` on the
/// response's status and headers.
pub fn read(reading: Reading, place: &Place, email: &str, status: u16, rate_limited: bool, data: &[u8]) -> Answer {
    if rate_limited {
        return Answer::RateLimited;
    }
    let picture = |url: Option<String>| match url.filter(|u| picture_allowed(u, place)) {
        Some(u) => Answer::Picture(u),
        None => Answer::Nothing,
    };
    match (reading, status) {
        (Reading::Commits, 200) => {
            let email = email.trim().to_lowercase();
            let Some(list) = json(data) else { return Answer::Failed };
            let Some(list) = objects(&list) else { return Answer::Failed };
            if list.is_empty() {
                // GitHub was asked for the person's commits and knows none.
                // Gitea was asked for a commit: can't tell from here.
                return if place.kind == HostKind::Gitea { Answer::Next } else { Answer::Nothing };
            }
            match list.iter().find(|c| commit_email(c).as_deref() == Some(email.as_str())) {
                Some(c) => picture(account_picture(c)),
                // The commit is someone else's: can't tell from here.
                None => Answer::Next,
            }
        }
        // No such commit on the host (not pushed), or the repository can't
        // be seen without a token GitHub would accept.
        (Reading::Commits, 404 | 409 | 422) => Answer::Next,
        (Reading::User | Reading::Avatar, 200) => match json_object(data) {
            Some(o) => picture(string(&o, "avatar_url").map(str::to_string)),
            None => Answer::Failed,
        },
        (Reading::User, 404) => Answer::Nothing,
        (Reading::Commit(sha), 200) => {
            let Some(v) = json(data).filter(Value::is_object) else { return Answer::Failed };
            let last = ["data", "project", "repository", "tree", "lastCommit"].iter().try_fold(&v, |v, k| v.get(*k));
            // No such project or commit here (or an older GitLab): try the email.
            let Some(commit) = last.and_then(Value::as_object) else { return Answer::Next };
            if !string(commit, "sha").is_some_and(|s| s.to_lowercase().starts_with(&sha)) {
                return Answer::Next;
            }
            match commit.get("author").and_then(Value::as_object) {
                Some(a) => picture(string(a, "avatarUrl").map(|u| absolute(u, place))),
                // The commit's email belongs to no account.
                None => Answer::Nothing,
            }
        }
        // GraphQL turned off: try the email.
        (Reading::Commit(_), 404) => Answer::Next,
        _ => Answer::Failed,
    }
}

/// GitLab's GraphQL gives the server's own pictures as paths.
fn absolute(url: &str, place: &Place) -> String {
    if url.starts_with('/') && !url.starts_with("//") { format!("https://{}{url}", place.host) } else { url.to_string() }
}

/// Whether `url` may be loaded as a picture for a repository on `place`:
/// https only, and only from the host itself or GitHub's picture host.
/// Never Gravatar, and not a stock "no avatar" image.
pub fn picture_allowed(url: &str, place: &Place) -> bool {
    let Some(parts) = UrlParts::parse(url) else { return false };
    if parts.scheme != "https" || third_party(&parts.host) || no_own_picture(&parts.path, place) {
        return false;
    }
    let server = place.host.split(':').next().unwrap_or("").to_string();
    let own = parts.host == server || parts.host.ends_with(&format!(".{server}"));
    own || (place.is_github_com() && parts.host == "avatars.githubusercontent.com")
}

/// Addresses on the host that lead to no picture of the person's own:
/// GitLab's and Forgejo's stock images, and Forgejo's `/avatar/<email hash>`,
/// which only ever redirects to Gravatar, Libravatar or a picture server
/// named by the email's domain.
fn no_own_picture(path: &str, place: &Place) -> bool {
    let email_hash = |p: &str| p.strip_prefix("/avatar/").is_some_and(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()));
    path.contains("no_avatar") || (place.kind == HostKind::Gitea && (path.ends_with("/avatar_default.png") || email_hash(path)))
}

/// Picture services that would learn who is looked at.
fn third_party(host: &str) -> bool {
    ["gravatar.com", "libravatar.org"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// Where a redirect from `from` leads, if it may be followed: https, and
/// never to a picture service. A server's own storage may live elsewhere,
/// so other hosts are fine; no token goes there (`Download`).
fn redirect(from: &str, location: &str) -> Option<String> {
    let location = location.trim();
    let target = if location.contains("://") {
        location.to_string()
    } else if location.starts_with("//") {
        format!("https:{location}")
    } else if location.starts_with('/') {
        let base = UrlParts::parse(from)?;
        let port = base.port.map(|p| format!(":{p}")).unwrap_or_default();
        format!("{}://{}{port}{location}", base.scheme, base.host)
    } else {
        return None;
    };
    let parts = UrlParts::parse(&target)?;
    (parts.scheme == "https" && !third_party(&parts.host)).then_some(target)
}

/// A picture being loaded: the request to send, and where a redirect leads.
/// Decides where the sign-in goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    place: Place,
    url: String,
    /// None once the way has led away from the host, also when it comes
    /// back: from there on someone else chose the address.
    token: Option<String>,
    redirects: usize,
}

impl Download {
    /// `url` must have passed `picture_allowed`. GitHub's and GitLab's
    /// pictures are loaded without the token, as they need none.
    pub fn new(url: &str, place: &Place, token: Option<&str>) -> Self {
        let token = token.filter(|t| !t.is_empty() && place.kind == HostKind::Gitea && on_host(url, place));
        Self { place: place.clone(), url: url.to_string(), token: token.map(str::to_string), redirects: 0 }
    }

    pub fn request(&self) -> Request {
        let mut r = Request::get(self.url.clone());
        if let Some(t) = &self.token {
            r.set_header("Authorization", &authorization(self.place.kind, t));
        }
        r.timeout_secs = 20;
        r
    }

    /// Goes on to where the answer's `Location` leads. False when it may
    /// not be followed, or after `MAX_REDIRECTS`.
    pub fn follow(&mut self, location: &str) -> bool {
        if self.redirects >= MAX_REDIRECTS {
            return false;
        }
        let Some(next) = redirect(&self.url, location) else { return false };
        if UrlParts::parse(&next).is_none_or(|p| no_own_picture(&p.path, &self.place)) {
            return false;
        }
        if !on_host(&next, &self.place) {
            self.token = None;
        }
        self.redirects += 1;
        self.url = next;
        true
    }
}

/// Whether `url` is on the very host the API calls go to: https, the same
/// name and the same port. Stricter than `picture_allowed`, since the token
/// goes there.
fn on_host(url: &str, place: &Place) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("").to_lowercase();
    let plain = |h: &str| h.strip_suffix(":443").unwrap_or(h).to_string();
    scheme.eq_ignore_ascii_case("https")
        && HostAccount::normalize_host(&place.host).as_deref() == Some(place.host.as_str())
        && plain(&authority) == plain(&place.host)
}

/// The addresses to try for the picture at `url`, in order. Gitea doesn't
/// resize, older Forgejos neither, and a server may refuse a size it
/// doesn't know: there the picture as it is comes second.
pub fn addresses(url: &str, place: &Place) -> Vec<String> {
    if place.kind != HostKind::Gitea {
        return vec![sized(url)];
    }
    let own = UrlParts::parse(url).is_some_and(|p| p.path.starts_with("/avatars/")) && !url.contains(['?', '#']);
    let small = own.then(|| format!("{url}?size={FORGEJO_PIXELS}"));
    small.into_iter().chain([url.to_string()]).collect()
}

/// `url` asking for a `PIXELS`-sized picture where the host takes a size:
/// GitHub's `s=`, GitLab's `width=` on uploaded avatars.
fn sized(url: &str) -> String {
    let Some(parts) = UrlParts::parse(url) else { return url.to_string() };
    let github = parts.host == "avatars.githubusercontent.com" || parts.path.starts_with("/avatars/") || parts.host.starts_with("avatars.");
    let gitlab = parts.path.contains("/uploads/-/system/user/avatar/");
    let has = |k: &str| url.contains(&format!("?{k}=")) || url.contains(&format!("&{k}="));
    let param = match (github, gitlab) {
        (true, _) if !has("s") => "s",
        (_, true) if !has("width") => "width",
        _ => return url.to_string(),
    };
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}{param}={PIXELS}")
}

/// Whether the bytes start like a PNG, JPEG, GIF or WebP. A login page
/// answered with 200 isn't a picture.
pub fn looks_like_picture(data: &[u8]) -> bool {
    data.len() <= MAX_BYTES
        && (data.starts_with(b"\x89PNG\r\n\x1a\n")
            || data.starts_with(b"\xff\xd8\xff")
            || data.starts_with(b"GIF87a")
            || data.starts_with(b"GIF89a")
            || (data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn github() -> Place {
        Place::new(HostKind::Github, "github.com", "cli/cli")
    }

    fn forgejo() -> Place {
        Place::new(HostKind::Gitea, "Git.Corp:8443", "team/app")
    }

    fn urls(steps: &[Step]) -> Vec<String> {
        steps
            .iter()
            .map(|s| match s {
                Step::Picture(u) => format!("picture {u}"),
                Step::Ask(r, how) => format!("{how:?} {}", r.url),
            })
            .collect()
    }

    #[test]
    fn reads_github_noreply_addresses() {
        assert_eq!(noreply("75402236+tidy-dev@users.noreply.github.com", "github.com"), Some((Some(75402236), "tidy-dev".into())));
        assert_eq!(noreply("Octo-Cat@users.noreply.github.com", "github.com"), Some((None, "octo-cat".into())));
        assert_eq!(noreply("49699333+dependabot[bot]@users.noreply.github.com", "github.com"), Some((Some(49699333), "dependabot[bot]".into())));
        assert_eq!(noreply("1+a@users.noreply.ghe.corp", "ghe.corp"), Some((Some(1), "a".into())));
        assert_eq!(noreply("anna@example.com", "github.com"), None);
        assert_eq!(noreply("x+anna@users.noreply.github.com", "github.com"), None);
        assert_eq!(noreply("../x@users.noreply.github.com", "github.com"), None);
        assert_eq!(noreply("1+a@users.noreply.github.com", "gitlab.com"), None);
    }

    #[test]
    fn github_noreply_with_id_needs_no_api_call() {
        let s = steps(&github(), "75402236+tidy-dev@users.noreply.github.com", Some("f7df8e09aa"), Some("t"));
        assert_eq!(urls(&s), ["picture https://avatars.githubusercontent.com/u/75402236?v=4"]);
        // The older form has no id: ask for the user.
        let s = steps(&github(), "octocat@users.noreply.github.com", None, None);
        assert_eq!(urls(&s), ["User https://api.github.com/users/octocat"]);
        // Enterprise: no shortcut, its own API.
        let ghe = Place::new(HostKind::Github, "ghe.corp", "o/r");
        let s = steps(&ghe, "7+anna@users.noreply.ghe.corp", None, Some("t"));
        assert_eq!(urls(&s), ["User https://ghe.corp/api/v3/users/anna"]);
    }

    #[test]
    fn github_asks_by_commit_then_by_email() {
        let s = steps(&github(), "Anna+git@Example.com", Some("43d670fd1234"), Some("tok"));
        assert_eq!(
            urls(&s),
            [
                "Commits https://api.github.com/repos/cli/cli/commits?sha=43d670fd1234&per_page=1",
                "Commits https://api.github.com/repos/cli/cli/commits?author=Anna%2Bgit%40Example.com&per_page=1",
            ]
        );
        let Step::Ask(r, _) = &s[0] else { panic!() };
        assert_eq!(r.header("Authorization"), Some("Bearer tok"));
        // No token: asked without one, never with an empty one.
        let s = steps(&github(), "anna@example.com", Some("not-a-sha"), None);
        assert_eq!(s.len(), 1);
        let Step::Ask(r, _) = &s[0] else { panic!() };
        assert_eq!(r.header("Authorization"), None);
        assert_eq!(r.header("Accept"), Some("application/vnd.github+json"));
    }

    #[test]
    fn gitlab_asks_for_the_commits_author_then_by_email_on_any_server() {
        let gl = Place::new(HostKind::Gitlab, "Git.Corp:8443", "team/sub/app");
        let s = steps(&gl, "anna@corp.de", Some("ABCDEF1"), Some("t"));
        assert_eq!(
            urls(&s),
            ["Commit(\"abcdef1\") https://git.corp:8443/api/graphql", "Avatar https://git.corp:8443/api/v4/avatar?email=anna%40corp.de&size=96"]
        );
        let Step::Ask(q, _) = &s[0] else { panic!() };
        assert_eq!(q.method, "POST");
        assert_eq!(q.header("Authorization"), Some("Bearer t"));
        let body: Value = serde_json::from_slice(q.body.as_deref().unwrap()).unwrap();
        // The path and SHA go as variables, never into the query text.
        assert_eq!(body["variables"], serde_json::json!({ "path": "team/sub/app", "ref": "ABCDEF1" }));
        assert!(!body["query"].as_str().unwrap().contains("team/sub"));
        // Without a commit: the email only.
        let s = steps(&gl, "anna@corp.de", None, None);
        assert_eq!(urls(&s), ["Avatar https://git.corp:8443/api/v4/avatar?email=anna%40corp.de&size=96"]);
        assert_eq!(urls(&steps(&Place::new(HostKind::Gitlab, "gitlab.com", "a/b"), "a@b.c", None, None)), ["Avatar https://gitlab.com/api/v4/avatar?email=a%40b.c&size=96"]);
    }

    #[test]
    fn forgejo_asks_by_commit() {
        // sketchspell's projects have SHA-256 commits.
        for sha in ["43d670fd1234", "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0"] {
            let s = steps(&forgejo(), "anna@corp.de", Some(sha), Some("tok"));
            assert_eq!(
                urls(&s),
                [format!("Commits https://git.corp:8443/api/v1/repos/team/app/commits?sha={sha}&limit=1&stat=false&verification=false&files=false")]
            );
            let Step::Ask(r, _) = &s[0] else { panic!() };
            assert_eq!((r.method, r.header("Authorization"), r.header("Accept")), ("GET", Some("token tok"), Some("application/json")));
        }
        // Public repositories answer without a token.
        let s = steps(&Place::new(HostKind::Gitea, "codeberg.org", "a/b"), "a@b.c", Some("abcdef1"), None);
        let Step::Ask(r, _) = &s[0] else { panic!() };
        assert_eq!(r.header("Authorization"), None);
        // No list by email, and nothing but a SHA goes into the address.
        assert!(steps(&forgejo(), "anna@corp.de", None, Some("tok")).is_empty());
        assert!(steps(&forgejo(), "anna@corp.de", Some("main&x=1"), Some("tok")).is_empty());
        assert!(steps(&Place::new(HostKind::Gitea, "git.corp", "../../user"), "a@b.c", Some("abcdef1"), Some("tok")).is_empty());
    }

    #[test]
    fn odd_emails_and_paths_have_no_steps() {
        assert!(steps(&github(), "", None, None).is_empty());
        assert!(steps(&github(), "not an email", None, None).is_empty());
        // A repository path that would reach other endpoints.
        assert!(steps(&Place::new(HostKind::Github, "github.com", "../../user"), "a@b.c", Some("abcdef1"), None).is_empty());
    }

    #[test]
    fn reads_commit_lists() {
        let list = br#"[
            {"sha":"1","commit":{"author":{"email":"Anna@Example.com"}},"author":{"login":"anna","avatar_url":"https://avatars.githubusercontent.com/u/1?v=4"}},
            {"sha":"2","commit":{"author":{"email":"bob@example.com"}},"author":null},
            {"sha":"3","commit":{"author":{"email":"anna@example.com"}},"author":{"avatar_url":"https://avatars.githubusercontent.com/u/9?v=4"}}
        ]"#;
        assert_eq!(
            commit_authors(list),
            [("anna@example.com".to_string(), Some("https://avatars.githubusercontent.com/u/1?v=4".to_string())), ("bob@example.com".to_string(), None)]
        );
        let p = github();
        assert_eq!(read(Reading::Commits, &p, "ANNA@example.com", 200, false, list), Answer::Picture("https://avatars.githubusercontent.com/u/1?v=4".into()));
        assert_eq!(read(Reading::Commits, &p, "bob@example.com", 200, false, list), Answer::Nothing);
        assert_eq!(read(Reading::Commits, &p, "carl@example.com", 200, false, list), Answer::Next);
        assert_eq!(read(Reading::Commits, &p, "carl@example.com", 200, false, b"[]"), Answer::Nothing);
        assert_eq!(read(Reading::Commits, &p, "a@b.c", 422, false, b"{}"), Answer::Next);
        assert_eq!(read(Reading::Commits, &p, "a@b.c", 403, true, b"{}"), Answer::RateLimited);
        assert_eq!(read(Reading::Commits, &p, "a@b.c", 502, false, b""), Answer::Failed);
        assert_eq!(read(Reading::Commits, &p, "a@b.c", 401, false, b""), Answer::Failed);
        assert_eq!(read(Reading::Commits, &p, "a@b.c", 200, false, b"<html>"), Answer::Failed);
        assert_eq!(read(Reading::User, &p, "a@b.c", 404, false, b""), Answer::Nothing);
    }

    /// What Forgejo answers, shortened.
    #[test]
    fn reads_forgejo_commit_lists() {
        let list = br#"[
            {"url":"https://git.corp:8443/api/v1/repos/team/app/git/commits/1","sha":"1","created":"2026-12-23T10:00:00Z",
             "commit":{"author":{"name":"Anna","email":"Anna@corp.de","date":"2026-12-23T10:00:00Z"},"verification":null},
             "author":{"id":3,"login":"anna","email":"anna@noreply.git.corp","avatar_url":"https://git.corp:8443/avatars/561ee781"},"files":null,"stats":null},
            {"sha":"2","commit":{"author":{"email":"bob@corp.de"}},"author":null},
            {"sha":"3","commit":{"author":{"email":"carl@corp.de"}},"author":{"login":"carl","avatar_url":"https://secure.gravatar.com/avatar/72a7db37?d=identicon"}},
            {"sha":"4","commit":{"author":{"email":"dora@corp.de"}},"author":{"login":"dora","avatar_url":""}}
        ]"#;
        let own = "https://git.corp:8443/avatars/561ee781".to_string();
        let gravatar = "https://secure.gravatar.com/avatar/72a7db37?d=identicon".to_string();
        assert_eq!(
            commit_authors(list),
            [("anna@corp.de".to_string(), Some(own.clone())), ("bob@corp.de".into(), None), ("carl@corp.de".into(), Some(gravatar)), ("dora@corp.de".into(), None)]
        );
        let p = forgejo();
        let read = |email: &str, status: u16, data: &[u8]| read(Reading::Commits, &p, email, status, false, data);
        assert_eq!(read("anna@corp.de", 200, list), Answer::Picture(own));
        assert_eq!(read("bob@corp.de", 200, list), Answer::Nothing);
        assert_eq!(read("carl@corp.de", 200, list), Answer::Nothing);
        assert_eq!(read("dora@corp.de", 200, list), Answer::Nothing);
        assert_eq!(read("eve@corp.de", 200, list), Answer::Next);
        // An empty list says nothing about the person: kept as "no picture"
        // it would hide theirs for a day after the first push.
        assert_eq!(read("anna@corp.de", 200, b"[]"), Answer::Next);
        // The commit isn't pushed; the repository is empty.
        assert_eq!(read("anna@corp.de", 404, b"null"), Answer::Next);
        assert_eq!(read("anna@corp.de", 409, br#"{"message":"Git Repository is empty."}"#), Answer::Next);
        assert_eq!(read("anna@corp.de", 401, b"{}"), Answer::Failed);
        assert_eq!(read("anna@corp.de", 502, b""), Answer::Failed);
    }

    #[test]
    fn reads_gitlab_commit_authors() {
        let gl = Place::new(HostKind::Gitlab, "git.corp:8443", "a/b");
        let read = |sha: &str, body: &str| read(Reading::Commit(sha.into()), &gl, "x@y.z", 200, false, body.as_bytes());
        // What gitlab.com answers, with the server's own path.
        let found = r#"{"data":{"project":{"repository":{"tree":{"lastCommit":{"sha":"822e3e916d824a5f","author":{"avatarUrl":"/uploads/-/system/user/avatar/21906458/avatar.png?v=1"}}}}}}}"#;
        assert_eq!(read("822e3e9", found), Answer::Picture("https://git.corp:8443/uploads/-/system/user/avatar/21906458/avatar.png?v=1".into()));
        assert_eq!(read("1111111", found), Answer::Next);
        let unlinked = r#"{"data":{"project":{"repository":{"tree":{"lastCommit":{"sha":"822e3e9","author":null}}}}}}"#;
        assert_eq!(read("822e3e9", unlinked), Answer::Nothing);
        let gravatar = r#"{"data":{"project":{"repository":{"tree":{"lastCommit":{"sha":"822e3e9","author":{"avatarUrl":"https://secure.gravatar.com/avatar/ab?s=80"}}}}}}}"#;
        assert_eq!(read("822e3e9", gravatar), Answer::Nothing);
        assert_eq!(read("822e3e9", r#"{"data":{"project":{"repository":{"tree":{"lastCommit":null}}}}}"#), Answer::Next);
        assert_eq!(read("822e3e9", r#"{"data":{"project":null}}"#), Answer::Next);
        assert_eq!(read("822e3e9", r#"{"errors":[{"message":"Field 'tree' doesn't exist"}]}"#), Answer::Next);
        assert_eq!(super::read(Reading::Commit("822e3e9".into()), &gl, "x@y.z", 404, false, b""), Answer::Next);
        assert_eq!(super::read(Reading::Commit("822e3e9".into()), &gl, "x@y.z", 401, false, b""), Answer::Failed);
    }

    #[test]
    fn gitlab_gravatar_and_stock_pictures_are_not_loaded() {
        let gl = Place::new(HostKind::Gitlab, "gitlab.com", "a/b");
        // What gitlab.com answers for an email it doesn't know.
        let gravatar = br#"{"avatar_url":"https://secure.gravatar.com/avatar/72a7db37?s=192&d=identicon"}"#;
        assert_eq!(read(Reading::Avatar, &gl, "x@y.z", 200, false, gravatar), Answer::Nothing);
        let stock = br#"{"avatar_url":"https://git.corp/assets/no_avatar-849f9c04.png"}"#;
        assert_eq!(read(Reading::Avatar, &Place::new(HostKind::Gitlab, "git.corp", "a/b"), "x@y.z", 200, false, stock), Answer::Nothing);
        let own = br#"{"avatar_url":"https://gitlab.com/uploads/-/system/user/avatar/1/avatar.png?width=96"}"#;
        assert_eq!(read(Reading::Avatar, &gl, "x@y.z", 200, false, own), Answer::Picture("https://gitlab.com/uploads/-/system/user/avatar/1/avatar.png?width=96".into()));
        assert_eq!(read(Reading::Avatar, &gl, "x@y.z", 200, false, br#"{"avatar_url":null}"#), Answer::Nothing);
    }

    #[test]
    fn pictures_only_from_the_host_or_githubs_picture_host() {
        let gh = github();
        assert!(picture_allowed("https://avatars.githubusercontent.com/u/1?v=4", &gh));
        assert!(!picture_allowed("http://avatars.githubusercontent.com/u/1?v=4", &gh));
        assert!(!picture_allowed("https://evil.example/u/1", &gh));
        assert!(!picture_allowed("https://www.gravatar.com/avatar/abc", &gh));
        let gl = Place::new(HostKind::Gitlab, "git.corp:8443", "a/b");
        assert!(picture_allowed("https://git.corp:8443/uploads/-/system/user/avatar/3/a.png", &gl));
        assert!(picture_allowed("https://cdn.git.corp/uploads/a.png", &gl));
        assert!(!picture_allowed("https://avatars.githubusercontent.com/u/1", &gl));
        assert!(!picture_allowed("https://notgit.corp/a.png", &gl));
        let ghe = Place::new(HostKind::Github, "ghe.corp", "o/r");
        assert!(picture_allowed("https://avatars.ghe.corp/u/3?v=4", &ghe));
        assert!(!picture_allowed("https://avatars.githubusercontent.com/u/3", &ghe));
    }

    #[test]
    fn forgejo_pictures_only_from_the_host_and_never_by_email_hash() {
        let p = forgejo();
        assert!(picture_allowed("https://git.corp:8443/avatars/561ee781e72b", &p));
        assert!(picture_allowed("https://git.corp:8443/api/v1/people/anna/avatar", &p));
        for refused in [
            "http://git.corp:8443/avatars/561ee781e72b",
            "https://codeberg.org/avatars/561ee781e72b",
            "https://git.corp:8443@evil.example/avatars/561ee781e72b",
            "https://avatars.githubusercontent.com/u/1",
            "https://secure.gravatar.com/avatar/72a7db37?d=identicon",
            "https://seccdn.libravatar.org/avatar/72a7db37?d=identicon",
            // Redirects to Gravatar, Libravatar or the email domain's server.
            "https://git.corp:8443/avatar/72a7db3757f0",
            "https://git.corp:8443/avatar/72a7db3757f0?size=96",
            "https://git.corp:8443/assets/img/avatar_default.png",
        ] {
            assert!(!picture_allowed(refused, &p), "{refused}");
        }
        // Another host's addresses of that shape are none of these.
        assert!(picture_allowed("https://gitlab.com/avatar/72a7db3757f0", &Place::new(HostKind::Gitlab, "gitlab.com", "a/b")));
    }

    fn sent(way: &Download) -> (String, Option<String>) {
        let r = way.request();
        assert_eq!((r.method, r.body.is_none()), ("GET", true));
        (r.url.clone(), r.header("Authorization").map(str::to_string))
    }

    #[test]
    fn the_sign_in_goes_to_the_repositorys_own_host_only() {
        let token = |url: &str, place: &Place| sent(&Download::new(url, place, Some("tok"))).1;
        let p = forgejo();
        assert_eq!(token("https://git.corp:8443/avatars/a1", &p).as_deref(), Some("token tok"));
        assert_eq!(token("HTTPS://Git.Corp:8443/avatars/a1", &p).as_deref(), Some("token tok"));
        for other in [
            "http://git.corp:8443/avatars/a1",
            "https://git.corp/avatars/a1",
            "https://git.corp:9443/avatars/a1",
            "https://cdn.git.corp:8443/avatars/a1",
            "https://git.corp.evil.example:8443/avatars/a1",
            "https://git.corp:8443@evil.example/avatars/a1",
            "https://evil.example/https://git.corp:8443/a1",
            "https://evil.example?https://git.corp:8443/a1",
        ] {
            assert_eq!(token(other, &p), None, "{other}");
        }
        // The usual port, written out or not.
        let plain = Place::new(HostKind::Gitea, "codeberg.org", "a/b");
        assert_eq!(token("https://codeberg.org:443/avatars/a1", &plain).as_deref(), Some("token tok"));
        assert_eq!(token("https://codeberg.org:8443/avatars/a1", &plain), None);
        // Not signed in: nothing, and never an empty token.
        assert_eq!(sent(&Download::new("https://codeberg.org/avatars/a1", &plain, None)).1, None);
        assert_eq!(sent(&Download::new("https://codeberg.org/avatars/a1", &plain, Some(""))).1, None);
        // GitHub's and GitLab's pictures need none, so they get none.
        assert_eq!(token("https://avatars.githubusercontent.com/u/1?v=4", &github()), None);
        assert_eq!(token("https://ghe.corp/avatars/u/1", &Place::new(HostKind::Github, "ghe.corp", "o/r")), None);
        assert_eq!(token("https://gitlab.com/uploads/a.png", &Place::new(HostKind::Gitlab, "gitlab.com", "a/b")), None);
    }

    #[test]
    fn the_sign_in_stays_behind_when_a_redirect_leaves_the_host() {
        let p = forgejo();
        let start = || Download::new("https://git.corp:8443/avatars/a1", &p, Some("tok"));
        let mut way = start();
        assert!(way.follow("/storage/a1"));
        assert_eq!(sent(&way), ("https://git.corp:8443/storage/a1".into(), Some("token tok".into())));
        assert!(way.follow("https://storage.corp/b/a1?sig=1"));
        assert_eq!(sent(&way), ("https://storage.corp/b/a1?sig=1".into(), None));
        // Back on the host, but where someone else said to go.
        assert!(way.follow("https://git.corp:8443/api/v1/user"));
        assert_eq!(sent(&way), ("https://git.corp:8443/api/v1/user".into(), None));
        // That were three.
        assert!(!way.follow("/storage/a1"));
        // Another port or a name below is another host.
        for other in ["https://git.corp/a1", "https://cdn.git.corp:8443/a1", "//git.corp:9443/a1"] {
            let mut way = start();
            assert!(way.follow(other), "{other}");
            assert_eq!(sent(&way).1, None, "{other}");
        }
        for refused in ["http://git.corp:8443/a1", "https://secure.gravatar.com/avatar/ab", "https://seccdn.libravatar.org/avatar/ab", "/avatar/72a7db3757f0", "/assets/img/avatar_default.png", "a1"] {
            let mut way = start();
            assert!(!way.follow(refused), "{refused}");
            assert_eq!(way, start());
        }
    }

    #[test]
    fn a_size_a_forgejo_refuses_is_not_the_end() {
        let p = forgejo();
        assert_eq!(addresses("https://git.corp:8443/avatars/a1", &p), ["https://git.corp:8443/avatars/a1?size=128", "https://git.corp:8443/avatars/a1"]);
        assert_eq!(addresses("https://git.corp:8443/avatars/a1?size=64", &p), ["https://git.corp:8443/avatars/a1?size=64"]);
        assert_eq!(addresses("https://git.corp:8443/api/v1/people/anna/avatar", &p), ["https://git.corp:8443/api/v1/people/anna/avatar"]);
        assert_eq!(addresses("https://avatars.githubusercontent.com/u/1?v=4", &github()), ["https://avatars.githubusercontent.com/u/1?v=4&s=96"]);
    }

    #[test]
    fn redirects_stay_on_https_and_away_from_gravatar() {
        let from = "https://git.corp:8443/uploads/a.png";
        assert_eq!(redirect(from, "/system/a.png").as_deref(), Some("https://git.corp:8443/system/a.png"));
        assert_eq!(redirect(from, "https://storage.corp/b/a.png?sig=1").as_deref(), Some("https://storage.corp/b/a.png?sig=1"));
        assert_eq!(redirect(from, "//storage.corp/a.png").as_deref(), Some("https://storage.corp/a.png"));
        assert_eq!(redirect(from, "http://storage.corp/a.png"), None);
        assert_eq!(redirect(from, "https://secure.gravatar.com/avatar/abc"), None);
        assert_eq!(redirect(from, "file:///etc/passwd"), None);
        assert_eq!(redirect(from, "a.png"), None);
    }

    #[test]
    fn asks_github_for_the_size_kept() {
        assert_eq!(sized("https://avatars.githubusercontent.com/u/1?v=4"), "https://avatars.githubusercontent.com/u/1?v=4&s=96");
        assert_eq!(sized("https://avatars.githubusercontent.com/u/1?v=4&s=40"), "https://avatars.githubusercontent.com/u/1?v=4&s=40");
        assert_eq!(sized("https://gitlab.com/uploads/-/system/user/avatar/1/avatar.png?v=2&width=96"), "https://gitlab.com/uploads/-/system/user/avatar/1/avatar.png?v=2&width=96");
        assert_eq!(sized("https://gitlab.com/uploads/-/system/user/avatar/1/avatar.png?v=2"), "https://gitlab.com/uploads/-/system/user/avatar/1/avatar.png?v=2&width=96");
        assert_eq!(sized("https://git.corp/other.png"), "https://git.corp/other.png");
    }

    #[test]
    fn recognizes_pictures_by_their_first_bytes() {
        assert!(looks_like_picture(b"\x89PNG\r\n\x1a\n...."));
        assert!(looks_like_picture(b"\xff\xd8\xff\xe0...."));
        assert!(looks_like_picture(b"GIF89a...."));
        assert!(looks_like_picture(b"RIFF\0\0\0\0WEBPVP8 "));
        assert!(!looks_like_picture(b"<!DOCTYPE html><html>"));
        assert!(!looks_like_picture(b"<svg xmlns="));
        assert!(!looks_like_picture(b""));
    }

    #[test]
    fn recent_commits_on_github_and_forgejo() {
        let url = |place: &Place, people: usize| recent_commits_request(place, people, None).map(|r| r.url);
        assert_eq!(url(&github(), 3).as_deref(), Some("https://api.github.com/repos/cli/cli/commits?per_page=100"));
        // One or two are asked for by email.
        assert_eq!(url(&github(), 2), None);
        assert_eq!(recent_commits_request(&Place::new(HostKind::Gitlab, "gitlab.com", "a/b"), 3, Some("t")), None);
        // Forgejo can't, so there one person is enough.
        let r = recent_commits_request(&forgejo(), 1, Some("tok")).unwrap();
        assert_eq!(r.url, "https://git.corp:8443/api/v1/repos/team/app/commits?limit=50&stat=false&verification=false&files=false");
        assert_eq!(r.header("Authorization"), Some("token tok"));
        assert_eq!(url(&forgejo(), 0), None);
        assert_eq!(url(&Place::new(HostKind::Gitea, "evil.com/x?", "a/b"), 1), None);
    }

    #[test]
    fn a_refused_token_is_not_sent_for_every_person() {
        for status in [401, 403, 404, 409] {
            assert!(closed(&forgejo(), status), "{status}");
        }
        assert!(!closed(&forgejo(), 200) && !closed(&forgejo(), 502));
        assert!(closed(&github(), 404) && !closed(&github(), 401));
    }
}
