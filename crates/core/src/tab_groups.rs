//! TabGroups.swift (git-cowork #58): repo tabs in named, colored groups,
//! like Chrome's tab groups. A row of tabs is described by the group id of
//! each tab in order (None: not in a group); a group's tabs always sit next
//! to each other, with the group's label before them.
//!
//! Saved beside the session in $XDG_STATE_HOME/git-cowork/tab-groups: per
//! group a line "group\t<id>\t<color>\t<title>", then its tabs, one per line
//! as in the session file. Keyed by what the tabs show, so a version that
//! saves only the session can't shift them onto other tabs. A collapsed
//! group has a line "collapsed" right after its own (Linux only: the user
//! wanted Chrome's collapsing, which the Mac app doesn't have; a version
//! without it reads the line as a tab that matches no tab, and ignores it).

use std::path::PathBuf;

use crate::session::TabTarget;
use crate::tab_reorder;

/// TabGroupColor: in the order the group editor shows them. Saved by name;
/// a name this version doesn't know reads as grey.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Color {
    #[default]
    Grey,
    Blue,
    Red,
    Yellow,
    Green,
    Pink,
    Purple,
    Cyan,
    Orange,
}

impl Color {
    pub const ALL: [Color; 9] = [
        Color::Grey,
        Color::Blue,
        Color::Red,
        Color::Yellow,
        Color::Green,
        Color::Pink,
        Color::Purple,
        Color::Cyan,
        Color::Orange,
    ];

    /// The order new groups take them in (Linux: the user wanted a real
    /// color first, the Mac starts with grey).
    pub const NEW: [Color; 9] = [
        Color::Blue,
        Color::Red,
        Color::Yellow,
        Color::Green,
        Color::Pink,
        Color::Purple,
        Color::Cyan,
        Color::Orange,
        Color::Grey,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Color::Grey => "grey",
            Color::Blue => "blue",
            Color::Red => "red",
            Color::Yellow => "yellow",
            Color::Green => "green",
            Color::Pink => "pink",
            Color::Purple => "purple",
            Color::Cyan => "cyan",
            Color::Orange => "orange",
        }
    }

    pub fn parse(name: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|c| c.name() == name)
            .unwrap_or_default()
    }
}

/// TabGroup: a name (may be empty: the label then shows just the color) and
/// a color; collapsed, only its label shows (Chrome, not the Mac app).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Group {
    pub id: String,
    pub title: String,
    pub color: Color,
    pub collapsed: bool,
}

/// SavedTabGroup: a group and its tabs, in tab order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub group: Group,
    pub tabs: Vec<TabTarget>,
}

/// nextColor: the first color no group has yet, else the one fewest groups
/// have; in the order of `Color::NEW`.
pub fn next_color(used: &[Color]) -> Color {
    Color::NEW
        .into_iter()
        .min_by_key(|c| used.iter().filter(|u| *u == c).count())
        .unwrap_or_default()
}

/// contiguous: every group in one piece. A group keeps the first run of tabs
/// it has; tabs further on leave it.
pub fn contiguous(row: &[Option<String>]) -> Vec<Option<String>> {
    let mut done: Vec<&String> = Vec::new();
    let mut result = row.to_vec();
    for (i, group) in row.iter().enumerate() {
        let Some(group) = group else { continue };
        if done.contains(&group) {
            result[i] = None;
        }
        if row.get(i + 1) != Some(&Some(group.clone())) {
            done.push(group);
        }
    }
    result
}

/// groupForNewTab: a new tab at `index` (already in the row) joins the group
/// of the tab to its left.
pub fn group_for_new_tab(index: usize, row: &[Option<String>]) -> Option<String> {
    index
        .checked_sub(1)
        .and_then(|left| row.get(left))
        .cloned()
        .flatten()
}

/// Where a tab opened at `at` goes when it belongs in `group` (this app's
/// own): behind the group's last tab, or, with none of it in the row, past
/// the group it would split.
pub fn place(row: &[Option<String>], at: usize, group: Option<&str>) -> usize {
    if let Some(last) = row.iter().rposition(|g| g.is_some() && g.as_deref() == group) {
        return last + 1;
    }
    let mut at = at.min(row.len());
    while at > 0 && at < row.len() && row[at].is_some() && row[at] == row[at - 1] {
        at += 1;
    }
    at
}

