//! The first-launch setup (Linux addition: git-cowork has no onboarding).
//! Four steps: what the app is, GitHub, the user's own GitLab or Gitea
//! server, and a few settings. Any step can be skipped, and Settings opens
//! it again. Accounts are added with Settings' own TokenSheet, browser
//! sign-in and gh takeover: there is no second sign-in here. Whether it
//! opens by itself at launch: core::onboarding.

use std::sync::{Arc, LazyLock};

use git_cowork_core::host::{AuthMethod, HostAccount};
use git_cowork_core::i18n::{tr, trf};
use git_cowork_core::remote_links::HostKind;
use git_cowork_core::settings;
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{Form, SettingsView, appearance_picker, card, language_picker, note, restart_for_language, row, separator, switch, text};
use crate::accounts;
use crate::theme::Palette;
use crate::view::icon;
use crate::view::sheets::{field, push_button};

const WELCOME: usize = 0;
const GITHUB: usize = 1;
const SERVER: usize = 2;
const SETTINGS: usize = 3;
pub const STEPS: usize = 4;

/// The window's size: every step fits without scrolling, in English and
/// German, with gh signed in and an account linked (seen on macOS, where the
/// title bar is outside it). Anything taller scrolls.
const WIDTH: f32 = 580.;
const HEIGHT: f32 = 600.;
/// Linux: the title bar the app draws itself (`window_root`) is inside the window.
const LINUX_TITLE_BAR: f32 = 38.;

/// The app icon (the packages' 128 px one, shown at 72).
static APP_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../../../../packaging/icons/git-cowork-128.png").to_vec())));

pub(super) struct Onboarding {
    step: usize,
    /// The own server's kind (GitLab or Gitea / Forgejo) and name.
    kind: HostKind,
    server: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl Onboarding {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let server = cx.new(|cx| InputState::new(window, cx).placeholder("git.example.com"));
        let subs = vec![cx.subscribe_in(&server, window, |this, _, e: &InputEvent, window, cx| match e {
            InputEvent::Change => cx.notify(),
            // The easier way of the two.
            InputEvent::PressEnter { .. } => {
                let browser = this.onboarding.as_ref().is_some_and(|o| o.kind == HostKind::Gitea);
                this.server_sheet(browser, window, cx)
            }
            _ => {}
        })];
        Onboarding { step: WELCOME, kind: HostKind::Gitlab, server, _subs: subs }
    }
}

