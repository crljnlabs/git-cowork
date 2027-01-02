//! Who commits in a workspace's repositories and with which accounts (this
//! app's own): a workspace may have a name, an email and one account per
//! server. They are an exception in the user's git config (`exceptions`),
//! so git in the terminal uses them too, and nothing is written into the
//! repositories. What someone set in a repository by hand beats them, and
//! isn't taken away without asking.

use std::path::Path;

use crate::exceptions::{self, Place, Who};
use crate::git_config::{Config, EMAIL, NAME};
use crate::host::repo_accounts::config_key;
use crate::run::{self, GitError};
use crate::workspace::Workspace;

/// The settings for a name, an email and accounts ("user@host").
pub fn wanted(name: &str, email: &str, accounts: &[String]) -> Vec<(String, String)> {
    let mut out = vec![];
    for (key, value) in [(NAME, name), (EMAIL, email)] {
        if !value.is_empty() {
            out.push((key.to_string(), value.to_string()));
        }
    }
    for id in accounts {
        // A user name may have an @ itself.
        if let Some((user, host)) = id.rsplit_once('@') {
            out.push((config_key(host), user.to_string()));
        }
    }
    out
}

/// The accounts in there, as "user@host".
pub fn accounts(values: &Config) -> Vec<String> {
    values
        .entries
        .iter()
        .filter_map(|e| {
            let host = e.key.strip_prefix("cowork.")?.strip_suffix(".account")?;
            Some(format!("{}@{host}", e.value.as_deref()?))
        })
        .collect()
}

/// From `before` to `wanted`, for `exceptions::save`: what is no longer
/// wanted goes, anything else set for the workspace stays.
pub fn changes(before: &Config, wanted: Vec<(String, String)>) -> Vec<(String, String)> {
    let ours = |key: &str| key == NAME || key == EMAIL || (key.starts_with("cowork.") && key.ends_with(".account"));
    let gone = before.entries.iter().filter(|e| ours(&e.key) && !wanted.iter().any(|(k, _)| *k == e.key)).map(|e| (e.key.clone(), String::new()));
    let gone: Vec<_> = gone.collect();
    wanted.into_iter().chain(gone).collect()
}

/// The value in the repository's own config (not the global one).
fn local(repo: &str, key: &str) -> Option<String> {
    let out = run::execute(Path::new(repo), &["config", "--local", "--get", key], None);
    out.ok().then(|| out.text().trim_end_matches('\n').to_string())
}

/// Other values the repository has of its own, which beat `wanted`.
pub fn conflicts(repo: &str, wanted: &[(String, String)]) -> Vec<(String, String)> {
    wanted.iter().filter_map(|(key, value)| local(repo, key).filter(|have| have != value).map(|have| (key.clone(), have))).collect()
}

/// Takes the repository's own values out, so the workspace's count there.
pub fn clear(repo: &str, wanted: &[(String, String)]) -> Result<(), GitError> {
    for (key, _) in wanted {
        if local(repo, key).is_some() {
            crate::log::run(Path::new(repo), &["config", "--local", "--unset-all", key], None)?;
        }
    }
    Ok(())
}

/// For repositories just added to the workspace with this id: those that
/// keep a name, email or account of their own.
pub fn keep_their_own(place: &Place, id: &str, repos: &[String]) -> Vec<String> {
    let values = exceptions::of_workspace(place, id);
    let set = wanted(values.text(NAME), values.text(EMAIL), &accounts(&values));
    if set.is_empty() { vec![] } else { repos.iter().filter(|r| !conflicts(r, &set).is_empty()).cloned().collect() }
}

