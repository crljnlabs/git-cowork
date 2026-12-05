//! SettingsView.swift: one window (Ctrl+,), changes apply at once and are
//! saved in core::settings. Shown are the settings that do something here:
//! Language, Accounts, Scan depth and the update check
//! aren't ported (updates come with the package manager).

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::base::input::{Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::settings::{self, Appearance, Settings};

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
    editor: Entity<InputState>,
    terminal: Entity<InputState>,
    hosts: Entity<TextareaState>,
    git_path: String,
    _subs: Vec<Subscription>,
}

/// Saves a change and redraws every window (appearance, link labels).
fn change(f: impl FnOnce(&mut Settings), cx: &mut App) {
    if let Err(e) = settings::update(f) {
        eprintln!("could not save settings: {e}");
    }
    cx.refresh_windows();
}

impl SettingsView {
    fn new(force_dark: Option<bool>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let s = settings::current();
        let auto = |name: Option<String>| name.map(|n| format!("Automatic: {n}")).unwrap_or_else(|| "Automatic".into());
        let editor = cx.new(|cx| InputState::new(window, cx).placeholder(auto(first_installed(crate::external::EDITORS))).default_value(s.editor.clone()));
        let terminal = cx.new(|cx| InputState::new(window, cx).placeholder(auto(crate::external::installed_terminal())).default_value(s.terminal.clone()));
        let hosts = cx.new(|cx| TextareaState::new(window, cx).placeholder("git.example.com = gitlab").rows(4).default_value(s.host_overrides.clone()));
        // The fields hold what is typed; every change is saved as it comes.
        let subs = vec![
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
        Self { force_dark, editor, terminal, hosts, git_path, _subs: subs }
    }
}

fn which(name: &str) -> Option<String> {
    std::env::var_os("PATH")
        .and_then(|paths| std::env::split_paths(&paths).map(|d| d.join(name)).find(|p| p.is_file()))
        .map(|p| p.to_string_lossy().into_owned())
}

fn first_installed(names: &[&str]) -> Option<String> {
    names.iter().find(|n| which(n).is_some()).map(|n| n.to_string())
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
fn switch(id: &'static str, on: bool, f: &Form, p: &Palette, toggle: impl Fn(&mut Settings, bool) + 'static) -> Stateful<Div> {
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
        .on_click(move |_, _, cx| change(|s| toggle(s, !on), cx))
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = super::palette_for(self.force_dark, window);
        let f = Form::new(&p);
        let s = settings::current();

        // Appearance: System | Light | Dark, three equal segments.
        let mut seg = div().flex().items_center().w(px(250.)).p(px(2.)).rounded(px(6.)).bg(f.segment);
        let options = [("System", Appearance::System), ("Light", Appearance::Light), ("Dark", Appearance::Dark)];
        for (i, (label, value)) in options.into_iter().enumerate() {
            let on = s.appearance == value;
            // A hairline between two segments that aren't picked.
            if i > 0 && !on && options[i - 1].1 != s.appearance {
                seg = seg.child(div().w(px(1.)).h(px(12.)).bg(f.segment_divider));
            }
            seg = seg.child(
                div()
                    .id(("appearance", i))
                    .flex_1()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(f.segment_on).shadow_sm())
                    .child(text(label, 13., p.text))
                    .on_click(move |_, _, cx| change(|s| s.appearance = value, cx)),
            );
        }
        let field = |st: &Entity<InputState>| div().w(px(260.)).child(super::sheets::field(st, &p));

        let general = card(&f)
            .child(row("Appearance", seg, &p))
            .child(separator(&f))
            .child(row("Reopen repositories at launch", switch("reopen", s.reopen_repos, &f, &p, |s, v| s.reopen_repos = v), &p));
        let apps = card(&f)
            .child(row("Editor", field(&self.editor), &p))
            .child(separator(&f))
            .child(row("Terminal", field(&self.terminal), &p))
            .child(separator(&f))
            .child(note("Command names, as you would type them in a terminal. Empty: the first one installed.", &p));
        let hosts_focused = self.hosts.focus_handle(cx).is_focused(window);
        let servers = card(&f)
            .child(
                div().p(px(10.)).child(
                    super::task_panel::editor_box(hosts_focused, &p).h(px(80.)).px(px(7.)).py(px(4.)).text_size(px(12.)).font_family(theme::MONO).child(Textarea::new(&self.hosts)),
                ),
            )
            .child(separator(&f))
            .child(note(
                "One per line: host = github | gitlab | gitea | forgejo. Used for \"Open on…\" and \"Create Pull/Merge Request\" links. github.com, and hosts with gitlab, gitea or forgejo in their name, are detected automatically.",
                &p,
            ));
        let cowork = card(&f)
            .child(row("Sync tasks automatically", switch("sync", s.cowork_auto_sync, &f, &p, |s, v| s.cowork_auto_sync = v), &p))
            .child(separator(&f))
            .child(note(
                "Tasks, reviews and comments live on the hidden ref refs/cowork/main and are fetched and pushed with plain git, about once a minute while git-cowork is in front. Turn this off to sync only from the status bar.",
                &p,
            ))
            .child(separator(&f))
            .child(note(
                "Each repository syncs with the remote in git config cowork.remote, the same one git cowork uses. Without it, git-cowork picks a remote that already has tasks, else origin, and saves the choice there. To change it: git config cowork.remote <name>",
                &p,
            ));
        let git = card(&f)
            .child(row("Fetch automatically", switch("fetch", s.auto_fetch, &f, &p, |s, v| s.auto_fetch = v), &p))
            .child(separator(&f))
            .child(note(
                "Runs git fetch --all --prune for each open repository every 5 minutes while git-cowork is in front, so remote branches and ahead/behind stay current. It never asks for a password: if signing in fails, it pauses until a fetch, pull or push of yours works.",
                &p,
            ))
            .child(separator(&f))
            .child(row("Executable", text(self.git_path.clone(), 13., p.secondary), &p));
        let updates = card(&f)
            .child(note("git-cowork updates with your package manager, for example from the AUR.", &p))
            .child(separator(&f))
            .child(row("Version", text(env!("CARGO_PKG_VERSION"), 13., p.secondary), &p));

        div()
            .id("settings")
            .key_context("Settings")
            .size_full()
            .font_family(theme::FONT)
            .bg(f.window)
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .px(px(20.))
                    .pt(px(20.))
                    .pb(px(24.))
                    .child(general)
                    .child(section("Apps", apps, &p))
                    .child(section("Self-hosted servers", servers, &p))
                    .child(section("Cowork", cowork, &p))
                    .child(section("Git", git, &p))
                    .child(section("Updates", updates, &p)),
            )
    }
}

/// The open Settings window, if any.
struct OpenSettings(Option<WindowHandle<SettingsView>>);
impl Global for OpenSettings {}

/// Opens Settings, or brings the open window to the front.
pub fn open_settings(force_dark: Option<bool>, cx: &mut App) {
    if let Some(h) = cx.try_global::<OpenSettings>().and_then(|o| o.0)
        && h.update(cx, |_, window, _| window.activate_window()).is_ok()
    {
        return;
    }
    let bounds = Bounds::centered(None, size(px(520.), px(720.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some("git-cowork Settings".into()), ..Default::default() }),
        app_id: Some("git-cowork".into()),
        ..Default::default()
    };
    match cx.open_window(options, move |window, cx| cx.new(|cx| SettingsView::new(force_dark, window, cx))) {
        Ok(h) => cx.set_global(OpenSettings(Some(h))),
        Err(e) => eprintln!("could not open a window: {e}"),
    }
}
