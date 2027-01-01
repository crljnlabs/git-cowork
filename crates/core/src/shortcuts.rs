//! Keyboard shortcuts as each platform has them. The code writes them the
//! Linux way: GPUI bindings like "ctrl-alt-s", labels like "Ctrl+Alt+S"
//! (German "Strg+Alt+S"). On macOS they become the Mac app's: ⌘ where Linux
//! has Ctrl, ⌃⌘S and ⌃⌘P for the sidebar and the workspace
//! (AppCommands.swift), ⌥⌘ for the other Ctrl+Alt ones, written in the
//! order macOS menus use (⌃⌥⇧⌘, then the key). Tab switching stays Ctrl+Tab,
//! as on the Mac.
//!
//! The user can change the ones in `all()` (Settings › Shortcuts, this app's
//! own). A change is kept under the default it replaces, written the Linux
//! way, so every view that shares a default follows, and so do the labels.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use crate::i18n::tr;

/// Default (the Linux way) → the user's binding (this platform's way).
pub type Overrides = BTreeMap<String, String>;

static AT_LAUNCH: OnceLock<Overrides> = OnceLock::new();

/// The user's shortcuts for this run; later calls change nothing (bindings
/// are made once).
pub fn init(overrides: Overrides) {
    let _ = AT_LAUNCH.set(overrides);
}

pub fn at_launch() -> &'static Overrides {
    AT_LAUNCH.get_or_init(Overrides::default)
}

/// A default binding and what it does.
pub type Shortcut = (&'static str, &'static str);

/// The shortcuts that can be changed, by what they are for.
pub fn groups() -> [(&'static str, Vec<Shortcut>); 5] {
    [
        (
            tr("Panels and Views"),
            vec![
                ("ctrl-alt-0", tr("Show or Hide All Panels")),
                ("ctrl-alt-s", tr("Show or Hide Sidebar")),
                ("ctrl-alt-i", tr("Show or Hide Details")),
                ("ctrl-alt-p", tr("Show or Hide Workspace")),
                ("ctrl-j", tr("Show or Hide Command Log")),
                ("ctrl-1", tr("History")),
                ("ctrl-2", tr("Board")),
                ("ctrl-3", tr("Reviews")),
                ("ctrl-0", tr("Show Uncommitted Changes")),
                ("ctrl-f", tr("Filter Commits")),
                ("ctrl-alt-f", tr("Filter the sidebar")),
                ("ctrl-alt-c", tr("Collapse or Expand the Sidebar")),
            ],
        ),
        (
            tr("Projects and Tabs"),
            vec![
                ("ctrl-shift-h", tr("Start Page")),
                ("ctrl-p", tr("Projects")),
                ("ctrl-shift-n", tr("New Workspace…")),
                ("ctrl-t", tr("New Tab")),
                ("ctrl-w", tr("Close Tab")),
                ("ctrl-tab", tr("Show Next Tab")),
                ("ctrl-shift-tab", tr("Show Previous Tab")),
                ("ctrl-o", tr("Open Repository…")),
                ("ctrl-shift-o", tr("Clone Repository…")),
                ("ctrl-n", tr("New Repository…")),
                ("ctrl-alt-o", tr("Scan Folder…")),
            ],
        ),
        (
            "Git",
            vec![
                ("ctrl-r", tr("Refresh")),
                ("ctrl-shift-f", tr("Fetch All")),
                ("ctrl-shift-l", tr("Pull")),
                ("ctrl-shift-p", tr("Push")),
                ("ctrl-shift-a", tr("Stage All")),
                ("ctrl-shift-u", tr("Unstage All")),
                ("ctrl-shift-b", tr("New Branch…")),
                ("ctrl-alt-w", tr("Add worktree")),
                ("ctrl-alt-k", tr("Clean Up Branches…")),
                ("ctrl-alt-b", tr("Interactive Rebase from Here…")),
                ("ctrl-shift-s", tr("Stash Changes…")),
                ("ctrl-alt-shift-s", tr("Pop Stash")),
                ("ctrl-shift-g", tr("Pull Request for This Branch")),
                ("ctrl-alt-g", tr("Open Repository in Browser")),
            ],
        ),
        (tr("Tasks and Reviews"), vec![("ctrl-shift-t", tr("New Task…")), ("ctrl-shift-r", tr("Request Review…"))]),
        (
            tr("Apps and Settings"),
            vec![
                ("ctrl-alt-t", tr("Open in Terminal")),
                ("ctrl-alt-e", tr("Open in Editor")),
                ("ctrl-alt-r", if MAC { tr("Reveal in Finder") } else { tr("Show in Files") }),
                ("ctrl-shift-d", tr("Switch between light and dark")),
                ("ctrl-,", tr("Settings…")),
            ],
        ),
    ]
}

fn all() -> impl Iterator<Item = Shortcut> {
    groups().into_iter().flat_map(|(_, list)| list)
}

/// Taken by text fields, the system or keys that can't be changed.
const FIXED: [&str; 14] = [
    "ctrl-a", "ctrl-c", "ctrl-v", "ctrl-x", "ctrl-z", "ctrl-shift-z", "ctrl-q", "ctrl-enter", "ctrl-left", "ctrl-right", "ctrl-pageup", "ctrl-pagedown",
    "ctrl-h", "ctrl-m",
];

/// Modifiers and key of a binding; None when it isn't one.
fn split(binding: &str) -> Option<([bool; 4], &str)> {
    let mut mods = [false; 4];
    let mut rest = binding;
    'next: loop {
        for (i, m) in ["ctrl-", "alt-", "shift-", "cmd-"].into_iter().enumerate() {
            if let Some(r) = rest.strip_prefix(m) {
                mods[i] = true;
                rest = r;
                continue 'next;
            }
        }
        break;
    }
    let ok = !rest.is_empty() && !["ctrl", "alt", "shift", "cmd", "fn", "super", "win", "secondary"].contains(&rest) && (rest == "-" || !rest.contains('-')) && !rest.contains(char::is_whitespace) && !rest.chars().any(char::is_uppercase);
    ok.then_some((mods, rest))
}

