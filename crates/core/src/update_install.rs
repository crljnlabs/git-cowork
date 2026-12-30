//! Installing an update from inside the app: Updater.install of the former
//! Swift app, for every way git-cowork can have been installed. The app is
//! replaced by whatever put it there (Homebrew, install.sh, apt, dnf, pacman,
//! the Windows setup), so there is never a second copy, then starts again.
//!
//! Downloads come from the release over https and are checked against its
//! .sha256 before anything runs.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};

use crate::i18n::{tr, trf};
use crate::semantic_version::SemanticVersion;
use crate::update_check::{Install, REPOSITORY, Shell, System, UpdateWay, asset};

/// What installs the update for this copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installer {
    /// A line for bash: `brew install …` or `curl … | bash`.
    Line(String),
    /// The Windows setup; for everyone on the computer it asks for an administrator.
    Setup { all_users: bool },
    /// The system's package manager, which asks for the password.
    Deb,
    Rpm,
    Pacman,
    /// This AppImage is replaced by the new one.
    AppImage(PathBuf),
}

/// The packages a Linux file can belong to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Dpkg,
    Rpm,
    Pacman,
}

/// How this copy can update itself, or None where only a person can (a
/// .zip, a copy built from source). `owner` is the package manager the
/// program belongs to, `appimage` the running AppImage, and `has_uninstaller`
/// whether the Windows setup put it there.
pub fn installer(way: &UpdateWay, i: &Install, owner: Option<Owner>, appimage: Option<PathBuf>, has_uninstaller: bool) -> Option<Installer> {
    match way {
        UpdateWay::Command(Shell::PowerShell, _) => Some(Installer::Setup { all_users: false }),
        UpdateWay::Command(_, line) => Some(Installer::Line(line.clone())),
        UpdateWay::Development => None,
        UpdateWay::Download => match i.system {
            System::Linux => match (appimage, owner) {
                (Some(file), _) => Some(Installer::AppImage(file)),
                (None, Some(Owner::Dpkg)) => Some(Installer::Deb),
                (None, Some(Owner::Rpm)) => Some(Installer::Rpm),
                (None, Some(Owner::Pacman)) => Some(Installer::Pacman),
                (None, None) => None,
            },
            System::Windows if has_uninstaller => Some(Installer::Setup { all_users: true }),
            _ => None,
        },
    }
}

/// The release file `installer` needs; a release without it isn't offered.
pub fn file(installer: Option<&Installer>, system: System, v: &SemanticVersion) -> String {
    match installer {
        Some(Installer::Deb) => format!("git-cowork_{v}_amd64.deb"),
        Some(Installer::Rpm) => format!("git-cowork-{v}-1.x86_64.rpm"),
        Some(Installer::Pacman) => format!("git-cowork-{}-1-x86_64.pkg.tar.zst", v.to_string().replace('-', "_")),
        Some(Installer::AppImage(_)) => format!("git-cowork-{v}-x86_64.AppImage"),
        _ => asset(system, v),
    }
}

