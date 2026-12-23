//! DeviceFlow.swift: OAuth device flow (RFC 8628), the sign-in GitHub and
//! GitLab offer for apps that can't keep a secret: the app shows a short
//! code, the user approves it in the browser, and the app polls until a
//! token arrives.

use serde_json::Value;

use super::account::TokenSet;
use super::api::{host_url, json_object, percent_encode, string, Request, UrlParts};
use crate::remote_links::HostKind;

/// What the user types (or confirms) in the browser (Swift `DeviceFlow.Code`).
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    /// Same page with the code already filled in, when the host offers one.
    pub verification_url_complete: Option<String>,
    /// Seconds.
    pub expires_in: f64,
    /// Seconds between polls.
    pub interval: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Poll {
    Token(TokenSet),
    /// Not approved yet, ask again after `interval`.
    Pending,
    /// Asked too often, add 5 s to the interval.
    SlowDown,
    Denied,
    Expired,
    Failed(String),
}

/// Scopes asked for at sign-in (see `HostKind::scopes`). Device flow is built
/// in on GitHub, and on GitLab since 17.3; older GitLab servers use a pasted
/// token, Gitea and Forgejo `browser_flow`.
pub fn scopes(kind: HostKind) -> String {
    kind.scopes().join(" ")
}

/// Where a code or a refresh token becomes a token.
pub(super) fn token_url(kind: HostKind, host: &str) -> String {
    match kind {
        HostKind::Github | HostKind::Gitea => format!("https://{host}/login/oauth/access_token"),
        HostKind::Gitlab => format!("https://{host}/oauth/token"),
    }
}

/// None for Gitea and Forgejo, which have no device flow.
pub fn code_request(kind: HostKind, host: &str, client_id: &str) -> Option<Request> {
    let url = match kind {
        HostKind::Github => format!("https://{host}/login/device/code"),
        HostKind::Gitlab => format!("https://{host}/oauth/authorize_device"),
        HostKind::Gitea => return None,
    };
    form(host, url, &[("client_id", client_id), ("scope", &scopes(kind))])
}

