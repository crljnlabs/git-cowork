//! Tasks shared between several repositories (CoworkMirror.swift, plus the
//! host/path half of RemoteLinks.swift that `repo_id` needs).

use super::codec;
use super::date::Date;
use super::models::{CoworkComment, CoworkSnapshot, CoworkTask, paths};
use super::text::{split_omitting, trim_ws};
use super::Changes;
use std::collections::{BTreeMap, BTreeSet};

/// Which repository a task belongs to, the same on every computer: the
/// remote's host and path ("github.com/org/frontend"), lowercased, without
/// ".git". A remote that is a folder on disk is "file:" plus its path.
pub fn repo_id(remote_url: &str) -> Option<String> {
    let url = trim_ws(remote_url);
    if let Some((host, path)) = remote_host_path(url) {
        return Some(format!("{host}/{path}").to_lowercase());
    }
    let mut path = url.strip_prefix("file://").unwrap_or(url).to_string();
    if !path.starts_with('/') {
        return None;
    }
    while path.len() > 1 && path.ends_with('/') {
        path.pop();
    }
    if let Some(p) = path.strip_suffix(".git") {
        path = p.to_string();
    }
    Some(format!("file:{}", standardize_path(&path)).to_lowercase())
}

/// "frontend" for "github.com/org/frontend".
pub fn repo_name(id: &str) -> String {
    split_omitting(id, '/', usize::MAX).last().copied().unwrap_or(id).to_string()
}

/// `NSString.standardizingPath` done lexically: "." and empty components
/// dropped, ".." resolved. (On the Mac it also consults the file system,
/// which can't give the same answer on another computer anyway.)
fn standardize_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for c in path.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    format!("/{}", parts.join("/"))
}

/// Host and "org/repo" of an ssh, scp-like or http(s) remote URL; None for
/// a local path (RemoteLinks.init).
fn remote_host_path(remote_url: &str) -> Option<(String, String)> {
    let mut s = trim_ws(remote_url).to_string();
    let (mut host, mut path);
    if let Some(r) = s.find("://") {
        s = s[r + 3..].to_string();
        if let Some(at) = s.find('@') {
            let user = &s[..at];
            if user.chars().any(|c| c != '/') && !user.contains('/') {
                s = s[at + 1..].to_string();
            }
        }
        let slash = s.find('/')?;
        host = s[..slash].to_string();
        path = s[slash + 1..].to_string();
        if let Some(colon) = host.find(':') {
            host.truncate(colon); // drop port
        }
    } else if let (Some(colon), false) = (s.find(':'), s.starts_with('/')) {
        // scp-like: git@host:org/repo.git
        let mut host_part = &s[..colon];
        if let Some(at) = host_part.find('@') {
            host_part = &host_part[at + 1..];
        }
        host = host_part.to_string();
        path = s[colon + 1..].to_string();
    } else {
        return None;
    }
    while path.ends_with('/') {
        path.pop();
    }
    if let Some(p) = path.strip_suffix(".git") {
        path = p.to_string();
    }
    while path.starts_with('/') {
        path.remove(0);
    }
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some((host, path))
}

/// One open repository and its cowork data.
#[derive(Debug, Clone)]
pub struct MirrorRepo {
    pub id: String,
    pub snapshot: CoworkSnapshot,
}

