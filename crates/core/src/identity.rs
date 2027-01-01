//! Who commits in a workspace's repositories and with which accounts (this
//! app's own): a workspace may have a name, an email and one account per
//! server. They are written into each repository's own git config, so git in
//! the terminal uses them too. What someone set there by hand is never
//! replaced without asking.

use std::path::Path;

use crate::git_config::{EMAIL, NAME};
use crate::host::repo_accounts::config_key;
use crate::run::{self, GitError};
use crate::workspace::Workspace;

/// The config a workspace gives its repositories: key and value.
pub fn wanted(w: &Workspace) -> Vec<(String, String)> {
    let mut out = vec![];
    for (key, value) in [(NAME, &w.user_name), (EMAIL, &w.user_email)] {
        if !value.is_empty() {
            out.push((key.to_string(), value.clone()));
        }
    }
    for id in &w.accounts {
        // "user@host"; a user name may have an @ itself.
        if let Some((user, host)) = id.rsplit_once('@') {
            out.push((config_key(host), user.to_string()));
        }
    }
    out
}

/// The value in the repository's own config (not the global one).
fn local(repo: &str, key: &str) -> Option<String> {
    let out = run::execute(Path::new(repo), &["config", "--local", "--get", key], None);
    out.ok().then(|| out.text().trim_end_matches('\n').to_string())
}

/// What stands in the way of `wanted` in this repository: values of its own
/// that `before` (what the workspace gave it so far) doesn't explain.
pub fn conflicts(repo: &str, wanted: &[(String, String)], before: &[(String, String)]) -> Vec<(String, String)> {
    wanted
        .iter()
        .filter_map(|(key, value)| {
            let have = local(repo, key)?;
            let ours = have == *value || before.iter().any(|(k, v)| k == key && *v == have);
            (!ours).then(|| (key.clone(), have))
        })
        .collect()
}

/// Writes `wanted`, and takes back what `before` gave and `wanted` no longer
/// has. Values set by hand stay unless `overwrite`.
pub fn apply(repo: &str, wanted: &[(String, String)], before: &[(String, String)], overwrite: bool) -> Result<(), GitError> {
    let dir = Path::new(repo);
    let keep = if overwrite { vec![] } else { conflicts(repo, wanted, before) };
    for (key, value) in wanted {
        if keep.iter().any(|(k, _)| k == key) || local(repo, key).as_ref() == Some(value) {
            continue;
        }
        crate::log::run(dir, &["config", "--local", "--replace-all", key, value], None)?;
    }
    for (key, value) in before {
        if !wanted.iter().any(|(k, _)| k == key) && local(repo, key).as_ref() == Some(value) {
            crate::log::run(dir, &["config", "--local", "--unset-all", key], None)?;
        }
    }
    Ok(())
}

/// For repositories just added to `w`: gives them its identity. Returns the
/// ones that keep one of their own, or couldn't be written.
pub fn welcome(w: &Workspace, repos: &[String]) -> Vec<String> {
    let wanted = wanted(w);
    if wanted.is_empty() {
        return vec![];
    }
    let clashes = |r: &String| {
        let clash = !conflicts(r, &wanted, &[]).is_empty();
        apply(r, &wanted, &[], false).is_err() || clash
    };
    repos.iter().filter(|r| clashes(r)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::credentials::tests::TempDir;

    fn repo(t: &TempDir, name: &str) -> String {
        let dir = t.path.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        run::execute(&dir, &["init", "-q"], None);
        dir.to_string_lossy().into_owned()
    }

    fn work() -> Workspace {
        Workspace { user_name: "Sam".into(), user_email: "sam@work.example".into(), accounts: vec!["sam@corp@git.example.com".into()], ..Default::default() }
    }

    #[test]
    fn a_new_repository_gets_the_workspaces_identity() {
        let t = TempDir::new("identity");
        let r = repo(&t, "a");
        assert!(welcome(&work(), std::slice::from_ref(&r)).is_empty());
        assert_eq!(local(&r, NAME).as_deref(), Some("Sam"));
        assert_eq!(local(&r, EMAIL).as_deref(), Some("sam@work.example"));
        assert_eq!(local(&r, "cowork.git.example.com.account").as_deref(), Some("sam@corp"));
    }

    #[test]
    fn a_value_set_by_hand_stays_until_overwritten() {
        let t = TempDir::new("identity");
        let r = repo(&t, "a");
        run::execute(Path::new(&r), &["config", EMAIL, "me@home.example"], None);
        assert_eq!(welcome(&work(), std::slice::from_ref(&r)), [r.clone()]);
        assert_eq!(local(&r, EMAIL).as_deref(), Some("me@home.example"));
        // What doesn't clash is set all the same.
        assert_eq!(local(&r, NAME).as_deref(), Some("Sam"));
        assert_eq!(conflicts(&r, &wanted(&work()), &[]), [(EMAIL.to_string(), "me@home.example".to_string())]);
        apply(&r, &wanted(&work()), &[], true).unwrap();
        assert_eq!(local(&r, EMAIL).as_deref(), Some("sam@work.example"));
    }

    #[test]
    fn changing_the_workspace_replaces_only_what_it_gave() {
        let t = TempDir::new("identity");
        let r = repo(&t, "a");
        let old = wanted(&work());
        apply(&r, &old, &[], false).unwrap();
        run::execute(Path::new(&r), &["config", NAME, "By Hand"], None);
        let new = wanted(&Workspace { user_email: "new@work.example".into(), ..Default::default() });
        assert!(conflicts(&r, &new, &old).is_empty());
        apply(&r, &new, &old, false).unwrap();
        assert_eq!(local(&r, EMAIL).as_deref(), Some("new@work.example"));
        assert_eq!(local(&r, NAME).as_deref(), Some("By Hand"));
        assert_eq!(local(&r, "cowork.git.example.com.account"), None);
    }
}
