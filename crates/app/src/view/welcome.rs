//! WelcomeView.swift and CloneSheet (Sheets.swift): shown when the app
//! starts without a repository. Open a folder, clone from a URL, or pick a
//! recent repository; a folder dropped anywhere in the window opens too.
//! New Repository (its tile and sheet) is this app's own.

use git_cowork_core::i18n::{tr, trf};
use std::path::{Path, PathBuf};

use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use std::collections::HashMap;

use git_cowork_core::git::Repo;
use git_cowork_core::host::{HostAccount, HostRepo};
use git_cowork_core::new_repo::{self, Target};
use git_cowork_core::starter::{self, GITIGNORES, LICENSES, Starter};

use super::pickers::{remove_recent, visible_recents};
use super::sheets::{field, push_button};
use super::{icon, text};
use crate::theme::{self, Palette, alpha};

struct Clone {
    url: Entity<InputState>,
    parent: PathBuf,
    running: bool,
    error: Option<String>,
    /// The destination already holds a repository: offer to open it.
    existing: Option<PathBuf>,
    /// The server's SSH key isn't known yet: Clone becomes "Trust and Clone".
    offer: Option<git_cowork_core::ssh_host::Offer>,
    /// The server wants a sign-in: offer the accounts.
    sign_in: bool,
    /// The signed-in accounts' repositories (CloneRepoList); None without accounts.
    list: Option<RepoList>,
    _sub: Subscription,
}

/// CloneRepoList: one account's repositories at a time, loaded once each.
struct RepoList {
    accounts: Vec<HostAccount>,
    account: usize,
    loaded: HashMap<String, Vec<HostRepo>>,
    errors: HashMap<String, String>,
    filter: Entity<InputState>,
    /// The highlighted repository's full path.
    selection: Option<String>,
    /// The account whose repository filled in the URL; None when typed.
    picked: Option<HostAccount>,
    _filter_sub: Subscription,
    _load: Option<Task<()>>,
}

impl RepoList {
    fn current(&self) -> &HostAccount {
        &self.accounts[self.account.min(self.accounts.len() - 1)]
    }

    fn all(&self) -> Option<&Vec<HostRepo>> {
        self.loaded.get(&self.current().id())
    }

    fn shown(&self, cx: &App) -> Vec<HostRepo> {
        let q = self.filter.read(cx).value().to_string();
        self.all().map(|all| all.iter().filter(|r| r.matches(&q)).cloned().collect()).unwrap_or_default()
    }
}

/// New Repository (this app's own): a name and the folder it goes in.
struct NewRepo {
    name: Entity<InputState>,
    parent: PathBuf,
    /// What Create would do, worked out when the name or folder changes.
    target: Option<Target>,
    /// README, .gitignore and license for the first commit (as GitHub offers).
    starter: Starter,
    /// Of those, what the folder has already (kept as it is).
    kept: Vec<&'static str>,
    running: bool,
    error: Option<String>,
    _sub: Subscription,
}

impl NewRepo {
    fn dest(&self, cx: &App) -> Option<PathBuf> {
        let name = self.name.read(cx).value().trim().to_string();
        new_repo::name_problem(&name).is_none().then(|| self.parent.join(name))
    }

    fn update_target(&mut self, cx: &App) {
        let dest = self.dest(cx);
        self.target = dest.as_deref().map(new_repo::target);
        self.kept = dest.map(|d| self.starter.kept(&d)).unwrap_or_default();
        self.error = None;
    }
}

/// Why a clone failed, in plain words, with the next step.
struct CloneFailure {
    message: String,
    offer: Option<git_cowork_core::ssh_host::Offer>,
    sign_in: bool,
}

impl CloneFailure {
    /// Asks the server for its SSH key where that is what's missing: call it
    /// in the background.
    fn new(raw: &str, url: &str) -> Self {
        use git_cowork_core::{failure::GitFailure, ssh_host};
        let plain = |message: String| CloneFailure { message, offer: None, sign_in: false };
        match GitFailure::classify(raw) {
            GitFailure::HostKeyUnknown => match ssh_host::target(url).and_then(|t| ssh_host::offer(&t)) {
                Some(offer) => {
                    let (title, message) = super::remote::host_key_question(&offer);
                    CloneFailure { message: format!("{title}\n\n{message}"), offer: Some(offer), sign_in: false }
                }
                None => plain(raw.trim().to_string()),
            },
            GitFailure::HostKeyChanged => plain(format!("{}. {}", tr("This server's SSH key has changed"), tr(super::remote::HOST_KEY_CHANGED))),
            GitFailure::SignIn | GitFailure::NoWriteAccess if ssh_host::target(url).is_some() => CloneFailure {
                message: tr("The server didn't accept an SSH key from this computer. Add your account and choose Create SSH Key there, or clone with the https:// address.").into(),
                offer: None,
                sign_in: true,
            },
            // Accounts only work over https: a password never goes out in the clear.
            GitFailure::SignIn | GitFailure::NoWriteAccess if url.trim().to_lowercase().starts_with("http://") => {
                plain(tr("This server wants a sign-in, but its address starts with http://, which isn't encrypted. git-cowork signs in over https:// or SSH only: use one of those addresses.").into())
            }
            GitFailure::SignIn | GitFailure::NoWriteAccess => CloneFailure {
                message: tr("This repository needs a sign-in. Add your account for this server, then clone again. If you're signed in, check that the account may read the repository.").into(),
                offer: None,
                sign_in: true,
            },
            GitFailure::Offline => plain(tr("The server can't be reached. Check the address and your internet connection, then try again.").into()),
            _ => plain(raw.trim().to_string()),
        }
    }
}

fn account_label(a: &HostAccount) -> String {
    trf("%@ on %@", &[&a.username, &a.host])
}

pub struct WelcomeView {
    force_dark: Option<bool>,
    recents: Vec<PathBuf>,
    /// Saved workspaces, by name.
    workspaces: Vec<git_cowork_core::workspace::Workspace>,
    clone: Option<Clone>,
    new_repo: Option<NewRepo>,
    /// Opening a folder that isn't a repository, or a load in progress.
    note: Option<String>,
    /// The folder the note is about, when it could become a repository.
    note_folder: Option<PathBuf>,
    opening: bool,
    /// A folder to open once the window is at hand (from a file dialog or a clone).
    pending_open: Option<PathBuf>,
    /// A row's menu and where.
    menu: Option<(RowMenu, Point<Pixels>)>,
    /// Delete Workspace… waiting for its answer: the id and the name.
    ask_delete: Option<(String, String)>,
    /// Opened for "Clone Repository…" or "New Repository…" from a
    /// repository window: only the sheet, and cancelling closes it.
    only_sheet: bool,
    focus: FocusHandle,
    _task: Option<Task<()>>,
}

