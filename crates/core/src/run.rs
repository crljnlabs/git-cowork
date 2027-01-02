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

/// A program run in the background (git, ssh, curl…). On Windows it gets
/// no console window of its own (CREATE_NO_WINDOW): the app has none, so
/// every git call would flash one.
pub fn program(name: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(name);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    c
}

pub fn command(dir: &Path, args: &[&str]) -> Command {
    let mut c = program("git");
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
    let (start, t) = (std::time::SystemTime::now(), std::time::Instant::now());
    let o = execute_unlogged(dir, args, input, env);
    crate::log::record_background(dir, args, start, t.elapsed(), &o);
    o
}

/// `execute_env` for log::run_env, which makes its own entry.
pub(crate) fn execute_unlogged(dir: &Path, args: &[&str], input: Option<&[u8]>, env: &[(&str, &str)]) -> Output {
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
    wait_with_timeout(child, timeout(args))
}

/// GitDefaults.timeout(for:): commands that talk to a server stop after a
/// while, so a hanging connection (SSH, a server that never answers) can't
/// block the repository's actions forever. Clone has none (a big repository
/// may take long), local commands have none either.
pub fn timeout(args: &[&str]) -> Option<std::time::Duration> {
    let secs = match *args.iter().find(|a| !a.starts_with('-'))? {
        "ls-remote" => 60,
        "fetch" | "pull" | "push" => 600,
        _ => return None,
    };
    Some(std::time::Duration::from_secs(secs))
}

/// Collects the output; past `limit` the process is killed and stderr ends
/// with "git stopped after N s." (Subprocess.run).
pub fn wait_with_timeout(mut child: std::process::Child, limit: Option<std::time::Duration>) -> Output {
    let Some(limit) = limit else {
        return match child.wait_with_output() {
            Ok(o) => Output { code: o.status.code().unwrap_or(-1), stdout: o.stdout, stderr: String::from_utf8_lossy(&o.stderr).trim().to_string() },
            Err(e) => Output { code: -1, stdout: Vec::new(), stderr: e.to_string() },
        };
    };
    use std::io::Read;
    // Both pipes drain in their own threads, so a full pipe never stalls git.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            let _ = tx.send(buf);
        });
        rx
    };
    let out = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let deadline = std::time::Instant::now() + limit;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if std::time::Instant::now() >= deadline => {
                timed_out = true;
                let _ = child.kill();
                break child.wait().ok();
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
            Err(_) => break None,
        }
    };
    // After a kill, an ssh that git started may still hold the pipes open:
    // what came so far is enough, the reader threads end with ssh.
    let collect = |rx: std::sync::mpsc::Receiver<Vec<u8>>| {
        if timed_out { rx.recv_timeout(std::time::Duration::from_secs(1)).unwrap_or_default() } else { rx.recv().unwrap_or_default() }
    };
    let stdout = collect(out);
    let mut stderr = String::from_utf8_lossy(&collect(err)).trim().to_string();
    if timed_out {
        stderr.push_str(&format!("\ngit stopped after {} s.", limit.as_secs()));
        stderr = stderr.trim().to_string();
    }
    Output { code: if timed_out { -1 } else { status.and_then(|s| s.code()).unwrap_or(-1) }, stdout, stderr }
}

/// stdout as text, or "" when git fails (for queries where failure just
/// means "nothing").
pub fn text(dir: &Path, args: &[&str]) -> String {
    let o = execute(dir, args, None);
    if o.ok() { o.text() } else { String::new() }
}

impl Output {
    /// What git said about a failure. Usually stderr; `git merge` and `git
    /// pull` name their conflicts on stdout.
    pub fn failure_text(&self) -> String {
        let out = self.text();
        let out = out.trim();
        let conflicts = out.lines().any(|l| l.starts_with("CONFLICT ("));
        match (self.stderr.is_empty(), out.is_empty()) {
            (true, true) => format!("exit code {}", self.code),
            (true, false) => out.to_string(),
            (false, _) if conflicts => format!("{out}\n{}", self.stderr),
            _ => self.stderr.clone(),
        }
    }
}

/// For actions: Ok, or git's error message.
pub fn run(dir: &Path, args: &[&str], input: Option<&[u8]>) -> Result<Output, GitError> {
    let o = execute(dir, args, input);
    if o.ok() {
        Ok(o)
    } else {
        let message = o.failure_text();
        Err(GitError { args: args.iter().map(|s| s.to_string()).collect(), message })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_failure_names_conflicts_from_stdout() {
        let o = |out: &str, err: &str| Output { code: 1, stdout: out.into(), stderr: err.into() }.failure_text();
        assert_eq!(o("", ""), "exit code 1");
        assert_eq!(o("Auto-merging a\nCONFLICT (content): Merge conflict in a\n", ""), "Auto-merging a\nCONFLICT (content): Merge conflict in a");
        assert_eq!(o("CONFLICT (content): Merge conflict in a\n", "From server"), "CONFLICT (content): Merge conflict in a\nFrom server");
        assert_eq!(o("some progress", "fatal: no"), "fatal: no");
    }

    /// GitDefaultsTests.onlyServerCommandsTimeOut.
    #[test]
    fn only_server_commands_time_out() {
        assert_eq!(timeout(&["fetch", "--prune", "origin"]), Some(Duration::from_secs(600)));
        assert_eq!(timeout(&["push", "-u", "origin", "main"]), Some(Duration::from_secs(600)));
        assert_eq!(timeout(&["ls-remote", "origin"]), Some(Duration::from_secs(60)));
        assert_eq!(timeout(&["clone", "url", "dir"]), None);
        assert_eq!(timeout(&["status", "--porcelain"]), None);
        // A branch named "push" isn't a push.
        assert_eq!(timeout(&["switch", "push"]), None);
    }

    /// Needs sh, which Windows doesn't have on PATH.
    #[test]
    #[cfg(unix)]
    fn a_hanging_process_is_stopped() {
        let child = Command::new("sh").args(["-c", "echo started; echo oops >&2; exec sleep 30"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let t = Instant::now();
        let o = wait_with_timeout(child, Some(Duration::from_millis(300)));
        assert!(t.elapsed() < Duration::from_secs(5));
        assert!(!o.ok());
        assert_eq!(o.text().trim(), "started");
        assert_eq!(o.stderr, "oops\ngit stopped after 0 s.");

        // A child that outlives the killed process (ssh under git) keeps
        // the pipes open: still back soon, with what it had.
        let child = Command::new("sh").args(["-c", "echo started; sleep 30 & exec sleep 30"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let t = Instant::now();
        let o = wait_with_timeout(child, Some(Duration::from_millis(300)));
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        assert_eq!(o.stderr, "git stopped after 0 s.");

        let child = Command::new("sh").args(["-c", "echo done; exit 3"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let o = wait_with_timeout(child, Some(Duration::from_secs(10)));
        assert_eq!((o.code, o.text().trim()), (3, "done"));
    }
}
