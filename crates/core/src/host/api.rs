//! HostAPI.swift: host API calls for sign-in, SSH keys and errors, plus the
//! request type and URL helpers the other host modules share. Builds
//! requests and reads responses; the app does the actual networking.

use serde_json::{Map, Value};

use super::account::HostAccount;
use crate::remote_links::HostKind;
use crate::semantic_version::trim_spaces;

/// An HTTP request for the app to send (Swift `URLRequest`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// "GET", "POST" or "PUT".
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub timeout_secs: u64,
}

impl Request {
    pub fn get(url: String) -> Self {
        Self { method: "GET", url, headers: Vec::new(), body: None, timeout_secs: 60 }
    }

    /// The value of a header, the name matched case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// Sets a header, replacing one of the same name.
    pub fn set_header(&mut self, name: &str, value: &str) {
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self.headers.push((name.to_string(), value.to_string()));
    }

    /// The body as text (lossy), for logs and tests.
    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(self.body.as_deref().unwrap_or_default()).into_owned()
    }

    pub(crate) fn post_json(mut self, body: Map<String, Value>) -> Self {
        self.method = "POST";
        self.set_header("Content-Type", "application/json");
        self.body = Some(Value::Object(body).to_string().into_bytes());
        self
    }
}

/// API base for a host: api.github.com for github.com, /api/v3 on GitHub
/// Enterprise, /api/v4 on GitLab, /api/v1 on Gitea and Forgejo.
pub fn api_base(kind: HostKind, host: &str) -> String {
    match kind {
        HostKind::Github if host == "github.com" => "https://api.github.com".to_string(),
        HostKind::Github => format!("https://{host}/api/v3"),
        HostKind::Gitlab => format!("https://{host}/api/v4"),
        HostKind::Gitea => format!("https://{host}/api/v1"),
    }
}

/// `https://<host><rest>`, or None when `host` isn't a normalized host
/// (see `HostAccount::normalize_host`) or the result isn't a valid URL. Every
/// request builder goes through here, so a token only ever goes to a real
/// host name.
pub(crate) fn host_url(host: &str, url: String) -> Option<String> {
    if HostAccount::normalize_host(host).as_deref() != Some(host) {
        return None;
    }
    UrlParts::parse(&url)?;
    Some(url)
}

/// GET the signed-in user, to check a token and learn the account name.
pub fn current_user_request(kind: HostKind, host: &str, token: &str) -> Option<Request> {
    let url = host_url(host, api_base(kind, host) + "/user")?;
    Some(authorized(url, kind, token))
}

/// Account name from a /user response: `login` on GitHub and Gitea,
/// `username` on GitLab.
pub fn parse_username(data: &[u8], kind: HostKind) -> Option<String> {
    let obj = json_object(data)?;
    let name = obj.get(if kind == HostKind::Gitlab { "username" } else { "login" })?.as_str()?;
    (!name.is_empty()).then(|| name.to_string())
}

// ------------------------------------------------------------------ SSH keys