/// Whose context menu is open.
#[derive(Clone)]
enum RowMenu {
    /// A recent repository: Open, Show in Files, Remove from Recents.
    Recent(PathBuf),
    /// A workspace: Open, Show in Files (when it was scanned from a folder), Delete Workspace….
    Workspace { id: String, name: String, root: Option<String> },
    /// The clone sheet's account picker.
    CloneAccount,
    /// New Repository's .gitignore template.
    Gitignore,
    /// New Repository's license.
    License,
}

fn menu_item(id: &'static str, title: &'static str, p: &Palette) -> Stateful<Div> {
    let accent = p.accent;
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(24.))
        .px(px(9.))
        .rounded(px(5.))
        .whitespace_nowrap()
        .text_color(p.text)
        .cursor_pointer()
        .hover(move |s| s.bg(accent).text_color(theme::white(1., 1.)))
        .child(div().text_size(px(13.)).child(title))
}

pub fn clone_folder_name(url: &str) -> String {
    git_cowork_core::remote_links::RemoteLinks::clone_folder_name(url)
}

/// CloneSheet.defaultParent: ~/Documents/GitHub when it exists, else home.
/// Linux: the folder of the last clone first, while it still exists.
fn default_parent() -> PathBuf {
    let last = PathBuf::from(git_cowork_core::settings::current().clone_parent);
    if !last.as_os_str().is_empty() && last.is_dir() {
        return last;
    }
    let home = git_cowork_core::dirs::home().unwrap_or_else(|| PathBuf::from("/"));
    let gh = home.join("Documents").join("GitHub");
    if gh.is_dir() { gh } else { home }
}

fn tilde(p: &Path) -> String {
    git_cowork_core::dirs::tilde(&p.to_string_lossy())
}

impl WelcomeView {
    pub fn new(force_dark: Option<bool>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self { force_dark, recents: visible_recents(), workspaces: git_cowork_core::workspace::sorted(git_cowork_core::workspace::load()), clone: None, new_repo: None, note: None, note_folder: None, opening: false, pending_open: None, menu: None, ask_delete: None, only_sheet: false, focus, _task: None }
    }

    fn palette(&self, window: &Window) -> Palette {
        super::palette_for(self.force_dark, window)
    }

    pub fn reload_workspaces(&mut self, cx: &mut Context<Self>) {
        self.workspaces = git_cowork_core::workspace::sorted(git_cowork_core::workspace::load());
        cx.notify();
    }

