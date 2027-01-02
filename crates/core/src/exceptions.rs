//! Settings › Git › Exceptions (this app's own, asked for by the user):
//! another name, email, key, signing or way to pull for one server or for
//! the repositories of one workspace.
//!
//! They are git's own conditional includes, so git in the terminal follows
//! them too. Two kinds:
//!
//! * Those already in the user's git config (`[includeIf
//!   "hasconfig:remote.*.url:…"]` for a whole server). They stay where they
//!   are; only the values in the file they name are edited. Conditions this
//!   doesn't understand are shown and left alone.
//! * The app's own. Each is a small file in `<config>/git/`, which says
//!   itself what it is for (`cowork.server`, `cowork.workspace`). From these
//!   the file `exceptions` there is made: which applies where. The user's
//!   git config gets a single line that reads it, however many repositories
//!   a workspace has.
//!
//! Git takes the last value it finds. So the app's line stays last, and in
//! it the workspaces come after the servers: a customer's email beats the
//! one for github.com.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::dirs;
use crate::git_config::{self, Config, Entry, Scope, same_key};
use crate::workspace::Workspace;

const SERVER: &str = "cowork.server";
const WORKSPACE: &str = "cowork.workspace";
/// Which file applies where; the others in the folder are exceptions.
const LIST: &str = "exceptions";
/// Every repository. Not `include.path`: git would put that into an
/// `[include]` the user has further up, and it has to come last.
const LINK: &str = "includeIf.gitdir:**.path";

/// Where the exceptions are: the user's git config and the app's folder
/// (other ones in tests).
#[derive(Clone)]
pub struct Place<'a> {
    pub main: Scope<'a>,
    pub dir: PathBuf,
}

impl Place<'static> {
    pub fn user() -> Self {
        Place { main: Scope::Global, dir: dirs::config().unwrap_or_default().join("git") }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    /// Repositories with a remote on this server.
    Server(String),
    /// The repositories of the workspace with this id.
    Workspace(String),
    /// A condition of the user's own: only part of a server, a branch, …
    Other(String),
    /// A plain `include.path`: no condition.
    Always,
}

#[derive(Clone, Debug)]
pub struct Exception {
    pub who: Who,
    /// The file with its values.
    pub file: PathBuf,
    /// Made by the app, in its folder.
    pub own: bool,
    /// The same file serves something else too: not to be edited here.
    pub shared: bool,
    pub values: Config,
    /// The file can't be read.
    pub error: Option<String>,
    /// As written in the user's config: key and path. Empty for the app's own.
    lines: Vec<(String, String)>,
}

impl Exception {
    /// Whether it can be changed here.
    pub fn editable(&self) -> bool {
        !self.shared && self.error.is_none() && matches!(self.who, Who::Server(_) | Who::Workspace(_))
    }
}

/// The server a condition covers as a whole, whoever owns the repository.
fn server_of(condition: &str) -> Option<String> {
    let glob = condition.strip_prefix("hasconfig:remote.*.url:")?;
    let (place, path) = match glob.split_once("://") {
        Some((scheme, rest)) if matches!(scheme, "https" | "http" | "ssh" | "git") => rest.split_once('/')?,
        Some(_) => return None,
        None => glob.split_once(':')?,
    };
    let (user, host) = place.rsplit_once('@').unwrap_or(("", place));
    let host = host.split_once(':').map_or(host, |(h, _)| h);
    let whole = matches!(user, "" | "git" | "*") && !path.is_empty() && path.chars().all(|c| matches!(c, '*' | '/'));
    (whole && !host.is_empty() && !host.contains(['*', '?', '['])).then(|| host.to_lowercase())
}

/// The conditions for every way to write a URL of `host`, with any port.
fn of_server(host: &str) -> Vec<String> {
    let mut out = vec![format!("*@{host}:*/**"), format!("*@{host}:*")];
    for scheme in ["http*", "ssh"] {
        out.extend([format!("{scheme}://{host}/**"), format!("{scheme}://{host}:*/**"), format!("{scheme}://*@{host}/**"), format!("{scheme}://*@{host}:*/**")]);
    }
    out.into_iter().map(|u| format!("hasconfig:remote.*.url:{u}")).collect()
}

