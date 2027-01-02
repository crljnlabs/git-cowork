//! SSHKey.swift for Linux: where the optional SSH key of an account lives,
//! how `ssh-keygen` makes it, and the ssh config git-cowork's own git
//! commands use.
//!
//! On the Mac the key's passphrase lives in the login Keychain and Apple's
//! ssh reads it through `UseKeychain`. Here the passphrase is in the Secret
//! Service, and ssh asks git-cowork for it as its `SSH_ASKPASS` (the app
//! answers only ssh's passphrase prompt for its own keys, see
//! `askpass_key_path`). Not ported: `hostEntry` (ssh in the terminal has no
//! way to get the random passphrase).

/// Host name SSH remotes use: an account's host without its HTTPS port.
pub fn ssh_host(host: &str) -> &str {
    // Swift's split drops empty pieces, so ":8443" gives "8443".
    host.split(':').find(|p| !p.is_empty()).unwrap_or(host)
}

/// `<ssh_dir>/git-cowork_<host>`, or `…_2`, `…_3` when taken. None when a
/// host name could escape the folder (normalized hosts never do).
pub fn new_key_path(ssh_dir: &str, host: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    let name = ssh_host(host);
    if name.is_empty() || !name.chars().all(|c| c.is_alphabetic() || c.is_numeric() || c == '.' || c == '-') || name.starts_with('.') {
        return None;
    }
    let file = format!("git-cowork_{name}");
    let base = match ssh_dir.trim_end_matches('/') {
        "" if ssh_dir.is_empty() => file,
        dir => format!("{dir}/{file}"),
    };
    (1..=99)
        .map(|n| if n == 1 { base.clone() } else { format!("{base}_{n}") })
        .find(|path| !exists(path) && !exists(&format!("{path}.pub")))
}

/// Arguments for `ssh-keygen`. The passphrase comes on stdin (see
/// `passphrase_input`), never on the command line where `ps` shows it.
/// Except on Windows: there OpenSSH 9.5, started without a console (as the
/// app starts it), ignored the passphrase on stdin and waited for ever in
/// a test. There it is `-N`; only this user and administrators can read another
/// process's command line, and it is the app's own random passphrase.
/// ssh-keygen asks before overwriting a file and reads the answer from stdin
/// too, so an existing file is never replaced.
///
/// Run it with `SSH_ASKPASS_REQUIRE=never`: without a terminal but with
/// `DISPLAY` set, ssh-keygen (OpenSSH 10.6, tested) asks an askpass program
/// instead of reading stdin, and one that answers nothing gives a key
/// without a passphrase. Check the result with `-y -P ""` too.
pub fn keygen_args(path: &str, comment: &str, passphrase: &str) -> Vec<String> {
    let mut args = ["-q", "-t", "ed25519", "-C", comment, "-f", path].map(str::to_string).to_vec();
    if cfg!(windows) {
        args.extend(["-N".to_string(), passphrase.to_string()]);
    }
    args
}

/// stdin for ssh-keygen (asks twice) or ssh-add (asks once).
pub fn passphrase_input(passphrase: &str, times: usize) -> Vec<u8> {
    format!("{passphrase}\n").repeat(times).into_bytes()
}

/// The app's ssh config. First match wins in ssh, so these blocks come
/// before the person's own config, which is included for everything else.
/// No `UseKeychain` (Apple's ssh only); `AddKeysToAgent no` keeps the key
/// out of the person's agent. `agent`: the socket of the agent picked in
/// Settings, which beats the person's own `IdentityAgent`.
pub fn app_config(keys: &[(&str, &str)], agent: Option<&str>, includes: &[&str]) -> String {
    let mut lines = vec!["# Written by git-cowork for its own git commands. Changes are overwritten.".to_string(), String::new()];
    // ssh expands %-tokens and ${VARIABLES} here.
    if let Some(socket) = agent.filter(|a| a.starts_with('/') && !a.contains(['"', '\n', '\r', '$'])) {
        lines.extend(["Host *".into(), format!("  IdentityAgent \"{}\"", socket.replace('%', "%%")), String::new()]);
    }
    for (host, key) in keys {
        let Some(block) = host_block(host, key) else { continue };
        lines.extend(block);
        lines.push(String::new());
    }
    lines.push("Host *".into());
    lines.extend(includes.iter().map(|i| format!("  Include {i}")));
    lines.join("\n") + "\n"
}

