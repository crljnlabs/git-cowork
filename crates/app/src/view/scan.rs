//! ScanFolderSheet.swift: finds the repositories in a folder and keeps them
//! as a workspace. Shows what it finds while the depth changes. This app's
//! own: the user picks which ones, and may add them to a workspace there is
//! (the folder's own one is offered first).

use git_cowork_core::i18n::{tr, trf};
use std::collections::HashSet;
use std::path::PathBuf;

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::workspace::{self as ws, Workspace};

use super::workspace::save_workspaces;
use super::sheets::{check_box, field, push_button};
use super::{icon, text};
use crate::theme::{self, Palette, alpha};

pub enum ScanEvent {
    /// Saved: show this workspace.
    Open(String),
    Cancel,
}

pub struct ScanSheet {
    force_dark: Option<bool>,
    folder: String,
    name: Entity<InputState>,
    depth: usize,
    /// None while scanning.
    found: Option<Vec<String>>,
    picked: HashSet<String>,
    workspaces: Vec<Workspace>,
    /// The workspace they go into; None: a new one.
    target: Option<String>,
    working: bool,
    error: Option<String>,
    /// Saved in this workspace, with something left to say.
    done: Option<(String, String)>,
    focus: FocusHandle,
    /// Bumped with every scan, so a slower earlier one can't win.
    generation: u64,
    /// A name to put in the field at the next render (needs the window).
    pending_name: Option<String>,
    _task: Option<Task<()>>,
    _sub: Subscription,
}

impl EventEmitter<ScanEvent> for ScanSheet {}

fn last_component(p: &str) -> String {
    p.trim_end_matches('/').rsplit('/').next().unwrap_or(p).to_string()
}

fn tilde(path: &str) -> String {
    git_cowork_core::dirs::tilde(path)
}

/// A folder picker; for tests GIT_COWORK_TEST_PICK names the folders
/// (separated by ":") instead of asking.
pub fn pick_folders(cx: &mut App, prompt: &str, multiple: bool) -> Task<Option<Vec<PathBuf>>> {
    if let Ok(v) = std::env::var("GIT_COWORK_TEST_PICK") {
        let picked: Vec<PathBuf> = v.split(':').filter(|s| !s.is_empty()).map(PathBuf::from).collect();
        return Task::ready((!picked.is_empty()).then_some(picked));
    }
    let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple, prompt: Some(prompt.to_string().into()) });
    cx.spawn(async move |_| match rx.await {
        Ok(Ok(Some(paths))) if !paths.is_empty() => Some(paths),
        _ => None,
    })
}

