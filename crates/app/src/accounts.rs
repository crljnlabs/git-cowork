//! Accounts.swift, Keychain.swift, OAuthApps.swift and SignIn.swift: the
//! signed-in accounts, their tokens, browser sign-in and token refresh.
//!
//! The account list (no secrets) is `$XDG_CONFIG_HOME/git-cowork/accounts.json`,
//! in the Mac's JSON form. Tokens live only in the desktop keyring (the
//! Secret Service, through libsecret's `secret-tool`). Without a keyring
//! nothing is saved: there is no file fallback. Accounts taken over from the
//! GitHub CLI (Linux addition) keep no token here: `gh` hands out its
//! current one on every use.

use git_cowork_core::i18n::{tr, trf};
use std::io::Read;
use std::path::PathBuf;
use std::process::Stdio;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::sync::atomic::{AtomicU64, Ordering};

use git_cowork_core::host::{self, AuthMethod, HostAccount, TokenSet};
use git_cowork_core::remote_links::HostKind;

static ACCOUNTS: RwLock<Option<Vec<HostAccount>>> = RwLock::new(None);
/// Goes up whenever the list changes, so windows ask their host again.
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

fn path() -> Option<PathBuf> {
    git_cowork_core::settings::path().map(|p| p.with_file_name("accounts.json"))
}

/// The signed-in accounts (read from disk the first time).
pub fn all() -> Vec<HostAccount> {
    if let Some(list) = ACCOUNTS.read().ok().and_then(|g| g.clone()) {
        return list;
    }
    let list = path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| host::accounts_from_json(&t)).unwrap_or_default();
    if let Ok(mut g) = ACCOUNTS.write() {
        *g = Some(list.clone());
    }
    list
}

fn save(list: Vec<HostAccount>) -> Result<(), String> {
    let p = path().ok_or(tr("No folder for settings (HOME isn't set)."))?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, host::accounts_to_json(&list)).and_then(|_| std::fs::rename(&tmp, &p)).map_err(|e| trf("Couldn't save the account list. %@", &[&e]))?;
    if let Ok(mut g) = ACCOUNTS.write() {
        *g = Some(list);
    }
    GENERATION.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

/// AccountStore.add: keeps an earlier SSH key when signing in again.
pub fn add(mut account: HostAccount, tokens: &TokenSet) -> Result<(), String> {
    let list = all();
    if account.ssh_key.is_none()
        && let Some(old) = list.iter().find(|a| a.id() == account.id())
    {
        account.ssh_key = old.ssh_key.clone();
    }
    keyring::store(&account, &tokens.to_json())?;
    save(host::adding(&list, account))
}

/// AccountStore.setSSHKey: the account uses this key for SSH remotes (None:
/// whatever ssh picks). Key files stay where they are.
pub fn set_ssh_key(account: &HostAccount, path: Option<&str>) -> Result<(), String> {
    let list: Vec<HostAccount> = all()
        .into_iter()
        .map(|mut a| {
            if a.id() == account.id() {
                a.ssh_key = path.map(str::to_string);
            }
            a
        })
        .collect();
    save(list)
}

/// The passphrase of an SSH key git-cowork made, from the keyring.
pub fn ssh_passphrase(path: &str) -> Result<Option<String>, String> {
    keyring::lookup_ssh(path)
}

pub fn store_ssh_passphrase(path: &str, passphrase: &str) -> Result<(), String> {
    keyring::store_ssh(path, passphrase)
}

pub fn clear_ssh_passphrase(path: &str) -> Result<(), String> {
    keyring::clear_ssh(path)
}

/// AccountStore.signOut: forgets the account and its token. Like the Mac,
/// an SSH key it made stays (its file and passphrase).
pub fn sign_out(account: &HostAccount) -> Result<(), String> {
    let list: Vec<HostAccount> = all().into_iter().filter(|a| a.id() != account.id()).collect();
    let cleared = keyring::clear(account);
    save(list)?;
    crate::credentials::forget(&account.host);
    cleared
}