/// The package manager `exe` belongs to, as the package named git-cowork
/// (git-cowork-git is built by its user, not from a release).
pub fn owner(exe: &Path) -> Option<Owner> {
    let says = |program: &str, args: &[&str]| {
        let out = Command::new(program).args(args).arg(exe).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    if says("pacman", &["-Qqo"]).is_some_and(|n| n == "git-cowork") {
        Some(Owner::Pacman)
    } else if says("dpkg-query", &["-S"]).is_some_and(|n| n.starts_with("git-cowork:")) {
        Some(Owner::Dpkg)
    } else if says("rpm", &["-qf", "--queryformat", "%{NAME}"]).is_some_and(|n| n == "git-cowork") {
        Some(Owner::Rpm)
    } else {
        None
    }
}

/// What the app does once the update is there and it has quit.
#[derive(Debug)]
pub enum Next {
    Restart,
    /// Windows can't replace a running program: the setup runs after the quit.
    RunSetup { setup: PathBuf, all_users: bool },
}

/// Downloads and installs `version`. Takes as long as the download, and as
/// the person needs for a password; not for the UI's thread.
pub fn install(installer: &Installer, system: System, version: &SemanticVersion) -> Result<Next, String> {
    if let Installer::Line(line) = installer {
        let mut c = Command::new("bash");
        // pipefail: a failed download is a failure, not an empty script.
        c.args(["-c", &format!("set -o pipefail; {line}")]).env("GIT_COWORK_VERSION", version.to_string());
        // An app started from the Dock doesn't have Homebrew on its PATH.
        let path = std::env::var("PATH").unwrap_or_default();
        c.env("PATH", format!("/opt/homebrew/bin:/usr/local/bin:{path}"));
        run(c)?;
        return Ok(Next::Restart);
    }
    let work = Work::new()?;
    let name = file(Some(installer), system, version);
    let got = work.0.join(&name);
    download(version, &name, &got)?;
    let as_root = |program: &str, args: &[&str]| {
        let mut c = Command::new("pkexec");
        c.arg(program).args(args).arg(&got);
        run(c)
    };
    match installer {
        Installer::Deb => as_root("apt-get", &["install", "-y"])?,
        Installer::Rpm if Path::new("/usr/bin/zypper").exists() => as_root("zypper", &["--non-interactive", "install", "--allow-unsigned-rpm"])?,
        Installer::Rpm => as_root("dnf", &["install", "-y"])?,
        Installer::Pacman => as_root("pacman", &["-U", "--noconfirm"])?,
        Installer::AppImage(old) => replace(&got, old).map_err(|e| format!("{}: {e}", old.display()))?,
        Installer::Setup { all_users } => {
            // Stays until the setup has run (`after_quit`).
            std::mem::forget(work);
            return Ok(Next::RunSetup { setup: got, all_users: *all_users });
        }
        Installer::Line(_) => {}
    }
    Ok(Next::Restart)
}

/// Starts the helper that waits until this process is gone, runs the setup
/// if there is one, and starts git-cowork again. The app quits right after.
pub fn after_quit(next: &Next, start: &Path) -> Result<(), String> {
    let mut c;
    if cfg!(windows) {
        // The values go through the environment, so no path has to be quoted.
        let script = "$p = Get-Process -Id $env:GIT_COWORK_WAIT -ErrorAction SilentlyContinue; if ($p) { [void]$p.WaitForExit(60000) }; \
             if ($env:GIT_COWORK_SETUP) { \
             Start-Process $env:GIT_COWORK_SETUP -Wait -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/CLOSEAPPLICATIONS',$env:GIT_COWORK_FOR; \
             Remove-Item -Recurse -Force (Split-Path $env:GIT_COWORK_SETUP) -ErrorAction SilentlyContinue }; \
             Start-Process $env:GIT_COWORK_START";
        c = Command::new("powershell");
        c.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script]);
        c.env("GIT_COWORK_WAIT", std::process::id().to_string()).env("GIT_COWORK_START", start);
        if let Next::RunSetup { setup, all_users } = next {
            c.env("GIT_COWORK_SETUP", setup).env("GIT_COWORK_FOR", if *all_users { "/ALLUSERS" } else { "/CURRENTUSER" });
        }
    } else {
        // Its input ends when this process does, whoever looks after it.
        let run = if cfg!(target_os = "macos") { "open \"$1\"" } else { "exec \"$1\" </dev/null" };
        c = Command::new("sh");
        c.args(["-c", &format!("cat >/dev/null; {run}"), "sh"]).arg(start);
    }
    // Not ended together with this process.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000 | 0x0000_0200);
    let mut helper = c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    // Open until this process ends.
    std::mem::forget(helper.stdin.take());
    Ok(())
}

