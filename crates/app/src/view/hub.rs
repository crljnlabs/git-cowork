//! CoworkHub.swift: tasks shared between repositories (CoworkTask.repos).
//! Each repository's board shows its own `refs/cowork/main`; a shared task
//! is stored in every repository it belongs to. This keeps those copies in
//! step (cowork::mirror) across the repositories open here, and the recent
//! ones a shared task names: after any change to a shared task, and when a
//! repository opens.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::*;

use git_cowork_core::cowork::{self, CoworkRepo, CoworkSnapshot};

use super::HistoryView;

/// A repository here that tasks can be shared with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownRepo {
    /// RepoID, lowercase.
    pub id: String,
    /// The folder it was found in.
    pub path: PathBuf,
}

impl KnownRepo {
    /// RepoID.name: the last part of "host/owner/name".
    pub fn name(&self) -> String {
        cowork::mirror::repo_name(&self.id)
    }
}

/// A recent repository that isn't open: read when a shared task names it.
struct Closed {
    repo: CoworkRepo,
    remote: Option<String>,
    synced: Option<Instant>,
}

#[derive(Default)]
pub struct CoworkHub {
    /// Open and recent repositories with a remote, by RepoID; open ones win.
    pub known: Vec<KnownRepo>,
    closed: HashMap<PathBuf, Closed>,
    /// path -> RepoID (None: no remote), so recents are asked once.
    identities: HashMap<PathBuf, Option<String>>,
    due: Option<Task<()>>,
    running: bool,
    again: bool,
}

impl Global for CoworkHub {}

/// A shared task changed somewhere: copy it to the others soon.
pub fn changed(cx: &mut App) {
    // Only the wait is cancelled by a newer change; a reconcile that has
    // started runs to the end in a task of its own (else `running` stays set).
    let task = cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        cx.update(|cx| cx.spawn(async move |cx: &mut AsyncApp| reconcile(cx).await).detach());
    });
    cx.default_global::<CoworkHub>().due = Some(task);
}

/// A repository opened: read it in, and refresh the list.
pub fn repository_opened(cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| refresh_known(cx).await).detach();
    changed(cx);
}

/// Whether a snapshot has anything the hub keeps in step.
pub fn has_shared(snap: &CoworkSnapshot) -> bool {
    !snap.deleted.is_empty() || snap.tasks.iter().any(|t| !t.repos.is_empty())
}

/// The loaded repositories with a cowork remote, by RepoID (first one wins).
fn open_stores(cx: &App) -> Vec<(String, Entity<HistoryView>)> {
    let mut out: Vec<(String, Entity<HistoryView>)> = vec![];
    for v in super::tabs::open_history_views(cx) {
        let c = &v.read(cx).cowork;
        let Some(id) = c.repo_id.as_ref().map(|i| i.to_lowercase()).filter(|_| c.loaded) else { continue };
        if !out.iter().any(|(i, _)| *i == id) {
            out.push((id, v));
        }
    }
    out
}

/// RepoID of a folder's cowork remote, read without opening it
/// (CoworkRemote.choose and `git remote get-url`, nothing written).
fn identity_of(path: &std::path::Path) -> Option<String> {
    let remote = cowork::remote::choose(path).remote?;
    let url = git_cowork_core::run::text(path, &["remote", "get-url", "--", &remote]);
    cowork::mirror::repo_id(url.trim())
}

/// Repositories to offer when adding one to a task: open ones, tabs that
/// haven't loaded yet, then recent ones.
pub async fn refresh_known(cx: &mut AsyncApp) {
    let (mut list, paths, asked) = cx.update(|cx| {
        let list: Vec<KnownRepo> = open_stores(cx).into_iter().map(|(id, v)| KnownRepo { id, path: v.read(cx).repo_path() }).collect();
        let mut paths = super::tabs::open_tab_paths(cx);
        paths.sort();
        paths.extend(super::pickers::visible_recents());
        let asked = cx.try_global::<CoworkHub>().map(|h| h.identities.clone()).unwrap_or_default();
        (list, paths, asked)
    });
    let found = cx
        .background_executor()
        .spawn(async move {
            paths
                .into_iter()
                .map(|p| {
                    let id = match asked.get(&p) {
                        Some(id) => id.clone(),
                        None => identity_of(&p),
                    };
                    (p, id)
                })
                .collect::<Vec<_>>()
        })
        .await;
    for (path, id) in &found {
        if let Some(id) = id.as_ref().map(|i| i.to_lowercase()) {
            if !list.iter().any(|k| k.id == id) {
                list.push(KnownRepo { id, path: path.clone() });
            }
        }
    }
    list.sort_by_key(|k| k.name().to_lowercase());
    cx.update(|cx| {
        let hub = cx.default_global::<CoworkHub>();
        hub.identities.extend(found);
        hub.known = list;
    });
}

