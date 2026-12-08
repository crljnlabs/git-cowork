//! Three-way merge for cowork files (CoworkMerge.swift), used when two
//! people changed the cowork ref at the same time (offline, or between syncs).
//!
//! - Files only one side touched: take that side.
//! - The same file changed on both sides: merge field by field against the
//!   common base. A field changed on one side only takes that change; a field
//!   changed on both sides takes the side with the newer `updated` time.
//! - Keyed lists like `reviewers: [a@x=approved, b@y=requested]` merge per key,
//!   so two reviewers approving at once both count.
//! - Deleting a file loses against editing it.

use super::codec;
use super::front_matter::{self, FrontMatterDoc, FrontMatterValue};
use super::models::{TeamMember, paths};
use super::text::split_omitting;
use std::collections::{BTreeMap, BTreeSet};

pub fn merge_file(path: &str, base: Option<&str>, ours: Option<&str>, theirs: Option<&str>) -> Option<String> {
    if ours == theirs {
        return ours.map(str::to_string);
    }
    if base == ours {
        return theirs.map(str::to_string);
    }
    if base == theirs {
        return ours.map(str::to_string);
    }
    // Deleted here, edited there: keep the edit.
    let Some(ours) = ours else { return theirs.map(str::to_string) };
    let Some(theirs) = theirs else { return Some(ours.to_string()) };
    if path == paths::TEAM {
        return Some(merge_team(base, ours, theirs));
    }
    let merged = merge_docs(
        &base.map(front_matter::parse).unwrap_or_default(),
        &front_matter::parse(ours),
        &front_matter::parse(theirs),
    );
    Some(front_matter::serialize(&merged))
}

/// The body merges like a field under a key no header can have.
const BODY_KEY: &str = "\u{0}body";

pub fn merge_docs(base: &FrontMatterDoc, ours: &FrontMatterDoc, theirs: &FrontMatterDoc) -> FrontMatterDoc {
    // ISO-8601 sorts as text.
    let ours_newer = ours.get("updated").unwrap_or("") >= theirs.get("updated").unwrap_or("");

    let all = |d: &FrontMatterDoc| {
        let mut f = d.fields.clone();
        f.insert(BODY_KEY.to_string(), FrontMatterValue::String(d.body.clone()));
        f
    };
    let (b, o, t) = (all(base), all(ours), all(theirs));
    let mut result: BTreeMap<String, FrontMatterValue> = BTreeMap::new();

    let keys: BTreeSet<&String> = b.keys().chain(o.keys()).chain(t.keys()).collect();
    for key in keys {
        let (bv, ov, tv) = (b.get(key), o.get(key), t.get(key));
        let value = if ov == tv {
            ov
        } else if ov == bv {
            tv
        } else if tv == bv {
            ov
        } else if let (Some(FrontMatterValue::List(ol)), Some(FrontMatterValue::List(tl))) = (ov, tv) {
            if is_keyed(ol.iter().chain(tl.iter())) {
                let base_list = match bv {
                    Some(FrontMatterValue::List(l)) => l.as_slice(),
                    _ => &[],
                };
                result.insert(key.clone(), FrontMatterValue::List(merge_keyed(base_list, ol, tl, ours_newer)));
                continue;
            }
            if ours_newer { ov } else { tv }
        } else if ours_newer {
            ov
        } else {
            tv
        };
        if let Some(v) = value {
            result.insert(key.clone(), v.clone());
        }
    }

    // Updated time is the later of the two.
    let updated = std::cmp::max(ours.get("updated").unwrap_or(""), theirs.get("updated").unwrap_or(""));
    if !updated.is_empty() {
        result.insert("updated".to_string(), FrontMatterValue::String(updated.to_string()));
    }

    let body = match result.remove(BODY_KEY) {
        Some(FrontMatterValue::String(s)) => s,
        _ => String::new(),
    };
    FrontMatterDoc { fields: result, body }
}

fn is_keyed<'a>(items: impl Iterator<Item = &'a String>) -> bool {
    let mut any = false;
    for item in items {
        if !item.contains('=') {
            return false;
        }
        any = true;
    }
    any
}

fn merge_keyed(base: &[String], ours: &[String], theirs: &[String], ours_newer: bool) -> Vec<String> {
    fn dict(l: &[String]) -> BTreeMap<String, String> {
        let mut d = BTreeMap::new();
        for item in l {
            let kv = split_omitting(item, '=', 1);
            // A bare "=" would crash the Mac app; skip it here.
            let Some(&k) = kv.first() else { continue };
            d.insert(k.to_string(), kv.get(1).copied().unwrap_or("").to_string());
        }
        d
    }
    let (b, o, t) = (dict(base), dict(ours), dict(theirs));
    let keys: BTreeSet<&String> = b.keys().chain(o.keys()).chain(t.keys()).collect();
    let mut out = Vec::new();
    for k in keys {
        let (bv, ov, tv) = (b.get(k), o.get(k), t.get(k));
        let v = if ov == tv {
            ov
        } else if ov == bv {
            tv
        } else if tv == bv {
            ov
        } else if ours_newer {
            ov.or(tv)
        } else {
            tv.or(ov)
        };
        if let Some(v) = v {
            out.push(format!("{k}={v}"));
        }
    }
    out
}

/// Three-way merge per member (keyed by email): an add, edit or removal
/// made on one side only is kept; when both sides changed the same
/// member, ours wins (and an edit wins over a removal).
fn merge_team(base: Option<&str>, ours: &str, theirs: &str) -> String {
    fn dict(text: Option<&str>) -> BTreeMap<String, TeamMember> {
        codec::decode_team(text.unwrap_or("")).into_iter().map(|m| (m.id(), m)).collect()
    }
    let (b, o, t) = (dict(base), dict(Some(ours)), dict(Some(theirs)));
    let ids: BTreeSet<&String> = b.keys().chain(o.keys()).chain(t.keys()).collect();
    let mut out = Vec::new();
    for id in ids {
        let (bm, om, tm) = (b.get(id), o.get(id), t.get(id));
        let m = if om == tm {
            om
        } else if om == bm {
            tm
        } else if tm == bm {
            om
        } else {
            om.or(tm)
        };
        if let Some(m) = m {
            out.push(m.clone());
        }
    }
    codec::encode_team(&out)
}