/// Modifiers always in the same order, so two spellings compare equal.
fn canonical(binding: &str) -> String {
    let Some((mods, key)) = split(binding) else { return binding.to_string() };
    let names = ["ctrl-", "alt-", "shift-", "cmd-"];
    names.iter().zip(mods).filter(|(_, on)| *on).map(|(n, _)| *n).collect::<String>() + key
}

/// Whether the user may pick it: a key with Ctrl, Alt or ⌘, or F1 to F24.
/// Anything else would take keys away from typing.
pub fn valid(binding: &str) -> bool {
    split(binding).is_some_and(|(mods, key)| {
        let function = key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n));
        mods[0] || mods[1] || mods[3] || function
    })
}

/// The binding `default` has with these changes, this platform's way.
pub fn effective(default: &str, overrides: &Overrides) -> String {
    canonical(&overrides.get(default).cloned().unwrap_or_else(|| binding_for(default, MAC)))
}

/// What already uses `binding`, other than `default` itself. "" for keys
/// that can't be changed.
pub fn taken_by(binding: &str, default: &str, overrides: &Overrides) -> Option<&'static str> {
    let wanted = canonical(binding);
    if FIXED.iter().any(|f| canonical(&binding_for(f, MAC)) == wanted) || (MAC && wanted == "alt-cmd-h") {
        return Some("");
    }
    all().find(|(d, _)| *d != default && effective(d, overrides) == wanted).map(|(_, title)| title)
}

/// A binding as people read it: "⌥⌘T", "Ctrl+Alt+T" (German "Strg+Alt+T").
pub fn display(binding: &str) -> String {
    display_for(binding, MAC, crate::i18n::german())
}

