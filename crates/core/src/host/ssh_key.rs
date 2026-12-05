//! SSHKey.swift, the parts that aren't tied to macOS: where the optional SSH
//! key of an account lives and how `ssh-keygen` makes it.
//!
//! Not ported yet: `appConfig`, `hostEntry`, `sshCommand` and `newPassphrase`.
//! On the Mac the key's passphrase lives in the login Keychain and Apple's
//! ssh reads it through `UseKeychain`; these wait for the Linux SSH-key
//! design (secret service or ssh-agent).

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
/// ssh-keygen asks before overwriting a file and reads the answer from stdin
/// too, so an existing file is never replaced.
///
/// ssh-keygen (OpenSSH on Arch, tested) reads a piped stdin even with
/// `DISPLAY` and `SSH_ASKPASS` set; the tests still run it with
/// `SSH_ASKPASS_REQUIRE=never` to be safe.
pub fn keygen_args(path: &str, comment: &str) -> Vec<String> {
    ["-q", "-t", "ed25519", "-C", comment, "-f", path].map(str::to_string).to_vec()
}

/// stdin for ssh-keygen (asks twice) or ssh-add (asks once).
pub fn passphrase_input(passphrase: &str, times: usize) -> Vec<u8> {
    format!("{passphrase}\n").repeat(times).into_bytes()
}

/// Name shown in the host's list of SSH keys.
pub fn title(machine: &str) -> String {
    format!("git-cowork on {machine}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::io::Write;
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

        let args = keygen_args(&path, "test");
        assert!(run(&args, &passphrase_input(pass, 2)));
        assert!(run(&strs(&["-y", "-P", pass, "-f", &path]), b""));
        assert!(!run(&strs(&["-y", "-P", "", "-f", &path]), b""));

        let before = std::fs::read(&path).unwrap();
        assert!(!run(&args, &passphrase_input("other", 2)));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
