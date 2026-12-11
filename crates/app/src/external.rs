//! External.swift for Linux, Windows and macOS: a terminal or an editor in
//! the repository. Settings › Apps wins, then $TERMINAL / $GIT_COWORK_EDITOR,
//! then the first one installed. On macOS a name that isn't a program on
//! PATH is an app ("Terminal", "Visual Studio Code") or a bundle id, opened
//! with `open -a` / `open -b` like the Mac app's External.open(app:path:);
//! Terminal.app is the default terminal there.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The program `name` on PATH. On Windows also with the endings PATHEXT
/// lists (`code` is `code.cmd` there).
fn resolve(name: &str) -> Option<PathBuf> {
    let endings: Vec<String> = if cfg!(windows) {
        let ext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
        std::iter::once(String::new()).chain(ext.split(';').filter(|e| !e.is_empty()).map(str::to_lowercase)).collect()
    } else {
        vec![String::new()]
    };
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).find_map(|d| endings.iter().map(|e| d.join(format!("{name}{e}"))).find(|p| p.is_file()))
}

fn in_path(name: &str) -> bool {
    resolve(name).is_some()
}

/// A program by name, found the way `resolve` finds it.
fn program(name: &str) -> Command {
    git_cowork_core::run::program(resolve(name).map(PathBuf::into_os_string).unwrap_or_else(|| name.into()))
}

fn spawn(mut c: Command, dir: &Path) -> Result<(), String> {
    c.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// A terminal: on Windows a console program that needs a console of its
/// own (CREATE_NEW_CONSOLE) and its input; elsewhere like any app.
fn spawn_terminal(name: &str, dir: &Path, args: &[&std::ffi::OsStr]) -> Result<(), String> {
    #[cfg(windows)]
    {
        let mut c = Command::new(resolve(name).map(PathBuf::into_os_string).unwrap_or_else(|| name.into()));
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0000_0010);
        c.args(args).current_dir(dir);
        c.spawn().map(|_| ()).map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let mut c = Command::new(name);
        c.args(args);
        spawn(c, dir)
    }
}