/// The account's tokens from the keyring, renewing expiring ones first
/// (Credentials.tokens through the Refresher). Blocking: may ask the host.
///
/// One refresh per account at a time: GitLab replaces the refresh token on
/// every use, so two at once would leave one holding a dead token. The
/// keyring is read again inside the lock, so a caller that waited gets what
/// the first one stored.
pub fn tokens(account: &HostAccount) -> Result<Option<TokenSet>, String> {
    if account.method == AuthMethod::GhCli {
        return gh::token(&account.host, &account.username).map(|t| Some(TokenSet::new(&t)));
    }
    static LOCKS: Mutex<Option<HashMap<String, Arc<Mutex<()>>>>> = Mutex::new(None);
    let read = || -> Result<Option<TokenSet>, String> { Ok(keyring::lookup(account)?.and_then(|t| TokenSet::from_json(&t))) };
    let Some(t) = read()? else { return Ok(None) };
    if !needs_refresh(account, &t) {
        return Ok(Some(t));
    }
    let lock = {
        let mut g = LOCKS.lock().unwrap_or_else(|e| e.into_inner());
        g.get_or_insert_with(HashMap::new).entry(account.id()).or_default().clone()
    };
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    let Some(t) = read()? else { return Ok(None) };
    if !needs_refresh(account, &t) {
        return Ok(Some(t));
    }
    let (Some(refresh), Some(client)) = (t.refresh.clone(), client_id(account.kind, &account.host)) else { return Ok(Some(t)) };
    match refreshed(account.kind, &account.host, &client, &refresh) {
        // A failed save still hands out the new token: the old one is dead
        // once GitLab has used its refresh token.
        Some(fresh) => {
            let _ = keyring::store(account, &fresh.to_json());
            Ok(Some(fresh))
        }
        // Let git try; an auth error tells the user to sign in again.
        None => Ok(Some(t)),
    }
}

pub(crate) fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn needs_refresh(account: &HostAccount, t: &TokenSet) -> bool {
    account.method == AuthMethod::Oauth && t.refresh.is_some() && t.expires_soon(now(), 300)
}

/// SignIn.refresh: new tokens from a refresh token, or None if the host said no.
fn refreshed(kind: HostKind, host_name: &str, client: &str, refresh: &str) -> Option<TokenSet> {
    let r = crate::net::send(&host::device_flow::refresh_request(kind, host_name, client, refresh)?).ok()?;
    match host::device_flow::parse_poll(&r.body, now()) {
        host::Poll::Token(mut t) => {
            if t.refresh.is_none() {
                t.refresh = Some(refresh.to_string());
            }
            Some(t)
        }
        _ => None,
    }
}

// ------------------------------------------------------------ OAuthApps

/// OAuthApps.builtIn: the Mac ships none yet, and neither does this port.
/// Sign-in asks for the client ID of an OAuth app the user registered.
const BUILT_IN: [(&str, &str); 0] = [];

fn oauth_path() -> Option<PathBuf> {
    git_cowork_core::settings::path().map(|p| p.with_file_name("oauth-apps.json"))
}

fn saved_client_ids() -> HashMap<String, String> {
    oauth_path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// OAuthApps.clientID: one the user entered, else the built-in one. Client
/// IDs are public (the device flow needs no secret), so a plain file holds them.
/// Gitea and Forgejo all have the same one from the start.
pub fn client_id(kind: HostKind, host_name: &str) -> Option<String> {
    if kind == HostKind::Gitea {
        return Some(host::browser_flow::CLIENT_ID.to_string());
    }
    saved_client_ids()
        .get(host_name)
        .filter(|s| !s.is_empty())
        .cloned()
        .or_else(|| BUILT_IN.iter().find(|(h, _)| *h == host_name).map(|(_, id)| id.to_string()))
}

/// OAuthApps.save: remembers an entered client ID, so refreshing works later.
pub fn save_client_id(host_name: &str, id: &str) -> Result<(), String> {
    let p = oauth_path().ok_or(tr("No folder for settings (HOME isn't set)."))?;
    let mut all = saved_client_ids();
    all.insert(host_name.to_string(), id.to_string());
    let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &p)).map_err(|e| e.to_string())
}

// ------------------------------------------------------------ device flow

/// SignIn.requestCode. Blocking.
pub fn request_code(kind: HostKind, host_name: &str, client: &str) -> Result<host::DeviceCode, String> {
    let request = host::device_flow::code_request(kind, host_name, client).ok_or_else(|| trf("%@ isn't a valid server name.", &[&host_name]))?;
    let r = crate::net::send(&request).map_err(|e| trf("Couldn't reach %@: %@", &[&host_name, &e]))?;
    if let Some(code) = host::device_flow::parse_code(&r.body) {
        return Ok(code);
    }
    if let host::Poll::Failed(reason) = host::device_flow::parse_poll(&r.body, now())
        && r.status != 404
    {
        return Err(trf("%@ refused the sign-in: %@", &[&host_name, &reason]));
    }
    Err(trf("%@ doesn't offer browser sign-in for this app. Check the client ID, or add an access token instead.", &[&host_name]))
}

