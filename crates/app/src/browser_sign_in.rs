//! Browser sign-in at Gitea and Forgejo (`host::browser_flow`): listens on a
//! port of this computer for the browser to come back with the code, and
//! trades it for tokens.

use git_cowork_core::host::browser_flow::{Answer, BrowserFlow};
use git_cowork_core::host::{self, TokenSet};
use git_cowork_core::i18n::{tr, trf};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// How long the browser has.
pub const PATIENCE: Duration = Duration::from_secs(600);

/// A sign-in under way. Dropping it closes the port.
pub struct BrowserSignIn {
    /// The server's page, to open in the browser.
    pub page: String,
    host: String,
    flow: BrowserFlow,
    listener: TcpListener,
    answers: (Sender<Answer>, Receiver<Answer>),
}

impl BrowserSignIn {
    pub fn start(host: &str) -> Result<Self, String> {
        let failed = |e: std::io::Error| trf("Couldn't start the sign-in: %@", &[&e]);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(failed)?;
        listener.set_nonblocking(true).map_err(failed)?;
        let mut random = [0u8; 64];
        crate::ssh_keys::random_bytes(&mut random).map_err(failed)?;
        let flow = BrowserFlow::new(host, listener.local_addr().map_err(failed)?.port(), &random);
        let page = flow.page().ok_or_else(|| trf("%@ isn't a valid server name.", &[&host]))?;
        Ok(Self { page, host: host.to_string(), flow, listener, answers: channel() })
    }

    /// The browser's answer, once it is there. Never waits: ask again. Each
    /// connection gets a thread, as browsers open some that they never use.
    pub fn answer(&self) -> Result<Option<Answer>, String> {
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    let (flow, answers) = (self.flow.clone(), self.answers.0.clone());
                    std::thread::spawn(move || {
                        if let Some(answer) = serve(stream, &flow) {
                            let _ = answers.send(answer);
                        }
                    });
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::ConnectionAborted) => {}
                Err(e) => return Err(trf("Sign-in failed: %@", &[&e])),
            }
        }
        Ok(self.answers.1.try_recv().ok())
    }

    /// What asks for the tokens, once the answer is there. Blocking; call it
    /// off the main thread.
    pub fn exchange(&self, answer: Answer) -> impl FnOnce() -> Result<TokenSet, String> + Send + use<> {
        let (host, flow) = (self.host.clone(), self.flow.clone());
        move || {
            let code = match answer {
                Answer::Code(code) => code,
                Answer::Denied => return Err(tr("Sign-in was declined in the browser.").into()),
                Answer::Failed(reason) => return Err(trf("Sign-in failed: %@", &[&reason])),
            };
            let request = flow.token_request(&code).ok_or_else(|| trf("%@ isn't a valid server name.", &[&host]))?;
            let r = crate::net::send(&request).map_err(|e| trf("Couldn't reach %@: %@", &[&host, &e]))?;
            match host::device_flow::parse_poll(&r.body, crate::accounts::now()) {
                host::Poll::Token(tokens) => Ok(tokens),
                host::Poll::Failed(reason) => Err(trf("Sign-in failed: %@", &[&reason])),
                _ => Err(trf("Sign-in failed: %@", &[&format!("HTTP {}", r.status)])),
            }
        }
    }
}

/// Answers one request to the port; what the browser brought, if it was the
/// one waited for.
fn serve(mut stream: TcpStream, flow: &BrowserFlow) -> Option<Answer> {
    // macOS hands on that the listener doesn't block.
    stream.set_nonblocking(false).ok()?;
    let line = first_line(&mut stream)?;
    let answer = flow.answer(&line);
    let (status, text) = match &answer {
        Some(Answer::Code(_)) => ("200 OK", tr("Approved. You can close this page and go back to git-cowork.")),
        Some(Answer::Denied) => ("200 OK", tr("Declined. You can close this page.")),
        Some(Answer::Failed(_)) => ("200 OK", tr("That didn't work. git-cowork shows what went wrong.")),
        None => ("404 Not Found", ""),
    };
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><meta name=\"color-scheme\" content=\"light dark\"><title>git-cowork</title>\
         <style>body{{font:17px/1.5 system-ui,sans-serif;display:grid;place-content:center;min-height:90vh;margin:0 24px;text-align:center}}</style><p>{text}</p>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    answer
}

