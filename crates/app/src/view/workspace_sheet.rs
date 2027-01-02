//! New Workspace… and Edit Workspace… (this app's own): name, color, and
//! what its repositories commit as and sign in with (core::identity). That
//! is an exception in the user's git config, the same one Settings › Git
//! shows. Where a repository has values of its own, which would beat it, the
//! sheet asks what to do with them.

use git_cowork_core::i18n::{tr, trf};

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::exceptions::{self, Place, Who};
use git_cowork_core::git_config::{Config, EMAIL, NAME};
use git_cowork_core::tab_groups::Color;
use git_cowork_core::workspace::{self as ws, Workspace};
use git_cowork_core::{dirs, identity};

use super::sheets::{field, push_button};
use super::workspace::with_exceptions;
use super::{icon, text};
use crate::theme::{self, Palette, alpha};

pub enum WorkspaceEvent {
    Saved,
    Cancel,
}

pub struct WorkspaceSheet {
    force_dark: Option<bool>,
    /// As it was when the sheet opened; for a new one with only its repositories.
    old: Workspace,
    is_new: bool,
    name: Entity<InputState>,
    user_name: Entity<InputState>,
    user_email: Entity<InputState>,
    color: Color,
    accounts: Vec<String>,
    /// What is set for it in the git config, as it was when the sheet opened.
    before: Config,
    /// Asking what to do with the repositories that have values of their own.
    confirm: Option<Vec<String>>,
    working: bool,
    error: Option<String>,
    focus: FocusHandle,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for WorkspaceSheet {}

/// Servers with several accounts, and theirs as "user@host".
fn choices(all: &[git_cowork_core::host::HostAccount]) -> Vec<(String, Vec<(String, String)>)> {
    let mut out: Vec<(String, Vec<(String, String)>)> = vec![];
    for a in all {
        let one = (a.id(), a.username.clone());
        match out.iter_mut().find(|(h, _)| *h == a.host) {
            Some((_, list)) => list.push(one),
            None => out.push((a.host.clone(), vec![one])),
        }
    }
    out.retain(|(_, list)| list.len() > 1);
    out
}

fn on_host(id: &str, host: &str) -> bool {
    id.rsplit_once('@').is_some_and(|(_, h)| h == host)
}

impl WorkspaceSheet {
    /// `id`: the workspace to edit; None: a new one with `repos` in it.
    pub fn new(id: Option<String>, repos: Vec<String>, force_dark: Option<bool>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let all = ws::load();
        let saved = id.and_then(|id| all.iter().find(|w| w.id == id).cloned());
        let is_new = saved.is_none();
        let old = saved.unwrap_or_else(|| {
            let color = Color::NEW.into_iter().find(|c| !all.iter().any(|w| w.color == *c)).unwrap_or_default();
            Workspace { color, ..Workspace::new("", &repos) }
        });
        let mut input = |placeholder: &str, value: &str| {
            let (placeholder, value) = (placeholder.to_string(), value.to_string());
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value))
        };
        let name = input(tr("Workspace name"), &old.name);
        let before = exceptions::of_workspace(&Place::user(), &old.id);
        let user_name = input(tr("As in your git config"), before.text(NAME));
        let user_email = input(tr("As in your git config"), before.text(EMAIL));
        let subs = [&name, &user_name, &user_email]
            .map(|i| {
                cx.subscribe_in(i, window, |this, _, e: &InputEvent, window, cx| match e {
                    InputEvent::PressEnter { .. } => this.save(window, cx),
                    _ => cx.notify(),
                })
            })
            .into();
        name.update(cx, |s, cx| s.focus(window, cx));
        let (color, accounts) = (old.color, identity::accounts(&before));
        Self { force_dark, old, is_new, name, user_name, user_email, color, accounts, before, confirm: None, working: false, error: None, focus: cx.focus_handle(), _task: None, _subs: subs }
    }

    fn edited(&self, cx: &App) -> Workspace {
        let value = |i: &Entity<InputState>| i.read(cx).value().trim().to_string();
        Workspace { name: value(&self.name), color: self.color, ..self.old.clone() }
    }

    fn wanted(&self, cx: &App) -> Vec<(String, String)> {
        let value = |i: &Entity<InputState>| i.read(cx).value().trim().to_string();
        identity::wanted(&value(&self.user_name), &value(&self.user_email), &self.accounts)
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let new = self.edited(cx);
        if new.name.is_empty() || self.working || self.confirm.is_some() {
            return;
        }
        let wanted = self.wanted(cx);
        // Another name or color is no reason to ask. Saving it unchanged is:
        // that is how to get at repositories that kept their own.
        let same = identity::changes(&self.before, wanted.clone()).iter().all(|(k, v)| self.before.text(k) == v);
        let only_looks = same && (new.name != self.old.name || new.color != self.old.color);
        if wanted.is_empty() || new.repos.is_empty() || only_looks {
            self.write(false, cx);
            return;
        }
        self.working = true;
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let own = cx.background_executor().spawn(async move { new.repos.into_iter().filter(|r| !identity::conflicts(r, &wanted).is_empty()).collect::<Vec<_>>() }).await;
            this.update_in(cx, |this, window, cx| {
                this.working = false;
                if own.is_empty() {
                    this.write(false, cx);
                    return;
                }
                this.confirm = Some(own);
                window.focus(&this.focus, cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Saves the workspace and what it sets in the git config; `clear`: and
    /// takes out what its repositories have of their own instead.
    fn write(&mut self, clear: bool, cx: &mut Context<Self>) {
        let (new, wanted) = (self.edited(cx), self.wanted(cx));
        let (is_new, who, repos) = (self.is_new, Who::Workspace(new.id.clone()), new.repos.clone());
        let changes = identity::changes(&self.before, wanted.clone());
        let saved = ws::update(|all| match all.iter_mut().find(|w| w.id == new.id) {
            // Only what this sheet edits: the rest may have changed meanwhile.
            Some(w) => (w.name, w.color) = (new.name, new.color),
            None if is_new => all.push(new),
            None => {}
        });
        if let Err(e) = saved {
            self.confirm = None;
            self.error = Some(trf("Couldn't save the workspace: %@", &[&e]));
            cx.notify();
            return;
        }
        self.working = true;
        self._task = Some(cx.spawn(async move |this, cx| {
            let failed = cx
                .background_executor()
                .spawn(async move {
                    let set = with_exceptions(|place, all| exceptions::save(place, &who, &changes, all));
                    let own = repos.iter().filter(|_| clear).filter_map(|r| identity::clear(r, &wanted).err().map(|e| format!("{}: {}", dirs::tilde(r), e.message.trim())));
                    set.err().into_iter().chain(own).collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, cx| {
                this.working = false;
                if failed.is_empty() {
                    cx.emit(WorkspaceEvent::Saved);
                } else {
                    // Saved as it is now: trying again only does the rest.
                    this.is_new = false;
                    this.confirm = None;
                    this.error = Some(trf("The workspace is saved, but the git config couldn't be changed:\n%@", &[&failed.join("\n")]));
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.confirm.is_some() && !self.working {
            self.confirm = None;
            cx.notify();
        } else if !self.working {
            cx.emit(WorkspaceEvent::Cancel);
        }
    }

    fn form(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let label = |t: &'static str| text(t, 11., p.secondary).font_weight(FontWeight::MEDIUM);
        let group = |t: &'static str, body: AnyElement| div().flex().flex_col().gap(px(5.)).child(label(t)).child(body);
        let mut swatches = div().flex().gap(px(6.));
        for (i, c) in Color::ALL.into_iter().enumerate() {
            swatches = swatches.child(
                div()
                    .id(("workspace-color", i))
                    .size(px(18.))
                    .rounded_full()
                    .bg(theme::tab_group(c))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .tooltip(super::help::help_in_sheet(super::tabs::color_title(c).to_string(), p.dark))
                    .when(self.color == c, |d| d.child(icon("check", 10., theme::tab_group_text(c))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.color = c;
                        cx.notify();
                    })),
            );
        }
        let mut body = div().flex().flex_col().gap(px(12.)).child(field(&self.name, p)).child(group(tr("Color"), swatches.into_any_element())).child(
            div()
                .flex()
                .gap(px(10.))
                .child(group(tr("Commit as"), field(&self.user_name, p).into_any_element()).flex_1().min_w_0())
                .child(group(tr("Email"), field(&self.user_email, p).into_any_element()).flex_1().min_w_0()),
        );
        for (h, (host, list)) in choices(&crate::accounts::all()).into_iter().enumerate() {
            let picked = self.accounts.iter().find(|a| on_host(a, &host)).cloned();
            let mut pills = div().flex().flex_wrap().gap(px(6.));
            let options = std::iter::once((None, tr("Decide per repository").to_string())).chain(list.into_iter().map(|(id, user)| (Some(id), user)));
            for (i, (id, title)) in options.enumerate() {
                let on = picked == id;
                let host = host.clone();
                pills = pills.child(
                    div()
                        .id(("workspace-account", h * 100 + i))
                        .h(px(22.))
                        .px(px(9.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(if on { p.accent } else { p.separator })
                        .when(on, |d| d.bg(alpha(p.accent, 0.12)))
                        .cursor_pointer()
                        .child(text(title, 12., p.text))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.accounts.retain(|a| !on_host(a, &host));
                            this.accounts.extend(id.clone());
                            cx.notify();
                        })),
                );
            }
            body = body.child(div().flex().flex_col().gap(px(5.)).child(text(trf("Account on %@", &[&host]), 11., p.secondary).font_weight(FontWeight::MEDIUM)).child(pills));
        }
        body.child(text(tr("Saved in your git config as an exception for these repositories and for those you add later. Fields left empty use the general settings. More under Settings > Git."), 11., p.secondary).line_height(px(14.)))
    }

    fn question(&self, own: &[String], p: &Palette) -> Div {
        let mut list = div().id("workspace-own").flex().flex_col().gap(px(4.)).p(px(8.)).max_h(px(140.)).overflow_y_scroll().rounded(px(6.)).bg(p.card_fill);
        for r in own {
            list = list.child(text(dirs::tilde(r), 11., p.text).flex_none().truncate());
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(text(tr("These already have a different name, email or account of their own, which comes first there:"), 13., p.text).line_height(px(17.)))
            .child(list)
    }
}

impl Render for WorkspaceSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = super::palette_for(self.force_dark, window);
        theme::match_text_fields(&p, cx);
        let ok = !self.name.read(cx).value().trim().is_empty() && !self.working;
        let title = if self.is_new { tr("New Workspace") } else { tr("Edit Workspace") };
        let (body, buttons) = match &self.confirm {
            None => (
                self.form(&p, cx),
                vec![push_button("workspace-save", if self.is_new { tr("Create Workspace") } else { tr("Save") }, true, ok, &p).when(ok, |d| d.on_click(cx.listener(|this, _, window, cx| this.save(window, cx))))],
            ),
            Some(own) => (
                self.question(own, &p),
                vec![
                    push_button("workspace-replace", tr("Replace Them"), false, ok, &p).when(ok, |d| d.on_click(cx.listener(|this, _, _, cx| this.write(true, cx)))),
                    push_button("workspace-keep", tr("Keep Theirs"), true, ok, &p).when(ok, |d| d.on_click(cx.listener(|this, _, _, cx| this.write(false, cx)))),
                ],
            ),
        };
        let card = div()
            .id("workspace-card")
            .w(px(480.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(16.))
            .rounded(px(12.))
            .bg(p.content)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .child(text(title, 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(body)
            .children(self.error.clone().map(|e| text(e, 11., p.deleted).line_height(px(14.))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when(self.working, |d| d.child(icon("loader-circle", 12., p.secondary)))
                    .child(div().flex_1())
                    .child(push_button("workspace-cancel", if self.confirm.is_some() { tr("Back") } else { tr("Cancel") }, false, !self.working, &p).on_click(cx.listener(|this, _, _, cx| this.cancel(cx))))
                    .children(buttons),
            );
        div()
            .id("workspace-backdrop")
            .occlude()
            .track_focus(&self.focus)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_center()
            .bg(alpha(theme::rgb(0., 0., 0.), 0.15))
            .key_context("WorkspaceSheet")
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.cancel(cx);
                }
            }))
            .font_family(theme::FONT)
            .text_color(p.text)
            .child(card)
    }
}