pub fn token_request(kind: HostKind, host: &str, client_id: &str, device_code: &str) -> Option<Request> {
    form(
        host,
        token_url(kind, host),
        &[("client_id", client_id), ("device_code", device_code), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")],
    )
}

/// Renews an expiring token (GitLab's last two hours, Forgejo's one).
pub fn refresh_request(kind: HostKind, host: &str, client_id: &str, refresh_token: &str) -> Option<Request> {
    form(host, token_url(kind, host), &[("client_id", client_id), ("refresh_token", refresh_token), ("grant_type", "refresh_token")])
}

fn https_url(s: Option<&str>) -> Option<String> {
    let s = s?;
    (UrlParts::parse(s)?.scheme == "https").then(|| s.to_string())
}

pub fn parse_code(data: &[u8]) -> Option<DeviceCode> {
    let obj = json_object(data)?;
    let device = string(&obj, "device_code").filter(|s| !s.is_empty())?;
    let user = string(&obj, "user_code").filter(|s| !s.is_empty())?;
    let uri = https_url(string(&obj, "verification_uri"))?;
    Some(DeviceCode {
        device_code: device.to_string(),
        user_code: user.to_string(),
        verification_url: uri,
        verification_url_complete: https_url(string(&obj, "verification_uri_complete")),
        expires_in: number(obj.get("expires_in")).unwrap_or(900.0),
        interval: number(obj.get("interval")).unwrap_or(5.0).max(1.0),
    })
}

/// Reads a token poll answer. GitHub replies 200 with an `error` field,
/// GitLab replies 400; both are read from the body. `now` in Unix seconds.
pub fn parse_poll(data: &[u8], now: i64) -> Poll {
    let Some(obj) = json_object(data) else {
        return Poll::Failed("The server sent an answer git-cowork can't read.".into());
    };
    if let Some(access) = string(&obj, "access_token").filter(|s| !s.is_empty()) {
        let expires_at = number(obj.get("expires_in")).map(|secs| now + secs as i64);
        let refresh = string(&obj, "refresh_token").filter(|s| !s.is_empty()).map(str::to_string);
        return Poll::Token(TokenSet { access: access.to_string(), refresh, expires_at });
    }
    match string(&obj, "error") {
        Some("authorization_pending") => Poll::Pending,
        Some("slow_down") => Poll::SlowDown,
        Some("access_denied") => Poll::Denied,
        Some("expired_token") => Poll::Expired,
        Some(error) => match string(&obj, "error_description") {
            Some(detail) => Poll::Failed(format!("{detail} ({error})")),
            None => Poll::Failed(error.to_string()),
        },
        None => Poll::Failed("The server sent no token.".into()),
    }
}

// ------------------------------------------------------------------ Helpers

/// A form-encoded POST to `url`. None when `host` (which `url` is built
/// from) isn't a normalized host name or `url` isn't a valid URL.
pub fn form(host: &str, url: String, fields: &[(&str, &str)]) -> Option<Request> {
    let url = host_url(host, url)?;
    let mut r = Request::get(url);
    r.method = "POST";
    r.set_header("Content-Type", "application/x-www-form-urlencoded");
    r.set_header("Accept", "application/json"); // GitHub answers form-encoded otherwise
    // A server may list the sign-in by it, where the client ID doesn't tell.
    r.set_header("User-Agent", concat!("git-cowork/", env!("CARGO_PKG_VERSION")));
    r.body = Some(form_encode(fields).into_bytes());
    r.timeout_secs = 20;
    Some(r)
}

/// `key=value&…`, sorted by key, values percent-encoded except `A-Za-z0-9-._~`.
pub fn form_encode(fields: &[(&str, &str)]) -> String {
    let mut sorted = fields.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    sorted.iter().map(|(k, v)| format!("{k}={}", percent_encode(v))).collect::<Vec<_>>().join("&")
}

fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok().filter(|f: &f64| f.is_finite()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_request_is_form() {
        let r = code_request(HostKind::Github, "github.com", "abc").unwrap();
        assert_eq!(r.url, "https://github.com/login/device/code");
        assert_eq!(r.method, "POST");
        assert_eq!(r.header("Accept"), Some("application/json"));
        assert_eq!(r.body_text(), "client_id=abc&scope=repo%20workflow%20read%3Aorg%20write%3Apublic_key");

        let gl = token_request(HostKind::Gitlab, "gitlab.com", "c", "d").unwrap();
        assert_eq!(gl.url, "https://gitlab.com/oauth/token");
        assert_eq!(gl.body_text(), "client_id=c&device_code=d&grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code");

        let refresh = refresh_request(HostKind::Gitlab, "gitlab.com", "c", "r t").unwrap();
        assert_eq!(refresh.body_text(), "client_id=c&grant_type=refresh_token&refresh_token=r%20t");
        let gitea = refresh_request(HostKind::Gitea, "codeberg.org", "c", "r").unwrap();
        assert_eq!(gitea.url, "https://codeberg.org/login/oauth/access_token");
        assert_eq!(code_request(HostKind::Gitea, "codeberg.org", "c"), None);
    }

    #[test]
    fn parses_device_code() {
        let json = br#"
        {"device_code":"dev","user_code":"WDJB-MJHT","verification_uri":"https://github.com/login/device",
         "expires_in":899,"interval":5}
        "#;
        let code = parse_code(json).unwrap();
        assert_eq!(code.user_code, "WDJB-MJHT");
        assert_eq!(code.verification_url, "https://github.com/login/device");
        assert_eq!(code.verification_url_complete, None);
        assert_eq!(code.interval, 5.0);
        assert_eq!(code.expires_in, 899.0);
    }

    #[test]
    fn rejects_non_https_verification_page() {
        assert_eq!(parse_code(br#"{"device_code":"d","user_code":"u","verification_uri":"javascript:alert(1)"}"#), None);
        assert_eq!(parse_code(br#"{"error":"invalid_client"}"#), None);
    }

    #[test]
    fn parses_poll_answers() {
        let poll = |s: &str| parse_poll(s.as_bytes(), 0);
        assert_eq!(poll(r#"{"access_token":"gho_x","token_type":"bearer","scope":"repo"}"#), Poll::Token(TokenSet::new("gho_x")));
        assert_eq!(
            poll(r#"{"access_token":"a","refresh_token":"r","expires_in":7200}"#),
            Poll::Token(TokenSet { access: "a".into(), refresh: Some("r".into()), expires_at: Some(7200) })
        );
        assert_eq!(poll(r#"{"error":"authorization_pending"}"#), Poll::Pending);
        assert_eq!(poll(r#"{"error":"slow_down","interval":10}"#), Poll::SlowDown);
        assert_eq!(poll(r#"{"error":"access_denied"}"#), Poll::Denied);
        assert_eq!(poll(r#"{"error":"expired_token"}"#), Poll::Expired);
        assert_eq!(poll(r#"{"error":"invalid_client","error_description":"Unknown client"}"#), Poll::Failed("Unknown client (invalid_client)".into()));
        assert!(matches!(poll("<html>"), Poll::Failed(_)), "HTML should fail");
    }
}
