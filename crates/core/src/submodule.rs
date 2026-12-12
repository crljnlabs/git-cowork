//! Submodules: the list the sidebar shows (.gitmodules, the gitlinks in the
//! index, the flags of `git status`) and what can be done with them. This
//! app's own: the Mac app has no submodule support.
//!
//! Reading costs nothing in a repository without a .gitmodules file, and
//! two git calls in one with it: this runs on every refresh. What is newer
//! on a submodule's server (`newer`) is counted separately, after a fetch.

use crate::log;
use crate::run::{self, GitError};
use crate::status::WorkingStatus;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The `S<c><m><u>` field of `git status --porcelain=v2` for a submodule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubFlags {
    /// Checked out on another commit than the index records.
    pub commit: bool,
    /// Changed tracked files inside it.
    pub modified: bool,
    /// New files inside it.
    pub untracked: bool,
}

/// None for an entry that isn't a submodule ("N...").
pub fn parse_flags(field: &str) -> Option<SubFlags> {
    let b = field.as_bytes();
    (b.len() == 4 && b[0] == b'S').then(|| SubFlags { commit: b[1] == b'C', modified: b[2] == b'M', untracked: b[3] == b'U' })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubState {
    /// Listed, but its folder is empty: `submodule update --init` fetches it.
    NotLoaded,
    /// On the commit the repository records.
    UpToDate,
    /// On another commit: moved inside it, or the repository moved on (a
    /// pull) and it wasn't updated yet.
    OtherCommit,
    /// Both sides of a merge or rebase moved it differently.
    Conflict,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submodule {
    /// Its name in .gitmodules (usually its path).
    pub name: String,
    /// Relative to the repository, with '/'.
    pub path: String,
    pub url: String,
    /// .gitmodules' branch: what "Update to Newest" follows (else the
    /// server's default branch).
    pub branch: Option<String>,
    /// The commit the index records.
    pub recorded: String,
    pub state: SubState,
    /// Changed or new files inside it.
    pub changes: bool,
}

impl Submodule {
    pub fn loaded(&self) -> bool {
        self.state != SubState::NotLoaded
    }

    /// Not on the recorded commit, or not there at all: Update helps.
    pub fn needs_update(&self) -> bool {
        matches!(self.state, SubState::NotLoaded | SubState::OtherCommit)
    }
}

/// `git config -f .gitmodules -z --get-regexp ^submodule\.`: name, path,
/// url and branch of each, in file order. A name may hold dots.
pub fn parse_gitmodules(out: &str) -> Vec<(String, String, String, Option<String>)> {
    let mut order: Vec<String> = Vec::new();
    let mut fields: HashMap<String, (Option<String>, String, Option<String>)> = HashMap::new();
    for entry in out.split('\0') {
        let Some((key, value)) = entry.split_once('\n') else { continue };
        let Some((name, field)) = key.strip_prefix("submodule.").and_then(|k| k.rsplit_once('.')) else { continue };
        if !fields.contains_key(name) {
            order.push(name.to_string());
        }
        let f = fields.entry(name.to_string()).or_default();
        match field {
            "path" => f.0 = Some(value.to_string()),
            "url" => f.1 = value.to_string(),
            "branch" => f.2 = Some(value.to_string()).filter(|b| !b.is_empty()),
            _ => {}
        }
    }
    order
        .into_iter()
        .filter_map(|name| {
            let (path, url, branch) = fields.remove(&name)?;
            Some((name, path?.trim_end_matches('/').to_string(), url, branch))
        })
        .collect()
}

/// `git ls-files -s -z`: the gitlinks (mode 160000), each with its commit
/// and whether it is in conflict (a stage other than 0).
pub fn parse_gitlinks(out: &str) -> HashMap<String, (String, bool)> {
    let mut links: HashMap<String, (String, bool)> = HashMap::new();
    for entry in out.split('\0') {
        let Some((meta, path)) = entry.split_once('\t') else { continue };
        let m: Vec<&str> = meta.split(' ').collect();
        if m.len() != 3 || m[0] != "160000" {
            continue;
        }
        let conflict = m[2] != "0";
        let e = links.entry(path.to_string()).or_insert_with(|| (m[1].to_string(), conflict));
        // A conflict has stages 1 to 3: "ours" (2) is what is checked out.
        if conflict {
            e.1 = true;
            if m[2] == "2" {
                e.0 = m[1].to_string();
            }
        }
    }
    links
}

/// The two reads `list` needs, None without a .gitmodules file.
pub fn read(root: &Path) -> Option<(String, String)> {
    if !root.join(".gitmodules").is_file() {
        return None;
    }
    let config = run::text(root, &["config", "-f", ".gitmodules", "-z", "--get-regexp", r"^submodule\."]);
    let paths: Vec<String> = parse_gitmodules(&config).into_iter().map(|(_, p, _, _)| p).collect();
    if paths.is_empty() {
        return Some((config, String::new()));
    }
    let mut args = vec!["--literal-pathspecs", "ls-files", "-s", "-z", "--"];
    args.extend(paths.iter().map(String::as_str));
    Some((config, run::text(root, &args)))
}

/// The submodules of `root` from what `read` returned, sorted by path.
/// Entries of .gitmodules without a gitlink (removed, not cleaned up) are
/// left out, as `git submodule status` does.
pub fn list(root: &Path, read: Option<(String, String)>, status: &WorkingStatus) -> Vec<Submodule> {
    let Some((config, files)) = read else { return Vec::new() };
    let links = parse_gitlinks(&files);
    let mut out: Vec<Submodule> = parse_gitmodules(&config)
        .into_iter()
        .filter_map(|(name, path, url, branch)| {
            let (recorded, conflict) = links.get(&path)?.clone();
            let state = if conflict { SubState::Conflict } else { SubState::UpToDate };
            Some(Submodule { name, path, url, branch, recorded, state, changes: false })
        })
        .collect();
    restate(&mut out, root, status);
    out.sort_by(|a, b| crate::git::natural_cmp(&a.path, &b.path));
    out
}

/// State and changes from a fresh `git status` (after staging, say); a
/// conflict stays until the next full read.
pub fn restate(subs: &mut [Submodule], root: &Path, status: &WorkingStatus) {
    for s in subs {
        let flags = status.submodules.get(&s.path).copied().unwrap_or_default();
        s.changes = flags.modified || flags.untracked;
        if s.state == SubState::Conflict {
            continue;
        }
        s.state = if !root.join(&s.path).join(".git").exists() {
            SubState::NotLoaded
        } else if flags.commit {
            SubState::OtherCommit
        } else {
            SubState::UpToDate
        };
    }
}

/// The repository this one is a submodule of, None for any other. Only a
/// submodule (or a linked worktree) has a `.git` file instead of a folder,
/// so other repositories cost no git call.
pub fn superproject(root: &Path) -> Option<PathBuf> {
    if !root.join(".git").is_file() {
        return None;
    }
    let top = run::text(root, &["rev-parse", "--show-superproject-working-tree"]);
    let top = top.trim();
    (!top.is_empty()).then(|| PathBuf::from(top))
}

/// A git data folder (HEAD and objects, no .git), not a checkout.
pub fn is_git_dir(path: &Path) -> bool {
    path.join("HEAD").is_file() && path.join("objects").is_dir() && !path.join(".git").exists()
}

/// `git submodule update --init --recursive`: each (all when `paths` is
/// empty) on the commit the repository records, fetched first if missing.
/// `env`: extra environment for git.
pub fn update(root: &Path, paths: &[String], env: &[(&str, &str)]) -> Result<(), GitError> {
    let mut args = vec!["submodule", "update", "--init", "--recursive"];
    with_paths(&mut args, paths);
    log::run_env(root, &args, None, env).map(|_| ())
}

/// "Update to Newest": the newest commit of each one's branch on its server
/// (`git submodule update --remote`). The repository then has a changed
/// submodule to commit. Its own submodules follow what that commit records,
/// not their newest ones.
pub fn update_to_newest(root: &Path, paths: &[String], env: &[(&str, &str)]) -> Result<(), GitError> {
    let mut args = vec!["submodule", "update", "--init", "--remote"];
    with_paths(&mut args, paths);
    log::run_env(root, &args, None, env)?;
    for p in paths {
        let dir = root.join(p);
        if dir.join(".gitmodules").is_file() {
            log::run_env(&dir, &["submodule", "update", "--init", "--recursive"], None, env)?;
        }
    }
    Ok(())
}

/// `git submodule sync --recursive`: the URL in .gitmodules (changed by a
/// pull, say) into the submodule's own settings, so it fetches from there.
pub fn sync(root: &Path, paths: &[String]) -> Result<(), GitError> {
    let mut args = vec!["submodule", "sync", "--recursive"];
    with_paths(&mut args, paths);
    log::run(root, &args, None).map(|_| ())
}

/// `git submodule add [-b branch] URL PATH` and its own submodules: staged,
/// to be committed.
pub fn add(root: &Path, url: &str, path: &str, branch: Option<&str>, env: &[(&str, &str)]) -> Result<(), GitError> {
    let mut args = vec!["submodule", "add"];
    if let Some(b) = branch {
        args.extend(["-b", b]);
    }
    args.extend(["--", url, path]);
    log::run_env(root, &args, None, env)?;
    update(root, &[path.to_string()], env)
}

/// The folder name `git submodule add` would pick for `url`: its last part
/// without ".git" ("https://host/team/lib.git" → "lib").
pub fn default_path(url: &str) -> String {
    let u = url.trim().trim_end_matches('/');
    let u = u.strip_suffix("/.git").unwrap_or(u);
    let last = u.rsplit(['/', ':', '\\']).next().unwrap_or(u);
    last.strip_suffix(".git").unwrap_or(last).to_string()
}

/// What would be lost with a submodule's local copy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalWork {
    /// Commits on its branches or HEAD that no remote branch has.
    pub commits: usize,
    pub changes: bool,
}

pub fn local_work(root: &Path, sub: &Submodule) -> LocalWork {
    if !sub.loaded() {
        return LocalWork::default();
    }
    let dir = root.join(&sub.path);
    let commits = run::text(&dir, &["rev-list", "--count", "HEAD", "--branches", "--not", "--remotes"]).trim().parse().unwrap_or(0);
    LocalWork { commits, changes: sub.changes }
}

/// Takes the submodule out of the repository: `git submodule deinit -f`
/// (empties its folder, forgets its settings), `git rm -f` (stages the
/// removal of the gitlink and its .gitmodules entry) and its git data in
/// .git/modules, so it can be added again under the same name.
pub fn remove(root: &Path, sub: &Submodule) -> Result<(), GitError> {
    if sub.loaded() {
        log::run(root, &["submodule", "deinit", "-f", "--", &sub.path], None)?;
    }
    log::run(root, &["rm", "-f", "-q", "--", &sub.path], None)?;
    let modules = run::text(root, &["rev-parse", "--git-path", &format!("modules/{}", sub.name)]);
    let modules = modules.trim();
    if !modules.is_empty() {
        let dir = root.join(modules);
        if dir.is_dir() {
            std::fs::remove_dir_all(&dir)
                .map_err(|e| GitError { args: vec!["remove".into(), dir.display().to_string()], message: e.to_string() })?;
        }
    }
    Ok(())
}

/// Fetches every loaded submodule from its server (a few at a time), so
/// `newer` can count. The checked out commits don't move. Returns the
/// failures by path; they don't make the repository's own fetch fail.
pub fn fetch(root: &Path, subs: &[Submodule], env: &[(&str, &str)]) -> Vec<(String, GitError)> {
    let paths: Vec<String> = subs.iter().filter(|s| s.loaded()).map(|s| s.path.clone()).collect();
    let failed = crate::workspace::each(&paths, |p| log::run_env(&root.join(p), &["fetch", "--prune"], None, env).err());
    let mut out: Vec<(String, GitError)> = failed.into_iter().collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Commits on each loaded submodule's branch on the server that it doesn't
/// have checked out, by path; those with none are left out. The branch is
/// the one "Update to Newest" takes: .gitmodules' branch ("." is the
/// repository's own branch), else the server's default branch.
pub fn newer(root: &Path, subs: &[Submodule], own_branch: Option<&str>) -> HashMap<String, usize> {
    let targets: HashMap<String, String> = subs
        .iter()
        .filter(|s| s.loaded())
        .filter_map(|s| {
            let target = match s.branch.as_deref() {
                Some(".") => format!("refs/remotes/origin/{}", own_branch?),
                Some(b) => format!("refs/remotes/origin/{b}"),
                None => "refs/remotes/origin/HEAD".to_string(),
            };
            Some((s.path.clone(), target))
        })
        .collect();
    let paths: Vec<String> = targets.keys().cloned().collect();
    crate::workspace::each(&paths, |p| {
        let o = run::execute(&root.join(p), &["rev-list", "--count", &format!("HEAD..{}", targets[p])], None);
        let n: usize = o.text().trim().parse().ok()?;
        (o.ok() && n > 0).then_some(n)
    })
}

/// After a pull, merge or rebase: which submodules to update. Those that
/// were on the recorded commit without changes follow the new one; those
/// the repository got with it are fetched. One that was on another commit
/// or had changes is being worked on and stays as it is.
pub fn to_follow(before: &[Submodule], now: &[Submodule]) -> Vec<String> {
    let idle: HashSet<&str> = before.iter().filter(|s| s.state == SubState::UpToDate && !s.changes).map(|s| s.path.as_str()).collect();
    let known: HashSet<&str> = before.iter().map(|s| s.path.as_str()).collect();
    now.iter()
        .filter(|s| match s.state {
            SubState::OtherCommit => idle.contains(s.path.as_str()) && !s.changes,
            SubState::NotLoaded => !known.contains(s.path.as_str()),
            _ => false,
        })
        .map(|s| s.path.clone())
        .collect()
}

/// `to_follow` on the repository as it is now, then `update` for those.
/// Returns the paths updated.
pub fn follow(root: &Path, before: &[Submodule], env: &[(&str, &str)]) -> Result<Vec<String>, GitError> {
    let read = read(root);
    if read.is_none() {
        return Ok(Vec::new());
    }
    let now = list(root, read, &WorkingStatus::load(root));
    let paths = to_follow(before, &now);
    if !paths.is_empty() {
        update(root, &paths, env)?;
    }
    Ok(paths)
}

fn with_paths<'a>(args: &mut Vec<&'a str>, paths: &'a [String]) {
    if !paths.is_empty() {
        args.push("--");
        args.extend(paths.iter().map(String::as_str));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Local submodule URLs need protocol.file, also in the clones the
    /// functions here start; the app never sets it.
    const FILE_OK: &[(&str, &str)] = &[("GIT_CONFIG_PARAMETERS", "'protocol.file.allow'='always'")];

    const CONFIG: &[&str] = &["-c", "protocol.file.allow=always", "-c", "commit.gpgsign=false", "-c", "user.name=T", "-c", "user.email=t@example.com"];

    fn g(dir: &Path, args: &[&str]) -> String {
        let all: Vec<&str> = CONFIG.iter().copied().chain(args.iter().copied()).collect();
        let o = run::execute(dir, &all, None);
        assert!(o.ok(), "git {}: {}", args.join(" "), o.stderr);
        o.text().trim().to_string()
    }

    fn write(dir: &Path, name: &str, text: &str) {
        let file = dir.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn subs(root: &Path) -> Vec<Submodule> {
        list(root, read(root), &WorkingStatus::load(root))
    }

    /// `lib` and its server `lib.git`; `server.git`, a repository with lib
    /// as a submodule; `main`, a clone of it with lib not loaded yet.
    struct Fixture {
        dir: PathBuf,
        lib: PathBuf,
        main: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Fixture {
            let dir = std::env::temp_dir().join(format!("gc-submodule-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let s = |p: &Path| p.to_str().unwrap().to_string();
            let (lib, up, main) = (dir.join("lib"), dir.join("up"), dir.join("main"));
            g(&dir, &["init", "-q", "-b", "main", &s(&lib)]);
            write(&lib, "lib.txt", "one\n");
            g(&lib, &["add", "."]);
            g(&lib, &["commit", "-qm", "lib one"]);
            g(&dir, &["clone", "-q", "--bare", &s(&lib), &s(&dir.join("lib.git"))]);
            g(&lib, &["remote", "add", "origin", &s(&dir.join("lib.git"))]);
            g(&lib, &["fetch", "-q", "origin"]);
            g(&dir, &["init", "-q", "-b", "main", &s(&up)]);
            write(&up, "a.txt", "a\n");
            g(&up, &["add", "."]);
            g(&up, &["commit", "-qm", "one"]);
            g(&up, &["submodule", "add", "-q", &s(&dir.join("lib.git")), "libs/lib"]);
            g(&up, &["commit", "-qm", "lib"]);
            g(&dir, &["clone", "-q", "--bare", &s(&up), &s(&dir.join("server.git"))]);
            g(&dir, &["clone", "-q", &s(&dir.join("server.git")), &s(&main)]);
            Fixture { dir, lib, main }
        }

        /// A new commit on lib's server.
        fn lib_commit(&self, text: &str) -> String {
            write(&self.lib, "lib.txt", text);
            g(&self.lib, &["commit", "-qam", text.trim()]);
            g(&self.lib, &["push", "-q", "origin", "main"]);
            g(&self.lib, &["rev-parse", "HEAD"])
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn parses_status_flags() {
        assert_eq!(parse_flags("N..."), None);
        assert_eq!(parse_flags("S..."), Some(SubFlags::default()));
        assert_eq!(parse_flags("SCMU"), Some(SubFlags { commit: true, modified: true, untracked: true }));
        assert_eq!(parse_flags("S.M."), Some(SubFlags { commit: false, modified: true, untracked: false }));
    }

    #[test]
    fn parses_gitmodules_with_dotted_names() {
        let out = "submodule.libs/a.path\nlibs/a\0submodule.libs/a.url\nhttps://x/a.git\0submodule.v1.2.path\nvendor/v1.2/\0submodule.v1.2.url\n../v.git\0submodule.v1.2.branch\nstable\0submodule.gone.url\nhttps://x/gone.git\0";
        assert_eq!(
            parse_gitmodules(out),
            vec![
                ("libs/a".into(), "libs/a".into(), "https://x/a.git".into(), None),
                ("v1.2".into(), "vendor/v1.2".into(), "../v.git".into(), Some("stable".into())),
            ]
        );
    }

    #[test]
    fn parses_gitlinks_and_conflicts() {
        let out = ["160000 aaa 0\tlib", "100644 bbb 0\tlib.txt", "160000 c1 1\tother", "160000 c2 2\tother", "160000 c3 3\tother", ""].join("\0");
        let links = parse_gitlinks(&out);
        assert_eq!(links.get("lib"), Some(&("aaa".to_string(), false)));
        assert_eq!(links.get("other"), Some(&("c2".to_string(), true)));
        assert!(!links.contains_key("lib.txt"));
    }

    #[test]
    fn default_paths() {
        assert_eq!(default_path("https://github.com/team/lib.git"), "lib");
        assert_eq!(default_path("git@github.com:team/lib.git"), "lib");
        assert_eq!(default_path("git@host:lib"), "lib");
        assert_eq!(default_path("../shared/.git"), "shared");
        assert_eq!(default_path("/srv/repos/tools/"), "tools");
    }

    #[test]
    fn a_repository_without_submodules_reads_nothing() {
        let f = Fixture::new("none");
        let lib = f.lib.clone();
        assert_eq!(read(&lib), None);
        assert!(subs(&lib).is_empty());
        assert_eq!(superproject(&lib), None);
    }

    #[test]
    fn lists_loads_and_moves_a_submodule() {
        let f = Fixture::new("states");
        let main = &f.main;
        let first = subs(main);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].path, "libs/lib");
        assert_eq!(first[0].state, SubState::NotLoaded);
        assert!(first[0].needs_update());

        update(main, &[], FILE_OK).unwrap();
        let s = subs(main);
        assert_eq!(s[0].state, SubState::UpToDate);
        assert!(!s[0].changes);
        let sub = main.join("libs/lib");
        assert_eq!(superproject(&sub).map(|p| std::fs::canonicalize(p).unwrap()), Some(std::fs::canonicalize(main).unwrap()));
        // Opened by itself: one worktree, this folder (git says .git/modules/…).
        let inside = crate::git::Repo::load(&sub, 10);
        assert_eq!(inside.worktrees.len(), 1);
        assert_eq!(inside.worktrees[0].path, inside.path);

        write(&sub, "new.txt", "x\n");
        assert!(subs(main)[0].changes);
        std::fs::remove_file(sub.join("new.txt")).unwrap();

        // Newer on its server: counted after a fetch, then taken.
        let newest = f.lib_commit("two\n");
        assert!(newer(main, &subs(main), Some("main")).is_empty());
        assert!(fetch(main, &subs(main), &[]).is_empty());
        assert_eq!(newer(main, &subs(main), Some("main")).get("libs/lib"), Some(&1));
        update_to_newest(main, &["libs/lib".to_string()], FILE_OK).unwrap();
        let s = subs(main);
        assert_eq!(s[0].state, SubState::OtherCommit);
        assert_eq!(g(&sub, &["rev-parse", "HEAD"]), newest);
        assert!(newer(main, &s, Some("main")).is_empty());

        // Update puts it back on the recorded commit.
        update(main, &["libs/lib".to_string()], FILE_OK).unwrap();
        assert_eq!(subs(main)[0].state, SubState::UpToDate);
    }

    #[test]
    fn follows_a_pull_only_where_nobody_works() {
        let f = Fixture::new("follow");
        let main = &f.main;
        update(main, &[], FILE_OK).unwrap();
        let before = subs(main);

        // Someone else moves lib in the repository and pushes.
        let other = f.dir.join("other");
        g(&f.dir, &["clone", "-q", "--recurse-submodules", f.dir.join("server.git").to_str().unwrap(), other.to_str().unwrap()]);
        let newest = f.lib_commit("two\n");
        g(&other.join("libs/lib"), &["fetch", "-q", "origin"]);
        g(&other.join("libs/lib"), &["checkout", "-q", "origin/main"]);
        g(&other, &["commit", "-qam", "newer lib"]);
        g(&other, &["push", "-q", "origin", "main"]);

        g(main, &["pull", "-q"]);
        assert_eq!(subs(main)[0].state, SubState::OtherCommit);
        assert_eq!(follow(main, &before, FILE_OK).unwrap(), vec!["libs/lib".to_string()]);
        assert_eq!(g(&main.join("libs/lib"), &["rev-parse", "HEAD"]), newest);
        assert_eq!(subs(main)[0].state, SubState::UpToDate);

        // Being worked on (another commit before the pull): left alone.
        let busy = Submodule { state: SubState::OtherCommit, ..before[0].clone() };
        let moved = Submodule { state: SubState::OtherCommit, ..before[0].clone() };
        assert!(to_follow(std::slice::from_ref(&busy), std::slice::from_ref(&moved)).is_empty());
        let dirty = Submodule { changes: true, ..before[0].clone() };
        assert!(to_follow(&[dirty], std::slice::from_ref(&moved)).is_empty());
        // New with the pull: fetched. Not loaded before: stays so.
        let unloaded = Submodule { state: SubState::NotLoaded, ..before[0].clone() };
        assert_eq!(to_follow(&[], std::slice::from_ref(&unloaded)), vec!["libs/lib".to_string()]);
        assert!(to_follow(std::slice::from_ref(&unloaded), std::slice::from_ref(&unloaded)).is_empty());
    }

    #[test]
    fn adds_syncs_and_removes_a_submodule() {
        let f = Fixture::new("add");
        let main = &f.main;
        let url = f.dir.join("lib.git").to_string_lossy().into_owned();
        add(main, &url, "vendor/lib2", Some("main"), FILE_OK).unwrap();
        let s = subs(main);
        let added = s.iter().find(|s| s.path == "vendor/lib2").expect("added");
        assert_eq!(added.state, SubState::UpToDate);
        assert_eq!(added.branch.as_deref(), Some("main"));
        g(main, &["commit", "-qm", "lib2"]);

        // A commit only here would be lost: counted.
        let dir = main.join("vendor/lib2");
        g(&dir, &["commit", "-q", "--allow-empty", "-m", "local"]);
        assert_eq!(local_work(main, added), LocalWork { commits: 1, changes: false });

        sync(main, &[]).unwrap();

        remove(main, added).unwrap();
        assert!(!dir.join(".git").exists());
        assert!(subs(main).iter().all(|s| s.path != "vendor/lib2"));
        let gitdir = main.join(g(main, &["rev-parse", "--git-path", "modules/vendor/lib2"]));
        assert!(!gitdir.exists());
        // Its git data is gone: it can be added again under the same name.
        add(main, &url, "vendor/lib2", None, FILE_OK).unwrap();
        assert!(subs(main).iter().any(|s| s.path == "vendor/lib2" && s.state == SubState::UpToDate));
    }
}
