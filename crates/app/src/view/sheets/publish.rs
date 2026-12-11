//! Publish Repository (this app's own; the Mac app has none): for a
//! repository without a remote, a new repository on a signed-in account's
//! server (GitHub, GitLab, Gitea), added as a remote, then the branch is
//! pushed there. Push offers it when there is no remote yet; Add Remote
//! and this sheet lead to each other.

use git_cowork_core::i18n::{tr, trf};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use gpui_kit::*;

use git_cowork_core::host::create_repo::{self, CreatedRepo, NewHostRepo, RepoOwner};
use git_cowork_core::host::HostAccount;
use git_cowork_core::names;
use git_cowork_core::refs;
use git_cowork_core::run::GitError;

use super::{Sheet, SheetKind, checkbox, field, popup};
use crate::theme::{self, Palette};
use crate::view::HistoryView;
use crate::view::changes::Refresh;
use crate::view::menu::MenuItem;
use crate::view::text;

pub(super) struct PublishState {
    accounts: Vec<HostAccount>,
    account: usize,
    /// Each account's organizations or groups, once asked; Err: why not.
    owners: HashMap<String, Result<Vec<RepoOwner>, String>>,
    /// The picked organization or group; None: the account itself.
    owner: Option<RepoOwner>,
    /// Made on an earlier try whose push failed (by account id): Publish
    /// then adds and pushes again without making it twice.
    made: Arc<Mutex<Option<(String, CreatedRepo)>>>,
    _load: Option<Task<()>>,
}

impl PublishState {
    fn current(&self) -> &HostAccount {
        &self.accounts[self.account.min(self.accounts.len() - 1)]
    }

    fn owner(&self) -> RepoOwner {
        self.owner.clone().unwrap_or_else(|| RepoOwner::user(&self.current().username))
    }

    fn made(&self) -> Option<CreatedRepo> {
        let id = self.current().id();
        self.made.lock().ok()?.as_ref().filter(|(a, _)| *a == id).map(|(_, c)| c.clone())
    }
}

fn account_label(a: &HostAccount) -> String {
    trf("%@ on %@", &[&a.username, &a.host])
}

/// The remote's name: asked only when the repository has remotes already.
fn remote_name(this: &HistoryView, s: &Sheet, cx: &App) -> String {
    if this.repo.remote_names.is_empty() { "origin".into() } else { s.value(2, cx).trim().to_string() }
}

/// What the name and remote name fields start with: the folder's name as
/// the hosts take it, and a free remote name.
pub(super) fn defaults(this: &HistoryView) -> (String, String) {
    let free = ["origin", "upstream"].into_iter().find(|n| !this.repo.remote_names.iter().any(|r| r == n)).unwrap_or("");
    (create_repo::suggested_name(&this.repo.name), free.to_string())
}

/// Fills in the accounts once the sheet is open, and asks the first for
/// its organizations or groups.
pub(super) fn opened(this: &mut HistoryView, cx: &mut Context<HistoryView>) {
    let Some(s) = this.sheet.as_mut() else { return };
    if !matches!(s.kind, SheetKind::Publish { .. }) {
        return;
    }
    // "Private" starts on: some servers don't allow public ones at all.
    s.check = true;
    s.publish = Some(PublishState { accounts: crate::accounts::all(), account: 0, owners: HashMap::new(), owner: None, made: Arc::default(), _load: None });
    load_owners(this, cx);
}

fn load_owners(this: &mut HistoryView, cx: &mut Context<HistoryView>) {
    let Some(st) = this.sheet.as_mut().and_then(|s| s.publish.as_mut()) else { return };
    if st.accounts.is_empty() {
        return;
    }
    let account = st.current().clone();
    let id = account.id();
    if st.owners.contains_key(&id) {
        return;
    }
    st._load = Some(cx.spawn(async move |this, cx| {
        let a = account.clone();
        let r = cx.background_executor().spawn(async move { crate::publish::owners(&a) }).await;
        this.update(cx, |this, cx| {
            if let Some(st) = this.sheet.as_mut().and_then(|s| s.publish.as_mut()) {
                st.owners.insert(id, r);
            }
            cx.notify();
        })
        .ok();
    }));
}

/// Whether Publish can go, and what's wrong otherwise.
pub(super) fn state(this: &HistoryView, s: &Sheet, cx: &App) -> (bool, Option<String>) {
    let Some(st) = s.publish.as_ref() else { return (false, None) };
    if st.accounts.is_empty() {
        return (false, None);
    }
    let name = s.value(0, cx);
    let problem = (!name.trim().is_empty()).then(|| create_repo::name_problem(&name)).flatten();
    let remote = remote_name(this, s, cx);
    // After a failed push the remote is there already: that's fine.
    let taken = st.made().is_none() && this.repo.remote_names.contains(&remote);
    let ok = !name.trim().is_empty() && problem.is_none() && names::is_valid(&remote) && !taken;
    let note = problem.map(str::to_string).or_else(|| taken.then(|| trf("A remote named %@ already exists.", &[&remote])));
    (ok, note)
}

