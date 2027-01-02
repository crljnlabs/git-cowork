//! SSHKeys.swift for Linux: "Create SSH Key…" makes a key with a random
//! passphrase, keeps the passphrase in the desktop keyring and adds the
//! public key to the account on the host. If anything fails, what this run
//! made is removed again, so a half-made key is never used.
//!
//! git-cowork's own git commands reach the key through an ssh config of
//! their own (core::host::ssh_key::app_config), and ssh asks git-cowork for
//! the passphrase as its SSH_ASKPASS (`askpass_main`). Deviation from the
//! Mac, which uses Apple's `UseKeychain`: ssh in the terminal can't use the
//! key, so there is no "SSH Host Entry…".

use git_cowork_core::signing::{Kind, SigningKey};
use git_cowork_core::i18n::{tr, trf};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use git_cowork_core::host::{self, ssh_key, AddKeyResult, AuthMethod, HostAccount};

use crate::accounts;

/// AccountError with needsSignIn: signing in again (or a new token) fixes it.
#[derive(Debug, Clone)]
pub struct KeyError {
    pub message: String,
    pub needs_sign_in: bool,
}

impl KeyError {
    fn new(message: impl Into<String>) -> Self {
        KeyError { message: message.into(), needs_sign_in: false }
    }
}

pub fn ssh_dir() -> Option<PathBuf> {
    git_cowork_core::dirs::home().map(|h| h.join(".ssh"))
}

/// Where the next key for this account will go.
pub fn planned_path(account: &HostAccount) -> Option<String> {
    let dir = ssh_dir()?;
    ssh_key::new_key_path(&dir.to_string_lossy(), &account.host, |p| Path::new(p).exists())
}

/// 32 random bytes as hex: long, and nothing ssh-keygen could trip over.
fn new_passphrase() -> Result<String, KeyError> {
    let mut bytes = [0u8; 32];
    random_bytes(&mut bytes).map_err(|e| KeyError::new(trf("Couldn't make a passphrase: %@", &[&e])))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// From the system's random generator.
#[cfg(unix)]
pub(crate) fn random_bytes(buf: &mut [u8]) -> std::io::Result<()> {
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(buf))
}

/// The system's random generator (BCryptGenRandom); no /dev/urandom here.
#[cfg(windows)]
pub(crate) fn random_bytes(buf: &mut [u8]) -> std::io::Result<()> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(algorithm: *mut std::ffi::c_void, buffer: *mut u8, len: u32, flags: u32) -> i32;
    }
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 2;
    // SAFETY: `buf` is valid for `len` bytes; no algorithm handle with this flag.
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status == 0 { Ok(()) } else { Err(std::io::Error::other(format!("BCryptGenRandom {status:#x}"))) }
}

/// A path as git's ssh reads it: on Windows git runs its own ssh (MSYS),
/// which takes C:/x but treats "\\" in ssh_config as an escape.
fn for_ssh(path: &str) -> String {
    if cfg!(windows) { path.replace('\\', "/") } else { path.to_string() }
}

/// Runs a tool with `input` on stdin; the status and stderr without ssh's
/// passphrase prompts (they share a line with the real message).
fn run(tool: &str, args: &[&str], input: &[u8]) -> (bool, String) {
    let child = git_cowork_core::run::program(tool)
        .args(args)
        // Read the passphrase from stdin, never from an askpass program: one
        // that answers nothing would give a key without a passphrase.
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("SSH_ASKPASS")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else { return (false, trf("%@ couldn't be started.", &[&tool])) };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    let ok = child.wait().map(|s| s.success()).unwrap_or(false);
    let mut text = err;
    for p in ["Enter same passphrase again: ", "Enter new passphrase (empty for no passphrase): "] {
        text = text.replace(p, "");
    }
    // `Enter passphrase for "<path>" (empty for no passphrase): `
    while let Some(i) = text.find("Enter passphrase") {
        let end = text[i..].find(": ").map(|j| i + j + 2).unwrap_or(text.len());
        text.replace_range(i..end, "");
    }
    (ok, text.trim().to_string())
}

fn remove_files(path: &str) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(format!("{path}.pub"));
}

fn machine_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| if cfg!(windows) { "Windows" } else { "Linux" }.into())
}

