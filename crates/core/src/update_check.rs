//! GitHubRelease.swift, and what Updater.swift decides without a window:
//! which release is new, and how this copy gets it, picked by where the
//! running copy was installed, so the update replaces it rather than putting
//! a second copy somewhere else. `update_install` does it at a click; the
//! command stays for whoever prefers the terminal.

use crate::semantic_version::SemanticVersion;

/// Where the releases are ("owner/name" on GitHub).
pub const REPOSITORY: &str = "crljnlabs/git-cowork";

/// The Homebrew command, with the tap's full name: so Homebrew taps and
/// trusts it by itself and refreshes the tap first (a bare `brew upgrade`
/// may not see a new version for a day). `--force` replaces an app that
/// is already in /Applications but wasn't installed with Homebrew.
pub const HOMEBREW_COMMAND: &str = "brew install --cask --force crljnlabs/tap/git-cowork";

const INSTALL_SH: &str = "https://raw.githubusercontent.com/crljnlabs/git-cowork/main/install.sh";
const INSTALL_PS1: &str = "https://raw.githubusercontent.com/crljnlabs/git-cowork/main/install.ps1";

/// One release from GitHub's `GET /repos/{owner}/{repo}/releases`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubRelease {
    pub tag: String,
    pub version: SemanticVersion,
    /// The release's page; only https.
    pub page: Option<String>,
    pub notes: String,
    pub prerelease: bool,
    pub draft: bool,
    /// The names of its files.
    pub assets: Vec<String>,
}

impl GitHubRelease {
    /// GitHubRelease.parse: None unless there is a `tag_name` that's a
    /// version ("v1.2.3"). Missing notes are empty.
    pub fn parse(data: &[u8]) -> Option<Self> {
        Self::from_value(&serde_json::from_slice(data).ok()?)
    }

    fn from_value(v: &serde_json::Value) -> Option<Self> {
        let tag = v.get("tag_name")?.as_str()?.to_string();
        let version = SemanticVersion::new(&tag)?;
        let page = v.get("html_url").and_then(|u| u.as_str()).filter(|u| u.starts_with("https://")).map(str::to_string);
        let flag = |k: &str| v.get(k).and_then(|b| b.as_bool()).unwrap_or(false);
        let assets = v
            .get("assets")
            .and_then(|a| a.as_array())
            .map(|a| a.iter().filter_map(|x| x.get("name")?.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        Some(Self { tag, version, page, notes: v.get("body").and_then(|b| b.as_str()).unwrap_or("").to_string(), prerelease: flag("prerelease"), draft: flag("draft"), assets })
    }

    /// The list, newest first; entries that aren't releases are left out.
    /// None unless the answer is a JSON list.
    pub fn parse_list(data: &[u8]) -> Option<Vec<Self>> {
        let v: serde_json::Value = serde_json::from_slice(data).ok()?;
        Some(v.as_array()?.iter().filter_map(Self::from_value).collect())
    }
}

/// The systems with a build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    MacOS,
    Linux,
    Windows,
}

impl System {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            System::MacOS
        } else if cfg!(windows) {
            System::Windows
        } else {
            System::Linux
        }
    }
}

/// The file install.sh (or install.ps1) downloads for this system.
pub fn asset(system: System, version: &SemanticVersion) -> String {
    match system {
        System::MacOS => format!("git-cowork-{version}-macos-arm64.dmg"),
        System::Linux => format!("git-cowork-{version}-linux-x86_64.tar.gz"),
        System::Windows => format!("git-cowork-{version}-windows-x86_64-setup.exe"),
    }
}

/// The newest release this system can install: the first in GitHub's list
/// (newest first) that has this system's file yet. release.sh adds the
/// Mac's .dmg after the workflow made the release, and only then the
/// Homebrew cask, so a release without it isn't offered.
///
/// Pre-releases count, unlike on the Mac (Updater.check): every release
/// so far is one (packages.yml), and install.sh installs them too.
pub fn newest(releases: &[GitHubRelease], system: System) -> Option<&GitHubRelease> {
    newest_with(releases, |v| asset(system, v))
}