/// 1Password's agent, below the home folder (Settings › Developer there).
pub const ONE_PASSWORD_SOCKET: &str = if cfg!(target_os = "macos") { "Library/Group Containers/2BUA8C4S2C.com.1password/t/agent.sock" } else { ".1password/agent.sock" };

/// The socket for the ssh_agent setting; None: the system's agent.
pub fn agent_socket(setting: &str, home: &std::path::Path) -> Option<String> {
    let below = |p: &str| home.join(p).to_string_lossy().into_owned();
    match setting.trim() {
        "" => None,
        "1password" => Some(below(ONE_PASSWORD_SOCKET)),
        s => Some(s.strip_prefix("~/").map(below).unwrap_or_else(|| s.to_string())),
    }
}

/// Whether ssh gets its keys from 1Password: by the setting here, or with
/// that left to the system, by the socket it uses or ssh's own config.
pub fn uses_one_password(setting: &str, home: &std::path::Path) -> bool {
    let named = |s: &str| s.to_lowercase().contains("1password");
    match setting.trim() {
        "" => std::env::var("SSH_AUTH_SOCK").is_ok_and(|s| named(&s)) || std::fs::read_to_string(home.join(".ssh/config")).is_ok_and(|s| named(&s)),
        s => named(s),
    }
}

/// A public key as `ssh-add -L` and `.pub` files have it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey {
    /// "ssh-ed25519 AAAA…", without the comment.
    pub key: String,
    /// Its comment: the item's name in 1Password, often an email elsewhere.
    pub name: String,
}

/// The keys in `ssh-add -L`'s output or a `.pub` file; other lines ("The
/// agent has no identities.") are left out.
pub fn public_keys(text: &str) -> Vec<PublicKey> {
    text.lines()
        .filter_map(|l| {
            let mut parts = l.trim().splitn(3, ' ');
            let (kind, data) = (parts.next()?, parts.next()?);
            let known = ["ssh-", "ecdsa-", "sk-"].iter().any(|p| kind.starts_with(p)) && kind.chars().all(|c| c.is_ascii_alphanumeric() || "-@.".contains(c));
            let base64 = data.starts_with("AAAA") && data.chars().all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c));
            (known && base64).then(|| PublicKey { key: format!("{kind} {data}"), name: parts.next().unwrap_or("").trim().to_string() })
        })
        .collect()
}

/// The person's own ssh config, included after git-cowork's blocks.
pub const DEFAULT_INCLUDES: [&str; 2] = ["~/.ssh/config", "/etc/ssh/ssh_config"];

fn host_block(host: &str, identity_file: &str) -> Option<Vec<String>> {
    let name = ssh_host(host);
    if crate::host::HostAccount::normalize_host(name).as_deref() != Some(name) || name.contains(':') || identity_file.contains(['"', '\n', '\r']) {
        return None;
    }
    // ssh expands %-tokens in IdentityFile.
    let file = identity_file.replace('%', "%%");
    Some(vec![format!("Host {name}"), format!("  IdentityFile \"{file}\""), "  IdentitiesOnly yes".into(), "  AddKeysToAgent no".into()])
}

/// Set for ssh's askpass when it is git-cowork: the app answers as askpass.
pub const ASKPASS_ENV: &str = "GIT_COWORK_ASKPASS";
/// The askpass the person had before, for prompts that aren't git-cowork's.
pub const PREVIOUS_ASKPASS_ENV: &str = "GIT_COWORK_PREVIOUS_ASKPASS";

/// `GIT_SSH_COMMAND`; git runs it through the shell. `ssh` from PATH.
pub fn ssh_command(config_path: &str) -> String {
    format!("ssh -F {}", super::credentials::shell_quote(config_path))
}

