//! One file's diff, ported from Sources/GitCoworkCore/DiffDocument.swift.
//!
//! Keeps git's output as raw bytes (single-hunk patches for staging are cut
//! from those, so non-UTF-8 content survives byte for byte) next to decoded
//! display lines for the unified and split views.

use std::ops::Range;

#[derive(Debug, Clone)]
pub struct Hunk {
    /// The "@@ … @@" line, decoded for display.
    pub header: String,
    pub old_start: usize,
    pub new_start: usize,
    /// Bytes of the file header this hunk belongs to ("diff --git" … "+++ b/x").
    pub file_header: Range<usize>,
    /// Bytes from the "@@" line to the end of the hunk's last line.
    pub body: Range<usize>,
    /// Has unchanged context lines (a zero-context hunk needs --unidiff-zero).
    pub has_context: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Context,
    Added,
    Removed,
    Hunk,
    Meta,
}

/// The parts of a conflict, in the order git writes them into the file.
/// `Ours` is what is checked out: during a rebase, the branch rebased onto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Ours,
    /// How it was before both sides changed it (merge.conflictStyle).
    Before,
    Theirs,
}

/// A line of a conflict (this app's own: the Mac app shows git's markers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conflict {
    /// The marker line above a part, with git's name for that side ("" when
    /// it says nothing).
    Start(Part, String),
    Line(Part),
    End,
}

#[derive(Debug, Clone)]
pub struct Line {
    pub kind: Kind,
    pub old: Option<usize>,
    pub new: Option<usize>,
    /// Display text: no +/- sign, tabs expanded, no trailing CR.
    pub text: String,
    /// Index into `hunks`, or None outside any hunk.
    pub hunk: Option<usize>,
    /// Bytes of the original content in `raw` (no sign; tabs kept), for
    /// copying. Empty for hunk and meta rows.
    pub source: Range<usize>,
    /// Changed span (byte range of `text`) for paired removed/added lines.
    pub change: Option<Range<usize>>,
    /// Part of a conflict that is still to be solved.
    pub conflict: Option<Conflict>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitKind {
    Code,
    Hunk,
    Meta,
    Note,
    /// A conflict's marker line, over both sides.
    Conflict,
}

/// One row of the side-by-side view. `left`/`right` index into `lines`.
/// Hunk, conflict and file-level meta rows span both sides and use `left`; a note
/// ("No newline at end of file") sits on the side(s) it belongs to.
#[derive(Debug, Clone, Copy)]
pub struct SplitRow {
    pub kind: SplitKind,
    pub left: Option<usize>,
    pub right: Option<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct DiffDocument {
    /// git's output, untouched.
    pub raw: Vec<u8>,
    pub hunks: Vec<Hunk>,
    pub lines: Vec<Line>,
    pub split_rows: Vec<SplitRow>,
    pub truncated: bool,
    pub added: usize,
    pub removed: usize,
    /// Number of "diff " sections. A type change (symlink ↔ file) prints a
    /// deletion and an addition; a single hunk of those can't be staged alone.
    pub sections: usize,
    /// Longest display line in chars, for horizontal scrolling.
    pub max_columns: usize,
    /// Highest line number, for the gutter width.
    pub max_line_number: usize,
    /// The conflicts are a rebase's, where `Part::Ours` isn't the user's.
    pub rebasing: bool,
}

const HIDDEN_HEADER_PREFIXES: &[&str] = &[
    "diff --git ",
    "diff --cc ",
    "diff --combined ",
    "index ",
    "--- ",
    "+++ ",
    "similarity index ",
    "dissimilarity index ",
    "rename from ",
    "rename to ",
    "copy from ",
    "copy to ",
    "new file mode ",
    "deleted file mode ",
];

pub const MAX_LINES: usize = 20_000;

impl DiffDocument {
    /// No text changes (binary, empty, or mode-only diffs).
    pub fn is_empty(&self) -> bool {
        self.hunks.is_empty()
    }

    /// Hunks can be staged, unstaged or discarded one by one.
    pub fn supports_hunk_actions(&self) -> bool {
        self.sections <= 1 && !self.hunks.is_empty()
    }

