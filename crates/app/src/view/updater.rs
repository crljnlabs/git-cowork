//! Updater.swift and UpdateBadge.swift: asks GitHub every half hour for a
//! newer release (the Swift app: once a day). The status bar then shows "Update to 0.2.0", whose panel
//! installs it at a click and starts git-cowork again (update_install), or
//! gives the command (update_check::update_way); Check for Updates… in the
//! repository menu asks at once. The check is one unauthenticated request to
//! api.github.com, nothing about you or your repositories.

use git_cowork_core::i18n::{tr, trf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::host::Request;
use git_cowork_core::semantic_version::SemanticVersion;
use git_cowork_core::update_check::{self, GitHubRelease, Install, Shell, System, UpdateWay};
use git_cowork_core::update_install::{self, Installer};

use super::changes::primary_button;
use super::parts::{AlertButton, Role};
use super::{HistoryView, help, icon, text};
use crate::theme::{self, Palette, metrics as m};

pub struct Updater {
    /// This copy's version (GIT_COWORK_DEBUG_VERSION pretends another).
    pub current: Option<SemanticVersion>,
    pub way: UpdateWay,
    /// What installs the update at a click; found with the first check.
    pub installer: Option<Installer>,
    pub installing: bool,
    pub install_error: Option<String>,
    /// A newer release, once found.
    pub available: Option<GitHubRelease>,
    pub checking: bool,
    pub error: Option<String>,
    started: bool,
    _loop: Option<Task<()>>,
}

/// The one updater of the app; every window's status bar shows it.
struct Shared(Entity<Updater>);
impl Global for Shared {}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

impl Updater {
    pub fn shared(cx: &mut App) -> Entity<Updater> {
        if let Some(s) = cx.try_global::<Shared>() {
            return s.0.clone();
        }
        let current = env("GIT_COWORK_DEBUG_VERSION").or_else(|| Some(env!("CARGO_PKG_VERSION").into())).and_then(|v| SemanticVersion::new(&v));
        let e = cx.new(|_| Updater { current, way: way(), installer: None, installing: false, install_error: None, available: None, checking: false, error: None, started: false, _loop: None });
        cx.set_global(Shared(e.clone()));
        e
    }

    /// Updater.canUpdate: not for builds made with cargo.
    pub fn can_update(&self) -> bool {
        self.current.is_some() && self.way != UpdateWay::Development
    }

    /// Updater.startAutomaticChecks: 15 s after launch, then every
    /// CHECK_EVERY it checks if the last check is that old and the setting
    /// is on. The Swift app checked once a day; the user wants a new release
    /// to show within the half hour (two requests an hour stay far below
    /// GitHub's 60 an hour without sign-in).
    pub fn start_automatic_checks(cx: &mut App) {
        // Throwaway runs (snapshots, tests) stay off the network.
        if std::env::var_os("GIT_COWORK_NO_RECENT").is_some() {
            return;
        }
        let this = Self::shared(cx);
        let go = this.update(cx, |u, _| !std::mem::replace(&mut u.started, true) && u.can_update());
        if !go {
            return;
        }
        let task = cx.spawn({
            let this = this.clone();
            async move |cx| {
                cx.background_executor().timer(Duration::from_secs(15)).await;
                loop {
                    // While the first-launch setup is open, its answer to
                    // "Check for updates automatically" isn't in yet.
                    let asking = cx.update(|cx| super::settings_window::onboarding_open(cx));
                    if !asking && git_cowork_core::settings::current().check_updates && now().saturating_sub(last_check()) >= CHECK_EVERY.as_secs() - 60 {
                        let check = cx.update(|cx| Updater::check(&this, cx));
                        check.await;
                    }
                    // While the setup is open, look again in a minute.
                    cx.background_executor().timer(if asking { Duration::from_secs(60) } else { CHECK_EVERY }).await;
                }
            }
        });
        this.update(cx, |u, _| u._loop = Some(task));
    }

    /// Updater.check: asks GitHub for the newest release. The task's value
    /// is whether the check worked.
    pub fn check(this: &Entity<Self>, cx: &mut App) -> Task<bool> {
        let (busy, start) = this.update(cx, |u, cx| {
            if u.checking || !u.can_update() {
                return (u.checking, None);
            }
            u.checking = true;
            cx.notify();
            (false, u.current.clone())
        });
        let this = this.clone();
        if busy {
            // A check is already running (the automatic one): its answer.
            return cx.spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(200)).await;
                    let (checking, ok) = this.read_with(cx, |u, _| (u.checking, u.error.is_none()));
                    if !checking {
                        return ok;
                    }
                }
            });
        }
        let Some(current) = start else { return Task::ready(false) };
        cx.spawn(async move |cx| {
            let c = current.clone();
            let answer = cx.background_executor().spawn(async move { fetch(&c) }).await;
            this.update(cx, |u, cx| {
                u.checking = false;
                cx.notify();
                match answer {
                    Ok((release, installer)) => {
                        remember_check();
                        u.installer = installer;
                        u.error = None;
                        u.available = release.filter(|r| r.version > current);
                        true
                    }
                    Err(e) => {
                        u.error = Some(e);
                        false
                    }
                }
            })
        })
    }

    /// Updater.install: installs the release that was found, then quits and
    /// starts the new version. An error stays in the panel.
    pub fn install(this: &Entity<Self>, cx: &mut App) {
        let job = this.update(cx, |u, cx| {
            if u.installing {
                return None;
            }
            let job = (u.installer.clone()?, u.available.clone()?.version);
            (u.installing, u.install_error) = (true, None);
            cx.notify();
            Some(job)
        });
        let Some((installer, version)) = job else { return };
        let this = this.clone();
        cx.spawn(async move |cx| {
            let done = cx
                .background_executor()
                .spawn(async move {
                    let start = update_install::start_path(&exe(), appimage().as_deref());
                    let next = update_install::install(&installer, System::current(), &version)?;
                    update_install::after_quit(&next, &start)
                })
                .await;
            cx.update(|cx| match done {
                Ok(()) => cx.quit(),
                Err(e) => this.update(cx, |u, cx| {
                    (u.installing, u.install_error) = (false, Some(e));
                    cx.notify();
                }),
            })
        })
        .detach();
    }
}