/// The key file ssh asks the passphrase for, when `prompt` is exactly ssh's
/// prompt for a key ("Enter passphrase for key '<path>': "). ssh cuts the
/// path at 100 bytes, so a longer path never matches a key in full.
pub fn askpass_key_path(prompt: &str) -> Option<&str> {
    let path = prompt.strip_prefix("Enter passphrase for key '")?.strip_suffix("': ")?;
    (!path.is_empty() && !path.contains('\n')).then_some(path)
}

/// Whether `ssh -V` output is OpenSSH 8.4 or later (SSH_ASKPASS_REQUIRE).
pub fn askpass_require_supported(version: &str) -> bool {
    let Some(rest) = version.trim().strip_prefix("OpenSSH_") else { return false };
    let num: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let mut parts = num.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    (major, minor) >= (8, 4)
}

/// Name shown in the host's list of SSH keys.
pub fn title(machine: &str) -> String {
    format!("git-cowork on {machine}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_config_puts_own_keys_first() {
        let c = app_config(&[("github.com", "/home/a/.ssh/git-cowork_github.com"), ("git.corp:8443", "/k/100%")], None, &DEFAULT_INCLUDES);
        assert_eq!(
            c,
            "# Written by git-cowork for its own git commands. Changes are overwritten.\n\nHost github.com\n  IdentityFile \"/home/a/.ssh/git-cowork_github.com\"\n  IdentitiesOnly yes\n  AddKeysToAgent no\n\nHost git.corp\n  IdentityFile \"/k/100%%\"\n  IdentitiesOnly yes\n  AddKeysToAgent no\n\nHost *\n  Include ~/.ssh/config\n  Include /etc/ssh/ssh_config\n"
        );
        // A quote or newline in the path, or a bad host, leaves the block out.
        assert!(!app_config(&[("github.com", "/a\"b")], None, &[]).contains("Host github.com"));
        assert!(!app_config(&[("bad host", "/k")], None, &[]).contains("Host bad"));
        assert_eq!(ssh_command("/run/user/1/git-cowork/ssh_config-ab"), "ssh -F '/run/user/1/git-cowork/ssh_config-ab'");
    }

    /// Asks ssh itself: two accounts on one server each get their own key
    /// from the agent picked in Settings, whatever ~/.ssh/config says.
    #[test]
    fn the_picked_agent_and_key_win() {
        let dir = crate::host::credentials::tests::TempDir::new("agent");
        let own = dir.path.join("own");
        std::fs::write(&own, "Host github.com\n  IdentityAgent /own/agent\n  IdentityFile /own/key\n").unwrap();
        let socket = agent_socket("1password", Path::new("/Users/a b")).unwrap();
        for key in ["/k/private.pub", "/k/work.pub"] {
            let file = dir.path.join("config");
            std::fs::write(&file, app_config(&[("github.com", key)], Some(&socket), &[&own.to_string_lossy()])).unwrap();
            let out = Command::new("ssh").arg("-F").arg(&file).args(["-G", "github.com"]).output().unwrap();
            let out = String::from_utf8_lossy(&out.stdout).into_owned();
            let all = |name: &str| out.lines().filter_map(|l| l.strip_prefix(name)).map(str::to_string).collect::<Vec<_>>();
            assert_eq!(all("identityagent "), [socket.clone()], "{out}");
            assert_eq!(all("identityfile ")[0], key);
            assert_eq!(all("identitiesonly "), ["yes"]);
        }
        assert_eq!(agent_socket(" ", Path::new("/h")), None);
        assert_eq!(agent_socket("~/a.sock", Path::new("/h")).as_deref(), Some("/h/a.sock"));
        for bad in ["relative.sock", "/a\"\nProxyCommand x", "/${HOME}/x"] {
            assert!(!app_config(&[], Some(bad), &[]).contains("IdentityAgent"), "{bad}");
        }
    }

    #[test]
    fn reads_public_keys() {
        let keys = public_keys("ssh-ed25519 AAAAC3Nz GitHub work\nThe agent has no identities.\nssh-rsa AAAAB3== \nssh-ed25519 -----BEGIN x\n");
        assert_eq!(keys, [PublicKey { key: "ssh-ed25519 AAAAC3Nz".into(), name: "GitHub work".into() }, PublicKey { key: "ssh-rsa AAAAB3==".into(), name: String::new() }]);
    }

    #[test]
    fn askpass_answers_only_the_key_prompt() {
        assert_eq!(askpass_key_path("Enter passphrase for key '/h/.ssh/git-cowork_github.com': "), Some("/h/.ssh/git-cowork_github.com"));
        assert_eq!(askpass_key_path("git@github.com's password: "), None);
        assert_eq!(askpass_key_path("Are you sure you want to continue connecting (yes/no/[fingerprint])? "), None);
        assert_eq!(askpass_key_path("Enter passphrase for key '': "), None);
        assert!(askpass_require_supported("OpenSSH_10.6p2, OpenSSL 4.1.1"));
        assert!(askpass_require_supported("OpenSSH_8.4p1 Debian"));
        assert!(!askpass_require_supported("OpenSSH_8.2p1 Ubuntu"));
        assert!(!askpass_require_supported("Dropbear"));
    }
    use std::collections::HashSet;
    use std::io::Write;
    use std::path::Path;
    use std::process::{Command, Stdio};

    #[test]
    fn key_paths() {
        assert_eq!(ssh_host("git.example.com:8443"), "git.example.com");
        let taken: HashSet<&str> = ["/h/.ssh/git-cowork_github.com", "/h/.ssh/git-cowork_github.com_2.pub"].into();
        assert_eq!(new_key_path("/h/.ssh", "gitlab.com", |p| taken.contains(p)).as_deref(), Some("/h/.ssh/git-cowork_gitlab.com"));
        assert_eq!(new_key_path("/h/.ssh", "github.com", |p| taken.contains(p)).as_deref(), Some("/h/.ssh/git-cowork_github.com_3"));
        assert_eq!(new_key_path("/h/.ssh", "../x", |_| false), None);
        assert_eq!(new_key_path("/h/.ssh", "a/b", |_| false), None);
        assert_eq!(new_key_path("/h/.ssh/", "a.org:22", |_| false).as_deref(), Some("/h/.ssh/git-cowork_a.org"));
    }

    /// `passphrases` without `newPassphrase` (not ported).
    #[test]
    fn passphrases() {
        assert_eq!(passphrase_input("p", 2), b"p\np\n");
        assert_eq!(title("laptop"), "git-cowork on laptop");
    }

    /// ssh-keygen takes the passphrase on stdin and won't replace a file.
    #[test]
    fn keygen_reads_passphrase_from_stdin() {
        let dir = crate::host::credentials::tests::TempDir::new("keygen");
        let path = dir.path.join("k").to_string_lossy().into_owned();
        let pass = "q8Zl3sJ0b2cH+u7XyT1n5wVfR4kE9aMdP6oGiL0eBzA=";

        let run = |args: &[String], input: &[u8]| -> bool {
            let mut child = Command::new("ssh-keygen")
                .args(args)
                .env("SSH_ASKPASS_REQUIRE", "never")
                .env_remove("SSH_ASKPASS")
                .env_remove("DISPLAY")
                .env_remove("WAYLAND_DISPLAY")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("ssh-keygen runs");
            let _ = child.stdin.take().unwrap().write_all(input);
            child.wait().unwrap().success()
        };
        let strs = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();

        let args = keygen_args(&path, "test", pass);
        assert!(run(&args, &passphrase_input(pass, 2)));
        assert!(run(&strs(&["-y", "-P", pass, "-f", &path]), b""));
        assert!(!run(&strs(&["-y", "-P", "", "-f", &path]), b""));

        let before = std::fs::read(&path).unwrap();
        assert!(!run(&keygen_args(&path, "test", "other"), &passphrase_input("other", 2)));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