impl SettingsView {
    pub(super) fn go_to_step(&mut self, step: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self.onboarding.as_mut() else { return };
        o.step = step.min(STEPS - 1);
        let (step, server) = (o.step, o.server.clone());
        // A sheet belongs to the step it was opened from.
        self.token_sheet = None;
        self.browser_sheet = None;
        // gh's sign-ins load in the background (gh asks each host): once,
        // and again on coming back while gh had none (after gh auth login).
        let reload = match self.gh_sheet.as_ref() {
            None => true,
            Some(g) => g.logins.as_ref().is_some_and(|l| l.is_empty()),
        };
        if step == GITHUB && self.gh_installed && reload {
            self.open_gh_sheet(window, cx);
        } else if step == SERVER {
            server.update(cx, |s, cx| s.focus(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Skip Setup and Get Started: the window goes; whatever was linked or set stays.
    fn finish_onboarding(&mut self, window: &mut Window) {
        window.remove_window();
    }

    /// The own server's kind and name, once the name is valid.
    fn server_input(&self, cx: &App) -> Option<(HostKind, String)> {
        let o = self.onboarding.as_ref()?;
        Some((o.kind, HostAccount::normalize_host(&o.server.read(cx).value())?))
    }

    /// Settings' Add Access Token (or, `browser`, its browser sign-in) for the server typed.
    fn server_sheet(&mut self, browser: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((kind, host)) = self.server_input(cx) else { return };
        if browser {
            self.open_browser_sheet(kind, Some(host), window, cx);
        } else {
            self.open_token_sheet(kind, Some(host), window, cx);
        }
    }

    /// The setup's window: the step, then Skip Setup, Back, Next or Get Started.
    pub(super) fn onboarding_body(&self, f: &Form, p: &Palette, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(o) = self.onboarding.as_ref() else { return div().into_any_element() };
        let step = o.step;
        let content = match step {
            WELCOME => welcome_step(f, p),
            GITHUB => self.github_step(f, p, cx),
            SERVER => self.server_step(o, f, p, cx),
            _ => settings_step(f, p),
        };
        let dots = (0..STEPS).fold(div().flex().justify_center().gap(px(6.)), |d, i| d.child(div().size(px(6.)).rounded(px(3.)).bg(if i == step { p.accent } else { p.tertiary })));
        let footer = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(52.))
            .px(px(20.))
            .border_t_1()
            .border_color(f.border)
            .when(step < SETTINGS, |d| d.child(push_button("setup-skip", tr("Skip Setup"), false, true, p).on_click(cx.listener(|this, _, window, _| this.finish_onboarding(window)))))
            .child(div().flex_1())
            .when(step > WELCOME, |d| d.child(push_button("setup-back", tr("Back"), false, true, p).on_click(cx.listener(move |this, _, window, cx| this.go_to_step(step - 1, window, cx)))))
            .child(if step < SETTINGS {
                push_button("setup-next", tr("Next"), true, true, p).on_click(cx.listener(move |this, _, window, cx| this.go_to_step(step + 1, window, cx)))
            } else {
                push_button("setup-done", tr("Get Started"), true, true, p).on_click(cx.listener(|this, _, window, _| this.finish_onboarding(window)))
            });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(f.window)
            .child(
                div()
                    .id("setup")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(div().flex().flex_col().gap(px(18.)).px(px(28.)).pt(px(18.)).pb(px(20.)).child(dots).child(content)),
            )
            .child(footer)
            .into_any_element()
    }

    /// Step 2: gh's login with one click when gh is signed in, else (and
    /// also) browser sign-in or a token.
    fn github_step(&self, f: &Form, p: &Palette, cx: &mut Context<Self>) -> Div {
        let gh = self.gh_list(p, cx);
        let logins = self.gh_sheet.as_ref().and_then(|g| g.logins.as_ref());
        let gh_ready = logins.is_some_and(|l| !l.is_empty());
        // gh answered with no sign-in it can use (or with an error).
        let gh_none = logins.is_some_and(|l| l.is_empty());
        let try_again = push_button("setup-gh-again", tr("Try Again"), false, true, p).on_click(cx.listener(|this, _, window, cx| this.open_gh_sheet(window, cx)));
        let other = card(f)
            .child(option_row(
                tr("Sign in with the browser"),
                tr("Needs the client ID of an OAuth app that you register on GitHub once."),
                push_button("setup-gh-browser", tr("Sign In…"), false, true, p).on_click(cx.listener(|this, _, window, cx| this.open_browser_sheet(HostKind::Github, None, window, cx))),
                p,
            ))
            .child(separator(f))
            .child(option_row(
                tr("Access token"),
                tr("Quicker: create a token on GitHub and paste it here."),
                push_button("setup-gh-token", tr("Add Token…"), false, true, p).on_click(cx.listener(|this, _, window, cx| this.open_token_sheet(HostKind::Github, None, window, cx))),
                p,
            ));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(header(icon("github", 36., p.text).into_any_element(), tr("Link GitHub"), tr("With your account, git-cowork pushes and pulls over HTTPS without asking for a password, and lists your repositories when you clone."), p))
            .children(linked(true, p))
            .when_some(gh, |d, list| {
                d.child(
                    card(f)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .px(px(10.))
                                .py(px(10.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.))
                                        .child(text(tr("Use the GitHub CLI's login"), 13., p.text).font_weight(FontWeight::MEDIUM))
                                        .child(div().flex_1())
                                        .when(gh_none, |d| d.child(try_again)),
                                )
                                .when(!gh_none, |d| d.child(text(tr("gh is installed. Take over its sign-in with one click, nothing to type."), 11., p.secondary).line_height(px(14.))))
                                .child(list)
                                .children(self.gh_sheet.as_ref().and_then(|g| g.error.clone()).map(|e| text(e, 11., p.deleted).line_height(px(14.)))),
                        )
                        .when(gh_ready, |d| d.child(separator(f)).child(note(tr("git-cowork keeps no copy of the token: it asks gh for the current one each time. If you sign out of gh, sign out here too."), p))),
                )
            })
            .when(gh_ready, |d| d.child(div().px(px(10.)).child(text(tr("Or sign in another way:"), 11., p.secondary))))
            .child(other)
    }

    /// Step 3: a self-hosted GitLab, by token (easiest) or by browser
    /// sign-in when the server has an app registered for it, or a Gitea or
    /// Forgejo, by browser sign-in (easiest) or token.
    fn server_step(&self, o: &Onboarding, f: &Form, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut kinds = div().flex().items_center().w(px(260.)).p(px(2.)).rounded(px(6.)).bg(f.segment);
        for (i, kind) in [HostKind::Gitlab, HostKind::Gitea].into_iter().enumerate() {
            let on = o.kind == kind;
            kinds = kinds.child(
                div()
                    .id(("setup-kind", i))
                    .flex_1()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(f.segment_on).shadow_sm())
                    .child(text(accounts::kind_title(kind), 13., p.text))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(o) = this.onboarding.as_mut() {
                            o.kind = kind;
                        }
                        cx.notify();
                    })),
            );
        }
        let ok = self.server_input(cx).is_some();
        let server = card(f)
            .child(row(tr("Server type"), kinds, p))
            .child(separator(f))
            .child(row(tr("Server"), div().w(px(260.)).child(field(&o.server, p)), p));
        // At Gitea and Forgejo the browser needs nothing prepared; at a
        // GitLab git-cowork has to be registered first.
        let easy = o.kind == HostKind::Gitea;
        let token = option_row(
            if easy { tr("Access token") } else { tr("Access token (easiest)") },
            tr("Create a personal access token in your profile on the server's website and paste it. The form that opens has a link to the right page."),
            push_button("setup-server-token", tr("Add Token…"), false, ok, p).when(ok, |b| b.on_click(cx.listener(|this, _, window, cx| this.server_sheet(false, window, cx)))),
            p,
        );
        let browser = option_row(
            if easy { tr("Sign in with the browser (easiest)") } else { tr("Sign in with the browser") },
            if easy {
                tr("Your browser opens the server's page, you approve git-cowork there, and you're done.")
            } else {
                tr("Works once someone, usually the server's admin, has registered git-cowork as an application there and given you its client ID.")
            },
            push_button("setup-server-browser", tr("Sign In…"), false, ok, p).when(ok, |b| b.on_click(cx.listener(|this, _, window, cx| this.server_sheet(true, window, cx)))),
            p,
        );
        let (first, second) = if easy { (browser, token) } else { (token, browser) };
        let ways = card(f).child(first).child(separator(f)).child(second);
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(header(icon("server", 36., p.text).into_any_element(), tr("Link Your Own Server"), tr("Does your company run its own GitLab, Gitea or Forgejo? Link it too, so git-cowork can push, pull and clone there."), p))
            .children(linked(false, p))
            .child(server)
            .child(ways)
    }
}