async fn reconcile(cx: &mut AsyncApp) {
    let busy = cx.update(|cx| {
        let hub = cx.default_global::<CoworkHub>();
        if hub.running {
            hub.again = true;
            return true;
        }
        hub.running = true;
        false
    });
    if busy {
        return;
    }
    // Writing a copy changes that store, which asks again; that round
    // finds nothing to do. A few rounds at most, whatever happens.
    for _ in 0..3 {
        cx.update(|cx| cx.default_global::<CoworkHub>().again = false);
        reconcile_once(cx).await;
        if !cx.update(|cx| cx.default_global::<CoworkHub>().again) {
            break;
        }
    }
    cx.update(|cx| cx.default_global::<CoworkHub>().running = false);
}

async fn reconcile_once(cx: &mut AsyncApp) {
    let (open, mut snaps, me) = cx.update(|cx| {
        let open = open_stores(cx);
        let snaps: Vec<(String, CoworkSnapshot)> = open.iter().map(|(id, v)| (id.clone(), v.read(cx).cowork.snapshot.clone())).collect();
        let me = open.iter().map(|(_, v)| v.read(cx).cowork.me.email.clone()).find(|e| !e.is_empty()).unwrap_or_default();
        (open, snaps, me)
    });
    // Repositories that shared tasks here name, but aren't open.
    let named: BTreeSet<String> = snaps.iter().flat_map(|(_, s)| s.tasks.iter().flat_map(|t| t.repos.iter().map(|r| r.to_lowercase()))).collect();
    let missing: Vec<String> = named.into_iter().filter(|id| !snaps.iter().any(|(i, _)| i == id)).collect();
    if !missing.is_empty() {
        refresh_known(cx).await;
    }
    let mut closed_ids: Vec<(String, PathBuf)> = vec![];
    for id in missing {
        let Some(path) = cx.update(|cx| cx.default_global::<CoworkHub>().known.iter().find(|k| k.id == id).map(|k| k.path.clone())) else { continue };
        if let Some(snap) = closed_snapshot(cx, &path).await {
            snaps.push((id.clone(), snap));
            closed_ids.push((id, path));
        }
    }
    if snaps.len() < 2 {
        return;
    }
    let repos: Vec<cowork::mirror::MirrorRepo> = snaps.into_iter().map(|(id, snapshot)| cowork::mirror::MirrorRepo { id, snapshot }).collect();
    let changes = cx.background_executor().spawn(async move { cowork::mirror::changes(&repos, &me) }).await;
    for (id, files) in changes {
        if files.is_empty() {
            continue;
        }
        if let Some((_, view)) = open.iter().find(|(i, _)| *i == id) {
            view.update(cx, |v, cx| v.write_cowork(cowork::edit::mirror(files), None, None, cx));
        } else if let Some((_, path)) = closed_ids.iter().find(|(i, _)| *i == id) {
            write_closed(cx, path, files).await;
        }
    }
}

/// A recent repository that isn't open, read (and fetched at most every
/// three minutes, when tasks sync automatically).
async fn closed_snapshot(cx: &mut AsyncApp, path: &PathBuf) -> Option<CoworkSnapshot> {
    let cached = cx.update(|cx| cx.default_global::<CoworkHub>().closed.get(path).map(|c| (c.repo.clone(), c.remote.clone(), c.synced)));
    let (repo, remote, synced) = match cached {
        Some(c) => c,
        None => {
            let p = path.clone();
            let (repo, remote) = cx
                .background_executor()
                .spawn(async move { (CoworkRepo::new(&p, CoworkRepo::identity(&p)), cowork::remote::choose(&p).remote) })
                .await;
            (repo, remote, None)
        }
    };
    let sync = super::cowork::auto_sync_enabled() && remote.is_some() && synced.is_none_or(|t| t.elapsed() > Duration::from_secs(180));
    let (r, rem) = (repo.clone(), remote.clone());
    let snap = cx
        .background_executor()
        .spawn(async move {
            if sync {
                if let Some(rem) = &rem {
                    let _ = r.sync(rem);
                }
            }
            r.tip().map(|t| cowork::codec::decode(&r.read_all(&t))).unwrap_or_default()
        })
        .await;
    cx.update(|cx| {
        let hub = cx.default_global::<CoworkHub>();
        let entry = hub.closed.entry(path.clone()).or_insert(Closed { repo, remote, synced: None });
        if sync {
            entry.synced = Some(Instant::now());
        }
    });
    Some(snap)
}

/// CoworkStore.write on a closed store: commit, then push when syncing.
async fn write_closed(cx: &mut AsyncApp, path: &PathBuf, files: cowork::Changes) {
    let Some((repo, remote)) = cx.update(|cx| cx.default_global::<CoworkHub>().closed.get(path).map(|c| (c.repo.clone(), c.remote.clone()))) else { return };
    // CoworkStore.write pushes after every write (schedulePush), whatever the auto-sync setting.
    let push = super::cowork::sync_enabled();
    cx.background_executor()
        .spawn(async move {
            match repo.apply(&cowork::edit::mirror(files)) {
                Ok(_) if push => {
                    if let Some(r) = &remote {
                        let _ = repo.sync(r);
                    }
                }
                Ok(_) => {}
                Err(e) => eprintln!("could not copy shared tasks to {}: {}", repo.root.display(), e.0),
            }
        })
        .await;
}
