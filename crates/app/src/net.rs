//! Talking to a host: the Mac's URLSession, here curl. The core builds
//! requests as plain values (`host::Request`); this sends one and hands back
//! the status, headers and body.
//!
//! Everything secret goes to curl on stdin as its config (`--config -`),
//! never on the command line, where other users could read it. `-q` comes
//! first so the user's ~/.curlrc can't add anything. Redirects aren't
//! followed, so a token never travels to another host, and only HTTPS is
//! allowed.

use git_cowork_core::i18n::{tr, trf};
use std::io::{Read, Write};
use std::process::Stdio;
use std::time::{Duration, Instant};

use git_cowork_core::host::Request;

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    /// Names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers.iter().find(|(n, _)| *n == name).map(|(_, v)| v.as_str())
    }
}

/// A curl config value: in double quotes, with the escapes curl reads back.
pub fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0b}' => out.push_str("\\v"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What curl reads on stdin for `request`.
pub fn config(request: &Request) -> Result<String, String> {
    let bad = |s: &str| s.chars().any(|c| c == '\0');
    if bad(&request.url) || request.headers.iter().any(|(n, v)| bad(n) || bad(v) || n.contains(':') || n.contains('\n') || v.contains('\n')) {
        return Err(tr("The request can't be sent.").into());
    }
    let mut c = String::new();
    c.push_str(&format!("url = {}\n", quote(&request.url)));
    c.push_str(&format!("request = {}\n", quote(request.method)));
    for (n, v) in &request.headers {
        c.push_str(&format!("header = {}\n", quote(&format!("{n}: {v}"))));
    }
    if let Some(body) = &request.body {
        let text = String::from_utf8(body.clone()).map_err(|_| tr("The request can't be sent.").to_string())?;
        if bad(&text) {
            return Err(tr("The request can't be sent.").into());
        }
        // data-raw: a leading @ is text, not a file to read.
        c.push_str(&format!("data-raw = {}\n", quote(&text)));
    }
    c.push_str(&format!("max-time = {}\n", request.timeout_secs.max(1)));
    Ok(c)
}

/// The arguments, none of them secret. Only HTTPS, so a token never goes
/// over plain HTTP (the unit tests talk to a local HTTP server).
pub fn arguments() -> Vec<&'static str> {
    vec![
        "-q",
        "--silent",
        "--show-error",
        "--include",
        "--proto",
        if cfg!(test) { "=https,http" } else { "=https" },
        "--max-redirs",
        "0",
        "--max-filesize",
        "20000000",
        "--config",
        "-",
    ]
}

/// Splits curl's --include output into the final response. Interim 1xx
/// blocks (100 Continue) are skipped.
pub fn parse_output(out: &[u8]) -> Option<Response> {
    let mut rest = out;
    loop {
        let end = find(rest, b"\r\n\r\n").map(|i| (i, 4)).or_else(|| find(rest, b"\n\n").map(|i| (i, 2)))?;
        let head = String::from_utf8_lossy(&rest[..end.0]).to_string();
        let body = &rest[end.0 + end.1..];
        let mut lines = head.lines();
        let status_line = lines.next()?;
        if !status_line.starts_with("HTTP/") {
            return None;
        }
        let status: u16 = status_line.split_whitespace().nth(1)?.parse().ok()?;
        if (100..200).contains(&status) && body.starts_with(b"HTTP/") {
            rest = body;
            continue;
        }
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_string()))
            .collect();
        return Some(Response { status, headers, body: body.to_vec() });
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Sends `request` and waits for the answer; call it off the main thread.
/// The returned error is for people: it never holds the request.
pub fn send(request: &Request) -> Result<Response, String> {
    let cfg = config(request)?;
    let mut child = git_cowork_core::run::program("curl")
        .args(arguments())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { tr("curl isn't installed.").to_string() } else { trf("Couldn't start curl: %@", &[&e]) })?;
    if let Some(mut stdin) = child.stdin.take() {
        // A failed write shows up as curl's own error below.
        let _ = stdin.write_all(cfg.as_bytes());
    }
    let mut stdout = child.stdout.take().expect("piped");
    let mut stderr = child.stderr.take().expect("piped");
    let err_reader = std::thread::spawn(move || {
        let mut e = Vec::new();
        let _ = stderr.read_to_end(&mut e);
        e
    });
    let mut out = Vec::new();
    let _ = stdout.read_to_end(&mut out);
    // curl's own --max-time ends it; this is only a backstop.
    let deadline = Instant::now() + Duration::from_secs(request.timeout_secs + 10);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(tr("The server didn't answer in time.").into());
            }
        }
    };
    let err = String::from_utf8_lossy(&err_reader.join().unwrap_or_default()).trim().to_string();
    if !status.success() {
        return Err(curl_problem(status.code(), &err));
    }
    parse_output(&out).ok_or_else(|| tr("The server's answer couldn't be read.").to_string())
}

