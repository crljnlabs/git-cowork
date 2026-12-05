//! External.swift for Linux: a terminal or an editor in the repository.
//! The Mac app lets the user pick both in Settings; until Settings exist
//! here, $TERMINAL / $GIT_COWORK_EDITOR win, then the first one installed.

use std::path::Path;
use std::process::{Command, Stdio};

fn in_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|d| d.join(name).is_file()))
        .unwrap_or(false)
}

fn spawn(mut c: Command, dir: &Path) -> Result<(), String> {
    c.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Terminals and how each is told the folder (most just take the working directory).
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

/// The terminal that `open_terminal` would use, for the button's tooltip.
pub fn terminal_name() -> Option<String> {
    if let Ok(t) = std::env::var("TERMINAL")
        && !t.is_empty()
    {
        return Some(t);
    }
    TERMINALS.iter().find(|(n, _)| in_path(n)).map(|(n, _)| n.to_string())
}

pub fn open_terminal(dir: &Path) -> Result<(), String> {
    if let Ok(t) = std::env::var("TERMINAL")
        && !t.is_empty()
    {
        return spawn(Command::new(t), dir);
    }
    let (name, flags) = TERMINALS.iter().find(|(n, _)| in_path(n)).ok_or("No terminal found. Set $TERMINAL.")?;
    let mut c = Command::new(name);
    if !flags.is_empty() {
        c.args(*flags).arg(dir);
    }
    spawn(c, dir)
}

const EDITORS: &[&str] = &["zed", "zeditor", "code", "codium", "cursor", "subl", "kate", "gnome-text-editor", "gedit", "mousepad"];

pub fn editor_name() -> Option<String> {
    if let Ok(e) = std::env::var("GIT_COWORK_EDITOR")
        && !e.is_empty()
    {
        return Some(e);
    }
    EDITORS.iter().find(|n| in_path(n)).map(|n| n.to_string())
}

/// Opens `path` (the repository, or a file in it) in the editor; without
/// one, in the default app via xdg-open.
pub fn open_editor(dir: &Path, path: &Path) -> Result<(), String> {
    let mut c = match editor_name() {
        Some(e) => Command::new(e),
        None => Command::new("xdg-open"),
    };
    c.arg(path);
    spawn(c, dir)
}

/// xdg-open: a folder in the file manager, a link in the browser.
pub fn open(target: &str) -> Result<(), String> {
    let mut c = Command::new("xdg-open");
    c.arg(target);
    spawn(c, Path::new("/"))
}