/// The first line of a request, read to the end of its headers so that the
/// browser gets the answer and no reset. None for one that is too long or
/// doesn't come.
fn first_line(stream: &mut TcpStream) -> Option<String> {
    let end = Instant::now() + Duration::from_secs(10);
    let mut got = Vec::new();
    let mut piece = [0u8; 2048];
    while !got.windows(4).any(|w| w == b"\r\n\r\n") {
        let left = end.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?;
        stream.set_read_timeout(Some(left)).ok()?;
        let n = stream.read(&mut piece).ok()?;
        if n == 0 || got.len() > 64 << 10 {
            return None;
        }
        got.extend_from_slice(&piece[..n]);
    }
    let line = got.split(|b| *b == b'\r').next()?;
    Some(String::from_utf8_lossy(line).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(port: u16, target: &str) -> String {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        write!(s, "GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut text = String::new();
        s.read_to_string(&mut text).unwrap();
        text
    }

    fn wait(s: &BrowserSignIn) -> Answer {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(a) = s.answer().unwrap() {
                return a;
            }
            assert!(Instant::now() < end, "no answer");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_browser_brings_the_code() {
        let s = BrowserSignIn::start("git.example.com").unwrap();
        assert!(s.page.starts_with("https://git.example.com/login/oauth/authorize?"), "{}", s.page);
        assert_eq!(s.answer().unwrap(), None);
        let port = s.listener.local_addr().unwrap().port();
        assert!(s.page.contains(&format!("127.0.0.1%3A{port}")));
        let state = s.page.split("state=").nth(1).unwrap().to_string();
        // A connection the browser opens ahead and leaves holds nobody up,
        // and neither do its question for an icon and someone else's answer.
        let _idle = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let browser = std::thread::spawn(move || {
            let other = [get(port, "/favicon.ico"), get(port, "/?code=evil&state=other")];
            (other, get(port, &format!("/?code=good&state={state}")))
        });
        assert_eq!(wait(&s), Answer::Code("good".into()));
        let (other, page) = browser.join().unwrap();
        assert!(other.iter().all(|r| r.starts_with("HTTP/1.1 404")), "{other:?}");
        assert!(page.starts_with("HTTP/1.1 200") && page.contains("<p>") && !page.contains("good"), "{page}");
        // Over with the sign-in: nothing listens any more. A program that
        // another test starts right now has a copy of the port until it runs.
        drop(s);
        let end = Instant::now() + Duration::from_secs(5);
        while TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok() {
            assert!(Instant::now() < end, "still listening");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Run by hand against a real Gitea or Forgejo, or a server that answers
    /// like one: opens its page, and once you approved there, looks whose
    /// account it is, renews the token and lists the repositories. Keeps the
    /// account in the keyring, so give it a home folder of its own with a
    /// keyring in it.
    /// GIT_COWORK_TEST_FORGE=git.example.com cargo test -- --ignored a_real_server --nocapture
    #[test]
    #[ignore]
    fn a_real_server_lets_us_in() {
        use crate::accounts;
        use git_cowork_core::host::{AuthMethod, HostAccount, HostKind};
        let Ok(server) = std::env::var("GIT_COWORK_TEST_FORGE") else { return };
        let s = BrowserSignIn::start(&server).unwrap();
        println!("{}", s.page);
        crate::external::open(&s.page).unwrap();
        let end = Instant::now() + PATIENCE;
        let answer = loop {
            match s.answer().unwrap() {
                Some(a) => break a,
                None => assert!(Instant::now() < end, "nobody approved"),
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let mut tokens = s.exchange(answer)().unwrap();
        assert!(tokens.refresh.is_some() && tokens.expires_at.is_some());
        let name = accounts::username(HostKind::Gitea, &server, &tokens.access).unwrap();
        let account = HostAccount::new(&server, HostKind::Gitea, &name, AuthMethod::Oauth, None);
        // As if its hour were over. A second later, as Forgejo's tokens of
        // the same second are the same.
        tokens.expires_at = Some(accounts::now());
        accounts::add(account.clone(), &tokens).unwrap();
        std::thread::sleep(Duration::from_millis(1100));
        let fresh = accounts::tokens(&account).unwrap().unwrap();
        assert!(fresh.access != tokens.access && fresh.refresh != tokens.refresh, "not renewed");
        let repos = accounts::repos(&account).unwrap();
        println!("{name}: {:?}", repos.iter().map(|r| &r.clone_url).collect::<Vec<_>>());
        accounts::sign_out(&account).unwrap();
        assert!(accounts::tokens(&account).unwrap().is_none());
    }

    #[test]
    fn a_no_is_said_without_asking_the_server() {
        let s = BrowserSignIn::start("git.invalid").unwrap();
        assert_eq!(s.exchange(Answer::Denied)().unwrap_err(), tr("Sign-in was declined in the browser."));
        assert!(BrowserSignIn::start("not a host").is_err());
    }
}