/// curl's exit codes worth explaining; else its own message.
fn curl_problem(code: Option<i32>, stderr: &str) -> String {
    match code {
        Some(6) => tr("Couldn't find the server. Check the host name and the network.").into(),
        Some(7) => tr("Couldn't connect to the server.").into(),
        Some(28) => tr("The server didn't answer in time.").into(),
        Some(35) | Some(60) => tr("The secure connection to the server failed.").into(),
        Some(47) => tr("The server sent a redirect; it wasn't followed.").into(),
        _ if !stderr.is_empty() => stderr.trim_start_matches("curl: ").to_string(),
        _ => tr("The request failed.").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_like_curl_reads_back() {
        assert_eq!(quote("plain"), "\"plain\"");
        assert_eq!(quote(r#"a "b" \c"#), r#""a \"b\" \\c""#);
        assert_eq!(quote("one\ntwo\r\tthree"), r#""one\ntwo\r\tthree""#);
    }

    #[test]
    fn config_puts_secrets_in_quoted_values() {
        let mut r = Request::get("https://api.github.com/user".into());
        r.set_header("Authorization", "Bearer s3cr\"et");
        r.method = "POST";
        r.body = Some(br#"{"body":"line 1\nline \"2\" \\ end"}"#.to_vec());
        let c = config(&r).unwrap();
        assert!(c.contains("url = \"https://api.github.com/user\"\n"));
        assert!(c.contains("header = \"Authorization: Bearer s3cr\\\"et\"\n"));
        assert!(c.contains(r#"data-raw = "{\"body\":\"line 1\\nline \\\"2\\\" \\\\ end\"}""#));
        assert!(c.contains("max-time = 60\n"));
        assert!(!arguments().iter().any(|a| a.contains("s3cr")));
    }

    #[test]
    fn refuses_header_injection() {
        let mut r = Request::get("https://h/x".into());
        r.headers.push(("X".into(), "a\nurl = \"https://evil\"".into()));
        assert!(config(&r).is_err());
        let mut r = Request::get("https://h/x".into());
        r.body = Some(b"a\0b".to_vec());
        assert!(config(&r).is_err());
    }

    /// A real curl against a one-shot server on 127.0.0.1: what it sends
    /// is exactly what the request held.
    #[test]
    fn curl_sends_what_the_request_holds() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(sock.try_clone().unwrap());
            let mut head = Vec::new();
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                head.push(line.trim_end().to_string());
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            sock.write_all(b"HTTP/1.1 201 Created\r\nLink: <http://x/2>; rel=\"next\"\r\nContent-Length: 2\r\n\r\nok").unwrap();
            (head, body)
        });
        let mut r = Request::get(format!("http://127.0.0.1:{port}/repos/a/b/pulls"));
        r.method = "POST";
        r.set_header("Authorization", "Bearer to\"k\\en");
        let body = "{\"title\":\"say \\\"hi\\\"\",\"body\":\"a\\nb \\\\ c\nreal newline\ttab @file\"}";
        r.body = Some(body.as_bytes().to_vec());
        r.timeout_secs = 5;
        let resp = send(&r).unwrap();
        let (head, got) = server.join().unwrap();
        assert_eq!(resp.status, 201);
        assert_eq!(resp.body, b"ok");
        assert_eq!(resp.header("link"), Some("<http://x/2>; rel=\"next\""));
        assert_eq!(head[0], "POST /repos/a/b/pulls HTTP/1.1");
        assert!(head.contains(&"Authorization: Bearer to\"k\\en".to_string()), "{head:?}");
        assert_eq!(String::from_utf8(got).unwrap(), body);
    }

    #[test]
    fn redirects_are_not_followed() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf);
            sock.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/steal\r\nContent-Length: 0\r\n\r\n").unwrap();
        });
        let mut r = Request::get(format!("http://127.0.0.1:{port}/"));
        r.timeout_secs = 5;
        let resp = send(&r).unwrap();
        server.join().unwrap();
        assert_eq!(resp.status, 302);
    }

    #[test]
    fn parses_final_response() {
        let out = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/2 201 \r\nContent-Type: application/json\r\nLink: <https://x/2>; rel=\"next\"\r\n\r\n{\"a\":1}";
        let r = parse_output(out).unwrap();
        assert_eq!(r.status, 201);
        assert_eq!(r.header("link"), Some("<https://x/2>; rel=\"next\""));
        assert_eq!(r.body, b"{\"a\":1}");
        let r = parse_output(b"HTTP/2 204 \r\n\r\n").unwrap();
        assert_eq!((r.status, r.body.len()), (204, 0));
        assert!(parse_output(b"garbage").is_none());
    }
}