    /// A patch with the file header and only hunk `index`, for `git apply`.
    /// Built from the raw bytes, never from decoded text.
    pub fn patch_for_hunk(&self, index: usize) -> Option<Vec<u8>> {
        let h = self.hunks.get(index)?;
        if h.file_header.is_empty() || h.file_header.end > self.raw.len() || h.body.end > self.raw.len() {
            return None;
        }
        let mut out = Vec::with_capacity(h.file_header.len() + h.body.len() + 16);
        out.extend_from_slice(&self.raw[h.file_header.clone()]);
        if out.last() != Some(&b'\n') {
            out.push(b'\n');
        }
        // Copy line by line: an empty line inside a hunk is a blank context
        // line printed by diff.suppressBlankEmpty and needs its space back.
        let body = &self.raw[h.body.clone()];
        let mut lines = body.split(|&b| b == b'\n').peekable();
        while let Some(l) = lines.next() {
            if lines.peek().is_none() && l.is_empty() {
                break; // after the final newline
            }
            if l.is_empty() {
                out.push(b' ');
            } else {
                out.extend_from_slice(l);
            }
            out.push(b'\n');
        }
        Some(out)
    }

    /// The original bytes of a line (tabs and non-UTF-8 kept, trailing CR
    /// dropped), for copying.
    pub fn source_text(&self, index: usize) -> String {
        let line = &self.lines[index];
        if line.source.is_empty() {
            return line.text.clone();
        }
        let mut bytes = &self.raw[line.source.clone()];
        if bytes.last() == Some(&b'\r') {
            bytes = &bytes[..bytes.len() - 1];
        }
        decode(bytes)
    }

    /// Number of rows in the unified (`split` false) or side-by-side view.
    pub fn row_count(&self, split: bool) -> usize {
        if split { self.split_rows.len() } else { self.lines.len() }
    }

    /// DiffCanvas.copy: the selected rows with their original content (tabs
    /// kept, no signs). Hunk headers and notes are left out unless nothing
    /// else is selected. In the split view `left` picks the side.
    pub fn selection_text(&self, split: bool, rows: std::ops::RangeInclusive<usize>, left: bool) -> String {
        let (mut code, mut other) = (Vec::new(), Vec::new());
        for r in rows {
            if !split {
                let Some(line) = self.lines.get(r) else { break };
                if matches!(line.kind, Kind::Hunk | Kind::Meta) {
                    other.push(line.text.clone());
                } else {
                    code.push(self.source_text(r));
                }
                continue;
            }
            let Some(row) = self.split_rows.get(r) else { break };
            let side = if left { row.left } else { row.right };
            match row.kind {
                SplitKind::Code => code.extend(side.map(|i| self.source_text(i))),
                SplitKind::Conflict => code.extend(row.left.map(|i| self.source_text(i))),
                SplitKind::Hunk | SplitKind::Meta => other.extend(row.left.map(|l| self.lines[l].text.clone())),
                SplitKind::Note => other.extend(side.map(|i| self.lines[i].text.clone())),
            }
        }
        (if code.is_empty() { other } else { code }).join("\n")
    }

    /// The hunk a row belongs to (its header or one of its lines).
    pub fn hunk_of_row(&self, split: bool, row: usize) -> Option<usize> {
        let line = if split {
            let r = self.split_rows.get(row)?;
            r.left.or(r.right)?
        } else {
            row
        };
        self.lines.get(line)?.hunk
    }

    /// First and last line number of a hunk on the new side, for messages.
    pub fn new_range_of_hunk(&self, index: usize) -> Option<(usize, usize)> {
        let nums = self.lines.iter().filter(|l| l.hunk == Some(index)).filter_map(|l| l.new.or(l.old));
        let (mut lo, mut hi) = (usize::MAX, 0);
        for n in nums {
            lo = lo.min(n);
            hi = hi.max(n);
        }
        (lo <= hi).then_some((lo, hi))
    }

    pub fn parse(data: Vec<u8>) -> DiffDocument {
        Self::parse_limited(data, MAX_LINES)
    }

    pub fn parse_limited(data: Vec<u8>, max_lines: usize) -> DiffDocument {
        let mut doc = DiffDocument { raw: data, ..Default::default() };
        parse_into(&mut doc, max_lines);
        if doc.truncated {
            doc.lines.push(Line {
                kind: Kind::Meta,
                old: None,
                new: None,
                text: format!("Diff too long, showing the first {max_lines} lines."),
                hunk: None,
                source: 0..0,
                change: None,
                conflict: None,
            });
        }
        doc.mark_conflicts();
        doc.pair_lines();
        doc
    }