/// What to start after the update: the AppImage, the .app, or the program.
/// A replaced program's own path reads "… (deleted)" on Linux, so this is
/// asked before installing.
pub fn start_path(exe: &Path, appimage: Option<&Path>) -> PathBuf {
    if let Some(a) = appimage {
        return a.to_path_buf();
    }
    let app = exe.ancestors().find(|a| a.extension().is_some_and(|e| e == "app"));
    app.filter(|_| cfg!(target_os = "macos")).unwrap_or(exe).to_path_buf()
}

/// A folder only this user can read, removed again.
struct Work(PathBuf);

impl Work {
    fn new() -> Result<Self, String> {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("git-cowork-update-{}-{stamp}", std::process::id()));
        #[allow(unused_mut)]
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        // Fails if it is there already: nobody else can have prepared it.
        b.create(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Self(dir))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn download(version: &SemanticVersion, name: &str, to: &Path) -> Result<(), String> {
    let url = format!("https://github.com/{REPOSITORY}/releases/download/v{version}/{name}");
    let sum = to.with_file_name("sha256");
    for (from, to) in [(url.clone(), to), (format!("{url}.sha256"), sum.as_path())] {
        let mut c = Command::new("curl");
        // GitHub redirects to where its files are, https as well.
        c.args(["-q", "-fsSL", "--proto", "=https", "--proto-redir", "=https", "--retry", "2", "--connect-timeout", "20", "-o"]).arg(to).arg(from);
        run(c)?;
    }
    check(to, &std::fs::read_to_string(&sum).map_err(|e| e.to_string())?)
}

/// Whether `file` has the checksum that `sums` ("<sha256>  <name>") starts with.
fn check(file: &Path, sums: &str) -> Result<(), String> {
    let mut hash = Sha256::new();
    let mut f = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let mut part = vec![0; 1 << 16];
    loop {
        match f.read(&mut part).map_err(|e| e.to_string())? {
            0 => break,
            n => hash.update(&part[..n]),
        }
    }
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    match sums.split_whitespace().next() {
        Some(want) if want.eq_ignore_ascii_case(&got) => Ok(()),
        _ => Err(tr("The download is damaged. Try again.").into()),
    }
}

/// Puts `new` in the place of `old`: copied next to it, then renamed, so
/// there is a whole file at every moment.
fn replace(new: &Path, old: &Path) -> std::io::Result<()> {
    let mut name = old.file_name().unwrap_or_default().to_os_string();
    name.push(".new");
    let beside = old.with_file_name(name);
    std::fs::copy(new, &beside)?;
    let done = std::fs::metadata(old).and_then(|m| std::fs::set_permissions(&beside, m.permissions())).and_then(|()| std::fs::rename(&beside, old));
    if done.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    done
}

/// Runs `c` to its end; an error is the last thing it said.
fn run(mut c: Command) -> Result<(), String> {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    let program = c.get_program().to_string_lossy().into_owned();
    let out = c.stdin(Stdio::null()).output().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    // pkexec: 126 when the password dialog was closed.
    if program == "pkexec" && out.status.code() == Some(126) {
        return Err(tr("The update was cancelled.").into());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let last = said.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or(&program).to_string();
    Err(trf("The update didn't install: %@", &[&last]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update_check::update_way;

    fn of(system: System, exe: &str, owner: Option<Owner>, appimage: Option<&str>, uninstaller: bool) -> Option<Installer> {
        let i = Install { system, exe, home: Some("/home/ann"), local_app_data: Some(r"C:\Users\ann\AppData\Local"), appimage: appimage.is_some(), homebrew: true };
        installer(&update_way(&i), &i, owner, appimage.map(PathBuf::from), uninstaller)
    }

    #[test]
    fn each_copy_is_updated_by_what_installed_it() {
        let usr = "/usr/lib/git-cowork/git-cowork";
        assert_eq!(of(System::Linux, usr, Some(Owner::Dpkg), None, false), Some(Installer::Deb));
        assert_eq!(of(System::Linux, usr, Some(Owner::Rpm), None, false), Some(Installer::Rpm));
        assert_eq!(of(System::Linux, usr, Some(Owner::Pacman), None, false), Some(Installer::Pacman));
        assert_eq!(of(System::Linux, usr, None, None, false), None);
        assert_eq!(of(System::Linux, "/tmp/.mount_x/usr/lib/git-cowork/git-cowork", None, Some("/home/ann/g.AppImage"), false), Some(Installer::AppImage("/home/ann/g.AppImage".into())));
        assert!(matches!(of(System::Linux, "/home/ann/.local/lib/git-cowork/git-cowork", None, None, false), Some(Installer::Line(l)) if l.starts_with("curl ")));
        assert_eq!(of(System::Linux, "/home/ann/git-cowork/target/release/git-cowork", None, None, false), None);
        assert!(matches!(of(System::MacOS, "/Applications/git-cowork.app/Contents/MacOS/git-cowork", None, None, false), Some(Installer::Line(l)) if l.starts_with("brew ")));
        let own = r"C:\Users\ann\AppData\Local\Programs\git-cowork\lib\git-cowork\git-cowork.exe";
        assert_eq!(of(System::Windows, own, None, None, true), Some(Installer::Setup { all_users: false }));
        let all = r"C:\Program Files\git-cowork\lib\git-cowork\git-cowork.exe";
        assert_eq!(of(System::Windows, all, None, None, true), Some(Installer::Setup { all_users: true }));
        assert_eq!(of(System::Windows, r"D:\zip\lib\git-cowork\git-cowork.exe", None, None, false), None);
    }

    #[test]
    fn the_files_are_named_as_in_the_releases() {
        let v = SemanticVersion::new("0.1.14").unwrap();
        let name = |i: Installer| file(Some(&i), System::Linux, &v);
        assert_eq!(name(Installer::Deb), "git-cowork_0.1.14_amd64.deb");
        assert_eq!(name(Installer::Rpm), "git-cowork-0.1.14-1.x86_64.rpm");
        assert_eq!(name(Installer::Pacman), "git-cowork-0.1.14-1-x86_64.pkg.tar.zst");
        assert_eq!(name(Installer::AppImage("/x".into())), "git-cowork-0.1.14-x86_64.AppImage");
        assert_eq!(name(Installer::Line("curl".into())), "git-cowork-0.1.14-linux-x86_64.tar.gz");
    }

    #[test]
    fn a_damaged_download_is_refused_and_a_good_one_replaces_the_old_file() {
        let work = Work::new().unwrap();
        let (new, old) = (work.0.join("new"), work.0.join("old"));
        std::fs::write(&new, "abc").unwrap();
        std::fs::write(&old, "before").unwrap();
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  new\n";
        assert!(check(&new, sum).is_ok());
        assert!(check(&old, sum).is_err() && check(&new, "").is_err());
        replace(&new, &old).unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "abc");
        assert!(!work.0.join("old.new").exists());
    }

    /// Against the real release 0.1.14, in a temporary folder.
    #[test]
    #[ignore = "downloads two releases from GitHub"]
    #[cfg(target_os = "linux")]
    fn installs_a_real_release() {
        let v = SemanticVersion::new("0.1.14").unwrap();
        let work = Work::new().unwrap();
        let image = work.0.join("git-cowork.AppImage");
        std::fs::write(&image, "old").unwrap();
        assert!(matches!(install(&Installer::AppImage(image.clone()), System::Linux, &v), Ok(Next::Restart)));
        assert!(std::fs::metadata(&image).unwrap().len() > 1_000_000);

        let exe = work.0.join("lib/git-cowork/git-cowork");
        let i = Install { system: System::Linux, exe: exe.to_str().unwrap(), home: None, local_app_data: None, appimage: false, homebrew: false };
        let line = installer(&update_way(&i), &i, None, None, false).unwrap();
        assert!(matches!(install(&line, System::Linux, &v), Ok(Next::Restart)));
        assert!(exe.exists());

        let missing = SemanticVersion::new("0.0.1").unwrap();
        assert!(install(&Installer::AppImage(image), System::Linux, &missing).is_err());
        assert!(install(&line, System::Linux, &missing).is_err());
    }
}
