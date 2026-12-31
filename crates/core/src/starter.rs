//! New Repository's starter files (this app's own, as GitHub offers them
//! when it makes a repository): a README, a .gitignore for the language and
//! a license, written into the new repository and committed as its first
//! commit, on their own. The templates come with the app, so this works
//! offline and for any server: .gitignore from github/gitignore (CC0), the
//! license texts as GitHub's API serves them (choosealicense.com).

use std::path::Path;

use crate::i18n::trf;

/// .gitignore templates for the usual languages and tools, by name.
pub const GITIGNORES: &[(&str, &str)] = &[
    ("Android", include_str!("../templates/gitignore/Android.gitignore")),
    ("C", include_str!("../templates/gitignore/C.gitignore")),
    ("C++", include_str!("../templates/gitignore/C++.gitignore")),
    ("CMake", include_str!("../templates/gitignore/CMake.gitignore")),
    ("Dart", include_str!("../templates/gitignore/Dart.gitignore")),
    ("Dotnet", include_str!("../templates/gitignore/Dotnet.gitignore")),
    ("Flutter", include_str!("../templates/gitignore/Flutter.gitignore")),
    ("Go", include_str!("../templates/gitignore/Go.gitignore")),
    ("Godot", include_str!("../templates/gitignore/Godot.gitignore")),
    ("Gradle", include_str!("../templates/gitignore/Gradle.gitignore")),
    ("Java", include_str!("../templates/gitignore/Java.gitignore")),
    ("Kotlin", include_str!("../templates/gitignore/Kotlin.gitignore")),
    ("Laravel", include_str!("../templates/gitignore/Laravel.gitignore")),
    ("Maven", include_str!("../templates/gitignore/Maven.gitignore")),
    ("Nextjs", include_str!("../templates/gitignore/Nextjs.gitignore")),
    ("Node", include_str!("../templates/gitignore/Node.gitignore")),
    ("Objective-C", include_str!("../templates/gitignore/Objective-C.gitignore")),
    ("Python", include_str!("../templates/gitignore/Python.gitignore")),
    ("Rails", include_str!("../templates/gitignore/Rails.gitignore")),
    ("Ruby", include_str!("../templates/gitignore/Ruby.gitignore")),
    ("Rust", include_str!("../templates/gitignore/Rust.gitignore")),
    ("Swift", include_str!("../templates/gitignore/Swift.gitignore")),
    ("Terraform", include_str!("../templates/gitignore/Terraform.gitignore")),
    ("TeX", include_str!("../templates/gitignore/TeX.gitignore")),
    ("Unity", include_str!("../templates/gitignore/Unity.gitignore")),
    ("UnrealEngine", include_str!("../templates/gitignore/UnrealEngine.gitignore")),
    ("VisualStudio", include_str!("../templates/gitignore/VisualStudio.gitignore")),
];

pub struct License {
    pub key: &'static str,
    pub name: &'static str,
    text: &'static str,
}

/// The licenses GitHub offers first, the most used on top.
pub const LICENSES: &[License] = &[
    License { key: "mit", name: "MIT License", text: include_str!("../templates/licenses/mit.txt") },
    License { key: "apache-2.0", name: "Apache License 2.0", text: include_str!("../templates/licenses/apache-2.0.txt") },
    License { key: "gpl-3.0", name: "GNU General Public License v3.0", text: include_str!("../templates/licenses/gpl-3.0.txt") },
    License { key: "agpl-3.0", name: "GNU Affero General Public License v3.0", text: include_str!("../templates/licenses/agpl-3.0.txt") },
    License { key: "lgpl-2.1", name: "GNU Lesser General Public License v2.1", text: include_str!("../templates/licenses/lgpl-2.1.txt") },
    License { key: "gpl-2.0", name: "GNU General Public License v2.0", text: include_str!("../templates/licenses/gpl-2.0.txt") },
    License { key: "mpl-2.0", name: "Mozilla Public License 2.0", text: include_str!("../templates/licenses/mpl-2.0.txt") },
    License { key: "bsd-2-clause", name: r#"BSD 2-Clause "Simplified" License"#, text: include_str!("../templates/licenses/bsd-2-clause.txt") },
    License { key: "bsd-3-clause", name: r#"BSD 3-Clause "New" or "Revised" License"#, text: include_str!("../templates/licenses/bsd-3-clause.txt") },
    License { key: "bsl-1.0", name: "Boost Software License 1.0", text: include_str!("../templates/licenses/bsl-1.0.txt") },
    License { key: "epl-2.0", name: "Eclipse Public License 2.0", text: include_str!("../templates/licenses/epl-2.0.txt") },
    License { key: "cc0-1.0", name: "Creative Commons Zero v1.0 Universal", text: include_str!("../templates/licenses/cc0-1.0.txt") },
    License { key: "unlicense", name: "The Unlicense", text: include_str!("../templates/licenses/unlicense.txt") },
];

impl License {
    /// The text with the year and the name filled in, where it has places
    /// for them (MIT, BSD), as GitHub does.
    pub fn text(&self, year: &str, fullname: &str) -> String {
        self.text.replace("[year]", year).replace("[fullname]", fullname)
    }
}

/// What to start the repository with; indexes into GITIGNORES and LICENSES.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Starter {
    pub readme: bool,
    pub gitignore: Option<usize>,
    pub license: Option<usize>,
}

const README: &str = "README.md";
const GITIGNORE: &str = ".gitignore";
const LICENSE: &str = "LICENSE";

impl Starter {
    pub fn is_empty(&self) -> bool {
        !self.readme && self.gitignore.is_none() && self.license.is_none()
    }

    /// The files picked, as named in the repository.
    fn files(&self) -> Vec<&'static str> {
        let mut f = Vec::new();
        if self.readme {
            f.push(README);
        }
        if self.gitignore.is_some() {
            f.push(GITIGNORE);
        }
        if self.license.is_some() {
            f.push(LICENSE);
        }
        f
    }

    /// The picked files `dir` has already (in any of their usual names):
    /// they stay as they are.
    pub fn kept(&self, dir: &Path) -> Vec<&'static str> {
        self.files().into_iter().filter(|f| has(dir, f)).collect()
    }
}

