//! GitFailure.swift and CatchUp.swift: what went wrong when git failed, read
//! from its output (git runs with English messages), and how a branch
//! catches up with its remote branch.

use crate::i18n::{tr, trf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitFailure {
    /// Push refused: the remote branch has commits this one doesn't.
    PushRejected,
    /// Push refused by the server's branch protection.
    ProtectedBranch,
    /// Push refused by another rule or hook on the server; what it said.
    ServerRejected { reason: String },
    /// `--force-with-lease` refused: someone pushed since the last fetch.
    StaleLease,
    /// Deleting a remote branch that is already gone there.
    RemoteRefMissing,
    NoUpstream,
    /// Pull from an upstream that was deleted on the server.
    UpstreamGone,
    LocalChangesOverwritten { files: Vec<String> },
    UntrackedOverwritten { files: Vec<String> },
    /// The command refuses to run with uncommitted changes at all.
    DirtyWorkingCopy,
    Conflicts,
    IdentityUnknown,
    HostKeyUnknown,
    /// The server shows another SSH key than the one trusted before.
    HostKeyChanged,
    NoWriteAccess,
    SignIn,
    Offline,
    AlreadyExists,
    NotARepository,
    Other,
}

/// CredentialConfig.isAuthFailure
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
    .any(|n| s.contains(n))
}

/// Why the server didn't let the task sync in: git's own line about it
/// (ssh prints a screenful), and the hint about 1Password only to those
/// whose SSH key comes from there.
pub fn sign_in_message(stderr: &str, one_password: bool) -> String {
    let lines = || stderr.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = lines().rev().find(|l| is_auth_failure(l)).or_else(|| lines().next_back()).unwrap_or_default();
    let said = trf("The server refused the sign-in: %@", &[&line]);
    if one_password && stderr.to_lowercase().contains("permission denied (publickey") {
        return format!("{said}\n{}", tr("Your SSH key is in 1Password: open and unlock it. The app tries again every minute."));
    }
    said
}

/// AutoFetch.Failure
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchFailure {
    SignIn,
    Network,
    Other,
}

/// AutoFetch.classify
pub fn classify_fetch(stderr: &str) -> FetchFailure {
    let s = stderr.to_lowercase();
    let also_sign_in = ["host key verification failed", "permission denied, please try again", "access denied", "returned error: 401", "returned error: 403"];
    if is_auth_failure(stderr) || also_sign_in.iter().any(|n| s.contains(n)) {
        return FetchFailure::SignIn;
    }
    let network = [
        "could not resolve host",
        "could not resolve hostname",
        "connection timed out",
        "operation timed out",
        "network is unreachable",
        "connection refused",
        "no route to host",
        "failed to connect",
        "connection reset",
        "unable to access",
    ];
    if network.iter().any(|n| s.contains(n)) {
        return FetchFailure::Network;
    }
    FetchFailure::Other
}

impl GitFailure {
    pub fn classify(output: &str) -> GitFailure {
        let s = output.to_lowercase();
        let has = |needles: &[&str]| needles.iter().any(|n| s.contains(n));
        // Order matters: the more specific wording first.
        if has(&["stale info"]) {
            return GitFailure::StaleLease;
        }
        if has(&["protected branch", "gh006", "you are not allowed to force push"]) {
            return GitFailure::ProtectedBranch;
        }
        if has(&["[remote rejected]", "hook declined"]) {
            return GitFailure::ServerRejected { reason: remote_message(output) };
        }
        if has(&["[rejected]", "updates were rejected", "failed to push some refs"]) && has(&["fetch first", "non-fast-forward", "behind its remote"]) {
            return GitFailure::PushRejected;
        }
        if has(&["remote ref does not exist"]) {
            return GitFailure::RemoteRefMissing;
        }
        if has(&["there is no tracking information", "has no upstream branch"]) {
            return GitFailure::NoUpstream;
        }
        if has(&["no such ref was fetched", "couldn't find remote ref"]) {
            return GitFailure::UpstreamGone;
        }
        if has(&["would be overwritten by"]) {
            let files = indented_files("would be overwritten by", output);
            return if has(&["untracked working tree files"]) {
                GitFailure::UntrackedOverwritten { files }
            } else {
                GitFailure::LocalChangesOverwritten { files }
            };
        }
        if has(&["you have unstaged changes", "please commit or stash them", "cannot pull with rebase", "your index contains uncommitted changes"]) {
            return GitFailure::DirtyWorkingCopy;
        }
        if has(&["conflict (", "could not apply", "after resolving the conflicts", "fix conflicts and then", "automatic merge failed"]) {
            return GitFailure::Conflicts;
        }
        if has(&["please tell me who you are", "author identity unknown", "empty ident name", "unable to auto-detect email address"]) {
            return GitFailure::IdentityUnknown;
        }
        if has(&["remote host identification has changed"]) {
            return GitFailure::HostKeyChanged;
        }
        if has(&["host key verification failed"]) {
            return GitFailure::HostKeyUnknown;
        }
        if has(&["permission to"]) && has(&["denied to"]) {
            return GitFailure::NoWriteAccess;
        }
        if has(&["you are not allowed to push", "returned error: 403", "write access to repository not granted"]) {
            return GitFailure::NoWriteAccess;
        }
        if is_auth_failure(output) || has(&["permission denied, please try again", "access denied", "returned error: 401"]) {
            return GitFailure::SignIn;
        }
        if classify_fetch(output) == FetchFailure::Network {
            return GitFailure::Offline;
        }
        if has(&["already exists"]) {
            return GitFailure::AlreadyExists;
        }
        if has(&["not a git repository", "dubious ownership"]) {
            return GitFailure::NotARepository;
        }
        GitFailure::Other
    }
}

