//! Rows of the history list: commits plus the "// WIP" rows of the working
//! copy and of other worktrees, each placed above the commit it was made on.
//! Ported from HistoryTable.rebuildRows / place / wipRowInfo and
//! HistoryRows.swift. Stash rows come later.

use std::collections::HashMap;

use crate::graph::Graph;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryRow {
    /// This worktree's uncommitted changes.
    Wip,
    /// Another worktree's uncommitted changes (index into Repo::worktrees).
    OtherWip(usize),
    /// A stash (index into Repo::stashes), above the commit it was made on.
    Stash(usize),
    /// Index into Repo::commits.
    Commit(usize),
}

/// Drawing info for a WIP row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WipInfo {
    /// Commit index the row sits above (the worktree's HEAD).
    pub target: Option<usize>,
    /// Lane of the dashed node. The WIP nearest the commit uses the commit's
    /// lane; others on the same commit get a free lane of their own, so WIP
    /// rows never chain into each other.
    pub lane: usize,
    pub color: u32,
    /// Lanes entering the target row from the top; drawn straight through.
    pub pass_through: Vec<(usize, u32)>,
    /// Dashed lines of WIP rows higher up that pass this row on their way
    /// to the commit.
    pub dashed_through: Vec<(usize, u32)>,
    pub branch: Option<String>,
    pub changes: usize,
    /// Drawn as a dashed square with a tray instead of a ring.
    pub stash: bool,
}

/// A dashed WIP line that enters a commit row from the top in `lane` and
/// bends into the commit's node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WipJoin {
    pub lane: usize,
    pub color: u32,
    pub dimmed: bool,
}

/// What the rows are built from.
pub struct WipSource {
    /// Changed files in this worktree.
    pub changes: usize,
    /// A merge, rebase… waits to be continued: the row stays even when no
    /// change is left (a conflict resolved to what was there before), or
    /// nothing would lead to Continue and Abort.
    pub in_progress: bool,
    /// Commit index of this worktree's HEAD, if loaded.
    pub head: Option<usize>,
    /// Other worktrees with changes or a stopped operation: (worktree index, branch, changes,
    /// commit index of its HEAD).
    pub others: Vec<(usize, Option<String>, usize, usize)>,
    /// Stashes on loaded commits: (stash index, branch, commit index), newest first.
    pub stashes: Vec<(usize, Option<String>, usize)>,
}

#[derive(Default)]
pub struct HistoryRows {
    pub rows: Vec<HistoryRow>,
    /// Keyed by row index.
    pub wip: HashMap<usize, WipInfo>,
    /// Keyed by commit index.
    pub joins: HashMap<usize, Vec<WipJoin>>,
    /// Row of each commit.
    commit_rows: Vec<u32>,
    /// Graph width in lanes, grown by WIP lanes.
    pub max_lanes: usize,
}

impl HistoryRows {
    pub fn build(graph: &Graph, src: &WipSource) -> HistoryRows {
        let mut out = HistoryRows { max_lanes: graph.max_lanes.max(1), ..Default::default() };
        out.rows.reserve(graph.len() + 1 + src.others.len());

        // WIP rows waiting to be placed above a commit; None = top of the list.
        let mut above: HashMap<Option<usize>, Vec<(HistoryRow, WipInfo)>> = HashMap::new();
        // Stashes first, so they sit furthest from their commit, newest on top.
        for (ix, branch, commit) in &src.stashes {
            let mut w = wip_row_info(graph, Some(*commit));
            w.stash = true;
            w.branch = branch.clone();
            above.entry(Some(*commit)).or_default().push((HistoryRow::Stash(*ix), w));
        }
        for (wt, branch, changes, head) in &src.others {
            let mut w = wip_row_info(graph, Some(*head));
            w.branch = branch.clone();
            w.changes = *changes;
            above.entry(Some(*head)).or_default().push((HistoryRow::OtherWip(*wt), w));
        }
        if src.changes > 0 || src.in_progress {
            // Closest to HEAD, below other worktrees on the same commit.
            above.entry(src.head).or_default().push((HistoryRow::Wip, wip_row_info(graph, src.head)));
        }

        out.place(graph, above.remove(&None), None);
        out.commit_rows.reserve(graph.len());
        for i in 0..graph.len() {
            out.place(graph, above.remove(&Some(i)), Some(i));
            out.commit_rows.push(out.rows.len() as u32);
            out.rows.push(HistoryRow::Commit(i));
        }
        out
    }