/// Whether `dir` has the file, also as README, LICENSE.md, COPYING and so on.
fn has(dir: &Path, file: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    entries.flatten().any(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        let stem = n.split('.').next().unwrap_or("").to_string();
        match file {
            README => stem == "readme",
            LICENSE => matches!(stem.as_str(), "license" | "licence" | "copying" | "unlicense"),
            _ => n == file,
        }
    })
}

/// Writes the picked files `dir` doesn't have yet (a README with `name` as
/// its heading) and commits just them as "Initial commit". Ok: what was
/// written; a commit git refused (no name and email set, say) leaves them
/// there to commit, and git's words come back as the error.
pub fn write(dir: &Path, name: &str, starter: &Starter) -> Result<Vec<&'static str>, String> {
    let year = crate::cowork::date::Date::now().iso().chars().take(4).collect::<String>();
    let mut written = Vec::new();
    for file in starter.files() {
        if has(dir, file) {
            continue;
        }
        let text = match file {
            README => format!("# {name}\n"),
            GITIGNORE => starter.gitignore.and_then(|i| GITIGNORES.get(i)).map(|(_, t)| t.to_string()).unwrap_or_default(),
            _ => match starter.license.and_then(|i| LICENSES.get(i)) {
                Some(l) => l.text(&year, &fullname(dir)),
                None => continue,
            },
        };
        std::fs::write(dir.join(file), text).map_err(|e| trf("Couldn't write %@: %@", &[&file, &e]))?;
        written.push(file);
    }
    if written.is_empty() {
        return Ok(written);
    }
    let mut add = vec!["add", "--"];
    add.extend(&written);
    crate::log::run(dir, &add, None).map_err(|e| e.message.trim().to_string())?;
    crate::log::run(dir, &["commit", "-m", "Initial commit"], None).map_err(|e| e.message.trim().to_string())?;
    Ok(written)
}

/// Who holds the copyright: git's user.name, else the login name.
fn fullname(dir: &Path) -> String {
    let n = crate::run::text(dir, &["config", "user.name"]).trim().to_string();
    if !n.is_empty() {
        return n;
    }
    std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::credentials::tests::TempDir;

    #[test]
    fn templates_are_there() {
        assert!(GITIGNORES.iter().any(|(n, t)| *n == "Rust" && t.contains("target")));
        assert!(GITIGNORES.windows(2).all(|w| w[0].0.to_lowercase() < w[1].0.to_lowercase()));
        assert_eq!(LICENSES[0].key, "mit");
        let mit = LICENSES[0].text("2026", "Anna Muster");
        assert!(mit.contains("Copyright (c) 2026 Anna Muster"));
        assert!(!mit.contains('['));
        assert!(LICENSES.iter().all(|l| !l.text.is_empty() && !l.name.is_empty()));
    }

    #[test]
    fn writes_and_commits_only_the_picked_files() {
        let t = TempDir::new("starter");
        let dir = t.path.join("app");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.rs"), "fn main() {}").unwrap();
        std::fs::write(dir.join("readme.txt"), "mine").unwrap();
        crate::log::run(&dir, &["init", "-q"], None).unwrap();
        crate::log::run(&dir, &["config", "user.name", "Anna Muster"], None).unwrap();
        crate::log::run(&dir, &["config", "user.email", "anna@example.com"], None).unwrap();
        crate::log::run(&dir, &["config", "commit.gpgsign", "false"], None).unwrap();
        let rust = GITIGNORES.iter().position(|(n, _)| *n == "Rust").unwrap();
        let s = Starter { readme: true, gitignore: Some(rust), license: Some(0) };
        // Their own readme stays; the others are new.
        assert_eq!(s.kept(&dir), ["README.md"]);
        assert_eq!(write(&dir, "app", &s).unwrap(), [".gitignore", "LICENSE"]);
        assert_eq!(std::fs::read_to_string(dir.join("readme.txt")).unwrap(), "mine");
        assert!(std::fs::read_to_string(dir.join("LICENSE")).unwrap().contains("Anna Muster"));
        let committed = crate::run::text(&dir, &["ls-tree", "--name-only", "HEAD"]);
        assert_eq!(committed.lines().collect::<Vec<_>>(), [".gitignore", "LICENSE"]);
        // Their files are untouched and not committed.
        assert!(crate::run::text(&dir, &["status", "--porcelain"]).contains("?? main.rs"));
        assert!(Starter::default().is_empty());
    }

    #[test]
    fn a_readme_with_the_name() {
        let t = TempDir::new("starter-readme");
        let dir = t.path.clone();
        crate::log::run(&dir, &["init", "-q"], None).unwrap();
        crate::log::run(&dir, &["config", "user.name", "T"], None).unwrap();
        crate::log::run(&dir, &["config", "user.email", "t@example.com"], None).unwrap();
        crate::log::run(&dir, &["config", "commit.gpgsign", "false"], None).unwrap();
        let s = Starter { readme: true, ..Default::default() };
        assert_eq!(write(&dir, "My App", &s).unwrap(), ["README.md"]);
        assert_eq!(std::fs::read_to_string(dir.join("README.md")).unwrap(), "# My App\n");
        assert_eq!(crate::run::text(&dir, &["log", "--format=%s"]).trim(), "Initial commit");
    }
}