fn display_for(binding: &str, mac: bool, german: bool) -> String {
    let Some((mods, key)) = split(binding) else { return binding.to_string() };
    let names = match (mac, german) {
        (true, _) => ["⌃", "⌥", "⇧", "⌘"],
        (false, true) => ["Strg+", "Alt+", "Umschalt+", "Super+"],
        (false, false) => ["Ctrl+", "Alt+", "Shift+", "Super+"],
    };
    let key = match key {
        "tab" if mac => "⇥".into(),
        "enter" if mac => "↩".into(),
        k if k.chars().count() > 1 && !k.starts_with('f') => k[..1].to_uppercase() + &k[1..],
        k => k.to_uppercase(),
    };
    names.iter().zip(mods).filter(|(_, on)| *on).map(|(n, _)| *n).collect::<String>() + &key
}

/// The groups with the shortcuts that fit `query`, by title: words of the
/// title or the group's, or keys as shown ("⌘P") or spelled out ("cmd p").
pub fn search(query: &str, overrides: &Overrides) -> Vec<(&'static str, Vec<Shortcut>)> {
    let in_group = |group: &str| group.to_lowercase().contains(&query.trim().to_lowercase());
    groups()
        .into_iter()
        .filter_map(|(group, mut list)| {
            list.retain(|(d, title)| in_group(group) || fits(query, title, &effective(d, overrides)));
            // Ä sorts as A, as in a dictionary.
            list.sort_by_key(|(_, title)| title.to_lowercase().replace('ä', "a").replace('ö', "o").replace('ü', "u"));
            (!list.is_empty()).then_some((group, list))
        })
        .collect()
}

fn fits(query: &str, title: &str, binding: &str) -> bool {
    let q = query.trim().to_lowercase();
    if title.to_lowercase().contains(&q) || display(binding).to_lowercase().contains(&q) {
        return true;
    }
    let Some((have, key)) = split(binding) else { return false };
    let mut mods = [false; 4];
    let mut keys = vec![];
    for word in q.split([' ', '+']).filter(|w| !w.is_empty()) {
        match word {
            "ctrl" | "control" | "strg" | "⌃" => mods[0] = true,
            "alt" | "option" | "opt" | "⌥" => mods[1] = true,
            "shift" | "umschalt" | "⇧" => mods[2] = true,
            "cmd" | "command" | "befehl" | "super" | "⌘" => mods[3] = true,
            other => keys.push(other),
        }
    }
    mods.contains(&true) && (0..4).all(|i| have[i] || !mods[i]) && keys.iter().all(|k| *k == key)
}

/// Built for macOS.
pub const MAC: bool = cfg!(target_os = "macos");

