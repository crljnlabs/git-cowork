//! The first SSH connection to a server: what key it shows, and trusting it.
//! ssh asks "are you sure" in a terminal; without one it stops with "Host key
//! verification failed". git-cowork asks instead (this app's own): it fetches
//! the server's keys with `ssh-keyscan`, shows the fingerprint, and on a yes
//! adds exactly those keys to `~/.ssh/known_hosts`. A key that *changed* is
//! never offered here: ssh refuses it, and so does `offer`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// The Ed25519 fingerprints the big hosts publish (api.github.com/meta,
/// docs.gitlab.com/user/gitlab_com), checked on 2026-12-30.
const PUBLISHED: [(&str, &str); 2] = [("github.com", "SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU"), ("gitlab.com", "SHA256:eUXGGm1YGsMAS7vkcx6JOJdOGHPem5gQp4taiCfCLB8")];

/// The server a remote URL names, as ssh gets it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: Option<u16>,
}

/// `ssh://git@host:22/x` and `git@host:x`; None for anything that isn't SSH.
pub fn target(url: &str) -> Option<Target> {
    let url = url.trim();
    let (authority, port) = if let Some((scheme, rest)) = url.split_once("://") {
        if !matches!(scheme.to_lowercase().as_str(), "ssh" | "git+ssh" | "ssh+git") {
            return None;
        }
        let authority = rest.split('/').next()?;
        let host = authority.rsplit('@').next()?;
        // [::1]:22 has colons of its own.
        match host.rsplit_once(':') {
            Some((h, p)) if !p.contains(']') => (h, Some(p.parse().ok()?)),
            _ => (host, None),
        }
    } else {
        // scp-like: a colon before the first slash; C:\x is a Windows path.
        let (before, _) = url.split_once(':')?;
        if before.contains('/') || before.contains('\\') || before.len() < 2 {
            return None;
        }
        (before.rsplit('@').next()?, None)
    };
    let host = authority.trim_start_matches('[').trim_end_matches(']');
    // The name goes on a command line: nothing that could be an option.
    let fine = !host.is_empty() && !host.starts_with('-') && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:".contains(c));
    fine.then(|| Target { host: host.to_string(), port })
}

/// The keys a server showed, waiting for a yes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub host: String,
    /// "SHA256:…" of the key ssh prefers.
    pub fingerprint: String,
    /// It is the key GitHub or GitLab publishes for itself.
    pub published: bool,
    lines: Vec<String>,
}

fn output(program: &str, args: &[&str], input: &str) -> Option<String> {
    let mut child = crate::run::program(program).args(args).env("LC_ALL", "C.UTF-8").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    child.stdin.take()?.write_all(input.as_bytes()).ok()?;
    let out = child.wait_with_output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The value of `key` in `ssh -G`'s answer.
fn setting<'a>(config: &'a str, key: &str) -> Option<&'a str> {
    config.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(' ')).map(str::trim)
}

/// Asks the server for its keys. None when it can't be reached that way (a
/// jump host, no `ssh-keyscan`), or when a key for it is known already: then
/// something else is wrong, or the key changed.
pub fn offer(target: &Target) -> Option<Offer> {
    // ~/.ssh/config may give the name another address or port.
    let port = target.port.map(|p| p.to_string());
    let mut args = vec!["-G"];
    if let Some(p) = &port {
        args.extend(["-p", p]);
    }
    args.extend(["--", target.host.as_str()]);
    let config = output("ssh", &args, "").unwrap_or_default();
    if ["proxyjump", "proxycommand"].iter().any(|k| setting(&config, k).is_some_and(|v| v != "none")) {
        return None;
    }
    let host = setting(&config, "hostname").unwrap_or(&target.host).to_string();
    let port = setting(&config, "port").map(str::to_string).or(port).unwrap_or_else(|| "22".into());
    // The name ssh looks up in known_hosts.
    let name = match setting(&config, "hostkeyalias") {
        Some(alias) => alias.to_string(),
        None if port == "22" => host.clone(),
        None => format!("[{host}]:{port}"),
    };
    if output("ssh-keygen", &["-F", &name], "").is_some_and(|found| !found.trim().is_empty()) {
        return None;
    }
    let scanned = output("ssh-keyscan", &["-T", "10", "-p", &port, "--", &host], "")?;
    let keys = keys(&scanned);
    let best = keys.first()?;
    let print = output("ssh-keygen", &["-l", "-E", "sha256", "-f", "-"], &format!("{name} {best}\n"))?;
    let fingerprint = print.split_whitespace().find(|w| w.starts_with("SHA256:"))?.to_string();
    let published = port == "22" && PUBLISHED.contains(&(host.as_str(), fingerprint.as_str()));
    Some(Offer { host, fingerprint, published, lines: keys.iter().map(|k| format!("{name} {k}")).collect() })
}