/// Step 1: one line on what the app is, and what comes next.
fn welcome_step(f: &Form, p: &Palette) -> Div {
    let item = |ic: &'static str, s: &'static str| div().flex().items_center().gap(px(10.)).min_h(px(36.)).px(px(10.)).child(icon(ic, 15., p.accent)).child(text(s, 13., p.text));
    div()
        .flex()
        .flex_col()
        .gap(px(18.))
        .child(header(img(APP_ICON.clone()).size(px(72.)).into_any_element(), tr("Welcome to git-cowork"), tr("A small, fast git client with a task board and code reviews that live inside your repository."), p))
        .child(
            card(f)
                .child(item("github", tr("Link your GitHub account")))
                .child(separator(f))
                .child(item("server", tr("Link your company's own GitLab, Gitea or Forgejo server")))
                .child(separator(f))
                .child(item("settings", tr("Pick a few settings")))
                .child(separator(f))
                .child(note(tr("Every step can be skipped. You can change all of it later in Settings, and open this setup again there."), p)),
        )
}

/// Step 4: the update check, appearance and language.
fn settings_step(f: &Form, p: &Palette) -> Div {
    let s = settings::current();
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(header(icon("settings", 36., p.text).into_any_element(), tr("A Few Settings"), tr("Everything else is in Settings, where you can change these too."), p))
        .child(
            card(f)
                .child(row(tr("Check for updates automatically"), switch("setup-updates", s.check_updates, f, p, |s, v| s.check_updates = v), p))
                .child(separator(f))
                .child(note(
                    tr("Once a day, git-cowork asks GitHub for the newest release. Nothing about you or your repositories is sent. When there's a new version, the status bar shows how to install it."),
                    p,
                ))
                .child(separator(f))
                .child(row(tr("Appearance"), appearance_picker(&s, f, p), p))
                .child(separator(f))
                .child(row(tr("Language"), language_picker(&s, f, p), p))
                .when(restart_for_language(&s), |d| d.child(note(tr("Restart git-cowork to use it."), p))),
        )
}

