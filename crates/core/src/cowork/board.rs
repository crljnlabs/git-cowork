//! BoardLogic.swift: which tasks match the search, and the ranks a drop
//! needs. Column order itself is `CoworkSnapshot::sorted_column` (TaskOrder).

use std::collections::BTreeMap;

use super::models::CoworkTask;

/// True when the task matches the search text (id, title or body), ignoring case.
pub fn matches(t: &CoworkTask, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let q = query.to_lowercase();
    t.id.to_lowercase().contains(&q) || t.title.to_lowercase().contains(&q) || t.body.to_lowercase().contains(&q)
}

/// Rank changes needed to put `moving` at `index` of `column` (the target
/// column in display order, without `moving`). Usually one change: a rank
/// between the two neighbours. Unranked tasks above the drop point get ranks
/// too, so the new order sticks; equal neighbours renumber the column.
pub fn ranks(moving: &str, index: usize, column: &[CoworkTask]) -> BTreeMap<String, f64> {
    let index = index.min(column.len());
    let mut changes = BTreeMap::new();
    let mut last: Option<f64> = None;
    for t in &column[..index] {
        match t.rank {
            Some(r) if last.is_none_or(|l| r > l) => last = Some(r),
            _ => {
                let r = last.unwrap_or(0.) + 1.;
                changes.insert(t.id.clone(), r);
                last = Some(r);
            }
        }
    }
    let prev = last;
    let next = column.get(index).and_then(|t| t.rank);
    if let (Some(p), Some(n)) = (prev, next)
        && n <= p
    {
        let mut all: Vec<&str> = column.iter().map(|t| t.id.as_str()).collect();
        all.insert(index, moving);
        let current: BTreeMap<&str, Option<f64>> = column.iter().map(|t| (t.id.as_str(), t.rank)).collect();
        let mut renumbered = BTreeMap::new();
        for (i, id) in all.into_iter().enumerate() {
            let want = (i + 1) as f64;
            if current.get(id).copied().flatten() != Some(want) {
                renumbered.insert(id.to_string(), want);
            }
        }
        return renumbered;
    }
    let value = match (prev, next) {
        (Some(p), Some(n)) => (p + n) / 2.,
        (Some(p), None) => p + 1.,
        (None, Some(n)) => n - 1.,
        (None, None) => 0.,
    };
    changes.insert(moving.to_string(), value);
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cowork::Date;

    fn task(id: &str, rank: Option<f64>) -> CoworkTask {
        let mut t = CoworkTask::new(id, id, "a@b", Date::now(), Date::now());
        t.rank = rank;
        t
    }

    #[test]
    fn between_two_ranked_neighbours() {
        let col = [task("a", Some(1.)), task("b", Some(2.))];
        assert_eq!(ranks("x", 1, &col), BTreeMap::from([("x".to_string(), 1.5)]));
        assert_eq!(ranks("x", 0, &col), BTreeMap::from([("x".to_string(), 0.)]));
        assert_eq!(ranks("x", 2, &col), BTreeMap::from([("x".to_string(), 3.)]));
    }

    #[test]
    fn unranked_tasks_above_get_ranks() {
        let col = [task("a", None), task("b", None), task("c", None)];
        let r = ranks("x", 2, &col);
        assert_eq!(r.get("a"), Some(&1.));
        assert_eq!(r.get("b"), Some(&2.));
        assert_eq!(r.get("x"), Some(&3.));
        assert_eq!(r.get("c"), None);
    }

    #[test]
    fn equal_ranks_renumber_the_column() {
        let col = [task("a", Some(1.)), task("b", Some(1.))];
        let r = ranks("x", 1, &col);
        assert_eq!(r, BTreeMap::from([("x".to_string(), 2.), ("b".to_string(), 3.)]));
    }

    #[test]
    fn matches_id_title_body() {
        let mut t = task("CW-ab12", None);
        t.title = "Cache sessions".into();
        t.body = "Use Redis".into();
        assert!(matches(&t, ""));
        assert!(matches(&t, "cw-AB"));
        assert!(matches(&t, "cache"));
        assert!(matches(&t, "redis"));
        assert!(!matches(&t, "postgres"));
    }
}
