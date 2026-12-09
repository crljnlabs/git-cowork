//! TabReorder.swift: where a dragged tab lands and what moves aside.

/// The slot a tab dragged from `from` falls into when its leading edge is at
/// `x` (relative to the first slot). `stride` is tab width plus spacing. It
/// moves over once it covers more than half of the next slot.
pub fn target(from: usize, leading_edge: f64, stride: f64, count: usize) -> usize {
    if count == 0 || stride <= 0. {
        return from;
    }
    ((leading_edge / stride).round().max(0.) as usize).min(count - 1)
}

/// TabReorder.target(from:leadingEdge:slots:): the same for a row whose
/// slots aren't equally far apart (group labels sit between some): the slot
/// whose leading x is nearest to `x`.
pub fn target_in_slots(from: usize, leading_edge: f64, slots: &[f64]) -> usize {
    (0..slots.len())
        .min_by(|&a, &b| {
            (slots[a] - leading_edge)
                .abs()
                .total_cmp(&(slots[b] - leading_edge).abs())
        })
        .unwrap_or(from)
}

/// RepoTabStrip.leadingEdge: the dragged tab's leading edge with the pointer
/// at `x`, grabbed `grab` right of that edge, kept inside the row of `count`
/// tabs. Pointer and grab are measured from the same origin, so it doesn't
/// matter where the row starts in the window.
pub fn leading_edge(x: f64, grab: f64, stride: f64, count: usize) -> f64 {
    (x - grab)
        .max(0.)
        .min(count.saturating_sub(1) as f64 * stride)
}

/// How many slots the tab at `index` steps aside (-1, 0 or +1) while the tab
/// from `from` hovers over `to`.
pub fn shift(index: usize, from: usize, to: usize) -> i32 {
    if from < to && index > from && index <= to {
        -1
    } else if to < from && index >= to && index < from {
        1
    } else {
        0
    }
}

/// `items` after moving the one at `from` to `to`.
pub fn moved<T: Clone>(items: &[T], from: usize, to: usize) -> Vec<T> {
    let mut v = items.to_vec();
    if from < v.len() && to < v.len() {
        let x = v.remove(from);
        v.insert(to, x);
    }
    v
}

/// Where the item that was at `index` is after moving `from` to `to`.
pub fn moved_index(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else {
        (index as i64 + shift(index, from, to) as i64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lands_in_the_nearest_slot() {
        assert_eq!(target(0, 40., 100., 4), 0);
        assert_eq!(target(0, 60., 100., 4), 1);
        assert_eq!(target(2, 140., 100., 4), 1);
    }

    #[test]
    fn stays_inside_the_row() {
        assert_eq!(target(1, -500., 100., 3), 0);
        assert_eq!(target(1, 900., 100., 3), 2);
        assert_eq!(target(0, 50., 0., 3), 0);
    }

    #[test]
    fn dragged_tab_stays_in_the_row() {
        assert_eq!(leading_edge(250., 30., 100., 4), 220.);
        assert_eq!(leading_edge(10., 30., 100., 4), 0.);
        assert_eq!(leading_edge(900., 30., 100., 4), 300.);
        assert_eq!(leading_edge(50., 0., 100., 1), 0.);
        assert_eq!(leading_edge(50., 0., 0., 3), 0.);
    }

    #[test]
    fn drag_lands_in_the_slot_it_covers_most() {
        let (stride, count) = (100., 4);
        // Grabbed `into` right of its leading edge, then moved by `dx`; the
        // row starts 81 into the window, as after the traffic lights.
        let land = |from: usize, into: f64, dx: f64| {
            let press = 81. + from as f64 * stride + into;
            let grab = press - from as f64 * stride;
            target(
                from,
                leading_edge(press + dx, grab, stride, count),
                stride,
                count,
            )
        };
        assert_eq!(land(0, 30., 40.), 0);
        assert_eq!(land(0, 30., 60.), 1);
        assert_eq!(land(0, 90., 160.), 2);
        assert_eq!(land(0, 5., 1000.), 3);
        assert_eq!(land(3, 50., -140.), 2);
        assert_eq!(land(3, 50., -160.), 1);
        assert_eq!(land(2, 10., -1000.), 0);
        assert_eq!(land(1, 60., 0.), 1);
    }

    /// TabGroupsTests.nearestSlotWhenSlotsDiffer
    #[test]
    fn nearest_slot_when_slots_differ() {
        let slots = [0., 134., 236., 350.];
        assert_eq!(target_in_slots(0, 60., &slots), 0);
        assert_eq!(target_in_slots(0, 70., &slots), 1);
        assert_eq!(target_in_slots(3, -500., &slots), 0);
        assert_eq!(target_in_slots(0, 900., &slots), 3);
        assert_eq!(target_in_slots(2, 10., &[]), 2);
    }

    #[test]
    fn others_step_aside() {
        assert_eq!([0, 1, 2, 3].map(|i| shift(i, 0, 2)), [0, -1, -1, 0]);
        assert_eq!([0, 1, 2, 3].map(|i| shift(i, 3, 1)), [0, 1, 1, 0]);
        assert_eq!([0, 1, 2].map(|i| shift(i, 1, 1)), [0, 0, 0]);
    }

    #[test]
    fn moves_items() {
        assert_eq!(moved(&["a", "b", "c", "d"], 0, 2), ["b", "c", "a", "d"]);
        assert_eq!(moved(&["a", "b", "c", "d"], 3, 0), ["d", "a", "b", "c"]);
        assert_eq!(moved(&["a"], 0, 4), ["a"]);
    }

    #[test]
    fn follows_an_index() {
        let items = ["a", "b", "c", "d"];
        for (from, to) in [(0, 2), (3, 0), (1, 1), (2, 3)] {
            let after = moved(&items, from, to);
            for i in 0..4 {
                assert_eq!(after[moved_index(i, from, to)], items[i]);
            }
        }
    }
}
