//! Credentials (Accounts.swift): puts tokens where git finds them, without
//! touching the user's git config. git's own `credential-cache` daemon
//! holds them, on a socket in `$XDG_RUNTIME_DIR/git-cowork` (mode 0700, so
//! only this user can reach it). A network command gets `-c` options that
//! point the signed-in hosts at that socket (core::host::credentials).
//! Without `$XDG_RUNTIME_DIR` nothing is wired up: git keeps your own setup.
//! macOS has no runtime dir: there the folder is in `$TMPDIR`, which macOS
//! makes per user and private (/var/folders/…/T, mode 0700).
//! On Windows credential-cache doesn't exist (its socket is a Unix one):
//! there git asks the app itself (`--git-credential`), which reads the
//! token from the Credential Manager, and the folder for the ssh config
//! is `%LOCALAPPDATA%\git-cowork\run`, private to the user like the rest
//! of the profile.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use git_cowork_core::host::{HostAccount, credentials, repo_accounts};

use crate::accounts;

/// How long the daemon keeps a token without being refilled. Every network
/// command refills it, so this only matters after the app is gone.
const CACHE_TIMEOUT: &str = "3600";

/// The private folder for the sockets, made if needed. None when it can't
/// be private (missing runtime dir, someone else's folder, loose mode).
#[cfg(not(unix))]
fn dir() -> Option<PathBuf> {
    let d = git_cowork_core::dirs::state()?.join("run");
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

#[cfg(unix)]
fn dir() -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty());
    let base = PathBuf::from(if cfg!(target_os = "macos") { runtime.or_else(|| std::env::var_os("TMPDIR"))? } else { runtime? });
    if !base.is_absolute() {
        return None;
    }
    let d = base.join("git-cowork");
    if !d.exists() {
        std::fs::DirBuilder::new().mode(0o700).create(&d).ok()?;
    }
    let m = std::fs::symlink_metadata(&d).ok()?;
    if !m.is_dir() || m.uid() != current_uid() {
        return None;
    }
    if m.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).ok()?;
    }
    Some(d)
}

/// This process's user id, from /proc (no libc dependency).
#[cfg(all(unix, not(target_os = "macos")))]
fn current_uid() -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(u32::MAX)
}

/// macOS has no /proc: getuid(2) from libSystem.
#[cfg(target_os = "macos")]
fn current_uid() -> u32 {
    unsafe extern "C" {
        safe fn getuid() -> u32;
    }
    getuid()
}

#[cfg_attr(not(unix), allow(dead_code))]
fn cache(socket: &Path, action: &str, input: &[u8]) {
    let Ok(mut child) = git_cowork_core::run::program("git")
        .args(["credential-cache", "--socket"])
        .arg(socket)
        .args(["--timeout", CACHE_TIMEOUT, action])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    let _ = child.wait();
}

/// The accounts a command uses, one per host: the first on each host,
/// unless the repository picked another (RepoAccounts). A clone has no
/// repository yet: its `-c cowork.<host>.account=…` and its URL say it
/// (RepoModel.clone: the picked account, else the one named in the URL).
fn selected(dir: &Path, args: &[&str], all: &[HostAccount]) -> Vec<HostAccount> {
    let several = all.iter().enumerate().any(|(i, a)| all[..i].iter().any(|b| b.host == a.host));
    if !several {
        return repo_accounts::choices(all, "").into_iter().map(|c| c.current).collect();
    }
    let mut config = String::new();
    if args.first() == Some(&"clone") {
        for w in args.windows(2) {
            if w[0] == "-c"
                && let Some((key, value)) = w[1].split_once('=')
            {
                config.push_str(&format!("{key} {value}\n"));
            }
        }
        if let Some(url) = args.iter().position(|a| *a == "--end-of-options").and_then(|i| args.get(i + 1)) {
            config.push_str(&format!("remote.origin.url {url}\n"));
        }
    } else {
        config = git_cowork_core::run::text(dir, &["config", "--get-regexp", repo_accounts::CONFIG_PATTERN]);
    }
    repo_accounts::choices(all, &config).into_iter().map(|c| c.current).collect()
}

/// GitRunner.executeData for a network command: fills the cache, then the
/// `-c` options that send git to it, and the SSH key setup.
fn prepare(repo: &Path, args: &[&str]) -> git_cowork_core::run::NetworkSetup {
    let mut setup = git_cowork_core::run::NetworkSetup::default();
    let all = accounts::all();
    if all.is_empty() && crate::ssh_keys::agent().is_none() {
        return setup;
    }
    let Some(d) = dir() else { return setup };
    let picked = selected(repo, args, &all);
    let mut out = Vec::new();
    #[cfg(unix)]
    for a in picked.iter().cloned() {
        let socket = d.join(credentials::socket_name(&a, &all));
        if let Ok(Some(t)) = accounts::tokens(&a)
            && let Some(input) = credentials::store_input(&a.host, a.git_username(), &t.access)
        {
            cache(&socket, "store", &input);
        }
        out.extend(credentials::config_args(&[a.host.as_str()], &socket.to_string_lossy()));
    }
    #[cfg(not(unix))]
    if let Ok(me) = std::env::current_exe() {
        for a in &picked {
            out.extend(credentials::helper_args(&[a.host.as_str()], &credentials::app_helper(&me.to_string_lossy(), &a.id())));
        }
    }
    setup.args = out;
    setup.env = crate::ssh_keys::ssh_env(repo, &picked, &d);
    setup
}