/// SSHKeys.create: returns the private key's path once the host has the
/// public key. Blocking; call it off the main thread.
pub fn create(account: &HostAccount) -> Result<String, KeyError> {
    let token = match accounts::tokens(account) {
        Ok(Some(t)) => t.access,
        Ok(None) => return Err(KeyError { message: accounts::no_token(&account.host), needs_sign_in: true }),
        Err(e) => return Err(KeyError::new(e)),
    };
    // ssh gets the passphrase from git-cowork through SSH_ASKPASS_REQUIRE.
    let version = git_cowork_core::run::program("ssh").arg("-V").output().map(|o| String::from_utf8_lossy(&o.stderr).to_string() + &String::from_utf8_lossy(&o.stdout)).unwrap_or_default();
    if !ssh_key::askpass_require_supported(&version) {
        let found = version.trim();
        return Err(KeyError::new(trf("SSH keys need OpenSSH 8.4 or later (for SSH_ASKPASS_REQUIRE). Found: %@", &[&if found.is_empty() { "no ssh" } else { found }])));
    }
    let dir = ssh_dir().ok_or_else(|| KeyError::new(tr("No home folder (HOME isn't set).")))?;
    if !dir.exists() {
        #[allow(unused_mut)]
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        let _ = b.create(&dir);
    }
    let path = planned_path(account).ok_or_else(|| KeyError::new(tr("Couldn't find a free file name for the key in ~/.ssh.")))?;
    // ssh shows at most 100 bytes of the path when it asks for the
    // passphrase; git-cowork couldn't tell a longer one from another key.
    if path.len() > 100 {
        return Err(KeyError::new(trf("The key's path is too long for ssh to name it in full (%@). git-cowork needs a home folder path under about 60 characters.", &[&path])));
    }

    // 1. Make the key. ssh-keygen won't replace a file that appeared meanwhile.
    let passphrase = new_passphrase()?;
    let comment = format!("{}@{} git-cowork", account.username, ssh_key::ssh_host(&account.host));
    let args = ssh_key::keygen_args(&path, &comment, &passphrase);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (ok, err) = run("ssh-keygen", &args, &ssh_key::passphrase_input(&passphrase, 2));
    let public_key = std::fs::read_to_string(format!("{path}.pub"));
    let Ok(public_key) = public_key.map_err(|_| ()).and_then(|k| if ok { Ok(k) } else { Err(()) }) else {
        if ok {
            remove_files(&path); // never delete a file ssh-keygen refused to replace
        }
        return Err(KeyError::new(trf("ssh-keygen failed: %@", &[&if err.is_empty() { tr("no key was written").to_string() } else { err }])));
    };
    // 2. The key must not open without the passphrase.
    let (opens_empty, _) = run("ssh-keygen", &["-y", "-P", "", "-f", &path], b"");
    if opens_empty {
        remove_files(&path);
        return Err(KeyError::new(tr("ssh-keygen wrote the key without a passphrase, so it was removed.")));
    }
    // 3. The passphrase into the keyring, where git-cowork's askpass finds it.
    if let Err(e) = accounts::store_ssh_passphrase(&path, &passphrase) {
        remove_files(&path);
        return Err(KeyError::new(e));
    }
    // 4. The public key to the account.
    match upload(&public_key, account, &token) {
        Ok(()) => Ok(path),
        Err(e) => {
            let _ = accounts::clear_ssh_passphrase(&path);
            remove_files(&path);
            Err(e)
        }
    }
}

fn upload(public_key: &str, account: &HostAccount, token: &str) -> Result<(), KeyError> {
    let title = ssh_key::title(&machine_name());
    let (Some(scope), Some(request)) = (account.kind.ssh_key_scope(), host::add_ssh_key_request(account.kind, &account.host, token, &title, public_key)) else {
        return Err(KeyError::new(trf("%@ servers can't take an SSH key from git-cowork.", &[&accounts::kind_title(account.kind)])));
    };
    let r = crate::net::send(&request).map_err(|e| KeyError::new(trf("Couldn't reach %@: %@", &[&account.host, &e])))?;
    match host::parse_add_ssh_key(r.status, &r.body, account.kind, r.header("x-oauth-scopes")) {
        AddKeyResult::Added => Ok(()),
        AddKeyResult::MissingScope => {
            let fix = if account.method == AuthMethod::Oauth {
                tr("Sign in again to allow it.").to_string()
            } else if account.method == AuthMethod::GhCli {
                trf("Run gh auth refresh --hostname %@ --scopes admin:public_key in a terminal, then try again.", &[&account.host])
            } else {
                trf("Make a new token with the scopes %@ and add it with Add Token.", &[&accounts::scopes_hint(account.kind)])
            };
            Err(KeyError { message: trf("Your sign-in on %@ isn't allowed to add SSH keys (needs the %@ scope). %@", &[&account.host, &scope, &fix]), needs_sign_in: true })
        }
        AddKeyResult::SignedOut => Err(KeyError { message: accounts::token_rejected(&account.host), needs_sign_in: true }),
        AddKeyResult::Failed(reason) => Err(KeyError::new(trf("%@ didn't add the key: %@", &[&account.host, &reason]))),
    }
}