/// Icon, title and one line, centered above a step.
fn header(icon: AnyElement, title: &'static str, line: &'static str, p: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .child(icon)
        .child(text(title, 20., p.text).font_weight(FontWeight::SEMIBOLD))
        .child(div().max_w(px(460.)).text_center().child(text(line, 13., p.secondary).line_height(px(18.))))
}

/// One way to sign in: what it is and needs, and its button.
fn option_row(title: &'static str, detail: &'static str, button: impl IntoElement, p: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .px(px(10.))
        .py(px(10.))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(text(title, 13., p.text).font_weight(FontWeight::MEDIUM)).child(text(detail, 11., p.secondary).line_height(px(14.))))
        .child(button)
}

/// The accounts already linked: GitHub ones (`github`) or the others.
fn linked(github: bool, p: &Palette) -> Option<Div> {
    let list: Vec<_> = accounts::all().into_iter().filter(|a| (a.kind == HostKind::Github) == github).collect();
    (!list.is_empty()).then(|| {
        list.into_iter().fold(div().flex().flex_col().gap(px(4.)).px(px(10.)), |d, a| {
            let how = if a.method == AuthMethod::GhCli { tr(" · from gh") } else { "" };
            d.child(div().flex().items_center().gap(px(6.)).child(icon("circle-check", 14., p.added)).child(text(format!("{}{how}", trf("Linked: %@ on %@", &[&a.username, &a.host])), 13., p.text)))
        })
    })
}

/// The setup's window, if open.
struct OpenOnboarding(Option<WindowHandle<SettingsView>>);
impl Global for OpenOnboarding {}

/// Whether the setup's window is open: the automatic update check waits
/// for its answer.
pub fn onboarding_open(cx: &App) -> bool {
    let Some(h) = cx.try_global::<OpenOnboarding>().and_then(|o| o.0) else { return false };
    cx.windows().iter().any(|w| w.window_id() == h.window_id())
}

/// Opens the setup at `step` (from 0), or brings its open window to the front.
pub fn open_onboarding(force_dark: Option<bool>, step: usize, cx: &mut App) {
    // Once the window it was opened from can be asked where it is.
    cx.defer(move |cx| open_onboarding_now(force_dark, step, cx));
}

fn open_onboarding_now(force_dark: Option<bool>, step: usize, cx: &mut App) {
    if let Some(h) = cx.try_global::<OpenOnboarding>().and_then(|o| o.0)
        && h.update(cx, |_, window, _| window.activate_window()).is_ok()
    {
        return;
    }
    let height = HEIGHT + if cfg!(target_os = "linux") { LINUX_TITLE_BAR } else { 0. };
    let under = crate::view::frame::front(cx);
    let (bounds, display_id) = crate::view::frame::over(under, size(px(WIDTH), px(height)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        titlebar: Some(TitlebarOptions { title: Some(tr("Welcome to git-cowork").into()), ..Default::default() }),
        window_decorations: crate::view::frame::decorations(),
        app_id: Some("git-cowork".into()),
        is_resizable: false,
        ..Default::default()
    };
    match cx.open_window(options, move |window, cx| cx.new(|cx| SettingsView::new(force_dark, Some(step), window, cx))) {
        Ok(h) => cx.set_global(OpenOnboarding(Some(h))),
        Err(e) => eprintln!("could not open a window: {e}"),
    }
}