/// Started by git as credential helper (`--git-credential <account> <action>`):
/// answers `get` with the account's token, ignores `store` and `erase` (the
/// keyring is the app's to change). Returns the exit code.
pub fn helper_main(args: &[String]) -> i32 {
    use std::io::Read;
    let mut request = String::new();
    let _ = std::io::stdin().read_to_string(&mut request);
    let (Some(id), Some("get")) = (args.first(), args.get(1).map(String::as_str)) else { return 0 };
    let Some(a) = accounts::all().into_iter().find(|a| &a.id() == id) else { return 0 };
    if let Ok(Some(t)) = accounts::tokens(&a)
        && let Some(answer) = credentials::helper_answer(&request, &a.host, a.git_username(), &t.access)
    {
        let _ = std::io::stdout().write_all(&answer);
    }
    0
}

pub fn install() {
    git_cowork_core::run::set_network_hook(Box::new(prepare));
}

fn sockets() -> Vec<PathBuf> {
    let Some(d) = dir() else { return Vec::new() };
    std::fs::read_dir(d)
        .map(|r| {
            r.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("credentials") && n.ends_with(".sock")))
                .collect()
        })
        .unwrap_or_default()
}

/// Credentials.forget: drops a host's token from the running daemons.
pub fn forget(host: &str) {
    let input = format!("protocol=https\nhost={host}\n\n");
    for s in sockets() {
        cache(&s, "erase", input.as_bytes());
    }
}

/// Credentials.stop: no token outlives the app.
pub fn stop() {
    for s in sockets() {
        cache(&s, "exit", b"");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clone_uses_the_picked_or_named_account() {
        use git_cowork_core::host::AuthMethod;
        use git_cowork_core::remote_links::HostKind;
        let acc = |u: &str| HostAccount::new("forge.example", HostKind::Github, u, AuthMethod::Token, None);
        let all = vec![acc("anna"), acc("bob")];
        let names = |args: &[&str]| selected(Path::new("/nonexistent"), args, &all).into_iter().map(|a| a.username).collect::<Vec<_>>();
        assert_eq!(names(&["clone", "--end-of-options", "https://forge.example/x/y.git", "/d"]), ["anna"]);
        assert_eq!(names(&["clone", "-c", "cowork.forge.example.account=bob", "--end-of-options", "https://forge.example/x/y.git", "/d"]), ["bob"]);
        // RepoAccounts: the owner in the URL's path names the account.
        assert_eq!(names(&["clone", "--end-of-options", "https://forge.example/bob/y.git", "/d"]), ["bob"]);
    }

    /// Run by hand with a stub secret-tool and scratch folders:
    /// GIT_COWORK_TEST_CREDENTIALS=<token> XDG_CONFIG_HOME=… XDG_RUNTIME_DIR=…
    /// PATH=<stubs>:$PATH cargo test -- --ignored credentials
    /// The account list must hold an account whose token the stub returns.
    #[test]
    #[ignore]
    #[cfg(unix)]
    fn git_gets_the_token_from_the_private_cache() {
        use std::os::unix::fs::PermissionsExt;
        let Some(token) = std::env::var_os("GIT_COWORK_TEST_CREDENTIALS") else { return };
        let token = token.to_string_lossy().to_string();
        let a = accounts::all().into_iter().next().expect("an account");
        let repo = std::env::temp_dir();
        let args = prepare(&repo, &["fetch"]).args;
        assert!(args.iter().any(|x| x == &format!("credential.https://{}.helper=", a.host)), "{args:?}");
        assert!(!args.iter().any(|x| x.contains(&token)), "token on the command line");
        let mut child = std::process::Command::new("git")
            .args(&args)
            .args(["credential", "fill"])
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(format!("protocol=https\nhost={}\n\n", a.host).as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains(&format!("password={token}\n")), "git credential fill: {text} {}", String::from_utf8_lossy(&out.stderr));
        assert!(text.contains(&format!("username={}\n", a.git_username())));
        let d = dir().unwrap();
        assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
        // Signing out forgets it; quitting stops the daemon.
        forget(&a.host);
        let mut child = std::process::Command::new("git").args(&args).args(["credential", "fill"]).env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(format!("protocol=https\nhost={}\n\n", a.host).as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(!String::from_utf8_lossy(&out.stdout).contains(&token), "still cached after forget");
        stop();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(sockets().is_empty(), "daemon still listening: {:?}", sockets());
    }
}
