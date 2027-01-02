//! Settings › Git (this app's own, asked for by the user): the global git
//! config as fields and switches, the exceptions to it (core::exceptions),
//! and everything that is in it. git itself writes the file, so the
//! terminal and other programs follow it too.

use std::collections::HashMap;
use std::path::PathBuf;

use git_cowork_core::exceptions::{self, Exception, Who};
use git_cowork_core::git_config::{COMMIT_SIGN, CONFLICT_STYLE, DEFAULT_BRANCH, DIFF_TOOL, EDITOR, EMAIL, LINE_ENDINGS, MERGE_TOOL, NAME, PULL_REBASE, REUSE_SOLVED, REUSE_STAGES, SAME_LINE_ENDINGS, SIGNING_FORMAT, SIGNING_KEY, TAG_SIGN, USE_CONFIG_ONLY};
use git_cowork_core::signing::{self, Kind, SigningKey};
use git_cowork_core::tab_groups::Color;
use git_cowork_core::workspace as ws;

use super::super::sheets::{field, field_frame, push_button};
use super::super::workspace::with_exceptions;
use super::super::{icon, task_panel};
use super::*;

const LFS: &str = "filter.lfs.clean";

/// The key picker in the exception sheet, as `GitPage::menu` and `typing`
/// name it; the page's own is SIGNING_KEY.
const SHEET_KEY: &str = "exception-key";

/// Editors that can wait for a commit message, and how git starts them.
const GIT_EDITORS: &[(&str, &str)] = &[
    ("nano", "nano"),
    ("vim", "vim"),
    ("nvim", "nvim"),
    ("emacs", "emacs"),
    ("micro", "micro"),
    ("hx", "hx"),
    ("code", "code --wait"),
    ("cursor", "cursor --wait"),
    ("zed", "zed --wait"),
    ("subl", "subl -n -w"),
];

pub(super) struct GitPage {
    config: git_config::Config,
    exceptions: Vec<Exception>,
    /// The workspaces' names and colors, by id.
    workspaces: HashMap<String, (String, Color)>,
    /// The text fields and their keys. They save on Return, when they lose
    /// focus, on another tab and when the window closes; not on every key,
    /// which would write half-typed names into the file.
    fields: Vec<(&'static str, Entity<InputState>)>,
    /// The ignore file for every repository, and its text as last read
    /// (None: it can't be read as text, so it isn't shown).
    ignore: Entity<TextareaState>,
    ignore_file: Option<(PathBuf, String)>,
    /// What this computer has, looked up when the page is first shown:
    /// git asks every tool whether it is there, which takes seconds.
    found: Found,
    looking: bool,
    /// The keys to sign with here; None until they were looked up.
    keys: Option<Vec<SigningKey>>,
    asking_keys: bool,
    /// The field whose suggestions are open.
    menu: Option<&'static str>,
    /// The key picker where "Other…" was chosen: a text field for now.
    typing: Option<&'static str>,
    /// "Everything in your git config" is open.
    everything: bool,
    setting_up: bool,
    pub(super) sheet: Option<ExceptionSheet>,
    error: Option<String>,
    /// Repositories that keep values of their own after the last change.
    kept: Option<String>,
}

#[derive(Default, Clone)]
struct Found {
    editors: Vec<String>,
    diff: Vec<String>,
    merge: Vec<String>,
    lfs: bool,
    /// Set for the whole computer, as Git for Windows does.
    line_endings: bool,
}

/// Add Exception, or one being edited.
pub(super) struct ExceptionSheet {
    old: Option<Exception>,
    /// A new one: for a workspace (its id), else for the server typed.
    for_workspace: bool,
    workspace: Option<String>,
    host: Entity<InputState>,
    fields: [(&'static str, Entity<InputState>); 3],
    /// As above, on, off.
    sign: usize,
    /// As above, merge, rebase.
    pull: usize,
    /// Asking whether to remove it.
    removing: bool,
    working: bool,
    error: Option<String>,
    _subs: Vec<Subscription>,
}

/// A value as a picker shows it: 0 isn't set, 1 `first`, 2 the other.
fn choice(config: &git_config::Config, key: &str, first: bool) -> usize {
    match config.get(key) {
        None => 0,
        Some(_) if config.on(key) == first => 1,
        Some(_) => 2,
    }
}

fn read_ignore(config: &git_config::Config) -> Option<(PathBuf, String)> {
    let path = git_config::ignore_file(config)?;
    match std::fs::read_to_string(&path) {
        Ok(t) => Some((path, t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some((path, String::new())),
        Err(_) => None,
    }
}

impl GitPage {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let (config, mut error) = match git_config::read(Scope::Global) {
            Ok(c) => (c, None),
            Err(e) => (git_config::Config::default(), Some(e)),
        };
        let exceptions = exceptions::read(&exceptions::Place::user()).unwrap_or_else(|e| {
            error = Some(e);
            vec![]
        });
        let hints = [(NAME, ""), (EMAIL, ""), (SIGNING_KEY, tr("GPG key ID, or an SSH key")), (DEFAULT_BRANCH, "main"), (EDITOR, "vi"), (DIFF_TOOL, ""), (MERGE_TOOL, "")];
        let fields = hints.map(|(key, hint)| (key, cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(config.text(key).to_string())))).to_vec();
        let ignore_file = read_ignore(&config);
        let ignore = cx.new(|cx| TextareaState::new(window, cx).placeholder(".DS_Store").rows(4).default_value(ignore_file.as_ref().map(|(_, t)| t.clone()).unwrap_or_default()));
        Self { config, exceptions, workspaces: names(), fields, ignore, ignore_file, found: Found::default(), looking: false, keys: None, asking_keys: false, menu: None, typing: None, everything: false, setting_up: false, sheet: None, error, kept: None }
    }

    pub(super) fn subscribe(&self, window: &mut Window, cx: &mut Context<SettingsView>) -> Vec<Subscription> {
        let mut subs: Vec<Subscription> = self
            .fields
            .iter()
            .map(|(key, st)| {
                let key = *key;
                cx.subscribe_in(st, window, move |this, st, e: &InputEvent, _, cx| {
                    if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        let v = st.read(cx).value().trim().to_string();
                        this.save_git_text(key, v, cx);
                        // Not on Blur: the ID may be copied from another app.
                        if this.git.typing == Some(key) && matches!(e, InputEvent::PressEnter { .. }) {
                            this.git.typing = None;
                            cx.notify();
                        }
                    }
                })
            })
            .collect();
        subs.push(cx.subscribe_in(&self.ignore, window, |this, _, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::Blur) {
                this.save_ignore(window, cx);
            }
        }));
        subs
    }