/// Whether this process was started by ssh as git-cowork's askpass: the
/// marker variable is set and SSH_ASKPASS is this very program.
pub fn is_askpass() -> bool {
    if std::env::var_os(ssh_key::ASKPASS_ENV).is_none() {
        return false;
    }
    let me = std::env::current_exe().ok();
    let asked = std::env::var_os("SSH_ASKPASS").map(PathBuf::from);
    me.is_some() && me.as_deref().and_then(|m| m.canonicalize().ok()) == asked.as_deref().and_then(|a| a.canonicalize().ok())
}

/// ssh's askpass: prints the passphrase of one of git-cowork's keys when ssh
/// asks for exactly that. Confirmations (SSH_ASKPASS_PROMPT set), password
/// prompts and other keys go to the askpass the person had before, if any;
/// otherwise nothing is answered. Returns the exit code.
pub fn askpass_main() -> i32 {
    let prompt = std::env::args().nth(1).unwrap_or_default();
    if std::env::var_os("SSH_ASKPASS_PROMPT").is_none()
        && let Some(asked) = ssh_key::askpass_key_path(&prompt)
        && let Some(path) = accounts::all().into_iter().filter_map(|a| a.ssh_key).find(|k| for_ssh(k) == for_ssh(asked))
        && let Ok(Some(passphrase)) = accounts::ssh_passphrase(&path)
    {
        println!("{passphrase}");
        return 0;
    }
    let me = std::env::current_exe().ok().and_then(|m| m.canonicalize().ok());
    match std::env::var_os(ssh_key::PREVIOUS_ASKPASS_ENV).filter(|p| !p.is_empty()) {
        Some(prev) if PathBuf::from(&prev).canonicalize().ok() != me => git_cowork_core::run::program(&prev)
            .args(std::env::args_os().skip(1))
            .env("SSH_ASKPASS", &prev)
            .env_remove(ssh_key::ASKPASS_ENV)
            .env_remove(ssh_key::PREVIOUS_ASKPASS_ENV)
            .status()
            .ok()
            .and_then(|s| s.code())
            .unwrap_or(1),
        _ => 1,
    }
}

/// The socket of the SSH agent picked in Settings; None: the system's.
pub fn agent() -> Option<String> {
    if cfg!(windows) {
        return None; // git's own ssh there can't reach a Windows agent
    }
    ssh_key::agent_socket(&git_cowork_core::settings::current().ssh_agent, &git_cowork_core::dirs::home()?)
}

/// A key the person has already: in the agent, or in ~/.ssh.
#[derive(Debug, Clone)]
pub struct ExistingKey {
    pub public: ssh_key::PublicKey,
    /// Its file in ~/.ssh: the private key, or the public one when only an
    /// agent has the private part. None: only the agent knows it.
    pub file: Option<String>,
}

/// The keys in ~/.ssh and in the agent. Blocking (asks the agent).
pub fn existing() -> Vec<ExistingKey> {
    let mut keys: Vec<ExistingKey> = vec![];
    let files = ssh_dir().and_then(|d| std::fs::read_dir(d).ok());
    let mut files: Vec<PathBuf> = files.into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "pub")).collect();
    files.sort();
    for f in files {
        let Some(public) = std::fs::read_to_string(&f).ok().and_then(|t| ssh_key::public_keys(&t).into_iter().next()) else { continue };
        let private = f.with_extension("");
        let file = if private.is_file() { private } else { f };
        keys.push(ExistingKey { public, file: Some(file.to_string_lossy().into_owned()) });
    }
    for public in in_agent(agent()) {
        if !keys.iter().any(|k| k.public.key == public.key) {
            keys.push(ExistingKey { public, file: None });
        }
    }
    keys
}

/// What an agent has; without a socket the system's.
fn in_agent(socket: Option<String>) -> Vec<ssh_key::PublicKey> {
    let mut add = git_cowork_core::run::program("ssh-add");
    add.arg("-L").stdin(Stdio::null());
    if let Some(socket) = socket {
        add.env("SSH_AUTH_SOCK", socket);
    }
    ssh_key::public_keys(&add.output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default())
}

