//! A background command says "never ask" (SSH_ASKPASS_REQUIRE=never), but
//! git-cowork's own askpass reads the keyring and asks nobody, so it must
//! stay; the person's previous askpass must not be passed on then. Its own
//! test binary: the network hook is set once per process.
//! Unix only: the stand-in ssh is a shell script.
#![cfg(unix)]

use std::path::Path;

use git_cowork_core::host::ssh_key::{ASKPASS_ENV, PREVIOUS_ASKPASS_ENV};
use git_cowork_core::run::{self, NetworkSetup};

/// What ssh would see: GIT_SSH_COMMAND is a script that writes its
/// environment to `seen` and fails.
fn fetch(dir: &Path, seen: &Path, extra: &[(&str, &str)]) -> String {
    let _ = std::fs::remove_file(seen);
    run::execute_env(dir, &["fetch", "ssh://example.invalid/x.git"], None, extra);
    std::fs::read_to_string(seen).unwrap_or_default()
}

#[test]
fn own_askpass_survives_never() {
    let base = std::env::temp_dir().join(format!("gc-askpass-env-{}", std::process::id()));
    let own = base.join("own");
    let plain = base.join("plain");
    for d in [&own, &plain] {
        std::fs::create_dir_all(d).unwrap();
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(d).status().unwrap().success());
    }
    let seen = base.join("seen");
    let script = base.join("ssh.sh");
    std::fs::write(&script, format!("#!/bin/sh\nenv | grep -E '^(SSH_ASKPASS_REQUIRE|{PREVIOUS_ASKPASS_ENV})=' | sort > '{}'\nexit 1\n", seen.display())).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ssh = script.display().to_string();
    let hook_ssh = ssh.clone();
    run::set_network_hook(Box::new(move |dir: &Path, _: &[&str]| {
        if !dir.ends_with("own") {
            return NetworkSetup::default();
        }
        NetworkSetup {
            args: Vec::new(),
            env: vec![
                ("GIT_SSH_COMMAND".into(), hook_ssh.clone()),
                ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
                (ASKPASS_ENV.into(), "1".into()),
                (PREVIOUS_ASKPASS_ENV.into(), "/usr/bin/other-askpass".into()),
            ],
        }
    }));

    // A command the user started: the previous askpass stays for other prompts.
    let user = fetch(&own, &seen, &[]);
    assert_eq!(user, format!("{PREVIOUS_ASKPASS_ENV}=/usr/bin/other-askpass\nSSH_ASKPASS_REQUIRE=force\n"));
    // Background: still git-cowork's askpass, nothing passed on.
    let background = fetch(&own, &seen, &[("SSH_ASKPASS_REQUIRE", "never")]);
    assert_eq!(background, "SSH_ASKPASS_REQUIRE=force\n");
    // No key of git-cowork's: "never" holds.
    let other = fetch(&plain, &seen, &[("SSH_ASKPASS_REQUIRE", "never"), ("GIT_SSH_COMMAND", &ssh)]);
    assert_eq!(other, "SSH_ASKPASS_REQUIRE=never\n");
    let _ = std::fs::remove_dir_all(&base);
}
