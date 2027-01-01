//! Interactive rebase (this app's own): the commits from one up to HEAD,
//! what to do with each, and `git rebase -i` with that list instead of an
//! editor.
//!
//! New messages travel inside git's own rebase folder (`rebase-merge`), one
//! file per commit. The editor given to git picks the message by the commit
//! git is at, so after a conflict, Continue and Skip still use the right
//! one, and they are gone with the rebase.

use std::path::Path;

use crate::i18n::tr;
use crate::run;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Pick,
    Reword,
    Squash,
    Fixup,
    Drop,
}

impl Action {
    pub const ALL: [Action; 5] = [Action::Pick, Action::Reword, Action::Squash, Action::Fixup, Action::Drop];

    fn word(self) -> &'static str {
        match self {
            Action::Pick => "pick",
            Action::Reword => "reword",
            Action::Squash => "squash",
            Action::Fixup => "fixup",
            Action::Drop => "drop",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub sha: String,
    /// The whole message; the new one for a reword.
    pub message: String,
    pub action: Action,
}

impl Step {
    pub fn subject(&self) -> &str {
        self.message.lines().next().unwrap_or("")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Oldest first, as git applies them.
    pub steps: Vec<Step>,
    /// The commit before the first; None: from the very first commit.
    pub onto: Option<String>,
    /// HEAD when the list was read.
    pub head: String,
    /// Some of them are on a remote branch already.
    pub pushed: bool,
}

/// The commits from `from` up to HEAD, or why they can't be rebased.
pub fn load(dir: &Path, from: &str) -> Result<Plan, String> {
    let git = |args: &[&str]| {
        let out = run::execute(dir, args, None);
        if out.ok() { Ok(out.text()) } else { Err(out.stderr.trim().to_string()) }
    };
    if crate::status::RepoOperation::detect(dir).is_some() {
        return Err(tr("Finish or abort the operation in progress first.").into());
    }
    if git(&["merge-base", "--is-ancestor", from, "HEAD"]).is_err() {
        return Err(tr("This commit isn't part of the current branch.").into());
    }
    let head = git(&["rev-parse", "HEAD"])?.trim().to_string();
    let parents = git(&["rev-list", "--parents", "-n", "1", from])?;
    let onto = parents.split_whitespace().nth(1).map(str::to_string);
    let range: Vec<String> = match &onto {
        Some(o) => vec![format!("{o}..{head}")],
        None => vec![head.clone()],
    };
    let list = |extra: &[&str]| git(&[&["log", "--topo-order", "--reverse"], extra, &[range[0].as_str(), "--"]].concat());
    if parents.split_whitespace().count() > 2 || !list(&["--merges", "--format=%H"])?.trim().is_empty() {
        return Err(tr("There is a merge commit in between. Rebasing would flatten it, so start after it.").into());
    }
    let steps = list(&["-z", "--format=%H%n%B"])?
        .split('\0')
        .filter_map(|c| c.split_once('\n'))
        .map(|(sha, message)| Step { sha: sha.to_string(), message: message.trim_end().to_string(), action: Action::Pick })
        .collect();
    let pushed = !git(&["branch", "-r", "--contains", from])?.trim().is_empty();
    Ok(Plan { steps, onto, head, pushed })
}

/// Why git couldn't run this list, or would lose something.
pub fn problem(steps: &[Step]) -> Option<&'static str> {
    let first = steps.iter().find(|s| s.action != Action::Drop);
    match first.map(|s| s.action) {
        None => return Some(tr("At least one commit has to stay.")),
        Some(Action::Squash | Action::Fixup) => return Some(tr("The oldest commit has none below it to be merged into.")),
        _ => {}
    }
    for s in steps.iter().filter(|s| s.action == Action::Reword) {
        if s.message.trim().is_empty() {
            return Some(tr("A commit needs a message."));
        }
        // git takes them for comments and leaves them out.
        if s.message.lines().any(|l| l.starts_with('#')) {
            return Some(tr("Git drops message lines that start with #."));
        }
    }
    None
}

fn todo(steps: &[Step]) -> String {
    steps.iter().map(|s| format!("{} {}\n", s.action.word(), s.sha)).collect()
}

/// git's editor while a rebase of ours runs: the new message when git is at
/// a commit to reword, else what git suggests. Only text is read from the
/// repository, never a command.
const EDITOR: &str = r#"cowork_edit() { d=$(git rev-parse --git-path rebase-merge) && tail -n 1 "$d/done" | { read -r word sha rest; case "$word" in reword|r) if test -f "$d/cowork/$sha"; then cat "$d/cowork/$sha" > "$1"; fi;; esac; }; }; cowork_edit"#;

/// What `git rebase --continue` and `--skip` need to go on with new messages.
pub fn editor_env() -> [(&'static str, &'static str); 1] {
    [("GIT_EDITOR", EDITOR)]
}

/// Runs the rebase. It may stop at a conflict, like any other.
pub fn start(dir: &Path, plan: &Plan) -> Result<(), String> {
    if let Some(p) = problem(&plan.steps) {
        return Err(p.into());
    }
    // A commit made meanwhile (in a terminal) isn't in the list: it would be lost.
    if run::text(dir, &["rev-parse", "HEAD"]).trim() != plan.head {
        return Err(tr("The branch has changed meanwhile. Open the list again.").into());
    }
    let tmp = std::env::temp_dir().join(format!("git-cowork-rebase-{}", crate::workspace::new_id()));
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(tmp.join("cowork"))?;
        std::fs::write(tmp.join("todo"), todo(&plan.steps))?;
        for s in plan.steps.iter().filter(|s| s.action == Action::Reword) {
            std::fs::write(tmp.join("cowork").join(&s.sha), format!("{}\n", s.message.trim()))?;
        }
        Ok(())
    };
    let result = write().map_err(|e| e.to_string()).and_then(|_| {
        // git's own sh runs it, on Windows too: forward slashes.
        let from = crate::host::credentials::shell_quote(&tmp.to_string_lossy().replace('\\', "/"));
        let sequence = format!(r#"cowork_todo() {{ cat {from}/todo > "$1" && cp -R {from}/cowork "$(dirname "$1")/cowork"; }}; cowork_todo"#);
        let base = plan.onto.as_deref().unwrap_or("--root");
        let env = [("GIT_SEQUENCE_EDITOR", sequence.as_str()), editor_env()[0]];
        crate::log::run_env(dir, &["rebase", "-i", "--autostash", "--no-rebase-merges", base], None, &env).map(|_| ()).map_err(|e| e.message)
    });
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::credentials::tests::TempDir;

    struct Repo(TempDir);

    impl Repo {
        /// Commits "one" to "four", each its own file.
        fn new() -> Self {
            let r = Repo(TempDir::new("rebase"));
            r.git(&["init", "-q", "-b", "main"]);
            r.git(&["config", "user.name", "T"]);
            r.git(&["config", "user.email", "t@example.com"]);
            r.git(&["config", "commit.gpgsign", "false"]);
            for n in ["one", "two", "three", "four"] {
                r.commit(n, n, n);
            }
            r
        }
        fn dir(&self) -> &Path {
            &self.0.path
        }
        fn git(&self, args: &[&str]) -> String {
            let o = run::execute(self.dir(), args, None);
            assert!(o.ok(), "git {args:?}: {}", o.stderr);
            o.text()
        }
        fn commit(&self, file: &str, content: &str, message: &str) {
            std::fs::write(self.dir().join(file), content).unwrap();
            self.git(&["add", "."]);
            self.git(&["commit", "-q", "-m", message]);
        }
        fn plan(&self, from: &str) -> Plan {
            load(self.dir(), self.git(&["rev-parse", from]).trim()).unwrap()
        }
        fn log(&self) -> Vec<String> {
            self.git(&["log", "--reverse", "--format=%s"]).lines().map(str::to_string).collect()
        }
    }

    fn set(plan: &mut Plan, i: usize, action: Action, message: &str) {
        plan.steps[i].action = action;
        if !message.is_empty() {
            plan.steps[i].message = message.into();
        }
    }

    #[test]
    fn reorders_drops_and_rewords() {
        let r = Repo::new();
        let mut p = r.plan("HEAD~2");
        assert_eq!(p.steps.iter().map(|s| s.subject()).collect::<Vec<_>>(), ["two", "three", "four"]);
        assert!(!p.pushed);
        set(&mut p, 0, Action::Drop, "");
        set(&mut p, 1, Action::Reword, "three's \"new\" $name\n\nwith a body");
        p.steps.swap(1, 2);
        std::fs::write(r.dir().join("one"), "not committed").unwrap();
        start(r.dir(), &p).unwrap();
        assert_eq!(r.log(), ["one", "four", "three's \"new\" $name"]);
        assert!(r.git(&["log", "-1", "--format=%B"]).contains("\n\nwith a body"));
        assert!(!r.dir().join("two").exists());
        // Uncommitted work comes back.
        assert_eq!(std::fs::read_to_string(r.dir().join("one")).unwrap(), "not committed");
    }

    #[test]
    fn squashes_from_the_first_commit() {
        let r = Repo::new();
        let mut p = r.plan("HEAD~3");
        assert_eq!(p.onto, None);
        set(&mut p, 0, Action::Reword, "start");
        set(&mut p, 1, Action::Squash, "");
        set(&mut p, 2, Action::Fixup, "");
        start(r.dir(), &p).unwrap();
        assert_eq!(r.log(), ["start", "four"]);
        let message = r.git(&["log", "-1", "--format=%B", "HEAD~1"]);
        assert!(message.contains("two") && !message.contains("three") && !message.contains('#'), "{message}");
    }

    /// Two commits change the same line; taking out the first makes the
    /// second conflict.
    fn conflicting() -> (Repo, Plan) {
        let r = Repo::new();
        r.commit("f", "a", "add f");
        r.commit("f", "b", "change f");
        r.commit("g", "g", "add g");
        let mut p = r.plan("HEAD~2");
        set(&mut p, 0, Action::Drop, "");
        set(&mut p, 1, Action::Reword, "changed f anew");
        set(&mut p, 2, Action::Reword, "g anew");
        assert!(start(r.dir(), &p).is_err());
        assert!(crate::status::RepoOperation::detect(r.dir()).is_some());
        (r, p)
    }

    #[test]
    fn new_messages_survive_a_conflict() {
        let (r, _) = conflicting();
        assert!(load(r.dir(), "HEAD").is_err(), "one at a time");
        std::fs::write(r.dir().join("f"), "b").unwrap();
        r.git(&["add", "f"]);
        crate::log::run_env(r.dir(), &["rebase", "--continue"], None, &editor_env()).unwrap();
        assert_eq!(r.log()[4..], ["changed f anew", "g anew"]);
    }

    #[test]
    fn a_skipped_commits_message_goes_nowhere_else() {
        let (r, _) = conflicting();
        crate::log::run_env(r.dir(), &["rebase", "--skip"], None, &editor_env()).unwrap();
        assert_eq!(r.log()[4..], ["g anew"]);
    }

    #[test]
    fn works_in_a_linked_worktree() {
        let r = Repo::new();
        let wt = TempDir::new("rebase-wt");
        let dir = wt.path.join("w");
        r.git(&["worktree", "add", "-q", "-b", "side", &dir.to_string_lossy()]);
        let head = r.git(&["rev-parse", "HEAD"]);
        let mut p = load(&dir, head.trim()).unwrap();
        set(&mut p, 0, Action::Reword, "from the side");
        start(&dir, &p).unwrap();
        assert_eq!(run::text(&dir, &["log", "-1", "--format=%s"]).trim(), "from the side");
        assert_eq!(r.git(&["rev-parse", "HEAD"]), head);
    }

    #[test]
    fn refuses_what_it_cannot_do() {
        let r = Repo::new();
        let mut p = r.plan("HEAD~1");
        set(&mut p, 0, Action::Fixup, "");
        assert!(problem(&p.steps).is_some());
        // Below a dropped commit there is nothing either.
        set(&mut p, 0, Action::Drop, "");
        set(&mut p, 1, Action::Squash, "");
        assert!(problem(&p.steps).is_some());
        set(&mut p, 1, Action::Drop, "");
        assert!(problem(&p.steps).is_some());
        set(&mut p, 1, Action::Reword, "fine\n#42 not fine");
        assert!(problem(&p.steps).is_some());
        set(&mut p, 1, Action::Pick, "");
        assert_eq!(problem(&p.steps), None);
        // The branch moved on: nothing happens.
        r.commit("five", "five", "five");
        assert!(start(r.dir(), &p).is_err());
        assert_eq!(r.log().len(), 5);

        r.git(&["checkout", "-q", "-b", "side", "HEAD~1"]);
        r.commit("side", "s", "side");
        let side = r.git(&["rev-parse", "HEAD"]);
        r.git(&["checkout", "-q", "main"]);
        assert!(load(r.dir(), side.trim()).is_err(), "not on this branch");
        r.git(&["merge", "-q", "--no-ff", "side"]);
        assert!(load(r.dir(), side.trim()).is_err(), "a merge in between");
        r.commit("six", "six", "six");
        assert_eq!(r.plan("HEAD").steps.len(), 1);
    }
}