/// The conditions for a repository, its linked worktrees included.
fn of_repo(repo: &str) -> Vec<String> {
    let pattern = |path: &str| {
        let mut out = String::from(if cfg!(windows) { "gitdir/i:" } else { "gitdir:" });
        // Windows writes a real path as \\?\C:\…, git doesn't.
        for c in dirs::tilde(path.strip_prefix(r"\\?\").unwrap_or(path)).chars() {
            match c {
                '\\' if cfg!(windows) => out.push('/'),
                '*' | '?' | '[' | '\\' => out.extend(['\\', c]),
                _ => out.push(c),
            }
        }
        out
    };
    let dir = Path::new(repo);
    if dir.join(".git").is_dir() || !dir.exists() {
        // git compares with the real path, whatever links lead there.
        let mut paths = vec![crate::workspace::real(repo), repo.to_string()];
        paths.dedup();
        return paths.iter().map(|p| pattern(&format!("{}/", p.trim_end_matches(['/', '\\'])))).collect();
    }
    // A submodule, a bare repository: its git folder is somewhere else.
    let found = crate::run::execute(dir, &["rev-parse", "--path-format=absolute", "--git-common-dir"], None);
    let at = found.text().trim().to_string();
    if !found.ok() || at.is_empty() { vec![] } else { vec![pattern(&at), pattern(&format!("{at}/"))] }
}

/// The condition of `[includeIf "…"] path`, None for other settings.
fn condition(key: &str) -> Option<&str> {
    let (section, rest) = key.split_once('.')?;
    let (condition, name) = rest.rsplit_once('.')?;
    (section.eq_ignore_ascii_case("includeif") && name.eq_ignore_ascii_case("path")).then_some(condition)
}

fn main_file(place: &Place) -> Option<PathBuf> {
    match place.main {
        Scope::File(f) => Some(f.to_path_buf()),
        Scope::Global => git_config::global_path(),
    }
}

/// The file an include line of the user's config means.
fn resolve(place: &Place, written: &str) -> PathBuf {
    let path = dirs::untilde(written);
    if path.is_absolute() {
        return path;
    }
    main_file(place).and_then(|f| Some(f.parent()?.join(&path))).unwrap_or(path)
}

fn is_link(place: &Place, e: &Entry) -> bool {
    same_key(&e.key, LINK) && e.value.as_deref().is_some_and(|v| resolve(place, v) == place.dir.join(LIST))
}

fn exception(who: Who, file: PathBuf, own: bool, lines: Vec<(String, String)>) -> Exception {
    let (values, error) = match git_config::read(Scope::File(&file)) {
        Ok(values) => (values, None),
        Err(e) => (Config::default(), Some(e)),
    };
    Exception { who, file, own, shared: false, values, error, lines }
}

/// The includes in the user's config, in its order; those for one server
/// that read the same file are one.
fn given(place: &Place, main: &Config) -> Vec<Exception> {
    let mut found: Vec<(Who, PathBuf, Vec<(String, String)>)> = vec![];
    for e in main.entries.iter().filter(|e| !is_link(place, e)) {
        let who = match condition(&e.key) {
            Some(c) => server_of(c).map_or_else(|| Who::Other(c.to_string()), Who::Server),
            None if same_key(&e.key, "include.path") => Who::Always,
            None => continue,
        };
        let Some(written) = &e.value else { continue };
        let (file, line) = (resolve(place, written), (e.key.clone(), written.clone()));
        match found.iter_mut().find(|(w, f, _)| *w == who && *f == file) {
            Some((_, _, lines)) => lines.push(line),
            None => found.push((who, file, vec![line])),
        }
    }
    let mut out: Vec<Exception> = found.into_iter().map(|(who, file, lines)| exception(who, file, false, lines)).collect();
    for i in 0..out.len() {
        out[i].shared = out.iter().enumerate().any(|(j, o)| j != i && o.file == out[i].file);
    }
    out
}

/// The app's own, servers first.
fn own(place: &Place) -> Vec<Exception> {
    let Ok(dir) = std::fs::read_dir(&place.dir) else { return vec![] };
    let mut files: Vec<PathBuf> = dir.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_none_or(|e| e != "lock") && !p.ends_with(LIST)).collect();
    files.sort();
    let mut out: Vec<Exception> = files
        .into_iter()
        .filter_map(|file| {
            let mut e = exception(Who::Always, file, true, vec![]);
            e.who = match (e.values.text(SERVER), e.values.text(WORKSPACE)) {
                ("", "") => return None,
                ("", id) => Who::Workspace(id.to_string()),
                (host, _) => Who::Server(host.to_string()),
            };
            e.values.entries.retain(|v| !same_key(&v.key, SERVER) && !same_key(&v.key, WORKSPACE));
            Some(e)
        })
        .collect();
    out.sort_by_key(|e| matches!(e.who, Who::Workspace(_)));
    out
}