/// The SSH keys git can sign with, by itself and in the terminal too: in the
/// system's agent, or a file without a passphrase (those git-cowork made have
/// one only it knows). Blocking.
pub fn for_signing() -> Vec<SigningKey> {
    let agent = in_agent(None);
    let opens = |file: &str| git_cowork_core::run::program("ssh-keygen").args(["-y", "-P", "", "-f", file]).stdin(Stdio::null()).output().is_ok_and(|o| o.status.success());
    existing()
        .into_iter()
        .filter(|k| agent.iter().any(|a| a.key == k.public.key) || k.file.as_ref().is_some_and(|f| !f.ends_with(".pub") && opens(f)))
        .map(|k| {
            let file = k.file.as_deref().and_then(|f| Path::new(f).file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut known_as = vec![k.public.key.clone()];
            known_as.extend(k.file.iter().flat_map(|f| [f.clone(), format!("{f}.pub")]));
            SigningKey {
                kind: Kind::Ssh,
                value: k.file.unwrap_or_else(|| format!("key::{}", k.public.key)),
                name: if k.public.name.is_empty() { file.clone() } else { k.public.name },
                detail: file,
                known_as,
                expires: None,
                usable: true,
            }
        })
        .collect()
}

/// The account uses this key from now on. Of a key that is only in the
/// agent, the public part is kept: ssh asks the agent for exactly that one.
pub fn assign(account: &HostAccount, key: &ExistingKey) -> Result<(), String> {
    let path = match &key.file {
        Some(f) => f.clone(),
        None => {
            let dir = git_cowork_core::dirs::config().ok_or(tr("No folder for settings (HOME isn't set)."))?.join("ssh-keys");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let file = dir.join(format!("{}.pub", host::credentials::short_hash(&key.public.key)));
            std::fs::write(&file, format!("{}\n", key.public.key)).map_err(|e| e.to_string())?;
            // ssh refuses an identity file others can read.
            #[cfg(unix)]
            std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o600)).map_err(|e| e.to_string())?;
            file.to_string_lossy().into_owned()
        }
    };
    accounts::set_ssh_key(account, Some(&path))
}

/// GitRunner's SSH part: the environment that makes git's ssh use the agent
/// picked in Settings and the keys of `selected`, or nothing when there is
/// neither, or the person picked
/// an ssh command themselves (GIT_SSH_COMMAND, GIT_SSH, core.sshCommand).
pub fn ssh_env(repo: &Path, selected: &[HostAccount], runtime: &Path) -> Vec<(String, String)> {
    let keys: Vec<(String, String)> = selected.iter().filter_map(|a| a.ssh_key.clone().filter(|p| Path::new(p).is_file()).map(|p| (a.host.clone(), for_ssh(&p)))).collect();
    let agent = agent();
    if (keys.is_empty() && agent.is_none()) || std::env::var_os("GIT_SSH_COMMAND").is_some() || std::env::var_os("GIT_SSH").is_some() {
        return Vec::new();
    }
    if !git_cowork_core::run::text(repo, &["config", "--get", "core.sshCommand"]).trim().is_empty() {
        return Vec::new();
    }
    let pairs: Vec<(&str, &str)> = keys.iter().map(|(h, p)| (h.as_str(), p.as_str())).collect();
    let config = ssh_key::app_config(&pairs, agent.as_deref(), &ssh_key::DEFAULT_INCLUDES);
    // Named after its contents, so repositories using different accounts
    // each keep their own file.
    let file = runtime.join(format!("ssh_config-{}", host::credentials::short_hash(&config)));
    let current = || std::fs::read_to_string(&file).ok().as_deref() == Some(config.as_str());
    if !current() {
        use std::sync::atomic::{AtomicU64, Ordering};
        // Several tabs may write at once: a temp file of their own each.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let tmp = runtime.join(format!(".ssh_config-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let written = options.open(&tmp).and_then(|mut f| f.write_all(config.as_bytes()));
        let moved = written.and_then(|_| std::fs::rename(&tmp, &file));
        let _ = std::fs::remove_file(&tmp);
        if moved.is_err() && !current() {
            return Vec::new();
        }
    }
    let mut env = vec![("GIT_SSH_COMMAND".to_string(), ssh_key::ssh_command(&for_ssh(&file.to_string_lossy())))];
    // Without a key of an account there is no passphrase to answer with.
    let Some(me) = std::env::current_exe().ok().filter(|_| !keys.is_empty()) else { return env };
    env.extend([
        ("SSH_ASKPASS".to_string(), for_ssh(&me.to_string_lossy())),
        ("SSH_ASKPASS_REQUIRE".to_string(), "force".to_string()),
        (ssh_key::ASKPASS_ENV.to_string(), "1".to_string()),
    ]);
    if let Some(prev) = previous_askpass() {
        env.push((ssh_key::PREVIOUS_ASKPASS_ENV.to_string(), prev));
    }
    env
}

/// The askpass ssh would have used for other prompts: SSH_ASKPASS, else
/// (with a display) the distribution's built-in default, if installed.
fn previous_askpass() -> Option<String> {
    if let Some(p) = std::env::var_os("SSH_ASKPASS").filter(|p| !p.is_empty()) {
        return Some(p.to_string_lossy().into_owned());
    }
    if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return None;
    }
    // Arch, Fedora/RHEL, Debian/Ubuntu (ssh's compiled-in _PATH_SSH_ASKPASS_DEFAULT).
    ["/usr/lib/ssh/ssh-askpass", "/usr/libexec/openssh/ssh-askpass", "/usr/bin/ssh-askpass"].into_iter().find(|p| Path::new(p).is_file()).map(str::to_string)
}