/// The GPUI binding for `linux` on this platform. Bindings are made once at
/// launch and GPUI keeps `&'static str`, so a converted one is leaked.
pub fn binding(linux: &'static str) -> &'static str {
    if let Some(own) = at_launch().get(linux) {
        return Box::leak(own.clone().into_boxed_str());
    }
    if MAC { Box::leak(binding_for(linux, true).into_boxed_str()) } else { linux }
}

pub fn binding_for(linux: &str, mac: bool) -> String {
    if !mac {
        return linux.to_string();
    }
    match linux {
        "ctrl-tab" | "ctrl-shift-tab" | "ctrl-pageup" | "ctrl-pagedown" => linux.to_string(),
        "ctrl-alt-s" => "ctrl-cmd-s".into(),
        "ctrl-alt-p" => "ctrl-cmd-p".into(),
        _ => match linux.strip_prefix("ctrl-") {
            Some(rest) => format!("cmd-{rest}"),
            None => linux.to_string(),
        },
    }
}

/// `text` with every shortcut in it written this platform's way.
pub fn labels(text: &str) -> String {
    labels_with(text, MAC, at_launch(), crate::i18n::german())
}

#[cfg(test)]
fn labels_for(text: &str, mac: bool) -> String {
    labels_with(text, mac, &Overrides::default(), false)
}

fn labels_with(text: &str, mac: bool, overrides: &Overrides, german: bool) -> String {
    if !mac && overrides.is_empty() {
        return text.to_string();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = ["Ctrl+", "Strg+"].iter().filter_map(|p| rest.find(p)).min() {
        out.push_str(&rest[..start]);
        let (label, default, used) = mac_label(&rest[start + 5..]);
        match overrides.get(&default) {
            Some(own) => out.push_str(&display_for(own, mac, german)),
            None if mac => out.push_str(&label),
            None => out.push_str(&rest[start..start + 5 + used]),
        }
        rest = &rest[start + 5 + used..];
    }
    out.push_str(rest);
    out
}

/// What follows "Ctrl+" as the Mac writes it, the default binding it stands
/// for, and how many bytes it took.
fn mac_label(after: &str) -> (String, String, usize) {
    let (mut alt, mut shift) = (false, false);
    let mut i = 0;
    loop {
        let s = &after[i..];
        if let Some(p) = ["Alt+"].iter().find(|p| s.starts_with(**p)) {
            alt = true;
            i += p.len();
        } else if let Some(p) = ["Shift+", "Umschalt+"].iter().find(|p| s.starts_with(**p)) {
            shift = true;
            i += p.len();
        } else {
            break;
        }
    }
    let s = &after[i..];
    let (key, len) = if let Some(w) = ["Enter", "Eingabe"].iter().find(|w| s.starts_with(**w)) {
        ("↩".to_string(), w.len())
    } else {
        match s.chars().next() {
            Some(c) => (c.to_string(), c.len_utf8()),
            None => (String::new(), 0),
        }
    };
    // ⌃⌘S and ⌃⌘P where Linux has Ctrl+Alt+S and Ctrl+Alt+P.
    let control = alt && !shift && (key == "S" || key == "P");
    let option = alt && !control;
    let mut label = String::new();
    if control {
        label.push('⌃');
    }
    if option {
        label.push('⌥');
    }
    if shift {
        label.push('⇧');
    }
    label.push('⌘');
    label.push_str(&key);
    let default = format!("ctrl-{}{}{}", if alt { "alt-" } else { "" }, if shift { "shift-" } else { "" }, key.to_lowercase());
    (label, default, i + len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_keeps_its_shortcuts() {
        assert_eq!(binding_for("ctrl-alt-s", false), "ctrl-alt-s");
        assert_eq!(labels_for("Filter (Ctrl+Alt+F)", false), "Filter (Ctrl+Alt+F)");
    }

    /// The Mac app's shortcuts (AppCommands.swift, RepoToolbar.swift).
    #[test]
    fn mac_bindings() {
        let m = |k| binding_for(k, true);
        assert_eq!(m("ctrl-o"), "cmd-o");
        assert_eq!(m("ctrl-shift-f"), "cmd-shift-f");
        assert_eq!(m("ctrl-alt-s"), "ctrl-cmd-s");
        assert_eq!(m("ctrl-alt-p"), "ctrl-cmd-p");
        assert_eq!(m("ctrl-alt-t"), "cmd-alt-t");
        assert_eq!(m("ctrl-alt-shift-s"), "cmd-alt-shift-s");
        assert_eq!(m("ctrl-,"), "cmd-,");
        assert_eq!(m("ctrl-tab"), "ctrl-tab");
        assert_eq!(m("ctrl-shift-tab"), "ctrl-shift-tab");
        assert_eq!(m("escape"), "escape");
    }

    #[test]
    fn mac_labels() {
        let m = |t| labels_for(t, true);
        assert_eq!(m("Show or hide the sidebar (Ctrl+Alt+S)"), "Show or hide the sidebar (⌃⌘S)");
        assert_eq!(m("Projektmappe ein- oder ausblenden (Strg+Alt+P)"), "Projektmappe ein- oder ausblenden (⌃⌘P)");
        assert_eq!(m("Fetch all remotes (git fetch --all --prune, Ctrl+Shift+F)"), "Fetch all remotes (git fetch --all --prune, ⇧⌘F)");
        assert_eq!(m("Filter (Ctrl+Alt+F)"), "Filter (⌥⌘F)");
        assert_eq!(m("Strg+Eingabe zum Senden"), "⌘↩ zum Senden");
        assert_eq!(m("Commit (Ctrl+Enter)"), "Commit (⌘↩)");
        assert_eq!(m("Undo (Ctrl+Z) brings it back. Or Ctrl+Shift+T."), "Undo (⌘Z) brings it back. Or ⇧⌘T.");
        assert_eq!(m("Ctrl+Alt+Shift+S"), "⌥⇧⌘S");
        assert_eq!(m("Board (Ctrl+2)"), "Board (⌘2)");
        assert_eq!(m("nothing to change"), "nothing to change");
    }

    #[test]
    fn a_changed_shortcut_shows_in_every_label() {
        let own = Overrides::from([("ctrl-alt-s".to_string(), "ctrl-cmd-b".to_string()), ("ctrl-2".to_string(), "f2".to_string())]);
        assert_eq!(labels_with("Sidebar (Ctrl+Alt+S), Ctrl+J", true, &own, false), "Sidebar (⌃⌘B), ⌘J");
        let own = Overrides::from([("ctrl-shift-f".to_string(), "alt-shift-g".to_string())]);
        assert_eq!(labels_with("holen (Strg+Umschalt+F), Strg+J", false, &own, true), "holen (Alt+Umschalt+G), Strg+J");
    }

    #[test]
    fn finds_shortcuts_by_name_and_by_keys() {
        for q in ["", "side", "cmd s", "Command+S", "ctrl cmd", "strg befehl s"] {
            assert!(fits(q, "Show or Hide Sidebar", "ctrl-cmd-s"), "{q}");
        }
        for q in ["board", "cmd p", "alt s", "s x"] {
            assert!(!fits(q, "Show or Hide Sidebar", "ctrl-cmd-s"), "{q}");
        }
        let none = Overrides::default();
        let found = search("", &none);
        assert_eq!(found.iter().map(|(_, l)| l.len()).sum::<usize>(), all().count());
        for (group, list) in &found {
            assert!(list.is_sorted_by_key(|(_, t)| t.to_lowercase()), "{group}");
        }
        // A group's name finds all of it.
        assert_eq!(search("tasks and", &none).iter().map(|(_, l)| l.len()).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn only_keys_that_leave_typing_alone() {
        for ok in ["cmd-k", "ctrl-alt-f5", "f5", "alt--", "cmd-,", "shift-f12"] {
            assert!(valid(ok), "{ok}");
        }
        for bad in ["", "k", "shift-k", "f25", "cmd-", "cmd-shift", "cmd-a-b", "cmd- ", "cmd-K", "escape"] {
            assert!(!valid(bad), "{bad}");
        }
    }

    #[test]
    fn a_shortcut_is_used_once() {
        let none = Overrides::default();
        // The defaults don't collide, and none is one that can't be changed.
        for (d, _) in all() {
            assert_eq!(taken_by(&effective(d, &none), d, &none), None, "{d}");
        }
        let j = effective("ctrl-j", &none);
        assert!(taken_by(&j, "ctrl-r", &none).is_some_and(|t| !t.is_empty()));
        assert_eq!(taken_by(&binding_for("ctrl-c", MAC), "ctrl-r", &none), Some(""));
        // Moved away, the key is free again, in any spelling.
        let moved = Overrides::from([("ctrl-j".to_string(), "alt-shift-j".to_string())]);
        assert_eq!(taken_by(&j, "ctrl-r", &moved), None);
        assert!(taken_by("shift-alt-j", "ctrl-r", &moved).is_some());
    }

    /// A label says what its binding does.
    #[test]
    fn labels_match_bindings() {
        for (binding, label) in [("ctrl-alt-s", "Ctrl+Alt+S"), ("ctrl-alt-p", "Ctrl+Alt+P"), ("ctrl-alt-f", "Ctrl+Alt+F"), ("ctrl-shift-o", "Ctrl+Shift+O"), ("ctrl-alt-shift-s", "Ctrl+Alt+Shift+S")] {
            let mac = binding_for(binding, true);
            let mut want = String::new();
            for (m, sym) in [("ctrl-", '⌃'), ("alt-", '⌥'), ("shift-", '⇧'), ("cmd-", '⌘')] {
                if mac.contains(m) {
                    want.push(sym);
                }
            }
            want.push_str(&mac.rsplit('-').next().unwrap().to_uppercase());
            assert_eq!(labels_for(label, true), want, "{binding}");
        }
    }
}