    /// Loads `path` and opens it in a window of its own, closing this one.
    fn open(&mut self, path: PathBuf, _window: &mut Window, cx: &mut Context<Self>) {
        if self.opening {
            return;
        }
        self.opening = true;
        self.note = None;
        self.note_folder = None;
        self._task = Some(cx.spawn(async move |this, cx| {
            let p = path.clone();
            let repo = cx
                .background_executor()
                .spawn(async move {
                    let top = git_cowork_core::run::text(&p, &["rev-parse", "--show-toplevel"]);
                    (!top.trim().is_empty() && p.is_dir()).then(|| Repo::load(&p, git_cowork_core::git::FIRST_COMMITS))
                })
                .await;
            let Some(repo) = repo else {
                this.update(cx, |this, cx| {
                    this.opening = false;
                    this.note = Some(trf("%@ isn't a git repository or worktree folder.", &[&tilde(&path)]));
                    // A plain folder can become one (not home or a drive).
                    this.note_folder = (path.is_dir() && !new_repo::too_broad(&path)).then(|| path.clone());
                    cx.notify();
                })
                .ok();
                return;
            };
            // The tab shows it from now on (a clone sheet's: a new tab).
            this.update(cx, |this, cx| {
                this.opening = false;
                cx.emit(super::tabs::TabEvent::Loaded(std::cell::RefCell::new(Some(repo))));
            })
            .ok();
        }));
        cx.notify();
    }

    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(tr("Open").into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| {
                // open() needs the window: ask it through the window handle.
                this.pending_open = Some(path);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn cancel_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clone = None;
        self.new_repo = None;
        if self.only_sheet {
            cx.emit(super::tabs::TabEvent::Dismiss);
            return;
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Just the clone sheet, over a repository tab (RepositoryPicker's "Clone Repository…").
    pub fn only_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.only_sheet = true;
        self.show_clone(window, cx);
    }

    /// Just the New Repository sheet, over a repository tab.
    pub fn only_new_repo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.only_sheet = true;
        self.show_new_repo(None, window, cx);
    }

    /// New Repository (this app's own): `folder` fills in its name and
    /// where it is ("Create Repository Here" for a folder without git).
    fn show_new_repo(&mut self, folder: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let start = folder.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Name, e.g. my-project")).default_value(start));
        let sub = cx.subscribe_in(&name, window, |this, _, e: &InputEvent, window, cx| match e {
            InputEvent::Change => {
                if let Some(n) = this.new_repo.as_mut() {
                    n.update_target(cx);
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.create_repo(window, cx),
            _ => {}
        });
        name.update(cx, |s, cx| s.focus(window, cx));
        let parent = folder.as_ref().and_then(|f| f.parent()).map(Path::to_path_buf).unwrap_or_else(default_parent);
        let mut n = NewRepo { name, parent, target: None, starter: Starter::default(), kept: Vec::new(), running: false, error: None, _sub: sub };
        n.update_target(cx);
        self.new_repo = Some(n);
        self.note = None;
        self.note_folder = None;
        cx.notify();
    }

    fn choose_new_repo_parent(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(tr("Choose").into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| {
                if let Some(n) = this.new_repo.as_mut() {
                    n.parent = path;
                    n.update_target(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Makes the folder a repository (new_repo::create), then opens it. A
    /// folder that already is one just opens.
    fn create_repo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.new_repo.as_mut() else { return };
        if n.running {
            return;
        }
        let Some(dest) = n.dest(cx) else { return };
        match new_repo::target(&dest) {
            Target::Repository => {
                self.new_repo = None;
                self.open(dest, window, cx);
                return;
            }
            Target::Refused(why) => {
                n.target = Some(Target::Refused(why));
                cx.notify();
                return;
            }
            Target::New | Target::Existing => {}
        }
        n.running = true;
        n.error = None;
        let folder = n.parent.to_string_lossy().into_owned();
        let picked = n.starter;
        let name = n.name.read(cx).value().trim().to_string();
        self._task = Some(cx.spawn(async move |this, cx| {
            let d = dest.clone();
            let r = cx
                .background_executor()
                .spawn(async move {
                    new_repo::create(&d)?;
                    if !picked.is_empty() {
                        // The repository is there: say so with git's words.
                        starter::write(&d, &name, &picked).map_err(|e| trf("The repository is there, but its first commit didn't work: %@", &[&e]))?;
                    }
                    Ok::<_, String>(())
                })
                .await;
            this.update(cx, |this, cx| {
                match r {
                    Ok(()) => {
                        // Clone and New Repository start in the same folder next time.
                        if let Err(e) = git_cowork_core::settings::update(|s| s.clone_parent = folder) {
                            eprintln!("could not save the settings: {e}");
                        }
                        this.new_repo = None;
                        this.pending_open = Some(dest);
                    }
                    Err(e) => {
                        if let Some(n) = this.new_repo.as_mut() {
                            n.running = false;
                            // Made already? Then the sheet offers to open it.
                            n.update_target(cx);
                            n.error = Some(e);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Types `url` into the open clone sheet (TabsView::show_clone_with).
    pub fn set_clone_url(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = &self.clone {
            c.url.update(cx, |s, cx| s.set_value(url, window, cx));
        }
    }

    fn show_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = cx.new(|cx| InputState::new(window, cx).placeholder(tr("git@github.com:org/repo.git or https://…")));
        let sub = cx.subscribe_in(&url, window, |this, _, e: &InputEvent, window, cx| match e {
            InputEvent::Change => {
                if let Some(c) = this.clone.as_mut() {
                    c.existing = None;
                    c.error = None;
                    c.offer = None;
                    c.sign_in = false;
                    // Typing a different URL drops the highlighted repository.
                    let typed = c.url.read(cx).value().to_string();
                    if let Some(l) = c.list.as_mut() {
                        let same = l.selection.as_ref().and_then(|s| l.all().and_then(|all| all.iter().find(|r| r.full_path == *s))).is_some_and(|r| r.clone_url == typed);
                        if !same {
                            l.selection = None;
                            l.picked = None;
                        }
                    }
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.start_clone(window, cx),
            _ => {}
        });
        let accounts = crate::accounts::all();
        let list = (!accounts.is_empty()).then(|| {
            let filter = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Filter repositories")));
            let sub = cx.observe(&filter, |_, _, cx| cx.notify());
            RepoList { accounts, account: 0, loaded: HashMap::new(), errors: HashMap::new(), filter, selection: None, picked: None, _filter_sub: sub, _load: None }
        });
        if list.is_none() {
            url.update(cx, |s, cx| s.focus(window, cx));
        }
        self.clone = Some(Clone { url, parent: default_parent(), running: false, error: None, existing: None, offer: None, sign_in: false, list, _sub: sub });
        self.load_repos(cx);
        cx.notify();
    }

    /// CloneRepoList.load: the current account's list, unless it's there or failed.
    fn load_repos(&mut self, cx: &mut Context<Self>) {
        let Some(l) = self.clone.as_mut().and_then(|c| c.list.as_mut()) else { return };
        let account = l.current().clone();
        let id = account.id();
        if l.loaded.contains_key(&id) || l.errors.contains_key(&id) {
            return;
        }
        l._load = Some(cx.spawn(async move |this, cx| {
            let a = account.clone();
            let r = cx.background_executor().spawn(async move { crate::accounts::repos(&a) }).await;
            this.update(cx, |this, cx| {
                if let Some(l) = this.clone.as_mut().and_then(|c| c.list.as_mut()) {
                    match r {
                        Ok(v) => {
                            l.loaded.insert(id, v);
                        }
                        Err(e) => {
                            l.errors.insert(id, e);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Picking a repository fills in its HTTPS URL.
    fn pick_repo(&mut self, repo: &HostRepo, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.clone.as_mut() else { return };
        let url = c.url.clone();
        if let Some(l) = c.list.as_mut() {
            l.selection = Some(repo.full_path.clone());
            l.picked = Some(l.current().clone());
        }
        let u = repo.clone_url.clone();
        url.update(cx, |s, cx| s.set_value(u, window, cx));
        // set_value's Change compares against the selection, set above.
        if let Some(l) = self.clone.as_mut().and_then(|c| c.list.as_mut()) {
            l.selection = Some(repo.full_path.clone());
            l.picked = Some(l.current().clone());
        }
        cx.notify();
    }

    fn clone_destination(parent: &Path, name: &str) -> PathBuf {
        let base = parent.join(name).to_string_lossy().into_owned();
        PathBuf::from(git_cowork_core::refs::unique_path(&base, |p| Path::new(p).exists()))
    }

    /// CloneSheet.clone: a folder of that name that already is a repository
    /// is offered for opening instead; otherwise `git clone` into a free name.
    fn start_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.clone.as_mut() else { return };
        if c.running {
            return;
        }
        let url = c.url.read(cx).value().trim().to_string();
        let name = clone_folder_name(&url);
        if name.is_empty() {
            return;
        }
        c.error = None;
        c.sign_in = false;
        if let Some(offer) = c.offer.take()
            && let Err(e) = git_cowork_core::ssh_host::trust(&offer)
        {
            c.error = Some(e.to_string());
            cx.notify();
            return;
        }
        let taken = c.parent.join(&name);
        if taken.join(".git").exists() {
            c.existing = Some(taken);
            cx.notify();
            return;
        }
        c.existing = None;
        c.running = true;
        let dest = Self::clone_destination(&c.parent, &name);
        let parent = c.parent.clone();
        // RepoModel.clone: the picked account goes into the new repository's
        // config when its server has several (and the credential hook reads it).
        let picked = c.list.as_ref().and_then(|l| l.picked.clone());
        let pick_arg = picked.filter(|a| crate::accounts::all().iter().filter(|b| b.host == a.host).count() > 1).map(|a| format!("{}={}", git_cowork_core::host::repo_accounts::config_key(&a.host), a.username));
        let _ = window;
        let folder = parent.to_string_lossy().into_owned();
        self._task = Some(cx.spawn(async move |this, cx| {
            let d = dest.clone();
            let from = url.clone();
            let r = cx
                .background_executor()
                .spawn(async move {
                    let dest = d.to_string_lossy().into_owned();
                    let mut args = vec!["clone"];
                    if let Some(p) = &pick_arg {
                        args.extend(["-c", p.as_str()]);
                    }
                    args.extend(["--end-of-options", &url, &dest]);
                    git_cowork_core::log::run(&parent, &args, None).map_err(|e| CloneFailure::new(&e.message, &from))?;
                    // Its submodules too, in a second step: one that can't be
                    // fetched (no access, say) doesn't fail the clone. It then
                    // shows as not loaded, with Update Submodules, and the
                    // error is in the command log.
                    if d.join(".gitmodules").is_file() {
                        let _ = git_cowork_core::submodule::update(&d, &[], &[]);
                    }
                    Ok::<(), CloneFailure>(())
                })
                .await;
            this.update(cx, |this, cx| {
                if let Some(c) = this.clone.as_mut() {
                    c.running = false;
                }
                match r {
                    Ok(()) => {
                        // The next clone starts in the same folder.
                        if let Err(e) = git_cowork_core::settings::update(|s| s.clone_parent = folder) {
                            eprintln!("could not save the settings: {e}");
                        }
                        this.clone = None;
                        this.pending_open = Some(dest);
                    }
                    Err(e) => {
                        if let Some(c) = this.clone.as_mut() {
                            c.error = Some(e.message);
                            c.offer = e.offer;
                            c.sign_in = e.sign_in;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn choose_parent(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(tr("Choose").into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| {
                if let Some(c) = this.clone.as_mut() {
                    c.parent = path;
                    // What was said was about the old folder.
                    c.existing = None;
                    c.error = None;
                    c.sign_in = false;
                    c.offer = None;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A row's context menu (WelcomeView's .contextMenu).
    fn row_menu(&self, menu: RowMenu, at: Point<Pixels>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let card = div()
            .flex()
            .flex_col()
            .min_w(px(160.))
            .p(px(5.))
            .rounded(px(10.))
            .bg(p.menu)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let separator = || div().h(px(1.)).mx(px(9.)).my(px(5.)).bg(p.separator);
        let card = match menu {
            RowMenu::Recent(path) => {
                let (a, b, c) = (path.clone(), path.clone(), path);
                card.child(menu_item("recent-open", tr("Open"), p).on_click(cx.listener(move |this, _, window, cx| {
                    this.menu = None;
                    this.open(a.clone(), window, cx);
                })))
                .child(menu_item("recent-reveal", tr("Show in Files"), p).on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    let _ = crate::external::open(&b.to_string_lossy());
                    cx.notify();
                })))
                .child(separator())
                .child(menu_item("recent-remove", tr("Remove from Recents"), p).on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    remove_recent(&c);
                    this.recents = visible_recents();
                    cx.notify();
                })))
            }
            RowMenu::CloneAccount => {
                let (accounts, current) = self.clone.as_ref().and_then(|c| c.list.as_ref()).map(|l| (l.accounts.clone(), l.account)).unwrap_or_default();
                let accent = p.accent;
                let mut card = card;
                for (i, a) in accounts.iter().enumerate() {
                    card = card.child(
                        div()
                            .id(("clone-account", i))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .h(px(24.))
                            .px(px(9.))
                            .rounded(px(5.))
                            .whitespace_nowrap()
                            .text_color(p.text)
                            .cursor_pointer()
                            .hover(move |s| s.bg(accent).text_color(theme::white(1., 1.)))
                            .child(div().w(px(12.)).when(i == current, |d| d.child(icon("check", 12., p.text))))
                            .child(div().text_size(px(13.)).child(account_label(a)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                if let Some(l) = this.clone.as_mut().and_then(|c| c.list.as_mut()) {
                                    l.account = i;
                                    l.selection = None;
                                }
                                this.load_repos(cx);
                                cx.notify();
                            })),
                    );
                }
                card
            }
            RowMenu::Gitignore | RowMenu::License => {
                let is_gitignore = matches!(menu, RowMenu::Gitignore);
                let starter = self.new_repo.as_ref().map(|n| n.starter).unwrap_or_default();
                let current = if is_gitignore { starter.gitignore } else { starter.license };
                let names: Vec<String> = if is_gitignore { GITIGNORES.iter().map(|(n, _)| n.to_string()).collect() } else { LICENSES.iter().map(|l| l.name.to_string()).collect() };
                let accent = p.accent;
                let mut list = div().id("new-repo-picks").flex().flex_col().max_h(px(320.)).overflow_y_scroll();
                for (i, label) in std::iter::once(tr("None").to_string()).chain(names).enumerate() {
                    let pick = i.checked_sub(1);
                    list = list.child(
                        div()
                            .id(("new-repo-pick", i))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .h(px(24.))
                            .px(px(9.))
                            .rounded(px(5.))
                            .whitespace_nowrap()
                            .text_color(p.text)
                            .cursor_pointer()
                            .hover(move |s| s.bg(accent).text_color(theme::white(1., 1.)))
                            .child(div().w(px(12.)).when(pick == current, |d| d.child(icon("check", 12., p.text))))
                            .child(div().text_size(px(13.)).child(label))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                if let Some(n) = this.new_repo.as_mut() {
                                    if is_gitignore {
                                        n.starter.gitignore = pick;
                                    } else {
                                        n.starter.license = pick;
                                    }
                                    n.update_target(cx);
                                }
                                cx.notify();
                            })),
                    );
                }
                card.child(list)
            }
            RowMenu::Workspace { id, name, root } => {
                let open_id = id.clone();
                card.child(menu_item("workspace-open", tr("Open"), p).on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    cx.emit(super::tabs::TabEvent::OpenWorkspace(open_id.clone()));
                    cx.notify();
                })))
                .children(root.map(|root| {
                    menu_item("workspace-reveal", tr("Show in Files"), p).on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        let _ = crate::external::open(&root);
                        cx.notify();
                    }))
                }))
                .child(separator())
                .child(menu_item("workspace-delete", tr("Delete Workspace…"), p).on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    this.ask_delete = Some((id.clone(), name.clone()));
                    cx.notify();
                })))
            }
        };
        self.popup(card, at, cx)
    }

    /// WorkspaceActions.confirmDelete, asked here.
    fn delete_alert(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, name) = self.ask_delete.clone()?;
        let card = div()
            .id("delete-workspace-card")
            .w(px(320.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(18.))
            .rounded(px(12.))
            .bg(p.content)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(text(trf("Delete the workspace %@?", &[&name]), 13., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(text(tr("Only the list goes. The repositories stay where they are, and open tabs keep showing theirs."), 11., p.secondary).line_height(px(15.)))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .pt(px(8.))
                    .child(super::changes::neutral_button("delete-workspace-cancel", tr("Cancel"), p).on_click(cx.listener(|this, _, _, cx| {
                        this.ask_delete = None;
                        cx.notify();
                    })))
                    .child(super::changes::primary_button("delete-workspace-ok", tr("Delete Workspace"), None, p.deleted, p).on_click(cx.listener(|this, _, _, cx| this.delete_workspace(cx)))),
            );
        Some(
            div()
                .id("delete-workspace-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(alpha(theme::rgb(0., 0., 0.), 0.25))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.ask_delete = None;
                    cx.notify();
                }))
                .child(card)
                .into_any_element(),
        )
    }

    fn delete_workspace(&mut self, cx: &mut Context<Self>) {
        let Some((id, _)) = self.ask_delete.take() else { return };
        if let Err(e) = git_cowork_core::workspace::update(|all| all.retain(|w| w.id != id)) {
            self.note = Some(trf("Couldn't delete the workspace: %@", &[&e]));
        }
        self.reload_workspaces(cx);
        cx.emit(super::tabs::TabEvent::WorkspacesChanged);
    }

    /// A menu card at `at`; a click anywhere else closes it.
    fn popup(&self, card: Div, at: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        // A click anywhere else closes it.
        div()
            .id("row-menu-backdrop")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .child(deferred(anchored().position(at).child(card)))
            .into_any_element()
    }

    /// CloneRepoList's view: header with the account, filter, the list.
    fn repo_list(&self, l: &RepoList, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let account = l.current();
        let header = div()
            .flex()
            .items_center()
            .child(text(tr("Your Repositories"), 11., p.secondary).font_weight(FontWeight::MEDIUM))
            .child(div().flex_1())
            .child(if l.accounts.len() > 1 {
                super::sheets::popup("clone-account", account_label(account), p)
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        this.menu = Some((RowMenu::CloneAccount, ev.position()));
                        cx.notify();
                    }))
                    .into_any_element()
            } else {
                text(account_label(account), 11., p.secondary).into_any_element()
            });
        let id = account.id();
        let shown = l.shown(cx);
        let status: Option<AnyElement> = if let Some(e) = l.errors.get(&id) {
            let id2 = id.clone();
            Some(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .p(px(12.))
                    .child(text(e.clone(), 11., p.deleted).line_height(px(14.)).text_center())
                    .child(push_button("clone-retry", tr("Try Again"), false, true, p).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(l) = this.clone.as_mut().and_then(|c| c.list.as_mut()) {
                            l.errors.remove(&id2);
                        }
                        this.load_repos(cx);
                        cx.notify();
                    })))
                    .into_any_element(),
            )
        } else {
            match l.all() {
                None => Some(text(tr("Loading repositories…"), 11., p.secondary).into_any_element()),
                Some(all) if all.is_empty() => Some(text(trf("No repositories on %@", &[&account.host]), 11., p.secondary).into_any_element()),
                Some(_) if shown.is_empty() => Some(text(tr("No matches"), 11., p.secondary).into_any_element()),
                _ => None,
            }
        };
        let accent = p.accent;
        let selection = l.selection.clone();
        let rows = shown.into_iter().enumerate().map(|(i, repo)| {
            let on = selection.as_deref() == Some(repo.full_path.as_str());
            let fg = if on { theme::white(1., 1.) } else { p.text };
            let sub = if on { theme::white(0.85, 1.) } else { p.secondary };
            let date = repo.updated_at.map(|t| {
                use chrono::{Local, TimeZone};
                let short = Local.timestamp_opt(t, 0).single().map(|d| d.format("%-d %b %y").to_string()).unwrap_or_default();
                git_cowork_core::git::relative(t, &short)
            });
            let r2 = repo.clone();
            div()
                .id(("clone-repo", i))
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(24.))
                .px(px(8.))
                .mx(px(4.))
                .rounded(px(5.))
                .when(on, |d| d.bg(accent))
                .cursor_pointer()
                .child(
                    div()
                        .id(("clone-private", i))
                        .w(px(16.))
                        .flex()
                        .justify_center()
                        .child(icon(if repo.is_private { "lock" } else { "book" }, 13., sub))
                        .tooltip(super::help::help_in_sheet(if repo.is_private { tr("Private") } else { tr("Public") }, p.dark)),
                )
                .child(text(repo.full_path.clone(), 13., fg).min_w_0().flex_1().truncate())
                .children(date.zip(repo.updated_at).map(|(d, t)| {
                    div()
                        .id(("clone-date", i))
                        .flex_none()
                        .child(text(d, 11., sub))
                        .tooltip(super::help::help_in_sheet(super::task_panel::full_date_unix(t), p.dark))
                }))
                .tooltip(super::help::help_in_sheet(repo.clone_url.clone(), p.dark))
                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    if this.clone.as_ref().is_some_and(|c| c.running) {
                        return;
                    }
                    this.pick_repo(&r2, window, cx);
                    if ev.click_count() >= 2 {
                        this.start_clone(window, cx);
                    }
                }))
        });
        let list = div()
            .relative()
            .h(px(220.))
            .rounded(px(6.))
            .border_1()
            .border_color(p.separator)
            .bg(p.content)
            .overflow_hidden()
            .child(div().id("clone-repos").size_full().py(px(4.)).overflow_y_scroll().children(rows))
            .children(status.map(|s| div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().px(px(16.)).child(s)));
        // SearchField("Filter repositories", clearHelp: "Clear filter"):
        // magnifying glass, the text, and a clear button while there is text.
        let input = l.filter.clone();
        let filtering = !input.read(cx).value().is_empty();
        let filter = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(26.))
            .px(px(8.))
            .rounded(px(7.))
            .bg(p.control)
            .text_size(px(13.))
            .child(icon("search", 13., p.secondary))
            .child(div().flex_1().min_w_0().overflow_hidden().text_color(p.text).child(Input::new(&input)))
            .when(filtering, |d| {
                d.child(
                    div()
                        .id("clone-filter-clear")
                        .tooltip(super::help::help_in_sheet(tr("Clear filter"), p.dark))
                        .cursor_pointer()
                        .child(icon("circle-x", 13., p.secondary))
                        .on_click(cx.listener(move |_, _, window, cx| {
                            input.update(cx, |s, cx| s.set_value("", window, cx));
                            cx.notify();
                        })),
                )
            });
        div().flex().flex_col().gap(px(8.)).child(header).child(filter).child(list).into_any_element()
    }

    fn tile(&self, id: &'static str, title: &'static str, subtitle: &'static str, ic: &'static str, shortcut: String, p: &Palette) -> Stateful<Div> {
        div()
            .id(id)
            .flex_1()
            // Three side by side at the content's width; a narrower window
            // (one made smaller from outside) puts them below each other.
            .min_w(px(200.))
            .flex()
            .items_start()
            .gap(px(12.))
            .p(px(12.))
            .rounded(px(6.))
            .bg(p.card_fill)
            .border_1()
            .border_color(p.card_border)
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .child(div().w(px(24.)).flex_none().child(icon(ic, 20., p.accent)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    // German puts a space before "…": keep it with the word.
                    .child(text(title.replace(" …", "\u{a0}…"), 13., p.text).font_weight(FontWeight::MEDIUM).line_height(px(16.)))
                    .child(text(subtitle, 11., p.secondary).line_height(px(14.))),
            )
            // Theme.Font.small, tertiary; the content width makes room.
            .child(text(shortcut, 11., p.tertiary).flex_none())
    }

    fn clone_sheet(&self, c: &Clone, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let name = clone_folder_name(&c.url.read(cx).value());
        let ok = !name.is_empty() && !c.running;
        let small = |t: String, col: Rgba| text(t, 11., col).line_height(px(14.));
        let label = |t: &'static str| text(t, 11., p.secondary).font_weight(FontWeight::MEDIUM);
        let mut body = div().flex().flex_col().gap(px(10.));
        if let Some(l) = &c.list {
            body = body.child(self.repo_list(l, p, cx));
        }
        // Linux (the user asked for it): labelled URL and folder fields of
        // one height, the folder a field with Choose… at its end, in place of
        // CloneSheet's path in small print beside a button.
        let choose = !c.running;
        let folder = super::sheets::field_frame(p)
            .id("clone-folder")
            .h(px(30.))
            .pl(px(8.))
            .pr(px(3.))
            .gap(px(6.))
            .child(icon("folder", 14., p.secondary))
            // A long path loses its middle: its start and the folder stay.
            .child(div().flex_1().min_w_0().child(text(tilde(&c.parent), 13., p.text).whitespace_nowrap().overflow_hidden().text_ellipsis_middle()))
            // The whole field picks the folder, its button too.
            .child(push_button("clone-choose", tr("Choose…"), false, choose, p).rounded(px(4.)))
            .when(choose, |d| d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.choose_parent(cx))));
        body = body
            .child(div().flex().flex_col().gap(px(6.)).child(label(if c.list.is_some() { tr("Or Enter a URL") } else { tr("URL") })).child(field(&c.url, p).h(px(30.)).px(px(8.))))
            .child(div().flex().flex_col().gap(px(6.)).child(label(tr("Folder"))).child(folder));
        if let Some(existing) = c.existing.clone() {
            let e2 = existing.clone();
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .p(px(10.))
                    .rounded(px(8.))
                    .bg(alpha(p.accent, 0.10))
                    .child(icon("folder", 14., p.accent))
                    .child(div().flex_1().min_w_0().child(small(trf("%@ already holds a git repository.", &[&tilde(&existing)]), p.text)))
                    .child(push_button("clone-open-it", tr("Open It"), false, true, p).on_click(cx.listener(move |this, _, window, cx| {
                        this.clone = None;
                        this.open(e2.clone(), window, cx);
                    }))),
            );
        } else if !name.is_empty() {
            // "Clones into" as text, the folder it makes stands out.
            let dest = tilde(&Self::clone_destination(&c.parent, &name));
            let marked = trf("Clones into %@", &[&"\u{0}"]);
            let (before, after) = marked.split_once('\u{0}').unwrap_or((marked.as_str(), ""));
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_w_0()
                    .child(icon("folder-down", 14., p.secondary))
                    .when(!before.trim().is_empty(), |d| d.child(text(before.trim().to_string(), 13., p.secondary).flex_none()))
                    .child(text(dest, 13., p.text).font_weight(FontWeight::MEDIUM).min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis_middle())
                    .when(!after.trim().is_empty(), |d| d.child(text(after.trim().to_string(), 13., p.secondary).flex_none())),
            );
        }
        let card = div()
            .id("clone-card")
            .w(px(if c.list.is_some() { 540. } else { 480. }))
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .rounded(px(12.))
            .bg(p.content)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(text(tr("Clone Repository"), 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(body)
            .children(c.error.clone().map(|e| small(e, if c.offer.is_some() { p.secondary } else { p.deleted })))
            .when(c.sign_in, |d| {
                d.child(div().flex().child(push_button("clone-accounts", tr("Open Accounts"), false, true, p).on_click(cx.listener(|this, _, _, cx| {
                    super::settings_window::open_settings_at(this.force_dark, Some(super::settings_window::SettingsTab::Accounts), cx)
                }))))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when(c.running, |d| d.child(icon("loader-circle", 12., p.secondary)).child(text(tr("Cloning…"), 11., p.secondary)))
                    .child(div().flex_1())
                    .child(push_button("clone-cancel", tr("Cancel"), false, !c.running, p).when(!c.running, |d| {
                        d.on_click(cx.listener(|this, _, window, cx| this.cancel_clone(window, cx)))
                    }))
                    .child(push_button("clone-confirm", if c.offer.is_some() { tr("Trust and Clone") } else { tr("Clone") }, true, ok, p).when(ok, |d| d.on_click(cx.listener(|this, _, window, cx| this.start_clone(window, cx))))),
            );
        div()
            .id("clone-backdrop")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_center()
            .bg(alpha(theme::rgb(0., 0., 0.), 0.15))
            // A window of its own (from a repository window): the sheet is the window.
            .child(card)
            .into_any_element()
    }

    /// New Repository: name, folder, and what Create will do there.
    /// "Start with": README, .gitignore and license, as GitHub offers them
    /// when it makes a repository; they make up the first commit.
    fn starter_options(&self, n: &NewRepo, p: &Palette, cx: &mut Context<Self>) -> Div {
        let s = n.starter;
        let label = |t: &'static str| div().w(px(72.)).flex_none().child(text(t, 13., p.text));
        let gitignore = s.gitignore.and_then(|i| GITIGNORES.get(i)).map(|(n, _)| n.to_string()).unwrap_or_else(|| tr("None").into());
        let license = s.license.and_then(|i| LICENSES.get(i)).map(|l| l.name.to_string()).unwrap_or_else(|| tr("None").into());
        let readme = div()
            .id("new-repo-readme")
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .child(super::sheets::check_box(s.readme, p))
            .child(text(tr("README.md with the name as its heading"), 13., p.text))
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(n) = this.new_repo.as_mut() {
                    n.starter.readme = !n.starter.readme;
                    n.update_target(cx);
                }
                cx.notify();
            }));
        let kept = &n.kept;
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(text(tr("Start with"), 11., p.secondary).font_weight(FontWeight::MEDIUM))
            .child(readme)
            .child(
                div().flex().items_center().gap(px(8.)).child(label(tr(".gitignore"))).child(super::sheets::popup("new-repo-gitignore", gitignore, p).on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                    this.menu = Some((RowMenu::Gitignore, ev.position()));
                    cx.notify();
                }))),
            )
            .child(
                div().flex().items_center().gap(px(8.)).child(label(tr("License"))).child(super::sheets::popup("new-repo-license", license, p).on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                    this.menu = Some((RowMenu::License, ev.position()));
                    cx.notify();
                }))),
            )
            .when(!kept.is_empty(), |d| d.child(text(trf("Already there, stays as it is: %@", &[&kept.join(", ")]), 11., p.secondary).line_height(px(14.))))
            .when(!s.is_empty() && kept.len() < [s.readme, s.gitignore.is_some(), s.license.is_some()].iter().filter(|b| **b).count(), |d| {
                d.child(text(tr("They make up the first commit, on their own."), 11., p.secondary).line_height(px(14.)))
            })
    }

    fn new_repo_sheet(&self, n: &NewRepo, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let small = |t: String, col: Rgba| text(t, 11., col).line_height(px(14.));
        let label = |t: &'static str| text(t, 11., p.secondary).font_weight(FontWeight::MEDIUM);
        let choose = !n.running;
        let folder = super::sheets::field_frame(p)
            .id("new-repo-folder")
            .h(px(30.))
            .pl(px(8.))
            .pr(px(3.))
            .gap(px(6.))
            .child(icon("folder", 14., p.secondary))
            .child(div().flex_1().min_w_0().child(text(tilde(&n.parent), 13., p.text).whitespace_nowrap().overflow_hidden().text_ellipsis_middle()))
            .child(push_button("new-repo-choose", tr("Choose…"), false, choose, p).rounded(px(4.)))
            .when(choose, |d| d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.choose_new_repo_parent(cx))));
        let name = n.name.read(cx).value().to_string();
        let name_problem = (!name.trim().is_empty()).then(|| new_repo::name_problem(&name)).flatten();
        let dest = n.dest(cx);
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().flex().flex_col().gap(px(6.)).child(label(tr("Name"))).child(field(&n.name, p).h(px(30.)).px(px(8.))))
            .children(name_problem.map(|m| small(m.to_string(), p.deleted)))
            .child(div().flex().flex_col().gap(px(6.)).child(label(tr("Folder"))).child(folder));
        // "Creates" / "Makes … a repository" as text, the folder stands out.
        let line = |key: &str, ic: &'static str, dest: &Path| {
            let marked = trf(key, &[&"\u{0}"]);
            let (before, after) = marked.split_once('\u{0}').unwrap_or((marked.as_str(), ""));
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .min_w_0()
                .child(icon(ic, 14., p.secondary))
                .when(!before.trim().is_empty(), |d| d.child(text(before.trim().to_string(), 13., p.secondary).flex_none()))
                .child(text(tilde(dest), 13., p.text).font_weight(FontWeight::MEDIUM).min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis_middle())
                .when(!after.trim().is_empty(), |d| d.child(text(after.trim().to_string(), 13., p.secondary).flex_none()))
        };
        let mut ok = false;
        match (&n.target, &dest) {
            (Some(Target::New), Some(d)) => {
                ok = true;
                body = body.child(line("Creates %@", "folder-plus", d));
            }
            (Some(Target::Existing), Some(d)) => {
                ok = true;
                body = body.child(line("Makes %@ a repository", "folder-git", d)).child(small(tr("The folder exists already. Its files stay as they are and aren't committed.").into(), p.secondary));
            }
            (Some(Target::Repository), Some(d)) => {
                let d2 = d.clone();
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .p(px(10.))
                        .rounded(px(8.))
                        .bg(alpha(p.accent, 0.10))
                        .child(icon("folder", 14., p.accent))
                        .child(div().flex_1().min_w_0().child(small(trf("%@ already holds a git repository.", &[&tilde(d)]), p.text)))
                        .child(push_button("new-repo-open-it", tr("Open It"), false, true, p).on_click(cx.listener(move |this, _, window, cx| {
                            this.new_repo = None;
                            this.open(d2.clone(), window, cx);
                        }))),
                );
            }
            (Some(Target::Refused(why)), _) => body = body.child(small(why.clone(), p.deleted)),
            _ => {}
        }
        if ok {
            body = body.child(self.starter_options(n, p, cx));
        }
        let ok = ok && !n.running;
        let card = div()
            .id("new-repo-card")
            .w(px(480.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .rounded(px(12.))
            .bg(p.content)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(text(tr("New Repository"), 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(body)
            .child(small(tr("After the first commit, Push offers to publish it on GitHub, GitLab or Gitea with a signed-in account.").into(), p.tertiary))
            .children(n.error.clone().map(|e| small(e, p.deleted).font_family(theme::MONO)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when(n.running, |d| d.child(icon("loader-circle", 12., p.secondary)).child(text(tr("Creating…"), 11., p.secondary)))
                    .child(div().flex_1())
                    .child(push_button("new-repo-cancel", tr("Cancel"), false, !n.running, p).when(!n.running, |d| {
                        d.on_click(cx.listener(|this, _, window, cx| this.cancel_clone(window, cx)))
                    }))
                    .child(push_button("new-repo-create", tr("Create"), true, ok, p).when(ok, |d| d.on_click(cx.listener(|this, _, window, cx| this.create_repo(window, cx))))),
            );
        div()
            .id("new-repo-backdrop")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_center()
            .bg(alpha(theme::rgb(0., 0., 0.), 0.15))
            .child(card)
            .into_any_element()
    }
}

impl Render for WelcomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme::match_text_fields(&self.palette(window), cx);
        if let Some(path) = self.pending_open.take() {
            self.open(path, window, cx);
        }
        super::help::menu_shown(window, cx.entity_id(), self.menu.is_some());
        super::help::sheet_shown(window, cx.entity_id(), self.clone.is_some() || self.new_repo.is_some() || self.ask_delete.is_some());
        let p = self.palette(window);
        let section = |title: &'static str, n: usize| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .child(text(title, 11., p.secondary).font_weight(FontWeight::SEMIBOLD))
                .child(text(n.to_string(), 11., p.secondary).font_weight(FontWeight::SEMIBOLD))
        };
        let mut recent = div().flex().flex_col();
        if self.recents.is_empty() {
            recent = recent.child(div().p(px(8.)).child(text(tr("Repositories you open show up here"), 11., p.tertiary)));
        }
        for (i, path) in self.recents.iter().enumerate() {
            let (open, forget) = (path.clone(), path.clone());
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            recent = recent.child(
                div()
                    .id(("recent", i))
                    .tooltip(super::help::help(path.display().to_string(), p.dark))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(4.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(div().w(px(20.)).flex().justify_center().child(icon("folder", 15., p.secondary)))
                    .child(text(name, 13., p.text).font_weight(FontWeight::MEDIUM).flex_none())
                    .child(text(tilde(path), 11., p.secondary).min_w_0().truncate())
                    .on_click(cx.listener(move |this, _, window, cx| this.open(open.clone(), window, cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        this.menu = Some((RowMenu::Recent(forget.clone()), ev.position));
                        cx.notify();
                    })),
            );
        }
        // WelcomeView: the saved workspaces, above the recent repositories.
        let mut workspaces = div().flex().flex_col();
        for (i, w) in self.workspaces.iter().enumerate() {
            let id = w.id.clone();
            let menu = RowMenu::Workspace { id: w.id.clone(), name: w.name.clone(), root: w.scan_root.clone() };
            let n = w.repos.len();
            workspaces = workspaces.child(
                div()
                    .id(("workspace", i))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(4.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(div().w(px(20.)).flex().justify_center().child(icon("layers", 15., p.secondary)))
                    .child(text(w.name.clone(), 13., p.text).font_weight(FontWeight::MEDIUM).flex_none())
                    .child(text(if n == 1 { tr("1 repository").to_string() } else { trf("%lld repositories", &[&n]) }, 11., p.secondary).flex_none())
                    .children(w.scan_root.as_ref().map(|r| text(tilde(Path::new(r)), 11., p.tertiary).min_w_0().truncate()))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(super::tabs::TabEvent::OpenWorkspace(id.clone()))))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        this.menu = Some((menu.clone(), ev.position));
                        cx.notify();
                    })),
            );
        }
        let has_workspaces = !self.workspaces.is_empty();
        let workspace_count = self.workspaces.len();
        // WelcomeView.Layout.contentWidth is 640 with shortcuts like ⇧⌘O
        // (about 29 pt in the Mac's screenshot 13). Linux's are longer
        // ("Strg+Umschalt+O"): each tile gets that much more, so the title
        // column keeps the Mac's width instead of breaking words.
        let longest = ["Ctrl+O", "Ctrl+Shift+O", "Ctrl+Alt+O"]
            .map(|k| super::text_width(&git_cowork_core::shortcuts::labels(tr(k)), 11., FontWeight::NORMAL, window))
            .into_iter()
            .fold(0., f32::max);
        let content_width = 640. + 3. * (longest - 29.).max(0.);
        let content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(text("git-cowork", 26., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(text(tr("Branches, history and worktrees. Plain git underneath."), 13., p.secondary)),
            )
            .child(
                // Linux: two rows of two, since New Repository (this app's
                // own) made it four; the Mac has one row of three.
                div()
                    .flex()
                    .flex_col()
                    // HStack(spacing: Theme.Space.l)
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(12.))
                            .child(self.tile("welcome-open", tr("Open Repository…"), tr("A repository or worktree folder"), "folder", git_cowork_core::shortcuts::labels(tr("Ctrl+O")), &p).on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx))))
                            .child(
                                self.tile("welcome-clone", tr("Clone Repository…"), tr("From a URL into a new folder"), "circle-arrow-down", git_cowork_core::shortcuts::labels(tr("Ctrl+Shift+O")), &p)
                                    .on_click(cx.listener(|this, _, window, cx| this.show_clone(window, cx))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(12.))
                            .child(
                                self.tile("welcome-new", tr("New Repository…"), tr("In a new folder or one with files"), "folder-plus", git_cowork_core::shortcuts::labels(tr("Ctrl+N")), &p)
                                    .on_click(cx.listener(|this, _, window, cx| this.show_new_repo(None, window, cx))),
                            )
                            .child(
                                self.tile("welcome-scan", tr("Scan Folder…"), tr("Keeps its repositories as a workspace"), "layers", git_cowork_core::shortcuts::labels(tr("Ctrl+Alt+O")), &p)
                                    .on_click(|_, window, cx| window.dispatch_action(Box::new(super::tabs::ScanFolder), cx)),
                            ),
                    ),
            )
            .when(has_workspaces, |d| d.child(div().flex().flex_col().gap(px(4.)).child(section(tr("Workspaces"), workspace_count)).child(workspaces)))
            .child(div().flex().flex_col().gap(px(4.)).child(section(tr("Recent"), self.recents.len())).child(recent))
            .children(self.note.clone().map(|n| {
                let folder = self.note_folder.clone();
                div()
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(text(n, 11., p.deleted).min_w_0())
                    .children(folder.map(|f| {
                        push_button("welcome-make-repo", tr("Create Repository Here…"), false, true, &p)
                            .on_click(cx.listener(move |this, _, window, cx| this.show_new_repo(Some(f.clone()), window, cx)))
                    }))
            }))
            .when(self.opening, |d| d.child(div().px(px(8.)).flex().items_center().gap(px(6.)).child(icon("loader-circle", 12., p.secondary)).child(text("Opening…", 11., p.secondary))))
            .child(div().px(px(8.)).child(text(tr("Tip: drop a folder anywhere in this window"), 11., p.tertiary)));
        let clone = self.clone.as_ref().map(|c| self.clone_sheet(c, &p, cx));
        let new_repo = self.new_repo.as_ref().map(|n| self.new_repo_sheet(n, &p, cx));
        let menu = self.menu.clone().map(|(m, at)| self.row_menu(m, at, &p, cx));
        let delete = self.delete_alert(&p, cx);
        div()
            .id("welcome")
            .track_focus(&self.focus)
            .key_context("Welcome")
            .on_action(cx.listener(|this, _: &WelcomeOpen, _, cx| this.choose_folder(cx)))
            .on_action(cx.listener(|this, _: &WelcomeClone, window, cx| this.show_clone(window, cx)))
            .on_action(cx.listener(|this, _: &WelcomeNewRepository, window, cx| this.show_new_repo(None, window, cx)))
            .on_action(cx.listener(|this, _: &WelcomeSettings, _, cx| super::settings_window::open_settings(this.force_dark, cx)))
            .on_action(cx.listener(|this, _: &WelcomeCancel, window, cx| {
                if this.ask_delete.is_some() || this.menu.is_some() {
                    this.ask_delete = None;
                    this.menu = None;
                    cx.notify();
                } else if let Some(input) = this.clone.as_ref().and_then(|c| c.list.as_ref()).map(|l| l.filter.clone()).filter(|f| f.focus_handle(cx).is_focused(window) && !f.read(cx).value().is_empty()) {
                    // SearchField.onExitCommand: Esc in the filter clears it first.
                    input.update(cx, |s, cx| s.set_value("", window, cx));
                    cx.notify();
                } else if this.clone.as_ref().is_some_and(|c| !c.running) || this.new_repo.as_ref().is_some_and(|n| !n.running) {
                    this.cancel_clone(window, cx);
                }
            }))
            .relative()
            .size_full()
            .font_family(theme::FONT)
            // Text fields draw in the inherited color (HistoryView's root too).
            .text_color(p.text)
            // Only the clone sheet: over the repository tab, which stays visible.
            .when(!self.only_sheet, |d| d.bg(p.content))
            .flex()
            .justify_center()
            .overflow_y_scroll()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if let Some(p) = paths.paths().first() {
                    this.open(p.clone(), window, cx);
                }
            }))
            // As wide as WelcomeView.Layout.contentWidth, narrower when the
            // window is: then nothing is cut off at the left.
            .when(!self.only_sheet, |d| d.child(div().w_full().max_w(px(content_width + 64.)).pt(px(72.)).px(px(32.)).pb(px(32.)).child(content)))
            .children(clone)
            .children(new_repo)
            .children(menu)
            .children(delete)
    }
}

actions!(welcome, [WelcomeOpen, WelcomeClone, WelcomeNewRepository, WelcomeCancel, WelcomeSettings]);

pub fn bind_welcome_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-o"), WelcomeOpen, Some("Welcome")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-shift-o"), WelcomeClone, Some("Welcome")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-n"), WelcomeNewRepository, Some("Welcome")),
        KeyBinding::new("escape", WelcomeCancel, Some("Welcome")),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-,"), WelcomeSettings, Some("Welcome")),
    ]);
}

#[cfg(test)]
mod tests {
    use super::clone_folder_name;

    #[test]
    fn folder_names() {
        assert_eq!(clone_folder_name("git@github.com:org/repo.git"), "repo");
        assert_eq!(clone_folder_name("https://gitlab.com/a/b/tool/"), "tool");
        assert_eq!(clone_folder_name("  ssh://host:22/x/y.git "), "y");
        assert_eq!(clone_folder_name(""), "");
    }
}
