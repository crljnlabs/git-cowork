//! git-cowork for Linux — history view prototype.
//!
//!   cargo run -- [path-to-repo] [--dark|--light]
//!
//! Ctrl+Shift+D switches between light and dark.

mod git;
mod graph;
mod theme;
mod view;

use std::borrow::Cow;
use std::path::PathBuf;

use gpui_kit::*;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let force_dark = if args.iter().any(|a| a == "--dark") {
        Some(true)
    } else if args.iter().any(|a| a == "--light") {
        Some(false)
    } else {
        None
    };
    let path = args.iter().find(|a| !a.starts_with("--")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));

    let started = std::time::Instant::now();
    let repo = git::Repo::load(&path, 20_000);
    eprintln!("loaded {} commits in {:?}", repo.commits.len(), started.elapsed());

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
        let bounds = Bounds::centered(None, size(px(1360.), px(820.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
            app_id: Some("git-cowork".into()),
            ..Default::default()
        };
        open_window(options, cx, move |window, cx| cx.new(|cx| view::HistoryView::new(repo, force_dark, window, cx)))
            .expect("window");
    });
}
