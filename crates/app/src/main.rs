//! git-cowork for Linux — history view prototype.
//!
//!   cargo run -- [path-to-repo] [--dark|--light]
//!
//! Ctrl+Shift+D switches between light and dark.

// On Windows a GUI program: no console window opens with it.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod external;
#[cfg(target_os = "macos")]
mod login_path;
mod net;
mod publish;
mod accounts;
mod app_menu;
#[cfg(target_os = "macos")]
mod menu_bar;
mod avatars;
mod browser_sign_in;
mod credentials;
mod ssh_keys;
mod theme;
mod view;

use std::borrow::Cow;
use std::path::PathBuf;

use git_cowork_core::git;
use gpui_kit::*;

actions!(git_cowork, [Quit]);

fn rss_anon_mb() -> usize {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("RssAnon")).map(|l| l.split_whitespace().nth(1).unwrap_or("0").parse().unwrap_or(0)))
        .unwrap_or(0)
        / 1024
}

fn main() {
    // Started by git as credential helper (Windows): answer and end.
    if std::env::args().nth(1).as_deref() == Some(git_cowork_core::host::credentials::APP_HELPER_ARG) {
        let rest: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(credentials::helper_main(&rest));
    }
    // Started by ssh as git-cowork's askpass: answer and end, nothing else.
    if ssh_keys::is_askpass() {
        std::process::exit(ssh_keys::askpass_main());
    }
    #[cfg(target_os = "macos")]
    login_path::apply();
    git_cowork_core::i18n::init(git_cowork_core::settings::current().language);
    git_cowork_core::shortcuts::init(git_cowork_core::settings::current().shortcuts);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let force_dark = if args.iter().any(|a| a == "--dark") {
        Some(true)
    } else if args.iter().any(|a| a == "--light") {
        Some(false)
    } else {
        None
    };
    // --select N|wip: select the Nth commit or the working copy at start;
    // --diff PATH[:staged]: open that file's working-copy diff (snapshots).
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let select = arg("--select");
    let start = view::Start {
        select_commit: select.as_deref().and_then(|n| n.parse().ok()),
        select_wip: select.as_deref() == Some("wip"),
        select_worktree: select.as_deref() == Some("worktree"),
        select_stash: select.as_deref() == Some("stash"),
        ask_discard: args.iter().any(|a| a == "--ask-discard"),
        demo: arg("--demo"),
        split: args.iter().any(|a| a == "--split"),
        diff: arg("--diff").map(|d| match d.strip_suffix(":staged") {
            Some(p) => (p.to_string(), true),
            None => (d, false),
        }),
    };
    // --window WxH: window size in logical pixels (default 1360x820).
    let window_size: (f32, f32) = args
        .iter()
        .position(|a| a == "--window")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.split_once('x'))
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .unwrap_or((1360., 820.));
    let path = args
        .iter()
        .enumerate()
        .find(|(i, a)| !a.starts_with("--") && (*i == 0 || !matches!(args[i - 1].as_str(), "--select" | "--window" | "--diff" | "--demo" | "--onboarding")))
        .map(|(_, a)| PathBuf::from(a));

    // No folder given, or one that isn't a repository: the welcome screen
    // (the Mac opens an empty tab with WelcomeView).
    let in_repo = |p: &std::path::Path| p.is_dir() && !git_cowork_core::run::text(p, &["rev-parse", "--show-toplevel"]).trim().is_empty();
    let repo = match &path {
        Some(p) if in_repo(p) => {
            let started = std::time::Instant::now();
            let repo = git::Repo::load(p, git::FIRST_COMMITS);
            eprintln!("loaded {} commits in {:?}", repo.commits.len(), started.elapsed());
            Some(repo)
        }
        Some(p) => {
            eprintln!("{} isn't a git repository; showing the welcome screen", p.display());
            None
        }
        None => None,
    };
    if args.iter().any(|a| a == "--measure") {
        let Some(repo) = &repo else { return };
        let g = &repo.graph;
        let lines: usize = (0..g.len()).map(|i| g.lines(i).len()).sum();
        eprintln!(
            "rows {} | graph lines {} + spans {} | max lanes {} | private memory {} MB",
            g.len(),
            lines,
            g.spans_in(0..g.len()).len(),
            g.max_lanes,
            rss_anon_mb()
        );
        return;
    }

    // The first-launch setup: by itself once on a fresh install (decided
    // before any window saves a file), never in throwaway runs (snapshots);
    // --onboarding STEP (1-4) opens it at that step.
    let onboarding = match arg("--onboarding") {
        Some(step) => Some(step.parse::<usize>().unwrap_or(1).saturating_sub(1)),
        None if std::env::var_os("GIT_COWORK_NO_RECENT").is_some() => None,
        None => match (git_cowork_core::dirs::config(), git_cowork_core::dirs::state()) {
            (Some(config), Some(state)) => git_cowork_core::onboarding::at_launch(&config, &state).then_some(0),
            _ => None,
        },
    };

    let mut repo = repo;
    credentials::install();
    application().with_assets(AppAssets).run(move |cx| {
        init(cx);
        theme::set_forced_dark(force_dark);
        theme::apply_appearance(cx);
        // Closing the last window ends the app on macOS too, as it already
        // does on Linux and Windows: the red button in the title bar quits.
        // The Mac app keeps running in the Dock; the user wants it to end.
        cx.set_quit_mode(QuitMode::LastWindowClosed);
        // Credentials.stop: the cache daemons end with the app.
        cx.on_app_quit(|_| async { credentials::stop() }).detach();
        // Quit (Cmd+Q on the Mac): every window at once, tabs stay saved.
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-q"), Quit, None)]);
        cx.text_system()
            .add_fonts(vec![
                Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Regular.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Medium.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../assets/fonts/Inter-SemiBold.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Bold.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Italic.ttf").as_slice()),
                // theme::MONO, where the Mac uses SF Mono (commit IDs, diffs, the
                // command log, paths). Bundled: macOS and Windows have no copy.
                Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-SemiBold.ttf").as_slice()),
            ])
            .expect("fonts");
        view::bind_keys(cx);
        view::welcome::bind_welcome_keys(cx);
        view::settings_window::bind_settings_keys(cx);
        view::cleanup_window::bind_cleanup_keys(cx);
        view::tabs::bind_tab_keys(cx);
        view::rebase_sheet::bind_rebase_keys(cx);
        // From the menu bar or the ⋮ menu with no repository in front (a
        // welcome tab); a repository tab handles them itself.
        cx.on_action(|_: &view::OpenSettings, cx| view::settings_window::open_settings(None, cx));
        cx.on_action(|_: &view::CheckForUpdates, cx| view::updater::check_and_prompt(cx));
        // After every bind_keys: the menu bar shows their shortcuts.
        app_menu::init(cx);
        #[cfg(target_os = "macos")]
        menu_bar::apply(cx);
        view::updater::Updater::start_automatic_checks(cx);
        view::auto_fetch::start_for_workspaces(cx);
        view::workspace::move_identities(cx);

        // GitCoworkApp.openFromCommandLine: the tabs open at the last quit
        // (Settings › Reopen repositories), then the folder from the command
        // line, which comes to the front.
        use git_cowork_core::session::{self, TabTarget};
        let reopen = git_cowork_core::settings::current().reopen_repos;
        let saved = if reopen { session::load() } else { Default::default() };
        // Their tab groups (TabGroups, git-cowork #58).
        let groups = if reopen { git_cowork_core::tab_groups::load() } else { vec![] };
        let real = |t: &TabTarget| TabTarget { path: t.path.as_deref().map(session::real), workspace: t.workspace.clone() };
        let saved_tabs: Vec<TabTarget> = saved.tabs.iter().map(real).collect();
        let selected = saved.selected.as_ref().map(real);
        let command_line: Vec<TabTarget> = repo.as_ref().map(|r| vec![TabTarget::path(session::real(&r.path))]).unwrap_or_default();
        let workspaces = git_cowork_core::workspace::load();
        let exists = |t: &TabTarget| match &t.path {
            Some(p) => p.is_dir(),
            None => t.workspace.as_ref().is_some_and(|id| workspaces.iter().any(|w| w.id == *id)),
        };
        let (open, front) = session::plan(&saved_tabs, selected.as_ref(), &command_line, &[], exists);
        match repo.take() {
            Some(repo) => view::open_repo_window(repo, open, groups, force_dark, start.clone(), window_size, cx),
            None if !open.is_empty() => view::tabs::open_session_window(session::Session { tabs: open, selected: front }, groups, force_dark, window_size, cx),
            None => view::tabs::open_welcome_window(force_dark, window_size, cx),
        }
        if let Some(step) = onboarding {
            view::settings_window::open_onboarding(force_dark, step, cx);
        }
    });
}

/// gpui-kit's icons (Lucide, placeholders until the app has its own), with
/// the app's own icons in place of the ones of the same name.
struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            "icons/git-branch.svg" => Ok(Some(Cow::Borrowed(include_bytes!("../assets/icons/git-branch.svg")))),
            _ => assets::AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        assets::AllAssets.list(path)
    }
}