/// The running program. On Linux current_exe is already the real file; on
/// macOS the link a copy might be started through is resolved here.
fn exe() -> std::path::PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    if cfg!(windows) { exe } else { exe.canonicalize().unwrap_or(exe) }
}

fn appimage() -> Option<std::path::PathBuf> {
    std::env::var_os("APPIMAGE").map(Into::into)
}

/// GitHub's list of releases (the newest ten), and the newest this system
/// can install. install.sh asks the same list.
fn fetch(current: &SemanticVersion) -> Result<(Option<GitHubRelease>, Option<Installer>), String> {
    // Same variable install.sh reads, so one setting points both at a test server.
    let api = env("GIT_COWORK_API_BASE").unwrap_or_else(|| format!("https://api.github.com/repos/{}", update_check::REPOSITORY));
    let mut request = Request::get(format!("{api}/releases?per_page=10"));
    request.headers.push(("Accept".into(), "application/vnd.github+json".into()));
    request.headers.push(("User-Agent".into(), format!("git-cowork/{current}")));
    request.timeout_secs = 20;
    let answer = crate::net::send(&request)?;
    let list = (answer.status == 200).then(|| GitHubRelease::parse_list(&answer.body)).flatten();
    let list = list.ok_or_else(|| tr("Couldn't read the newest release from GitHub.").to_string())?;
    // Asked each time: the copy may have been installed another way since.
    let installer = with_install(|i| {
        let exe = exe();
        let owner = if i.system == System::Linux { update_install::owner(&exe) } else { None };
        // {app}/lib/git-cowork/git-cowork.exe, and the setup's uninstaller in {app}.
        let uninstaller = exe.ancestors().nth(3).is_some_and(|app| app.join("unins000.exe").exists());
        update_install::installer(&update_check::update_way(i), i, owner, appimage(), uninstaller)
    });
    let system = System::current();
    let release = update_check::newest_with(&list, |v| update_install::file(installer.as_ref(), system, v)).cloned();
    Ok((release, installer))
}

/// How this copy updates, from where it runs. GIT_COWORK_DEBUG_UPDATE_WAY
/// (homebrew, terminal, powershell, download) shows another way's panel.
fn way() -> UpdateWay {
    // build-mac-app.sh --install: a release would replace the user's own build.
    if option_env!("GIT_COWORK_OWN_BUILD").is_some() {
        return UpdateWay::Development;
    }
    with_install(update_check::update_way)
}

