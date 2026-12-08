//! Just enough JSON for `--json`, without a dependency. Modelled on what
//! Foundation's `JSONSerialization` writes with `.prettyPrinted`,
//! `.sortedKeys` and `.withoutEscapingSlashes` (two-space indent,
//! `"key" : value`, empty arrays/objects as an opening line, a blank line
//! and the closing bracket); not compared byte for byte with the Mac binary.
//! Keys and values are the same, which is what scripts rely on.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Str(String),
    Array(Vec<Json>),
    /// BTreeMap keeps the keys sorted.
    Object(BTreeMap<String, Json>),
}

impl From<&str> for Json {
    fn from(s: &str) -> Self {
        Json::Str(s.to_string())
    }
}

impl From<String> for Json {
    fn from(s: String) -> Self {
        Json::Str(s)
    }
}

impl From<Option<String>> for Json {
    fn from(s: Option<String>) -> Self {
        s.map_or(Json::Null, Json::Str)
    }
}

impl From<Vec<Json>> for Json {
    fn from(v: Vec<Json>) -> Self {
        Json::Array(v)
    }
}

/// An object from (key, value) pairs.
pub fn object<const N: usize>(pairs: [(&str, Json); N]) -> BTreeMap<String, Json> {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

impl Json {
    pub fn pretty(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out
    }

    fn write(&self, out: &mut String, level: usize) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Str(s) => write_string(out, s),
            Json::Array(items) => {
                out.push_str("[\n");
                for (i, item) in items.iter().enumerate() {
                    indent(out, level + 1);
                    item.write(out, level + 1);
                    if i + 1 < items.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                if items.is_empty() {
                    out.push('\n');
                }
                indent(out, level);
                out.push(']');
            }
            Json::Object(map) => {
                out.push_str("{\n");
                for (i, (k, v)) in map.iter().enumerate() {
                    indent(out, level + 1);
                    write_string(out, k);
                    out.push_str(" : ");
                    v.write(out, level + 1);
                    if i + 1 < map.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                if map.is_empty() {
                    out.push('\n');
                }
                indent(out, level);
                out.push('}');
            }
        }
    }
}

fn indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pretty_sorted_and_escaped() {
        let o = Json::Object(object([
            ("b", Json::Array(vec![])),
            ("a", "x/y \"q\"\n".into()),
            ("c", Json::Null),
            ("d", Json::Array(vec!["1".into(), Json::Object(BTreeMap::new())])),
        ]));
        let want = "{\n  \"a\" : \"x/y \\\"q\\\"\\n\",\n  \"b\" : [\n\n  ],\n  \"c\" : null,\n  \"d\" : [\n    \"1\",\n    {\n\n    }\n  ]\n}";
        assert_eq!(o.pretty(), want);
        assert_eq!(Json::Array(vec![]).pretty(), "[\n\n]");
    }
}