/// What the server printed during a push ("remote:" lines), first few lines.
pub fn remote_message(output: &str) -> String {
    let lines: Vec<String> = output
        .split('\n')
        .filter_map(|line| {
            let t = line.trim();
            if !t.to_lowercase().starts_with("remote:") {
                return None;
            }
            let mut t = t["remote:".len()..].trim().to_string();
            if t.to_lowercase().starts_with("error:") {
                t = t["error:".len()..].trim().to_string();
            }
            (!t.is_empty()).then_some(t)
        })
        .take(4)
        .collect();
    lines.join("\n")
}

/// The tab-indented file list git prints under "…would be overwritten by checkout:".
pub fn indented_files(marker: &str, output: &str) -> Vec<String> {
    let mut files = Vec::new();
    let mut in_list = false;
    for line in output.split('\n') {
        if line.to_lowercase().contains(marker) {
            in_list = true;
            continue;
        }
        if !in_list {
            continue;
        }
        if line.starts_with('\t') || line.starts_with("    ") {
            let name = line.trim();
            if !name.is_empty() {
                files.push(name.to_string());
            }
        } else if !files.is_empty() || !line.trim().is_empty() {
            in_list = false;
        }
    }
    files
}

/// CatchUp.swift: how a branch gets up to a remote branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatchUp {
    UpToDate,
    AheadOnly,
    FastForward,
    Diverged { ahead: usize, behind: usize },
}

impl CatchUp {
    pub fn new(ahead: usize, behind: usize) -> CatchUp {
        match (ahead, behind) {
            (0, 0) => CatchUp::UpToDate,
            (_, 0) => CatchUp::AheadOnly,
            (0, _) => CatchUp::FastForward,
            _ => CatchUp::Diverged { ahead, behind },
        }
    }

    /// "<ahead>\t<behind>" from `git rev-list --left-right --count A...B`.
    pub fn from_rev_list(output: &str) -> Option<CatchUp> {
        let parts: Vec<usize> = output.split_whitespace().filter_map(|p| p.parse().ok()).collect();
        (parts.len() == 2).then(|| CatchUp::new(parts[0], parts[1]))
    }

    /// git config keys that mean the user chose how `git pull` combines branches.
    pub const PULL_PREFERENCE_KEYS: [&'static str; 2] = ["pull.rebase", "pull.ff"];
}

#[cfg(test)]
mod tests {
    use super::*;
    use GitFailure as F;

    #[test]
    fn the_sign_in_message_names_the_cause() {
        let ssh = "Warning: Permanently added 'github.com'\ngit@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.";
        assert_eq!(sign_in_message(ssh, false), "The server refused the sign-in: git@github.com: Permission denied (publickey).");
        assert!(sign_in_message(ssh, true).ends_with("The app tries again every minute."));
        // Over https 1Password has nothing to do with it.
        let https = "remote: Invalid username or password.\nfatal: Authentication failed for 'https://github.com/a/b.git/'";
        assert_eq!(sign_in_message(https, true), "The server refused the sign-in: fatal: Authentication failed for 'https://github.com/a/b.git/'");
    }

    #[test]
    fn push() {
        assert_eq!(
            F::classify("To github.com:o/r.git\n ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs to 'github.com:o/r.git'\nhint: Updates were rejected because the remote contains work that you do not"),
            F::PushRejected
        );
        assert_eq!(F::classify(" ! [rejected] main -> main (non-fast-forward)\nerror: failed to push some refs"), F::PushRejected);
        assert_eq!(F::classify(" ! [rejected] main -> main (stale info)\nerror: failed to push some refs"), F::StaleLease);
        assert_eq!(F::classify("remote: error: GH006: Protected branch update failed for refs/heads/main."), F::ProtectedBranch);
        assert_eq!(F::classify("error: unable to delete 'x': remote ref does not exist"), F::RemoteRefMissing);
        assert_eq!(
            F::classify("remote: Permission to o/r.git denied to anna.\nfatal: unable to access 'https://github.com/o/r.git/': The requested URL returned error: 403"),
            F::NoWriteAccess
        );
    }