/// Workspaces saved before this had the identity themselves and wrote it
/// into each repository. It becomes their exception, and what they gave the
/// repositories goes. Returns whether any had one: then save them.
pub fn move_into_exceptions(place: &Place, all: &mut [Workspace]) -> Result<bool, String> {
    let mut moved = false;
    for i in 0..all.len() {
        let w = all[i].clone();
        let set = wanted(&w.user_name, &w.user_email, &w.accounts);
        if set.is_empty() {
            continue;
        }
        let who = Who::Workspace(w.id.clone());
        if exceptions::of_workspace(place, &w.id).entries.is_empty() {
            exceptions::save(place, &who, &set, all)?;
        }
        for r in &w.repos {
            let given: Vec<_> = set.iter().filter(|(k, v)| local(r, k).as_ref() == Some(v)).cloned().collect();
            clear(r, &given).map_err(|e| e.message)?;
        }
        (all[i].user_name, all[i].user_email, all[i].accounts) = Default::default();
        moved = true;
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_config::{COMMIT_SIGN, Scope, parse};
    use crate::host::credentials::tests::TempDir;

    fn repo(t: &TempDir, name: &str) -> String {
        let dir = t.path.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        run::execute(&dir, &["init", "-q"], None);
        dir.to_string_lossy().into_owned()
    }

    fn set(repo: &str, key: &str, value: &str) {
        run::execute(Path::new(repo), &["config", key, value], None);
    }

    fn work(repos: Vec<String>) -> Workspace {
        Workspace { id: "1".into(), name: "Work".into(), repos, user_name: "Sam".into(), user_email: "sam@work.example".into(), accounts: vec!["sam@corp@git.example.com".into()], ..Default::default() }
    }

    #[test]
    fn accounts_read_back_as_written() {
        let set = wanted("Sam", "", &["sam@corp@git.example.com".into()]);
        assert_eq!(set, [(NAME.to_string(), "Sam".to_string()), ("cowork.git.example.com.account".to_string(), "sam@corp".to_string())]);
        assert_eq!(accounts(&parse("cowork.git.example.com.account\nsam@corp\0cowork.workspace\n1\0")), ["sam@corp@git.example.com"]);
    }

    #[test]
    fn a_change_leaves_what_else_is_set_for_the_workspace() {
        let before = parse("user.name\nSam\0commit.gpgsign\ntrue\0cowork.git.example.com.account\nsam\0");
        let to = changes(&before, wanted("", "sam@work.example", &[]));
        assert_eq!(to, [(EMAIL.to_string(), "sam@work.example".to_string()), (NAME.to_string(), String::new()), ("cowork.git.example.com.account".to_string(), String::new())]);
        assert!(!to.iter().any(|(k, _)| k == COMMIT_SIGN));
    }

    #[test]
    fn a_value_set_by_hand_is_named_and_cleared_only_when_asked() {
        let t = TempDir::new("identity");
        let (a, b) = (repo(&t, "a"), repo(&t, "b"));
        set(&a, EMAIL, "me@home.example");
        let main = t.path.join("gitconfig");
        let place = Place { main: Scope::File(&main), dir: t.path.join("git") };
        let w = [Workspace { user_name: String::new(), user_email: String::new(), accounts: vec![], ..work(vec![a.clone(), b.clone()]) }];
        let all = wanted("Sam", "sam@work.example", &[]);
        exceptions::save(&place, &Who::Workspace("1".into()), &all, &w).unwrap();
        assert_eq!(keep_their_own(&place, "1", &w[0].repos), [a.clone()]);
        assert_eq!(keep_their_own(&place, "2", &w[0].repos), [String::new(); 0]);
        assert_eq!(conflicts(&a, &all), [(EMAIL.to_string(), "me@home.example".to_string())]);
        clear(&a, &all).unwrap();
        assert!(keep_their_own(&place, "1", &w[0].repos).is_empty());
        assert_eq!(local(&a, EMAIL), None);
    }

    /// Nothing a workspace wrote into a repository stays behind there.
    #[test]
    fn an_older_workspaces_identity_moves_out_of_its_repositories() {
        let t = TempDir::new("identity");
        let (a, b) = (repo(&t, "a"), repo(&t, "b"));
        for (k, v) in wanted("Sam", "sam@work.example", &["sam@corp@git.example.com".into()]) {
            set(&a, &k, &v);
            set(&b, &k, &v);
        }
        set(&b, EMAIL, "by@hand.example");
        let main = t.path.join("gitconfig");
        let place = Place { main: Scope::File(&main), dir: t.path.join("git") };
        let mut all = [work(vec![a.clone(), b.clone()]), Workspace { id: "2".into(), ..Default::default() }];
        assert!(move_into_exceptions(&place, &mut all).unwrap());
        assert_eq!((all[0].user_name.as_str(), all[0].user_email.as_str(), all[0].accounts.len()), ("", "", 0));
        assert_eq!([NAME, EMAIL, "cowork.git.example.com.account"].map(|k| local(&a, k)), [None, None, None]);
        assert_eq!(local(&b, EMAIL).as_deref(), Some("by@hand.example"));
        let values = exceptions::of_workspace(&place, "1");
        assert_eq!((values.text(NAME), values.text(EMAIL), accounts(&values)), ("Sam", "sam@work.example", vec!["sam@corp@git.example.com".to_string()]));
        assert!(!move_into_exceptions(&place, &mut all).unwrap());
    }
}
