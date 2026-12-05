//! Swift/Foundation string rules the cowork format depends on. The Mac
//! writes the files, so trimming, line splitting, `split` and number
//! formatting must behave like Swift's, not like Rust's `trim()`/`lines()`.

/// `CharacterSet.whitespaces`: tab plus the Unicode `Zs` category (no newlines).
pub(crate) fn is_ws(c: char) -> bool {
    matches!(
        c,
        '\t' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
    )
}

/// `CharacterSet.newlines`, also what `Character.isNewline` matches.
pub(crate) fn is_nl(c: char) -> bool {
    matches!(c, '\n' | '\u{B}' | '\u{C}' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// `trimmingCharacters(in: .whitespaces)`
pub(crate) fn trim_ws(s: &str) -> &str {
    s.trim_matches(is_ws)
}

/// `trimmingCharacters(in: .newlines)`
pub(crate) fn trim_nl(s: &str) -> &str {
    s.trim_matches(is_nl)
}

/// `trimmingCharacters(in: .whitespacesAndNewlines)`
pub(crate) fn trim_ws_nl(s: &str) -> &str {
    s.trim_matches(|c| is_ws(c) || is_nl(c))
}

/// `split(omittingEmptySubsequences: false, whereSeparator: \.isNewline)`:
/// "\r\n" is one Character in Swift, so it is one separator.
pub(crate) fn split_lines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if is_nl(c) {
            out.push(&s[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r' && it.peek().map(|&(_, n)| n) == Some('\n') {
                it.next();
                end += 1;
            }
            start = end;
        }
    }
    out.push(&s[start..]);
    out
}

/// `split(whereSeparator: \.isNewline)` (empty lines dropped).
pub(crate) fn split_lines_omitting(s: &str) -> Vec<&str> {
    split_lines(s).into_iter().filter(|l| !l.is_empty()).collect()
}

/// Swift `split(separator:maxSplits:)` with the default
/// `omittingEmptySubsequences: true`: empty pieces are dropped and don't
/// count toward `max_splits` ("=x" gives ["x"], "a=" gives ["a"]).
pub(crate) fn split_omitting(s: &str, sep: char, max_splits: usize) -> Vec<&str> {
    let mut out = Vec::new();
    if max_splits == 0 || s.is_empty() {
        if !s.is_empty() {
            out.push(s);
        }
        return out;
    }
    let mut start = 0;
    let mut rest_from = None;
    for (i, c) in s.char_indices() {
        if c == sep {
            let appended = start != i;
            if appended {
                out.push(&s[start..i]);
            }
            start = i + c.len_utf8();
            if appended && out.len() == max_splits {
                rest_from = Some(start);
                break;
            }
        }
    }
    let start = rest_from.unwrap_or(start);
    if start != s.len() {
        out.push(&s[start..]);
    }
    out
}

/// `String(someDouble)` / `Double.description`: shortest round-trip digits,
/// always with a decimal point ("-1.0"), exponential below 1e-4 and above
/// 2^53 with a signed two-digit exponent ("1e+16", "1e-05").
pub(crate) fn swift_double(x: f64) -> String {
    if x.is_nan() {
        return if x.is_sign_negative() { "-nan" } else { "nan" }.into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.into();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if x == 0.0 {
        return format!("{sign}0.0");
    }
    // Rust's `{:e}` gives the same shortest round-trip digits.
    let e = format!("{:e}", x.abs());
    let (mantissa, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    // value = 0.<digits> x 10^dec_exp, as SwiftDtoa counts it.
    let dec_exp = exp + 1;
    if dec_exp < -3 || x.abs() > 9_007_199_254_740_992.0 {
        let mut s = format!("{sign}{}", &digits[..1]);
        if digits.len() > 1 {
            s.push('.');
            s.push_str(&digits[1..]);
        }
        s.push_str(&format!("e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.unsigned_abs()));
        s
    } else if dec_exp <= 0 {
        format!("{sign}0.{}{digits}", "0".repeat((-dec_exp) as usize))
    } else if digits.len() <= dec_exp as usize {
        format!("{sign}{digits}{}.0", "0".repeat(dec_exp as usize - digits.len()))
    } else {
        let (a, b) = digits.split_at(dec_exp as usize);
        format!("{sign}{a}.{b}")
    }
}

/// `Double(someString)`. Close to Swift's strtod-based parser; Swift also
/// takes hex floats ("0x1p3"), which nobody writes by hand here.
pub(crate) fn parse_double(s: &str) -> Option<f64> {
    s.parse::<f64>().ok()
}

/// Foundation's `caseInsensitiveCompare(_:) == .orderedSame`, approximated
/// by full lowercasing.
pub(crate) fn eq_ignore_case(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles_print_like_swift() {
        for (x, s) in [
            (-1.0, "-1.0"),
            (2.5, "2.5"),
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (3.0, "3.0"),
            (-0.75, "-0.75"),
            (0.1, "0.1"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (1.5e-7, "1.5e-07"),
            (100.0, "100.0"),
            (9007199254740992.0, "9007199254740992.0"),
            (1e16, "1e+16"),
            (1.25e100, "1.25e+100"),
            (f64::INFINITY, "inf"),
        ] {
            assert_eq!(swift_double(x), s, "{x}");
        }
    }

    #[test]
    fn split_like_swift() {
        assert_eq!(split_omitting("a=b=c", '=', 1), ["a", "b=c"]);
        assert_eq!(split_omitting("=x", '=', 1), ["x"]);
        assert_eq!(split_omitting("a=", '=', 1), ["a"]);
        assert_eq!(split_omitting("==b", '=', 1), ["b"]);
        assert_eq!(split_omitting("a==b", '=', 1), ["a", "=b"]);
        assert!(split_omitting("=", '=', 1).is_empty());
        assert_eq!(split_omitting("a//b/", '/', usize::MAX), ["a", "b"]);
        assert_eq!(split_lines("a\r\nb\rc\u{2028}d\n"), ["a", "b", "c", "d", ""]);
        assert_eq!(trim_nl("\n  body \n\n"), "  body ");
    }
}
