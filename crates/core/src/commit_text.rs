//! CommitText (CommitInfo.swift): a commit body as the panel shows it, with
//! its Co-authored-by trailers taken out and hard-wrapped prose rejoined.

/// A "Co-authored-by: Name <email>" trailer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoAuthor {
    pub name: String,
    pub email: String,
}

/// CommitText.split: the text to show and its Co-authored-by trailers (each
/// email once).
pub fn split(body: &str) -> (String, Vec<CoAuthor>) {
    const PREFIX: &str = "co-authored-by:";
    let mut lines: Vec<&str> = Vec::new();
    let mut authors: Vec<CoAuthor> = Vec::new();
    for line in body.split('\n') {
        let t = line.trim_matches(is_space);
        if t.len() >= PREFIX.len() && t.is_char_boundary(PREFIX.len()) && t[..PREFIX.len()].eq_ignore_ascii_case(PREFIX) {
            let value = t[PREFIX.len()..].trim_matches(is_space);
            match (value.find('<'), value.rfind('>')) {
                (Some(lt), Some(gt)) if lt < gt => {
                    let name = value[..lt].trim_matches(is_space);
                    let email = &value[lt + 1..gt];
                    authors.push(CoAuthor { name: if name.is_empty() { email } else { name }.to_string(), email: email.to_string() });
                }
                _ if !value.is_empty() => authors.push(CoAuthor { name: value.to_string(), email: value.to_string() }),
                _ => {}
            }
            continue;
        }
        lines.push(line);
    }
    let text = reflow(&lines).trim().to_string();
    let mut seen = std::collections::HashSet::new();
    authors.retain(|a| seen.insert(a.email.to_lowercase()));
    (text, authors)
}

/// `.whitespaces` in Swift: spaces and tabs, not newlines.
fn is_space(c: char) -> bool {
    c.is_whitespace() && c != '\n' && c != '\r'
}

fn blank(line: &str) -> bool {
    line.chars().all(char::is_whitespace)
}

/// CommitText.reflow: joins lines that were hard-wrapped at ~72 columns so
/// the text can wrap to the panel width. Blank lines, list items, indented
/// lines, trailers ("Signed-off-by: …"), tables, headings, quotes and fenced
/// code stay as they are.
pub fn reflow(lines: &[&str]) -> String {
    // A final paragraph made only of trailers is kept verbatim.
    let mut trailer_start = lines.len();
    let mut i = lines.len() as isize - 1;
    while i >= 0 && blank(lines[i as usize]) {
        i -= 1;
    }
    let mut j = i;
    while j >= 0 && !blank(lines[j as usize]) {
        j -= 1;
    }
    if i >= 0 && ((j + 1)..=i).all(|n| is_trailer(lines[n as usize])) {
        trailer_start = (j + 1) as usize;
    }

    let mut out = String::new();
    let mut previous_joinable = false;
    let mut in_fence = false;
    for (n, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let is_fence = trimmed.starts_with("```") || trimmed.starts_with("~~~");
        let is_blank = blank(line);
        let is_indented = line.starts_with([' ', '\t']);
        let hard = is_fence || in_fence || n >= trailer_start || hard_break(line);
        if previous_joinable && !is_blank && !is_indented && !is_list_item(line) && !hard {
            out.push(' ');
            out.push_str(line);
        } else {
            if n > 0 {
                out.push('\n');
            }
            out.push_str(line);
        }
        if is_fence {
            in_fence = !in_fence;
        }
        previous_joinable = !is_blank && !is_indented && !line.ends_with(':') && !hard && !in_fence;
    }
    out
}

/// `^\s*([-*•+]|\d+[.)])\s`
fn is_list_item(line: &str) -> bool {
    let t = line.trim_start();
    let rest = if let Some(r) = t.strip_prefix(['-', '*', '•', '+']) {
        r
    } else {
        let digits = t.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 {
            return false;
        }
        match t[digits..].strip_prefix(['.', ')']) {
            Some(r) => r,
            None => return false,
        }
    };
    rest.starts_with(char::is_whitespace)
}

/// CommitText.isTrailer, `^[A-Za-z][A-Za-z0-9-]*: \S`: "Signed-off-by:
/// Alice <a@x>", "Fixes: #12".
pub fn is_trailer(line: &str) -> bool {
    let mut chars = line.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    let key = line[1..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').count();
    let rest = &line[1 + key..];
    rest.strip_prefix(": ").is_some_and(|r| r.starts_with(|c: char| !c.is_whitespace()))
}

/// Lines that are structure, not prose: never joined with a neighbour.
fn hard_break(line: &str) -> bool {
    let t = line.trim_start_matches([' ', '\t']);
    t.starts_with('|') || t.starts_with('#') || t.starts_with('>') || is_trailer(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_out_co_authors_once() {
        let body = "Fix the thing.\n\nCo-authored-by: Anna Berg <anna@x.org>\nco-authored-by: <bo@x.org>\nCo-Authored-By: anna berg <ANNA@x.org>\nCo-authored-by: Just A Name";
        let (text, authors) = split(body);
        assert_eq!(text, "Fix the thing.");
        assert_eq!(
            authors,
            vec![
                CoAuthor { name: "Anna Berg".into(), email: "anna@x.org".into() },
                CoAuthor { name: "bo@x.org".into(), email: "bo@x.org".into() },
                CoAuthor { name: "Just A Name".into(), email: "Just A Name".into() },
            ]
        );
    }

    #[test]
    fn joins_wrapped_prose_and_keeps_structure() {
        let body = "This change makes the parser keep\nunknown fields so nothing is lost.\n\nSteps:\n- one\n- two\n  continued\n1. first\n2) second\n\n```\ncode line\nmore code\n```\n| a | b |\n| c | d |\n# Heading\n> quote\nafter quote";
        let (text, _) = split(body);
        assert_eq!(
            text,
            "This change makes the parser keep unknown fields so nothing is lost.\n\nSteps:\n- one\n- two\n  continued\n1. first\n2) second\n\n```\ncode line\nmore code\n```\n| a | b |\n| c | d |\n# Heading\n> quote\nafter quote"
        );
    }

    #[test]
    fn keeps_a_final_trailer_paragraph() {
        let (text, authors) = split("Subject body line one\nline two\n\nSigned-off-by: A <a@x>\nFixes: #12\n\n");
        assert_eq!(text, "Subject body line one line two\n\nSigned-off-by: A <a@x>\nFixes: #12");
        assert!(authors.is_empty());
        assert!(is_trailer("Reviewed-by: B"));
        assert!(!is_trailer("Note:"));
        assert!(!is_trailer("not a trailer: x"));
        assert!(!is_trailer("Key:  x"));
    }
}