    /// Finds the conflicts in a combined diff by git's marker lines, and
    /// marks what each side changed when the text before is there too.
    fn mark_conflicts(&mut self) {
        // The part the next lines belong to, and the lines of each so far.
        let mut part: Option<Part> = None;
        let mut theirs_start = 0;
        let mut found: [Vec<usize>; 3] = Default::default();
        for i in 0..self.lines.len() {
            let line = &self.lines[i];
            if !line.hunk.is_some_and(|h| self.hunks[h].header.starts_with("@@@")) {
                part = None;
                continue;
            }
            if matches!(line.kind, Kind::Hunk | Kind::Meta | Kind::Removed) {
                continue;
            }
            let next = match part {
                None => marker(&line.text, '<').map(|n| (Part::Ours, n)),
                Some(Part::Ours) => marker(&line.text, '|').map(|_| (Part::Before, String::new())).or_else(|| marker(&line.text, '=').map(|n| (Part::Theirs, n))),
                Some(Part::Before) => marker(&line.text, '=').map(|n| (Part::Theirs, n)),
                Some(Part::Theirs) => {
                    if let Some(name) = marker(&line.text, '>') {
                        self.lines[i].conflict = Some(Conflict::End);
                        self.lines[theirs_start].conflict = Some(Conflict::Start(Part::Theirs, name));
                        self.mark_changes(&found);
                        found = Default::default();
                        part = None;
                        continue;
                    }
                    None
                }
            };
            if let Some((p, name)) = next {
                if p == Part::Theirs {
                    theirs_start = i;
                }
                self.lines[i].conflict = Some(Conflict::Start(p, name));
                part = Some(p);
            } else if let Some(p) = part {
                self.lines[i].conflict = Some(Conflict::Line(p));
                found[p as usize].push(i);
            }
        }
    }

    /// What each side changed, line by line against the text before.
    fn mark_changes(&mut self, [ours, before, theirs]: &[Vec<usize>; 3]) {
        for side in [ours, theirs] {
            for (&b, &i) in before.iter().zip(side) {
                self.lines[i].change = changed_ranges(&self.lines[b].text, &self.lines[i].text).map(|(_, now)| now);
            }
        }
    }