/// One poll of SignIn.waitForToken. Blocking.
pub fn poll_token(kind: HostKind, host_name: &str, client: &str, device_code: &str) -> Result<host::Poll, String> {
    let request = host::device_flow::token_request(kind, host_name, client, device_code).ok_or_else(|| trf("%@ isn't a valid server name.", &[&host_name]))?;
    let r = crate::net::send(&request).map_err(|e| trf("Couldn't reach %@: %@", &[&host_name, &e]))?;
    Ok(host::device_flow::parse_poll(&r.body, now()))
}

/// HostKind.title.
pub fn kind_title(kind: HostKind) -> &'static str {
    match kind {
        HostKind::Github => "GitHub",
        HostKind::Gitlab => "GitLab",
        HostKind::Gitea => "Gitea / Forgejo",
    }
}

/// HostKind.scopesHint: "repo, workflow, read:org and write:public_key".
pub fn scopes_hint(kind: HostKind) -> String {
    let s = kind.scopes();
    match s.len() {
        0 => String::new(),
        1 => s[0].to_string(),
        n => format!("{} and {}", s[..n - 1].join(", "), s[n - 1]),
    }
}

/// SignIn.username: who the token belongs to. Blocking; call it off the
/// main thread.
pub fn username(kind: HostKind, host_name: &str, token: &str) -> Result<String, String> {
    let request = host::current_user_request(kind, host_name, token).ok_or_else(|| trf("%@ isn't a valid server name.", &[&host_name]))?;
    let r = crate::net::send(&request).map_err(|e| trf("Couldn't reach %@: %@", &[&host_name, &e]))?;
    if host::rejects_token(r.status) {
        return Err(trf("%@ didn't accept the token. Check that it's current and has the scopes %@.", &[&host_name, &scopes_hint(kind)]));
    }
    match host::parse_username(&r.body, kind) {
        Some(name) if (200..300).contains(&r.status) => Ok(name),
        _ => Err(trf("%@ didn't answer like a %@ server (HTTP %lld). Check the server type.", &[&host_name, &kind_title(kind), &r.status])),
    }
}

/// RepoList.fetch: every repo the account can see, newest activity first,
/// following the host's page links up to MAX_REPO_PAGES. Blocking.
pub fn repos(account: &HostAccount) -> Result<Vec<host::HostRepo>, String> {
    let h = account.host.as_str();
    let token = tokens(account)?.ok_or_else(|| no_token(h))?.access;
    let mut request = host::repos_request(account.kind, h, &token);
    let mut found: Vec<host::HostRepo> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut pages = 0;
    while let Some(r) = request.take() {
        if pages >= host::MAX_REPO_PAGES {
            break;
        }
        let resp = crate::net::send(&r).map_err(|e| trf("Couldn't reach %@: %@", &[&h, &e]))?;
        if host::rejects_token(resp.status) {
            return Err(token_rejected(h));
        }
        let page = (200..300).contains(&resp.status).then(|| host::parse_repos(&resp.body, account.kind, h)).flatten();
        let Some(page) = page else { return Err(trf("%@ didn't return a repository list (HTTP %lld).", &[&h, &resp.status])) };
        // Offset pages can shift while we read them; keep the first copy.
        found.extend(page.into_iter().filter(|repo| seen.insert(repo.full_path.clone())));
        pages += 1;
        request = host::next_page_request(resp.header("link"), account.kind, h, &token);
    }
    Ok(found)
}

/// The GitHub CLI (`gh`), for accounts taken over from it.
pub mod gh {
    use super::*;
    use git_cowork_core::host::gh_cli::{self, GhLogin};
    use std::time::{Duration, Instant};