/// All of them: the user's own, then the app's.
pub fn read(place: &Place) -> Result<Vec<Exception>, String> {
    let mut out = given(place, &git_config::read(place.main)?);
    out.extend(own(place));
    Ok(out)
}

/// What each workspace sets, by its id.
pub fn by_workspace(place: &Place) -> HashMap<String, Config> {
    own(place).into_iter().filter_map(|e| if let Who::Workspace(id) = e.who { Some((id, e.values)) } else { None }).collect()
}

/// What the workspace with this id sets, if anything.
pub fn of_workspace(place: &Place, id: &str) -> Config {
    by_workspace(place).remove(id).unwrap_or_default()
}

/// A file name from a server or a workspace's name.
fn file_name(name: &str) -> String {
    let plain: String = name.to_lowercase().chars().map(|c| if c.is_alphanumeric() || c == '.' { c } else { '-' }).collect();
    let plain = plain.trim_matches(['-', '.']);
    if plain.is_empty() || plain == LIST || plain.ends_with(".lock") { format!("for-{plain}").trim_end_matches(".lock").to_string() } else { plain.to_string() }
}

/// Changes what is set for `who` ("" takes a value out) and makes one where
/// there is none. One of the app's own without any value left goes.
/// `workspaces`: as saved, for the names and repositories.
pub fn save(place: &Place, who: &Who, changes: &[(String, String)], workspaces: &[Workspace]) -> Result<(), String> {
    let all = read(place)?;
    let (file, own) = match all.iter().rev().find(|e| e.who == *who && e.editable()) {
        Some(e) => (e.file.clone(), e.own),
        None => {
            let (mark, value, name) = match who {
                Who::Server(host) => (SERVER, host, host.as_str()),
                Who::Workspace(id) => (WORKSPACE, id, workspaces.iter().find(|w| w.id == *id).map_or("", |w| w.name.as_str())),
                Who::Other(_) | Who::Always => return Err("not an exception of the app's".into()),
            };
            if changes.iter().all(|(_, v)| v.is_empty()) {
                return Ok(());
            }
            std::fs::create_dir_all(&place.dir).map_err(|e| e.to_string())?;
            let name = file_name(name);
            let file = (1..).map(|n| place.dir.join(if n == 1 { name.clone() } else { format!("{name}-{n}") })).find(|f| !f.exists()).unwrap_or_default();
            git_config::write(Scope::File(&file), mark, value)?;
            (file, true)
        }
    };
    for (key, value) in changes {
        git_config::write(Scope::File(&file), key, value)?;
    }
    if own && !self::own(place).iter().any(|e| e.file == file && !e.values.entries.is_empty()) {
        std::fs::remove_file(&file).map_err(|e| e.to_string())?;
    }
    apply(place, workspaces)?;
    changes.iter().try_for_each(|(key, _)| settle(place, key))
}

/// Takes an exception out. A file of the user's own stays: only the lines
/// that read it go.
pub fn remove(place: &Place, e: &Exception, workspaces: &[Workspace]) -> Result<(), String> {
    if e.own {
        std::fs::remove_file(&e.file).map_err(|e| e.to_string())?;
        return apply(place, workspaces);
    }
    e.lines.iter().try_for_each(|(key, value)| git_config::remove(place.main, key, value))
}

