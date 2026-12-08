//! CredentialConfig.swift: how the app hands tokens to git without touching
//! the user's git config.
//!
//! Tokens are kept in git's own `credential-cache` daemon, listening on a
//! socket only this user can reach. For each signed-in host, the app adds two
//! `-c` options to its git commands: an empty helper (which clears the helper
//! list for that host, so the system's helpers neither answer nor store a
//! copy of our token) and the cache helper. Other hosts and SSH remotes are
//! untouched, and so is git in the terminal.
//!
//! A socket holds one token per host, so git never has to choose. The first
//! account on each host uses the main socket; further accounts on a host get
//! their own (two GitLab browser sign-ins even share the git username
//! "oauth2", so one cache couldn't tell them apart).

use sha2::{Digest, Sha256};

use super::account::HostAccount;

/// File name of the socket for `account`, given all signed-in accounts.
pub fn socket_name(account: &HostAccount, accounts: &[HostAccount]) -> String {
    if accounts.iter().find(|a| a.host == account.host).map(HostAccount::id) == Some(account.id()) {
        return "credentials.sock".to_string();
    }
    format!("credentials-{}.sock", short_hash(&account.id()))
}

/// Twelve hex digits (the first 6 bytes of SHA-256), for file names (socket
/// paths have a tight length limit).
pub fn short_hash(s: &str) -> String {
    Sha256::digest(s.as_bytes())[..6].iter().map(|b| format!("{b:02x}")).collect()
}

/// `-c` options for git, one pair per host.
pub fn config_args<S: AsRef<str>>(hosts: &[S], socket_path: &str) -> Vec<String> {
    helper_args(hosts, &format!("cache --socket {}", shell_quote(socket_path)))
}

/// The app itself as git's credential helper, for one account: Windows,
/// where git's credential-cache doesn't exist (its socket is a Unix one).
/// git runs a helper starting with "!" through its shell and adds the
/// action (get, store, erase). The token never is on a command line: the
/// helper reads it from the keyring when git asks.
pub fn app_helper(exe: &str, account_id: &str) -> String {
    format!("!{} {} {}", shell_quote(&exe.replace('\\', "/")), APP_HELPER_ARG, shell_quote(account_id))
}

/// First argument of the app when git runs it as credential helper.
pub const APP_HELPER_ARG: &str = "--git-credential";

/// The helper's answer to `get`: the account's login for `request` (git's
/// key=value lines), or None when it asks for another host or protocol.
pub fn helper_answer(request: &str, host: &str, username: &str, password: &str) -> Option<Vec<u8>> {
    let value = |key: &str| request.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='));
    if value("protocol") != Some("https") || value("host").and_then(HostAccount::normalize_host).as_deref() != Some(host) {
        return None;
    }
    store_input(host, username, password)
}

/// `-c` options that make `helper` the only credential helper for each host.
pub fn helper_args<S: AsRef<str>>(hosts: &[S], helper: &str) -> Vec<String> {
    hosts
        .iter()
        .filter_map(|h| HostAccount::normalize_host(h.as_ref()))
        .flat_map(|host| {
            [
                "-c".to_string(),
                format!("credential.https://{host}.helper="),
                "-c".to_string(),
                format!("credential.https://{host}.helper={helper}"),
            ]
        })
        .collect()
}

/// Input for `git credential-cache store`. None when a value could smuggle
/// in an extra line (git's credential format is one `key=value` per line).
pub fn store_input(host: &str, username: &str, password: &str) -> Option<Vec<u8>> {
    let ok = |v: &str| !v.is_empty() && !v.contains(['\n', '\r', '\0']);
    if ![host, username, password].into_iter().all(ok) || HostAccount::normalize_host(host).as_deref() != Some(host) {
        return None;
    }
    Some(format!("protocol=https\nhost={host}\nusername={username}\npassword={password}\n\n").into_bytes())
}