/// The same for a copy that needs another file, a package for example.
pub fn newest_with(releases: &[GitHubRelease], file: impl Fn(&SemanticVersion) -> String) -> Option<&GitHubRelease> {
    releases.iter().find(|r| !r.draft && r.assets.contains(&file(&r.version)))
}

/// How this copy is updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateWay {
    /// A line to paste: `brew` (Homebrew), `curl … | bash` (install.sh) or
    /// `irm … | iex` (install.ps1, in PowerShell).
    Command(Shell, String),
    /// A .deb or .rpm, an AppImage, the .zip: the new one comes from the
    /// release page, as this one did.
    Download,
    /// Built from source (cargo): no updates, like `swift run` on the Mac.
    Development,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Homebrew,
    Terminal,
    PowerShell,
}

/// Where the running copy is, for `update_way`.
pub struct Install<'a> {
    pub system: System,
    /// The running program (std::env::current_exe).
    pub exe: &'a str,
    pub home: Option<&'a str>,
    /// %LOCALAPPDATA% (Windows).
    pub local_app_data: Option<&'a str>,
    /// Started from an AppImage ($APPIMAGE is set).
    pub appimage: bool,
    /// Homebrew is installed (macOS).
    pub homebrew: bool,
}

/// Which way updates this copy, from where it is:
/// - macOS: an app in /Applications with Homebrew there: the brew line
///   (it takes over a copy installed another way); else install.sh into
///   the app's folder.
/// - Linux: install.sh's layout outside /usr (PREFIX/lib/git-cowork):
///   install.sh into that PREFIX. Packages (/usr) and AppImages: download.
/// - Windows: the setup's folder for one user (install.ps1 installs
///   there): install.ps1. Anything else (an administrator's install, the
///   .zip): download.
pub fn update_way(i: &Install) -> UpdateWay {
    // Windows paths compared with / and in lower case.
    let norm = |s: &str| if i.system == System::Windows { s.replace('\\', "/").to_lowercase() } else { s.to_string() };
    let exe = norm(i.exe);
    if exe.contains("/target/release/") || exe.contains("/target/debug/") {
        return UpdateWay::Development;
    }
    match i.system {
        System::MacOS => {
            let Some(app) = exe.strip_suffix("/Contents/MacOS/git-cowork") else { return UpdateWay::Development };
            let Some(dir) = app.strip_suffix("/git-cowork.app") else { return UpdateWay::Download };
            if dir == "/Applications" && i.homebrew {
                return UpdateWay::Command(Shell::Homebrew, HOMEBREW_COMMAND.into());
            }
            // install.sh's default is /Applications (when writable): any
            // other folder has to be named.
            UpdateWay::Command(Shell::Terminal, install_sh((dir != "/Applications").then_some(dir)))
        }
        System::Linux => {
            if i.appimage {
                return UpdateWay::Download;
            }
            let Some(prefix) = exe.strip_suffix("/lib/git-cowork/git-cowork") else { return UpdateWay::Download };
            if prefix == "/usr" || prefix.starts_with("/usr/") || prefix == "/opt" || prefix.starts_with("/opt/") {
                return UpdateWay::Download;
            }
            let default = i.home.map(|h| format!("{}/.local", h.trim_end_matches('/')));
            UpdateWay::Command(Shell::Terminal, install_sh((default.as_deref() != Some(prefix)).then_some(prefix)))
        }
        System::Windows => {
            let Some(base) = i.local_app_data else { return UpdateWay::Download };
            let setup = format!("{}/programs/git-cowork/lib/git-cowork/git-cowork.exe", norm(base).trim_end_matches('/'));
            if exe == setup {
                UpdateWay::Command(Shell::PowerShell, format!("irm {INSTALL_PS1} | iex"))
            } else {
                UpdateWay::Download
            }
        }
    }
}

