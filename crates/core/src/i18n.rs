//! The UI text in German (Localizable.strings). Keys are the English text
//! from the code, the same keys as the Mac app's, so its translations are
//! used as they are: `git-cowork/Resources/de.lproj/Localizable.strings`,
//! read at build time. Text only the Linux app shows, or shows differently,
//! is in `crates/core/i18n/de.strings`, which wins over the Mac's.
//!
//! The language is chosen once at launch (AppLanguage.atLaunch): Settings ›
//! Language, else the system's (LC_ALL, LC_MESSAGES, LANG, LANGUAGE; on
//! macOS the preferred languages from System Settings, as the Mac app uses).

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::{LazyLock, OnceLock};

use crate::settings::Language;

static MAC_DE: &str = include_str!("../../../git-cowork/Resources/de.lproj/Localizable.strings");
static LINUX_DE: &str = include_str!("../i18n/de.strings");

static DE: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let mut map = parse(MAC_DE);
    map.extend(parse(LINUX_DE));
    map
});

static GERMAN: OnceLock<bool> = OnceLock::new();
static AT_LAUNCH: OnceLock<Language> = OnceLock::new();

/// The setting this run started with (AppLanguage.atLaunch).
pub fn at_launch() -> Language {
    *AT_LAUNCH.get_or_init(Language::default)
}

/// Picks the language for this run; later calls change nothing.
pub fn init(language: Language) {
    let _ = AT_LAUNCH.set(language);
    let german = match language {
        Language::De => true,
        Language::En => false,
        Language::System => system_is_german(),
    };
    let _ = GERMAN.set(german);
}

fn system_is_german() -> bool {
    // Apps started from Finder have no LANG; the Mac app follows the list
    // in System Settings › Language & Region (AppleLanguages).
    #[cfg(target_os = "macos")]
    if let Some(out) = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleLanguages"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
    {
        if let Some(german) = apple_languages_pick_german(&String::from_utf8_lossy(&out.stdout)) {
            return german;
        }
    }
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = std::env::var(var) {
            if !v.is_empty() {
                return is_german(&v);
            }
        }
    }
    std::env::var("LANGUAGE").map(|v| is_german(v.split(':').next().unwrap_or(""))).unwrap_or(false)
}

/// From `defaults read -g AppleLanguages` ("(\n    \"en-US\",\n    \"de-DE\"\n)"):
/// whether the first language the app has (English or German) is German,
/// as Bundle.preferredLocalizations picks. None when the list is empty.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn apple_languages_pick_german(out: &str) -> Option<bool> {
    let languages: Vec<&str> = out
        .lines()
        .map(|l| l.trim().trim_end_matches(',').trim_matches('"'))
        .filter(|l| !l.is_empty() && *l != "(" && *l != ")")
        .collect();
    if languages.is_empty() {
        return None;
    }
    let first = languages.iter().find(|l| is_german(l) || l.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("en")));
    Some(first.is_some_and(|l| is_german(l)))
}

fn is_german(locale: &str) -> bool {
    locale.get(..2).is_some_and(|l| l.eq_ignore_ascii_case("de"))
}

/// Whether this run shows German.
pub fn german() -> bool {
    *GERMAN.get_or_init(|| false)
}