/// macOS: the app `app` (a name, "X.app", or a bundle id like
/// "com.mitchellh.ghostty") opens `path`. Fails when macOS knows no such app.
#[cfg(target_os = "macos")]
fn open_with_app(app: &str, path: &Path) -> Result<(), String> {
    let app = app.trim();
    let bundle_id = !app.contains(' ') && !app.ends_with(".app") && app.matches('.').count() >= 2;
    let out = git_cowork_core::run::program("open")
        .arg(if bundle_id { "-b" } else { "-a" })
        .arg(app)
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

/// macOS: the folders External.applicationURL looks in for apps.
#[cfg(target_os = "macos")]
fn mac_app_dirs() -> Vec<PathBuf> {
    let home = git_cowork_core::dirs::home().map(|h| h.join("Applications"));
    ["/Applications", "/Applications/Utilities", "/System/Applications", "/System/Applications/Utilities"].into_iter().map(PathBuf::from).chain(home).collect()
}

/// macOS: "<name>.app" in one of those folders.
#[cfg(target_os = "macos")]
fn mac_app_installed(name: &str) -> bool {
    let file = if name.ends_with(".app") { name.to_string() } else { format!("{name}.app") };
    mac_app_dirs().iter().any(|d| d.join(&file).exists())
}

/// macOS: editors known by how they're built rather than by name: VS Code
/// and every build of it (VSCodium, Cursor, a team's own fork) has
/// Resources/app/product.json, a JetBrains IDE Resources/product-info.json.
/// Looks in the app folders and one folder below (JetBrains Toolbox's).
#[cfg(target_os = "macos")]
fn mac_editor_family_apps() -> Vec<String> {
    let is_editor = |app: &Path| {
        let res = app.join("Contents/Resources");
        res.join("app/product.json").is_file() || res.join("product-info.json").is_file()
    };
    let apps_in = |dir: &Path| -> Vec<PathBuf> { std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default() };
    let mut found = Vec::new();
    for dir in mac_app_dirs() {
        for entry in apps_in(&dir) {
            let apps = if entry.extension().is_some_and(|e| e == "app") { vec![entry] } else if entry.is_dir() { apps_in(&entry) } else { Vec::new() };
            for app in apps.into_iter().filter(|a| a.extension().is_some_and(|e| e == "app") && is_editor(a)) {
                if let Some(name) = app.file_stem().map(|n| n.to_string_lossy().into_owned()) {
                    found.push(name);
                }
            }
        }
    }
    found.sort_by_key(|n| n.to_lowercase());
    found
}

/// The Mac app's default terminal (Prefs.terminalApp).
#[cfg(target_os = "macos")]
const MAC_TERMINAL: &str = "Terminal";

/// Editor apps on macOS when none is on PATH, the Mac app's default first
/// (Prefs.editorApp).
#[cfg(target_os = "macos")]
const MAC_EDITORS: &[&str] = &["Visual Studio Code", "Zed", "Cursor", "Sublime Text"];

/// More editor apps that open a folder, for Settings › Apps to suggest
/// when installed (not picked on their own: the default stays MAC_EDITORS).
#[cfg(target_os = "macos")]
const MAC_MORE_EDITORS: &[&str] = &[
    "VSCodium",
    "Windsurf",
    "Nova",
    "BBEdit",
    "TextMate",
    "CotEditor",
    "MacVim",
    "Fleet",
    "IntelliJ IDEA",
    "IntelliJ IDEA CE",
    "WebStorm",
    "PyCharm",
    "PyCharm CE",
    "RustRover",
    "GoLand",
    "CLion",
    "PhpStorm",
    "Android Studio",
    "Xcode",
];

/// Terminal apps that open a new window in the folder `open -a` hands
/// them, for Settings › Apps to suggest when installed.
#[cfg(target_os = "macos")]
const MAC_TERMINALS: &[&str] = &["Terminal", "iTerm", "Ghostty", "Warp", "WezTerm", "kitty", "Hyper"];

/// Terminals and how each is told the folder (most just take the working directory).
#[cfg(windows)]
const TERMINALS: &[(&str, &[&str])] = &[("wt", &["-d"]), ("pwsh", &[]), ("powershell", &[]), ("cmd", &[])];
#[cfg(not(windows))]
const TERMINALS: &[(&str, &[&str])] = &[
    ("ptyxis", &["--new-window", "--working-directory"]),
    ("kgx", &["--working-directory"]),
    ("gnome-terminal", &["--working-directory"]),
    ("konsole", &["--workdir"]),
    ("xfce4-terminal", &["--working-directory"]),
    ("ghostty", &[]),
    ("kitty", &[]),
    ("alacritty", &["--working-directory"]),
    ("foot", &[]),
    ("wezterm", &["start", "--cwd"]),
    ("tilix", &["--working-directory"]),
    ("xterm", &[]),
];

/// The terminals installed here, as Settings › Apps can name them: apps on
/// macOS, else programs on PATH.
pub fn installed_terminals() -> Vec<String> {
    #[cfg(target_os = "macos")]
    return MAC_TERMINALS.iter().filter(|n| mac_app_installed(n)).map(|n| n.to_string()).collect();
    #[cfg(not(target_os = "macos"))]
    TERMINALS.iter().filter(|(n, _)| in_path(n)).map(|(n, _)| n.to_string()).collect()
}

/// The first terminal installed (what an empty setting means).
pub fn installed_terminal() -> Option<String> {
    #[cfg(target_os = "macos")]
    return Some(MAC_TERMINAL.to_string());
    #[cfg(not(target_os = "macos"))]
    TERMINALS.iter().find(|(n, _)| in_path(n)).map(|(n, _)| n.to_string())
}

/// The terminal that `open_terminal` would use, for the button's tooltip.
pub fn terminal_name() -> Option<String> {
    let set = git_cowork_core::settings::current().terminal;
    if !set.trim().is_empty() {
        return Some(set.trim().to_string());
    }
    if let Ok(t) = std::env::var("TERMINAL")
        && !t.is_empty()
    {
        return Some(t);
    }
    installed_terminal()
}

pub fn open_terminal(dir: &Path) -> Result<(), String> {
    let set = git_cowork_core::settings::current().terminal;
    if !set.trim().is_empty() {
        // A known terminal is told the folder its own way; any other starts in it.
        let name = set.trim();
        #[cfg(target_os = "macos")]
        if !in_path(name) {
            return open_with_app(name, dir);
        }
        let flags = TERMINALS.iter().find(|(n, _)| *n == name).map(|(_, f)| *f).unwrap_or(&[]);
        return spawn_terminal(name, dir, &with_dir(flags, dir));
    }
    if let Ok(t) = std::env::var("TERMINAL")
        && !t.is_empty()
    {
        return spawn_terminal(&t, dir, &[]);
    }
    #[cfg(target_os = "macos")]
    {
        open_with_app(MAC_TERMINAL, dir)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let (name, flags) = TERMINALS.iter().find(|(n, _)| in_path(n)).ok_or(git_cowork_core::i18n::tr("No terminal found. Set $TERMINAL."))?;
        spawn_terminal(name, dir, &with_dir(flags, dir))
    }
}

/// A terminal's flags followed by the folder, or nothing when it takes the
/// working directory.
fn with_dir<'a>(flags: &'a [&'a str], dir: &'a Path) -> Vec<&'a std::ffi::OsStr> {
    if flags.is_empty() {
        return Vec::new();
    }
    flags.iter().map(std::ffi::OsStr::new).chain(std::iter::once(dir.as_os_str())).collect()
}

