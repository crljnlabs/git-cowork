//! git-cowork for Linux — history view prototype.
//!
//!   cargo run -- [path-to-repo] [--dark|--light]
//!
//! Ctrl+Shift+D switches between light and dark.

mod theme;
mod view;

use std::borrow::Cow;
use std::path::PathBuf;

use git_cowork_core::git;
use gpui_kit::*;

fn rss_anon_mb() -> usize {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("RssAnon")).map(|l| l.split_whitespace().nth(1).unwrap_or("0").parse().unwrap_or(0)))
        .unwrap_or(0)
        / 1024
}

fn main() {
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
        .find(|(i, a)| !a.starts_with("--") && (*i == 0 || !matches!(args[i - 1].as_str(), "--select" | "--window" | "--diff")))
        .map(|(_, a)| PathBuf::from(a))
        .unwrap_or_else(|| PathBuf::from("."));

    let started = std::time::Instant::now();
    let repo = git::Repo::load(&path, 20_000);
    eprintln!("loaded {} commits in {:?}", repo.commits.len(), started.elapsed());
    if args.iter().any(|a| a == "--measure") {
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

    application().with_assets(assets::AllAssets).run(move |cx| {
        init(cx);
        cx.text_system()
            .add_fonts(vec![
                Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Regular.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Medium.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../assets/fonts/Inter-SemiBold.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Bold.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Italic.ttf").as_slice()),
            ])
            .expect("fonts");
        view::bind_keys(cx);

        let title = format!("{} — git-cowork", repo.name);
        let bounds = Bounds::centered(None, size(px(window_size.0), px(window_size.1)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
            app_id: Some("git-cowork".into()),
            ..Default::default()
        };
        open_window(options, cx, move |window, cx| cx.new(|cx| view::HistoryView::new(repo, force_dark, start.clone(), window, cx)))
            .expect("window");
    });
}