/// install.sh's line, with GIT_COWORK_PREFIX when it isn't the default.
fn install_sh(prefix: Option<&str>) -> String {
    match prefix {
        None => format!("curl -fsSL {INSTALL_SH} | bash"),
        Some(p) => format!("curl -fsSL {INSTALL_SH} | GIT_COWORK_PREFIX={} bash", shell_quote(p)),
    }
}

/// A path as one shell word: as it is when it's plain, else in single quotes.
fn shell_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+~@%,:".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // GitHubReleaseTests (SharedRulesTests.swift).
    #[test]
    fn normal() {
        let r = GitHubRelease::parse(br#"{"tag_name":"v1.4.0","html_url":"https://github.com/o/r/releases/tag/v1.4.0","body":"Fixes","prerelease":false}"#).unwrap();
        assert_eq!((r.tag.as_str(), r.version.to_string()), ("v1.4.0", "1.4.0".to_string()));
        assert_eq!(r.page.as_deref(), Some("https://github.com/o/r/releases/tag/v1.4.0"));
        assert!(r.notes == "Fixes" && !r.prerelease);
    }

    #[test]
    fn prerelease() {
        let r = GitHubRelease::parse(br#"{"tag_name":"2.0.0-beta.1","prerelease":true}"#).unwrap();
        assert!(r.prerelease && r.version.prerelease == "beta.1");
    }

    #[test]
    fn missing_fields() {
        assert!(GitHubRelease::parse(br#"{"name":"x"}"#).is_none());
        assert!(GitHubRelease::parse(br#"{"tag_name":"latest"}"#).is_none());
        assert!(GitHubRelease::parse(b"not json").is_none());
        let r = GitHubRelease::parse(br#"{"tag_name":"v1.0.0","html_url":"http://insecure"}"#).unwrap();
        assert!(r.page.is_none() && r.notes.is_empty() && !r.prerelease && r.assets.is_empty());
    }

    fn release(tag: &str, assets: &[&str]) -> String {
        let names: Vec<String> = assets.iter().map(|a| format!(r#"{{"name":"{a}"}}"#)).collect();
        format!(r#"{{"tag_name":"{tag}","prerelease":true,"assets":[{}]}}"#, names.join(","))
    }

    #[test]
    fn newest_with_this_systems_file() {
        // v0.2.0 is on GitHub, but release.sh hasn't added the .dmg yet.
        let json = format!(
            "[{},{},{}]",
            release("v0.2.0", &["git-cowork-0.2.0-linux-x86_64.tar.gz", "git-cowork-0.2.0-windows-x86_64-setup.exe"]),
            release("v0.1.0", &["git-cowork-0.1.0-linux-x86_64.tar.gz", "git-cowork-0.1.0-macos-arm64.dmg"]),
            r#"{"name":"not a release"}"#
        );
        let list = GitHubRelease::parse_list(json.as_bytes()).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(newest(&list, System::Linux).unwrap().tag, "v0.2.0");
        assert_eq!(newest(&list, System::Windows).unwrap().tag, "v0.2.0");
        assert_eq!(newest(&list, System::MacOS).unwrap().tag, "v0.1.0");
        assert!(newest(&list[..1], System::MacOS).is_none());
        assert!(GitHubRelease::parse_list(br#"{"message":"Not Found"}"#).is_none());
        assert_eq!(GitHubRelease::parse_list(b"[]").unwrap(), vec![]);
    }

    fn way(system: System, exe: &str) -> UpdateWay {
        update_way(&Install { system, exe, home: Some("/home/ann"), local_app_data: Some(r"C:\Users\ann\AppData\Local"), appimage: false, homebrew: true })
    }

    fn cmd(way: UpdateWay) -> String {
        match way {
            UpdateWay::Command(_, c) => c,
            other => panic!("no command: {other:?}"),
        }
    }

    #[test]
    fn mac() {
        assert_eq!(way(System::MacOS, "/Applications/git-cowork.app/Contents/MacOS/git-cowork"), UpdateWay::Command(Shell::Homebrew, HOMEBREW_COMMAND.into()));
        let no_brew = update_way(&Install { system: System::MacOS, exe: "/Applications/git-cowork.app/Contents/MacOS/git-cowork", home: None, local_app_data: None, appimage: false, homebrew: false });
        assert_eq!(cmd(no_brew), format!("curl -fsSL {INSTALL_SH} | bash"));
        assert_eq!(cmd(way(System::MacOS, "/Users/ann/Applications/git-cowork.app/Contents/MacOS/git-cowork")), format!("curl -fsSL {INSTALL_SH} | GIT_COWORK_PREFIX=/Users/ann/Applications bash"));
        assert_eq!(cmd(way(System::MacOS, "/Users/ann/My Apps/git-cowork.app/Contents/MacOS/git-cowork")), format!("curl -fsSL {INSTALL_SH} | GIT_COWORK_PREFIX='/Users/ann/My Apps' bash"));
        // Renamed: install.sh would put a second app next to it.
        assert_eq!(way(System::MacOS, "/Applications/Git Cowork.app/Contents/MacOS/git-cowork"), UpdateWay::Download);
        assert_eq!(way(System::MacOS, "/Users/ann/src/git-cowork/target/release/git-cowork"), UpdateWay::Development);
        assert_eq!(way(System::MacOS, "/usr/local/bin/git-cowork"), UpdateWay::Development);
    }

    #[test]
    fn linux() {
        assert_eq!(way(System::Linux, "/home/ann/.local/lib/git-cowork/git-cowork"), UpdateWay::Command(Shell::Terminal, format!("curl -fsSL {INSTALL_SH} | bash")));
        assert_eq!(cmd(way(System::Linux, "/home/ann/apps/lib/git-cowork/git-cowork")), format!("curl -fsSL {INSTALL_SH} | GIT_COWORK_PREFIX=/home/ann/apps bash"));
        assert_eq!(way(System::Linux, "/usr/lib/git-cowork/git-cowork"), UpdateWay::Download);
        assert_eq!(way(System::Linux, "/usr/local/lib/git-cowork/git-cowork"), UpdateWay::Download);
        let appimage = Install { system: System::Linux, exe: "/tmp/.mount_gitcoXYZ/usr/lib/git-cowork/git-cowork", home: Some("/home/ann"), local_app_data: None, appimage: true, homebrew: false };
        assert_eq!(update_way(&appimage), UpdateWay::Download);
        assert_eq!(way(System::Linux, "/home/ann/git-cowork/target/release/git-cowork"), UpdateWay::Development);
    }

    #[test]
    fn windows() {
        assert_eq!(
            way(System::Windows, r"C:\Users\ann\AppData\Local\Programs\git-cowork\lib\git-cowork\git-cowork.exe"),
            UpdateWay::Command(Shell::PowerShell, format!("irm {INSTALL_PS1} | iex"))
        );
        assert_eq!(way(System::Windows, r"C:\Program Files\git-cowork\lib\git-cowork\git-cowork.exe"), UpdateWay::Download);
        assert_eq!(way(System::Windows, r"D:\tools\git-cowork-0.1.0-windows-x86_64\lib\git-cowork\git-cowork.exe"), UpdateWay::Download);
        assert_eq!(way(System::Windows, r"C:\src\git-cowork\target\release\git-cowork.exe"), UpdateWay::Development);
    }

    #[test]
    fn assets_match_the_packaging_scripts() {
        let v = SemanticVersion::new("0.1.0").unwrap();
        assert_eq!(asset(System::MacOS, &v), "git-cowork-0.1.0-macos-arm64.dmg");
        assert_eq!(asset(System::Linux, &v), "git-cowork-0.1.0-linux-x86_64.tar.gz");
        assert_eq!(asset(System::Windows, &v), "git-cowork-0.1.0-windows-x86_64-setup.exe");
    }
}
