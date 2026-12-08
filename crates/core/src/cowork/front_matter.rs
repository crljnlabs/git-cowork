//! A Markdown file with a small header (FrontMatter.swift):
//!
//! ```text
//! ---
//! title: Cache sessions
//! labels: [backend, "needs design"]
//! ---
//! Body text.
//! ```
//!
//! Values are strings or flat lists of strings. Anything that could confuse
//! the parser is written as a JSON string, so round-trips are exact.

use super::text::{is_nl, split_lines, trim_nl, trim_ws};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FrontMatterValue {
    String(String),
    List(Vec<String>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrontMatterDoc {
    pub fields: BTreeMap<String, FrontMatterValue>,
    pub body: String,
}

impl FrontMatterDoc {
    pub fn new(fields: BTreeMap<String, FrontMatterValue>, body: impl Into<String>) -> Self {
        Self { fields, body: body.into() }
    }

    /// A string field; None for a missing field or a list (Swift subscript getter).
    pub fn get(&self, key: &str) -> Option<&str> {
        match self.fields.get(key) {
            Some(FrontMatterValue::String(s)) => Some(s),
            _ => None,
        }
    }

    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        self.fields.insert(key.to_string(), FrontMatterValue::String(value.into()));
    }

    /// A list field; a single string counts as a one-item list.
    pub fn list(&self, key: &str) -> Vec<String> {
        match self.fields.get(key) {
            Some(FrontMatterValue::List(l)) => l.clone(),
            Some(FrontMatterValue::String(s)) if !s.is_empty() => vec![s.clone()],
            _ => Vec::new(),
        }
    }

    pub fn set_list(&mut self, key: &str, value: Vec<String>) {
        self.fields.insert(key.to_string(), FrontMatterValue::List(value));
    }
}

/// Fields written first, in this order; the rest follow alphabetically.
const ORDER: &[&str] = &[
    "id", "title", "status", "state", "assignee", "branch", "base", "requester", "reviewers", "labels", "author",
    "name", "created", "updated",
];

pub fn parse(text: &str) -> FrontMatterDoc {
    let lines = split_lines(text);
    if lines.first().map(|l| trim_ws(l)) != Some("---") {
        return FrontMatterDoc { fields: BTreeMap::new(), body: text.to_string() };
    }
    let mut doc = FrontMatterDoc::default();
    let mut i = 1;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if trim_ws(line) == "---" {
            break;
        }
        let Some(colon) = line.find(':') else { continue };
        let key = trim_ws(&line[..colon]);
        let raw = trim_ws(&line[colon + 1..]);
        if key.is_empty() {
            continue;
        }
        let value = if raw.starts_with('[') && raw.ends_with(']') {
            FrontMatterValue::List(parse_list(&raw[1..raw.len() - 1]))
        } else {
            FrontMatterValue::String(decode_scalar(raw))
        };
        doc.fields.insert(key.to_string(), value);
    }
    // serialize() writes one blank line before and a newline after the body.
    doc.body = trim_nl(&lines[i.min(lines.len())..].join("\n")).to_string();
    doc
}

pub fn serialize(doc: &FrontMatterDoc) -> String {
    let mut out = String::from("---\n");
    let mut keys: Vec<&String> = doc.fields.keys().collect();
    let pos = |k: &str| ORDER.iter().position(|o| *o == k).unwrap_or(usize::MAX);
    keys.sort_by(|a, b| pos(a).cmp(&pos(b)).then_with(|| a.cmp(b)));
    for key in keys {
        match &doc.fields[key] {
            FrontMatterValue::String(s) => {
                out.push_str(&format!("{key}: {}\n", encode_scalar(s)));
            }
            FrontMatterValue::List(l) => {
                let items: Vec<String> = l.iter().map(|s| encode_list_item(s)).collect();
                out.push_str(&format!("{key}: [{}]\n", items.join(", ")));
            }
        }
    }
    out.push_str("---\n");
    let body = trim_nl(&doc.body);
    if !body.is_empty() {
        out.push('\n');
        out.push_str(body);
        out.push('\n');
    }
    out
}

// MARK: Scalars

fn needs_quotes(s: &str, in_list: bool) -> bool {
    let (Some(first), Some(last)) = (s.chars().next(), s.chars().last()) else { return true };
    if first.is_whitespace() || last.is_whitespace() {
        return true;
    }
    if s.chars().any(is_nl) {
        return true;
    }
    if matches!(first, '"' | '[' | '\'') {
        return true;
    }
    in_list && (s.contains(',') || s.contains(']'))
}

fn encode_scalar(s: &str) -> String {
    if needs_quotes(s, false) { json_string(s) } else { s.to_string() }
}

fn encode_list_item(s: &str) -> String {
    if needs_quotes(s, true) { json_string(s) } else { s.to_string() }
}

/// What `JSONSerialization` (with `.withoutEscapingSlashes`) writes for a
/// string: short escapes where JSON has them, `\u00xx` for other controls,
/// everything else (including non-ASCII) as is.
pub(crate) fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A quoted value is read as JSON; anything that isn't exactly one valid
/// JSON string stays as written.
fn decode_scalar(raw: &str) -> String {
    if raw.len() >= 2
        && raw.starts_with('"')
        && raw.ends_with('"')
        && let Some(s) = parse_json_string(raw)
    {
        return s;
    }
    raw.to_string()
}

/// One complete JSON string token, or None.
fn parse_json_string(raw: &str) -> Option<String> {
    let mut chars = raw.strip_prefix('"')?.chars();
    let mut out = String::new();
    let hex4 = |chars: &mut std::str::Chars| -> Option<u32> {
        let mut v = 0;
        for _ in 0..4 {
            v = v * 16 + chars.next()?.to_digit(16)?;
        }
        Some(v)
    };
    loop {
        match chars.next()? {
            '"' => return if chars.next().is_none() { Some(out) } else { None },
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{C}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let hi = hex4(&mut chars)?;
                    let code = if (0xD800..0xDC00).contains(&hi) {
                        if chars.next()? != '\\' || chars.next()? != 'u' {
                            return None;
                        }
                        let lo = hex4(&mut chars)?;
                        if !(0xDC00..0xE000).contains(&lo) {
                            return None;
                        }
                        0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                    } else {
                        hi
                    };
                    out.push(char::from_u32(code)?);
                }
                _ => return None,
            },
            c if (c as u32) < 0x20 => return None,
            c => out.push(c),
        }
    }
}

fn parse_list(inner: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in inner.chars() {
        if in_quotes {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quotes = false;
            }
        } else if ch == '"' {
            in_quotes = true;
            current.push(ch);
        } else if ch == ',' {
            items.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    items.push(current);
    items.iter().map(|s| trim_ws(s)).filter(|s| !s.is_empty()).map(decode_scalar).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_strings() {
        assert_eq!(json_string("a/b \"q\" \\ \n\t\u{1} é"), "\"a/b \\\"q\\\" \\\\ \\n\\t\\u0001 é\"");
        assert_eq!(decode_scalar("\"\\ud83d\\ude00 \\/\""), "😀 /");
        assert_eq!(decode_scalar("\"a\"b\""), "\"a\"b\"");
        assert_eq!(decode_scalar("\""), "\"");
        assert_eq!(decode_scalar("plain"), "plain");
    }

    #[test]
    fn crlf_files_parse() {
        let doc = parse("---\r\ntitle: T\r\n---\r\n\r\nLine 1\r\nLine 2\r\n");
        assert_eq!(doc.get("title"), Some("T"));
        assert_eq!(doc.body, "Line 1\nLine 2");
    }
}