/// POST /user/keys, on GitHub and GitLab alike (needs `kind.ssh_key_scope()`).
/// GitLab keys are marked for sign-in only (`usage_type`), since the app
/// doesn't sign commits with them. None where keys can't be added.
pub fn add_ssh_key_request(kind: HostKind, host: &str, token: &str, title: &str, public_key: &str) -> Option<Request> {
    if !kind.can_add_ssh_key() {
        return None;
    }
    let url = host_url(host, api_base(kind, host) + "/user/keys")?;
    let mut body = Map::new();
    body.insert("title".into(), title.into());
    body.insert("key".into(), public_key.trim().into());
    if kind == HostKind::Gitlab {
        body.insert("usage_type".into(), "auth".into());
    }
    Some(authorized(url, kind, token).post_json(body))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddKeyResult {
    Added,
    /// The token works but may not add keys: an older sign-in without
    /// `write:public_key` (GitHub) or `api` (GitLab).
    MissingScope,
    /// The token is no longer valid.
    SignedOut,
    Failed(String),
}

/// Reads the answer to `add_ssh_key_request`. `granted_scopes` is GitHub's
/// X-OAuth-Scopes header, when there is one.
pub fn parse_add_ssh_key(status: u16, data: &[u8], kind: HostKind, granted_scopes: Option<&str>) -> AddKeyResult {
    match status {
        200..=299 => AddKeyResult::Added,
        401 => AddKeyResult::SignedOut,
        403 | 404 => {
            // GitHub answers 404 when a scope is missing, and lists the
            // token's scopes in a header; fine-grained tokens have no such
            // header.
            if kind == HostKind::Github
                && let Some(granted) = granted_scopes
            {
                let has = granted.split(',').map(trim_spaces).any(|s| s == "write:public_key" || s == "admin:public_key");
                if !has {
                    return AddKeyResult::MissingScope;
                }
                return AddKeyResult::Failed(error_message(data).unwrap_or_else(|| format!("HTTP {status}")));
            }
            AddKeyResult::MissingScope
        }
        _ => AddKeyResult::Failed(error_message(data).unwrap_or_else(|| format!("HTTP {status}"))),
    }
}

/// The human part of an API error: GitHub's `errors[].message` or
/// `message`, GitLab's `message` (a string, a list or `{field: [problems]}`).
pub fn error_message(data: &[u8]) -> Option<String> {
    let obj = json_object(data)?;
    if let Some(errors) = obj.get("errors").and_then(objects) {
        let messages: Vec<&str> = errors.iter().filter_map(|e| e.get("message")?.as_str()).collect();
        if !messages.is_empty() {
            return Some(messages.join("; "));
        }
    }
    match obj.get("message") {
        Some(Value::String(s)) => return Some(s.clone()),
        Some(m @ Value::Array(_)) => {
            if let Some(list) = strings(m).filter(|l| !l.is_empty()) {
                return Some(list.join("; "));
            }
        }
        Some(Value::Object(fields)) => {
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .filter_map(|k| strings(&fields[k]).map(|p| format!("{k} {}", p.join(", "))))
                .collect();
            return Some(parts.join("; "));
        }
        _ => {}
    }
    obj.get("error_description").and_then(Value::as_str).or_else(|| obj.get("error").and_then(Value::as_str)).map(str::to_string)
}

/// Where to create a personal access token with the scopes git-cowork needs.
pub fn new_token_page(kind: HostKind, host: &str) -> Option<String> {
    let scopes = kind.scopes().join(",");
    let url = match kind {
        HostKind::Github => format!("https://{host}/settings/tokens/new?scopes={scopes}&description=git-cowork"),
        HostKind::Gitlab => format!("https://{host}/-/user_settings/personal_access_tokens?name=git-cowork&scopes={scopes}"),
        HostKind::Gitea => format!("https://{host}/user/settings/applications"),
    };
    host_url(host, url)
}

/// The host turned the token down: expired, revoked, or not allowed.
pub fn rejects_token(status: u16) -> bool {
    status == 401 || status == 403
}

/// The `Authorization` header each host wants for a token.
pub(crate) fn authorization(kind: HostKind, token: &str) -> String {
    if kind == HostKind::Gitea { format!("token {token}") } else { format!("Bearer {token}") }
}

/// Adds the token and Accept header each host wants.
pub fn authorized(url: String, kind: HostKind, token: &str) -> Request {
    let mut r = Request::get(url);
    r.set_header("Authorization", &authorization(kind, token));
    r.set_header("Accept", if kind == HostKind::Github { "application/vnd.github+json" } else { "application/json" });
    r.timeout_secs = 20;
    r
}

/// http(s) only: these links come from the server or from whoever reports
/// CI, and are opened in the browser.
pub fn web_url(s: &str) -> Option<String> {
    let parts = UrlParts::parse(s)?;
    matches!(parts.scheme.as_str(), "https" | "http").then(|| s.to_string())
}

// ------------------------------------------------------------------ URLs

/// The pieces of an absolute URL that decide where a request goes. Rejects
/// what Foundation's `URL(string:)` would (spaces, control characters,
/// quotes, backslashes, non-ASCII), and URLs without a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UrlParts {
    /// Lowercased.
    pub scheme: String,
    /// Lowercased, without user info and port.
    pub host: String,
    /// As written; None when the URL gives none.
    pub port: Option<u16>,
    /// "" when the URL has no path.
    pub path: String,
}

