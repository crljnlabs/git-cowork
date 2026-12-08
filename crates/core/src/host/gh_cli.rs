//! The GitHub CLI's sign-ins (Linux addition, not on the Mac): an account
//! added from `gh` keeps no token of its own; every use asks
//! `gh auth token --hostname H --user U`, so gh's own refreshes and sign-out
//! apply. This module reads `gh auth status --json hosts`.

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhLogin {
    pub host: String,
    pub login: String,
    /// gh's active account for this host.
    pub active: bool,
    /// gh could use the token (state "success"); else its error.
    pub problem: Option<String>,
}

/// `{"hosts":{"github.com":[{"login":"octo","active":true,"state":"success",…}]}}`,
/// sorted by host, then active first. Entries without a login are skipped.
pub fn parse_status(json: &str) -> Vec<GhLogin> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let Some(hosts) = v.get("hosts").and_then(Value::as_object) else { return Vec::new() };
    let mut out = Vec::new();
    for (host, entries) in hosts {
        for e in entries.as_array().into_iter().flatten() {
            let Some(login) = e.get("login").and_then(Value::as_str).filter(|l| !l.is_empty()) else { continue };
            let state = e.get("state").and_then(Value::as_str).unwrap_or("");
            let problem = (state != "success").then(|| {
                let error = e.get("error").and_then(Value::as_str).unwrap_or("").trim();
                if error.is_empty() { format!("gh reports {}", if state.is_empty() { "a problem" } else { state }) } else { error.to_string() }
            });
            let host = e.get("host").and_then(Value::as_str).unwrap_or(host);
            out.push(GhLogin { host: host.to_lowercase(), login: login.to_string(), active: e.get("active").and_then(Value::as_bool).unwrap_or(false), problem });
        }
    }
    out.sort_by(|a, b| a.host.cmp(&b.host).then(b.active.cmp(&a.active)).then(a.login.cmp(&b.login)));
    out
}

/// Arguments for the token of one account. Never with `--show-token`
/// output parsing: the token is gh's whole stdout.
pub fn token_args<'a>(host: &'a str, login: &'a str) -> [&'a str; 6] {
    ["auth", "token", "--hostname", host, "--user", login]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_gh_status() {
        let json = r#"{"hosts":{
            "github.com":[
                {"state":"success","active":false,"host":"github.com","login":"work","tokenSource":"keyring","scopes":"repo","gitProtocol":"https"},
                {"state":"success","active":true,"host":"github.com","login":"anna","tokenSource":"keyring","scopes":"gist, read:org, repo","gitProtocol":"https"}],
            "GHE.corp":[{"state":"error","error":"HTTP 401: Bad credentials","active":true,"host":"GHE.corp","login":"a.b"}],
            "x.org":[{"state":"timeout","active":true,"host":"x.org","login":"c"},{"state":"success","active":false}]}}"#;
        let l = parse_status(json);
        let short: Vec<(&str, &str, bool, Option<&str>)> = l.iter().map(|g| (g.host.as_str(), g.login.as_str(), g.active, g.problem.as_deref())).collect();
        assert_eq!(
            short,
            [
                ("ghe.corp", "a.b", true, Some("HTTP 401: Bad credentials")),
                ("github.com", "anna", true, None),
                ("github.com", "work", false, None),
                ("x.org", "c", true, Some("gh reports timeout")),
            ]
        );
        assert!(parse_status("").is_empty());
        assert!(parse_status(r#"{"hosts":{}}"#).is_empty());
        assert_eq!(token_args("github.com", "anna"), ["auth", "token", "--hostname", "github.com", "--user", "anna"]);
    }
}
