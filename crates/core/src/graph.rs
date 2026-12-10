//! Port of GitCoworkCore/GraphLayout.swift: assigns each commit a lane and
//! works out the lines to draw. Input must list children before parents
//! (`git log --date-order`). Lanes never move sideways, so a line is either
//! straight down or a single bend from a commit to its parent's lane.
//!
//! Lane assignment is the same as on the Mac. Only the storage differs: a
//! lane that just passes through rows (a straight line from top to bottom,
//! the bulk of all lines in a busy repository) is kept as one span over many
//! rows instead of one line per row. On git/git that is 2.4 million lines
//! fewer for 20 000 commits.

use std::ops::Range;

use crate::git::Commit;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Anchor {
    Top,
    Middle,
    Bottom,
}

/// A line in one row that starts or ends at that row's commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GraphLine {
    pub color: u32,
    pub from_lane: u16,
    pub to_lane: u16,
    pub from: Anchor,
    pub to: Anchor,
}

/// A lane passing straight through rows `start..=end`.
#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    pub color: u32,
    pub lane: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct GraphRow {
    pub color: u32,
    lines_start: u32,
    pub lane: u16,
    lines_len: u16,
    pub lane_count: u16,
}

#[derive(Default)]
pub struct Graph {
    pub rows: Vec<GraphRow>,
    lines: Vec<GraphLine>,
    /// Sorted by `start`.
    spans: Vec<Span>,
    pub max_lanes: usize,
}

impl Graph {
    pub fn lines(&self, row: usize) -> &[GraphLine] {
        let r = &self.rows[row];
        &self.lines[r.lines_start as usize..(r.lines_start as usize + r.lines_len as usize)]
    }