    /// Closes what Esc or a click elsewhere closes. Whether there was one.
    pub(super) fn close_menu(&mut self) -> bool {
        self.menu.take().is_some()
    }

    pub(super) fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// Under an empty Name, Email or Signing key: where there is one.
    fn hint(&self) -> Option<&'static str> {
        let only = |key: &str| self.config.text(key).is_empty() && self.exceptions.iter().any(|e| !e.values.text(key).is_empty());
        [NAME, EMAIL, SIGNING_KEY].into_iter().any(only).then(|| tr("Fields left empty here are set by the exceptions below."))
    }

    /// Who an exception is for, as shown.
    fn title(&self, who: &Who) -> String {
        match who {
            Who::Server(host) => host.clone(),
            Who::Workspace(id) => self.workspaces.get(id).map(|(n, _)| n.clone()).unwrap_or_else(|| tr("Deleted workspace").into()),
            Who::Other(condition) => condition.clone(),
            Who::Always => tr("Every repository").into(),
        }
    }
}

fn names() -> HashMap<String, (String, Color)> {
    ws::load().into_iter().map(|w| (w.id, (w.name, w.color))).collect()
}

/// What an exception changes, in a line.
fn summary(values: &git_config::Config) -> String {
    let mut out: Vec<String> = vec![];
    let (name, email) = (values.text(NAME), values.text(EMAIL));
    match (name.is_empty(), email.is_empty()) {
        (false, false) => out.push(format!("{name} <{email}>")),
        (true, true) => {}
        _ => out.push(format!("{name}{email}")),
    }
    if values.get(SIGNING_KEY).is_some() {
        out.push(tr("Own signing key").into());
    }
    match choice(values, COMMIT_SIGN, true) {
        1 => out.push(tr("Signed").into()),
        2 => out.push(tr("Not signed").into()),
        _ => {}
    }
    match choice(values, PULL_REBASE, false) {
        1 => out.push(tr("Pull: Merge").into()),
        2 => out.push(tr("Pull: Rebase").into()),
        _ => {}
    }
    out.extend(git_cowork_core::identity::accounts(values).iter().map(|a| trf("Account %@", &[a])));
    out.join(" · ")
}

fn short(key: &str) -> String {
    if key.chars().count() > 20 { format!("{}…", key.chars().take(18).collect::<String>()) } else { key.to_string() }
}

/// A picker of equal segments for a value of this page.
fn picker(id: &'static str, labels: &[&'static str], current: usize, f: &Form, p: &Palette, cx: &mut Context<SettingsView>, pick: fn(&mut SettingsView, usize, &mut Context<SettingsView>)) -> Div {
    let mut seg = div().flex().items_center().w(px(260.)).p(px(2.)).rounded(px(6.)).bg(f.segment);
    for (i, label) in labels.iter().enumerate() {
        let on = i == current;
        if i > 0 && !on && i - 1 != current {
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
                .child(text(*label, 13., p.text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    pick(this, i, cx);
                    cx.notify();
                })),
        );
    }
    seg
}

/// A note whose text is put together.
fn note_line(s: String, color: Rgba) -> Div {
    div().px(px(10.)).py(px(8.)).child(text(s, 11., color).line_height(px(14.)))
}

