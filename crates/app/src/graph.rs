//! Port of GitCoworkCore/GraphLayout.swift: assigns each commit a lane and
//! works out the lines to draw. Input must list children before parents
//! (`git log --date-order`). Lanes never move sideways, so a line is either
//! straight down or a single bend from a commit to its parent's lane.

use crate::git::Commit;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Copy, Debug)]
pub struct GraphLine {
    pub from_lane: usize,
    pub from: Anchor,
    pub to_lane: usize,
    pub to: Anchor,
    pub color: usize,
}

#[derive(Clone, Debug)]
pub struct GraphRow {
    pub lane: usize,
    pub color: usize,
    pub lines: Vec<GraphLine>,
    pub lane_count: usize,
}

pub fn layout(commits: &[Commit]) -> Vec<GraphRow> {
    let mut lanes: Vec<Option<&str>> = Vec::new();
    let mut lane_colors: Vec<usize> = Vec::new();
    let mut next_color = 0usize;
    let mut rows = Vec::with_capacity(commits.len());

    fn free_lane(lanes: &mut Vec<Option<&str>>, colors: &mut Vec<usize>) -> usize {
        if let Some(i) = lanes.iter().position(Option::is_none) {
            return i;
        }
        lanes.push(None);
        colors.push(0);
        lanes.len() - 1
    }

    for commit in commits {
        let mut lines = Vec::new();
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
                lines.push(GraphLine { from_lane: j, from: Anchor::Top, to_lane: lane, to: Anchor::Middle, color: lane_colors[j] });
            } else {
                lines.push(GraphLine { from_lane: j, from: Anchor::Top, to_lane: j, to: Anchor::Bottom, color: lane_colors[j] });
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
            lines.push(GraphLine { from_lane: lane, from: Anchor::Middle, to_lane: lane, to: Anchor::Bottom, color });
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
                lines.push(GraphLine {
                    from_lane: lane,
                    from: Anchor::Middle,
                    to_lane: target,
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

        rows.push(GraphRow { lane, color, lines, lane_count: width_before.max(width_after).max(lane + 1) });
    }
    rows
}
