//! SettingsView.swift: one window (Ctrl+,), changes apply at once and are
//! saved in core::settings. Shown are the settings that do something here:
//! Language and the update check aren't ported (updates come
//! with the package manager). Accounts (AccountsSettings.swift) has browser
//! sign-in, Add Token and Create SSH Key; no SSH Host Entry (see ssh_keys).
//! Its page lists only the connections; the ways to add one are in the menu
//! of New Connection (this app's own; the Mac has a button for each).
//!
//! The Mac shows one long form; here the sections are split over tabs
//! (this app's own, asked for by the user), each page scrolling on its own.
//!
//! The first-launch setup (Linux addition, `onboarding`) is this view in
//! another window: steps instead of the form, over the same sign-in sheets.

mod onboarding;
pub use onboarding::{onboarding_open, open_onboarding};

use git_cowork_core::i18n::{tr, trf};
use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::base::input::{Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::git_config::{self, Scope};
use git_cowork_core::host::{self, HostAccount};
use git_cowork_core::remote_links::HostKind;
use git_cowork_core::settings::{self, Appearance, Language, Settings};

use crate::accounts;

use super::text;
use crate::theme::{self, Palette, white};

/// Grouped-form colors, sampled from the Mac's Settings (09-settings-*).
struct Form {
    window: Rgba,
    card: Rgba,
    border: Rgba,
    separator: Rgba,
    segment: Rgba,
    segment_on: Rgba,
    segment_divider: Rgba,
    switch_off: Rgba,
}

impl Form {
    fn new(p: &Palette) -> Self {
        if p.dark {
            Form {
                window: white(0.157, 1.),
                card: white(0.169, 1.),
                border: white(0.271, 1.),
                separator: white(0.208, 1.),
                segment: white(0.212, 1.),
                segment_on: white(0.408, 1.),
                segment_divider: white(0.176, 1.),
                switch_off: white(1., 0.16),
            }
        } else {
            Form {
                window: white(0.965, 1.),
                card: white(0.949, 1.),
                border: white(0.894, 1.),
                separator: white(0.906, 1.),
                segment: white(0.902, 1.),
                segment_on: white(1., 1.),
                segment_divider: white(0.808, 1.),
                switch_off: white(0.847, 1.),
            }
        }
    }
}

pub struct SettingsView {
    force_dark: Option<bool>,
    /// The page shown.
    tab: SettingsTab,
    editor: Entity<InputState>,
    terminal: Entity<InputState>,
    /// The editors and terminals installed, suggested under the ⌃⌄ of
    /// their field (looked up when the window opens).
    editors: Vec<String>,
    terminals: Vec<String>,
    /// The field whose suggestions are open.
    app_menu: Option<AppField>,
    /// What an empty Editor and Terminal field mean ("Automatic: Terminal").
    auto_names: [String; 2],
    hosts: Entity<TextareaState>,
    git_path: String,
    /// Settings › Git: the global git config as last read, its three text
    /// fields (key, field), and what went wrong reading or saving it.
    git_config: git_config::Config,
    git_fields: Vec<(&'static str, Entity<InputState>)>,
    git_error: Option<String>,
    /// New Connection's menu is open.
    connect_menu: bool,
    /// Add Access Token, while open.
    token_sheet: Option<TokenSheet>,
    /// Sign In to GitHub/GitLab/Forgejo, while open.
    browser_sheet: Option<BrowserSheet>,
    /// Use gh Login, while open.
    gh_sheet: Option<GhSheet>,
    /// Whether `gh` is on PATH (looked up when the window opens).
    gh_installed: bool,
    /// Create SSH Key, while open.
    key_sheet: Option<KeySheet>,
    /// A key being made, by account id. Kept here, not in the sheet, so
    /// closing the sheet doesn't cancel it: once the host has the key the
    /// account must record it, and the row must stop offering another.
    key_creating: Option<(String, Task<()>)>,
    /// Signing out failed (the keyring kept the token).
    account_error: Option<String>,
    /// Holds the keyboard when no field does (the sign-in code view), so Esc works.
    focus: FocusHandle,
    /// In the first-launch setup's window: its steps, shown instead of the form.
    onboarding: Option<onboarding::Onboarding>,
    /// Settings › Shortcuts: the default being given a new key, what catches
    /// the keys meanwhile, and why the last one couldn't be used.
    recording: Option<(&'static str, Subscription)>,
    /// The custom SSH agent's socket.
    agent: Entity<InputState>,
    shortcut_error: Option<String>,
    shortcut_search: Entity<InputState>,
    _subs: Vec<Subscription>,
}

/// TokenSheet: a personal access token, checked with the host before it is kept.
struct TokenSheet {
    kind: HostKind,
    host: Entity<InputState>,
    token: Entity<InputState>,
    working: bool,
    error: Option<String>,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

/// BrowserSignInSheet: device flow. A code shows, the user approves it in
/// the browser, the sheet polls until a token comes. At Gitea and Forgejo
/// there is no code: the browser itself comes back (`browser_sign_in`).
struct BrowserSheet {
    kind: HostKind,
    host: Entity<InputState>,
    client: Entity<InputState>,
    code: Option<host::DeviceCode>,
    /// Gitea and Forgejo: the page open in the browser.
    page: Option<String>,
    working: bool,
    error: Option<String>,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

/// CreateSSHKeySheet: makes a key for one account and adds it on the host.
struct KeySheet {
    account: HostAccount,
    /// Where the key will go, as shown (~ for the home folder).
    shown_path: String,
    error: Option<crate::ssh_keys::KeyError>,
    /// The keys there already (agent, ~/.ssh); None while they are read.
    existing: Option<Vec<crate::ssh_keys::ExistingKey>>,
    _task: Task<()>,
}

/// Use gh Login (Linux addition): the GitHub CLI's accounts, to add.
struct GhSheet {
    logins: Option<Vec<host::gh_cli::GhLogin>>,
    /// The login being added (host, login).
    adding: Option<(String, String)>,
    error: Option<String>,
    _task: Option<Task<()>>,
}

const KINDS: [HostKind; 3] = [HostKind::Github, HostKind::Gitlab, HostKind::Gitea];

/// A server's icon. GitHub lets others show its logo for "works with
/// GitHub", but only in plain black or white. GitLab's trademark guidelines
/// refuse theirs in other programs' interfaces, and a Gitea can't be told
/// from a Forgejo here: those get a neutral server.
fn kind_icon(kind: HostKind, size: f32, p: &Palette) -> Svg {
    match kind {
        HostKind::Github => super::icon("github", size, if p.dark { white(1., 1.) } else { white(0., 1.) }),
        HostKind::Gitlab | HostKind::Gitea => super::icon("server", size, p.secondary),
    }
}

/// What New Connection offers.
#[derive(Clone, Copy)]
enum ConnectWay {
    Browser(HostKind),
    Token,
    /// The GitHub CLI's sign-in, when gh is installed.
    Gh,
}

/// Settings › Apps' two fields.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AppField {
    Editor,
    Terminal,
}

/// The pages of Settings, in the order of the tab bar.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum SettingsTab {
    #[default]
    General,
    Accounts,
    Apps,
    Workspaces,
    Cowork,
    Git,
    Shortcuts,
}

impl SettingsTab {
    const ALL: [SettingsTab; 7] = [Self::General, Self::Accounts, Self::Apps, Self::Workspaces, Self::Cowork, Self::Git, Self::Shortcuts];

    /// Its icon and label in the tab bar.
    fn look(self) -> (&'static str, &'static str) {
        match self {
            Self::General => ("settings", tr("General")),
            Self::Accounts => ("user-round", tr("Accounts")),
            Self::Apps => ("app-window", tr("Apps")),
            Self::Workspaces => ("folder-tree", tr("Workspaces")),
            Self::Cowork => ("square-check-big", "Cowork"),
            Self::Git => ("git-branch", "Git"),
            Self::Shortcuts => ("keyboard", tr("Shortcuts")),
        }
    }

    /// "accounts", "git", … (the `--demo settings:<tab>` of a test run).
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| format!("{t:?}").eq_ignore_ascii_case(name))
    }
}

/// Where a custom SSH agent is until another path is typed.
const CUSTOM_AGENT: &str = "~/.ssh/agent.sock";

/// Saves a change and redraws every window (appearance, link labels).
fn change(f: impl FnOnce(&mut Settings), cx: &mut App) {
    if let Err(e) = settings::update(f) {
        eprintln!("could not save settings: {e}");
    }
    theme::apply_appearance(cx);
    #[cfg(target_os = "macos")]
    crate::menu_bar::apply(cx);
    cx.refresh_windows();
}

impl SettingsView {
    /// `step`: the setup's window, at that step (from 0); None: Settings.
    fn new(force_dark: Option<bool>, step: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let s = settings::current();
        // What an empty field means. Without an editor, open_editor hands the
        // folder or file to the system (Finder, the file's default app).
        let auto = |name: Option<String>, none: &str| name.map(|n| trf("Automatic: %@", &[&n])).unwrap_or_else(|| none.to_string());
        let auto_names = [auto(crate::external::installed_editor(), tr("Automatic: the default app")), auto(crate::external::installed_terminal(), tr("Automatic"))];
        let editor = cx.new(|cx| InputState::new(window, cx).placeholder(auto_names[0].clone()).default_value(s.editor.clone()));
        let terminal = cx.new(|cx| InputState::new(window, cx).placeholder(auto_names[1].clone()).default_value(s.terminal.clone()));
        let hosts = cx.new(|cx| TextareaState::new(window, cx).placeholder("git.example.com = gitlab").rows(4).default_value(s.host_overrides.clone()));
        // The fields hold what is typed; every change is saved as it comes.
        let own_agent = if matches!(s.ssh_agent.as_str(), "" | "1password") { CUSTOM_AGENT.to_string() } else { s.ssh_agent.clone() };
        let agent = cx.new(|cx| InputState::new(window, cx).default_value(own_agent));
        let shortcut_search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search by command or keys")));
        let subs = vec![
            cx.observe(&shortcut_search, |_, _, cx| cx.notify()),
            cx.subscribe_in(&agent, window, |_, st, e: &InputEvent, _, cx| {
                // Empty would mean the system's: that is a choice of its own.
                let v = st.read(cx).value().trim().to_string();
                if matches!(e, InputEvent::Change) && !v.is_empty() && !matches!(settings::current().ssh_agent.as_str(), "" | "1password") {
                    change(|s| s.ssh_agent = v, cx);
                }
            }),
            cx.subscribe_in(&editor, window, |_, st, e: &InputEvent, _, cx| {
                if let InputEvent::Change = e {
                    let v = st.read(cx).value().to_string();
                    change(|s| s.editor = v, cx);
                }
            }),
            cx.subscribe_in(&terminal, window, |_, st, e: &InputEvent, _, cx| {
                if let InputEvent::Change = e {
                    let v = st.read(cx).value().to_string();
                    change(|s| s.terminal = v, cx);
                }
            }),
            cx.subscribe_in(&hosts, window, |_, st, e: &InputEvent, _, cx| {
                if let InputEvent::Change = e {
                    let v = st.read(cx).value().to_string();
                    change(|s| s.host_overrides = v, cx);
                }
            }),
        ];
        let git_path = which("git").unwrap_or_else(|| "git".into());
        // The global git config. Its text fields save on Return, when they
        // lose focus, on another tab and when the window closes; not on
        // every key, which would write half-typed names into the file.
        let (git_cfg, git_error) = match git_config::read(Scope::Global) {
            Ok(c) => (c, None),
            Err(e) => (git_config::Config::default(), Some(e)),
        };
        let git_fields: Vec<(&'static str, Entity<InputState>)> = [(git_config::NAME, ""), (git_config::EMAIL, ""), (git_config::DEFAULT_BRANCH, "master")]
            .into_iter()
            .map(|(key, hint)| (key, cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(git_cfg.text(key).to_string()))))
            .collect();
        let mut subs = subs;
        for (key, st) in &git_fields {
            let key = *key;
            subs.push(cx.subscribe_in(st, window, move |this, st, e: &InputEvent, _, cx| {
                if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let v = st.read(cx).value().trim().to_string();
                    this.save_git_text(key, v, cx);
                }
            }));
        }
        if step.is_none() {
            let view = cx.entity().downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                view.update(cx, |this, cx| this.save_git_fields(cx)).ok();
                true
            });
        }
        let onboarding = step.map(|_| onboarding::Onboarding::new(window, cx));
        let mut this = Self { force_dark, tab: SettingsTab::default(), editor, terminal, editors: crate::external::installed_editors(), terminals: crate::external::installed_terminals(), app_menu: None, auto_names, hosts, git_path, git_config: git_cfg, git_fields, git_error, connect_menu: false, token_sheet: None, browser_sheet: None, gh_sheet: None, gh_installed: accounts::gh::installed(), key_sheet: None, key_creating: None, account_error: None, focus: cx.focus_handle(), onboarding, agent, recording: None, shortcut_error: None, shortcut_search, _subs: subs };
        if let Some(step) = step {
            this.go_to_step(step, window, cx);
        }
        this
    }

    fn open_browser_sheet(&mut self, kind: HostKind, host: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let start = host.unwrap_or_else(|| kind.default_host().to_string());
        let host = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Server")).default_value(start));
        let client = cx.new(|cx| InputState::new(window, cx).placeholder(tr("OAuth client ID")));
        let subs = [&host, &client]
            .into_iter()
            .map(|st| {
                cx.subscribe_in(st, window, |this, _, e: &InputEvent, window, cx| match e {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.start_sign_in(window, cx),
                    _ => {}
                })
            })
            .collect();
        host.update(cx, |s, cx| s.focus(window, cx));
        self.browser_sheet = Some(BrowserSheet { kind, host, client, code: None, page: None, working: false, error: None, _task: None, _subs: subs });
        cx.notify();
    }

    /// The server and the client ID to use (saved or typed), and whether it
    /// was typed; None while Continue can't go.
    fn browser_input(&self, cx: &App) -> Option<(HostKind, String, String, bool)> {
        let b = self.browser_sheet.as_ref()?;
        if b.working || b.code.is_some() {
            return None;
        }
        let host = HostAccount::normalize_host(&b.host.read(cx).value())?;
        match accounts::client_id(b.kind, &host) {
            Some(id) => Some((b.kind, host, id, false)),
            None => {
                let typed = b.client.read(cx).value().trim().to_string();
                (!typed.is_empty()).then_some((b.kind, host, typed, true))
            }
        }
    }

    /// BrowserSignInSheet.start. Cancel drops the task, which ends the
    /// waiting; nothing is stored before the token and the user name are
    /// both there.
    fn start_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((kind, host_name, client, entered)) = self.browser_input(cx) else { return };
        let task = cx.spawn_in(window, async move |this, cx| {
            let tokens = match kind {
                HostKind::Gitea => Self::tokens_from_browser(&this, cx, &host_name).await,
                HostKind::Github | HostKind::Gitlab => Self::tokens_for_code(&this, cx, kind, &host_name, &client).await,
            };
            let saved = match tokens {
                Ok(tokens) => Self::keep_account(&this, cx, kind, host_name, entered.then_some(client), tokens).await,
                Err(e) => Err(e),
            };
            this.update(cx, |t, cx| {
                match saved {
                    Ok(()) => {
                        t.browser_sheet = None;
                        cx.refresh_windows();
                    }
                    Err(e) => {
                        if let Some(b) = t.browser_sheet.as_mut() {
                            b.code = None;
                            b.page = None;
                            b.working = false;
                            b.error = Some(e);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        });
        if let Some(b) = self.browser_sheet.as_mut() {
            b.working = true;
            b.error = None;
            b._task = Some(task);
        }
        cx.notify();
    }

    /// GitHub and GitLab: shows the code and polls until it is approved.
    async fn tokens_for_code(this: &WeakEntity<Self>, cx: &mut AsyncWindowContext, kind: HostKind, host_name: &str, client: &str) -> Result<host::TokenSet, String> {
        let (h, c) = (host_name.to_string(), client.to_string());
        let code = cx.background_executor().spawn(async move { accounts::request_code(kind, &h, &c) }).await?;
        this.update_in(cx, |t, window, cx| {
            if let Some(b) = t.browser_sheet.as_mut() {
                b.code = Some(code.clone());
            }
            // The fields go away: keep the keyboard here for Esc.
            window.focus(&t.focus, cx);
            open_verification(&code, cx);
            cx.notify();
        })
        .ok();
        let mut interval = code.interval;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f64(code.expires_in.max(1.));
        loop {
            if std::time::Instant::now() >= deadline {
                return Err(tr("The code expired. Start again.").into());
            }
            cx.background_executor().timer(std::time::Duration::from_secs_f64(interval)).await;
            let (h, c, d) = (host_name.to_string(), client.to_string(), code.device_code.clone());
            match cx.background_executor().spawn(async move { accounts::poll_token(kind, &h, &c, &d) }).await? {
                host::Poll::Token(t) => return Ok(t),
                host::Poll::Pending => {}
                host::Poll::SlowDown => interval += 5.,
                host::Poll::Denied => return Err(tr("Sign-in was declined in the browser.").into()),
                host::Poll::Expired => return Err(tr("The code expired. Start again.").into()),
                host::Poll::Failed(reason) => return Err(trf("Sign-in failed: %@", &[&reason])),
            }
        }
    }

    /// Gitea and Forgejo: opens the server's page and waits until the
    /// browser comes back from it, then comes to the front again.
    async fn tokens_from_browser(this: &WeakEntity<Self>, cx: &mut AsyncWindowContext, host_name: &str) -> Result<host::TokenSet, String> {
        let sign_in = crate::browser_sign_in::BrowserSignIn::start(host_name)?;
        crate::external::open(&sign_in.page).map_err(|e| trf("Couldn't open the browser: %@", &[&e]))?;
        this.update_in(cx, |t, window, cx| {
            if let Some(b) = t.browser_sheet.as_mut() {
                b.page = Some(sign_in.page.clone());
            }
            // As above.
            window.focus(&t.focus, cx);
            cx.notify();
        })
        .ok();
        let deadline = std::time::Instant::now() + crate::browser_sign_in::PATIENCE;
        let answer = loop {
            cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
            if let Some(answer) = sign_in.answer()? {
                break answer;
            }
            if std::time::Instant::now() >= deadline {
                return Err(tr("Nobody approved the sign-in in time. Start again.").into());
            }
        };
        this.update_in(cx, |_, window, cx| {
            cx.activate(true);
            window.activate_window();
        })
        .ok();
        let exchange = sign_in.exchange(answer);
        cx.background_executor().spawn(async move { exchange() }).await
    }

    /// Asks whose tokens these are and keeps both, with the client ID if it
    /// was typed. Not once the sheet is closed.
    async fn keep_account(this: &WeakEntity<Self>, cx: &mut AsyncWindowContext, kind: HostKind, host_name: String, client: Option<String>, tokens: host::TokenSet) -> Result<(), String> {
        let (h, access) = (host_name.clone(), tokens.access.clone());
        let name = cx.background_executor().spawn(async move { accounts::username(kind, &h, &access) }).await?;
        if !this.update(cx, |t, _| t.browser_sheet.is_some()).unwrap_or(false) {
            return Ok(());
        }
        cx.background_executor()
            .spawn(async move {
                if let Some(client) = client {
                    accounts::save_client_id(&host_name, &client).map_err(|e| trf("Couldn't save the client ID. %@", &[&e]))?;
                }
                accounts::add(HostAccount::new(&host_name, kind, &name, host::AuthMethod::Oauth, None), &tokens)
            })
            .await
    }

    /// `host`: the server to start with; None: the kind's usual one.
    fn open_token_sheet(&mut self, kind: HostKind, host: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let start = host.unwrap_or_else(|| kind.default_host().to_string());
        let host = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Server")).default_value(start));
        let token = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Token")).masked(true));
        let subs = [&host, &token]
            .into_iter()
            .map(|st| {
                cx.subscribe_in(st, window, |this, _, e: &InputEvent, window, cx| match e {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.add_token(window, cx),
                    _ => {}
                })
            })
            .collect();
        token.update(cx, |s, cx| s.focus(window, cx));
        self.token_sheet = Some(TokenSheet { kind, host, token, working: false, error: None, _task: None, _subs: subs });
        cx.notify();
    }

    /// The typed server and token, when Add can go.
    fn token_input(&self, cx: &App) -> Option<(HostKind, String, String)> {
        let t = self.token_sheet.as_ref()?;
        let host = HostAccount::normalize_host(&t.host.read(cx).value())?;
        let token = t.token.read(cx).value().trim().to_string();
        (!t.working && !token.is_empty()).then_some((t.kind, host, token))
    }

    /// TokenSheet.add: asks the host whose token it is, then keeps it, but
    /// only if the sheet is still open: Cancel drops the task, and nothing
    /// is stored before the answer comes back here.
    fn add_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((kind, host_name, token)) = self.token_input(cx) else { return };
        let task = cx.spawn_in(window, async move |this, cx| {
            let (h, t) = (host_name.clone(), token.clone());
            let name = cx.background_executor().spawn(async move { accounts::username(kind, &h, &t) }).await;
            let still_open = this.update(cx, |this, _| this.token_sheet.is_some()).unwrap_or(false);
            if !still_open {
                return;
            }
            let r = match name {
                Ok(name) => {
                    let (account, tokens) = accounts::new_token(&host_name, kind, &name, &token);
                    cx.background_executor().spawn(async move { accounts::add(account, &tokens) }).await
                }
                Err(e) => Err(e),
            };
            this.update(cx, |this, cx| {
                match r {
                    Ok(()) => this.token_sheet = None,
                    Err(e) => {
                        if let Some(t) = this.token_sheet.as_mut() {
                            t.working = false;
                            t.error = Some(e);
                        }
                    }
                }
                cx.refresh_windows();
                cx.notify();
            })
            .ok();
        });
        if let Some(t) = self.token_sheet.as_mut() {
            t.working = true;
            t.error = None;
            t._task = Some(task);
        }
        cx.notify();
    }

    fn open_key_sheet(&mut self, account: HostAccount, window: &mut Window, cx: &mut Context<Self>) {
        let home = git_cowork_core::dirs::home().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
        let path = crate::ssh_keys::planned_path(&account)
            .unwrap_or_else(|| format!("{}/.ssh/git-cowork_{}", home, git_cowork_core::host::ssh_key::ssh_host(&account.host)));
        let shown_path = match path.strip_prefix(&home) {
            Some(rest) if !home.is_empty() && rest.starts_with('/') => format!("~{rest}"),
            _ => path,
        };
        let task = cx.spawn(async move |this, cx| {
            let keys = cx.background_executor().spawn(async { crate::ssh_keys::existing() }).await;
            this.update(cx, |this, cx| {
                if let Some(k) = this.key_sheet.as_mut() {
                    k.existing = Some(keys);
                    cx.notify();
                }
            })
            .ok();
        });
        self.key_sheet = Some(KeySheet { account, shown_path, error: None, existing: None, _task: task });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Uses one of the keys there already for the sheet's account; None: ssh
    /// decides again. No key file is changed or deleted.
    fn pick_key(&mut self, key: Option<crate::ssh_keys::ExistingKey>, cx: &mut Context<Self>) {
        let Some(k) = self.key_sheet.as_mut() else { return };
        let r = match &key {
            Some(key) => crate::ssh_keys::assign(&k.account, key),
            None => accounts::set_ssh_key(&k.account, None),
        };
        match r {
            Ok(()) => self.key_sheet = None,
            Err(message) => k.error = Some(crate::ssh_keys::KeyError { message, needs_sign_in: false }),
        }
        super::auto_fetch::resume_hosts();
        cx.refresh_windows();
        cx.notify();
    }

    fn creating_key(&self, account: &HostAccount) -> bool {
        self.key_creating.as_ref().is_some_and(|(id, _)| *id == account.id())
    }

    /// CreateSSHKeySheet.create. The key is made and uploaded in the
    /// background; once the host has it, the account keeps it even if the
    /// sheet was closed meanwhile (the host can't be asked to forget it).
    fn create_key(&mut self, cx: &mut Context<Self>) {
        if self.key_creating.is_some() {
            return;
        }
        let Some(k) = self.key_sheet.as_mut() else { return };
        let account = k.account.clone();
        let id = account.id();
        k.error = None;
        let task = cx.spawn(async move |this, cx| {
            let a = account.clone();
            let r = cx
                .background_executor()
                .spawn(async move {
                    let path = crate::ssh_keys::create(&a)?;
                    accounts::set_ssh_key(&a, Some(&path)).map_err(|e| crate::ssh_keys::KeyError { message: e, needs_sign_in: false })
                })
                .await;
            this.update(cx, |this, cx| {
                this.key_creating = None;
                let same = this.key_sheet.as_ref().is_some_and(|k| k.account.id() == account.id());
                match r {
                    Ok(()) if same => this.key_sheet = None,
                    Ok(()) => {}
                    Err(e) if same => {
                        if let Some(k) = this.key_sheet.as_mut() {
                            k.error = Some(e);
                        }
                    }
                    // Closed meanwhile: the error goes under the accounts.
                    Err(e) => this.account_error = Some(e.message),
                }
                cx.refresh_windows();
                cx.notify();
            })
            .ok();
        });
        self.key_creating = Some((id, task));
        cx.notify();
    }

    fn open_gh_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { accounts::gh::logins() }).await;
            this.update(cx, |this, cx| {
                if let Some(g) = this.gh_sheet.as_mut() {
                    match r {
                        Ok(l) => g.logins = Some(l),
                        Err(e) => {
                            g.logins = Some(Vec::new());
                            g.error = Some(e);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        });
        self.gh_sheet = Some(GhSheet { logins: None, adding: None, error: None, _task: Some(task) });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Adds one of gh's accounts once the host confirms its token; kept only
    /// if the sheet is still open (Cancel drops the task).
    fn add_gh(&mut self, login: host::gh_cli::GhLogin, cx: &mut Context<Self>) {
        let Some(g) = self.gh_sheet.as_mut() else { return };
        if g.adding.is_some() {
            return;
        }
        g.adding = Some((login.host.clone(), login.login.clone()));
        g.error = None;
        g._task = Some(cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { accounts::gh::add(&login) }).await;
            this.update(cx, |this, cx| {
                if let Some(g) = this.gh_sheet.as_mut() {
                    g.adding = None;
                    g.error = r.err();
                }
                cx.refresh_windows();
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn sign_out(&mut self, account: HostAccount, cx: &mut Context<Self>) {
        self.account_error = accounts::sign_out(&account).err();
        cx.refresh_windows();
        cx.notify();
    }

    /// Settings › Accounts: the connections, and New Connection above them.
    fn connections(&self, f: &Form, p: &Palette, cx: &mut Context<Self>) -> Div {
        let accounts = accounts::all();
        let button = super::changes::primary_button("new-connection", tr("New Connection"), Some("plus"), p.accent, p).on_click(cx.listener(|this, _, window, cx| {
            this.connect_menu = true;
            // Esc closes it.
            window.focus(&this.focus, cx);
            cx.notify();
        }));
        let head = div()
            .flex()
            .items_center()
            .px(px(10.))
            .child(text(tr("Connections"), 13., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(div().flex_1())
            .child(div().relative().child(button).when(self.connect_menu, |d| {
                // Just under the button, drawn over what follows.
                let menu = self.connect_menu_card(&accounts, p, cx);
                d.child(deferred(div().absolute().top(px(28.)).right_0().child(menu)).with_priority(2))
            }));
        let mut c = card(f);
        if accounts.is_empty() {
            c = c.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .px(px(20.))
                    .py(px(24.))
                    .child(text(tr("No connections yet"), 13., p.text))
                    .child(
                        div()
                            .max_w(px(360.))
                            .text_center()
                            .child(text(tr("With your account, git-cowork pushes and pulls over HTTPS without asking for a password, and lists your repositories when you clone."), 11., p.secondary).line_height(px(14.))),
                    ),
            );
        }
        for (i, a) in accounts.iter().enumerate() {
            if i > 0 {
                c = c.child(separator(f));
            }
            c = c.child(self.connection_row(i, a.clone(), p, cx));
        }
        let several = accounts.iter().enumerate().any(|(i, a)| accounts[..i].iter().any(|b| b.host == a.host));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(head)
            .child(c)
            .children(self.account_error.clone().map(|e| div().px(px(10.)).child(text(e, 11., p.deleted).line_height(px(14.)))))
            .when(!accounts.is_empty(), |d| {
                d.child(note(
                    if cfg!(windows) {
                        tr("Used for HTTPS remotes on these servers, and for SSH remotes once you create an SSH key, only by git-cowork. Git in the terminal and other servers keep your own setup. Tokens and key passphrases are kept in the Windows Credential Manager.")
                    } else if cfg!(target_os = "macos") {
                        // The Mac app's own words (AccountsSettings.swift): tokens are in the login Keychain there too.
                        tr("Used for HTTPS remotes on these servers, and for SSH remotes once you create an SSH key, only by git-cowork. Git in the terminal and other servers keep your own setup. Tokens and key passphrases are kept in the Keychain.")
                    } else {
                        tr("Used for HTTPS remotes on these servers, and for SSH remotes once you create an SSH key, only by git-cowork. Git in the terminal and other servers keep your own setup. Tokens and key passphrases are kept in your desktop keyring (Secret Service).")
                    },
                    p,
                ).py(px(0.)))
            })
            .when(several, |d| {
                d.child(note(
                    tr("With several accounts on one server, a repository uses the account you pick in its status bar, else the one named in its URL, else the one added first."),
                    p,
                ).py(px(0.)))
            })
    }

    /// One signed-in account: where, who and how, then Create SSH Key and Sign Out.
    fn connection_row(&self, i: usize, a: HostAccount, p: &Palette, cx: &mut Context<Self>) -> Div {
        // A long name or server is cut short, the buttons stay whole.
        let label = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(text(a.username.clone(), 13., p.text).truncate())
            .child(text(
                format!("{} · {}{}{}", accounts::kind_title(a.kind), a.host, if a.method == host::AuthMethod::GhCli { tr(" · from gh") } else { "" }, if a.ssh_key.is_some() { tr(" · SSH key") } else { "" }),
                11.,
                p.secondary,
            ).truncate());
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .min_h(px(48.))
            .px(px(10.))
            .child(kind_icon(a.kind, 18., p))
            .child(label)
            .child({
                let busy = self.creating_key(&a);
                let a = a.clone();
                div().flex().flex_none().items_center().gap(px(6.)).when(busy, |d| d.child(super::icon("loader-circle", 12., p.secondary)).child(text(tr("Creating key…"), 11., p.secondary)))
                    .child(super::sheets::push_button("create-key", tr("SSH Key…"), false, !busy, p).id(("create-key", i)).flex_none().when(!busy, |b| b.on_click(cx.listener(move |this, _, window, cx| this.open_key_sheet(a.clone(), window, cx)))))
            })
            .child(super::sheets::push_button("sign-out", tr("Sign Out"), false, true, p).id(("sign-out", i)).flex_none().on_click(cx.listener(move |this, _, _, cx| this.sign_out(a.clone(), cx))))
    }

    /// New Connection's menu: with what to connect. Each one opens its sheet.
    fn connect_menu_card(&self, accounts: &[HostAccount], p: &Palette, cx: &mut Context<Self>) -> Div {
        let item = |way: ConnectWay, ic: Svg, label: &'static str, detail: Option<(String, bool)>, cx: &mut Context<Self>| {
            let on = white(1., 1.);
            div()
                .id(label)
                .group("connect")
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(5.))
                .cursor_pointer()
                .text_size(px(13.))
                .text_color(p.text)
                .hover(|s| s.bg(p.accent).text_color(on))
                .child(ic.group_hover("connect", move |s| s.text_color(on)))
                .child(div().flex_1().min_w_0().flex().flex_col().child(label).children(detail.map(|(line, linked)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(11.))
                        .text_color(p.secondary)
                        .group_hover("connect", move |s| s.text_color(on))
                        .when(linked, |d| d.child(super::icon("check", 11., p.added).group_hover("connect", move |s| s.text_color(on))))
                        .child(div().flex_1().min_w_0().truncate().child(line))
                })))
                .on_click(cx.listener(move |this, _, window, cx| this.connect(way, window, cx)))
        };
        let line = || div().mx(px(8.)).my(px(4.)).h(px(1.)).bg(p.separator);
        // Asked of the account list, not of gh: gh asks each of its hosts.
        let from_gh: Vec<&str> = accounts.iter().filter(|a| a.method == host::AuthMethod::GhCli).map(|a| a.username.as_str()).collect();
        let mut menu = div()
            .flex()
            .flex_col()
            .w(px(280.))
            .p(px(5.))
            .rounded(px(8.))
            .bg(p.menu)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .font_family(theme::FONT)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().px(px(8.)).pt(px(3.)).pb(px(2.)).child(text(tr("Sign in with the browser"), 11., p.secondary)));
        for kind in KINDS {
            menu = menu.child(item(ConnectWay::Browser(kind), kind_icon(kind, 14., p), accounts::kind_title(kind), None, cx));
        }
        // "Add Token…" as the browser sheets name it ("use Add Token instead").
        menu = menu.child(line()).child(item(ConnectWay::Token, super::icon("key-round", 14., p.secondary), tr("Add Token…"), None, cx));
        if self.gh_installed {
            let detail = if from_gh.is_empty() { (tr("Takes over the GitHub CLI's sign-in").to_string(), false) } else { (trf("Connected: %@", &[&from_gh.join(", ")]), true) };
            menu = menu.child(item(ConnectWay::Gh, super::icon("terminal", 14., p.secondary), tr("Use gh Login…"), Some(detail), cx));
        }
        menu
    }

    fn connect(&mut self, way: ConnectWay, window: &mut Window, cx: &mut Context<Self>) {
        self.connect_menu = false;
        match way {
            ConnectWay::Browser(kind) => self.open_browser_sheet(kind, None, window, cx),
            ConnectWay::Token => self.open_token_sheet(HostKind::Github, None, window, cx),
            ConnectWay::Gh => self.open_gh_sheet(window, cx),
        }
    }

    /// gh's sign-ins, each with Add: in Use gh Login and in the setup's GitHub step.
    fn gh_list(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let g = self.gh_sheet.as_ref()?;
        let small = |t: String, c| text(t, 11., c).line_height(px(14.));
        let mut list = div().flex().flex_col().gap(px(2.));
        match &g.logins {
            None => list = list.child(div().flex().items_center().gap(px(6.)).child(super::icon("loader-circle", 12., p.secondary)).child(small(tr("Asking gh for its sign-ins…").into(), p.secondary))),
            Some(l) if l.is_empty() && g.error.is_none() => list = list.child(small(tr("gh isn't signed in anywhere. Run gh auth login in a terminal first.").into(), p.secondary)),
            Some(l) => {
                let have = accounts::all();
                for (i, login) in l.iter().enumerate() {
                    let id = HostAccount::new(&login.host, HostKind::Github, &login.login, host::AuthMethod::GhCli, None).id();
                    let added = have.iter().any(|a| a.id().eq_ignore_ascii_case(&id) && a.method == host::AuthMethod::GhCli);
                    let busy = g.adding.as_ref().is_some_and(|(h, n)| *h == login.host && *n == login.login);
                    let ok = login.problem.is_none() && !added && g.adding.is_none();
                    let label = if added { tr("Added") } else if busy { tr("Adding…") } else { tr("Add") };
                    let l2 = login.clone();
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .min_h(px(38.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(text(login.login.clone(), 13., p.text))
                                    .child(match &login.problem {
                                        Some(e) => small(e.clone(), p.deleted),
                                        None => small(format!("GitHub · {}{}", login.host, if login.active { tr(" · active in gh") } else { "" }), p.secondary),
                                    }),
                            )
                            .child(div().flex_1())
                            .child(super::sheets::push_button("gh-add", label, false, ok, p).id(("gh-add", i)).when(ok, |b| b.on_click(cx.listener(move |this, _, _, cx| this.add_gh(l2.clone(), cx))))),
                    );
                }
            }
        }
        Some(list)
    }

    /// Use gh Login over the Settings window.
    fn gh_sheet_view(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.gh_list(p, cx)?;
        let g = self.gh_sheet.as_ref()?;
        let small = |t: String, c| text(t, 11., c).line_height(px(14.));
        let card = div()
            .id("gh-card")
            .w(px(420.))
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
            .child(text(tr("Use gh Login"), 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(list)
            .child(small(tr("git-cowork keeps no copy of the token: it asks gh for the current one each time. If you sign out of gh, sign out here too.").into(), p.secondary))
            .children(g.error.clone().map(|e| small(e, p.deleted)))
            .child(
                div().flex().child(div().flex_1()).child(super::sheets::push_button("gh-done", tr("Done"), true, true, p).on_click(cx.listener(|this, _, _, cx| {
                    this.gh_sheet = None;
                    cx.notify();
                }))),
            );
        Some(
            div()
                .id("gh-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .items_center()
                .bg(theme::alpha(theme::rgb(0., 0., 0.), 0.15))
                .child(card)
                .into_any_element(),
        )
    }

    /// CreateSSHKeySheet over the Settings window.
    fn key_sheet_view(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let k = self.key_sheet.as_ref()?;
        let a = &k.account;
        let working = self.creating_key(a);
        let can_create = a.ssh_key.is_none() && a.can_add_ssh_key();
        let mut keys = div().id("existing-keys").flex().flex_col().gap(px(1.)).max_h(px(190.)).overflow_y_scroll().p(px(4.)).rounded(px(8.)).bg(p.card_fill);
        match &k.existing {
            None => keys = keys.child(div().p(px(6.)).child(text(tr("Looking for keys…"), 11., p.secondary))),
            Some(l) if l.is_empty() => keys = keys.child(div().p(px(6.)).child(text(tr("No keys in the SSH agent or in ~/.ssh."), 11., p.secondary))),
            Some(l) => {
                for (i, key) in l.iter().enumerate() {
                    let from = key.file.as_deref().map(git_cowork_core::dirs::tilde).unwrap_or_else(|| tr("In the SSH agent").to_string());
                    let kind = key.public.key.split(' ').next().unwrap_or("").to_string();
                    let name = if key.public.name.is_empty() { kind.clone() } else { key.public.name.clone() };
                    let key = key.clone();
                    keys = keys.child(
                        div()
                            .id(("existing-key", i))
                            .flex()
                            .flex_none()
                            .flex_col()
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.hover))
                            .child(text(name, 13., p.text).truncate())
                            .child(text(format!("{kind} · {from}"), 11., p.secondary).truncate())
                            .on_click(cx.listener(move |this, _, _, cx| this.pick_key(Some(key.clone()), cx))),
                    );
                }
            }
        }
        let small = |t: String| text(t, 11., p.secondary).line_height(px(14.));
        let ssh_host = git_cowork_core::host::ssh_key::ssh_host(&a.host).to_string();
        let needs = k.error.as_ref().is_some_and(|e| e.needs_sign_in);
        let page = (needs && a.method == git_cowork_core::host::AuthMethod::Token).then(|| host::new_token_page(a.kind, &a.host)).flatten();
        let (kind, h) = (a.kind, a.host.clone());
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(working, |d| d.child(super::icon("loader-circle", 12., p.secondary)).child(text(tr("Creating key…"), 11., p.secondary)))
            .when(needs && a.method == git_cowork_core::host::AuthMethod::Oauth, |d| {
                d.child(super::sheets::push_button("key-sign-in", tr("Sign In Again…"), false, true, p).on_click(cx.listener(move |this, _, window, cx| {
                    this.key_sheet = None;
                    this.open_browser_sheet(kind, Some(h.clone()), window, cx);
                })))
            })
            .when_some(page, |d, url| {
                d.child(super::sheets::push_button("key-token-page", tr("Create a Token…"), false, true, p).on_click(move |_, _, _| {
                    let _ = crate::external::open(&url);
                }))
            })
            .child(div().flex_1())
            .child(super::sheets::push_button("key-cancel", tr("Cancel"), false, true, p).on_click(cx.listener(|this, _, _, cx| {
                this.key_sheet = None;
                cx.notify();
            })))
            .when(can_create, |d| d.child(super::sheets::push_button("key-create", tr("Create Key"), true, !working, p).when(!working, |d| d.on_click(cx.listener(|this, _, _, cx| this.create_key(cx))))));
        let card = div()
            .id("key-card")
            .w(px(420.))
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
            .child(text(trf("SSH Key for %@", &[&a.username]), 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .children(a.ssh_key.as_deref().map(|path| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(super::icon("check", 13., p.added))
                    .child(text(git_cowork_core::dirs::tilde(path), 13., p.text).flex_1().min_w_0().truncate())
                    .child(super::sheets::push_button("key-unset", tr("Don't Use"), false, true, p).flex_none().on_click(cx.listener(|this, _, _, cx| this.pick_key(None, cx))))
            }))
            .child(text(trf("Pick a key you have. It must be on your account on %@ already.", &[&ssh_host]), 13., p.text).line_height(px(17.)))
            .child(keys)
            .when(can_create, |d| {
                d.child(text(trf("Or git-cowork makes a new key, adds it to %@ on %@, and uses it for SSH remotes on %@.", &[&a.username, &a.host, &ssh_host]), 13., p.text).line_height(px(17.)))
                    .child(small(trf("Saved as %@, with its passphrase in your desktop keyring. Your ~/.ssh/config isn't changed.", &[&k.shown_path])))
            })
            .children(k.error.as_ref().map(|e| text(e.message.clone(), 11., p.deleted).line_height(px(14.))))
            .child(buttons);
        Some(
            div()
                .id("key-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .items_center()
                .bg(theme::alpha(theme::rgb(0., 0., 0.), 0.15))
                .child(card)
                .into_any_element(),
        )
    }

    /// BrowserSignInSheet over the Settings window.
    fn browser_sheet_view(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.browser_sheet.as_ref()?;
        let small = |t: String| text(t, 11., p.secondary).line_height(px(14.));
        let waiting = || div().flex().items_center().gap(px(6.)).child(super::icon("loader-circle", 12., p.secondary)).child(small(tr("Waiting for approval…").into()));
        let mut body = div().flex().flex_col().gap(px(10.));
        if let Some(code) = &b.code {
            let shown_host = code.verification_url.trim_start_matches("https://").split(['/', ':', '?']).next().unwrap_or("").to_string();
            let c2 = code.clone();
            body = body
                .child(text(trf("Enter this code on %@ and approve git-cowork:", &[&shown_host]), 13., p.text))
                .child(text(code.user_code.clone(), 26., p.text).font_family(theme::MONO).font_weight(FontWeight::SEMIBOLD))
                .child(div().flex().child(super::sheets::push_button("open-browser", tr("Copy Code and Open Browser"), false, true, p).on_click(cx.listener(move |_, _, _, cx| open_verification(&c2, cx)))))
                .child(waiting());
        } else if let Some(page) = b.page.clone() {
            let shown_host = HostAccount::normalize_host(&b.host.read(cx).value()).unwrap_or_default();
            body = body
                .child(text(trf("Approve the sign-in on %@ in your browser.", &[&shown_host]), 13., p.text).line_height(px(17.)))
                .child(small(tr("The page may call git-cowork \"git-credential-oauth\": servers know git programs by that name. If it shows an error, this sign-in is switched off there; use Add Token instead.").into()))
                .child(div().flex().child(super::sheets::push_button("open-browser", tr("Open Browser Again"), false, true, p).on_click(move |_, _, _| {
                    let _ = crate::external::open(&page);
                })))
                .child(waiting());
        } else {
            let host_name = HostAccount::normalize_host(&b.host.read(cx).value());
            let known = host_name.as_deref().and_then(|h| accounts::client_id(b.kind, h)).is_some() || b.kind == HostKind::Gitea;
            let help = match b.kind {
                HostKind::Github => tr("Register an OAuth app under Settings > Developer settings > OAuth Apps on that server, tick \"Enable Device Flow\", and paste its client ID. Or use Add Token instead."),
                _ => tr("Add an application under User settings > Applications on that server (GitLab 17.3 or later): untick \"Confidential\", allow the device code grant, scopes read_user, api and write_repository. Paste its application ID. Or use Add Token instead."),
            };
            let other = host_name.as_ref().is_some_and(|h| accounts::all().iter().any(|a| a.host == *h));
            body = body
                .child(super::sheets::field(&b.host, p))
                .when(!known, |d| d.child(super::sheets::field(&b.client, p)).child(small(help.into())))
                .child(small(tr("You approve git-cowork in your browser. No password is typed here.").into()))
                .when(other, |d| d.child(small(tr("To add another account on this server, switch to it in your browser first.").into())));
        }
        let ok = self.browser_input(cx).is_some();
        let in_browser = b.code.is_some() || b.page.is_some();
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(b.working && !in_browser, |d| d.child(super::icon("loader-circle", 12., p.secondary)).child(text(tr("Asking the server…"), 11., p.secondary)))
            .child(div().flex_1())
            .child(super::sheets::push_button("browser-cancel", tr("Cancel"), false, true, p).on_click(cx.listener(|this, _, _, cx| {
                this.browser_sheet = None;
                cx.notify();
            })))
            .when(!in_browser, |d| d.child(super::sheets::push_button("browser-continue", tr("Continue"), true, ok, p).when(ok, |d| d.on_click(cx.listener(|this, _, window, cx| this.start_sign_in(window, cx))))));
        let card = div()
            .id("browser-card")
            .w(px(420.))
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
            .child(text(trf("Sign In to %@", &[&accounts::kind_title(b.kind)]), 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(body)
            .children(b.error.clone().map(|e| text(e, 11., p.deleted).line_height(px(14.))))
            .child(buttons);
        Some(
            div()
                .id("browser-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .items_center()
                .bg(theme::alpha(theme::rgb(0., 0., 0.), 0.15))
                .child(card)
                .into_any_element(),
        )
    }

    /// TokenSheet over the Settings window.
    fn token_sheet_view(&self, f: &Form, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.token_sheet.as_ref()?;
        let mut seg = div().flex().items_center().p(px(2.)).rounded(px(6.)).bg(f.segment);
        for (i, kind) in KINDS.into_iter().enumerate() {
            let on = t.kind == kind;
            if i > 0 && !on && KINDS[i - 1] != t.kind {
                seg = seg.child(div().w(px(1.)).h(px(12.)).bg(f.segment_divider));
            }
            seg = seg.child(
                div()
                    .id(("token-kind", i))
                    .flex_1()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(f.segment_on).shadow_sm())
                    .child(text(accounts::kind_title(kind), 13., p.text))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let Some(t) = this.token_sheet.as_mut() else { return };
                        // A server still at the old kind's default follows the kind.
                        let old = t.kind.default_host();
                        t.kind = kind;
                        if t.host.read(cx).value() == old {
                            t.host.update(cx, |s, cx| s.set_value(kind.default_host(), window, cx));
                        }
                        cx.notify();
                    })),
            );
        }
        let host_name = HostAccount::normalize_host(&t.host.read(cx).value());
        let page = host_name.as_deref().and_then(|h| host::new_token_page(t.kind, h));
        let hint = div()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .child(text(trf("Needs the scopes %@.", &[&accounts::scopes_hint(t.kind)]), 11., p.secondary))
            .when_some(page, |d, url| {
                d.child(
                    div()
                        .id("token-page")
                        .cursor_pointer()
                        .child(text(tr("Create one…"), 11., p.accent))
                        .on_click(move |_, _, _| {
                            let _ = crate::external::open(&url);
                        }),
                )
            });
        let ok = self.token_input(cx).is_some();
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(t.working, |d| d.child(super::icon("loader-circle", 12., p.secondary)).child(text(tr("Checking the token…"), 11., p.secondary)))
            .child(div().flex_1())
            .child(super::sheets::push_button("token-cancel", tr("Cancel"), false, true, p).on_click(cx.listener(|this, _, _, cx| {
                this.token_sheet = None;
                cx.notify();
            })))
            .child(super::sheets::push_button("token-add", tr("Add"), true, ok, p).when(ok, |d| d.on_click(cx.listener(|this, _, window, cx| this.add_token(window, cx)))));
        let card = div()
            .id("token-card")
            .w(px(420.))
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
            .child(text(tr("Add Access Token"), 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(seg)
            .child(super::sheets::field(&t.host, p))
            .child(super::sheets::field(&t.token, p))
            .child(hint)
            .when(t.kind != HostKind::Gitea, |d| d.child(text(tr("That page opens with them ticked. Choose an expiry date, create the token, copy it and paste it above."), 11., p.secondary).line_height(px(14.))))
            .children(t.error.clone().map(|e| text(e, 11., p.deleted).line_height(px(14.))))
            .child(buttons);
        Some(
            div()
                .id("token-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .items_center()
                .bg(theme::alpha(theme::rgb(0., 0., 0.), 0.15))
                .child(card)
                .into_any_element(),
        )
    }
}

/// BrowserSignInSheet.openBrowser: the code to the clipboard, the page in
/// the browser (the core only lets https:// URLs through).
fn open_verification(code: &host::DeviceCode, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(code.user_code.clone()));
    let _ = crate::external::open(code.verification_url_complete.as_deref().unwrap_or(&code.verification_url));
}

fn which(name: &str) -> Option<String> {
    std::env::var_os("PATH")
        .and_then(|paths| std::env::split_paths(&paths).map(|d| d.join(name)).find(|p| p.is_file()))
        .map(|p| p.to_string_lossy().into_owned())
}

/// A path with the home folder as ~.
fn shown_path(path: &std::path::Path) -> String {
    match git_cowork_core::dirs::home().and_then(|h| path.strip_prefix(h).ok().map(std::path::Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

fn card(f: &Form) -> Div {
    div().flex().flex_col().rounded(px(6.)).bg(f.card).border_1().border_color(f.border)
}

/// A row of a card: label left, control right (Form's LabeledContent).
fn row(label: &'static str, control: impl IntoElement, p: &Palette) -> Div {
    div().flex().items_center().gap(px(12.)).min_h(px(40.)).px(px(10.)).child(text(label, 13., p.text).flex_none()).child(div().flex_1()).child(control)
}

/// Explanations under a setting, inside its card.
fn note(s: &'static str, p: &Palette) -> Div {
    div().px(px(10.)).py(px(8.)).child(text(s, 11., p.secondary).line_height(px(14.)))
}

fn separator(f: &Form) -> Div {
    div().mx(px(10.)).h(px(1.)).bg(f.separator)
}

fn section(title: &'static str, body: Div, p: &Palette) -> Div {
    // Measured on 09-settings: 34 pt from a card to the next title, 8 to its card.
    div().flex().flex_col().gap(px(8.)).pt(px(30.)).child(div().px(px(10.)).child(text(title, 13., p.text).font_weight(FontWeight::SEMIBOLD))).child(body)
}

/// Toggle(...).toggleStyle(.switch): 26 x 15, the knob right when on.
/// A segmented picker of equal segments, the one picked raised.
fn segmented<T: Copy + PartialEq + 'static>(id: &'static str, options: &[(&'static str, T)], current: T, f: &Form, p: &Palette, set: fn(&mut Settings, T)) -> Div {
    let mut seg = div().flex().items_center().w(px(250.)).p(px(2.)).rounded(px(6.)).bg(f.segment);
    for (i, (label, value)) in options.iter().copied().enumerate() {
        let on = current == value;
        // A hairline between two segments that aren't picked.
        if i > 0 && !on && options[i - 1].1 != current {
            seg = seg.child(div().w(px(1.)).h(px(12.)).bg(f.segment_divider));
        }
        seg = seg.child(
            div()
                .id((id, i))
                .flex_1()
                .h(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .when(on, |d| d.bg(f.segment_on).shadow_sm())
                .child(text(label, 13., p.text))
                .on_click(move |_, _, cx| change(|s| set(s, value), cx)),
        );
    }
    seg
}

/// Appearance: System | Light | Dark, three equal segments.
fn appearance_picker(s: &Settings, f: &Form, p: &Palette) -> Div {
    segmented("appearance", &[(tr("System"), Appearance::System), (tr("Light"), Appearance::Light), (tr("Dark"), Appearance::Dark)], s.appearance, f, p, |s, v| s.appearance = v)
}

/// Language: each language's name in that language (AppLanguage.title).
fn language_picker(s: &Settings, f: &Form, p: &Palette) -> Div {
    segmented("language", &[(tr("System"), Language::System), ("English", Language::En), ("Deutsch", Language::De)], s.language, f, p, |s, v| s.language = v)
}

/// The language picked isn't the one this run started with.
fn restart_for_language(s: &Settings) -> bool {
    s.language != git_cowork_core::i18n::at_launch()
}

fn switch(id: &'static str, on: bool, f: &Form, p: &Palette, toggle: impl Fn(&mut Settings, bool) + 'static) -> Stateful<Div> {
    switch_look(id, on, f, p).on_click(move |_, _, cx| change(|s| toggle(s, !on), cx))
}

/// The switch itself; the caller says what a click does.
fn switch_look(id: &'static str, on: bool, f: &Form, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(26.))
        .h(px(15.))
        .p(px(1.))
        .rounded(px(8.))
        .flex()
        .when(on, |d| d.bg(p.accent).justify_end())
        .when(!on, |d| d.bg(f.switch_off))
        .cursor_pointer()
        .child(div().size(px(13.)).rounded(px(7.)).bg(white(1., 1.)).shadow_sm())
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = super::palette_for(self.force_dark, window);
        crate::theme::match_text_fields(&p, cx);
        let f = Form::new(&p);
        if self.onboarding.is_some() {
            let body = self.onboarding_body(&f, &p, window, cx);
            return self.window_root(tr("Welcome to git-cowork"), body, &f, &p, window, cx);
        }
        let s = settings::current();
        let force_dark = self.force_dark;

        let general = card(&f)
            .child(row(tr("Appearance"), appearance_picker(&s, &f, &p), &p))
            .child(separator(&f))
            .child(row(tr("Language"), language_picker(&s, &f, &p), &p))
            .when(restart_for_language(&s), |d| d.child(note(tr("Restart git-cowork to use it."), &p)))
            .child(separator(&f))
            .child(row(tr("Reopen repositories at launch"), switch("reopen", s.reopen_repos, &f, &p, |s, v| s.reopen_repos = v), &p))
            .when(cfg!(target_os = "macos"), |d| d.child(separator(&f)).child(row(tr("Show in the menu bar"), switch("menu-bar", s.menu_bar, &f, &p, |s, v| s.menu_bar = v), &p)))
            .child(separator(&f))
            .child(row(
                tr("First-launch setup"),
                super::sheets::push_button("show-setup", tr("Show Again…"), false, true, &p).on_click(move |_, _, cx| open_onboarding(force_dark, 0, cx)),
                &p,
            ));
        let connections = self.connections(&f, &p, cx);
        let apps = card(&f)
            .child(row(tr("Editor"), self.app_field(AppField::Editor, &p, cx), &p))
            .child(separator(&f))
            .child(row(tr("Terminal"), self.app_field(AppField::Terminal, &p, cx), &p))
            .child(separator(&f))
            .child(note(
                if cfg!(target_os = "macos") {
                    tr("Pick one installed here with the arrows, or type an app's name or a command. Empty: the first one installed.")
                } else {
                    tr("Pick one installed here with the arrows, or type a command name as you would in a terminal. Empty: the first one installed.")
                },
                &p,
            ));
        let hosts_focused = self.hosts.focus_handle(cx).is_focused(window);
        let servers = card(&f)
            .child(
                div().p(px(10.)).child(
                    super::task_panel::editor_box(hosts_focused, &p).h(px(80.)).px(px(7.)).py(px(4.)).text_size(px(12.)).font_family(theme::MONO).child(Textarea::new(&self.hosts)),
                ),
            )
            .child(separator(&f))
            .child(note(
                tr("One per line: host = github | gitlab | gitea | forgejo. Used for \"Open on…\" and \"Create Pull/Merge Request\" links. github.com, and hosts with gitlab, gitea or forgejo in their name, are detected automatically."),
                &p,
            ));
        // Workspaces: Scan depth (a stepper, RepoScan.depthRange 1…5) and the tree's branch badge.
        let depth = s.scan_depth;
        let step = |id: &'static str, ic: &'static str, enabled: bool, to: usize| {
            div()
                .id(id)
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .bg(f.segment)
                .when(enabled, |d| d.cursor_pointer().on_click(move |_, _, cx| change(|s| s.scan_depth = to, cx)))
                .child(super::icon(ic, 11., if enabled { p.text } else { p.tertiary }))
        };
        let stepper = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(text(if depth == 1 { tr("1 folder level").to_string() } else { trf("%lld folder levels", &[&depth]) }, 13., p.secondary))
            .child(step("depth-down", "minus", depth > 1, depth.saturating_sub(1).max(1)))
            .child(step("depth-up", "plus", depth < 5, (depth + 1).min(5)));
        let workspaces = card(&f)
            .child(row(tr("Scan depth"), stepper, &p))
            .child(separator(&f))
            .child(note(
                tr("How deep Scan Folder looks for repositories below the folder you pick. 1 finds the folder itself and its direct subfolders. Each scan can still choose its own depth."),
                &p,
            ))
            .child(separator(&f))
            .child(row(tr("Show the current branch"), switch("show-branch", s.workspace_show_branch, &f, &p, |s, v| s.workspace_show_branch = v), &p))
            .child(separator(&f))
            .child(note(tr("Each repository and worktree in the workspace tree shows the branch it has checked out as a badge."), &p));
        let cowork = card(&f)
            .child(row(tr("Sync tasks automatically"), switch("sync", s.cowork_auto_sync, &f, &p, |s, v| s.cowork_auto_sync = v), &p))
            .child(separator(&f))
            .child(note(
                tr("Tasks, reviews and comments live on the hidden ref refs/cowork/main and are fetched and pushed with plain git, about once a minute while git-cowork is in front. Turn this off to sync only from the status bar."),
                &p,
            ))
            .child(separator(&f))
            .child(note(
                tr("Each repository syncs with the remote in git config cowork.remote, the same one git cowork uses. Without it, git-cowork picks a remote that already has tasks, else origin, and saves the choice there. To change it: git config cowork.remote <name>"),
                &p,
            ));
        let git = card(&f)
            .child(row(tr("Fetch automatically"), switch("fetch", s.auto_fetch, &f, &p, |s, v| s.auto_fetch = v), &p))
            .child(separator(&f))
            .child(row(
                tr("Interval"),
                segmented("fetch-minutes", &git_cowork_core::auto_fetch::MINUTES.map(|m| (match m { 1 => tr("1 min"), 5 => tr("5 min"), 15 => tr("15 min"), _ => tr("30 min") }, m)), s.fetch_minutes, &f, &p, |s, v| s.fetch_minutes = v),
                &p,
            ))
            .child(separator(&f))
            .child(note(
                tr("Runs git fetch --all --prune for each open repository and those in your workspaces while git-cowork is in front, so remote branches and ahead/behind stay current. It never asks for a password: if signing in fails, it pauses until a fetch, pull or push of yours works."),
                &p,
            ))
            .child(separator(&f))
            .child(row(tr("Executable"), text(self.git_path.clone(), 13., p.secondary), &p));
        let updates = card(&f)
            .child(row(tr("Check for updates automatically"), switch("updates", s.check_updates, &f, &p, |s, v| s.check_updates = v), &p))
            .child(separator(&f))
            .child(note(
                tr("Once a day, git-cowork asks GitHub for the newest release. Nothing about you or your repositories is sent. When there's a new version, the status bar shows how to install it."),
                &p,
            ))
            .child(separator(&f))
            .child(row(tr("Version"), text(env!("CARGO_PKG_VERSION"), 13., p.secondary), &p));

        let tab = self.tab;
        let page: Vec<Div> = match tab {
            SettingsTab::General => vec![general, section(tr("Updates"), updates, &p)],
            SettingsTab::Accounts => vec![connections, section(tr("SSH agent"), self.agent_card(&s, &f, &p, window, cx), &p), section(tr("Self-hosted servers"), servers, &p)],
            SettingsTab::Apps => vec![apps],
            SettingsTab::Workspaces => vec![workspaces],
            SettingsTab::Cowork => vec![cowork],
            SettingsTab::Shortcuts => vec![self.shortcuts_card(&s, &f, &p, cx)],
            SettingsTab::Git => {
                let mut page = vec![section(tr("Global git config"), self.git_config_card(&f, &p, cx), &p).pt(px(0.))];
                if !self.git_config.entries.is_empty() {
                    page.push(section(tr("Everything in it"), self.git_config_list(&f, &p), &p));
                }
                page.push(section(tr("In git-cowork"), git, &p));
                page
            }
        };
        // Open suggestions and New Connection's menu close on a click anywhere else.
        let backdrop = (self.app_menu.is_some() || self.connect_menu).then(|| {
            div().id("app-menu-backdrop").occlude().absolute().top_0().left_0().size_full().on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.app_menu = None;
                    this.connect_menu = false;
                    cx.notify();
                }),
            )
        });
        let body = div()
            .w_full()
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .bg(f.window)
            .child(self.tab_bar(&f, &p, cx))
            .child(
                // Each page keeps its own scroll position.
                div()
                    .id(("settings", tab as usize))
                    .key_context("Settings")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(div().flex().flex_col().px(px(20.)).pt(px(20.)).pb(px(24.)).children(page)),
            )
            .children(backdrop);
        self.window_root(tr("git-cowork Settings"), body.into_any_element(), &f, &p, window, cx)
    }
}

impl SettingsView {
    /// Editor or Terminal: a text field, and when some are installed, ⌃⌄ at
    /// its end that lists them (an NSComboBox).
    fn app_field(&self, which: AppField, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (state, names) = match which {
            AppField::Editor => (&self.editor, &self.editors),
            AppField::Terminal => (&self.terminal, &self.terminals),
        };
        let open = self.app_menu == Some(which);
        let field = super::sheets::field_frame(p)
            .h(px(24.))
            .pl(px(7.))
            .pr(px(2.))
            .text_size(px(13.))
            .text_color(p.text)
            .child(div().flex_1().min_w_0().child(Input::new(state)))
            .when(!names.is_empty(), |d| {
                d.child(
                    div()
                        .id(("app-suggest", which as usize))
                        .flex_none()
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .when(open, |d| d.bg(p.hover))
                        .child(super::icon("chevrons-up-down", 12., p.secondary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.app_menu = if this.app_menu == Some(which) { None } else { Some(which) };
                            cx.notify();
                        })),
                )
            });
        let current = state.read(cx).value().trim().to_string();
        div().w(px(260.)).relative().child(field).when(open, |d| {
            // Just under the field, drawn over what follows.
            let card = self.app_menu_card(which, names, &current, p, cx);
            d.child(deferred(div().absolute().top(px(28.)).left_0().child(card)).with_priority(2))
        })
    }

    /// The installed ones under a field, "Automatic" (empty) first, the
    /// one set checked.
    fn app_menu_card(&self, which: AppField, names: &[String], current: &str, p: &Palette, cx: &mut Context<Self>) -> Div {
        let item = |ix: usize, label: String, value: String, checked: bool, cx: &mut Context<Self>| {
            div()
                .id(("app-pick", ix))
                .group("app-pick")
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(22.))
                .pl(px(4.))
                .pr(px(10.))
                .rounded(px(5.))
                .cursor_pointer()
                .text_size(px(13.))
                .text_color(p.text)
                .hover(|s| s.bg(p.accent).text_color(white(1., 1.)))
                .child(div().flex_none().w(px(14.)).flex().justify_center().when(checked, |d| d.child(super::icon("check", 11., p.text).group_hover("app-pick", |s| s.text_color(white(1., 1.))))))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| this.pick_app(which, value.clone(), window, cx)))
        };
        let mut card = div()
            .flex()
            .flex_col()
            .w(px(260.))
            .p(px(5.))
            .rounded(px(8.))
            .bg(p.menu)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .font_family(theme::FONT)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(item(0, self.auto_names[which as usize].clone(), String::new(), current.is_empty(), cx))
            .child(div().mx(px(6.)).my(px(4.)).h(px(1.)).bg(p.separator));
        for (i, name) in names.iter().enumerate() {
            card = card.child(item(i + 1, name.clone(), name.clone(), current == name, cx));
        }
        card
    }

    /// A suggestion was picked: it goes in the field and is saved
    /// (set_value sends no Change).
    fn pick_app(&mut self, which: AppField, value: String, window: &mut Window, cx: &mut Context<Self>) {
        self.app_menu = None;
        let state = match which {
            AppField::Editor => self.editor.clone(),
            AppField::Terminal => self.terminal.clone(),
        };
        state.update(cx, |s, cx| s.set_value(&value, window, cx));
        change(
            move |s| match which {
                AppField::Editor => s.editor = value,
                AppField::Terminal => s.terminal = value,
            },
            cx,
        );
        cx.notify();
    }

    /// The tabs over the pages: an icon over its name, the one shown tinted
    /// on a light fill, like a Mac Settings window's toolbar.
    fn tab_bar(&self, f: &Form, p: &Palette, cx: &mut Context<Self>) -> Div {
        div().flex_none().flex().justify_center().gap(px(2.)).px(px(10.)).py(px(6.)).border_b_1().border_color(p.separator).children(SettingsTab::ALL.into_iter().map(|tab| {
            let (ic, label) = tab.look();
            let on = self.tab == tab;
            let color = if on { p.accent } else { p.secondary };
            div()
                .id(("settings-tab", tab as usize))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(3.))
                .min_w(px(58.))
                .px(px(6.))
                .pt(px(5.))
                .pb(px(4.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(on, |d| d.bg(f.segment))
                .when(!on, |d| d.hover(|s| s.bg(p.hover)))
                .child(super::icon(ic, 18., color))
                .child(text(label, 11., color).whitespace_nowrap())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.save_git_fields(cx);
                    this.recording = None;
                    this.shortcut_error = None;
                    this.tab = tab;
                    cx.notify();
                }))
        }))
    }

    /// Settings › Accounts: which SSH agent git-cowork's git asks for keys.
    fn agent_card(&self, s: &Settings, f: &Form, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        use git_cowork_core::host::ssh_key;
        if cfg!(windows) {
            return card(f).child(note(tr("On Windows, git uses the agent of its own ssh."), p));
        }
        let which = match s.ssh_agent.as_str() {
            "" => 0,
            "1password" => 1,
            _ => 2,
        };
        // Back to Custom with something else typed before: the field follows.
        if which == 2 && self.agent.read(cx).value() != s.ssh_agent {
            let v = s.ssh_agent.clone();
            self.agent.update(cx, |i, cx| i.set_value(&v, window, cx));
        }
        let picker = segmented("ssh-agent", &[(tr("System"), 0), ("1Password", 1), (tr("Custom"), 2)], which, f, p, |s, v| {
            super::auto_fetch::resume_hosts();
            s.ssh_agent = match v {
                0 => String::new(),
                1 => "1password".into(),
                _ if !matches!(s.ssh_agent.as_str(), "" | "1password") => return,
                _ => CUSTOM_AGENT.into(),
            }
        });
        let socket = git_cowork_core::dirs::home().and_then(|h| ssh_key::agent_socket(&s.ssh_agent, &h));
        let gone = socket.is_some_and(|p| !std::path::Path::new(&p).exists());
        card(f)
            .child(row(tr("Agent"), picker, p))
            .when(which == 2, |d| d.child(separator(f)).child(row(tr("Socket"), super::sheets::field(&self.agent, p).w(px(250.)), p)))
            .child(separator(f))
            .when(gone, |d| {
                let t = if which == 1 { tr("1Password's agent isn't running. Turn it on in 1Password under Settings › Developer.") } else { tr("There is no agent at this path.") };
                d.child(div().px(px(10.)).pt(px(8.)).child(text(t, 11., p.deleted).line_height(px(14.))))
            })
            .child(note(tr("For SSH remotes, in git-cowork only. With several accounts on one server, give each its key above under SSH Key…, so the right one is offered. A repository with its own core.sshCommand keeps it."), p))
    }

    /// Settings › Shortcuts: each command with its key; a click on the key
    /// takes the next one pressed.
    fn shortcuts_card(&self, s: &Settings, f: &Form, p: &Palette, cx: &mut Context<Self>) -> Div {
        use git_cowork_core::shortcuts;
        let restart = s.shortcuts != *shortcuts::at_launch();
        let mut card = card(f).child(note(tr("Click a shortcut, then press the new keys. Esc cancels."), p));
        if restart {
            card = card.child(note(tr("Restart git-cowork to use it."), p));
        }
        card = card.children(self.shortcut_error.clone().map(|e| div().px(px(10.)).pb(px(8.)).child(text(e, 11., p.deleted).line_height(px(14.)))));
        card = card.child(div().px(px(10.)).pb(px(8.)).child(super::sheets::field(&self.shortcut_search, p)));
        let found = shortcuts::search(&self.shortcut_search.read(cx).value(), &s.shortcuts);
        if found.is_empty() {
            card = card.child(separator(f)).child(note(tr("No matches"), p));
        }
        for (group, list) in found {
            card = card.child(separator(f)).child(div().px(px(10.)).pt(px(14.)).pb(px(6.)).child(text(group, 11., p.secondary).font_weight(FontWeight::SEMIBOLD)));
            for (default, title) in list {
                let recording = self.recording.as_ref().is_some_and(|(d, _)| *d == default);
                let shown = if recording { tr("Press keys…").to_string() } else { shortcuts::display(&shortcuts::effective(default, &s.shortcuts)) };
                let key = div()
                    .id(SharedString::from(format!("shortcut-{default}")))
                    .min_w(px(90.))
                    .h(px(24.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if recording { p.accent } else { f.border })
                    .bg(f.segment)
                    .cursor_pointer()
                    .child(text(shown, 12., if recording { p.accent } else { p.text }))
                    .on_click(cx.listener(move |this, _, window, cx| this.record_shortcut(default, window, cx)));
                let reset = s.shortcuts.contains_key(default).then(|| {
                    div()
                        .id(SharedString::from(format!("shortcut-reset-{default}")))
                        .p(px(4.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .hover(|d| d.bg(p.hover))
                        .tooltip(super::help::help(trf("Back to %@", &[&shortcuts::display(&shortcuts::effective(default, &Default::default()))]), p.dark))
                        .child(super::icon("rotate-ccw", 12., p.secondary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let native = shortcuts::effective(default, &Default::default());
                            this.set_shortcut(default, native, cx);
                        }))
                });
                card = card.child(separator(f)).child(row(title, div().flex().items_center().gap(px(4.)).children(reset).child(key), p));
            }
        }
        card
    }

    /// The next key pressed in this window becomes the shortcut. It is caught
    /// before any command sees it, so ⌘W here doesn't close anything.
    fn record_shortcut(&mut self, default: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.shortcut_error = None;
        window.focus(&self.focus, cx);
        let (view, here) = (cx.entity().downgrade(), window.window_handle());
        let keys = cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != here {
                return;
            }
            cx.stop_propagation();
            let k = &ev.keystroke;
            let m = &k.modifiers;
            let mods = [(m.control, "ctrl-"), (m.alt, "alt-"), (m.shift, "shift-"), (m.platform, "cmd-")];
            let pressed = mods.iter().filter(|(on, _)| *on).map(|(_, n)| *n).collect::<String>() + &k.key;
            view.update(cx, |this, cx| {
                if pressed == "escape" {
                    this.recording = None;
                    cx.notify();
                } else {
                    this.set_shortcut(default, pressed, cx);
                }
            })
            .ok();
        });
        self.recording = Some((default, keys));
        cx.notify();
    }

    /// Saves `binding` for `default`, unless it can't be used.
    fn set_shortcut(&mut self, default: &'static str, binding: String, cx: &mut Context<Self>) {
        use git_cowork_core::shortcuts;
        let own = settings::current().shortcuts;
        let original = binding == shortcuts::effective(default, &Default::default());
        let shown = shortcuts::display(&binding);
        self.shortcut_error = match shortcuts::taken_by(&binding, default, &own) {
            // Ctrl+Tab and the like are fine as the default they are.
            Some("") if !original => Some(trf("%@ is reserved.", &[&shown])),
            Some(title) if !title.is_empty() => Some(trf("%@ is already used for “%@”.", &[&shown, &title.trim_end_matches('…').trim_end()])),
            _ if !original && !shortcuts::valid(&binding) => Some(trf("%@ needs a modifier like Ctrl or ⌘, or a function key.", &[&shown])),
            _ => None,
        };
        if self.shortcut_error.is_none() {
            self.recording = None;
            change(
                |s| {
                    if original {
                        s.shortcuts.remove(default);
                    } else {
                        s.shortcuts.insert(default.to_string(), binding);
                    }
                },
                cx,
            );
        }
        cx.notify();
    }

    /// Settings › Git's global git config: name, email and default branch
    /// as fields, four switches, and where the file is.
    fn git_config_card(&self, f: &Form, p: &Palette, cx: &mut Context<Self>) -> Div {
        let labels = [tr("Name"), tr("Email"), tr("Default branch")];
        let mut card = card(f).children(self.git_error.clone().map(|e| div().px(px(10.)).pt(px(8.)).child(text(e, 11., p.deleted).line_height(px(14.)))));
        for (i, ((_, st), label)) in self.git_fields.iter().zip(labels).enumerate() {
            if i > 0 {
                card = card.child(separator(f));
            }
            card = card.child(row(label, div().w(px(260.)).child(super::sheets::field(st, p)), p));
        }
        let switches = [
            (git_config::PULL_REBASE, tr("Rebase when pulling")),
            (git_config::PUSH_AUTO_SETUP_REMOTE, tr("Set the upstream on the first push")),
            (git_config::FETCH_PRUNE, tr("Remove deleted remote branches on fetch")),
            (git_config::COMMIT_SIGN, tr("Sign commits")),
        ];
        for (key, label) in switches {
            let on = self.git_config.on(key);
            card = card.child(separator(f)).child(row(
                label,
                switch_look(key, on, f, p).on_click(cx.listener(move |this, _, _, cx| {
                    let r = git_config::write_on(Scope::Global, key, !on);
                    this.after_git_write(r, cx);
                })),
                p,
            ));
        }
        let path = git_config::global_path();
        let shown = path.as_ref().map(|p| shown_path(p)).unwrap_or_default();
        let open = path.filter(|p| p.exists()).map(|path| {
            super::sheets::push_button("git-config-open", tr("Open in Editor"), false, true, p).on_click(cx.listener(move |this, _, _, cx| {
                this.git_error = crate::external::open_text_file(&path).err();
                cx.notify();
            }))
        });
        card.child(separator(f))
            .child(note(tr("For every repository on this computer, unless one sets its own. git-cowork saves it with git config --global, as the terminal would."), p))
            .child(separator(f))
            // A long path is cut short, the button stays.
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .min_h(px(40.))
                    .px(px(10.))
                    .child(text(tr("Config file"), 13., p.text).flex_none())
                    .child(div().flex_1().min_w_0().flex().justify_end().child(text(shown, 13., p.secondary).min_w_0().truncate()))
                    .children(open),
            )
    }

    /// Every entry of the global config, as git lists it.
    fn git_config_list(&self, f: &Form, p: &Palette) -> Div {
        card(f).px(px(10.)).py(px(8.)).font_family(theme::MONO).children(self.git_config.entries.iter().map(|e| {
            let line = match &e.value {
                Some(v) => format!("{} = {}", e.key, v.replace('\n', "⏎")),
                None => e.key.clone(),
            };
            div().text_size(px(11.)).line_height(px(16.)).text_color(p.secondary).whitespace_nowrap().truncate().child(line)
        }))
    }

    /// A text field of the git config: saved when it differs from the file.
    fn save_git_text(&mut self, key: &'static str, value: String, cx: &mut Context<Self>) {
        if self.git_config.text(key) == value {
            return;
        }
        let r = git_config::write(Scope::Global, key, &value);
        self.after_git_write(r, cx);
    }

    /// Saves the git config's text fields that changed.
    fn save_git_fields(&mut self, cx: &mut Context<Self>) {
        let typed: Vec<(&'static str, String)> = self.git_fields.iter().map(|(k, st)| (*k, st.read(cx).value().trim().to_string())).collect();
        for (key, value) in typed {
            self.save_git_text(key, value, cx);
        }
    }

    /// Reads the file again after a write, so the page shows what git has.
    fn after_git_write(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.git_error = result.err();
        match git_config::read(Scope::Global) {
            Ok(c) => self.git_config = c,
            Err(e) => self.git_error = Some(e),
        }
        cx.notify();
    }

    /// The window around `body`: its title bar where it draws its own, Esc,
    /// and the open sheet on top.
    fn window_root(&self, title: &'static str, body: AnyElement, f: &Form, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // The setup shows gh's sign-ins in its GitHub step, not as a sheet.
        let sheet = self.token_sheet_view(f, p, cx).or_else(|| self.browser_sheet_view(p, cx)).or_else(|| self.key_sheet_view(p, cx)).or_else(|| if self.onboarding.is_none() { self.gh_sheet_view(p, cx) } else { None });
        // Where the window draws its own frame (Linux, frame::decorations):
        // its own title bar, with its title and buttons.
        let title_bar = super::frame::client(window).map(|_| {
            super::frame::title_bar(
                div()
                    .id("settings-title")
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(38.))
                    .bg(f.window)
                    .border_b_1()
                    .border_color(p.separator)
                    .children(super::frame::window_buttons(true, p, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .justify_center()
                            .child(text(title, 13., p.text).font_weight(FontWeight::SEMIBOLD).truncate()),
                    )
                    .children(super::frame::window_buttons(false, p, window, cx)),
                window,
            )
        });
        let root = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .font_family(theme::FONT)
            // Text fields draw in the inherited color (HistoryView's root too).
            .text_color(p.text)
            .key_context("SettingsWindow")
            .track_focus(&self.focus)
            // Esc closes an open sheet (SheetScaffold's Cancel).
            .on_action(cx.listener(|this, _: &SettingsCancel, _, cx| {
                // In the setup, gh's sign-ins are part of a step: Esc leaves them.
                if this.app_menu.take().is_some() || std::mem::take(&mut this.connect_menu) || this.token_sheet.take().is_some() || this.browser_sheet.take().is_some() || this.key_sheet.take().is_some() || (this.onboarding.is_none() && this.gh_sheet.take().is_some()) {
                    cx.notify();
                }
            }))
            .children(title_bar)
            .child(body)
            .children(sheet);
        super::frame::frame(root.into_any_element(), p, window)
    }
}

actions!(settings_window, [SettingsCancel]);

pub fn bind_settings_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", SettingsCancel, Some("SettingsWindow"))]);
}

/// The open Settings window, if any.
struct OpenSettings(Option<WindowHandle<SettingsView>>);
impl Global for OpenSettings {}

/// Opens Settings, or brings the open window to the front.
pub fn open_settings(force_dark: Option<bool>, cx: &mut App) {
    open_settings_at(force_dark, None, cx);
}

/// Opens Settings at `tab` (None: the page it shows), or brings the open
/// window to the front there.
pub fn open_settings_at(force_dark: Option<bool>, tab: Option<SettingsTab>, cx: &mut App) {
    if let Some(h) = cx.try_global::<OpenSettings>().and_then(|o| o.0)
        && h
            .update(cx, |view, window, cx| {
                if let Some(tab) = tab {
                    view.recording = None;
                    view.tab = tab;
                    cx.notify();
                }
                window.activate_window();
            })
            .is_ok()
    {
        return;
    }
    // On Windows the title bar comes on top of this height: leave room for it.
    let room = cx.primary_display().map(|d| d.visible_bounds().size.height - px(48.)).filter(|_| cfg!(windows)).unwrap_or(px(720.));
    let bounds = Bounds::centered(None, size(px(520.), px(640.).min(room)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // macOS keeps AppKit's title bar here, as the Mac's Settings window.
        titlebar: Some(TitlebarOptions { title: Some(tr("git-cowork Settings").into()), ..Default::default() }),
        window_decorations: super::frame::decorations(),
        app_id: Some("git-cowork".into()),
        ..Default::default()
    };
    let open = move |window: &mut Window, cx: &mut App| {
        cx.new(|cx| {
            let mut view = SettingsView::new(force_dark, None, window, cx);
            view.tab = tab.unwrap_or_default();
            view
        })
    };
    match cx.open_window(options, open) {
        Ok(h) => cx.set_global(OpenSettings(Some(h))),
        Err(e) => eprintln!("could not open a window: {e}"),
    }
}