/// The text in this run's language.
pub fn tr(key: &'static str) -> &'static str {
    if german() {
        if let Some(v) = DE.get(key) {
            return v.as_str();
        }
    }
    key
}

/// `tr` for a key that isn't a literal (a status name kept in a table).
pub fn tr_owned(key: &str) -> String {
    if german() {
        if let Some(v) = DE.get(key) {
            return v.clone();
        }
    }
    key.to_string()
}

/// The text in this run's language with its placeholders (%@, %lld, %d,
/// and numbered ones like %2$@) filled in, in the key's order.
pub fn trf(key: &str, args: &[&dyn Display]) -> String {
    let template = if german() { DE.get(key).map(String::as_str).unwrap_or(key) } else { key };
    fill(template, args)
}

/// `Int.formatted()`: digits grouped in threes, "12,345" or "12.345".
pub fn number(n: usize) -> String {
    let digits = n.to_string();
    let sep = if german() { '.' } else { ',' };
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// Formatters.relative's short date ("d MMM yy") from git's or chrono's
/// English "6 Nov 26": as it is in English, "6. Nov. 26" in German (the
/// month abbreviations Foundation should use for de; not checked against a
/// German Mac).
pub fn short_date(english: &str) -> String {
    if !german() {
        return english.to_string();
    }
    const EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    const DE: [&str; 12] = ["Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.", "Dez."];
    let parts: Vec<&str> = english.split_whitespace().collect();
    match parts.as_slice() {
        [day, month, year] => match EN.iter().position(|m| m == month) {
            Some(i) => format!("{day}. {} {year}", DE[i]),
            None => english.to_string(),
        },
        _ => english.to_string(),
    }
}

/// Fills a format string's placeholders with `args`.
pub fn fill(template: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut next = 0;
    let mut rest = template;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        if let Some(r) = after.strip_prefix('%') {
            out.push('%');
            rest = r;
            continue;
        }
        // An optional "2$" picks the argument.
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        let (index, spec) = match after[digits..].strip_prefix('$') {
            Some(s) if digits > 0 => (after[..digits].parse::<usize>().ok().map(|n| n.saturating_sub(1)), s),
            _ => (None, after),
        };
        let kind = ["lld", "ld", "lu", "llu", "@", "d", "u"].into_iter().find(|k| spec.starts_with(k));
        match kind {
            Some(k) => {
                let ix = index.unwrap_or_else(|| {
                    let n = next;
                    next += 1;
                    n
                });
                if let Some(a) = args.get(ix) {
                    out.push_str(&a.to_string());
                }
                rest = &spec[k.len()..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A .strings file: `"key" = "value";` lines, /* */ and // comments,
/// \n \t \" \\ escapes.
pub fn parse(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut chars = text.chars().peekable();
    let mut strings: Vec<String> = vec![];
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut prev = ' ';
                for c in chars.by_ref() {
                    if prev == '*' && c == '/' {
                        break;
                    }
                    prev = c;
                }
            }
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '"' => {
                let mut s = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(o) => s.push(o),
                            None => {}
                        },
                        o => s.push(o),
                    }
                }
                strings.push(s);
            }
            ';' => {
                if let [k, v] = strings.as_slice() {
                    map.insert(k.clone(), v.clone());
                }
                strings.clear();
            }
            _ => {}
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_language_list_picks_the_first_one_the_app_has() {
        assert_eq!(apple_languages_pick_german("(\n    \"en-US\",\n    \"de-DE\"\n)\n"), Some(false));
        assert_eq!(apple_languages_pick_german("(\n    \"de-DE\",\n    \"en-US\"\n)\n"), Some(true));
        // French first: the app has no French, so the next one decides.
        assert_eq!(apple_languages_pick_german("(\n    \"fr-FR\",\n    de\n)\n"), Some(true));
        assert_eq!(apple_languages_pick_german("(\n    \"fr-FR\"\n)\n"), Some(false));
        assert_eq!(apple_languages_pick_german("(\n)\n"), None);
    }

    #[test]
    fn parses_strings_files() {
        let m = parse("/* note */\n\"A\" = \"B\";\n// line\n\"Say \\\"hi\\\"\\n\" = \"Sag \\\"hallo\\\"\\n\";\n");
        assert_eq!(m.get("A").map(String::as_str), Some("B"));
        assert_eq!(m.get("Say \"hi\"\n").map(String::as_str), Some("Sag \"hallo\"\n"));
        assert!(DE.len() > 800, "the Mac's translations are read ({} keys)", DE.len());
        assert_eq!(DE.get("On branch %@").map(String::as_str), Some("Auf Branch %@"));
    }

    #[test]
    fn fills_placeholders_in_order_or_by_number() {
        assert_eq!(fill("%@ on %@", &[&"a", &"b"]), "a on b");
        assert_eq!(fill("%2$@ in %1$@ (%3$lld)", &[&"x", &"y", &3]), "y in x (3)");
        assert_eq!(fill("%lld%% done", &[&40]), "40% done");
        assert_eq!(fill("no args", &[]), "no args");
    }

    /// `make check-translations`: every key the code asks for has German text.
    #[test]
    fn every_key_in_the_code_is_translated() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("i18n.rs") {
                    out.push(p);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = vec![];
        walk(&root.join("src"), &mut files);
        walk(&root.join("../app/src"), &mut files);
        let mut missing = vec![];
        for f in files {
            let src = std::fs::read_to_string(&f).unwrap();
            for call in ["tr(\"", "trf(\""] {
                for (i, _) in src.match_indices(call) {
                    // Only the function itself, not e.g. `attr("`.
                    if src[..i].chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    let mut key = String::new();
                    let mut chars = src[i + call.len()..].chars();
                    while let Some(c) = chars.next() {
                        match c {
                            '"' => break,
                            '\\' => match chars.next() {
                                Some('n') => key.push('\n'),
                                Some('t') => key.push('\t'),
                                Some(o) => key.push(o),
                                None => {}
                            },
                            o => key.push(o),
                        }
                    }
                    if !DE.contains_key(&key) {
                        missing.push(format!("{}: {key:?}", f.file_name().unwrap().to_string_lossy()));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "no German text for:\n{}", missing.join("\n"));
    }

    #[test]
    fn short_dates() {
        let d = short_date(" 6 Nov 26");
        assert!(d == "6 Nov 26" || d == "6. Nov. 26" || d == " 6 Nov 26", "{d:?}");
        if german() {
            assert_eq!(short_date("12 May 25"), "12. Mai 25");
        } else {
            assert_eq!(short_date("12 May 25"), "12 May 25");
        }
        assert_eq!(short_date(""), "");
    }

    #[test]
    fn groups_numbers() {
        // English unless a test called init (GERMAN is set once).
        let sep = if german() { "." } else { "," };
        assert_eq!(number(7), "7");
        assert_eq!(number(999), "999");
        assert_eq!(number(12345), format!("12{sep}345"));
        assert_eq!(number(1234567), format!("1{sep}234{sep}567"));
    }

    #[test]
    fn german_locales() {
        assert!(is_german("de_DE.UTF-8"));
        assert!(is_german("de"));
        assert!(!is_german("en_US.UTF-8"));
        assert!(!is_german("C"));
    }
}