impl ScanSheet {
    pub fn new(folder: String, force_dark: Option<bool>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let n = last_component(&folder);
        let name = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(tr("Workspace name"));
            s.set_value(&n, window, cx);
            s
        });
        let sub = cx.subscribe_in(&name, window, |this, _, e: &InputEvent, _, cx| match e {
            InputEvent::PressEnter { .. } => this.save(cx),
            _ => cx.notify(),
        });
        let workspaces = ws::sorted(ws::load());
        let mut s = Self {
            picked: HashSet::new(),
            workspaces,
            target: None,
            working: false,
            error: None,
            done: None,
            focus: cx.focus_handle(),
            force_dark,
            folder,
            name, depth: git_cowork_core::settings::current().scan_depth.clamp(1, 5), found: None,
            generation: 0,
            pending_name: None,
            _task: None,
            _sub: sub,
        };
        s.set_target(s.of_folder(), window, cx);
        s.scan(cx);
        s
    }

    fn scan(&mut self, cx: &mut Context<Self>) {
        self.found = None;
        self.generation += 1;
        let (generation, folder, depth) = (self.generation, self.folder.clone(), self.depth);
        self._task = Some(cx.spawn(async move |this, cx| {
            let repos = cx.background_executor().spawn(async move { ws::scan(&folder, depth) }).await;
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.found = Some(repos);
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// The workspace made from this folder.
    fn of_folder(&self) -> Option<String> {
        let root = ws::real(&self.folder);
        self.workspaces.iter().find(|w| w.scan_root.as_deref() == Some(root.as_str())).map(|w| w.id.clone())
    }

    fn set_target(&mut self, target: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        // Only a new one shows the name field; Escape needs the focus here.
        match target {
            Some(_) => window.focus(&self.focus, cx),
            None => self.name.update(cx, |s, cx| s.focus(window, cx)),
        }
        self.target = target;
        cx.notify();
    }

    fn in_target(&self, repo: &String) -> bool {
        self.workspaces.iter().any(|w| Some(&w.id) == self.target.as_ref() && w.repos.contains(repo))
    }

    /// Those that can be picked: found, and not in the workspace already.
    fn open_ones(&self) -> Vec<String> {
        self.found.iter().flatten().filter(|r| !self.in_target(r)).cloned().collect()
    }

    fn chosen(&self) -> Vec<String> {
        self.open_ones().into_iter().filter(|r| self.picked.contains(r)).collect()
    }

    fn trimmed_name(&self, cx: &App) -> String {
        self.name.read(cx).value().trim().to_string()
    }

    fn can_save(&self, cx: &App) -> bool {
        !self.working && self.done.is_none() && (self.target.is_some() || !self.trimmed_name(cx).is_empty()) && !self.chosen().is_empty()
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if !self.can_save(cx) {
            return;
        }
        let chosen = self.chosen();
        let saved = match &self.target {
            Some(id) => save_workspaces(
                |all| {
                    let w = all.iter_mut().find(|w| w.id == *id)?;
                    w.add(&chosen);
                    Some(w.clone())
                },
                cx,
            ),
            None => {
                let root = ws::real(&self.folder);
                let mut w = Workspace::from_scan(&self.trimmed_name(cx), &root, self.depth, self.found.as_deref().unwrap_or(&[]), &chosen);
                save_workspaces(
                    |all| {
                        // One workspace per folder scans it again.
                        if all.iter().any(|o| o.scan_root == w.scan_root) {
                            (w.scan_root, w.scan_depth, w.removed) = (None, None, vec![]);
                        }
                        all.push(w.clone());
                        Some(w)
                    },
                    cx,
                )
            }
        };
        let (w, follow) = match saved {
            Ok((Some(w), follow)) => (w, follow),
            Ok((None, _)) => {
                // Deleted meanwhile, in another window.
                self.workspaces = ws::sorted(ws::load());
                self.target = None;
                cx.notify();
                return;
            }
            Err(e) => {
                self.error = Some(trf("Couldn't save the workspace: %@", &[&e]));
                cx.notify();
                return;
            }
        };
        self.working = true;
        self._task = Some(cx.spawn(async move |this, cx| {
            let id = w.id.clone();
            let problem = follow.await;
            let own = cx.background_executor().spawn(async move { git_cowork_core::identity::keep_their_own(&git_cowork_core::exceptions::Place::user(), &w.id, &chosen) }).await;
            this.update(cx, |this, cx| {
                this.working = false;
                match problem.or_else(|| super::dashboard::kept_note(&own)) {
                    Some(note) => this.done = Some((id, note)),
                    None => cx.emit(ScanEvent::Open(id)),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        match &self.done {
            Some((id, _)) => cx.emit(ScanEvent::Open(id.clone())),
            None if self.working => {}
            None => cx.emit(ScanEvent::Cancel),
        }
    }

    /// Another folder; a name the person didn't change follows it.
    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick = pick_folders(cx, tr("Choose"), false);
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = pick.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update_in(cx, |this, window, cx| {
                let picked = path.to_string_lossy().into_owned();
                if this.trimmed_name(cx) == last_component(&this.folder) {
                    this.pending_name = Some(last_component(&picked));
                }
                this.folder = picked;
                this.picked.clear();
                this.set_target(this.of_folder(), window, cx);
                this.scan(cx);
            })
            .ok();
        })
        .detach();
    }

    fn set_depth(&mut self, depth: usize, cx: &mut Context<Self>) {
        let d = depth.clamp(*ws::DEPTH_RANGE.start(), *ws::DEPTH_RANGE.end());
        if d != self.depth {
            self.depth = d;
            self.scan(cx);
        }
    }

    /// "group/repo" below the chosen folder.
    fn relative(&self, repo: &str) -> String {
        let base = ws::real(&self.folder);
        repo.strip_prefix(&format!("{base}/")).map(|s| s.to_string()).unwrap_or_else(|| last_component(repo))
    }
}

impl Render for ScanSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(n) = self.pending_name.take() {
            self.name.update(cx, |s, cx| s.set_value(&n, window, cx));
        }
        let p: Palette = super::palette_for(self.force_dark, window);
        crate::theme::match_text_fields(&p, cx);
        let small = |t: String, col: Rgba| text(t, 11., col).line_height(px(14.));
        let ok = self.can_save(cx);
        let depth = self.depth;
        let stepper_button = |id: &'static str, ic: &'static str, enabled: bool| {
            div()
                .id(id)
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .border_1()
                .border_color(p.separator)
                .bg(p.content)
                .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(p.hover)))
                .child(icon(ic, 11., if enabled { p.text } else { p.tertiary }))
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(small(tilde(&self.folder), p.secondary).truncate()))
                    .child(push_button("scan-choose", tr("Choose…"), false, true, &p).on_click(cx.listener(|this, _, window, cx| this.choose(window, cx)))),
            );
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(text(if depth == 1 { tr("Look in subfolders, 1 level deep").to_string() } else { trf("Look in subfolders, %lld levels deep", &[&depth]) }, 13., p.text))
                .child(
                    div()
                        .flex()
                        .gap(px(2.))
                        .child(stepper_button("scan-less", "minus", depth > 1).on_click(cx.listener(move |this, _, _, cx| this.set_depth(depth.saturating_sub(1), cx))))
                        .child(stepper_button("scan-more", "plus", depth < 5).on_click(cx.listener(move |this, _, _, cx| this.set_depth(depth + 1, cx)))),
                ),
        );
        match &self.found {
            Some(found) if found.is_empty() => body = body.child(small(tr("No git repositories found. Try looking deeper.").into(), p.secondary)),
            Some(found) => {
                let n = found.len();
                let (open, chosen) = (self.open_ones(), self.chosen().len());
                let every = !open.is_empty() && chosen == open.len();
                let mut list = div().id("scan-found").flex().flex_col().p(px(4.)).max_h(px(230.)).overflow_y_scroll().rounded(px(6.)).bg(p.card_fill);
                for (i, r) in found.iter().enumerate() {
                    let (there, on, repo) = (self.in_target(r), self.picked.contains(r), r.clone());
                    list = list.child(
                        div()
                            .id(("scan-repo", i))
                            // Without it the rows shrink to fit the list instead of scrolling.
                            .flex_none()
                            .h(px(24.))
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(4.))
                            .child(check_box(on || there, &p).when(there, |d| d.opacity(0.4)))
                            .child(text(self.relative(r), 12., if there { p.tertiary } else { p.text }).flex_1().min_w_0().truncate())
                            .when(there, |d| d.child(small(tr("Already in this workspace").into(), p.tertiary).flex_none()))
                            .when(!there, |d| {
                                d.cursor_pointer().hover(|s| s.bg(p.hover)).on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.picked.remove(&repo) {
                                        this.picked.insert(repo.clone());
                                    }
                                    cx.notify();
                                }))
                            }),
                    );
                }
                let count = if n == 1 { tr("Found 1 repository").to_string() } else { trf("Found %lld repositories", &[&n]) };
                body = body
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(small(format!("{count} · {}", trf("%lld selected", &[&chosen])), p.secondary).flex_1())
                            .when(!open.is_empty(), |d| {
                                d.child(div().id("scan-all").cursor_pointer().child(small(if every { tr("Select None") } else { tr("Select All") }.into(), p.accent)).on_click(cx.listener(move |this, _, _, cx| {
                                    this.picked = if every { HashSet::new() } else { open.iter().cloned().collect() };
                                    cx.notify();
                                })))
                            }),
                    )
                    .child(list);
            }
            None => {}
        }
        let mut pills = div().id("scan-targets").flex().flex_wrap().gap(px(6.)).max_h(px(80.)).overflow_y_scroll();
        let targets = std::iter::once((None, tr("New Workspace").to_string(), None)).chain(self.workspaces.iter().map(|w| (Some(w.id.clone()), w.name.clone(), Some(w.color))));
        for (i, (id, title, color)) in targets.enumerate() {
            let on = self.target == id;
            pills = pills.child(
                div()
                    .id(("scan-target", i))
                    .flex_none()
                    .max_w_full()
                    .h(px(22.))
                    .px(px(9.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if on { p.accent } else { p.separator })
                    .when(on, |d| d.bg(alpha(p.accent, 0.12)))
                    .cursor_pointer()
                    .child(match color {
                        Some(c) => div().flex_none().size(px(8.)).rounded_full().bg(theme::tab_group(c)).into_any_element(),
                        None => icon("plus", 11., p.secondary).into_any_element(),
                    })
                    .child(text(title, 12., p.text).min_w_0().truncate())
                    .on_click(cx.listener(move |this, _, window, cx| this.set_target(id.clone(), window, cx))),
            );
        }
        body = body.child(div().flex().flex_col().gap(px(5.)).child(small(tr("Add to").into(), p.secondary)).child(pills)).when(self.target.is_none(), |d| d.child(field(&self.name, &p)));
        if let Some((_, note)) = &self.done {
            body = div().child(text(note.clone(), 13., p.text).line_height(px(17.)));
        }
        let buttons = if self.done.is_some() {
            vec![push_button("scan-done", tr("OK"), true, true, &p).on_click(cx.listener(|this, _, _, cx| this.close(cx)))]
        } else {
            let title = if self.target.is_some() { tr("Add") } else { tr("Create Workspace") };
            vec![
                push_button("scan-cancel", tr("Cancel"), false, !self.working, &p).on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                push_button("scan-create", title, true, ok, &p).when(ok, |d| d.on_click(cx.listener(|this, _, _, cx| this.save(cx)))),
            ]
        };
        let card = div()
            .id("scan-card")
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
            .font_family(theme::FONT)
            .text_color(p.text)
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(text(tr("Scan Folder"), 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(body)
            .children(self.error.clone().map(|e| text(e, 11., p.deleted).line_height(px(14.))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when(self.found.is_none(), |d| d.child(icon("loader-circle", 12., p.secondary)).child(text(tr("Looking for repositories…"), 11., p.secondary)))
                    .child(div().flex_1())
                    .children(buttons),
            );
        div()
            .id("scan-backdrop")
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
            .key_context("ScanSheet")
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .child(card)
    }
}