impl UrlParts {
    pub fn parse(s: &str) -> Option<Self> {
        if !s.bytes().all(url_byte) {
            return None;
        }
        let (scheme, rest) = s.split_once("://")?;
        let mut sc = scheme.chars();
        if !sc.next()?.is_ascii_alphabetic() || !sc.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
            return None;
        }
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        let (host, port) = if let Some(v6) = host_port.strip_prefix('[') {
            let (h, after) = v6.split_once(']')?;
            (format!("[{h}]"), after.strip_prefix(':'))
        } else {
            match host_port.split_once(':') {
                Some((h, p)) => (h.to_string(), Some(p)),
                None => (host_port.to_string(), None),
            }
        };
        if host.is_empty() {
            return None;
        }
        let port = match port {
            None | Some("") => None,
            Some(p) if p.bytes().all(|b| b.is_ascii_digit()) => Some(p.parse::<u16>().ok()?),
            Some(_) => return None,
        };
        let path = &tail[..tail.find(['?', '#']).unwrap_or(tail.len())];
        Some(Self { scheme: scheme.to_ascii_lowercase(), host: host.to_ascii_lowercase(), port, path: path.to_string() })
    }
}

/// Bytes allowed anywhere in a URL as Foundation reads it.
fn url_byte(b: u8) -> bool {
    b.is_ascii_graphic() && !matches!(b, b'"' | b'<' | b'>' | b'\\' | b'^' | b'`' | b'{' | b'|' | b'}')
}

/// Percent-encodes everything but `A-Za-z0-9-._~`, as `%XX` with upper-case
/// hex like Foundation.
pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// ------------------------------------------------------------------ JSON

pub(crate) fn json(data: &[u8]) -> Option<Value> {
    serde_json::from_slice(data).ok()
}

pub(crate) fn json_object(data: &[u8]) -> Option<Map<String, Value>> {
    match json(data)? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// Swift's `as? [[String: Any]]`: a list of objects, None if any entry isn't one.
pub(crate) fn objects(v: &Value) -> Option<Vec<&Map<String, Value>>> {
    v.as_array()?.iter().map(Value::as_object).collect()
}

/// Swift's `as? [String]`: None if any entry isn't a string.
pub(crate) fn strings(v: &Value) -> Option<Vec<&str>> {
    v.as_array()?.iter().map(Value::as_str).collect()
}

/// Swift's `as? Int` on a JSON number (whole numbers only).
pub(crate) fn int(v: Option<&Value>) -> Option<i64> {
    let v = v?;
    v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9.0e18).map(|f| f as i64))
}

pub(crate) fn string<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key)?.as_str()
}