    pub fn installed() -> bool {
        std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("gh").is_file()))
    }

    /// Runs gh without prompts; stdout, or its error. Gives up after
    /// `secs` (a keyring that waits for an unlock dialog).
    fn run(args: &[&str], secs: u64) -> Result<String, String> {
        let mut child = git_cowork_core::run::program("gh")
            .args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .env("NO_COLOR", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { tr("The GitHub CLI (gh) isn't installed.").to_string() } else { trf("Couldn't start gh: %@", &[&e]) })?;
        let read = |mut r: Box<dyn Read + Send>| {
            std::thread::spawn(move || {
                let mut t = String::new();
                let _ = r.read_to_string(&mut t);
                t
            })
        };
        let out = read(Box::new(child.stdout.take().expect("piped")));
        let reader = read(Box::new(child.stderr.take().expect("piped")));
        let deadline = Instant::now() + Duration::from_secs(secs);
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(tr("gh didn't answer in time.").into());
                }
            }
        };
        let text = out.join().unwrap_or_default();
        let err = reader.join().unwrap_or_default();
        if status.success() { Ok(text) } else { Err(err.trim().to_string()) }
    }

    /// gh's accounts, from `gh auth status --json hosts` (asks each host).
    pub fn logins() -> Result<Vec<GhLogin>, String> {
        run(&["auth", "status", "--json", "hosts"], 30).map(|j| gh_cli::parse_status(&j)).map_err(|e| if e.is_empty() { tr("gh couldn't list its sign-ins.").into() } else { e })
    }

    /// The current token of `login` on `host`; gh renews it if needed.
    pub fn token(host: &str, login: &str) -> Result<String, String> {
        let t = run(&gh_cli::token_args(host, login), 15).map_err(|e| {
            let why = if e.is_empty() { String::new() } else { format!(" ({e})") };
            trf("The GitHub CLI has no sign-in for %@ on %@%@. Run gh auth login, or sign out here.", &[&login, &host, &why])
        })?;
        let t = t.trim().to_string();
        if t.is_empty() || t.contains(char::is_whitespace) {
            return Err(trf("The GitHub CLI gave no token for %@ on %@.", &[&login, &host]));
        }
        Ok(t)
    }

    /// Adds gh's `login` as an account: the host must confirm the token is
    /// that user's. Nothing goes to the keyring; an older token of the same
    /// account there is removed.
    pub fn add(l: &GhLogin) -> Result<(), String> {
        let token = token(&l.host, &l.login)?;
        let name = username(HostKind::Github, &l.host, &token)?;
        if !name.eq_ignore_ascii_case(&l.login) {
            return Err(trf("%@ says the GitHub CLI's token belongs to %@, not %@.", &[&l.host, &name, &l.login]));
        }
        let mut account = HostAccount::new(&l.host, HostKind::Github, &name, AuthMethod::GhCli, None);
        let list = all();
        if let Some(old) = list.iter().find(|a| a.id() == account.id()) {
            account.ssh_key = old.ssh_key.clone();
        }
        let _ = keyring::clear(&account);
        save(host::adding(&list, account))
    }
}

/// AccountError.noToken.
pub fn no_token(host_name: &str) -> String {
    trf("No token for %@ in the keyring. Sign in again in Settings › Accounts.", &[&host_name])
}

/// AccountError.tokenRejected.
pub fn token_rejected(host_name: &str) -> String {
    trf("%@ didn't accept the token. Sign in again in Settings › Accounts.", &[&host_name])
}

pub fn new_token(host_name: &str, kind: HostKind, username: &str, token: &str) -> (HostAccount, TokenSet) {
    (HostAccount::new(host_name, kind, username, AuthMethod::Token, None), TokenSet::new(token))
}

/// Keychain.swift: one keyring item per account, and one per SSH key's
/// passphrase. On Linux a Secret Service item: the attributes (app,
/// account id) are on secret-tool's command line, the secret only on its
/// stdin and stdout. On Windows a generic credential in the Credential
/// Manager (`git-cowork/account/<id>`, `git-cowork/sshkey/<path>`). On
/// macOS a generic password in the login keychain (service
/// `git-cowork/account` or `git-cowork/sshkey`).
mod keyring {
    use super::*;

    #[cfg(not(any(windows, target_os = "macos")))]
    mod backend {
        use super::*;
        use std::io::Write;

        const APP: &str = "git-cowork";

