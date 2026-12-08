//! Keyboard shortcuts as each platform has them. The code writes them the
//! Linux way: GPUI bindings like "ctrl-alt-s", labels like "Ctrl+Alt+S"
//! (German "Strg+Alt+S"). On macOS they become the Mac app's: ⌘ where Linux
//! has Ctrl, ⌃⌘S and ⌃⌘P for the sidebar and the workspace
//! (AppCommands.swift), ⌥⌘ for the other Ctrl+Alt ones, written in the
//! order macOS menus use (⌃⌥⇧⌘, then the key). Tab switching stays Ctrl+Tab,
//! as on the Mac.

/// Built for macOS.
pub const MAC: bool = cfg!(target_os = "macos");

/// The GPUI binding for `linux` on this platform. Bindings are made once at
/// launch and GPUI keeps `&'static str`, so a converted one is leaked.
pub fn binding(linux: &'static str) -> &'static str {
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
    labels_for(text, MAC)
}

pub fn labels_for(text: &str, mac: bool) -> String {
    if !mac {
        return text.to_string();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = ["Ctrl+", "Strg+"].iter().filter_map(|p| rest.find(p)).min() {
        out.push_str(&rest[..start]);
        let (label, used) = mac_label(&rest[start + 5..]);
        out.push_str(&label);
        rest = &rest[start + 5 + used..];
    }
    out.push_str(rest);
    out
}

/// What follows "Ctrl+" as the Mac writes it, and how many bytes it took.
fn mac_label(after: &str) -> (String, usize) {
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
    (label, i + len)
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
