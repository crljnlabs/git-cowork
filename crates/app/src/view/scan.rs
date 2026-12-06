//! ScanFolderSheet.swift: finds the repositories in a folder and keeps them
//! as a workspace. Shows what it finds while the depth changes; a folder
//! that already has a workspace offers that one instead.

use git_cowork_core::i18n::{tr, trf};
use std::path::PathBuf;

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::workspace::{self as ws, Workspace};

use super::sheets::{field, push_button};
use super::{icon, text};
use crate::theme::{self, Palette, alpha};

pub enum ScanEvent {
    /// Show this workspace (the new one, or the folder's existing one).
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
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && path.starts_with(&h) => format!("~{}", &path[h.len()..]),
        _ => path.to_string(),
    }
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
            InputEvent::PressEnter { .. } => this.create(cx),
            _ => cx.notify(),
        });
        name.update(cx, |s, cx| s.focus(window, cx));
        let mut s = Self { force_dark, folder, name, depth: git_cowork_core::settings::current().scan_depth.clamp(1, 5), found: None, generation: 0, pending_name: None, _task: None, _sub: sub };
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

    fn existing(&self) -> Option<Workspace> {
        let root = ws::real(&self.folder);
        ws::load().into_iter().find(|w| w.scan_root.as_deref() == Some(root.as_str()))
    }

    fn trimmed_name(&self, cx: &App) -> String {
        self.name.read(cx).value().trim().to_string()
    }

    fn can_create(&self, cx: &App) -> bool {
        !self.trimmed_name(cx).is_empty() && self.found.as_ref().is_some_and(|f| !f.is_empty()) && self.existing().is_none()
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        if !self.can_create(cx) {
            return;
        }
        let mut w = Workspace::new(&self.trimmed_name(cx), self.found.as_deref().unwrap_or(&[]));
        w.scan_root = Some(ws::real(&self.folder));
        w.scan_depth = Some(self.depth);
        let id = w.id.clone();
        match ws::update(move |all| all.push(w)) {
            Ok(()) => cx.emit(ScanEvent::Open(id)),
            Err(e) => eprintln!("could not save the workspace: {e}"),
        }
    }

    /// Another folder; a name the person didn't change follows it.
    fn choose(&mut self, cx: &mut Context<Self>) {
        let pick = pick_folders(cx, tr("Choose"), false);
        cx.spawn(async move |this, cx| {
            let Some(paths) = pick.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| {
                let picked = path.to_string_lossy().into_owned();
                if this.trimmed_name(cx) == last_component(&this.folder) {
                    this.pending_name = Some(last_component(&picked));
                }
                this.folder = picked;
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
        let small = |t: String, col: Rgba| text(t, 11., col).line_height(px(14.));
        let existing = self.existing();
        let ok = self.can_create(cx);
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
                    .child(push_button("scan-choose", tr("Choose…"), false, true, &p).on_click(cx.listener(|this, _, _, cx| this.choose(cx)))),
            );
        if let Some(w) = existing.clone() {
            let id = w.id.clone();
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .p(px(10.))
                    .rounded(px(8.))
                    .bg(alpha(p.accent, 0.10))
                    .child(icon("layers", 14., p.accent))
                    .child(div().flex_1().min_w_0().child(small(trf("This folder already has the workspace %@.", &[&w.name]), p.text)))
                    .child(push_button("scan-open-it", tr("Open It"), false, true, &p).on_click(cx.listener(move |_, _, _, cx| cx.emit(ScanEvent::Open(id.clone()))))),
            );
        }
        body = body.child(field(&self.name, &p)).child(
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
                let mut list = div().id("scan-found").flex().flex_col().gap(px(4.)).p(px(8.)).max_h(px(140.)).overflow_y_scroll().rounded(px(6.)).bg(p.card_fill);
                for r in found {
                    list = list.child(small(self.relative(r), p.text).truncate());
                }
                body = body.child(small(if n == 1 { tr("Found 1 repository").into() } else { trf("Found %lld repositories", &[&n]) }, p.secondary)).child(list);
            }
            None => {}
        }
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when(self.found.is_none(), |d| d.child(icon("loader-circle", 12., p.secondary)).child(text(tr("Looking for repositories…"), 11., p.secondary)))
                    .child(div().flex_1())
                    .child(push_button("scan-cancel", tr("Cancel"), false, true, &p).on_click(cx.listener(|_, _, _, cx| cx.emit(ScanEvent::Cancel))))
                    .child(push_button("scan-create", tr("Create Workspace"), true, ok, &p).when(ok, |d| d.on_click(cx.listener(|this, _, _, cx| this.create(cx))))),
            );
        div()
            .id("scan-backdrop")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(60.))
            .bg(alpha(theme::rgb(0., 0., 0.), 0.15))
            .key_context("ScanSheet")
            .on_key_down(cx.listener(|_, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    cx.emit(ScanEvent::Cancel);
                }
            }))
            .child(card)
    }
}