        fn run(args: &[&str], input: Option<&str>) -> Result<(bool, String, String), String> {
            let mut child = git_cowork_core::run::program("secret-tool")
                .args(args)
                .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        tr("secret-tool isn't installed (package libsecret). Tokens are only kept in the keyring.").to_string()
                    } else {
                        trf("Couldn't start secret-tool: %@", &[&e])
                    }
                })?;
            if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
                let _ = stdin.write_all(text.as_bytes());
            }
            let mut out = String::new();
            let mut err = String::new();
            if let Some(mut o) = child.stdout.take() {
                let _ = o.read_to_string(&mut out);
            }
            if let Some(mut e) = child.stderr.take() {
                let _ = e.read_to_string(&mut err);
            }
            let ok = child.wait().map(|s| s.success()).unwrap_or(false);
            Ok((ok, out, err.trim().to_string()))
        }

        pub fn problem(err: &str) -> String {
            let detail = if err.is_empty() { String::new() } else { format!(" {err}") };
            trf("The keyring didn't answer. Is a Secret Service (GNOME Keyring, KWallet) running and unlocked?%@", &[&detail])
        }

        /// Ok(Err(detail)) when the keyring refused.
        pub fn store(kind: &str, key: &str, label: &str, secret: &str) -> Result<Result<(), String>, String> {
            let (ok, _, err) = run(&["store", "--label", label, "application", APP, kind, key], Some(secret))?;
            Ok(if ok { Ok(()) } else { Err(err) })
        }

        /// None when the keyring has no item for it.
        pub fn lookup(kind: &str, key: &str) -> Result<Option<String>, String> {
            let (ok, out, err) = run(&["lookup", "application", APP, kind, key], None)?;
            if ok {
                let t = out.trim_end_matches('\n').to_string();
                Ok((!t.is_empty()).then_some(t))
            } else if err.is_empty() {
                // Nothing matched: secret-tool exits 1 without a message (from
                // libsecret's secret-tool.c; not checked against a real keyring here).
                Ok(None)
            } else {
                Err(problem(&err))
            }
        }

        pub fn clear(kind: &str, key: &str) -> Result<Result<(), String>, String> {
            let (ok, _, err) = run(&["clear", "application", APP, kind, key], None)?;
            Ok(if ok || err.is_empty() { Ok(()) } else { Err(err) })
        }
    }

    /// macOS: /usr/bin/security, as secret-tool on Linux. The service is
    /// "git-cowork/<kind>", so these items never meet the Mac app's own
    /// (service "git-cowork", Keychain.swift). The secret goes to
    /// `security -i` on stdin, as hex, and comes back from
    /// `find-generic-password -g`: never on a command line. `security -i`
    /// doesn't report a failed command, so a store reads the item back.
    #[cfg(target_os = "macos")]
    mod backend {
        use super::*;
        use std::io::Write;
        use std::path::Path;

        const SECURITY: &str = "/usr/bin/security";

        fn service(kind: &str) -> String {
            format!("git-cowork/{kind}")
        }

        /// An argument for `security -i`, which splits its lines like a shell.
        fn quoted(s: &str) -> String {
            format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
        }

        fn hex(s: &str) -> String {
            s.bytes().map(|b| format!("{b:02x}")).collect()
        }

        /// The exit code, stdout and stderr of `security ARGS`.
        fn run(args: &[&str], input: Option<&str>) -> Result<(i32, String, String), String> {
            let mut child = git_cowork_core::run::program(SECURITY)
                .args(args)
                .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| trf("Couldn't start security: %@", &[&e]))?;
            if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
                let _ = stdin.write_all(text.as_bytes());
            }
            let mut out = String::new();
            let mut err = String::new();
            if let Some(mut o) = child.stdout.take() {
                let _ = o.read_to_string(&mut out);
            }
            if let Some(mut e) = child.stderr.take() {
                let _ = e.read_to_string(&mut err);
            }
            let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
            Ok((code, out, err))
        }

        /// The secret in `find-generic-password -g`'s "password: …" line:
        /// `"text"` when it is printable, else `0xHEX  "escaped"`.
        pub(super) fn parse_password(stderr: &str) -> Option<String> {
            let line = stderr.lines().find_map(|l| l.strip_prefix("password: "))?;
            if let Some(h) = line.strip_prefix("0x") {
                let h = h.split_whitespace().next().unwrap_or("");
                let bytes: Option<Vec<u8>> = (0..h.len()).step_by(2).map(|i| h.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok())).collect();
                return bytes.and_then(|b| String::from_utf8(b).ok());
            }
            line.strip_prefix('"').and_then(|l| l.strip_suffix('"')).map(str::to_string)
        }

        /// The keychain, for tests; None is the user's default (login) one.
        fn keychain_arg(keychain: Option<&Path>) -> Vec<String> {
            keychain.map(|k| k.to_string_lossy().into_owned()).into_iter().collect()
        }

        pub fn problem(err: &str) -> String {
            let detail = if err.is_empty() { String::new() } else { format!(" {err}") };
            trf("The keychain didn't answer. Is the login keychain unlocked?%@", &[&detail])
        }

        pub fn store(kind: &str, key: &str, label: &str, secret: &str) -> Result<Result<(), String>, String> {
            store_in(None, kind, key, label, secret)
        }

        pub(super) fn store_in(keychain: Option<&Path>, kind: &str, key: &str, label: &str, secret: &str) -> Result<Result<(), String>, String> {
            let mut line = format!("add-generic-password -U -s {} -a {} -l {} -X {}", quoted(&service(kind)), quoted(key), quoted(label), hex(secret));
            for k in keychain_arg(keychain) {
                line.push(' ');
                line.push_str(&quoted(&k));
            }
            line.push('\n');
            let (_, _, err) = run(&["-i"], Some(&line))?;
            Ok(match lookup_in(keychain, kind, key) {
                Ok(Some(back)) if back == secret => Ok(()),
                Ok(_) => Err(err.trim().to_string()),
                Err(e) => Err(e),
            })
        }

        /// None when the keychain has no item for it.
        pub fn lookup(kind: &str, key: &str) -> Result<Option<String>, String> {
            lookup_in(None, kind, key)
        }

        pub(super) fn lookup_in(keychain: Option<&Path>, kind: &str, key: &str) -> Result<Option<String>, String> {
            let svc = service(kind);
            let k = keychain_arg(keychain);
            let mut args = vec!["find-generic-password", "-g", "-s", &svc, "-a", key];
            args.extend(k.iter().map(String::as_str));
            match run(&args, None)? {
                (0, _, err) => Ok(parse_password(&err).filter(|t| !t.is_empty())),
                // errSecItemNotFound
                (44, _, _) => Ok(None),
                (_, _, err) => Err(problem(err.trim())),
            }
        }

        pub fn clear(kind: &str, key: &str) -> Result<Result<(), String>, String> {
            clear_in(None, kind, key)
        }

        pub(super) fn clear_in(keychain: Option<&Path>, kind: &str, key: &str) -> Result<Result<(), String>, String> {
            let svc = service(kind);
            let k = keychain_arg(keychain);
            let mut args = vec!["delete-generic-password", "-s", &svc, "-a", key];
            args.extend(k.iter().map(String::as_str));
            let (code, _, err) = run(&args, None)?;
            Ok(if code == 0 || code == 44 { Ok(()) } else { Err(err.trim().to_string()) })
        }

        /// A throwaway keychain, never the user's: made unlocked and without
        /// a lock timeout (so nothing asks for its password), deleted after.
        #[cfg(test)]
        mod tests {
            use super::*;

            struct TempKeychain(std::path::PathBuf);

            impl Drop for TempKeychain {
                fn drop(&mut self) {
                    let _ = run(&["delete-keychain", &self.0.to_string_lossy()], None);
                }
            }

            #[test]
            fn parses_both_password_forms() {
                assert_eq!(parse_password("password: \"plain \"quoted\" text\"\n").as_deref(), Some("plain \"quoted\" text"));
                assert_eq!(parse_password("password: 0x610A62  \"a\\012b\"\n").as_deref(), Some("a\nb"));
                assert_eq!(parse_password("password: 0xC3BC  \"\\303\\274\"").as_deref(), Some("ü"));
                assert_eq!(parse_password("keychain: \"x\"\n"), None);
            }

            #[test]
            fn roundtrip_in_a_throwaway_keychain() {
                let path = std::env::temp_dir().join(format!("git-cowork-test-{}.keychain-db", std::process::id()));
                let p = path.to_string_lossy().into_owned();
                let _ = std::fs::remove_file(&path);
                assert_eq!(run(&["create-keychain", "-p", "test", &p], None).unwrap().0, 0);
                let kc = TempKeychain(path.clone());
                assert!(path.exists(), "security -i would fall back to the login keychain");
                run(&["unlock-keychain", "-p", "test", &p], None).unwrap();
                run(&["set-keychain-settings", &p], None).unwrap();
                let k = Some(kc.0.as_path());
                let key = "/Users/x/.ssh/my \"odd\" key\\1";
                assert_eq!(lookup_in(k, "sshkey", key), Ok(None));
                for secret in ["{\"access\":\"tok\\en\"}", "pässphrase 1", "two\nlines", "deadbeef"] {
                    assert_eq!(store_in(k, "sshkey", key, "git-cowork SSH key: test", secret), Ok(Ok(())), "{secret}");
                    assert_eq!(lookup_in(k, "sshkey", key), Ok(Some(secret.to_string())), "{secret}");
                }
                // Another kind is another item.
                assert_eq!(lookup_in(k, "account", key), Ok(None));
                assert_eq!(clear_in(k, "sshkey", key), Ok(Ok(())));
                assert_eq!(lookup_in(k, "sshkey", key), Ok(None));
                // Clearing what isn't there is fine.
                assert_eq!(clear_in(k, "sshkey", key), Ok(Ok(())));
            }
        }
    }

    #[cfg(windows)]
    mod backend {
        use super::*;
        use std::ffi::c_void;

        #[repr(C)]
        struct FileTime {
            low: u32,
            high: u32,
        }

        /// CREDENTIALW (wincred.h).
        #[repr(C)]
        struct Credential {
            flags: u32,
            kind: u32,
            target_name: *mut u16,
            comment: *mut u16,
            last_written: FileTime,
            blob_size: u32,
            blob: *mut u8,
            persist: u32,
            attribute_count: u32,
            attributes: *mut c_void,
            target_alias: *mut u16,
            user_name: *mut u16,
        }

        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn CredWriteW(credential: *const Credential, flags: u32) -> i32;
            fn CredReadW(target: *const u16, kind: u32, flags: u32, credential: *mut *mut Credential) -> i32;
            fn CredDeleteW(target: *const u16, kind: u32, flags: u32) -> i32;
            fn CredFree(buffer: *mut c_void);
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetLastError() -> u32;
        }

        const GENERIC: u32 = 1;
        const PERSIST_LOCAL_MACHINE: u32 = 2;
        const ERROR_NOT_FOUND: u32 = 1168;

        fn wide(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }

        fn target(kind: &str, key: &str) -> Vec<u16> {
            wide(&format!("git-cowork/{kind}/{key}"))
        }

        pub fn problem(err: &str) -> String {
            trf("The Windows Credential Manager answered with error %@.", &[&err])
        }

        pub fn store(kind: &str, key: &str, label: &str, secret: &str) -> Result<Result<(), String>, String> {
            let mut name = target(kind, key);
            let mut comment = wide(label);
            let mut user = wide("git-cowork");
            let mut blob = secret.as_bytes().to_vec();
            let c = Credential {
                flags: 0,
                kind: GENERIC,
                target_name: name.as_mut_ptr(),
                comment: comment.as_mut_ptr(),
                last_written: FileTime { low: 0, high: 0 },
                blob_size: blob.len() as u32,
                blob: blob.as_mut_ptr(),
                persist: PERSIST_LOCAL_MACHINE,
                attribute_count: 0,
                attributes: std::ptr::null_mut(),
                target_alias: std::ptr::null_mut(),
                user_name: user.as_mut_ptr(),
            };
            // SAFETY: every pointer is to a live buffer of this frame.
            let ok = unsafe { CredWriteW(&c, 0) } != 0;
            Ok(if ok { Ok(()) } else { Err(unsafe { GetLastError() }.to_string()) })
        }

        pub fn lookup(kind: &str, key: &str) -> Result<Option<String>, String> {
            let name = target(kind, key);
            let mut found: *mut Credential = std::ptr::null_mut();
            // SAFETY: `name` is NUL-terminated; `found` is freed with CredFree.
            if unsafe { CredReadW(name.as_ptr(), GENERIC, 0, &mut found) } == 0 {
                let code = unsafe { GetLastError() };
                return if code == ERROR_NOT_FOUND { Ok(None) } else { Err(problem(&code.to_string())) };
            }
            let secret = unsafe {
                let c = &*found;
                let bytes = if c.blob.is_null() { &[][..] } else { std::slice::from_raw_parts(c.blob, c.blob_size as usize) };
                let s = String::from_utf8_lossy(bytes).into_owned();
                CredFree(found.cast());
                s
            };
            Ok((!secret.is_empty()).then_some(secret))
        }

        pub fn clear(kind: &str, key: &str) -> Result<Result<(), String>, String> {
            let name = target(kind, key);
            // SAFETY: `name` is NUL-terminated.
            if unsafe { CredDeleteW(name.as_ptr(), GENERIC, 0) } != 0 {
                return Ok(Ok(()));
            }
            let code = unsafe { GetLastError() };
            Ok(if code == ERROR_NOT_FOUND { Ok(()) } else { Err(code.to_string()) })
        }
    }

    /// Writes a test item to the real Credential Manager and removes it.
    /// cargo test --release -- --ignored credential_manager
    #[cfg(all(test, windows))]
    mod tests {
        #[test]
        #[ignore]
        fn credential_manager_roundtrip() {
            let key = format!("C:/test/{}/id_ed25519", std::process::id());
            assert_eq!(super::lookup_ssh(&key), Ok(None));
            super::store_ssh(&key, "pässphrase 1").unwrap();
            assert_eq!(super::lookup_ssh(&key), Ok(Some("pässphrase 1".to_string())));
            super::store_ssh(&key, "second").unwrap();
            assert_eq!(super::lookup_ssh(&key), Ok(Some("second".to_string())));
            super::clear_ssh(&key).unwrap();
            assert_eq!(super::lookup_ssh(&key), Ok(None));
            // Clearing what isn't there is fine.
            super::clear_ssh(&key).unwrap();
        }
    }

    use backend::problem;

    pub fn store(account: &HostAccount, secret: &str) -> Result<(), String> {
        let id = account.id();
        match backend::store("account", &id, &format!("git-cowork: {id}"), secret)? {
            Ok(()) => Ok(()),
            Err(err) => Err(trf("Couldn't save the token in the keyring. %@", &[&problem(&err)])),
        }
    }

    /// None when the keyring has no item for the account.
    pub fn lookup(account: &HostAccount) -> Result<Option<String>, String> {
        backend::lookup("account", &account.id())
    }

    /// SSH key passphrases: one item per key file.
    pub fn store_ssh(path: &str, secret: &str) -> Result<(), String> {
        match backend::store("sshkey", path, &format!("git-cowork SSH key: {path}"), secret)? {
            Ok(()) => Ok(()),
            Err(err) => Err(trf("Couldn't save the key's passphrase in the keyring. %@", &[&problem(&err)])),
        }
    }

    pub fn lookup_ssh(path: &str) -> Result<Option<String>, String> {
        backend::lookup("sshkey", path)
    }

    pub fn clear_ssh(path: &str) -> Result<(), String> {
        backend::clear("sshkey", path)?.map_err(|err| problem(&err))
    }

    pub fn clear(account: &HostAccount) -> Result<(), String> {
        backend::clear("account", &account.id())?.map_err(|err| trf("Couldn't remove the token from the keyring. %@", &[&problem(&err)]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run by hand with the stub curl and secret-tool (see SYNC.md): an
    /// expired OAuth token in the stub keyring, a saved client ID in
    /// XDG_CONFIG_HOME. Several threads at once make exactly one refresh.
    /// GIT_COWORK_TEST_REFRESH=1 XDG_CONFIG_HOME=… PATH=<stubs>:$PATH
    /// cargo test -- --ignored refresh
    #[test]
    #[ignore]
    fn one_refresh_for_many_callers() {
        if std::env::var_os("GIT_COWORK_TEST_REFRESH").is_none() {
            return;
        }
        let a = HostAccount::new("forge.invalid", HostKind::Github, "anna", AuthMethod::Oauth, None);
        let threads: Vec<_> = (0..4).map(|_| { let a = a.clone(); std::thread::spawn(move || tokens(&a)) }).collect();
        for t in threads {
            let got = t.join().unwrap().unwrap().unwrap();
            assert_eq!(got.access, "OAUTH-ACCESS-NEW");
            assert_eq!(got.refresh.as_deref(), Some("REFRESH-SECRET-78"));
        }
        let stored = TokenSet::from_json(&keyring::lookup(&a).unwrap().unwrap()).unwrap();
        assert_eq!(stored.access, "OAUTH-ACCESS-NEW");
    }

    #[test]
    fn scopes_read_as_a_list() {
        assert_eq!(scopes_hint(HostKind::Github), "repo, workflow, read:org and write:public_key");
        assert_eq!(scopes_hint(HostKind::Gitea), "read:user and write:repository");
    }
}