impl SettingsView {
    /// The page's cards.
    pub(super) fn git_page(&mut self, f: &Form, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Vec<Div> {
        self.look_for_tools(cx);
        if self.git.keys.is_none() {
            self.look_for_keys(cx);
        }
        let g = &self.git;
        let intro = div().px(px(10.)).pb(px(12.)).child(text(tr("These settings apply to every repository on this computer, also in the terminal. A repository with a setting of its own keeps it."), 11., p.secondary).line_height(px(14.)));
        let error = g.error.clone().map(|e| div().px(px(10.)).pb(px(10.)).child(text(e, 11., p.deleted).line_height(px(14.))));
        let input = |key: &str| div().w(px(260.)).children(g.fields.iter().find(|(k, _)| *k == key).map(|(_, st)| field(st, p)));
        let toggles = |card: Div, list: &[(&'static str, &'static str)], cx: &mut Context<Self>| {
            list.iter().fold(card, |card, (key, label)| {
                let (key, on) = (*key, g.config.on(key));
                card.child(separator(f)).child(row(label, switch_look(key, on, f, p).on_click(cx.listener(move |this, _, _, cx| this.write_git(key, if on { "false" } else { "true" }, cx))), p))
            })
        };
        let who = card(f).child(row(tr("Name"), input(NAME), p)).child(separator(f)).child(row(tr("Email"), input(EMAIL), p));
        let who = toggles(who, &[(USE_CONFIG_ONLY, tr("Don't commit without an email"))], cx)
            .child(note(tr("If no email is set, git refuses to commit. Otherwise it would make one up from the name of this computer."), p))
            .child(separator(f))
            .child(row(tr("Signing key"), self.key_choice(false, p, cx), p))
            .children(self.key_problem(g.config.text(SIGNING_KEY)).map(|t| note_line(t.into(), p.readable_tint(p.modified)).pt(px(0.))))
            .child(note(tr("A signature shows that a commit really comes from you. GitHub and GitLab mark it as Verified once you have added the key to your account there."), p));
        let who = toggles(who, &[(COMMIT_SIGN, tr("Sign commits")), (TAG_SIGN, tr("Sign tags"))], cx).children(g.hint().map(|h| div().child(separator(f)).child(note(h, p))));

        let solved = g.config.on(REUSE_SOLVED);
        let before = git_config::shows_before(&g.config);
        let pull = picker("git-pull", &[tr("Ask"), "Merge", "Rebase"], choice(&g.config, PULL_REBASE, false), f, p, cx, |this, i, cx| this.write_git(PULL_REBASE, ["", "false", "true"][i], cx));
        let syncing = card(f)
            .child(row(tr("Default branch"), input(DEFAULT_BRANCH), p))
            .child(note(tr("The first branch of a new repository gets this name. If the field is empty, git-cowork uses main."), p))
            .child(separator(f))
            .child(row(tr("When pulling"), pull, p))
            .child(note(tr("What git does when both you and the server have new commits."), p))
            .child(separator(f))
            .child(row(
                tr("Remember how conflicts were solved"),
                switch_look(REUSE_SOLVED, solved, f, p).on_click(cx.listener(move |this, _, _, cx| {
                    // Staged as well: else a file without a conflict in it
                    // would still be listed as conflicted.
                    this.write_git(REUSE_STAGES, if solved { "" } else { "true" }, cx);
                    this.write_git(REUSE_SOLVED, if solved { "false" } else { "true" }, cx);
                })),
                p,
            ))
            .child(note(tr("If the same conflict comes up again, git solves it the way you did before. It still stops, so you can check the result."), p))
            .child(separator(f))
            .child(row(
                tr("Show the text before both changes in conflicts"),
                switch_look(CONFLICT_STYLE, before, f, p)
                    .on_click(cx.listener(move |this, _, _, cx| this.write_git(CONFLICT_STYLE, if before { "merge" } else { git_config::style_with_before() }, cx))),
                p,
            ))
            .child(note(tr("A conflict shows your text and the other one. With this setting, it also shows what was there before, so you can see what each side changed. It applies to new conflicts, also in your editor and the terminal."), p));

        let tools = card(f)
            .child(note(tr("git-cowork doesn't use these three settings itself. They apply when you run git in the terminal or in another program."), p))
            .child(separator(f))
            .child(row(tr("Editor"), self.git_choice(EDITOR, &g.found.editors, p, cx), p))
            .child(note(tr("Opens when git needs a text from you, such as a commit message."), p))
            .child(separator(f))
            .child(row(tr("Diff tool"), self.git_choice(DIFF_TOOL, &g.found.diff, p, cx), p))
            .child(note(tr("Shows the differences between two versions when you run git difftool."), p))
            .child(separator(f))
            .child(row(tr("Merge tool"), self.git_choice(MERGE_TOOL, &g.found.merge, p, cx), p))
            .child(note(tr("Helps you solve conflicts when you run git mergetool."), p))
            .when(g.looking, |d| d.child(separator(f)).child(note(tr("Looking for installed programs…"), p)));

        let focused = g.ignore.focus_handle(cx).is_focused(window);
        let same = if g.config.get(LINE_ENDINGS).is_some() { g.config.on(LINE_ENDINGS) } else { g.found.line_endings };
        let endings = switch_look(LINE_ENDINGS, same, f, p).on_click(cx.listener(move |this, _, _, cx| this.write_git(LINE_ENDINGS, if same { "false" } else { SAME_LINE_ENDINGS }, cx)));
        let files = card(f)
            .child(row(tr("Same line endings for everyone"), endings, p))
            .child(note(tr("Windows ends the lines of a file differently from macOS and Linux. A whole file can then show up as changed. With this setting, git stores all text files with the same line endings."), p))
            .child(separator(f))
            .child(row("Git LFS", self.lfs(p, cx), p))
            .child(note(tr("Stores large files separately, so that a repository stays small. Only repositories that use Git LFS are affected."), p)).children(g.ignore_file.as_ref().map(|(path, _)| {
            div()
                .flex()
                .flex_col()
                .child(separator(f))
                .child(div().px(px(10.)).pt(px(10.)).pb(px(6.)).child(text(tr("Ignored in every repository"), 13., p.text)))
                .child(div().px(px(10.)).child(task_panel::editor_box(focused, p).h(px(80.)).px(px(7.)).py(px(4.)).text_size(px(12.)).font_family(theme::MONO).child(Textarea::new(&g.ignore))))
                .child(note_line(trf("One pattern per line, as in a .gitignore. Saved in %@.", &[&shown_path(path)]), p.secondary))
        }));

        let mut page = vec![div().child(intro).children(error).child(section(tr("Name and signing"), who, p).pt(px(0.)))];
        page.push(section(tr("Branches and conflicts"), syncing, p));
        page.push(section(tr("Files"), files, p));
        page.push(section(tr("Exceptions"), self.exceptions_card(f, p, cx), p));
        page.push(section(tr("Only for the terminal"), tools, p));
        page.push(self.everything(f, p, cx));
        page
    }

    /// A field with the ones installed under ⌃⌄, like Settings › Apps.
    fn git_choice(&self, key: &'static str, names: &[String], p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some((_, state)) = self.git.fields.iter().find(|(k, _)| *k == key) else { return div() };
        let open = self.git.menu == Some(key);
        let frame = field_frame(p).h(px(24.)).pl(px(7.)).pr(px(2.)).text_size(px(13.)).text_color(p.text).child(div().flex_1().min_w_0().child(Input::new(state))).when(!names.is_empty(), |d| {
            d.child(
                div()
                    .id(SharedString::from(format!("suggest-{key}")))
                    .flex_none()
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .when(open, |d| d.bg(p.hover))
                    .child(icon("chevrons-up-down", 12., p.secondary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.git.menu = if this.git.menu == Some(key) { None } else { Some(key) };
                        cx.notify();
                    })),
            )
        });
        let current = self.git.config.text(key).to_string();
        div().w(px(260.)).relative().child(frame).when(open, |d| {
            let mut list = div().flex().flex_col().w(px(260.)).p(px(5.)).rounded(px(8.)).bg(p.menu).border_1().border_color(p.separator).shadow_lg().font_family(theme::FONT).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            for (i, name) in std::iter::once(&String::new()).chain(names).enumerate() {
                let (name, on) = (name.clone(), *name == current);
                list = list.child(
                    div()
                        .id(("git-pick", i))
                        .group("git-pick")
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
                        .child(div().flex_none().w(px(14.)).flex().justify_center().when(on, |d| d.child(icon("check", 11., p.text).group_hover("git-pick", |s| s.text_color(white(1., 1.))))))
                        .child(if name.is_empty() { tr("None").to_string() } else { name.clone() })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.git.menu = None;
                            if let Some((_, st)) = this.git.fields.iter().find(|(k, _)| *k == key) {
                                st.clone().update(cx, |s, cx| s.set_value(&name, window, cx));
                            }
                            this.save_git_text(key, name.clone(), cx);
                            cx.notify();
                        })),
                );
            }
            d.child(deferred(div().absolute().top(px(28.)).left_0().child(list)).with_priority(2))
        })
    }

    /// Why git can't sign with this key, if so.
    fn key_problem(&self, value: &str) -> Option<&'static str> {
        let keys = self.git.keys.as_ref().filter(|_| !value.trim().is_empty())?;
        match signing::find(keys, value) {
            None => Some(tr("This key isn't on this computer, so git can't sign with it.")),
            Some(k) if !k.usable => Some(tr("This key has expired or can't sign. Choose another one.")),
            Some(_) => None,
        }
    }

    /// The signing key, picked by whose it is: on the page, or in the
    /// exception sheet, where it is saved with the rest.
    fn key_choice(&self, sheet: bool, p: &Palette, cx: &mut Context<Self>) -> Div {
        let g = &self.git;
        let id = if sheet { SHEET_KEY } else { SIGNING_KEY };
        let state = if sheet { g.sheet.as_ref().map(|s| &s.fields[2].1) } else { g.fields.iter().find(|(k, _)| *k == SIGNING_KEY).map(|(_, st)| st) };
        let Some(state) = state.cloned() else { return div() };
        let current = state.read(cx).value().trim().to_string();
        let keys = g.keys.as_deref().unwrap_or_default();
        let none = if sheet { tr("As usual") } else { tr("Automatic") };
        let (open, typing) = (g.menu == Some(id), g.typing == Some(id));
        let shown = match signing::find(keys, &current) {
            _ if current.is_empty() => none.to_string(),
            Some(k) => k.name.clone(),
            None => short(&current),
        };
        let toggle = cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.git.menu = if this.git.menu == Some(id) { None } else { Some(id) };
            cx.notify();
        });
        let arrows = div().flex_none().size(px(20.)).flex().items_center().justify_center().rounded(px(4.)).when(open, |d| d.bg(p.hover)).child(icon("chevrons-up-down", 12., p.secondary));
        let frame = field_frame(p).h(px(24.)).pl(px(7.)).pr(px(2.)).text_size(px(13.)).text_color(p.text);
        let frame = if typing {
            frame.child(div().flex_1().min_w_0().child(Input::new(&state))).child(arrows.id(id).cursor_pointer().hover(|s| s.bg(p.hover)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(toggle)).into_any_element()
        } else {
            frame
                .id(id)
                .cursor_pointer()
                .child(div().flex_1().min_w_0().child(text(shown, 13., if current.is_empty() { p.secondary } else { p.text }).truncate()))
                .child(arrows)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(toggle)
                .into_any_element()
        };
        let whole = div().w(px(260.)).relative().child(frame);
        if !open {
            return whole;
        }
        let mut list = div().flex().flex_col().w(px(340.)).p(px(5.)).rounded(px(8.)).bg(p.menu).border_1().border_color(p.separator).shadow_lg().font_family(theme::FONT).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let item = |i: usize, name: String, sub: Option<String>, on: bool| {
            let bright = |s: StyleRefinement| s.text_color(white(1., 1.));
            div()
                .id(("key-pick", i))
                .group("key-pick")
                .flex()
                .items_center()
                .gap(px(4.))
                .py(px(3.))
                .pl(px(4.))
                .pr(px(10.))
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|s| s.bg(p.accent))
                .child(div().flex_none().w(px(14.)).flex().justify_center().when(on, |d| d.child(icon("check", 11., p.text).group_hover("key-pick", bright))))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(text(name, 13., p.text).truncate().group_hover("key-pick", bright))
                        .children(sub.map(|s| text(s, 11., p.secondary).truncate().group_hover("key-pick", bright))),
                )
        };
        let picks = |row: Stateful<Div>, value: String, cx: &mut Context<Self>| {
            let state = state.clone();
            row.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                (this.git.menu, this.git.typing) = (None, None);
                state.update(cx, |s, cx| s.set_value(&value, window, cx));
                if !sheet {
                    this.save_git_text(SIGNING_KEY, value.clone(), cx);
                }
                cx.notify();
            }))
        };
        let first = (!sheet).then(|| tr("The GPG key with your email").to_string());
        list = list.child(picks(item(0, none.to_string(), first, current.is_empty()), String::new(), cx));
        let chosen = signing::find(keys, &current).map(|k| k.value.clone());
        for (i, k) in keys.iter().enumerate().filter(|(_, k)| k.usable || chosen.as_ref() == Some(&k.value)) {
            let on = chosen.as_ref() == Some(&k.value);
            let sub = match (k.kind, k.expires) {
                (Kind::Gpg, Some(t)) => trf("GPG key %@, valid until %@", &[&k.detail, &task_panel::day_unix(t)]),
                (Kind::Gpg, None) => trf("GPG key %@", &[&k.detail]),
                (Kind::Ssh, _) if k.detail.is_empty() => tr("SSH key").to_string(),
                (Kind::Ssh, _) => trf("SSH key %@", &[&k.detail]),
            };
            // The one chosen stays written as it is.
            let value = if on { current.clone() } else { k.value.clone() };
            list = list.child(picks(item(i + 1, k.name.clone(), Some(sub), on), value, cx));
        }
        if !keys.iter().any(|k| k.usable) {
            let none = if g.keys.is_none() { tr("Looking for keys…") } else { tr("No key for signing was found on this computer.") };
            list = list.child(div().pl(px(22.)).pr(px(10.)).py(px(4.)).child(text(none, 11., p.secondary)));
        }
        list = list.child(div().mx(px(10.)).my(px(4.)).h(px(1.)).bg(p.separator)).child(item(keys.len() + 1, tr("Other…").into(), None, false).on_click({
            let state = state.clone();
            cx.listener(move |this, _: &ClickEvent, window, cx| {
                (this.git.menu, this.git.typing) = (None, Some(id));
                state.update(cx, |s, cx| s.focus(window, cx));
                cx.notify();
            })
        }));
        whole.child(deferred(div().absolute().top(px(28.)).right_0().child(list)).with_priority(2))
    }

    /// Git LFS: set up, or a button for the next step.
    fn lfs(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let g = &self.git;
        let right = div().flex().items_center().gap(px(10.));
        if g.config.get(LFS).is_some() {
            right.child(icon("check", 13., p.added)).child(text(tr("Set up"), 13., p.secondary))
        } else if g.looking {
            right.child(text("…", 13., p.secondary))
        } else if g.found.lfs {
            let ready = !g.setting_up;
            right.child(text(tr("Installed, not set up"), 13., p.secondary)).child(push_button("lfs-set-up", tr("Set Up"), false, ready, p).when(ready, |d| {
                d.on_click(cx.listener(|this, _, _, cx| {
                    this.git.setting_up = true;
                    let run = cx.background_executor().spawn(async {
                        let mut c = git_cowork_core::run::program("git");
                        c.args(["lfs", "install", "--skip-repo"]).stdin(std::process::Stdio::null());
                        if let Some(home) = git_cowork_core::dirs::home() {
                            c.current_dir(home);
                        }
                        match c.output() {
                            Ok(o) if o.status.success() => Ok(()),
                            Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_string()),
                            Err(e) => Err(e.to_string()),
                        }
                    });
                    this.after(run, |this, _| this.git.setting_up = false, cx);
                }))
            }))
        } else {
            right.child(text(tr("Not installed"), 13., p.secondary)).child(push_button("lfs-get", tr("Get It…"), false, true, p).on_click(|_, _, _| {
                let _ = crate::external::open("https://git-lfs.com");
            }))
        }
    }

    fn exceptions_card(&self, f: &Form, p: &Palette, cx: &mut Context<Self>) -> Div {
        let g = &self.git;
        let mut card = card(f).children(g.kept.clone().map(|k| note_line(k, p.readable_tint(p.modified))));
        for (i, e) in g.exceptions.iter().enumerate().filter(|(_, e)| e.who != Who::Always) {
            let mark = match &e.who {
                Who::Workspace(id) => div().size(px(10.)).rounded_full().bg(theme::tab_group(g.workspaces.get(id).map(|(_, c)| *c).unwrap_or_default())).into_any_element(),
                Who::Server(_) => icon("server", 14., p.secondary).into_any_element(),
                _ => icon("git-branch", 14., p.secondary).into_any_element(),
            };
            let sub = match &e.error {
                Some(e) => e.clone(),
                None if !e.editable() => trf("Your own rule in %@. git-cowork doesn't change it.", &[&shown_path(&e.file)]),
                None => summary(&e.values),
            };
            let button = if e.editable() {
                push_button(("exception-edit", i), tr("Edit…"), false, true, p).on_click(cx.listener(move |this, _, window, cx| this.open_exception(Some(i), window, cx)))
            } else {
                let file = e.file.clone();
                push_button(("exception-edit", i), tr("Open in Editor"), false, file.exists(), p).on_click(cx.listener(move |this, _, _, cx| {
                    this.git.error = crate::external::open_text_file(&file).err();
                    cx.notify();
                }))
            };
            card = card
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(10.))
                        .py(px(8.))
                        .child(div().flex_none().w(px(16.)).flex().justify_center().child(mark))
                        .child(div().flex().flex_col().flex_1().min_w_0().gap(px(2.)).child(text(g.title(&e.who), 13., p.text).truncate()).child(text(sub, 11., if e.error.is_some() { p.deleted } else { p.secondary }).truncate()))
                        .child(button.flex_none()),
                )
                .child(separator(f));
        }
        card.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(10.))
                .py(px(8.))
                .child(div().flex_1().min_w_0().child(text(tr("Different settings for one server or one workspace. They replace the general settings there."), 11., p.secondary).line_height(px(14.))))
                .child(push_button("exception-add", tr("Add Exception…"), false, true, p).flex_none().on_click(cx.listener(|this, _, window, cx| this.open_exception(None, window, cx)))),
        )
    }

    /// Every entry of the config and of the files it reads, closed at first.
    fn everything(&self, f: &Form, p: &Palette, cx: &mut Context<Self>) -> Div {
        let g = &self.git;
        let open = g.everything;
        let title = div()
            .id("git-everything")
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .cursor_pointer()
            .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., p.secondary))
            .child(text(tr("Everything in your git config"), 13., p.text).font_weight(FontWeight::SEMIBOLD))
            .on_click(cx.listener(|this, _, _, cx| {
                this.git.everything = !this.git.everything;
                cx.notify();
            }));
        let whole = div().flex().flex_col().gap(px(8.)).pt(px(30.)).child(title);
        if !open {
            return whole;
        }
        let includes = |key: &str| {
            let key = key.to_ascii_lowercase();
            key.ends_with(".path") && (key.starts_with("includeif.") || key == "include.path")
        };
        let block = |i: usize, title: String, file: PathBuf, config: &git_config::Config, cx: &mut Context<Self>| {
            let lines = config.entries.iter().filter(|e| !includes(&e.key)).map(|e| {
                let line = match &e.value {
                    Some(v) => format!("{} = {}", e.key, v.replace('\n', "⏎")),
                    None => e.key.clone(),
                };
                div().text_size(px(11.)).line_height(px(16.)).text_color(p.secondary).font_family(theme::MONO).whitespace_nowrap().truncate().child(line)
            });
            let (shown, there) = (shown_path(&file), file.exists());
            div()
                .flex()
                .flex_col()
                .px(px(10.))
                .py(px(8.))
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(div().flex().flex_col().flex_1().min_w_0().child(text(title, 13., p.text).truncate()).child(text(shown, 11., p.tertiary).truncate()))
                        .when(there, |d| {
                            d.child(push_button(("git-file-open", i), tr("Open in Editor"), false, true, p).flex_none().on_click(cx.listener(move |this, _, _, cx| {
                                this.git.error = crate::external::open_text_file(&file).err();
                                cx.notify();
                            })))
                        }),
                )
                .children(lines)
        };
        let mut card = card(f);
        if let Some(path) = git_config::global_path() {
            card = card.child(block(0, tr("Every repository").into(), path, &g.config, cx));
        }
        for (i, e) in g.exceptions.iter().enumerate() {
            card = card.child(separator(f)).child(block(i + 1, g.title(&e.who), e.file.clone(), &e.values, cx));
        }
        whole.child(card)
    }

    // ------------------------------------------------------------ changes

    fn look_for_tools(&mut self, cx: &mut Context<Self>) {
        static KNOWN: std::sync::Mutex<Option<Found>> = std::sync::Mutex::new(None);
        if self.git.looking || !self.git.found.editors.is_empty() || !self.git.found.diff.is_empty() {
            return;
        }
        if let Some(found) = KNOWN.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            self.git.found = found;
            return;
        }
        self.git.looking = true;
        cx.spawn(async move |this, cx| {
            let run = cx.background_executor();
            let (diff, merge) = (run.spawn(async { git_config::tools("difftool") }), run.spawn(async { git_config::tools("mergetool") }));
            let lfs = run.spawn(async { git_cowork_core::run::program("git").args(["lfs", "version"]).output().is_ok_and(|o| o.status.success()) });
            let editors = GIT_EDITORS.iter().filter(|(program, _)| which(program).is_some()).map(|(_, command)| command.to_string()).collect();
            let line_endings = run.spawn(async { git_config::same_line_endings(&Default::default()) });
            let found = Found { editors, lfs: lfs.await, diff: diff.await, merge: merge.await, line_endings: line_endings.await };
            *KNOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(found.clone());
            this.update(cx, |this, cx| {
                (this.git.found, this.git.looking) = (found, false);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The keys on this computer, anew whenever the page is shown: one may
    /// have been made meanwhile.
    fn look_for_keys(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.git.asking_keys, true) {
            return;
        }
        let config = self.git.config.clone();
        cx.spawn(async move |this, cx| {
            let keys = cx.background_executor().spawn(async move { [signing::gpg_keys(&config), crate::ssh_keys::for_signing()].concat() }).await;
            this.update(cx, |this, cx| {
                (this.git.keys, this.git.asking_keys) = (Some(keys), false);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Waits for a change, then shows what git has now.
    fn after(&mut self, run: Task<Result<(), String>>, then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = run.await;
            this.update(cx, |this, cx| {
                this.after_git_write(result, cx);
                then(this, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Changes a general setting; "" takes it out.
    fn write_git(&mut self, key: &'static str, value: &str, cx: &mut Context<Self>) {
        let mut result = with_exceptions(|place, _| exceptions::write_general(place, key, value));
        // git has to know what kind of key it is. X.509 is set by hand.
        if key == SIGNING_KEY && result.is_ok() {
            let (now, is) = (self.git.config.text(SIGNING_FORMAT).to_string(), git_config::signing_format(value));
            if is != now && (is == "ssh" || now == "ssh") {
                result = with_exceptions(|place, _| exceptions::write_general(place, SIGNING_FORMAT, if is == "ssh" { is } else { "" }));
            }
        }
        self.after_git_write(result, cx);
    }

    /// A text field: saved when it differs from the file.
    fn save_git_text(&mut self, key: &'static str, value: String, cx: &mut Context<Self>) {
        if self.git.config.text(key) != value {
            self.write_git(key, &value, cx);
        }
    }

    /// Saves the text fields that changed.
    pub(super) fn save_git_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed: Vec<(&'static str, String)> = self.git.fields.iter().map(|(k, st)| (*k, st.read(cx).value().trim().to_string())).collect();
        for (key, value) in typed {
            self.save_git_text(key, value, cx);
        }
        self.save_ignore(window, cx);
    }

    fn save_ignore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, read)) = self.git.ignore_file.clone() else { return };
        let mut typed = self.git.ignore.read(cx).value().to_string();
        if typed == read {
            return;
        }
        if !typed.is_empty() && !typed.ends_with('\n') {
            typed.push('\n');
        }
        let now = std::fs::read_to_string(&path).unwrap_or_default();
        if now != read {
            // Someone else wrote there: theirs, and what is only here.
            let more: Vec<&str> = typed.lines().filter(|l| !now.lines().any(|n| n == *l)).collect();
            typed = format!("{}{}\n", if now.is_empty() || now.ends_with('\n') { now.clone() } else { format!("{now}\n") }, more.join("\n")).trim_start_matches('\n').to_string();
            self.git.ignore.update(cx, |s, cx| s.set_value(&typed, window, cx));
        }
        let saved = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, &typed));
        match saved {
            Ok(()) => self.git.ignore_file = Some((path, typed)),
            Err(e) => self.git.error = Some(format!("{}: {e}", shown_path(&path))),
        }
        cx.notify();
    }

    /// Reads everything again after a write, so the page shows what git has.
    fn after_git_write(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.git.error = result.err();
        match git_config::read(Scope::Global) {
            Ok(c) => self.git.config = c,
            Err(e) => self.git.error = Some(e),
        }
        match exceptions::read(&exceptions::Place::user()) {
            Ok(list) => self.git.exceptions = list,
            Err(e) => self.git.error = Some(e),
        }
        self.git.workspaces = names();
        cx.notify();
    }

    /// The page is shown: a workspace or the terminal may have changed
    /// things since.
    pub(super) fn reread_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.after_git_write(Ok(()), cx);
        for (key, st) in self.git.fields.clone() {
            let v = self.git.config.text(key).to_string();
            if st.read(cx).value() != v {
                st.update(cx, |s, cx| s.set_value(&v, window, cx));
            }
        }
        self.git.typing = None;
        self.look_for_keys(cx);
        self.git.ignore_file = read_ignore(&self.git.config);
        let text = self.git.ignore_file.as_ref().map(|(_, t)| t.clone()).unwrap_or_default();
        if self.git.ignore.read(cx).value() != text {
            self.git.ignore.update(cx, |s, cx| s.set_value(&text, window, cx));
        }
    }

    // ------------------------------------------------------------ the sheet

    /// Opens one of the page's exceptions, or an empty one.
    pub(super) fn open_exception(&mut self, which: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.save_git_fields(window, cx);
        self.git.typing = None;
        let old = which.and_then(|i| self.git.exceptions.get(i).cloned());
        let values = old.as_ref().map(|e| e.values.clone()).unwrap_or_default();
        let fields = [NAME, EMAIL, SIGNING_KEY].map(|key| {
            let above = self.git.config.text(key);
            let hint = if above.is_empty() { tr("As usual").to_string() } else { trf("As usual: %@", &[&short(above)]) };
            (key, cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(values.text(key).to_string())))
        });
        let host = cx.new(|cx| InputState::new(window, cx).placeholder("git.example.com"));
        let subs = fields
            .iter()
            .map(|(_, st)| st)
            .chain([&host])
            .map(|st| {
                cx.subscribe_in(st, window, |this, _, e: &InputEvent, _, cx| match e {
                    InputEvent::PressEnter { .. } => this.save_exception(cx),
                    _ => cx.notify(),
                })
            })
            .collect();
        let first = if old.is_some() { fields[0].1.clone() } else { host.clone() };
        first.update(cx, |s, cx| s.focus(window, cx));
        let (sign, pull) = (choice(&values, COMMIT_SIGN, true), choice(&values, PULL_REBASE, false));
        self.git.sheet = Some(ExceptionSheet { old, for_workspace: false, workspace: None, host, fields, sign, pull, removing: false, working: false, error: None, _subs: subs });
        cx.notify();
    }

    /// Who the open sheet is about; None while that isn't said.
    fn exception_for(&self, cx: &App) -> Option<Who> {
        let s = self.git.sheet.as_ref()?;
        match &s.old {
            Some(e) => Some(e.who.clone()),
            None if s.for_workspace => s.workspace.clone().map(Who::Workspace),
            // The port is the web page's; the exception is for the server.
            None => HostAccount::normalize_host(&s.host.read(cx).value()).map(|h| Who::Server(h.split(':').next().unwrap_or(&h).to_string())),
        }
    }

    fn save_exception(&mut self, cx: &mut Context<Self>) {
        let Some(who) = self.exception_for(cx) else { return };
        let general = self.git.config.text(SIGNING_FORMAT).to_string();
        let Some(s) = self.git.sheet.as_mut().filter(|s| !s.working && !s.removing) else { return };
        let before = s.old.as_ref().map(|e| e.values.clone()).unwrap_or_default();
        let mut changes: Vec<(String, String)> = s.fields.iter().map(|(key, st)| (key.to_string(), st.read(cx).value().trim().to_string())).filter(|(key, v)| before.text(key) != v).collect();
        if let Some((_, key)) = changes.iter().find(|(k, _)| k == SIGNING_KEY) {
            let is = git_config::signing_format(key);
            let same = key.is_empty() || is == if general.is_empty() { "openpgp" } else { &general };
            changes.push((SIGNING_FORMAT.into(), if same { String::new() } else { is.into() }));
        }
        if s.sign != choice(&before, COMMIT_SIGN, true) {
            let v = ["", "true", "false"][s.sign];
            changes.extend([(COMMIT_SIGN.into(), v.into()), (TAG_SIGN.into(), v.into())]);
        }
        if s.pull != choice(&before, PULL_REBASE, false) {
            changes.push((PULL_REBASE.into(), ["", "false", "true"][s.pull].into()));
        }
        (s.working, s.error) = (true, None);
        let workspace = if let Who::Workspace(id) = &who { Some(id.clone()) } else { None };
        let run = cx.background_executor().spawn(async move { with_exceptions(|place, all| exceptions::save(place, &who, &changes, all)) });
        self.close_exception_after(run, workspace, cx);
    }

    /// Repositories with values of their own, which come first there: better
    /// said than wondered at.
    fn name_kept(&mut self, id: String, cx: &mut Context<Self>) {
        let own = cx.background_executor().spawn(async move {
            let repos = ws::load().into_iter().find(|w| w.id == id).map(|w| w.repos).unwrap_or_default();
            git_cowork_core::identity::keep_their_own(&exceptions::Place::user(), &id, &repos)
        });
        cx.spawn(async move |this, cx| {
            let own = own.await;
            this.update(cx, |this, cx| {
                this.git.kept = super::super::dashboard::kept_note(&own);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn remove_exception(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.git.sheet.as_mut().filter(|s| !s.working) else { return };
        let Some(e) = s.old.clone() else { return };
        (s.working, s.error) = (true, None);
        let run = cx.background_executor().spawn(async move { with_exceptions(|place, all| exceptions::remove(place, &e, all)) });
        self.close_exception_after(run, None, cx);
    }

    /// The sheet closes when it worked, else it says what went wrong.
    fn close_exception_after(&mut self, run: Task<Result<(), String>>, workspace: Option<String>, cx: &mut Context<Self>) {
        self.git.kept = None;
        self.after(
            run,
            |this, cx| match (this.git.error.take(), this.git.sheet.as_mut()) {
                (Some(e), Some(s)) => (s.working, s.removing, s.error) = (false, false, Some(e)),
                (e, _) => {
                    (this.git.error, this.git.sheet) = (e, None);
                    if let Some(id) = workspace {
                        this.name_kept(id, cx);
                    }
                }
            },
            cx,
        );
    }

    pub(super) fn exception_sheet_view(&self, f: &Form, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.git.sheet.as_ref()?;
        let who = self.exception_for(cx);
        let small = |t: String| text(t, 11., p.secondary).line_height(px(14.));
        let line = |label: &'static str, control: AnyElement| div().flex().items_center().gap(px(12.)).child(text(label, 13., p.text).flex_1()).child(div().w(px(260.)).flex_none().child(control));
        let mut body = div().flex().flex_col().gap(px(10.));
        let title = match &s.old {
            Some(e) => trf("Exception for %@", &[&self.git.title(&e.who)]),
            None => tr("Add Exception").to_string(),
        };
        if s.old.is_none() {
            let taken = |who: Who| self.git.exceptions.iter().any(|e| e.who == who && e.editable());
            body = body.child(picker("exception-kind", &[tr("Server"), tr("Workspace")], s.for_workspace as usize, f, p, cx, |this, i, _| {
                if let Some(s) = this.git.sheet.as_mut() {
                    s.for_workspace = i == 1;
                }
            }).w_full());
            // Those known here, without one yet.
            let offered: Vec<(String, String, Option<Color>)> = if s.for_workspace {
                let mut all: Vec<_> = self.git.workspaces.iter().filter(|(id, _)| !taken(Who::Workspace((*id).clone()))).map(|(id, (name, color))| (id.clone(), name.clone(), Some(*color))).collect();
                all.sort_by(|a, b| ws::cmp_names(&a.1, &b.1));
                all
            } else {
                let mut hosts: Vec<String> = accounts::all().into_iter().map(|a| a.host.split(':').next().unwrap_or(&a.host).to_string()).chain(["github.com".into(), "gitlab.com".into()]).collect();
                let mut seen = std::collections::HashSet::new();
                hosts.retain(|h| seen.insert(h.clone()) && !taken(Who::Server(h.clone())));
                hosts.into_iter().map(|h| (h.clone(), h, None)).collect()
            };
            if !s.for_workspace {
                body = body.child(field(&s.host, p));
            } else if offered.is_empty() {
                body = body.child(small(tr("Every workspace has one already, or there is none yet.").into()));
            }
            let mut pills = div().flex().flex_wrap().gap(px(6.));
            for (i, (id, name, color)) in offered.into_iter().enumerate() {
                let on = match &who {
                    Some(Who::Workspace(w)) => *w == id,
                    Some(Who::Server(h)) => *h == id,
                    _ => false,
                };
                pills = pills.child(
                    div()
                        .id(("exception-for", i))
                        .h(px(22.))
                        .px(px(9.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(if on { p.accent } else { p.separator })
                        .when(on, |d| d.bg(theme::alpha(p.accent, 0.12)))
                        .cursor_pointer()
                        .children(color.map(|c| div().size(px(8.)).rounded_full().bg(theme::tab_group(c))))
                        .child(text(name, 12., p.text))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let Some(s) = this.git.sheet.as_mut() else { return };
                            if s.for_workspace {
                                s.workspace = Some(id.clone());
                            } else {
                                s.host.clone().update(cx, |h, cx| h.set_value(&id, window, cx));
                            }
                            cx.notify();
                        })),
                );
            }
            body = body.child(pills);
            if let Some(who) = who.clone().filter(|w| taken(w.clone())) {
                body = body.child(text(trf("There is one for %@ already. What you fill in here changes it.", &[&self.git.title(&who)]), 11., p.modified).line_height(px(14.)));
            }
        }
        let [name, email, key] = &s.fields;
        body = body
            .child(line(tr("Name"), field(&name.1, p).into_any_element()))
            .child(line(tr("Email"), field(&email.1, p).into_any_element()))
            .child(line(tr("Signing key"), self.key_choice(true, p, cx).into_any_element()))
            .children(self.key_problem(&key.1.read(cx).value()).map(|t| text(t, 11., p.readable_tint(p.modified)).line_height(px(14.))))
            .child(line(
                tr("Sign commits and tags"),
                picker("exception-sign", &[tr("As usual"), tr("On"), tr("Off")], s.sign, f, p, cx, |this, i, _| {
                    if let Some(s) = this.git.sheet.as_mut() {
                        s.sign = i;
                    }
                })
                .into_any_element(),
            ))
            .child(line(
                tr("When pulling"),
                picker("exception-pull", &[tr("As usual"), "Merge", "Rebase"], s.pull, f, p, cx, |this, i, _| {
                    if let Some(s) = this.git.sheet.as_mut() {
                        s.pull = i;
                    }
                })
                .into_any_element(),
            ))
            .child(small(match &s.old {
                Some(e) if !e.own => trf("Fields left empty use the general settings. This is your own rule from %@, and changes are saved there.", &[&shown_path(&e.file)]),
                _ => tr("Fields left empty use the general settings.").into(),
            }));
        if s.removing {
            let own = s.old.as_ref().is_none_or(|e| e.own);
            let file = s.old.as_ref().map(|e| shown_path(&e.file)).unwrap_or_default();
            body = div().child(text(if own { tr("The general settings apply there again.").to_string() } else { trf("The general settings apply there again. The file %@ is kept, but git no longer reads it.", &[&file]) }, 13., p.text).line_height(px(17.)));
        }
        let (ready, free) = (who.is_some() && !s.working, !s.working);
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(s.old.is_some() && !s.removing, |d| {
                d.child(push_button("exception-remove", tr("Remove…"), false, free, p).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(s) = this.git.sheet.as_mut() {
                        s.removing = true;
                    }
                    cx.notify();
                })))
            })
            .child(div().flex_1())
            .child(push_button("exception-cancel", if s.removing { tr("Back") } else { tr("Cancel") }, false, free, p).on_click(cx.listener(|this, _, _, cx| {
                this.leave_exception();
                cx.notify();
            })))
            .child(if s.removing {
                push_button("exception-remove-now", tr("Remove"), true, free, p).on_click(cx.listener(|this, _, _, cx| this.remove_exception(cx)))
            } else {
                push_button("exception-save", tr("Save"), true, ready, p).when(ready, |d| d.on_click(cx.listener(|this, _, _, cx| this.save_exception(cx))))
            });
        let card = div()
            .id("exception-card")
            .w(px(450.))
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
            .child(text(if s.removing { tr("Remove the exception?").to_string() } else { title }, 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(body)
            .children(s.error.clone().map(|e| text(e, 11., p.deleted).line_height(px(14.))))
            .child(buttons);
        Some(
            div()
                .id("exception-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .items_center()
                .bg(theme::alpha(theme::rgb(0., 0., 0.), 0.15))
                // A click beside the list of keys closes it.
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if this.git.close_menu() {
                        cx.notify();
                    }
                }))
                .child(card)
                .into_any_element(),
        )
    }

    /// Cancel, Back and Esc. Whether there was a sheet.
    pub(super) fn leave_exception(&mut self) -> bool {
        match self.git.sheet.as_mut() {
            None => false,
            Some(s) if s.removing && !s.working => {
                s.removing = false;
                true
            }
            Some(_) => {
                self.git.sheet = None;
                true
            }
        }
    }
}
