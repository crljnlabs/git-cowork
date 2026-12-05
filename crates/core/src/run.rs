//! Runs git the way the Mac app does (GitDefaults.swift, GitEnvironment in
//! CoworkKit/Subprocess.swift): the same `-c` overrides before every command
//! and the same environment.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// What a command that may talk to a server gets from the app's signed-in
/// accounts (GitRunner: Credentials.prepare/configArgs/sshCommand).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct NetworkSetup {
    /// `-c` options, before the subcommand.
    pub args: Vec<String>,
    /// Environment (GIT_SSH_COMMAND and the askpass for an account's SSH key).
    pub env: Vec<(String, String)>,
}

/// Gets the folder and the arguments; may fill a credential cache first.
pub type NetworkHook = dyn Fn(&Path, &[&str]) -> NetworkSetup + Send + Sync;

static NETWORK_HOOK: OnceLock<Box<NetworkHook>> = OnceLock::new();

/// Set once, by the app. The CLI and tests leave git's own setup alone.
pub fn set_network_hook(hook: Box<NetworkHook>) {
    let _ = NETWORK_HOOK.set(hook);
}

/// `-c` overrides beat any config in the repository, so a repository someone
/// shares with you can't use them to run commands on its own.
pub const CONFIG_ARGS: &[&str] = &[
    "-c",
    "core.quotepath=false", // paths as plain UTF-8
    "-c",
    "color.ui=false", // output gets parsed, not shown raw
    // core.fsmonitor names a program git runs on every `git status`. The app
    // runs status by itself, so a repository's own config could otherwise
    // run code just by being opened.
    "-c",
    "core.fsmonitor=false",
    // An HTTPS transfer that stalls (no byte for a minute) fails instead of
    // hanging; a slow but moving one goes on.
    "-c",
    "http.lowSpeedLimit=1",
    "-c",
    "http.lowSpeedTime=60",
];

#[derive(Debug, Clone)]
pub struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl Output {
    pub fn ok(&self) -> bool {
        self.code == 0
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
}

/// A failed git command, with git's own message.
#[derive(Debug, Clone)]
pub struct GitError {
    pub args: Vec<String>,
    pub message: String,
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "git {}: {}", self.args.join(" "), self.message)
    }
}

pub fn command(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new("git");
    let setup = match NETWORK_HOOK.get() {
        Some(hook) if crate::host::credentials::needs_credentials(args) => hook(dir, args),
        _ => NetworkSetup::default(),
    };
    c.envs(setup.env);
    c.arg("-C")
        .arg(dir)
        .args(CONFIG_ARGS)
        .args(setup.args)
        .args(args)
        // Fail instead of waiting for a password on a missing tty, no
        // optional locks (status must not touch the index, which would
        // retrigger file watching), default messages instead of an editor,
        // English messages (some get matched).
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_EDITOR", "true")
        .env("GIT_MERGE_AUTOEDIT", "no")
        .env("LC_ALL", "C.UTF-8");
    c
}

/// Runs git; `input` goes to stdin.
pub fn execute(dir: &Path, args: &[&str], input: Option<&[u8]>) -> Output {
    execute_env(dir, args, input, &[])
}

/// `execute` with extra environment variables (the cowork writes need a
/// temporary GIT_INDEX_FILE and the commit identity).
pub fn execute_env(dir: &Path, args: &[&str], input: Option<&[u8]>, env: &[(&str, &str)]) -> Output {
    let mut c = command(dir, args);
    let own_askpass = c.get_envs().any(|(k, v)| k == crate::host::ssh_key::ASKPASS_ENV && v.is_some());
    c.envs(env.iter().copied());
    // A background command says "never ask" (SSH_ASKPASS_REQUIRE=never).
    // git-cowork's own askpass asks nobody, it reads the keyring, so it
    // stays; prompts for other keys and servers aren't passed on.
    if own_askpass && env.iter().any(|(k, v)| *k == "SSH_ASKPASS_REQUIRE" && *v == "never") {
        c.env("SSH_ASKPASS_REQUIRE", "force").env_remove(crate::host::ssh_key::PREVIOUS_ASKPASS_ENV);
    }
    c.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match c.spawn() {
        Ok(c) => c,
        Err(e) => return Output { code: -1, stdout: Vec::new(), stderr: e.to_string() },
    };
    if let Some(input) = input {
        // Write from another thread: a big patch could fill the pipe while
        // git fills stdout.
        let mut stdin = child.stdin.take().unwrap();
        let data = input.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&data);
        });
    }
    match child.wait_with_output() {
        Ok(o) => Output {
            code: o.status.code().unwrap_or(-1),
            stdout: o.stdout,
            stderr: String::from_utf8_lossy(&o.stderr).trim().to_string(),
        },
        Err(e) => Output { code: -1, stdout: Vec::new(), stderr: e.to_string() },
    }
}

/// stdout as text, or "" when git fails (for queries where failure just
/// means "nothing").
pub fn text(dir: &Path, args: &[&str]) -> String {
    let o = execute(dir, args, None);
    if o.ok() { o.text() } else { String::new() }
}

/// For actions: Ok, or git's error message.
pub fn run(dir: &Path, args: &[&str], input: Option<&[u8]>) -> Result<Output, GitError> {
    let o = execute(dir, args, input);
    if o.ok() {
        Ok(o)
    } else {
        let message = if o.stderr.is_empty() { format!("exit code {}", o.code) } else { o.stderr.clone() };
        Err(GitError { args: args.iter().map(|s| s.to_string()).collect(), message })
    }
}
