//! Accounts.swift, Keychain.swift and SignIn.username: the signed-in
//! accounts and their tokens.
//!
//! The account list (no secrets) is `$XDG_CONFIG_HOME/git-cowork/accounts.json`,
//! in the Mac's JSON form. Tokens live only in the desktop keyring (the
//! Secret Service, through libsecret's `secret-tool`). Without a keyring
//! nothing is saved: there is no file fallback.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::RwLock;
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
    let p = path().ok_or("No folder for settings (HOME isn't set).")?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, host::accounts_to_json(&list)).and_then(|_| std::fs::rename(&tmp, &p)).map_err(|e| format!("Couldn't save the account list. {e}"))?;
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

/// AccountStore.signOut: forgets the account and its token.
pub fn sign_out(account: &HostAccount) -> Result<(), String> {
    let list: Vec<HostAccount> = all().into_iter().filter(|a| a.id() != account.id()).collect();
    let cleared = keyring::clear(account);
    save(list)?;
    crate::credentials::forget(&account.host);
    cleared
}

/// The account's tokens from the keyring. Renewing expiring ones comes
/// with browser sign-in (not ported), so this is what was stored.
pub fn tokens(account: &HostAccount) -> Result<Option<TokenSet>, String> {
    Ok(keyring::lookup(account)?.and_then(|t| TokenSet::from_json(&t)))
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
    let request = host::current_user_request(kind, host_name, token).ok_or_else(|| format!("{host_name} isn't a valid server name."))?;
    let r = crate::net::send(&request).map_err(|e| format!("Couldn't reach {host_name}: {e}"))?;
    if host::rejects_token(r.status) {
        return Err(format!("{host_name} didn't accept the token. Check that it's current and has the scopes {}.", scopes_hint(kind)));
    }
    match host::parse_username(&r.body, kind) {
        Some(name) if (200..300).contains(&r.status) => Ok(name),
        _ => Err(format!("{host_name} didn't answer like a {} server (HTTP {}). Check the server type.", kind_title(kind), r.status)),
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
        let resp = crate::net::send(&r).map_err(|e| format!("Couldn't reach {h}: {e}"))?;
        if host::rejects_token(resp.status) {
            return Err(token_rejected(h));
        }
        let page = (200..300).contains(&resp.status).then(|| host::parse_repos(&resp.body, account.kind, h)).flatten();
        let Some(page) = page else { return Err(format!("{h} didn't return a repository list (HTTP {}).", resp.status)) };
        // Offset pages can shift while we read them; keep the first copy.
        found.extend(page.into_iter().filter(|repo| seen.insert(repo.full_path.clone())));
        pages += 1;
        request = host::next_page_request(resp.header("link"), account.kind, h, &token);
    }
    Ok(found)
}

/// AccountError.noToken.
pub fn no_token(host_name: &str) -> String {
    format!("No token for {host_name} in the keyring. Sign in again in Settings › Accounts.")
}

/// AccountError.tokenRejected.
pub fn token_rejected(host_name: &str) -> String {
    format!("{host_name} didn't accept the token. Sign in again in Settings › Accounts.")
}

pub fn new_token(host_name: &str, kind: HostKind, username: &str, token: &str) -> (HostAccount, TokenSet) {
    (HostAccount::new(host_name, kind, username, AuthMethod::Token, None), TokenSet::new(token))
}

/// Keychain.swift: one Secret Service item per account. The attributes
/// (app, account id) are on secret-tool's command line; the secret only
/// on its stdin and stdout.
mod keyring {
    use super::*;

    const APP: &str = "git-cowork";

    fn run(args: &[&str], input: Option<&str>) -> Result<(bool, String, String), String> {
        let mut child = Command::new("secret-tool")
            .args(args)
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    "secret-tool isn't installed (package libsecret). Tokens are only kept in the keyring.".to_string()
                } else {
                    format!("Couldn't start secret-tool: {e}")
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

    fn problem(err: &str) -> String {
        let detail = if err.is_empty() { String::new() } else { format!(" {err}") };
        format!("The keyring didn't answer. Is a Secret Service (GNOME Keyring, KWallet) running and unlocked?{detail}")
    }

    pub fn store(account: &HostAccount, secret: &str) -> Result<(), String> {
        let id = account.id();
        let label = format!("git-cowork: {id}");
        let (ok, _, err) = run(&["store", "--label", &label, "application", APP, "account", &id], Some(secret))?;
        if ok { Ok(()) } else { Err(format!("Couldn't save the token in the keyring. {}", problem(&err))) }
    }

    /// None when the keyring has no item for the account.
    pub fn lookup(account: &HostAccount) -> Result<Option<String>, String> {
        let id = account.id();
        let (ok, out, err) = run(&["lookup", "application", APP, "account", &id], None)?;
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

    pub fn clear(account: &HostAccount) -> Result<(), String> {
        let id = account.id();
        let (ok, _, err) = run(&["clear", "application", APP, "account", &id], None)?;
        if ok || err.is_empty() { Ok(()) } else { Err(format!("Couldn't remove the token from the keyring. {}", problem(&err))) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_read_as_a_list() {
        assert_eq!(scopes_hint(HostKind::Github), "repo, workflow, read:org and write:public_key");
        assert_eq!(scopes_hint(HostKind::Gitea), "read:user and write:repository");
    }
}
