//! `git cowork open [PATH]`: starts the app on a repository. Linux and
//! Windows (on the Mac the app opens from the Finder or Dock). There is one command on
//! PATH, `git-cowork`; the app binary lives in `/usr/lib/git-cowork/`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Where the app binary is, for the CLI at `exe`:
/// 1. `GIT_COWORK_APP`, if set;
/// 2. `<prefix>/lib/git-cowork/git-cowork` next to `<prefix>/bin` (the package);
/// 3. `git-cowork` in the same folder (a cargo build, where the CLI is
///    `git-cowork-cli`), unless that is the CLI itself.
///
/// `suffix` is the platform's ending for programs: ".exe" on Windows.
pub fn app_binary(exe: &Path, env: Option<OsString>, suffix: &str, is_file: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    if let Some(p) = env.filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let dir = exe.parent()?;
    let packaged = dir.parent().map(|prefix| prefix.join(format!("lib/git-cowork/git-cowork{suffix}")));
    if let Some(p) = packaged.filter(|p| is_file(p)) {
        return Some(p);
    }
    let sibling = dir.join(format!("git-cowork{suffix}"));
    (sibling != exe && is_file(&sibling)).then_some(sibling)
}

/// Starts the app on `path` and returns without waiting for it.
pub fn open(path: &Path) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.canonicalize().unwrap_or(exe);
    let app = app_binary(&exe, std::env::var_os("GIT_COWORK_APP"), std::env::consts::EXE_SUFFIX, |p| p.is_file()).ok_or("the git-cowork app isn't installed")?;
    let target = path.canonicalize().map_err(|_| format!("{} doesn't exist", path.display()))?;
    // From a subfolder: the whole repository.
    let top = git_cowork_core::run::text(&target, &["rev-parse", "--show-toplevel"]).trim().to_string();
    let target = if top.is_empty() { target } else { PathBuf::from(top) };
    let mut c = Command::new(&app);
    c.arg(&target).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Its own process group: closing the terminal doesn't end the app.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP: no console of its own,
    // and the terminal's Ctrl+C doesn't reach it.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0000_0008 | 0x0000_0200);
    c.spawn()
        .map(|_| ())
        .map_err(|e| format!("couldn't start {}: {e}", app.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_app() {
        let files = ["/usr/lib/git-cowork/git-cowork", "/usr/bin/git-cowork", "/w/target/release/git-cowork", "/w/target/release/git-cowork-cli"];
        let is = |p: &Path| files.iter().any(|f| Path::new(f) == p);
        // The package: the CLI is /usr/bin/git-cowork, never itself.
        assert_eq!(app_binary(Path::new("/usr/bin/git-cowork"), None, "", is), Some(PathBuf::from("/usr/lib/git-cowork/git-cowork")));
        // A cargo build.
        assert_eq!(app_binary(Path::new("/w/target/release/git-cowork-cli"), None, "", is), Some(PathBuf::from("/w/target/release/git-cowork")));
        // Nothing installed next to it.
        assert_eq!(app_binary(Path::new("/opt/x/git-cowork"), None, "", is), None);
        assert_eq!(app_binary(Path::new("/usr/bin/git-cowork"), Some("/a/app".into()), "", is), Some(PathBuf::from("/a/app")));
        // A cargo build on Windows: both end in .exe.
        let win = ["/w/target/release/git-cowork.exe", "/w/target/release/git-cowork-cli.exe"];
        let is_win = |p: &Path| win.iter().any(|f| Path::new(f) == p);
        assert_eq!(app_binary(Path::new("/w/target/release/git-cowork-cli.exe"), None, ".exe", is_win), Some(PathBuf::from("/w/target/release/git-cowork.exe")));
        assert_eq!(app_binary(Path::new("/w/target/release/git-cowork.exe"), None, ".exe", is_win), None);
    }
}