    /// Builds split rows and pairs each run of removed lines with the added
    /// lines that follow it, marking the changed span of each pair.
    fn pair_lines(&mut self) {
        let mut removed_run: Vec<usize> = Vec::new();
        let mut added_run: Vec<usize> = Vec::new();
        let mut left_note: Option<usize> = None;
        let mut right_note: Option<usize> = None;
        let mut last_kind = Kind::Context;
        let mut rows: Vec<SplitRow> = Vec::with_capacity(self.lines.len());

        let flush = |lines: &mut Vec<Line>,
                     rows: &mut Vec<SplitRow>,
                     removed_run: &mut Vec<usize>,
                     added_run: &mut Vec<usize>,
                     left_note: &mut Option<usize>,
                     right_note: &mut Option<usize>| {
            let n = removed_run.len().max(added_run.len());
            for k in 0..n {
                let l = removed_run.get(k).copied();
                let r = added_run.get(k).copied();
                if let (Some(l), Some(r)) = (l, r) {
                    if let Some((a, b)) = changed_ranges(&lines[l].text, &lines[r].text) {
                        lines[l].change = Some(a);
                        lines[r].change = Some(b);
                    }
                }
                rows.push(SplitRow { kind: SplitKind::Code, left: l, right: r });
            }
            if left_note.is_some() || right_note.is_some() {
                rows.push(SplitRow { kind: SplitKind::Note, left: *left_note, right: *right_note });
            }
            removed_run.clear();
            added_run.clear();
            *left_note = None;
            *right_note = None;
        };

        for i in 0..self.lines.len() {
            let (kind, in_hunk) = (self.lines[i].kind, self.lines[i].hunk.is_some());
            macro_rules! f {
                () => {
                    flush(&mut self.lines, &mut rows, &mut removed_run, &mut added_run, &mut left_note, &mut right_note)
                };
            }
            match kind {
                Kind::Removed => {
                    if !added_run.is_empty() || right_note.is_some() {
                        f!();
                    }
                    removed_run.push(i);
                }
                Kind::Added if matches!(self.lines[i].conflict, Some(Conflict::Start(..) | Conflict::End)) => {
                    f!();
                    rows.push(SplitRow { kind: SplitKind::Conflict, left: Some(i), right: None });
                }
                Kind::Added => added_run.push(i),
                // "No newline at end of file" belongs to the side of the line
                // above it and shouldn't break a run.
                Kind::Meta if in_hunk => match last_kind {
                    Kind::Removed => left_note = Some(i),
                    Kind::Added => right_note = Some(i),
                    _ => {
                        left_note = Some(i);
                        right_note = Some(i);
                    }
                },
                Kind::Context => {
                    f!();
                    rows.push(SplitRow { kind: SplitKind::Code, left: Some(i), right: Some(i) });
                }
                Kind::Hunk => {
                    f!();
                    rows.push(SplitRow { kind: SplitKind::Hunk, left: Some(i), right: None });
                }
                Kind::Meta => {
                    f!();
                    rows.push(SplitRow { kind: SplitKind::Meta, left: Some(i), right: None });
                }
            }
            if kind != Kind::Meta {
                last_kind = kind;
            }
        }
        flush(&mut self.lines, &mut rows, &mut removed_run, &mut added_run, &mut left_note, &mut right_note);
        self.split_rows = rows;
    }
}

fn parse_into(doc: &mut DiffDocument, max_lines: usize) {
    let bytes = std::mem::take(&mut doc.raw);
    let (mut old_no, mut new_no) = (0usize, 0usize);
    // Lines still expected in a unified hunk.
    let (mut old_left, mut new_left) = (0isize, 0isize);
    // 2+ for combined diffs (conflicts).
    let mut sign_columns = 1usize;
    let mut in_hunk = false;
    let mut section_start = 0usize;
    let mut header_range = 0..0;

    let show = |doc: &mut DiffDocument, line: Line| {
        if doc.lines.len() >= max_lines {
            doc.truncated = true;
        } else {
            doc.lines.push(line);
        }
    };

    let count = bytes.len();
    let mut start = 0;
    while start < count {
        let end = bytes[start..].iter().position(|&b| b == b'\n').map_or(count, |p| start + p);
        let next = (end + 1).min(count);
        let line = &bytes[start..end];
        let first = line.first().copied();

        // Hunk header: "@@ -a,b +c,d @@" (or "@@@ … @@@" for combined diffs).
        if first == Some(b'@') && line.len() > 1 && line[1] == b'@' {
            if !in_hunk {
                header_range = section_start..start;
            }
            in_hunk = true;
            let ats = line.iter().take_while(|&&b| b == b'@').count();
            sign_columns = (ats - 1).max(1);
            let header = decode(line);
            let r = parse_hunk_ranges(&header);
            old_no = r.0;
            new_no = r.2;
            old_left = r.1 as isize;
            new_left = r.3 as isize;
            doc.hunks.push(Hunk {
                header: header.clone(),
                old_start: old_no,
                new_start: new_no,
                file_header: header_range.clone(),
                body: start..next,
                has_context: false,
            });
            let h = doc.hunks.len() - 1;
            show(doc, Line { kind: Kind::Hunk, old: None, new: None, text: header, hunk: Some(h), source: 0..0, change: None, conflict: None });
            start = next;
            continue;
        }

        if in_hunk {
            let h = doc.hunks.len() - 1;
            // Unified hunks end when the counts from the header are used up;
            // combined diffs go by the sign columns.
            let sign = matches!(first, None | Some(b'+') | Some(b'-') | Some(b' '));
            let is_content = if first == Some(b'\\') {
                true
            } else if sign_columns == 1 {
                (old_left > 0 || new_left > 0) && sign
            } else {
                sign
            };
            if is_content {
                doc.hunks[h].body.end = next;
                if first == Some(b'\\') {
                    let text = decode(&line[2.min(line.len())..]);
                    show(doc, Line { kind: Kind::Meta, old: None, new: None, text, hunk: Some(h), source: 0..0, change: None, conflict: None });
                    start = next;
                    continue;
                }
                if first.is_none() && sign_columns > 1 {
                    start = next;
                    continue;
                }
                let n = sign_columns.min(line.len());
                let signs = &line[..n];
                let body = display_text(&decode(&line[n..]));
                let source = (start + n)..end;
                doc.max_columns = doc.max_columns.max(body.chars().count());
                let combined = sign_columns > 1;
                if signs.contains(&b'+') {
                    doc.added += 1;
                    show(doc, Line { kind: Kind::Added, old: None, new: Some(new_no), text: body, hunk: Some(h), source, change: None, conflict: None });
                    new_no += 1;
                    new_left -= 1;
                } else if signs.contains(&b'-') {
                    doc.removed += 1;
                    let old = (!combined).then_some(old_no);
                    show(doc, Line { kind: Kind::Removed, old, new: None, text: body, hunk: Some(h), source, change: None, conflict: None });
                    old_no += 1;
                    old_left -= 1;
                } else {
                    // A bare empty line is a blank context line (diff.suppressBlankEmpty).
                    doc.hunks[h].has_context = true;
                    let old = (!combined).then_some(old_no);
                    show(doc, Line { kind: Kind::Context, old, new: Some(new_no), text: body, hunk: Some(h), source, change: None, conflict: None });
                    old_no += 1;
                    new_no += 1;
                    old_left -= 1;
                    new_left -= 1;
                }
                start = next;
                continue;
            }
            in_hunk = false;
        }

        // Outside a hunk: file header lines.
        let s = decode(line);
        if s.starts_with("diff ") {
            doc.sections += 1;
            section_start = start;
        }
        if !s.is_empty() && !HIDDEN_HEADER_PREFIXES.iter().any(|p| s.starts_with(p)) {
            show(doc, Line { kind: Kind::Meta, old: None, new: None, text: s, hunk: None, source: 0..0, change: None, conflict: None });
        }
        start = next;
    }
    doc.max_line_number = old_no.max(new_no);
    doc.raw = bytes;
}

/// What stands behind one of git's conflict markers: seven of `sign`, then
/// the side's name. HEAD says nothing to a reader, and of a commit's ID the
/// start is enough. (Conflicts inside the text before have longer markers.)
fn marker(line: &str, sign: char) -> Option<String> {
    let rest = line.strip_prefix(&*sign.to_string().repeat(7))?;
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    let name = rest.trim();
    Some(match name {
        "HEAD" => String::new(),
        id if id.len() >= 40 && id.bytes().all(|b| b.is_ascii_hexdigit()) => id[..7].to_string(),
        name => name.to_string(),
    })
}

/// Text for display: UTF-8 when valid, otherwise Latin-1 (every byte maps to
/// a character, so nothing is shown as U+FFFD and nothing is lost).
pub fn decode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

/// Starts and line counts of a hunk header ("@@ -12,5 +12,7 @@ ..."); a
/// missing count means 1. Combined diffs have several "-" ranges; the first
/// wins. Returns (old_start, old_count, new_start, new_count).
pub fn parse_hunk_ranges(line: &str) -> (usize, usize, usize, usize) {
    fn range(part: &str) -> Option<(usize, usize)> {
        let mut nums = part[1..].split(',');
        let a = nums.next()?.parse().ok()?;
        let b = match nums.next() {
            Some(b) => b.parse().unwrap_or(1),
            None => 1,
        };
        Some((a, b))
    }
    let mut old = None;
    let mut new = (0, 0);
    for part in line.split(' ').filter(|p| !p.is_empty()).skip(1) {
        if part.starts_with('-') && old.is_none() {
            if let Some(r) = range(part) {
                old = Some(r);
            }
        } else if part.starts_with('+') {
            if let Some(r) = range(part) {
                new = r;
                break;
            }
        }
    }
    let old = old.unwrap_or((0, 0));
    (old.0, old.1, new.0, new.1)
}

/// Drops a trailing CR and expands tabs to 4-column stops.
pub fn display_text(s: &str) -> String {
    let s = s.strip_suffix('\r').unwrap_or(s);
    if !s.contains('\t') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 8);
    let mut column = 0;
    for ch in s.chars() {
        if ch == '\t' {
            let n = 4 - column % 4;
            out.extend(std::iter::repeat_n(' ', n));
            column += n;
        } else {
            out.push(ch);
            column += 1;
        }
    }
    out
}

/// Changed span of two similar lines: everything between the common prefix
/// and the common suffix, as byte ranges on char boundaries. None when the
/// lines share nothing but whitespace. (The Mac version also snaps to
/// grapheme clusters; here combining marks may split from their letter.)
pub fn changed_ranges(a: &str, b: &str) -> Option<(Range<usize>, Range<usize>)> {
    let x: Vec<char> = a.chars().collect();
    let y: Vec<char> = b.chars().collect();
    let mut p = 0;
    while p < x.len() && p < y.len() && x[p] == y[p] {
        p += 1;
    }
    let mut s = 0;
    while s < x.len() - p && s < y.len() - p && x[x.len() - 1 - s] == y[y.len() - 1 - s] {
        s += 1;
    }
    let common = x[..p].iter().chain(&x[x.len() - s..]);
    if !common.clone().any(|&c| c != ' ' && c != '\t') {
        return None;
    }
    if x.len() - p - s == 0 && y.len() - p - s == 0 {
        return None;
    }
    let byte = |v: &[char], i: usize| v[..i].iter().map(|c| c.len_utf8()).sum::<usize>();
    Some((byte(&x, p)..byte(&x, x.len() - s), byte(&y, p)..byte(&y, y.len() - s)))
}

#[cfg(test)]
mod tests {
    //! Ported from Tests/GitCoworkCoreTests/DiffTests.swift. Hunk patches are
    //! checked against real `git apply` in throwaway repos.
    use super::*;
    use std::io::Write;
    use std::path::{Path, PathBuf};