/// indexLeavingGroup: where Remove from Group moves the tab at `index`: past
/// the last tab of its group.
pub fn index_leaving_group(index: usize, row: &[Option<String>]) -> usize {
    let Some(Some(group)) = row.get(index) else {
        return index;
    };
    let mut last = index;
    while row.get(last + 1).is_some_and(|g| g.as_ref() == Some(group)) {
        last += 1;
    }
    last
}

/// dropGroup: the group of a dragged tab let go between `left` and `right`
/// (its new neighbours' groups). Between two tabs of one group it joins that
/// group. At a group's edge it goes with the side it leans to by at least
/// `buffer` (`lean`: its leading edge minus its slot); in between it keeps
/// its group when that is one of the two, else none. A group's only tab
/// keeps its group wherever it doesn't join another.
pub fn drop_group(
    left: Option<&str>,
    right: Option<&str>,
    current: Option<&str>,
    alone: bool,
    lean: f64,
    buffer: f64,
) -> Option<String> {
    let own = if alone { current } else { None };
    // One group on both sides, or leaning left.
    let pick = if left == right || lean <= -buffer {
        left.or(own)
    } else if lean >= buffer {
        right.or(own)
    } else {
        current.filter(|c| Some(*c) == left || Some(*c) == right || alone)
    };
    pick.map(str::to_string)
}

/// drop: where a tab dragged from `from` lands, the slot nearest its leading
/// edge (`slots`: each tab's leading x as laid out), and its group there.
pub fn drop(
    row: &[Option<String>],
    from: usize,
    leading_edge: f64,
    slots: &[f64],
    buffer: f64,
) -> (usize, Option<String>) {
    if from >= row.len() || slots.len() != row.len() {
        return (from, None);
    }
    let to = tab_reorder::target_in_slots(from, leading_edge, slots);
    let moved = tab_reorder::moved(row, from, to);
    let current = row[from].as_deref();
    let alone = current.is_some() && row.iter().filter(|g| g.as_deref() == current).count() == 1;
    let left = to.checked_sub(1).and_then(|l| moved[l].as_deref());
    let right = moved.get(to + 1).and_then(|g| g.as_deref());
    (
        to,
        drop_group(
            left,
            right,
            current,
            alone,
            leading_edge - slots[to],
            buffer,
        ),
    )
}

/// labelShift: how many slots the label before tab `first` steps aside while
/// the tab from `from` hovers over `to`: with its tab, except when the
/// dragged tab lands right behind it.
pub fn label_shift(first: usize, from: usize, to: usize) -> i32 {
    if first == from || (to < from && first == to) {
        return 0;
    }
    tab_reorder::shift(first, from, to)
}

/// What moves as one when a group is dragged by its label (Chrome; the Mac
/// app can't drag groups): each group's run of tabs, and each tab outside a
/// group. The first and last tab of each, in row order.
pub fn units(row: &[Option<String>]) -> Vec<(usize, usize)> {
    let mut units: Vec<(usize, usize)> = Vec::new();
    for (i, group) in row.iter().enumerate() {
        match units.last_mut() {
            Some((_, last)) if group.is_some() && row[*last] == *group => *last = i,
            _ => units.push((i, i)),
        }
    }
    units
}

/// Where the group of unit `from` lands: the place among the units whose
/// leading x is nearest its leading edge. `widths`: each unit's width with
/// the spacing after it. Like `tab_reorder::target`, the result is the
/// group's index among the units once moved, so `tab_reorder::shift` says
/// which units step aside, by the group's width.
pub fn group_target(widths: &[f64], from: usize, leading_edge: f64) -> usize {
    if from >= widths.len() {
        return from;
    }
    let mut x = 0.;
    let mut best = (0, f64::INFINITY);
    for to in 0..widths.len() {
        if (x - leading_edge).abs() < best.1 {
            best = (to, (x - leading_edge).abs());
        }
        // The next place is past the next unit other than the group itself.
        let next = if to < from { to } else { to + 1 };
        x += widths.get(next).copied().unwrap_or(0.);
    }
    best.0
}

/// The tabs' old indices in their new order, the group of unit `from` moved
/// to `to` (as `group_target` gives it).
pub fn group_moved(units: &[(usize, usize)], from: usize, to: usize) -> Vec<usize> {
    let order = tab_reorder::moved(units, from, to);
    order.iter().flat_map(|&(first, last)| first..=last).collect()
}

/// TabGroups.Item: what the row shows, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Label(String),
    Tab(usize),
}