pub(crate) fn object<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a Map<String, Value>> {
    obj.get(key)?.as_object()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_bases() {
        assert_eq!(api_base(HostKind::Github, "github.com"), "https://api.github.com");
        assert_eq!(api_base(HostKind::Github, "ghe.corp.com"), "https://ghe.corp.com/api/v3");
        assert_eq!(api_base(HostKind::Gitlab, "gitlab.com"), "https://gitlab.com/api/v4");
        assert_eq!(api_base(HostKind::Gitea, "codeberg.org"), "https://codeberg.org/api/v1");
    }

    #[test]
    fn current_user_request() {
        let gh = super::current_user_request(HostKind::Github, "github.com", "t1").unwrap();
        assert_eq!(gh.url, "https://api.github.com/user");
        assert_eq!(gh.header("Authorization"), Some("Bearer t1"));
        let gitea = super::current_user_request(HostKind::Gitea, "codeberg.org", "t2").unwrap();
        assert_eq!(gitea.header("authorization"), Some("token t2"));
        assert_eq!(gitea.timeout_secs, 20);
        // A host that isn't a plain host name gets no token.
        assert_eq!(super::current_user_request(HostKind::Gitea, "evil.com/x?", "t"), None);
    }

    #[test]
    fn parses_usernames() {
        assert_eq!(parse_username(br#"{"login":"octo","id":1}"#, HostKind::Github).as_deref(), Some("octo"));
        assert_eq!(parse_username(br#"{"username":"anna","name":"Anna"}"#, HostKind::Gitlab).as_deref(), Some("anna"));
        assert_eq!(parse_username(br#"{"message":"Bad credentials"}"#, HostKind::Github), None);
        assert_eq!(parse_username(b"not json", HostKind::Gitea), None);
    }

    fn body(r: &Request) -> Value {
        serde_json::from_slice(r.body.as_deref().unwrap()).unwrap()
    }

    #[test]
    fn add_ssh_key_requests() {
        let gh = add_ssh_key_request(HostKind::Github, "github.com", "t1", "git-cowork on Mac", "ssh-ed25519 AAAA c\n").unwrap();
        assert_eq!(gh.url, "https://api.github.com/user/keys");
        assert_eq!(gh.method, "POST");
        assert_eq!(gh.header("Authorization"), Some("Bearer t1"));
        assert_eq!(gh.header("Content-Type"), Some("application/json"));
        assert_eq!(body(&gh), serde_json::json!({"key": "ssh-ed25519 AAAA c", "title": "git-cowork on Mac"}));

        let gl = add_ssh_key_request(HostKind::Gitlab, "gitlab.example.com", "t2", "k", "ssh-ed25519 BBBB").unwrap();
        assert_eq!(gl.url, "https://gitlab.example.com/api/v4/user/keys");
        assert_eq!(body(&gl), serde_json::json!({"key": "ssh-ed25519 BBBB", "title": "k", "usage_type": "auth"}));

        assert_eq!(add_ssh_key_request(HostKind::Gitea, "codeberg.org", "t", "k", "k"), None);
    }

    #[test]
    fn parses_add_ssh_key_answers() {
        let parse = |status: u16, body: &str, kind: HostKind, scopes: Option<&str>| parse_add_ssh_key(status, body.as_bytes(), kind, scopes);
        let gh = HostKind::Github;
        assert_eq!(parse(201, r#"{"id":1,"key":"ssh-ed25519 AAAA","title":"t"}"#, gh, None), AddKeyResult::Added);
        assert_eq!(parse(401, r#"{"message":"Bad credentials"}"#, gh, None), AddKeyResult::SignedOut);
        // GitHub: token from before write:public_key was asked for.
        assert_eq!(parse(404, r#"{"message":"Not Found"}"#, gh, Some("read:org, repo, workflow")), AddKeyResult::MissingScope);
        assert_eq!(parse(404, r#"{"message":"Not Found"}"#, gh, Some("repo, write:public_key")), AddKeyResult::Failed("Not Found".into()));
        assert_eq!(parse(403, r#"{"message":"Resource not accessible by personal access token"}"#, gh, None), AddKeyResult::MissingScope);
        assert_eq!(
            parse(422, r#"{"message":"Validation Failed","errors":[{"resource":"PublicKey","code":"custom","field":"key","message":"key is already in use"}]}"#, gh, None),
            AddKeyResult::Failed("key is already in use".into())
        );
        // GitLab
        let gl = HostKind::Gitlab;
        assert_eq!(parse(403, r#"{"error":"insufficient_scope"}"#, gl, None), AddKeyResult::MissingScope);
        assert_eq!(
            parse(400, r#"{"message":{"fingerprint":["has already been taken"],"key":["has already been taken"]}}"#, gl, None),
            AddKeyResult::Failed("fingerprint has already been taken; key has already been taken".into())
        );
        assert_eq!(parse(500, "oops", gl, None), AddKeyResult::Failed("HTTP 500".into()));
    }

    #[test]
    fn token_pages() {
        assert_eq!(
            new_token_page(HostKind::Github, "github.com").as_deref(),
            Some("https://github.com/settings/tokens/new?scopes=repo,workflow,read:org,write:public_key&description=git-cowork")
        );
        assert_eq!(new_token_page(HostKind::Gitea, "codeberg.org").as_deref(), Some("https://codeberg.org/user/settings/applications"));
        assert!(rejects_token(401) && rejects_token(403) && !rejects_token(404));
    }

    #[test]
    fn url_parts() {
        let p = UrlParts::parse("https://User@Git.Corp:8443/api/v4?x=1#y").unwrap();
        assert_eq!((p.scheme.as_str(), p.host.as_str(), p.port, p.path.as_str()), ("https", "git.corp", Some(8443), "/api/v4"));
        let p = UrlParts::parse("https://api.github.com@evil.example/user").unwrap();
        assert_eq!(p.host, "evil.example");
        assert_eq!(UrlParts::parse("https://api.github.com").unwrap().path, "");
        assert_eq!(UrlParts::parse("javascript:alert(1)"), None);
        assert_eq!(UrlParts::parse("https://a b/"), None);
        assert_eq!(UrlParts::parse("https:///x"), None);
        assert_eq!(UrlParts::parse("https://a:99999/"), None);
        assert_eq!(web_url("file:///etc/passwd"), None);
        assert_eq!(web_url("HTTP://x.org/a").as_deref(), Some("HTTP://x.org/a"));
    }

    #[test]
    fn percent_encodes_like_foundation() {
        assert_eq!(percent_encode("a b/ü?~"), "a%20b%2F%C3%BC%3F~");
    }
}