fn with_install<T>(f: impl FnOnce(&Install) -> T) -> T {
    let exe = exe().to_string_lossy().into_owned();
    let home = git_cowork_core::dirs::home().map(|h| h.to_string_lossy().into_owned());
    let local = env("LOCALAPPDATA");
    let mut install = Install {
        system: System::current(),
        exe: &exe,
        home: home.as_deref(),
        local_app_data: local.as_deref(),
        appimage: std::env::var_os("APPIMAGE").is_some(),
        homebrew: ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"].iter().any(|b| std::path::Path::new(b).exists()),
    };
    let fake = |system, exe| Install { system, exe, home: Some("/home/me"), local_app_data: Some("C:/Users/me/AppData/Local"), appimage: false, homebrew: true };
    match env("GIT_COWORK_DEBUG_UPDATE_WAY").as_deref() {
        Some("homebrew") => install = fake(System::MacOS, "/Applications/git-cowork.app/Contents/MacOS/git-cowork"),
        Some("terminal") => install = fake(System::Linux, "/home/me/.local/lib/git-cowork/git-cowork"),
        Some("powershell") => install = fake(System::Windows, "C:/Users/me/AppData/Local/Programs/git-cowork/lib/git-cowork/git-cowork.exe"),
        Some("download") => install = fake(System::Linux, "/usr/lib/git-cowork/git-cowork"),
        _ => {}
    }
    f(&install)
}

/// How often the automatic check asks GitHub.
const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn check_file() -> Option<std::path::PathBuf> {
    Some(git_cowork_core::dirs::state()?.join("last-update-check"))
}

/// Prefs.Key.lastUpdateCheck, in seconds since 1970.
fn last_check() -> u64 {
    check_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| t.trim().parse().ok()).unwrap_or(0)
}

fn remember_check() {
    if let Some(f) = check_file() {
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, format!("{}\n", now()));
    }
}

/// What the panel and the alert say above the command.
/// Check for Updates… with no repository in front (a welcome tab, from the
/// menu bar or the ⋮ menu): the same answers as a native dialog.
pub fn check_and_prompt(cx: &mut App) {
    /// What the dialog's first button does.
    enum Then {
        Nothing,
        Copy(String),
        Open(String),
        Install,
    }
    let Some(window) = cx.active_window() else { return };
    let updater = Updater::shared(cx);
    let prompt = move |title: String, detail: String, answers: Vec<&'static str>, cx: &mut App| {
        window
            .update(cx, |_, window, cx| window.prompt(PromptLevel::Info, &title, Some(&detail), &answers, cx))
            .ok()
    };
    if !updater.read(cx).can_update() {
        prompt(
            tr("Updates aren't available for this build").into(),
            tr("Builds made with cargo don't update themselves. Use git pull and cargo build in your git-cowork folder.").into(),
            vec![tr("OK")],
            cx,
        );
        return;
    }
    let check = Updater::check(&updater, cx);
    cx.spawn(async move |cx| {
        let ok = check.await;
        let asked = cx.update(|cx| {
            let u = updater.read(cx);
            let current = u.current.as_ref().map(ToString::to_string).unwrap_or_else(|| "?".into());
            if !ok {
                let error = u.error.clone().unwrap_or_default();
                return prompt(tr("Couldn't check for updates").into(), error, vec![tr("OK")], cx).map(|a| (a, Then::Nothing));
            }
            let Some(r) = u.available.clone() else {
                let detail = trf("git-cowork %@ is the newest version.", &[&current]);
                return prompt(tr("You're up to date").into(), detail, vec![tr("OK")], cx).map(|a| (a, Then::Nothing));
            };
            let title = trf("git-cowork %@ is available", &[&r.version]);
            match u.way.clone() {
                _ if u.installer.is_some() => {
                    let detail = trf("You have %@. Update now? git-cowork restarts when it's done.", &[&current]);
                    prompt(title, detail, vec![tr("Update Now"), tr("Later")], cx).map(|a| (a, Then::Install))
                }
                UpdateWay::Command(shell, command) => {
                    let detail = format!("{}\n\n{}\n{command}", trf("You have %@.", &[&current]), command_intro(shell));
                    prompt(title, detail, vec![tr("Copy Command"), tr("Later")], cx).map(|a| (a, Then::Copy(command)))
                }
                _ => {
                    let detail = format!("{}\n\n{}", trf("You have %@.", &[&current]), tr("Download the new version from the release page."));
                    let then = r.page.clone().map_or(Then::Nothing, Then::Open);
                    let answers = if matches!(then, Then::Open(_)) { vec![tr("Open Release Page"), tr("Later")] } else { vec![tr("OK")] };
                    prompt(title, detail, answers, cx).map(|a| (a, then))
                }
            }
        });
        let Some((answer, then)) = asked else { return };
        if answer.await != Ok(0) {
            return;
        }
        match then {
            Then::Nothing => {}
            Then::Install => {
                cx.update(|cx| Updater::install(&updater, cx));
                // No window shows how it goes here: say it if it fails.
                loop {
                    cx.background_executor().timer(Duration::from_millis(300)).await;
                    let (busy, error) = updater.read_with(cx, |u, _| (u.installing, u.install_error.clone()));
                    if !busy {
                        if let Some(e) = error {
                            let _ = cx.update(|cx| prompt(tr("The update didn't install.").into(), e, vec![tr("OK")], cx));
                        }
                        break;
                    }
                }
            }
            Then::Copy(command) => {
                let _ = cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(command)));
            }
            Then::Open(page) => {
                let _ = crate::external::open(&page);
            }
        }
    })
    .detach();
}