/// "type key" of each line `ssh-keyscan` printed, the one ssh prefers first.
fn keys(scanned: &str) -> Vec<String> {
    let mut keys: Vec<String> = scanned
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut words = l.split_whitespace().skip(1);
            Some(format!("{} {}", words.next()?, words.next()?))
        })
        .collect();
    let rank = |k: &str| if k.starts_with("ssh-ed25519 ") { 0 } else if k.starts_with("ecdsa-") { 1 } else { 2 };
    keys.sort_by_key(|k| rank(k));
    keys.dedup();
    keys
}

/// Adds the offered keys to `~/.ssh/known_hosts`, as ssh does after a "yes".
pub fn trust(offer: &Offer) -> std::io::Result<()> {
    let home = crate::dirs::home().ok_or_else(|| std::io::Error::other("no home folder"))?;
    append(&home.join(".ssh"), &offer.lines).map(|_| ())
}

fn append(folder: &Path, lines: &[String]) -> std::io::Result<PathBuf> {
    if !folder.is_dir() {
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(folder)?;
    }
    let path = folder.join("known_hosts");
    let before = std::fs::read(&path).unwrap_or_default();
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    // A last line without its line break would swallow the first new one.
    let gap = if before.last().is_some_and(|b| *b != b'\n') { "\n" } else { "" };
    options.open(&path)?.write_all(format!("{gap}{}\n", lines.join("\n")).as_bytes())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::credentials::tests::TempDir;

    #[test]
    fn the_server_in_a_url() {
        let t = |h: &str, port| Some(Target { host: h.into(), port });
        assert_eq!(target("git@github.com:a/b.git"), t("github.com", None));
        assert_eq!(target("work:a/b.git"), t("work", None));
        assert_eq!(target("ssh://git@10.0.0.1:2223/a/b.git"), t("10.0.0.1", Some(2223)));
        assert_eq!(target("ssh://host/a"), t("host", None));
        assert_eq!(target("ssh://git@[::1]:22/a"), t("::1", Some(22)));
        for other in ["https://github.com/a/b", "/tmp/a:b", "C:\\code\\a", "C:/code", "ssh://-oProxyCommand=x/a", "-oProxyCommand=x:a", "ssh://h:port/a", ""] {
            assert_eq!(target(other), None, "{other}");
        }
    }

    #[test]
    fn the_preferred_key_comes_first() {
        let scanned = "# h:22 SSH-2.0\nh ssh-rsa AAA\nh ssh-ed25519 BBB\n# x\nh ecdsa-sha2-nistp256 CCC\nh ssh-ed25519 BBB\nbroken\n";
        assert_eq!(keys(scanned), ["ssh-ed25519 BBB", "ecdsa-sha2-nistp256 CCC", "ssh-rsa AAA"]);
    }

    #[test]
    fn known_hosts_is_only_added_to() {
        let tmp = TempDir::new("known-hosts");
        let ssh = tmp.path.join(".ssh");
        let path = append(&ssh, &["a ssh-ed25519 X".into()]).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a ssh-ed25519 X\n");
        std::fs::write(&path, "old ssh-rsa Y").unwrap();
        append(&ssh, &["b ssh-ed25519 Z".into(), "b ssh-rsa Q".into()]).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old ssh-rsa Y\nb ssh-ed25519 Z\nb ssh-rsa Q\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&ssh).unwrap().permissions().mode() & 0o777, 0o700);
        }
    }
}