/// Each group's label right before its first tab.
pub fn items(row: &[Option<String>]) -> Vec<Item> {
    let mut items = Vec::new();
    for (i, group) in row.iter().enumerate() {
        if let Some(g) = group
            && (i == 0 || row[i - 1].as_ref() != Some(g))
        {
            items.push(Item::Label(g.clone()));
        }
        items.push(Item::Tab(i));
    }
    items
}

/// The leading x of each of `items(row)`, from 0 with `spacing` between them.
pub fn positions(
    row: &[Option<String>],
    tab_width: f64,
    spacing: f64,
    label_width: impl Fn(&str) -> f64,
) -> Vec<f64> {
    positions_collapsed(row, &[], tab_width, spacing, label_width)
}

/// positions, with the tabs of the groups in `collapsed` not shown: they
/// take no room and sit where the next item starts.
pub fn positions_collapsed(
    row: &[Option<String>],
    collapsed: &[String],
    tab_width: f64,
    spacing: f64,
    label_width: impl Fn(&str) -> f64,
) -> Vec<f64> {
    let mut x = 0.;
    items(row)
        .iter()
        .map(|item| {
            let at = x;
            x += match item {
                Item::Label(g) => spacing + label_width(g),
                Item::Tab(i) if hidden(row, collapsed, *i) => 0.,
                Item::Tab(_) => spacing + tab_width,
            };
            at
        })
        .collect()
}

/// Whether tab `i` is in one of the `collapsed` groups.
pub fn hidden(row: &[Option<String>], collapsed: &[String], i: usize) -> bool {
    row.get(i).and_then(|g| g.as_ref()).is_some_and(|g| collapsed.contains(g))
}

/// Each tab's leading x, for dragging.
pub fn slots(
    row: &[Option<String>],
    tab_width: f64,
    spacing: f64,
    label_width: impl Fn(&str) -> f64,
) -> Vec<f64> {
    slots_collapsed(row, &[], tab_width, spacing, label_width)
}

/// slots, with the groups in `collapsed` showing only their labels.
pub fn slots_collapsed(
    row: &[Option<String>],
    collapsed: &[String],
    tab_width: f64,
    spacing: f64,
    label_width: impl Fn(&str) -> f64,
) -> Vec<f64> {
    items(row)
        .iter()
        .zip(positions_collapsed(row, collapsed, tab_width, spacing, label_width))
        .filter_map(|(item, x)| matches!(item, Item::Tab(_)).then_some(x))
        .collect()
}

/// saved: the groups with their tabs in tab order. `row` holds each of `tabs`' group.
pub fn saved(tabs: &[TabTarget], row: &[Option<String>], groups: &[Group]) -> Vec<Saved> {
    let mut result: Vec<Saved> = Vec::new();
    for (tab, id) in tabs.iter().zip(row) {
        let Some(id) = id else { continue };
        let Some(group) = groups.iter().find(|g| g.id == *id) else {
            continue;
        };
        match result.iter_mut().find(|s| s.group.id == *id) {
            Some(s) => s.tabs.push(tab.clone()),
            None => result.push(Saved {
                group: group.clone(),
                tabs: vec![tab.clone()],
            }),
        }
    }
    result
}

/// restored: the saved groups again, and which group each tab is in. A tab
/// listed twice stays in the first group.
pub fn restored(saved: &[Saved]) -> (Vec<Group>, Vec<(TabTarget, String)>) {
    let mut groups: Vec<Group> = Vec::new();
    let mut members: Vec<(TabTarget, String)> = Vec::new();
    for s in saved {
        if groups.iter().any(|g| g.id == s.group.id) {
            continue;
        }
        groups.push(s.group.clone());
        for tab in &s.tabs {
            if !members.iter().any(|(t, _)| t == tab) {
                members.push((tab.clone(), s.group.id.clone()));
            }
        }
    }
    (groups, members)
}

/// A name on one line: tabs and line breaks would break the file.
fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

pub fn serialize(saved: &[Saved]) -> String {
    let mut out = String::new();
    for s in saved {
        out.push_str(&format!(
            "group\t{}\t{}\t{}\n",
            one_line(&s.group.id),
            s.group.color.name(),
            one_line(&s.group.title)
        ));
        if s.group.collapsed {
            out.push_str("collapsed\n");
        }
        for t in &s.tabs {
            out.push_str(&t.line());
            out.push('\n');
        }
    }
    out
}