    #[test]
    fn copies_selected_rows_like_the_canvas() {
        let raw = b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n keep\n-\told\n+\tnew\n same\n".to_vec();
        let d = DiffDocument::parse(raw);
        let n = d.lines.len();
        // Hunk header and code: only the code, tabs kept, no signs.
        assert_eq!(d.selection_text(false, 0..=n - 1, false), "keep\n\told\n\tnew\nsame");
        // Only the header: its text.
        let h = (0..n).find(|&i| d.lines[i].kind == Kind::Hunk).unwrap();
        assert_eq!(d.selection_text(false, h..=h, false), d.lines[h].text);
        // Split: one side.
        let rows = d.row_count(true);
        assert_eq!(d.selection_text(true, 0..=rows - 1, true), "keep\n\told\nsame");
        assert_eq!(d.selection_text(true, 0..=rows - 1, false), "keep\n\tnew\nsame");
        assert_eq!(d.hunk_of_row(false, h), Some(0));
        assert_eq!(d.hunk_of_row(true, rows - 1), Some(0));
    }
    use std::process::{Command, Stdio};

    fn git(args: &[&str], dir: &Path, input: Option<&[u8]>) -> Vec<u8> {
        let mut p = Command::new("git")
            .args(["-c", "core.autocrlf=false", "-c", "user.name=T", "-c", "user.email=t@x", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        if let Some(input) = input {
            p.stdin.take().unwrap().write_all(input).unwrap();
        }
        let out = p.wait_with_output().unwrap();
        assert!(out.status.success() || args[0] == "diff", "git {}", args.join(" "));
        out.stdout
    }

    struct TempRepo(PathBuf);
    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A fresh repo with f.txt committed as `base` and then changed to `changed` (unstaged).
    fn repo(base: &[u8], changed: &[u8]) -> TempRepo {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("gc-diff-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git(&["init", "-q"], &dir, None);
        std::fs::write(dir.join("f.txt"), base).unwrap();
        git(&["add", "."], &dir, None);
        git(&["commit", "-qm", "base"], &dir, None);
        std::fs::write(dir.join("f.txt"), changed).unwrap();
        TempRepo(dir)
    }

    /// Same flags the app uses for working-copy diffs.
    fn working_diff(dir: &Path, cached: bool) -> Vec<u8> {
        let mut args = vec!["diff", "--no-color", "--no-ext-diff", "--no-textconv", "-U3"];
        if cached {
            args.push("--cached");
        }
        args.extend(["--", "f.txt"]);
        git(&args, dir, None)
    }

    fn lines(n: std::ops::RangeInclusive<usize>, change: &[usize], suffix: &str) -> Vec<u8> {
        n.map(|i| if change.contains(&i) { format!("line {i} changed{suffix}\n") } else { format!("line {i}{suffix}\n") })
            .collect::<String>()
            .into_bytes()
    }

    #[test]
    fn parses_line_numbers_and_counts() {
        let text = "diff --git a/f b/f\nindex 1..2 100644\n--- a/f\n+++ b/f\n@@ -10,3 +10,4 @@ func x()\n same\n-old\n+new\n+added\n end";
        let doc = DiffDocument::parse(text.into());
        assert_eq!(doc.hunks.len(), 1);
        assert!(doc.added == 2 && doc.removed == 1);
        let code: Vec<_> = doc.lines.iter().filter(|l| l.kind != Kind::Hunk && l.kind != Kind::Meta).collect();
        let kinds: Vec<_> = code.iter().map(|l| l.kind).collect();
        assert_eq!(kinds, [Kind::Context, Kind::Removed, Kind::Added, Kind::Added, Kind::Context]);
        assert!(code[0].old == Some(10) && code[0].new == Some(10));
        assert_eq!(code[1].old, Some(11));
        assert_eq!(code[3].new, Some(12));
        assert!(code[4].old == Some(12) && code[4].new == Some(13));
    }

    /// A conflict in f.txt, as git writes it with this merge.conflictStyle.
    fn conflict(style: &str) -> DiffDocument {
        let r = repo("Offer\n\nPrice: 10 €\n\nEnd\n".as_bytes(), "Offer\n\nPrice: 10 € incl. VAT\n\nEnd\n".as_bytes());
        git(&["branch", "-M", "main"], &r.0, None);
        git(&["checkout", "-qb", "server"], &r.0, None);
        git(&["commit", "-qam", "server"], &r.0, None);
        git(&["checkout", "-q", "main"], &r.0, None);
        std::fs::write(r.0.join("f.txt"), "Offer\n\nPrice: 12 €\n\nEnd\n").unwrap();
        git(&["commit", "-qam", "here"], &r.0, None);
        // Fails by design, like the diff the helper lets pass.
        let style = format!("merge.conflictStyle={style}");
        let _ = Command::new("git").args(["-c", &style, "-c", "user.name=T", "-c", "user.email=t@x", "merge", "-q", "server"]).current_dir(&r.0).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        DiffDocument::parse(working_diff(&r.0, false))
    }

    #[test]
    fn a_conflict_has_its_parts() {
        use Conflict::{End, Start};
        let parts = |d: &DiffDocument| d.lines.iter().filter_map(|l| l.conflict.clone().map(|c| (c, l.text.clone()))).collect::<Vec<_>>();
        let line = |p, t: &str| (Conflict::Line(p), t.to_string());

        let d = conflict("merge");
        let got = parts(&d);
        assert_eq!(got.iter().map(|g| &g.0).collect::<Vec<_>>(), [&Start(Part::Ours, String::new()), &Conflict::Line(Part::Ours), &Start(Part::Theirs, "server".into()), &Conflict::Line(Part::Theirs), &End]);
        assert!(d.lines.iter().all(|l| l.change.is_none()));

        for style in ["diff3", "zdiff3"] {
            let d = conflict(style);
            let got = parts(&d);
            assert_eq!(got.len(), 7, "{style}: {got:?}");
            assert_eq!(got[1], line(Part::Ours, "Price: 12 €"));
            assert_eq!(got[2].0, Start(Part::Before, String::new()));
            assert_eq!(got[3], line(Part::Before, "Price: 10 €"));
            assert_eq!(got[5], line(Part::Theirs, "Price: 10 € incl. VAT"));
            // What each side changed.
            let changed = |p| d.lines.iter().find(|l| l.conflict == Some(Conflict::Line(p))).map(|l| &l.text[l.change.clone().unwrap_or(0..0)]).unwrap();
            assert_eq!((changed(Part::Ours), changed(Part::Before), changed(Part::Theirs)), ("2", "", " incl. VAT"));
            // Side by side, the markers go over both; a copy keeps them.
            assert_eq!(d.split_rows.iter().filter(|r| r.kind == SplitKind::Conflict).count(), 4);
            let all = |split| d.selection_text(split, 0..=d.row_count(split) - 1, false);
            assert_eq!(all(true), all(false));
            assert!(all(false).contains("\n=======\nPrice: 10 € incl. VAT\n>>>>>>> server\n"));
        }
    }

    #[test]
    fn only_markers_in_a_conflict_count() {
        assert_eq!(marker("<<<<<<< HEAD", '<').as_deref(), Some(""));
        assert_eq!(marker(">>>>>>> 0123456789abcdef0123456789abcdef01234567", '>').as_deref(), Some("0123456"));
        assert_eq!(marker(">>>>>>> 0123456 (Fix é)", '>').as_deref(), Some("0123456 (Fix é)"));
        assert_eq!(marker("<<<<<<<<< Temporary merge branch 1", '<'), None);
        // A heading underlined with = in a plain diff.
        let d = DiffDocument::parse("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -0,0 +1,3 @@\n+<<<<<<< a\n+Heading\n+=======\n".into());
        assert!(d.lines.iter().all(|l| l.conflict.is_none()));
    }

    #[test]
    fn splits_crlf_lines() {
        let doc = DiffDocument::parse("diff --git a/f b/f\r\n--- a/f\r\n+++ b/f\r\n@@ -1 +1 @@\r\n-a\r\n+b\r\n".into());
        assert!(doc.added == 1 && doc.removed == 1);
        assert!(doc.lines.iter().any(|l| l.kind == Kind::Added && l.text == "b"));
    }

    #[test]
    fn empty_for_binary() {
        let doc = DiffDocument::parse("diff --git a/x.png b/x.png\nBinary files a/x.png and b/x.png differ\n".into());
        assert!(doc.is_empty());
    }

    #[test]
    fn truncates_long_diffs() {
        let body: Vec<String> = (1..=50).map(|i| format!("+l{i}")).collect();
        let text = format!("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -0,0 +1,50 @@\n{}", body.join("\n"));
        let doc = DiffDocument::parse_limited(text.into(), 10);
        assert!(doc.truncated);
    }

    #[test]
    fn intra_line_change_range() {
        let (a, b) = changed_ranges("let value = 1", "let value = 2").unwrap();
        assert_eq!(a, 12..13);
        assert_eq!(b, 12..13);
    }

    #[test]
    fn split_rows_pair_removed_with_added() {
        let text = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n-a = 1\n-b\n+a = 2\n c";
        let doc = DiffDocument::parse(text.into());
        let code: Vec<_> = doc.split_rows.iter().filter(|r| r.kind == SplitKind::Code).collect();
        assert_eq!(code.len(), 3);
        assert!(code[0].left.is_some() && code[0].right.is_some());
        assert!(code[1].left.is_some() && code[1].right.is_none());
        let l = code[0].left.unwrap();
        assert_eq!(doc.lines[l].change, Some(4..5));
    }

    #[test]
    fn stages_one_hunk_of_two() {
        let r = repo(&lines(1..=30, &[], ""), &lines(1..=30, &[3, 25], ""));
        let doc = DiffDocument::parse(working_diff(&r.0, false));
        assert_eq!(doc.hunks.len(), 2);
        let patch = doc.patch_for_hunk(1).unwrap();
        git(&["apply", "--cached", "-"], &r.0, Some(&patch));
        let staged = String::from_utf8(working_diff(&r.0, true)).unwrap();
        assert!(staged.contains("+line 25 changed"));
        assert!(!staged.contains("line 3 changed"));
    }

    /// Unstage = reverse-apply the staged hunk to the index.
    #[test]
    fn unstages_a_hunk() {
        let r = repo(&lines(1..=30, &[], ""), &lines(1..=30, &[3, 25], ""));
        git(&["add", "f.txt"], &r.0, None);
        let doc = DiffDocument::parse(working_diff(&r.0, true));
        let patch = doc.patch_for_hunk(0).unwrap();
        git(&["apply", "--cached", "--reverse", "-"], &r.0, Some(&patch));
        let staged = String::from_utf8(working_diff(&r.0, true)).unwrap();
        assert!(!staged.contains("line 3 changed"));
        assert!(staged.contains("line 25 changed"));
    }

    /// Discard = reverse-apply to the working tree; the other hunk stays.
    #[test]
    fn discards_a_hunk() {
        let r = repo(&lines(1..=30, &[], ""), &lines(1..=30, &[3, 25], ""));
        let doc = DiffDocument::parse(working_diff(&r.0, false));
        git(&["apply", "--reverse", "-"], &r.0, Some(&doc.patch_for_hunk(0).unwrap()));
        let file = std::fs::read_to_string(r.0.join("f.txt")).unwrap();
        assert!(!file.contains("line 3 changed"));
        assert!(file.contains("line 25 changed"));
    }

    /// Non-UTF-8 bytes must reach the index byte for byte.
    #[test]
    fn keeps_latin1_bytes() {
        let mut changed = lines(1..=10, &[], "");
        changed.extend_from_slice(&[0x63, 0x61, 0x66, 0xE9, 0x0A]); // "café" in Latin-1
        let r = repo(&lines(1..=10, &[], ""), &changed);
        let doc = DiffDocument::parse(working_diff(&r.0, false));
        assert!(doc.lines.iter().any(|l| l.text == "café"));
        git(&["apply", "--cached", "-"], &r.0, Some(&doc.patch_for_hunk(0).unwrap()));
        assert_eq!(git(&["show", ":f.txt"], &r.0, None), changed);
    }

    #[test]
    fn crlf_and_missing_final_newline() {
        let mut changed = lines(1..=6, &[2], "\r");
        changed.extend_from_slice(b"no newline at end");
        let r = repo(&lines(1..=6, &[], "\r"), &changed);
        let doc = DiffDocument::parse(working_diff(&r.0, false));
        git(&["apply", "--cached", "-"], &r.0, Some(&doc.patch_for_hunk(0).unwrap()));
        assert_eq!(git(&["show", ":f.txt"], &r.0, None), changed);
    }
}