    /// Several WIP rows on one commit: the nearest keeps the commit's lane,
    /// the others get free lanes to its right and join the node directly.
    /// When the commit's own lane goes on above it, even the nearest moves
    /// aside, so that line stays solid.
    fn place(&mut self, graph: &Graph, list: Option<Vec<(HistoryRow, WipInfo)>>, target: Option<usize>) {
        let Some(mut list) = list else { return };
        if let Some(t) = target.filter(|&t| t < graph.len()) {
            let g = &graph.rows[t];
            let commit_lane = g.lane as usize;
            let lane_goes_on = list[0].1.pass_through.iter().any(|p| p.0 == commit_lane);
            if list.len() > 1 || lane_goes_on {
                let mut taken: Vec<usize> = list[0].1.pass_through.iter().map(|p| p.0).collect();
                taken.push(commit_lane);
                let mut lane = commit_lane;
                let mut joins = Vec::new();
                let first = list.len() as isize - if lane_goes_on { 1 } else { 2 };
                let mut k = first;
                while k >= 0 {
                    loop {
                        lane += 1;
                        if !taken.contains(&lane) {
                            break;
                        }
                    }
                    let item = &mut list[k as usize];
                    item.1.lane = lane;
                    let dimmed = matches!(item.0, HistoryRow::OtherWip(_));
                    joins.push(WipJoin { lane, color: item.1.color, dimmed });
                    self.max_lanes = self.max_lanes.max(lane + 1);
                    k -= 1;
                }
                self.joins.insert(t, joins);
                for k in 1..list.len() {
                    let through: Vec<(usize, u32)> = list[..k].iter().map(|x| (x.1.lane, x.1.color)).collect();
                    list[k].1.dashed_through = through;
                }
            }
        }
        for (row, w) in list {
            self.wip.insert(self.rows.len(), w);
            self.rows.push(row);
        }
    }