pub fn parse(text: &str) -> Vec<Saved> {
    let mut saved: Vec<Saved> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("group\t") {
            let mut parts = rest.splitn(3, '\t');
            let id = parts.next().unwrap_or_default().to_string();
            let color = Color::parse(parts.next().unwrap_or_default());
            let title = parts.next().unwrap_or_default().to_string();
            if !id.is_empty() {
                saved.push(Saved {
                    group: Group { id, title, color, collapsed: false },
                    tabs: vec![],
                });
            }
        } else if line == "collapsed" && saved.last().is_some_and(|s| s.tabs.is_empty()) {
            if let Some(s) = saved.last_mut() {
                s.group.collapsed = true;
            }
        } else if let (Some(s), Some(tab)) = (saved.last_mut(), TabTarget::parse(line)) {
            s.tabs.push(tab);
        }
    }
    saved
}

pub fn path() -> Option<PathBuf> {
    Some(crate::dirs::state()?.join("tab-groups"))
}

pub fn load() -> Vec<Saved> {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| parse(&t))
        .unwrap_or_default()
}

/// Saved together with the session (session::save), which skips an empty
/// list; so does this.
pub fn save(saved: &[Saved]) -> std::io::Result<()> {
    let Some(file) = path() else { return Ok(()) };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, serialize(saved))?;
    std::fs::rename(tmp, &file)
}

#[cfg(test)]
mod tests {
    use super::*;

    // TabGroupsTests.swift

    fn row(r: &[Option<&str>]) -> Vec<Option<String>> {
        r.iter().map(|g| g.map(str::to_string)).collect()
    }

    #[test]
    fn new_groups_take_an_unused_color() {
        // A real color first (Linux; the Mac starts with grey).
        assert_eq!(next_color(&[]), Color::Blue);
        assert_eq!(next_color(&[Color::Grey, Color::Blue]), Color::Red);
        // All taken once: the first again; then the one used least.
        assert_eq!(next_color(&Color::ALL), Color::Blue);
        let mut used = Color::ALL.to_vec();
        used.push(Color::Blue);
        assert_eq!(next_color(&used), Color::Red);
    }

    #[test]
    fn groups_stay_in_one_piece() {
        assert_eq!(
            contiguous(&row(&[Some("a"), Some("a"), None, Some("b")])),
            row(&[Some("a"), Some("a"), None, Some("b")])
        );
        assert_eq!(
            contiguous(&row(&[Some("a"), None, Some("a"), Some("a")])),
            row(&[Some("a"), None, None, None])
        );
        assert_eq!(
            contiguous(&row(&[Some("a"), Some("b"), Some("a")])),
            row(&[Some("a"), Some("b"), None])
        );
        assert_eq!(contiguous(&[]), Vec::<Option<String>>::new());
    }

    #[test]
    fn a_new_tab_joins_the_group_on_its_left() {
        assert_eq!(
            group_for_new_tab(1, &row(&[Some("a"), None])),
            Some("a".into())
        );
        assert_eq!(
            group_for_new_tab(2, &row(&[Some("a"), Some("a"), None, Some("a")])),
            Some("a".into())
        );
        assert_eq!(group_for_new_tab(1, &row(&[None, None, Some("a")])), None);
        assert_eq!(group_for_new_tab(0, &row(&[None, Some("a")])), None);
    }

    #[test]
    fn a_tab_with_a_group_of_its_own_goes_there() {
        let r = row(&[Some("a"), Some("a"), None, Some("b")]);
        assert_eq!(place(&r, 4, Some("a")), 2);
        assert_eq!(place(&r, 1, Some("b")), 4);
        // Not in the row yet, or in none: never into another group.
        assert_eq!(place(&r, 1, Some("c")), 2);
        assert_eq!(place(&r, 1, None), 2);
        assert_eq!(place(&r, 3, None), 3);
        assert_eq!(place(&[], 1, None), 0);
    }

    #[test]
    fn leaving_a_group_moves_past_its_last_tab() {
        assert_eq!(
            index_leaving_group(0, &row(&[Some("a"), Some("a"), Some("a"), None])),
            2
        );
        assert_eq!(
            index_leaving_group(2, &row(&[Some("a"), Some("a"), Some("a"), None])),
            2
        );
        assert_eq!(
            index_leaving_group(1, &row(&[None, Some("a"), Some("a"), Some("b")])),
            2
        );
        assert_eq!(index_leaving_group(0, &row(&[None, Some("a")])), 0);
    }

    fn dg(
        left: Option<&str>,
        right: Option<&str>,
        current: Option<&str>,
        alone: bool,
        lean: f64,
    ) -> Option<String> {
        drop_group(left, right, current, alone, lean, 25.)
    }