/// Keeps the copies of shared tasks in step. A task shared between several
/// repositories (`CoworkTask::repos`) is stored in each of them; whoever has
/// more than one of them open makes them agree:
///
/// - The newest copy (by `updated`) wins and is written where it differs.
/// - It goes to every repository in its `repos` list, and is removed from
///   one that was taken off the list.
/// - Comments are files of their own: every copy gets all of them.
/// - A shared task deleted somewhere leaves a marker (`deleted/<id>.md`).
///   If the marker is newer than every copy, the task is deleted everywhere;
///   if someone edited it after that, the edit wins and it comes back.
///
/// Repositories nobody here has open are left alone; someone who has them
/// does the same later. Returns file changes per repository id.
pub fn changes(input: &[MirrorRepo], me: &str) -> BTreeMap<String, Changes> {
    // As stored: an edit not saved yet has a date with fractions of a
    // second, its file doesn't. Compared as files, the result settles.
    let repos: Vec<MirrorRepo> = input
        .iter()
        .map(|r| {
            let mut r = r.clone();
            r.snapshot.tasks = r
                .snapshot
                .tasks
                .iter()
                .map(|t| codec::decode_task(&codec::encode_task(t), &t.id).unwrap_or_else(|| t.clone()))
                .collect();
            r
        })
        .collect();
    let mut out: BTreeMap<String, Changes> = BTreeMap::new();
    let mut merge_into = |repo: &str, c: Changes| out.entry(repo.to_string()).or_default().extend(c);

    // Tasks that are shared somewhere.
    let ids: BTreeSet<String> =
        repos.iter().flat_map(|r| r.snapshot.tasks.iter().filter(|t| !t.repos.is_empty()).map(|t| t.id.clone())).collect();
    let no_comments: Vec<CoworkComment> = Vec::new();
    for id in &ids {
        let copies: Vec<(&MirrorRepo, &CoworkTask)> =
            repos.iter().filter_map(|r| r.snapshot.task(id).map(|t| (r, t))).collect();
        // The first of equal maxima, like Swift's max(by:).
        let Some(winner) = copies.iter().map(|c| c.1).fold(None, |best: Option<&CoworkTask>, t| match best {
            Some(b) if !newer(t, b) => Some(b),
            _ => Some(t),
        }) else {
            continue;
        };
        let marker = repos.iter().filter_map(|r| r.snapshot.deleted.get(id).copied()).fold(None, |m: Option<Date>, d| {
            Some(match m {
                Some(m) if m >= d => m,
                _ => d,
            })
        });
        let parent = winner.comment_parent();
        let comments_of = |r: &MirrorRepo| r.snapshot.comments.get(&parent).unwrap_or(&no_comments).clone();

        if let Some(marker) = marker.filter(|m| *m >= winner.updated) {
            // Deleted after the last edit: gone everywhere.
            for (repo, task) in &copies {
                let mut c = Changes::new();
                c.insert(task.path(), None);
                for comment in comments_of(repo) {
                    c.insert(comment.path(), None);
                }
                if !repo.snapshot.deleted.contains_key(id) {
                    c.insert(paths::deleted_task(id), Some(codec::encode_deleted(marker, me)));
                }
                merge_into(&repo.id, c);
            }
            continue;
        }

        // Every comment any copy has, by file name.
        let mut all_comments: BTreeMap<String, CoworkComment> = BTreeMap::new();
        for (repo, _) in &copies {
            for comment in comments_of(repo) {
                all_comments.entry(comment.id.clone()).or_insert(comment);
            }
        }
        // No list any more: it stays only where the newest copy is.
        let wanted: BTreeSet<String> = if winner.repos.is_empty() {
            copies.iter().filter(|(_, t)| *t == winner).map(|(r, _)| r.id.to_lowercase()).collect()
        } else {
            winner.repos.iter().map(|r| r.to_lowercase()).collect()
        };
        let winner_text = codec::encode_task(winner);
        for repo in &repos {
            let mine = repo.snapshot.task(id);
            let mut c = Changes::new();
            if wanted.contains(&repo.id.to_lowercase()) {
                if mine.map(codec::encode_task).as_ref() != Some(&winner_text) {
                    c.insert(winner.path(), Some(winner_text.clone()));
                }
                let have: BTreeSet<String> = comments_of(repo).into_iter().map(|c| c.id).collect();
                for (cid, comment) in &all_comments {
                    if !have.contains(cid) {
                        c.insert(comment.path(), Some(codec::encode_comment(comment)));
                    }
                }
            } else if let Some(mine) = mine {
                // Taken off the list: no longer on this repository's board.
                c.insert(mine.path(), None);
                for comment in comments_of(repo) {
                    c.insert(comment.path(), None);
                }
            }
            if !c.is_empty() {
                merge_into(&repo.id, c);
            }
        }
    }
    out
}

/// The later edit; the same time sorts by content, so every computer picks the same copy.
fn newer(a: &CoworkTask, b: &CoworkTask) -> bool {
    if a.updated != b.updated {
        return a.updated > b.updated;
    }
    codec::encode_task(a) > codec::encode_task(b)
}
