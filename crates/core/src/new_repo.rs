//! New Repository (this app's own; the Mac app has none): `git init` in a
//! new folder, or in one that already holds a project.

use std::path::{Path, PathBuf};

use crate::i18n::{tr, trf};

/// What "Create" would do with a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Nothing there yet: the folder is made, then `git init`.
    New,
    /// A folder without git: `git init` in it, its files stay as they are.
    Existing,
    /// Already a repository (its own top folder): offer to open it.
    Repository,
    /// Can't be used; the reason, for people.
    Refused(String),
}

/// Why `name` can't be the new folder's name; None when it can.
pub fn name_problem(name: &str) -> Option<&'static str> {
    let n = name.trim();
    if n.is_empty() {
        return Some(tr("Enter a name."));
    }
    if n == "." || n == ".." || n.contains(['/', '\\', '\0']) || (cfg!(windows) && n.contains([':', '*', '?', '"', '<', '>', '|'])) {
        return Some(tr("A folder name can't contain slashes, or be . or .."));
    }
    None
}

/// The top folder of the work tree `dir` is in or would be in (asked from
/// its nearest existing folder); None outside any.
pub fn enclosing_work_tree(dir: &Path) -> Option<PathBuf> {
    let mut at = Some(dir);
    while let Some(d) = at {
        if d.is_dir() {
            let top = crate::run::text(d, &["rev-parse", "--show-toplevel"]);
            let top = top.trim();
            return (!top.is_empty()).then(|| PathBuf::from(top));
        }
        at = d.parent();
    }
    None
}

/// The home folder or a drive's root: never made a repository as a whole.
pub fn too_broad(dir: &Path) -> bool {
    dir.parent().is_none() || crate::dirs::home().is_some_and(|h| same(&h, dir))
}

fn same(a: &Path, b: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    real(a) == real(b)
}

/// What creating a repository at `dir` would do.
pub fn target(dir: &Path) -> Target {
    if dir.exists() && !dir.is_dir() {
        return Target::Refused(trf("%@ is a file, not a folder.", &[&crate::dirs::tilde(&dir.to_string_lossy())]));
    }
    if too_broad(dir) {
        return Target::Refused(tr("Choose a folder of its own, not your home folder or a drive.").into());
    }
    // A home folder that is a repository itself (dotfiles) doesn't count.
    if let Some(top) = enclosing_work_tree(dir).filter(|t| !too_broad(t)) {
        if dir.is_dir() && same(&top, dir) {
            return Target::Repository;
        }
        return Target::Refused(trf("%@ is inside the repository %@. Choose a folder outside it.", &[
            &crate::dirs::tilde(&dir.to_string_lossy()),
            &crate::dirs::tilde(&top.to_string_lossy()),
        ]));
    }
    if dir.is_dir() { Target::Existing } else { Target::New }
}

/// Makes `dir` (and the folders above it) if needed and runs `git init` in
/// it. Its branch is the one set as `init.defaultBranch`, else "main" (the
/// user asked for it; git still says "master"). Checks `target` again
/// first: the folder may have changed since the sheet looked.
pub fn create(dir: &Path) -> Result<(), String> {
    match target(dir) {
        Target::New | Target::Existing => {}
        Target::Repository => return Ok(()),
        Target::Refused(why) => return Err(why),
    }
    std::fs::create_dir_all(dir).map_err(|e| trf("Couldn't make the folder: %@", &[&e]))?;
    let set = !crate::run::text(dir, &["config", "--get", crate::git_config::DEFAULT_BRANCH]).trim().is_empty();
    // Not init -b: git has that only since 2.28.
    let args: &[&str] = if set { &["init"] } else { &["-c", "init.defaultBranch=main", "init"] };
    crate::log::run(dir, args, None).map(|_| ()).map_err(|e| e.message.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::credentials::tests::TempDir;

    #[test]
    fn names() {
        assert_eq!(name_problem("app"), None);
        assert_eq!(name_problem(" my app "), None);
        assert_eq!(name_problem(".dotfiles"), None);
        assert!(name_problem("").is_some());
        assert!(name_problem("  ").is_some());
        assert!(name_problem("a/b").is_some());
        assert!(name_problem("..").is_some());
        assert!(name_problem("a\\b").is_some());
    }

    #[test]
    fn targets_and_create() {
        let t = TempDir::new("newrepo");
        let new = t.path.join("projects").join("app");
        assert_eq!(target(&new), Target::New);
        create(&new).unwrap();
        assert!(new.join(".git").is_dir());
        // "main", unless this computer's git config says something else.
        let set = crate::run::text(&t.path, &["config", "--get", crate::git_config::DEFAULT_BRANCH]);
        let set = if set.trim().is_empty() { "main" } else { set.trim() };
        assert_eq!(crate::run::text(&new, &["symbolic-ref", "--short", "HEAD"]).trim(), set);
        assert_eq!(target(&new), Target::Repository);
        // Creating it again changes nothing.
        create(&new).unwrap();

        // Inside it, or in a folder below it: refused.
        assert!(matches!(target(&new.join("sub")), Target::Refused(_)));
        std::fs::create_dir(new.join("src")).unwrap();
        assert!(matches!(target(&new.join("src")), Target::Refused(_)));
        assert!(create(&new.join("src")).is_err());

        // A folder with files: git init there, the files stay.
        let old = t.path.join("old");
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("notes.txt"), "hi").unwrap();
        assert_eq!(target(&old), Target::Existing);
        create(&old).unwrap();
        assert!(old.join(".git").is_dir());
        assert_eq!(std::fs::read_to_string(old.join("notes.txt")).unwrap(), "hi");

        // A file of that name.
        let file = t.path.join("file");
        std::fs::write(&file, "x").unwrap();
        assert!(matches!(target(&file), Target::Refused(_)));
    }

    #[test]
    fn never_home_or_root() {
        assert!(too_broad(Path::new("/")));
        if let Some(home) = crate::dirs::home() {
            assert!(too_broad(&home));
            assert!(matches!(target(&home), Target::Refused(_)));
        }
    }
}