    /// Spans that cross any row in `rows`, in the order they were opened.
    pub fn spans_in(&self, rows: Range<usize>) -> Vec<Span> {
        let (lo, hi) = (rows.start as u32, rows.end.saturating_sub(1) as u32);
        let open_before = self.spans.partition_point(|s| s.start <= hi);
        self.spans[..open_before].iter().filter(|s| s.end >= lo).copied().collect()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Lanes (with colors) entering `row` from the top, by lane: the lines a
    /// WIP row above this commit draws straight through. Covers both lines
    /// that end at the commit and spans passing it.
    pub fn top_lanes(&self, row: usize) -> Vec<(u16, u32)> {
        let mut out: Vec<(u16, u32)> =
            self.lines(row).iter().filter(|l| l.from == Anchor::Top).map(|l| (l.from_lane, l.color)).collect();
        let r = row as u32;
        let open = self.spans.partition_point(|s| s.start <= r);
        out.extend(self.spans[..open].iter().filter(|s| s.end >= r).map(|s| (s.lane, s.color)));
        out.sort_by_key(|x| x.0);
        out.dedup_by_key(|x| x.0);
        out
    }
}

pub fn layout(commits: &[Commit]) -> Graph {
    let mut lanes: Vec<Option<&str>> = Vec::new();
    let mut lane_colors: Vec<u32> = Vec::new();
    let mut open_span: Vec<Option<usize>> = Vec::new();
    let mut next_color = 0u32;
    let mut g = Graph { rows: Vec::with_capacity(commits.len()), ..Default::default() };

    fn free_lane(lanes: &mut Vec<Option<&str>>, colors: &mut Vec<u32>) -> usize {
        if let Some(i) = lanes.iter().position(Option::is_none) {
            return i;
        }
        lanes.push(None);
        colors.push(0);
        lanes.len() - 1
    }

    for (r, commit) in commits.iter().enumerate() {
        let r = r as u32;
        let lines_start = g.lines.len();
        let width_before = lanes.len();

        let (lane, is_tip) = match lanes.iter().position(|w| *w == Some(commit.id.as_str())) {
            Some(i) => (i, false),
            None => {
                let i = free_lane(&mut lanes, &mut lane_colors);
                lanes[i] = Some(commit.id.as_str());
                lane_colors[i] = next_color;
                next_color += 1;
                (i, true)
            }
        };
        let color = lane_colors[lane];

        // Lines coming in from the row above.
        for (j, waiting) in lanes.iter().enumerate() {
            let Some(waiting) = waiting else { continue };
            if *waiting == commit.id {
                if j == lane && is_tip {
                    continue;
                }
                g.lines.push(GraphLine {
                    from_lane: j as u16,
                    from: Anchor::Top,
                    to_lane: lane as u16,
                    to: Anchor::Middle,
                    color: lane_colors[j],
                });
            } else {
                // Passing straight through: extend the lane's span or open one.
                if open_span.len() <= j {
                    open_span.resize(j + 1, None);
                }
                let c = lane_colors[j];
                match open_span[j] {
                    Some(si) if g.spans[si].end + 1 == r && g.spans[si].color == c => g.spans[si].end = r,
                    _ => {
                        g.spans.push(Span { start: r, end: r, color: c, lane: j as u16 });
                        open_span[j] = Some(g.spans.len() - 1);
                    }
                }
            }
        }

        // Other lanes that were also waiting for this commit end here.
        for j in 0..lanes.len() {
            if j != lane && lanes[j] == Some(commit.id.as_str()) {
                lanes[j] = None;
            }
        }

        // Lines going out to the parents.
        if let Some(first) = commit.parents.first() {
            lanes[lane] = Some(first.as_str());
            g.lines.push(GraphLine {
                from_lane: lane as u16,
                from: Anchor::Middle,
                to_lane: lane as u16,
                to: Anchor::Bottom,
                color,
            });
            for parent in commit.parents.iter().skip(1) {
                let target = match lanes.iter().position(|w| *w == Some(parent.as_str())) {
                    Some(k) => k,
                    None => {
                        let t = free_lane(&mut lanes, &mut lane_colors);
                        lanes[t] = Some(parent.as_str());
                        lane_colors[t] = next_color;
                        next_color += 1;
                        t
                    }
                };
                g.lines.push(GraphLine {
                    from_lane: lane as u16,
                    from: Anchor::Middle,
                    to_lane: target as u16,
                    to: Anchor::Bottom,
                    color: lane_colors[target],
                });
            }
        } else {
            lanes[lane] = None;
        }

        let width_after = lanes.len();
        while matches!(lanes.last(), Some(None)) {
            lanes.pop();
            lane_colors.pop();
        }

        let lane_count = width_before.max(width_after).max(lane + 1);
        g.max_lanes = g.max_lanes.max(lane_count);
        g.rows.push(GraphRow {
            color,
            lines_start: lines_start as u32,
            lane: lane as u16,
            lines_len: (g.lines.len() - lines_start) as u16,
            lane_count: lane_count as u16,
        });
    }
    g.lines.shrink_to_fit();
    g.spans.shrink_to_fit();
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GraphLayout.swift as first ported: every line stored per row. The
    /// compact layout must draw exactly these lines.
    fn reference(commits: &[Commit]) -> Vec<(usize, Vec<GraphLine>)> {
        let mut lanes: Vec<Option<&str>> = Vec::new();
        let mut lane_colors: Vec<u32> = Vec::new();
        let mut next_color = 0u32;
        let mut rows = Vec::new();
        fn free_lane(lanes: &mut Vec<Option<&str>>, colors: &mut Vec<u32>) -> usize {
            if let Some(i) = lanes.iter().position(Option::is_none) {
                return i;
            }
            lanes.push(None);
            colors.push(0);
            lanes.len() - 1
        }
        let l = |f: usize, fa, t: usize, ta, c| GraphLine { from_lane: f as u16, from: fa, to_lane: t as u16, to: ta, color: c };
        for commit in commits {
            let mut lines = Vec::new();
            let (lane, is_tip) = match lanes.iter().position(|w| *w == Some(commit.id.as_str())) {
                Some(i) => (i, false),
                None => {
                    let i = free_lane(&mut lanes, &mut lane_colors);
                    lanes[i] = Some(commit.id.as_str());
                    lane_colors[i] = next_color;
                    next_color += 1;
                    (i, true)
                }
            };
            let color = lane_colors[lane];
            for (j, waiting) in lanes.iter().enumerate() {
                let Some(waiting) = waiting else { continue };
                if *waiting == commit.id {
                    if j == lane && is_tip {
                        continue;
                    }
                    lines.push(l(j, Anchor::Top, lane, Anchor::Middle, lane_colors[j]));
                } else {
                    lines.push(l(j, Anchor::Top, j, Anchor::Bottom, lane_colors[j]));
                }
            }
            for j in 0..lanes.len() {
                if j != lane && lanes[j] == Some(commit.id.as_str()) {
                    lanes[j] = None;
                }
            }
            if let Some(first) = commit.parents.first() {
                lanes[lane] = Some(first.as_str());
                lines.push(l(lane, Anchor::Middle, lane, Anchor::Bottom, color));
                for parent in commit.parents.iter().skip(1) {
                    let target = match lanes.iter().position(|w| *w == Some(parent.as_str())) {
                        Some(k) => k,
                        None => {
                            let t = free_lane(&mut lanes, &mut lane_colors);
                            lanes[t] = Some(parent.as_str());
                            lane_colors[t] = next_color;
                            next_color += 1;
                            t
                        }
                    };
                    lines.push(l(lane, Anchor::Middle, target, Anchor::Bottom, lane_colors[target]));
                }
            } else {
                lanes[lane] = None;
            }
            while matches!(lanes.last(), Some(None)) {
                lanes.pop();
                lane_colors.pop();
            }
            rows.push((lane, lines));
        }
        rows
    }

    fn check(commits: &[Commit]) {
        let g = layout(commits);
        let want = reference(commits);
        assert_eq!(g.len(), want.len());
        let spans = g.spans_in(0..g.len());
        for (ix, (lane, lines)) in want.iter().enumerate() {
            assert_eq!(g.rows[ix].lane as usize, *lane, "row {ix}");
            let mut got: Vec<GraphLine> = g.lines(ix).to_vec();
            for s in spans.iter().filter(|s| s.start as usize <= ix && ix <= s.end as usize) {
                got.push(GraphLine { from_lane: s.lane, from: Anchor::Top, to_lane: s.lane, to: Anchor::Bottom, color: s.color });
            }
            let mut want = lines.clone();
            got.sort();
            want.sort();
            assert_eq!(got, want, "row {ix}");
        }
        // top_lanes is the reference's top-anchored lines, one per lane
        // (HistoryTable.wipRowInfo).
        for (ix, (_, lines)) in want.iter().enumerate() {
            let mut top: Vec<(u16, u32)> = lines.iter().filter(|l| l.from == Anchor::Top).map(|l| (l.from_lane, l.color)).collect();
            top.sort_by_key(|x| x.0);
            top.dedup_by_key(|x| x.0);
            assert_eq!(g.top_lanes(ix), top, "top lanes of row {ix}");
        }
        // spans_in over a window returns every span that touches it.
        let mid = g.len() / 2;
        let window = mid..(mid + 30).min(g.len());
        let all = g.spans_in(0..g.len());
        let some = g.spans_in(window.clone());
        let expected = all.iter().filter(|s| s.start as usize <= window.end.saturating_sub(1) && s.end as usize >= window.start).count();
        assert_eq!(some.len(), expected);
    }

    fn commit(id: &str, parents: &[&str]) -> Commit {
        Commit {
            id: id.into(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            author: String::new(),
            email: String::new(),
            time: 0,
            stamp: String::new(),
            short_date: String::new(),
            subject: String::new(),
            body: String::new(),
            refs: vec![],
            badges: vec![],
        }
    }

    #[test]
    fn synthetic_merges_and_branches() {
        // Two branches, a merge, an octopus merge and a root that ends a lane.
        let commits = vec![
            commit("m2", &["m1", "f2", "g1"]),
            commit("f2", &["f1"]),
            commit("m1", &["a3", "x1"]),
            commit("g1", &["a2"]),
            commit("x1", &["a2"]),
            commit("f1", &["a3"]),
            commit("a3", &["a2"]),
            commit("a2", &["a1"]),
            commit("orphan", &[]),
            commit("a1", &[]),
        ];
        check(&commits);
    }

    /// The real history of this repository: branches and their merges.
    /// (Until 2026-12-10 the Mac app's history, from its submodule.)
    #[test]
    fn own_repo_history() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        if !path.join(".git").exists() {
            eprintln!("not a git checkout, skipped");
            return;
        }
        let repo = crate::git::Repo::load(&path, 5_000);
        check(&repo.commits);
    }

    /// Set GRAPH_TEST_REPO to a big repository to check it too.
    #[test]
    fn big_repo_from_env() {
        let Ok(path) = std::env::var("GRAPH_TEST_REPO") else { return };
        let repo = crate::git::Repo::load(std::path::Path::new(&path), 20_000);
        check(&repo.commits);
    }
}