    #[test]
    fn dropped_between_two_tabs_of_a_group_joins_it() {
        assert_eq!(dg(Some("a"), Some("a"), None, false, 0.), Some("a".into()));
        assert_eq!(
            dg(Some("a"), Some("a"), Some("b"), true, -40.),
            Some("a".into())
        );
        assert_eq!(dg(None, None, Some("a"), false, 0.), None);
    }

    #[test]
    fn at_a_groups_edge_the_lean_decides() {
        assert_eq!(dg(Some("a"), None, None, false, -30.), Some("a".into()));
        assert_eq!(dg(Some("a"), None, None, false, 0.), None);
        assert_eq!(dg(Some("a"), None, Some("a"), false, 30.), None);
        assert_eq!(dg(Some("a"), None, Some("a"), false, 10.), Some("a".into()));
        assert_eq!(dg(None, Some("b"), None, false, 30.), Some("b".into()));
        assert_eq!(dg(None, Some("b"), Some("b"), false, -30.), None);
        assert_eq!(
            dg(Some("a"), Some("b"), Some("b"), false, -30.),
            Some("a".into())
        );
    }

    #[test]
    fn a_groups_only_tab_takes_it_along() {
        assert_eq!(dg(None, None, Some("a"), true, 0.), Some("a".into()));
        assert_eq!(dg(Some("b"), None, Some("a"), true, 5.), Some("a".into()));
        assert_eq!(dg(Some("b"), None, Some("a"), true, -30.), Some("b".into()));
        assert_eq!(dg(Some("b"), None, Some("a"), true, 30.), Some("a".into()));
    }

    #[test]
    fn row_puts_each_label_before_its_group() {
        let r = row(&[None, Some("a"), Some("a"), Some("b"), None]);
        assert_eq!(
            items(&r),
            [
                Item::Tab(0),
                Item::Label("a".into()),
                Item::Tab(1),
                Item::Tab(2),
                Item::Label("b".into()),
                Item::Tab(3),
                Item::Tab(4)
            ]
        );
        let width = |g: &str| if g == "a" { 30. } else { 10. };
        assert_eq!(
            positions(&r, 100., 2., width),
            [0., 102., 134., 236., 338., 350., 452.]
        );
        assert_eq!(slots(&r, 100., 2., width), [0., 134., 236., 350., 452.]);
    }

    #[test]
    fn dragging_into_and_out_of_a_group() {
        // Tabs 100 wide, 2 apart; "a"'s label 30 wide: slots 0, 134, 236, 338.
        let r = row(&[None, Some("a"), Some("a"), None]);
        let s = slots(&r, 100., 2., |_| 30.);
        let d = |from: usize, x: f64| {
            let (to, g) = drop(&r, from, x, &s, 25.);
            (to, g.as_deref().map(str::to_string))
        };
        let a = Some("a".to_string());
        assert_eq!(d(0, 140.), (1, a.clone()));
        assert_eq!(d(0, 200.), (2, a.clone()));
        assert_eq!(d(0, 236.), (2, None));
        assert_eq!(d(3, 300.), (3, a.clone()));
        assert_eq!(d(3, 338.), (3, None));
        assert_eq!(d(2, 250.), (2, a.clone()));
        assert_eq!(d(2, 270.), (2, None));
        assert_eq!(d(2, 380.), (3, None));
        assert_eq!(d(3, 400.), (3, None));
    }

    #[test]
    fn labels_step_aside_with_their_tabs() {
        assert_eq!(label_shift(2, 0, 2), -1);
        assert_eq!(label_shift(1, 3, 1), 0);
        assert_eq!(label_shift(2, 3, 1), 1);
        assert_eq!(label_shift(3, 3, 1), 0);
    }

    #[test]
    fn a_groups_tabs_move_as_one_unit() {
        let r = row(&[None, Some("a"), Some("a"), None, Some("b"), Some("c"), Some("c")]);
        assert_eq!(units(&r), [(0, 0), (1, 2), (3, 3), (4, 4), (5, 6)]);
        assert_eq!(units(&[]), []);
    }

    #[test]
    fn a_dragged_group_lands_where_its_edge_is_nearest() {
        // A tab (100), group a (label 30 + two tabs: 230), a tab (100).
        let w = [100., 230., 100.];
        assert_eq!(group_target(&w, 1, 100.), 1);
        assert_eq!(group_target(&w, 1, 140.), 1);
        assert_eq!(group_target(&w, 1, 40.), 0);
        assert_eq!(group_target(&w, 1, 160.), 2);
        assert_eq!(group_target(&w, 1, 999.), 2);
        // From the start: the places are 0, 100 (past the tab), 200.
        assert_eq!(group_target(&[230., 100., 100.], 0, 120.), 1);
        assert_eq!(group_target(&[230., 100., 100.], 0, 160.), 2);
        assert_eq!(group_target(&w, 7, 0.), 7);
    }