fn command_intro(shell: Shell) -> &'static str {
    match shell {
        Shell::Homebrew => tr("Update with Homebrew in Terminal:"),
        Shell::Terminal => tr("Update in Terminal:"),
        Shell::PowerShell => tr("Update in PowerShell:"),
    }
}

impl HistoryView {
    /// UpdateBadge: "Update to 0.2.0" in the status bar while a newer
    /// release is there. Opens the panel above it.
    pub(super) fn update_badge(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let version = Updater::shared(cx).read(cx).available.as_ref()?.version.clone();
        Some(
            div()
                .id("update-badge")
                .flex()
                .items_center()
                .gap(px(5.))
                .cursor_pointer()
                .tooltip(help::help(tr("A new version of git-cowork is available"), p.dark))
                .child(icon("circle-arrow-down", 12., p.accent))
                .child(text(trf("Update to %@", &[&version]), 11., p.accent))
                .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                    // Its bottom right corner just above the status bar.
                    let h = window.viewport_size().height;
                    this.update_panel_at = Some(point(e.position().x + px(60.), h - px(m::STATUSBAR + 4.)));
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// UpdatePanel: the version and the way to install it.
    pub(super) fn update_overlay(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.update_panel_at?;
        let u = Updater::shared(cx).read(cx);
        let r = u.available.clone()?;
        let current = u.current.as_ref().map(ToString::to_string).unwrap_or_else(|| "?".into());
        let way = u.way.clone();
        let error = u.install_error.clone().or_else(|| u.error.clone());
        let (installs, installing) = (u.installer.is_some(), u.installing);
        let mut card = div()
            .id("update-card")
            .w(px(340.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(m::PANEL_PADDING + 4.))
            .rounded(px(10.))
            .bg(p.menu)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .font_family(theme::FONT)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(text(trf("git-cowork %@ is available", &[&r.version]), 13., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(text(trf("You have %@.", &[&current]), 12., p.secondary));
        // No notes, unlike the Mac: a release's text (packages.yml) is how
        // to install on every system, which only confuses next to the one
        // command for this copy. "Release Notes" opens the page.
        // ActionButtonStyle.primary.
        let button = |id: &'static str, label: &'static str| primary_button(id, label, None, p.accent, p);
        let action = match &way {
            _ if installing => {
                card = card.child(text(tr("Updating… git-cowork restarts when it's done."), 12., p.secondary).whitespace_normal());
                None
            }
            _ if installs => {
                card = card.child(text(tr("git-cowork restarts when it's done."), 12., p.secondary).whitespace_normal());
                Some(button("update-install", tr("Update Now")).on_click(|_, _, cx| {
                    let updater = Updater::shared(cx);
                    Updater::install(&updater, cx);
                }))
            }
            UpdateWay::Command(shell, command) => {
                card = card.child(text(command_intro(*shell), 12., p.secondary)).child(
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .bg(p.panel_header)
                        .child(text(command.clone(), 11., p.text).font_family(theme::MONO).whitespace_normal()),
                );
                let command = command.clone();
                Some(button("update-copy", tr("Copy Command")).on_click(cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(command.clone())))))
            }
            UpdateWay::Download => {
                card = card.child(text(tr("Download the new version from the release page."), 12., p.secondary).whitespace_normal());
                r.page.clone().map(|page| {
                    button("update-page", tr("Open Release Page")).on_click(move |_, _, _| {
                        let _ = crate::external::open(&page);
                    })
                })
            }
            UpdateWay::Development => None,
        };
        if let Some(e) = error {
            card = card.child(text(e, 11., p.deleted).whitespace_normal());
        }
        let notes_link = r.page.clone().filter(|_| installs || way != UpdateWay::Download).map(|page| {
            div()
                .id("update-release-notes")
                .cursor_pointer()
                .child(text(tr("Release Notes"), 11., p.accent))
                .on_click(move |_, _, _| {
                    let _ = crate::external::open(&page);
                })
        });
        card = card.child(div().flex().items_center().children(notes_link).child(div().flex_1()).children(action));
        Some(
            div()
                .id("update-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.update_panel_at = None;
                    cx.notify();
                }))
                .child(deferred(anchored().anchor(Anchor::BottomRight).position(at).snap_to_window_with_margin(px(8.)).child(card)).with_priority(1))
                .into_any_element(),
        )
    }

    /// Updater.checkFromMenu: checks now and says what it found.
    pub(super) fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        let updater = Updater::shared(cx);
        if !updater.read(cx).can_update() {
            self.inform(
                tr("Updates aren't available for this build").into(),
                tr("Builds made with cargo don't update themselves. Use git pull and cargo build in your git-cowork folder.").into(),
                cx,
            );
            return;
        }
        let check = Updater::check(&updater, cx);
        cx.spawn(async move |this, cx| {
            let ok = check.await;
            this.update(cx, |this, cx| this.show_update_check(ok, cx)).ok();
        })
        .detach();
    }

