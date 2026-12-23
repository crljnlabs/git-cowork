//! Browser sign-in at Gitea and Forgejo (this app's own addition; the Mac
//! app only takes pasted tokens there). They have no device flow, but every
//! one of them knows a few git programs from the start, so nobody has to
//! register anything: the app opens the server's page in the browser, the
//! user approves, and the browser brings a code back to a port on this
//! computer (OAuth 2.0 for native apps, RFC 8252, with PKCE, RFC 7636).
//!
//! The app listens on the port and sends the requests; this builds and
//! reads what goes over the wire.

use sha2::{Digest, Sha256};

use super::api::{host_url, percent_encode, Request};
use super::device_flow;
use crate::remote_links::HostKind;

/// The ID every Gitea (since 1.21) and Forgejo has for
/// `git-credential-oauth`, unless its admin took it out
/// (`[oauth2] DEFAULT_APPLICATIONS`). It is meant for git programs in
/// general, public, and answers only to 127.0.0.1. The server's page calls
/// the app by that name.
pub const CLIENT_ID: &str = "a4792ccc-144e-407e-86c9-5e7d8d9c3269";

/// One sign-in, from opening the browser to the code.
#[derive(Clone)]
pub struct BrowserFlow {
    host: String,
    port: u16,
    /// Comes back with the code: an answer without it isn't to this sign-in.
    state: String,
    /// Proves to the server that the code's reader is who asked for it.
    verifier: String,
}

/// What the browser brings back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Code(String),
    Denied,
    Failed(String),
}

impl BrowserFlow {
    /// `port`: where the app listens on 127.0.0.1. `random`: fresh from the
    /// system's random generator.
    pub fn new(host: &str, port: u16, random: &[u8; 64]) -> Self {
        let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        Self { host: host.to_string(), port, state: hex(&random[..32]), verifier: hex(&random[32..]) }
    }

    fn redirect(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The server's page to open in the browser. None when the host isn't a
    /// normalized host name.
    pub fn page(&self) -> Option<String> {
        let fields = [
            ("client_id", CLIENT_ID),
            ("code_challenge", &base64_url(&Sha256::digest(self.verifier.as_bytes()))),
            ("code_challenge_method", "S256"),
            ("redirect_uri", &self.redirect()),
            ("response_type", "code"),
            ("scope", &device_flow::scopes(HostKind::Gitea)),
            ("state", &self.state),
        ];
        let query = fields.iter().map(|(k, v)| format!("{k}={}", percent_encode(v))).collect::<Vec<_>>().join("&");
        host_url(&self.host, format!("https://{}/login/oauth/authorize?{query}", self.host))
    }

    /// Reads the first line of a request to the port. None for anything but
    /// the answer to this sign-in: a browser also asks for an icon, and
    /// other programs on this computer can reach the port too.
    pub fn answer(&self, request_line: &str) -> Option<Answer> {
        let mut words = request_line.split_whitespace();
        let ("GET", Some(target)) = (words.next()?, words.next()) else { return None };
        let query = target.strip_prefix("/?")?;
        let value = |name: &str| query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('=')).map(decode);
        if value("state")? != self.state {
            return None;
        }
        if let Some(error) = value("error") {
            if error == "access_denied" {
                return Some(Answer::Denied);
            }
            return Some(Answer::Failed(match value("error_description").filter(|d| !d.is_empty()) {
                Some(detail) => format!("{detail} ({error})"),
                None => error,
            }));
        }
        value("code").filter(|c| !c.is_empty()).map(Answer::Code)
    }

    /// Trades the code for tokens; the answer reads like a device flow's
    /// (`device_flow::parse_poll`).
    pub fn token_request(&self, code: &str) -> Option<Request> {
        device_flow::form(
            &self.host,
            device_flow::token_url(HostKind::Gitea, &self.host),
            &[
                ("client_id", CLIENT_ID),
                ("code", code),
                ("code_verifier", &self.verifier),
                ("grant_type", "authorization_code"),
                ("redirect_uri", &self.redirect()),
            ],
        )
    }
}