    #[test]
    fn moving_a_group_keeps_its_tabs_together() {
        let r = row(&[None, Some("a"), Some("a"), None, Some("b")]);
        let u = units(&r);
        assert_eq!(group_moved(&u, 1, 0), [1, 2, 0, 3, 4]);
        assert_eq!(group_moved(&u, 1, 3), [0, 3, 4, 1, 2]);
        assert_eq!(group_moved(&u, 3, 0), [4, 0, 1, 2, 3]);
        assert_eq!(group_moved(&u, 1, 1), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn saves_and_restores_groups_by_tab() {
        let a = TabTarget::path("/a");
        let b = TabTarget::path("/b");
        let c = TabTarget {
            path: Some("/c d".into()),
            workspace: Some("W".into()),
        };
        let work = Group {
            id: "1".into(),
            title: "Work\tday".into(),
            color: Color::Blue,
            collapsed: false,
        };
        let groups = [
            work.clone(),
            Group {
                id: "2".into(),
                title: String::new(),
                color: Color::Red,
                collapsed: false,
            },
        ];
        let s = saved(
            &[a.clone(), b, c.clone()],
            &row(&[Some("1"), None, Some("1")]),
            &groups,
        );
        assert_eq!(
            s,
            [Saved {
                group: work.clone(),
                tabs: vec![a.clone(), c.clone()]
            }]
        );
        let text = serialize(&s);
        assert_eq!(text, "group\t1\tblue\tWork day\n/a\n/c d\t@W\n");
        let (groups, members) = restored(&parse(&text));
        assert_eq!(
            groups,
            [Group {
                title: "Work day".into(),
                ..work
            }]
        );
        assert_eq!(members, [(a, "1".to_string()), (c, "1".to_string())]);
    }

    #[test]
    fn unknown_colors_read_as_grey() {
        let s = parse("group\t1\tteal\tx\n/a\n");
        assert_eq!(s[0].group.color, Color::Grey);
        // Tabs before any group, and groups without an id, are skipped.
        assert_eq!(parse("/a\ngroup\t\tred\tx\n/b\n"), []);
    }

    #[test]
    fn a_tab_in_two_saved_groups_stays_in_the_first() {
        let a = TabTarget::path("/a");
        let g = |id: &str| Group {
            id: id.into(),
            title: String::new(),
            color: Color::Red,
            collapsed: false,
        };
        let (groups, members) = restored(&[
            Saved {
                group: g("1"),
                tabs: vec![a.clone()],
            },
            Saved {
                group: g("2"),
                tabs: vec![a.clone()],
            },
        ]);
        assert_eq!(members, [(a, "1".to_string())]);
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn a_collapsed_group_is_saved_and_read_back() {
        let a = TabTarget::path("/a");
        let g = Group { id: "1".into(), title: "K".into(), color: Color::Green, collapsed: true };
        let text = serialize(&saved(&[a.clone()], &row(&[Some("1")]), &[g.clone()]));
        assert_eq!(text, "group\t1\tgreen\tK\ncollapsed\n/a\n");
        let (groups, members) = restored(&parse(&text));
        assert_eq!(groups, [g]);
        assert_eq!(members, [(a, "1".to_string())]);
        // Only right after the group's line; elsewhere it is a tab's path.
        assert!(!parse("group\t1\tgreen\tK\n/a\ncollapsed\n")[0].group.collapsed);
    }

    #[test]
    fn collapsed_groups_take_only_their_label() {
        // label(10) a b, label(10) c d (collapsed), e; tabs 100 wide, spacing 4.
        let r = row(&[Some("1"), Some("1"), Some("2"), Some("2"), None]);
        let w = |_: &str| 10.;
        assert_eq!(slots(&r, 100., 4., w), [14., 118., 236., 340., 444.]);
        let collapsed = ["2".to_string()];
        // c and d sit where e starts, right after their label.
        assert_eq!(slots_collapsed(&r, &collapsed, 100., 4., w), [14., 118., 236., 236., 236.]);
        assert!(hidden(&r, &collapsed, 2) && hidden(&r, &collapsed, 3));
        assert!(!hidden(&r, &collapsed, 0) && !hidden(&r, &collapsed, 4));
    }
}