    fn show_update_check(&mut self, ok: bool, cx: &mut Context<Self>) {
        let u = Updater::shared(cx).read(cx);
        let current = u.current.as_ref().map(ToString::to_string).unwrap_or_else(|| "?".into());
        if !ok {
            let error = u.error.clone().unwrap_or_default();
            self.inform(tr("Couldn't check for updates").into(), error, cx);
            return;
        }
        let Some(r) = u.available.clone() else {
            self.inform(tr("You're up to date").into(), trf("git-cowork %@ is the newest version.", &[&current]), cx);
            return;
        };
        let title = trf("git-cowork %@ is available", &[&r.version]);
        match u.way.clone() {
            _ if u.installer.is_some() => {
                let message = trf("You have %@. Update now? git-cowork restarts when it's done.", &[&current]);
                let update = AlertButton::new(tr("Update Now"), Role::Primary, move |this: &mut Self, window, cx| {
                    let updater = Updater::shared(cx);
                    Updater::install(&updater, cx);
                    // The panel says how it goes.
                    let size = window.viewport_size();
                    this.update_panel_at = Some(point(size.width - px(8.), size.height - px(m::STATUSBAR + 4.)));
                    cx.notify();
                });
                self.alert(title, message, None, vec![AlertButton::cancel(tr("Later")), update], cx);
            }
            UpdateWay::Command(shell, command) => {
                let message = format!("{}\n\n{}\n{command}", trf("You have %@.", &[&current]), command_intro(shell));
                let copy = AlertButton::new(tr("Copy Command"), Role::Primary, move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(command)));
                self.alert(title, message, None, vec![AlertButton::cancel(tr("Later")), copy], cx);
            }
            _ => {
                let message = format!("{}\n\n{}", trf("You have %@.", &[&current]), tr("Download the new version from the release page."));
                let mut buttons = vec![AlertButton::cancel(tr("Later"))];
                if let Some(page) = r.page {
                    buttons.push(AlertButton::new(tr("Open Release Page"), Role::Primary, move |_, _, _| {
                        let _ = crate::external::open(&page);
                    }));
                }
                self.alert(title, message, None, buttons, cx);
            }
        }
    }
}