/// Base64 for URLs, without padding (RFC 4648, 5).
fn base64_url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    bytes
        .chunks(3)
        .flat_map(|c| {
            let n = c.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
            (0..=c.len()).map(move |i| ALPHABET[(n >> (18 - 6 * i)) as usize & 63] as char)
        })
        .collect()
}

/// A value from a query: `+` is a space, `%XX` a byte. Bytes that aren't
/// UTF-8 are replaced.
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let byte = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(byte.unwrap_or(if b[i] == b'+' { b' ' } else { b[i] }));
        i += if byte.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow() -> BrowserFlow {
        let mut random = [0u8; 64];
        random[..32].fill(0xab);
        BrowserFlow::new("git.example.com:8443", 50123, &random)
    }

    #[test]
    fn opens_the_servers_page() {
        let page = flow().page().unwrap();
        let (at, query) = page.split_once('?').unwrap();
        assert_eq!(at, "https://git.example.com:8443/login/oauth/authorize");
        let fields: Vec<&str> = query.split('&').collect();
        assert!(fields.contains(&"client_id=a4792ccc-144e-407e-86c9-5e7d8d9c3269"));
        assert!(fields.contains(&"redirect_uri=http%3A%2F%2F127.0.0.1%3A50123"));
        assert!(fields.contains(&"scope=read%3Auser%20write%3Arepository"));
        assert!(fields.contains(&format!("state={}", "ab".repeat(32)).as_str()));
        assert!(fields.contains(&"response_type=code") && fields.contains(&"code_challenge_method=S256"));
        // The verifier itself stays here until the code is traded.
        assert!(!page.contains(&"00".repeat(32)), "{page}");
        assert!(BrowserFlow::new("evil.com/x?", 1, &[0; 64]).page().is_none());
    }

    /// The example of RFC 7636, appendix B.
    #[test]
    fn challenge_is_the_verifiers_hash() {
        let hash = Sha256::digest(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(base64_url(&hash), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!((base64_url(b""), base64_url(b"f"), base64_url(b"fo")), (String::new(), "Zg".into(), "Zm8".into()));
    }

    #[test]
    fn reads_only_the_answer_to_its_question() {
        let (f, state) = (flow(), "ab".repeat(32));
        let get = |query: &str| f.answer(&format!("GET /?{query} HTTP/1.1"));
        assert_eq!(get(&format!("code=gta_x%2Fy&state={state}")), Some(Answer::Code("gta_x/y".into())));
        assert_eq!(get(&format!("state={state}&error=access_denied&error_description=no")), Some(Answer::Denied));
        assert_eq!(get(&format!("error=server_error&error_description=out+of+%C3%B6l&state={state}")), Some(Answer::Failed("out of öl (server_error)".into())));
        // Someone else's code, or none at all.
        assert_eq!(get("code=x&state=other"), None);
        assert_eq!(get("code=x"), None);
        assert_eq!(get(&format!("code=&state={state}")), None);
        for other in ["GET /favicon.ico HTTP/1.1", "GET / HTTP/1.1", "", "GET", &format!("POST /?code=x&state={state} HTTP/1.1")] {
            assert_eq!(f.answer(other), None, "{other}");
        }
    }

    #[test]
    fn decodes_odd_values() {
        assert_eq!(decode("a%2"), "a%2");
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz%41%ff"), "%zzA\u{fffd}");
        assert_eq!(decode("%ü"), "%ü");
    }

    #[test]
    fn trades_the_code_with_its_proof() {
        let r = flow().token_request("c d").unwrap();
        assert_eq!(r.url, "https://git.example.com:8443/login/oauth/access_token");
        assert_eq!(
            r.body_text(),
            format!(
                "client_id={CLIENT_ID}&code=c%20d&code_verifier={}&grant_type=authorization_code&redirect_uri=http%3A%2F%2F127.0.0.1%3A50123",
                "00".repeat(32)
            )
        );
        assert!(r.header("User-Agent").unwrap().starts_with("git-cowork/"));
    }
}