/// The form: where it goes, the name, and what Publish will do.
pub(super) fn body(this: &HistoryView, s: &Sheet, body: Div, note: Option<String>, p: &Palette, cx: &mut Context<HistoryView>) -> Div {
    let Some(st) = s.publish.as_ref() else { return body };
    let SheetKind::Publish { branch } = &s.kind else { return body };
    let small = |t: String, c: Rgba| text(t, 11., c).line_height(px(14.));
    let label = |t: &'static str| div().w(px(84.)).flex_none().flex().justify_end().child(text(t, 13., p.text));
    let row = |l: &'static str, el: AnyElement| div().flex().items_center().gap(px(8.)).child(label(l)).child(div().flex_1().min_w_0().child(el));
    let link = |id: &'static str, t: &'static str| div().id(id).cursor_pointer().child(text(t, 11., p.accent).line_height(px(14.)));
    let account = st.current().clone();
    let what = match branch {
        Some(b) => trf("Makes a new, empty repository on the server, adds it here as a remote and pushes %@ there.", &[&b]),
        None => tr("Makes a new, empty repository on the server and adds it here as a remote. Push your first commit there afterwards.").to_string(),
    };
    let mut body = body.child(small(what, p.secondary));

    let account_el = if st.accounts.len() > 1 {
        popup("publish-account", account_label(&account), p)
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                let Some(st) = this.sheet.as_ref().and_then(|s| s.publish.as_ref()) else { return };
                let items = st
                    .accounts
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        MenuItem::new(account_label(a), move |this, _, cx| {
                            if let Some(st) = this.sheet.as_mut().and_then(|s| s.publish.as_mut()) {
                                st.account = i;
                                st.owner = None;
                            }
                            load_owners(this, cx);
                            cx.notify();
                        })
                        .checked(i == st.account)
                    })
                    .collect();
                this.open_menu(ev.position(), items, cx);
            }))
            .into_any_element()
    } else {
        text(account_label(&account), 13., p.text).into_any_element()
    };
    body = body.child(row(tr("Account"), account_el));

    let owner = st.owner();
    let owners = st.owners.get(&account.id()).cloned();
    let owner_el = popup("publish-owner", owner.path.clone(), p).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
        let Some(st) = this.sheet.as_ref().and_then(|s| s.publish.as_ref()) else { return };
        let account = st.current().clone();
        let picked = st.owner();
        let mut items = vec![MenuItem::new(account.username.clone(), |this, _, cx| {
            if let Some(st) = this.sheet.as_mut().and_then(|s| s.publish.as_mut()) {
                st.owner = None;
            }
            cx.notify();
        })
        .checked(picked.is_user)];
        match st.owners.get(&account.id()) {
            None => items.push(MenuItem::disabled(tr("Loading…"))),
            Some(Err(_)) => {}
            Some(Ok(list)) if list.is_empty() => {}
            Some(Ok(list)) => {
                let kind = if account.kind == git_cowork_core::host::HostKind::Gitlab { tr("Groups") } else { tr("Organizations") };
                items.push(MenuItem::Header(kind.into()));
                for o in list.clone() {
                    let on = !picked.is_user && picked.path == o.path;
                    items.push(
                        MenuItem::new(o.path.clone(), move |this, _, cx| {
                            if let Some(st) = this.sheet.as_mut().and_then(|s| s.publish.as_mut()) {
                                st.owner = Some(o);
                            }
                            cx.notify();
                        })
                        .checked(on),
                    );
                }
            }
        }
        this.open_menu(ev.position(), items, cx);
    }));
    body = body.child(row(tr("Owner"), owner_el.into_any_element()));
    if let Some(Err(e)) = &owners {
        body = body.child(div().pl(px(92.)).child(small(trf("Couldn't load the organizations or groups: %@", &[e]), p.secondary)));
    }
    body = body.child(row(tr("Name"), field(&s.inputs[0], p).into_any_element()));
    if let Some(n) = note {
        body = body.child(div().pl(px(92.)).child(small(n, p.deleted)));
    }
    body = body.child(row(tr("Description"), field(&s.inputs[1], p).into_any_element()));
    if !this.repo.remote_names.is_empty() {
        body = body.child(row(tr("Remote name"), field(&s.inputs[2], p).into_any_element()));
    }
    body = body.child(div().pl(px(92.)).child(checkbox("publish-private", tr("Private"), s.check, p, cx)));
    if !s.check && account.kind == git_cowork_core::host::HostKind::Gitlab {
        body = body.child(div().pl(px(92.)).child(small(tr("Some GitLab servers don't allow public projects; the server says so if this one doesn't.").into(), p.secondary)));
    }
    let name = s.value(0, cx);
    let shown = if name.trim().is_empty() { "…".to_string() } else { name.trim().to_string() };
    body = body.child(
        div()
            .pl(px(92.))
            .child(text(format!("{}/{}/{}", account.host, owner.path, shown), 12., p.secondary).font_family(theme::MONO).whitespace_nowrap().text_ellipsis()),
    );
    if let Some(made) = st.made() {
        body = body.child(small(trf("%@ was made on the last try. Publish adds it and pushes again, without making it twice.", &[&made.repo.full_path]), p.text));
    }
    let b = branch.clone();
    body.child(link("publish-use-url", tr("Use the URL of an existing repository instead…")).on_click(cx.listener(move |this, _, window, cx| {
        this.open_sheet(SheetKind::AddRemote { then_push: b.clone() }, window, cx);
    })))
}