/// Writes which of the app's own applies where, after one of them or a
/// workspace changed. Those of deleted workspaces go.
pub fn apply(place: &Place, workspaces: &[Workspace]) -> Result<(), String> {
    let (mut list, mut any) = (String::from("# Made by git-cowork (Settings > Git > Exceptions), and made again with every change there.\n"), false);
    let mut add = |conditions: Vec<String>, e: &Exception| {
        any = true;
        let name = e.file.file_name().unwrap_or_default().to_string_lossy();
        for c in conditions {
            list += &format!("[includeIf \"{}\"]\n\tpath = {name}\n", c.replace('\\', "\\\\").replace('"', "\\\""));
        }
    };
    let all = own(place);
    for e in &all {
        if let Who::Server(host) = &e.who {
            add(of_server(host), e);
        }
    }
    // Backwards: a repository in two of them belongs to the first.
    for w in workspaces.iter().rev() {
        if let Some(e) = all.iter().find(|e| e.who == Who::Workspace(w.id.clone())) {
            add(w.repos.iter().flat_map(|r| of_repo(r)).collect(), e);
        }
    }
    for e in &all {
        if matches!(&e.who, Who::Workspace(id) if !workspaces.iter().any(|w| w.id == *id)) {
            std::fs::remove_file(&e.file).map_err(|e| e.to_string())?;
        }
    }
    let file = place.dir.join(LIST);
    if !any {
        link(place, false)?;
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    if std::fs::read_to_string(&file).is_ok_and(|old| old == list) {
        return link(place, true);
    }
    let new = place.dir.join(format!("{LIST}.lock"));
    std::fs::write(&new, list).and_then(|()| std::fs::rename(&new, &file)).map_err(|e| e.to_string())?;
    link(place, true)
}

/// Puts the line that reads the app's list at the end of the user's config,
/// or takes it out.
fn link(place: &Place, wanted: bool) -> Result<(), String> {
    let main = git_config::read(place.main)?;
    let have: Vec<(usize, &Entry)> = main.entries.iter().enumerate().filter(|(_, e)| is_link(place, e)).collect();
    if wanted && have.len() == 1 && have[0].0 + 1 == main.entries.len() {
        return Ok(());
    }
    for (_, e) in have {
        git_config::remove(place.main, LINK, e.value.as_deref().unwrap_or(""))?;
    }
    if wanted { git_config::add(place.main, LINK, &dirs::tilde(&place.dir.join(LIST).to_string_lossy()).replace('\\', "/")) } else { Ok(()) }
}

/// Changes one of the general settings. git may write it below the
/// exceptions, where it would beat them: they move below it again.
pub fn write_general(place: &Place, key: &str, value: &str) -> Result<(), String> {
    git_config::write(place.main, key, value)?;
    settle(place, key)
}

fn settle(place: &Place, key: &str) -> Result<(), String> {
    let main = git_config::read(place.main)?;
    if let Some(at) = main.entries.iter().rposition(|e| same_key(&e.key, key)) {
        let early: Vec<PathBuf> = given(place, &main).into_iter().filter(|e| e.values.get(key).is_some()).map(|e| e.file).collect();
        let reads = |e: &Entry| condition(&e.key).is_some() && !is_link(place, e);
        let first = main.entries[..at].iter().position(|e| reads(e) && e.value.as_deref().is_some_and(|v| early.contains(&resolve(place, v))));
        // The conditional ones after it as well, so their order stays.
        for e in first.iter().flat_map(|f| &main.entries[*f..]).filter(|e| reads(e)) {
            let value = e.value.as_deref().unwrap_or("");
            git_config::remove(place.main, &e.key, value)?;
            git_config::add(place.main, &e.key, value)?;
        }
    }
    if place.dir.join(LIST).exists() { link(place, true) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_config::{EMAIL, NAME, PULL_REBASE};
    use crate::host::credentials::tests::TempDir;
    use std::process::Command;

    /// A git config and an app folder of their own, and real git on them.
    struct Box {
        t: TempDir,
        main: PathBuf,
    }

    impl Box {
        fn new(config: &str) -> Self {
            let t = TempDir::new("exceptions");
            let main = t.path.join("gitconfig");
            std::fs::write(&main, config).unwrap();
            Box { main, t }
        }
        fn place(&self) -> Place<'_> {
            Place { main: Scope::File(&self.main), dir: self.t.path.join("app/git") }
        }
        fn git(&self, dir: &Path, args: &[&str]) -> String {
            let out = Command::new("git").arg("-C").arg(dir).args(args).env("GIT_CONFIG_GLOBAL", &self.main).env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }
        fn repo(&self, name: &str, remote: &str) -> String {
            let dir = self.t.path.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            self.git(&dir, &["init", "-q"]);
            if !remote.is_empty() {
                self.git(&dir, &["remote", "add", "origin", remote]);
            }
            dir.to_string_lossy().into_owned()
        }
        /// What git itself finds there.
        fn has(&self, repo: &str, key: &str) -> String {
            self.git(Path::new(repo), &["config", "--get", key])
        }
        fn text(&self) -> String {
            std::fs::read_to_string(&self.main).unwrap()
        }
    }

    fn set(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn server(host: &str) -> Who {
        Who::Server(host.into())
    }

    /// Two servers, each over SSH and HTTPS, as people write it by hand.
    const BY_HAND: &str = "# my servers\n[core]\n\teditor = nano\n[includeIf \"hasconfig:remote.*.url:git@git.example.com:*/**\"]\n\tpath = gitconfig-work\n[includeIf \"hasconfig:remote.*.url:https://git.example.com/**\"]\n\tpath = gitconfig-work\n[includeIf \"hasconfig:remote.*.url:git@github.com:*/**\"]\n\tpath = gitconfig-github\n[includeIf \"hasconfig:remote.*.url:https://github.com/**\"]\n\tpath = gitconfig-github\n[diff]\n\ttool = meld\n";

    fn by_hand() -> Box {
        let b = Box::new(BY_HAND);
        std::fs::write(b.t.path.join("gitconfig-work"), "[user]\n\tname = Sam\n\temail = sam@work.example\n[http]\n\tsslVerify = true\n").unwrap();
        std::fs::write(b.t.path.join("gitconfig-github"), "[user]\n\temail = sam@home.example\n").unwrap();
        b
    }

    #[test]
    fn conditions_for_a_whole_server_are_understood() {
        for (c, host) in [
            ("git@github.com:*/**", Some("github.com")),
            ("https://github.com/**", Some("github.com")),
            ("https://*@Git.Example.com/**", Some("git.example.com")),
            ("ssh://git@git.example.com:2222/**", Some("git.example.com")),
            ("*@github.com:*", Some("github.com")),
            // Only part of a server, or several: left alone.
            ("git@github.com:acme/**", None),
            ("https://github.com/acme/**", None),
            ("https://sam@github.com/**", None),
            ("https://*.example.com/**", None),
            ("file:///srv/**", None),
        ] {
            assert_eq!(server_of(&format!("hasconfig:remote.*.url:{c}")).as_deref(), host, "{c}");
        }
        assert_eq!(server_of("gitdir:~/work/"), None);
    }

    #[test]
    fn those_written_by_hand_are_read_and_edited_where_they_are() {
        let b = by_hand();
        let all = read(&b.place()).unwrap();
        assert_eq!(all.iter().map(|e| (e.who.clone(), e.own, e.editable())).collect::<Vec<_>>(), [(server("git.example.com"), false, true), (server("github.com"), false, true)]);
        assert_eq!(all[0].values.text(EMAIL), "sam@work.example");

        save(&b.place(), &server("git.example.com"), &set(&[(EMAIL, "new@work.example"), (NAME, "")]), &[]).unwrap();
        // The user's config isn't touched, nor the rest of their file.
        assert_eq!(b.text(), BY_HAND);
        let work = std::fs::read_to_string(b.t.path.join("gitconfig-work")).unwrap();
        assert!(work.contains("new@work.example") && work.contains("sslVerify = true") && !work.contains("Sam"), "{work}");
        assert!(!b.t.path.join("app").exists());
        let r = b.repo("r", "https://git.example.com/a/b.git");
        assert_eq!(b.has(&r, EMAIL), "new@work.example");
    }

    #[test]
    fn removing_one_written_by_hand_keeps_its_file() {
        let b = by_hand();
        let all = read(&b.place()).unwrap();
        remove(&b.place(), &all[0], &[]).unwrap();
        assert!(b.t.path.join("gitconfig-work").exists());
        assert!(!b.text().contains("gitconfig-work"));
        assert!(b.text().contains("# my servers") && b.text().contains("tool = meld"));
        assert_eq!(read(&b.place()).unwrap().iter().map(|e| e.who.clone()).collect::<Vec<_>>(), [server("github.com")]);
    }

    #[test]
    fn what_isnt_understood_is_shown_and_left_alone() {
        let b = Box::new("[include]\n\tpath = more\n[includeIf \"onbranch:x/\"]\n\tpath = branch\n[includeIf \"hasconfig:remote.*.url:git@github.com:*/**\"]\n\tpath = more\n");
        std::fs::write(b.t.path.join("more"), "[user]\n\temail = a@b.example\n").unwrap();
        let all = read(&b.place()).unwrap();
        assert_eq!(all.iter().map(|e| e.who.clone()).collect::<Vec<_>>(), [Who::Always, Who::Other("onbranch:x/".into()), server("github.com")]);
        // github.com's file is also read for everything: changing it there would change that.
        assert!(all.iter().all(|e| !e.editable()));
        save(&b.place(), &server("github.com"), &set(&[(EMAIL, "me@github.example")]), &[]).unwrap();
        assert!(std::fs::read_to_string(b.t.path.join("more")).unwrap().contains("a@b.example"));
        assert_eq!(b.has(&b.repo("r", "git@github.com:a/b.git"), EMAIL), "me@github.example");
    }

    #[test]
    fn a_new_server_covers_every_way_to_write_its_url() {
        let b = Box::new("[user]\n\temail = me@home.example\n");
        save(&b.place(), &server("git.example.com"), &set(&[(EMAIL, "me@work.example")]), &[]).unwrap();
        for (i, (url, there)) in [
            ("git@git.example.com:a/b.git", true),
            ("gitea@git.example.com:b.git", true),
            ("https://git.example.com/a/b/c.git", true),
            ("https://me@git.example.com/a/b.git", true),
            ("ssh://git@git.example.com:2222/a/b.git", true),
            ("ssh://git@git.example.com/a/b.git", true),
            ("http://git.example.com:3000/a/b.git", true),
            ("https://git.example.com.evil.example/a/b", false),
            ("git@github.com:a/b.git", false),
        ]
        .into_iter()
        .enumerate()
        {
            let r = b.repo(&format!("r{i}"), url);
            assert_eq!(b.has(&r, EMAIL), if there { "me@work.example" } else { "me@home.example" }, "{url}");
        }
        // One line in the user's config, gone with the last exception.
        assert_eq!(b.text().matches("includeIf").count(), 1);
        save(&b.place(), &server("git.example.com"), &set(&[(EMAIL, "")]), &[]).unwrap();
        assert_eq!(b.text().trim(), "[user]\n\temail = me@home.example");
        assert_eq!(std::fs::read_dir(b.place().dir).unwrap().count(), 0);
    }

    #[test]
    fn a_workspace_beats_the_server_and_follows_its_repositories() {
        let b = by_hand();
        let (one, two, odd) = (b.repo("one", "git@github.com:a/one.git"), b.repo("two", "git@github.com:a/two.git"), b.repo("o[d]d *1", "git@github.com:a/odd.git"));
        b.git(Path::new(&one), &["-c", "user.name=a", "-c", "user.email=a@b", "commit", "-q", "--allow-empty", "-m", "x"]);
        let linked = b.t.path.join("linked");
        b.git(Path::new(&one), &["worktree", "add", "-q", &linked.to_string_lossy()]);
        let mut w = Workspace { id: "W1".into(), name: "Kunde Ä/1".into(), repos: vec![one.clone(), odd.clone()], ..Default::default() };
        let who = Who::Workspace("W1".into());
        save(&b.place(), &who, &set(&[(EMAIL, "me@customer.example")]), std::slice::from_ref(&w)).unwrap();
        // A server added later still doesn't beat it.
        save(&b.place(), &server("github.com"), &set(&[(EMAIL, "changed@home.example")]), std::slice::from_ref(&w)).unwrap();
        for (r, email) in [(one.as_str(), "me@customer.example"), (&linked.to_string_lossy(), "me@customer.example"), (&odd, "me@customer.example"), (&two, "changed@home.example")] {
            assert_eq!(b.has(r, EMAIL), email, "{r}");
        }
        // Nothing in the repositories themselves.
        assert_eq!(b.git(Path::new(&one), &["config", "--local", "--get", EMAIL]), "");
        assert_eq!(of_workspace(&b.place(), "W1").text(EMAIL), "me@customer.example");

        w.repos = vec![two.clone()];
        apply(&b.place(), std::slice::from_ref(&w)).unwrap();
        assert_eq!((b.has(&one, EMAIL).as_str(), b.has(&two, EMAIL).as_str()), ("changed@home.example", "me@customer.example"));
        // No repositories: kept for the next ones.
        w.repos = vec![];
        apply(&b.place(), std::slice::from_ref(&w)).unwrap();
        assert_eq!(b.has(&two, EMAIL), "changed@home.example");
        assert_eq!(of_workspace(&b.place(), "W1").text(EMAIL), "me@customer.example");
        // The workspace is deleted: everything as before.
        apply(&b.place(), &[]).unwrap();
        assert_eq!(b.text(), BY_HAND);
        assert_eq!(std::fs::read_dir(b.place().dir).unwrap().count(), 0);
    }

    #[test]
    fn a_repository_in_two_workspaces_belongs_to_the_first() {
        let b = Box::new("");
        let r = b.repo("r", "");
        let w = |id: &str| Workspace { id: id.into(), name: "Same".into(), repos: vec![r.clone()], ..Default::default() };
        let all = [w("1"), w("2")];
        for (id, email) in [("1", "one@x.example"), ("2", "two@x.example")] {
            save(&b.place(), &Who::Workspace(id.into()), &set(&[(EMAIL, email)]), &all).unwrap();
        }
        assert_eq!(b.has(&r, EMAIL), "one@x.example");
    }

    /// git writes a new section at the end of the file, where it would win.
    #[test]
    fn a_general_setting_doesnt_beat_the_exceptions() {
        let b = by_hand();
        let w = [Workspace { id: "W".into(), name: "W".into(), repos: vec![b.repo("customer", "")], ..Default::default() }];
        save(&b.place(), &server("github.com"), &set(&[(PULL_REBASE, "false")]), &w).unwrap();
        save(&b.place(), &Who::Workspace("W".into()), &set(&[(PULL_REBASE, "false")]), &w).unwrap();
        write_general(&b.place(), PULL_REBASE, "true").unwrap();
        let (hub, work) = (b.repo("hub", "git@github.com:a/b.git"), b.repo("work", "git@git.example.com:a/b.git"));
        assert_eq!([&hub, &work, &w[0].repos[0]].map(|r| b.has(r, PULL_REBASE)), ["false", "true", "false"]);
        assert_eq!(b.has(&work, EMAIL), "sam@work.example");
        // Nothing got lost on the way.
        let (mut before, mut after) = (git_config::parse(""), git_config::read(Scope::File(&b.main)).unwrap());
        before.entries = git_config::read(Scope::File(&by_hand().main)).unwrap().entries;
        after.entries.retain(|e| !same_key(&e.key, PULL_REBASE) && !is_link(&b.place(), e));
        let sorted = |c: &Config| {
            let mut all: Vec<String> = c.entries.iter().map(|e| format!("{e:?}")).collect();
            all.sort();
            all
        };
        assert_eq!(sorted(&before), sorted(&after));
        // And nothing moves when it needn't.
        let text = b.text();
        write_general(&b.place(), git_config::DIFF_TOOL, "opendiff").unwrap();
        assert_eq!(b.text(), text.replace("meld", "opendiff"));
    }

    #[test]
    fn file_names_are_plain() {
        for (name, file) in [("Kunde Ä/1", "kunde-ä-1"), ("git.example.com", "git.example.com"), ("../..", "for-"), ("Exceptions", "for-exceptions"), ("", "for-")] {
            assert_eq!(file_name(name), file, "{name:?}");
        }
    }
}