    #[test]
    fn server_rejected() {
        let rejected = " ! [remote rejected] development -> development (pre-receive hook declined)\nerror: failed to push some refs to 'gitlab.com:o/r.git'";
        assert_eq!(F::classify(&format!("remote: GitLab: You are not allowed to push code to protected branches on this project.\n{rejected}")), F::ProtectedBranch);
        assert_eq!(
            F::classify(&format!("remote: GitLab: Commit must be signed with a GPG key        \nTo gitlab.com:o/r.git\n{rejected}")),
            F::ServerRejected { reason: "GitLab: Commit must be signed with a GPG key".into() }
        );
        assert_eq!(F::classify(rejected), F::ServerRejected { reason: String::new() });
        assert_eq!(
            F::classify("remote: error: GH013: Repository rule violations found for refs/heads/main.\nremote: Review all repository rules at https://github.com/o/r/rules\nremote:\nremote: - Commits must have verified signatures.\nTo github.com:o/r.git\n ! [remote rejected] main -> main (push declined due to repository rule violations)\nerror: failed to push some refs to 'github.com:o/r.git'"),
            F::ServerRejected {
                reason: "GH013: Repository rule violations found for refs/heads/main.\nReview all repository rules at https://github.com/o/r/rules\n- Commits must have verified signatures.".into()
            }
        );
    }

    #[test]
    fn pull() {
        assert_eq!(F::classify("There is no tracking information for the current branch.\nPlease specify which branch you want to merge with."), F::NoUpstream);
        assert_eq!(F::classify("Your configuration specifies to merge with the ref 'refs/heads/x'\nfrom the remote, but no such ref was fetched."), F::UpstreamGone);
    }

    #[test]
    fn working_copy() {
        let checkout = "error: Your local changes to the following files would be overwritten by checkout:\n\tSources/a.swift\n\tREADME.md\nPlease commit your changes or stash them before you switch branches.\nAborting";
        assert_eq!(F::classify(checkout), F::LocalChangesOverwritten { files: vec!["Sources/a.swift".into(), "README.md".into()] });
        assert_eq!(
            F::classify("error: The following untracked working tree files would be overwritten by checkout:\n\tnew.txt\nAborting"),
            F::UntrackedOverwritten { files: vec!["new.txt".into()] }
        );
        assert_eq!(F::classify("error: cannot rebase: You have unstaged changes.\nerror: Please commit or stash them."), F::DirtyWorkingCopy);
        assert_eq!(F::classify("CONFLICT (content): Merge conflict in a.txt\nAutomatic merge failed; fix conflicts and then commit the result."), F::Conflicts);
        assert_eq!(F::classify("error: could not apply 1234567... change\nhint: Resolve all conflicts manually"), F::Conflicts);
    }

    #[test]
    fn setup() {
        assert_eq!(F::classify("Author identity unknown\n\n*** Please tell me who you are."), F::IdentityUnknown);
        assert_eq!(F::classify("Host key verification failed.\nfatal: Could not read from remote repository."), F::HostKeyUnknown);
        assert_eq!(F::classify("@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\nHost key verification failed."), F::HostKeyChanged);
        assert_eq!(F::classify("fatal: Authentication failed for 'https://github.com/o/r.git/'"), F::SignIn);
        assert_eq!(F::classify("fatal: unable to access 'https://github.com/o/r.git/': Could not resolve host: github.com"), F::Offline);
        assert_eq!(F::classify("fatal: a branch named 'x' already exists"), F::AlreadyExists);
        assert_eq!(F::classify("fatal: detected dubious ownership in repository at '/x'"), F::NotARepository);
        assert_eq!(F::classify("something unexpected"), F::Other);
    }

    #[test]
    fn catch_up_decides() {
        assert_eq!(CatchUp::new(0, 0), CatchUp::UpToDate);
        assert_eq!(CatchUp::new(2, 0), CatchUp::AheadOnly);
        assert_eq!(CatchUp::new(0, 3), CatchUp::FastForward);
        assert_eq!(CatchUp::new(1, 4), CatchUp::Diverged { ahead: 1, behind: 4 });
    }

    #[test]
    fn catch_up_parses_rev_list_counts() {
        assert_eq!(CatchUp::from_rev_list("0\t5\n"), Some(CatchUp::FastForward));
        assert_eq!(CatchUp::from_rev_list("2 3"), Some(CatchUp::Diverged { ahead: 2, behind: 3 }));
        assert_eq!(CatchUp::from_rev_list(""), None);
        assert_eq!(CatchUp::from_rev_list("fatal: no upstream"), None);
    }
}
