//! GitIgnore.swift: patterns for `.gitignore`, and adding them to its text.

/// Matches exactly this file (a path from the repository root).
pub fn pattern_for_file(path: &str) -> String {
    format!("/{}", escape(path))
}

/// Matches everything inside this folder (a path from the repository root).
pub fn pattern_for_folder(path: &str) -> String {
    format!("/{}/", escape(path.trim_matches('/')))
}

/// Matches every file with the same extension, in any folder: "*.log".
/// None for a file without one (also ".env", whose dot starts the name).
pub fn pattern_for_extension_of(path: &str) -> Option<String> {
    let ext = file_extension(path);
    (!ext.is_empty()).then(|| format!("*.{}", escape(ext)))
}

/// "log" for "build/out.log"; empty without an extension.
pub fn file_extension(path: &str) -> &str {
    let name = path.rsplit('/').find(|s| !s.is_empty()).unwrap_or(path);
    match name.rfind('.') {
        Some(0) | None => "",
        Some(i) => &name[i + 1..],
    }
}

/// The folder a file is in ("build" for "build/out.log"); None at the root.
pub fn folder_of(path: &str) -> Option<&str> {
    match path.rfind('/') {
        Some(0) | None => None,
        Some(i) => Some(&path[..i]),
    }
}

/// Backslash before what `.gitignore` reads as a wildcard, and before
/// trailing spaces (git drops those otherwise).
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for c in s.chars() {
        if matches!(c, '\\' | '*' | '?' | '[') {
            out.push('\\');
        }
        out.push(c);
    }
    let trimmed = out.trim_end_matches(' ');
    let trailing = out.len() - trimmed.len();
    let mut out = trimmed.to_string();
    for _ in 0..trailing {
        out.push_str("\\ ");
    }
    out
}

/// `contents` with each of `patterns` on a line of its own at the end.
/// Patterns the file already has are left out. Keeps the file's line
/// endings (CRLF stays CRLF).
pub fn adding(patterns: &[String], contents: &str) -> String {
    let newline = if contents.contains("\r\n") { "\r\n" } else { "\n" };
    let mut seen: std::collections::HashSet<String> =
        contents.split(['\n', '\r']).map(|l| l.trim_matches([' ', '\t']).to_string()).filter(|l| !l.is_empty()).collect();
    let mut out = contents.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(newline);
    }
    for p in patterns {
        if seen.insert(p.clone()) {
            out.push_str(p);
            out.push_str(newline);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn patterns_are_anchored_at_the_root() {
        assert_eq!(pattern_for_file("build/out.log"), "/build/out.log");
        assert_eq!(pattern_for_folder("build"), "/build/");
        assert_eq!(pattern_for_folder("a/b/"), "/a/b/");
    }

    #[test]
    fn extension_pattern() {
        assert_eq!(pattern_for_extension_of("build/out.log").as_deref(), Some("*.log"));
        assert_eq!(pattern_for_extension_of("archive.tar.gz").as_deref(), Some("*.gz"));
        assert_eq!(pattern_for_extension_of("Makefile"), None);
        assert_eq!(pattern_for_extension_of(".env"), None);
        assert_eq!(pattern_for_extension_of("v1.2/notes"), None);
    }

    #[test]
    fn folder_of_a_path() {
        assert_eq!(folder_of("a/b/c.txt"), Some("a/b"));
        assert_eq!(folder_of("c.txt"), None);
    }

    #[test]
    fn escapes_wildcards_and_trailing_spaces() {
        assert_eq!(pattern_for_file("notes [draft]*.txt"), "/notes \\[draft]\\*.txt");
        assert_eq!(pattern_for_file("what?.md"), "/what\\?.md");
        assert_eq!(pattern_for_file("back\\slash"), "/back\\\\slash");
        assert_eq!(pattern_for_file("name  "), "/name\\ \\ ");
        assert_eq!(pattern_for_file("#notes"), "/#notes");
    }

    #[test]
    fn adds_to_an_empty_or_missing_file() {
        assert_eq!(adding(&v(&["/a.log"]), ""), "/a.log\n");
        assert_eq!(adding(&v(&["/a.log", "*.tmp"]), ""), "/a.log\n*.tmp\n");
    }

    #[test]
    fn adds_after_the_last_line() {
        assert_eq!(adding(&v(&["/a.log"]), "node_modules/\n"), "node_modules/\n/a.log\n");
        assert_eq!(adding(&v(&["/a.log"]), "node_modules/"), "node_modules/\n/a.log\n");
    }

    #[test]
    fn skips_patterns_already_there() {
        let before = "# build output\n/a.log\n  *.tmp  \n";
        assert_eq!(adding(&v(&["/a.log", "*.tmp"]), before), before);
        assert_eq!(adding(&v(&["/a.log", "/b.log", "/b.log"]), before), format!("{before}/b.log\n"));
    }

    #[test]
    fn keeps_windows_line_endings() {
        assert_eq!(adding(&v(&["/a.log"]), "x\r\ny\r\n"), "x\r\ny\r\n/a.log\r\n");
        assert_eq!(adding(&v(&["/a.log"]), "x\r\ny"), "x\r\ny\r\n/a.log\r\n");
    }
}