    /// Only the given commits, no WIP rows: what a search shows (one lane
    /// wide, HistoryColumns.autoSizeGraphColumn).
    pub fn filtered(commits: &[usize], total: usize, max_lanes: usize) -> HistoryRows {
        let mut out = HistoryRows { max_lanes: max_lanes.max(1), ..Default::default() };
        out.commit_rows = vec![u32::MAX; total];
        for &i in commits {
            if i < total {
                out.commit_rows[i] = out.rows.len() as u32;
            }
            out.rows.push(HistoryRow::Commit(i));
        }
        out
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn row_of_commit(&self, commit: usize) -> Option<usize> {
        self.commit_rows.get(commit).filter(|&&r| r != u32::MAX).map(|&r| r as usize)
    }

    pub fn wip_row(&self) -> Option<usize> {
        self.rows.iter().position(|r| *r == HistoryRow::Wip)
    }

    /// Commits shown in `rows` (a range of list rows), for span lookups.
    pub fn commit_range(&self, rows: std::ops::Range<usize>) -> std::ops::Range<usize> {
        let first = self.rows[rows.start.min(self.rows.len())..]
            .iter()
            .find_map(|r| if let HistoryRow::Commit(i) = r { Some(*i) } else { None });
        let last = self.rows[..rows.end.min(self.rows.len())]
            .iter()
            .rev()
            .find_map(|r| if let HistoryRow::Commit(i) = r { Some(*i) } else { None });
        match (first, last) {
            (Some(a), Some(b)) if a <= b => a..b + 1,
            // Only WIP rows visible: the commit right below them.
            (Some(a), _) => a..a + 1,
            _ => 0..0,
        }
    }
}

fn wip_row_info(graph: &Graph, target: Option<usize>) -> WipInfo {
    let empty = WipInfo {
        target,
        lane: 0,
        color: 0,
        pass_through: Vec::new(),
        dashed_through: Vec::new(),
        branch: None,
        changes: 0,
        stash: false,
    };
    let Some(t) = target.filter(|&t| t < graph.len()) else { return empty };
    let g = &graph.rows[t];
    WipInfo {
        lane: g.lane as usize,
        color: g.color,
        pass_through: graph.top_lanes(t).into_iter().map(|(l, c)| (l as usize, c)).collect(),
        ..empty
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Commit;
    use crate::graph::layout;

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

    /// The demo repository of the Mac screenshot: main on top, then the
    /// claude/fix-login branch, codex/rate-limit at "chore: bump deps".
    fn demo() -> Graph {
        layout(&[
            commit("refactor", &["chore"]),
            commit("expired", &["redirect"]),
            commit("redirect", &["chore"]),
            commit("chore", &["merge"]),
            commit("merge", &["fix503", "test"]),
            commit("test", &["feat"]),
            commit("fix503", &["docs"]),
            commit("feat", &["docs"]),
            commit("docs", &["health"]),
            commit("health", &["init"]),
            commit("init", &[]),
        ])
    }

    #[test]
    fn rows_like_the_mac_screenshot() {
        let g = demo();
        // WIP on main (refactor), claude worktree at "expired", codex at "chore".
        let src = WipSource {
            changes: 4,
            in_progress: false,
            head: Some(0),
            others: vec![(1, Some("claude/fix-login".into()), 1, 1), (2, Some("codex/rate-limit".into()), 2, 3)],
            stashes: vec![],
        };
        let h = HistoryRows::build(&g, &src);
        use HistoryRow::*;
        assert_eq!(
            h.rows,
            vec![Wip, Commit(0), OtherWip(1), Commit(1), Commit(2), OtherWip(2), Commit(3), Commit(4), Commit(5), Commit(6), Commit(7), Commit(8), Commit(9), Commit(10)]
        );
        assert_eq!(h.row_of_commit(0), Some(1));
        assert_eq!(h.row_of_commit(3), Some(6));
        assert_eq!(h.wip_row(), Some(0));

        // Top WIP: nothing enters "refactor" from above, so it keeps lane 0.
        let w = &h.wip[&0];
        assert_eq!((w.target, w.lane), (Some(0), 0));
        assert!(w.pass_through.is_empty());

        // claude's WIP sits above "expired" in that commit's lane; main's
        // lane passes through it.
        let w = &h.wip[&2];
        assert_eq!(w.lane, g.rows[1].lane as usize);
        assert!(w.pass_through.iter().any(|p| p.0 == 0));

        // codex sits on "chore", whose own lane goes on above it (main):
        // the WIP moves to a free lane and joins the node sideways.
        let w = &h.wip[&5];
        let chore_lane = g.rows[3].lane as usize;
        assert_ne!(w.lane, chore_lane);
        let joins = &h.joins[&3];
        assert_eq!(joins.len(), 1);
        assert_eq!(joins[0].lane, w.lane);
        assert!(joins[0].dimmed);
        assert!(h.max_lanes >= w.lane + 1);
    }

    #[test]
    fn two_wips_on_one_commit() {
        let g = layout(&[commit("b", &["a"]), commit("a", &[])]);
        let src = WipSource { changes: 3, in_progress: false, head: Some(0), others: vec![(1, None, 2, 0)], stashes: vec![] };
        let h = HistoryRows::build(&g, &src);
        assert_eq!(h.rows[..3], [HistoryRow::OtherWip(1), HistoryRow::Wip, HistoryRow::Commit(0)]);
        // Nearest (own WIP) keeps lane 0, the other moves to lane 1.
        assert_eq!(h.wip[&1].lane, 0);
        assert_eq!(h.wip[&0].lane, 1);
        assert_eq!(h.wip[&1].dashed_through, vec![(1, h.wip[&0].color)]);
        assert_eq!(h.joins[&0].len(), 1);
        assert_eq!(h.max_lanes, 2);
    }

    #[test]
    fn stash_sits_above_other_wips_and_moves_aside() {
        // Like Mac screenshot 02: stash and WIP on HEAD; the stash is furthest
        // from the commit and both join the node from free lanes.
        let g = layout(&[commit("b", &["a"]), commit("a", &[])]);
        let src = WipSource { changes: 2, in_progress: false, head: Some(0), others: vec![], stashes: vec![(0, Some("main".into()), 0)] };
        let h = HistoryRows::build(&g, &src);
        assert_eq!(h.rows[..3], [HistoryRow::Stash(0), HistoryRow::Wip, HistoryRow::Commit(0)]);
        assert!(h.wip[&0].stash && !h.wip[&1].stash);
        assert_eq!(h.wip[&1].lane, 0);
        assert_eq!(h.wip[&0].lane, 1);
        assert!(!h.joins[&0][0].dimmed);
    }

    #[test]
    fn clean_working_copy_has_no_wip_and_maps_one_to_one() {
        let g = demo();
        let h = HistoryRows::build(&g, &WipSource { changes: 0, in_progress: false, head: Some(0), others: vec![], stashes: vec![] });
        let merging = HistoryRows::build(&g, &WipSource { changes: 0, in_progress: true, head: Some(0), others: vec![], stashes: vec![] });
        assert_eq!(merging.wip_row(), Some(0));
        assert_eq!(h.len(), g.len());
        assert!(h.wip.is_empty() && h.wip_row().is_none());
        assert_eq!(h.commit_range(2..5), 2..5);
    }

    #[test]
    fn wip_without_loaded_head_goes_on_top() {
        let g = demo();
        let h = HistoryRows::build(&g, &WipSource { changes: 1, in_progress: false, head: None, others: vec![], stashes: vec![] });
        assert_eq!(h.rows[0], HistoryRow::Wip);
        assert_eq!(h.wip[&0].target, None);
        assert_eq!(h.commit_range(0..1), 0..1);
    }
}