/// Commands that may talk to a server and so need credentials ready.
pub fn needs_credentials<S: AsRef<str>>(args: &[S]) -> bool {
    const NETWORK: [&str; 6] = ["fetch", "pull", "push", "clone", "ls-remote", "submodule"];
    args.iter().any(|a| NETWORK.contains(&a.as_ref()))
}

/// Whether git's error output means the server wanted credentials it didn't get.
pub fn is_auth_failure(stderr: &str) -> bool {
    let s = stderr.to_lowercase();
    [
        "authentication failed",
        "could not read username",
        "could not read password",
        "terminal prompts disabled",
        "invalid username or password",
        "permission denied (publickey",
        "http basic: access denied",
        "the requested url returned error: 401",
        "the requested url returned error: 403",
    ]
    .iter()
    .any(|m| s.contains(m))
}

/// Single-quotes a string for /bin/sh, which is how git runs helpers.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_app_as_helper() {
        assert_eq!(
            app_helper(r"C:\Program Files\git-cowork\git-cowork.exe", "anna@forge.example"),
            "!'C:/Program Files/git-cowork/git-cowork.exe' --git-credential 'anna@forge.example'"
        );
        assert_eq!(helper_args(&["forge.example"], "!x")[3], "credential.https://forge.example.helper=!x");
        let ask = "protocol=https\nhost=forge.example\n\n";
        assert_eq!(
            helper_answer(ask, "forge.example", "anna", "tok").as_deref(),
            Some(b"protocol=https\nhost=forge.example\nusername=anna\npassword=tok\n\n".as_slice())
        );
        assert_eq!(helper_answer("protocol=https\nhost=other.example\n", "forge.example", "anna", "tok"), None);
        assert_eq!(helper_answer("protocol=http\nhost=forge.example\n", "forge.example", "anna", "tok"), None);
        assert_eq!(helper_answer("protocol=https\nhost=forge.example\n", "forge.example", "anna", "to\nk"), None);
    }
    use crate::remote_links::HostKind;
    use crate::host::account::AuthMethod;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    fn account(name: &str, host: &str) -> HostAccount {
        HostAccount::new(host, HostKind::Github, name, AuthMethod::Token, None)
    }

    #[test]
    fn socket_per_account_on_shared_host() {
        let accounts = [account("a", "github.com"), account("b", "github.com"), account("c", "gitlab.com")];
        assert_eq!(socket_name(&accounts[0], &accounts), "credentials.sock");
        assert_eq!(socket_name(&accounts[2], &accounts), "credentials.sock");
        let second = socket_name(&accounts[1], &accounts);
        assert!(second.starts_with("credentials-") && second.ends_with(".sock") && second.len() == "credentials-.sock".len() + 12);
        // SHA-256("abc") starts ba7816bf8f01.
        assert_eq!(short_hash("abc"), "ba7816bf8f01");
    }

    #[test]
    fn config_args_reset_then_cache() {
        let args = config_args(&["github.com", "bad host"], "/tmp/it's/sock");
        assert_eq!(
            args,
            [
                "-c",
                "credential.https://github.com.helper=",
                "-c",
                "credential.https://github.com.helper=cache --socket '/tmp/it'\\''s/sock'",
            ]
        );
    }

    #[test]
    fn store_input_rejects_injected_lines() {
        let ok = store_input("github.com", "octo", "t").unwrap();
        assert_eq!(String::from_utf8(ok).unwrap(), "protocol=https\nhost=github.com\nusername=octo\npassword=t\n\n");
        assert_eq!(store_input("github.com", "octo", "t\nhost=evil.com"), None);
        assert_eq!(store_input("github.com", "", "t"), None);
        assert_eq!(store_input("GitHub.com", "o", "t"), None);
    }

    #[test]
    fn detects_network_commands() {
        assert!(needs_credentials(&["fetch", "--all", "--prune"]));
        assert!(needs_credentials(&["push", "-u", "origin", "main"]));
        assert!(!needs_credentials(&["status", "--porcelain=v2"]));
        assert!(!needs_credentials(&["config", "--get", "remote.origin.push"]));
    }

    #[test]
    fn detects_auth_failures() {
        assert!(is_auth_failure("fatal: could not read Username for 'https://github.com': terminal prompts disabled"));
        assert!(is_auth_failure("remote: HTTP Basic: Access denied\nfatal: Authentication failed for 'https://gitlab.com/a/b.git/'"));
        assert!(is_auth_failure("git@github.com: Permission denied (publickey)."));
        assert!(!is_auth_failure("error: failed to push some refs to 'origin'\nhint: Updates were rejected"));
    }

    // ------------------------------------------------- with the real git

    /// A private (0700) temp folder, removed on drop, after stopping the
    /// credential-cache daemons listed in `sockets`.
    pub(crate) struct TempDir {
        pub path: PathBuf,
        pub sockets: Vec<String>,
    }

    impl TempDir {
        pub fn new(tag: &str) -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos();
            let path = std::env::temp_dir().join(format!("gc-{tag}-{}-{nanos:x}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
            let mut b = std::fs::DirBuilder::new();
            b.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
            b.create(&path).unwrap();
            Self { path, sockets: Vec::new() }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            for socket in &self.sockets {
                git(&self.path, &["credential-cache", "--socket", socket, "exit"], b"");
            }
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    /// git, cut off from the user's own config, prompts and askpass.
    pub(crate) fn git<S: AsRef<str>>(dir: &Path, args: &[S], input: &[u8]) -> String {
        let mut child = Command::new("git")
            .args(args.iter().map(AsRef::as_ref))
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("GIT_ASKPASS")
            .env_remove("SSH_ASKPASS")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("git runs");
        child.stdin.take().unwrap().write_all(input).unwrap();
        let out = child.wait_with_output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// The real thing: with the app's -c options, git takes the token from
    /// the cache for that host only, and never asks the system helper for it.
    #[test]
    fn git_uses_cache_for_signed_in_host_only() {
        let mut dir = TempDir::new("cred");
        let socket = dir.path.join("sock").to_string_lossy().into_owned();
        let store = store_input("github.com", "octo", "tok-123").unwrap();
        git(&dir.path, &["credential-cache", "--socket", &socket, "--timeout", "60", "store"], &store);
        dir.sockets.push(socket.clone());

        // A system helper that would leak if git asked it; it must never run.
        let leak = dir.path.join("asked");
        let mut args = vec!["-c".to_string(), format!("credential.helper=!touch '{}'; true", leak.display())];
        args.extend(config_args(&["github.com"], &socket));

        let mut fill = args.clone();
        fill.extend(["credential".to_string(), "fill".to_string()]);
        let filled = git(&dir.path, &fill, b"protocol=https\nhost=github.com\n\n");
        assert!(filled.contains("username=octo"), "{filled}");
        assert!(filled.contains("password=tok-123"), "{filled}");
        assert!(!leak.exists());

        // Another host still goes to the user's own helper.
        git(&dir.path, &fill, b"protocol=https\nhost=example.invalid\n\n");
        assert!(leak.exists());
    }

    /// Two GitLab browser sign-ins both log in as "oauth2". With a socket
    /// each, the -c options decide which token git gets.
    #[test]
    fn git_gets_the_token_of_the_selected_accounts_socket() {
        let mut dir = TempDir::new("cred");
        let mut sockets = Vec::new();
        for token in ["tok-first", "tok-second"] {
            let socket = dir.path.join(token).to_string_lossy().into_owned();
            let store = store_input("gitlab.com", "oauth2", token).unwrap();
            git(&dir.path, &["credential-cache", "--socket", &socket, "--timeout", "60", "store"], &store);
            dir.sockets.push(socket.clone());
            sockets.push((token, socket));
        }
        for (token, socket) in &sockets {
            let mut args = config_args(&["gitlab.com"], socket);
            args.extend(["credential".to_string(), "fill".to_string()]);
            let filled = git(&dir.path, &args, b"protocol=https\nhost=gitlab.com\n\n");
            assert!(filled.contains(&format!("password={token}")), "{filled}");
        }
    }
}