/// Publish: make it (unless an earlier try did), add it as a remote, push.
/// What goes wrong stays in the sheet, in the server's or git's own words.
pub(super) fn submit(this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>) {
    if this.busy {
        return;
    }
    let remote = match this.sheet.as_ref() {
        Some(s) => remote_name(this, s, cx),
        None => return,
    };
    let Some(s) = this.sheet.as_mut() else { return };
    let SheetKind::Publish { branch } = s.kind.clone() else { return };
    let Some(st) = s.publish.as_ref() else { return };
    let account = st.current().clone();
    let owner = st.owner();
    let made = st.made.clone();
    let repo = NewHostRepo { name: s.value(0, cx).trim().to_string(), description: s.value(1, cx).trim().to_string(), private: s.check };
    s.running = true;
    s.error = None;
    this.busy = true;
    this.busy_label = Some(tr("Publish").to_string());
    let root = this.repo.path.clone();
    let accounts = crate::accounts::all();
    cx.notify();
    this.action_task = Some(cx.spawn_in(window, async move |this, cx| {
        let r2 = remote.clone();
        let result = cx
            .background_executor()
            .spawn(async move {
                let id = account.id();
                let earlier = made.lock().ok().and_then(|m| m.as_ref().filter(|(a, _)| *a == id).map(|(_, c)| c.clone()));
                let created = match earlier {
                    Some(c) => c,
                    None => {
                        let c = crate::publish::create(&account, &owner, &repo).map_err(Failure::Server)?;
                        if let Ok(mut m) = made.lock() {
                            *m = Some((id, c.clone()));
                        }
                        c
                    }
                };
                crate::publish::link(&root, &r2, &created.repo.clone_url, &account, &accounts).map_err(Failure::Git)?;
                if let Some(b) = &branch {
                    git_cowork_core::remote::push_to(&root, b, &r2, b).map_err(Failure::Git)?;
                }
                Ok::<_, Failure>(created)
            })
            .await;
        this.update_in(cx, |this, window, cx| {
            this.busy = false;
            this.busy_label = None;
            match result {
                Ok(_) => {
                    if let Some(s) = this.sheet.as_mut() {
                        s.running = false;
                    }
                    this.close_sheet(window, cx);
                    // Its branches show under Remote.
                    this.run_git(tr("Fetch"), Refresh::All, move |root| refs::fetch_remote(root, &remote), |_, _, _, _| {}, window, cx);
                }
                Err(f) => {
                    let message = match f {
                        Failure::Server(m) => m,
                        Failure::Git(e) => {
                            let (title, message, _, _) = this.describe(tr("Push"), &e);
                            format!("{title}\n{message}\n{}", e.message.trim())
                        }
                    };
                    if let Some(s) = this.sheet.as_mut() {
                        s.running = false;
                        s.error = Some(message);
                    }
                }
            }
            this.refresh(Refresh::All, cx);
        })
        .ok();
    }));
}

enum Failure {
    /// The server refused or couldn't be reached: its own words.
    Server(String),
    Git(GitError),
}

impl HistoryView {
    /// Push without a remote (Linux: also the branch menu's Push): Publish
    /// Repository when an account is signed in, else Add Remote.
    pub(in crate::view) fn publish_or_add_remote(&mut self, branch: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let kind = if crate::accounts::all().is_empty() { SheetKind::AddRemote { then_push: branch } } else { SheetKind::Publish { branch } };
        self.open_sheet(kind, window, cx);
    }

    /// The branch Publish pushes when nothing named one: the checked-out
    /// branch, once it has a commit.
    pub(in crate::view) fn branch_to_publish(&self) -> Option<String> {
        self.repo.status.head_oid.as_ref()?;
        self.repo.status.branch.clone()
    }
}