#[cfg(windows)]
pub const EDITORS: &[&str] = &["zed", "code", "codium", "cursor", "subl"];
#[cfg(not(windows))]
pub const EDITORS: &[&str] = &["zed", "zeditor", "code", "codium", "cursor", "subl", "kate", "gnome-text-editor", "gedit", "mousepad"];

pub fn editor_name() -> Option<String> {
    let set = git_cowork_core::settings::current().editor;
    if !set.trim().is_empty() {
        return Some(set.trim().to_string());
    }
    if let Ok(e) = std::env::var("GIT_COWORK_EDITOR")
        && !e.is_empty()
    {
        return Some(e);
    }
    installed_editor()
}

/// The editors installed here, as Settings › Apps can name them: programs
/// on PATH, on macOS also editor apps, the known ones first.
pub fn installed_editors() -> Vec<String> {
    #[allow(unused_mut)]
    let mut found: Vec<String> = EDITORS.iter().filter(|n| in_path(n)).map(|n| n.to_string()).collect();
    #[cfg(target_os = "macos")]
    {
        found.extend(MAC_EDITORS.iter().chain(MAC_MORE_EDITORS).filter(|n| mac_app_installed(n)).map(|n| n.to_string()));
        for name in mac_editor_family_apps() {
            if !found.iter().any(|f| f.eq_ignore_ascii_case(&name)) {
                found.push(name);
            }
        }
    }
    found
}

/// The first editor installed (what an empty setting means): a program on
/// PATH, on macOS else an editor app.
pub fn installed_editor() -> Option<String> {
    let on_path = EDITORS.iter().find(|n| in_path(n)).map(|n| n.to_string());
    #[cfg(target_os = "macos")]
    let on_path = on_path.or_else(|| MAC_EDITORS.iter().find(|n| mac_app_installed(n)).map(|n| n.to_string()));
    on_path
}

/// Opens `path` (the repository, or a file in it) in the editor; without
/// one, in the default app (`open`).
pub fn open_editor(dir: &Path, path: &Path) -> Result<(), String> {
    match editor_name() {
        #[cfg(target_os = "macos")]
        Some(e) if !in_path(&e) => open_with_app(&e, path),
        Some(e) => {
            let mut c = program(&e);
            c.arg(path);
            spawn(c, dir)
        }
        None => open(&path.to_string_lossy()),
    }
}

/// A text file (the git config) in the editor; without one, on macOS in
/// the default text editor (`open -t`: a dotfile has no app of its own),
/// elsewhere in the file's default app.
pub fn open_text_file(path: &Path) -> Result<(), String> {
    let dir = path.parent().unwrap_or(Path::new("/"));
    if editor_name().is_some() {
        return open_editor(dir, path);
    }
    #[cfg(target_os = "macos")]
    {
        let mut c = program("open");
        c.arg("-t").arg(path);
        spawn(c, dir)
    }
    #[cfg(not(target_os = "macos"))]
    open(&path.to_string_lossy())
}

/// A folder in the file manager, a link in the browser, a file in its app:
/// xdg-open, on macOS `open`, on Windows the shell's own handler.
pub fn open(target: &str) -> Result<(), String> {
    if cfg!(windows) {
        // git gives Windows paths with "/" (C:/Users/…); Explorer only takes
        // "\" and opens its home folder otherwise.
        let local;
        let target = if target.contains("://") || target.starts_with("mailto:") {
            target
        } else {
            local = target.replace('/', "\\");
            local.as_str()
        };
        let mut c = if Path::new(target).is_dir() {
            let mut c = git_cowork_core::run::program("explorer");
            c.arg(target);
            c
        } else {
            let mut c = git_cowork_core::run::program("rundll32");
            c.args(["url.dll,FileProtocolHandler", target]);
            c
        };
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        return c.spawn().map(|_| ()).map_err(|e| e.to_string());
    }
    let mut c = program(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
    c.arg(target);
    spawn(c, Path::new("/"))
}
