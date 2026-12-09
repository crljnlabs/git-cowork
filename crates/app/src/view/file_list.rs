//! Changed-file lists in path or tree mode (FileTree.swift, FileRows.swift's
//! FolderRow, FileViewControls.swift) and the Changes panel's file menu
//! (ChangesPanel.swift's FileLists.menu, ignoreItems).

use git_cowork_core::i18n::{tr, trf};
use std::path::Path;

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::file_tree::{self, FileListItem, FileSortMode, FileViewMode, Folder};
use git_cowork_core::gitignore;
use git_cowork_core::settings;
use git_cowork_core::status::{Area, FileChange};

use super::changes::{DiffTarget, Refresh, action_button};
use super::menu::{MenuItem, sections};
use super::{HistoryView, icon, text};
use crate::theme::{Palette, metrics as m};

/// InspectorStyle.indent: one tree level.
const INDENT: f32 = 14.;

impl HistoryView {
    /// FileViewControls: the sort menu and "Path | Tree", shared by every file list.
    pub(super) fn file_view_controls(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let s = settings::current();
        let sort = div()
            .id("file-sort")
            .tooltip(super::help::help(tr("Sort files"), p.dark))
            .flex()
            .items_center()
            .justify_center()
            .size(px(20.))
            .rounded(px(5.))
            .cursor_pointer()
            .hover(|d| d.bg(p.hover))
            // A borderless Menu label: the primary color, as on git-cowork.
            .child(icon("arrow-up-down", 14., p.text))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let mut items = vec![MenuItem::Header(tr("Sort by").into())];
                    for mode in FileSortMode::ALL {
                        items.push(MenuItem::new(mode.title(), move |_, _, cx| set_file_view(|s| s.file_sort = mode, cx)).checked(s.file_sort == mode));
                    }
                    this.open_menu(ev.position, items, cx);
                }),
            );
        // Picker(.segmented) at .controlSize(.small), as measured on
        // git-cowork: 18 high, 11 pt titles in the primary color.
        let mut seg = div().flex().flex_none().p(px(1.)).rounded(px(5.)).bg(p.control);
        for (i, (label, mode)) in [(tr("Path"), FileViewMode::Path), (tr("Tree"), FileViewMode::Tree)].into_iter().enumerate() {
            let on = s.file_view == mode;
            seg = seg.child(
                div()
                    .id(("file-view", i))
                    .px(px(7.))
                    .h(px(16.))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(p.segment_on()).border_1().border_color(p.separator))
                    .child(text(label, 11., p.text))
                    .on_click(move |_, _, cx| set_file_view(|s| s.file_view = mode, cx)),
            );
        }
        div().flex().flex_none().items_center().gap(px(8.)).child(sort).child(seg)
    }

    /// How wide `file_view_controls` draws: the 20 pt sort button, 8 apart
    /// from the segment (1 inset, each item 7 + title + 7, the selected
    /// one's border).
    pub(super) fn file_view_controls_width(&self, window: &Window) -> f32 {
        let item = |t: &str| 14. + super::text_width(t, 11., FontWeight::NORMAL, window);
        20. + 8. + 2. + item(tr("Path")) + item(tr("Tree")) + 2.
    }

    /// The rows for `files` in the chosen mode. `editable` (the Changes panel)
    /// adds the hover buttons and the right-click menu.
    pub(super) fn file_rows(
        &self,
        files: &[FileChange],
        scope: &str,
        editable: bool,
        target: impl Fn(&FileChange) -> DiffTarget,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = settings::current();
        let open = self.open_diff.as_ref().map(|d| d.target.clone());
        file_tree::items(files, s.file_view, s.file_sort, &self.collapsed_folders, scope)
            .into_iter()
            .map(|item| match item {
                FileListItem::Folder(f) => self.folder_row(f, editable, p, cx),
                FileListItem::File(f, depth) => {
                    let t = target(&f);
                    let is_open = open.as_ref() == Some(&t);
                    self.file_row_at(f, t, is_open, editable, depth, s.file_view == FileViewMode::Path, m::FILE_ROW, p, cx)
                }
            })
            .collect()
    }

    /// FolderRow: chevron, folder, name; the hover button acts on every file below.
    fn folder_row(&self, folder: Folder, editable: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = SharedString::from(folder.id.clone());
        let hovered = editable && self.hovered_file.as_ref() == Some(&id);
        let hover_id = id.clone();
        let toggle_id = folder.id.clone();
        let files = folder.files.clone();
        let menu_files = folder.files.clone();
        let menu_path = folder.path.clone();
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(m::FILE_ROW))
            .mx(px(-6.))
            .px(px(6.))
            .pl(px(6. + folder.depth as f32 * INDENT + 3.))
            .rounded(px(5.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| this.set_hovered_file(&hover_id, *h, cx)))
            .on_click(cx.listener(move |this, _, _, cx| {
                file_tree::toggle(&toggle_id, &mut this.collapsed_folders);
                cx.notify();
            }))
            .when(editable, |d| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        let items = this.file_menu(&menu_files, Some(&menu_path));
                        this.open_menu(ev.position, items, cx);
                    }),
                )
            })
            .child(div().w(px(10.)).child(icon(if folder.collapsed { "chevron-right" } else { "chevron-down" }, 10., p.secondary)))
            .child(icon("folder", 11., p.secondary))
            .child(text(folder.name.clone(), 13., p.text).min_w_0().text_ellipsis_start())
            .child(div().flex_1())
            .map(|d| match (hovered, row_action(&files, p)) {
                (true, Some((title, tint, stage))) => d.child(action_button("folder-action", title, None, tint, p).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.toggle_staged(files.clone(), stage, window, cx);
                }))),
                _ => d.child(text(folder.files.len().to_string(), 11., p.secondary)),
            })
            .into_any_element()
    }

    pub(super) fn set_hovered_file(&mut self, id: &SharedString, hovered: bool, cx: &mut Context<Self>) {
        let next = if hovered {
            Some(id.clone())
        } else if self.hovered_file.as_ref() == Some(id) {
            None
        } else {
            self.hovered_file.clone()
        };
        if next != self.hovered_file {
            self.hovered_file = next;
            cx.notify();
        }
    }

    pub(super) fn toggle_staged(&mut self, files: Vec<FileChange>, stage: bool, window: &mut Window, cx: &mut Context<Self>) {
        if stage {
            self.stage(files, window, cx);
        } else {
            self.unstage(files, window, cx);
        }
    }

    /// FileLists.menu: `folder` is set for a folder row; Show in Files and
    /// Copy Path then use the folder.
    pub(super) fn file_menu(&self, changes: &[FileChange], folder: Option<&str>) -> Vec<MenuItem> {
        if changes.is_empty() {
            return vec![];
        }
        let staged: Vec<FileChange> = changes.iter().filter(|c| c.area == Area::Staged).cloned().collect();
        let other: Vec<FileChange> = changes.iter().filter(|c| c.area != Area::Staged).cloned().collect();
        // Conflicted files are handled by Use Mine / Use Theirs / Mark Resolved.
        let discardable: Vec<FileChange> = changes.iter().filter(|c| matches!(c.area, Area::Unstaged | Area::Untracked)).cloned().collect();
        let conflicted_only = !other.is_empty() && other.iter().all(|c| c.area == Area::Conflicted);

        let mut toggle = vec![];
        if !other.is_empty() {
            toggle.push(MenuItem::new(if conflicted_only { tr("Mark Resolved") } else { tr("Stage") }, move |this, window, cx| this.stage(other.clone(), window, cx)));
        }
        if !staged.is_empty() {
            toggle.push(MenuItem::new(tr("Unstage"), move |this, window, cx| this.unstage(staged.clone(), window, cx)));
        }
        let mut resolve = vec![];
        if let (None, [c]) = (folder, changes)
            && c.area == Area::Conflicted
        {
            // During a rebase "mine" is the commit being replayed (git's --theirs).
            let rebasing = self.rebasing();
            for (title, mine) in [(if rebasing { tr("Use My Commit") } else { tr("Use Mine") }, true), (if rebasing { tr("Use Upstream") } else { tr("Use Theirs") }, false)] {
                let c = c.clone();
                resolve.push(MenuItem::new(title, move |this, window, cx| this.resolve_conflict(c.clone(), mine, rebasing, window, cx)));
            }
        }
        let ignore = if changes.iter().all(|c| c.area == Area::Untracked) { ignore_items(changes, folder) } else { vec![] };
        let discard = if discardable.is_empty() {
            vec![]
        } else {
            vec![MenuItem::new(tr("Discard Changes…"), move |this, _, cx| this.discard(discardable.clone(), cx))]
        };
        let root = self.repo.path.clone();
        let places = match folder {
            Some(dir) => {
                let full = root.join(dir);
                let copy = dir.to_string();
                vec![
                    MenuItem::new(tr("Show in Files"), move |_, _, _| {
                        let _ = crate::external::open(&full.to_string_lossy());
                    }),
                    MenuItem::new(tr("Copy Path"), move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
                ]
            }
            None => {
                let c = &changes[0];
                let full = root.join(&c.path);
                let parent = full.parent().map(Path::to_path_buf).unwrap_or_else(|| root.clone());
                let copy = c.path.clone();
                vec![
                    MenuItem::new(tr("Open in Editor"), move |this, _, cx| {
                        if let Err(e) = crate::external::open_editor(&root, &full) {
                            this.inform(tr("Couldn't open the editor").into(), e, cx);
                        }
                    }),
                    MenuItem::new(tr("Show in Files"), move |_, _, _| {
                        let _ = crate::external::open(&parent.to_string_lossy());
                    }),
                    MenuItem::new(tr("Copy Path"), move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
                ]
            }
        };
        sections(vec![toggle, resolve, ignore, discard, places])
    }

    /// A rebase is stopped (rebase-merge or rebase-apply in the git folder).
    fn rebasing(&self) -> bool {
        let root = &self.repo.path;
        ["rebase-merge", "rebase-apply"].iter().any(|d| {
            let p = git_cowork_core::run::text(root, &["rev-parse", "--git-path", d]);
            let p = Path::new(p.trim());
            root.join(p).is_dir()
        })
    }

    /// RepoActions.resolve: one whole side, then staged. `mine` is git's
    /// --ours, except during a rebase (there --ours is the upstream).
    fn resolve_conflict(&mut self, c: FileChange, mine: bool, rebasing: bool, window: &mut Window, cx: &mut Context<Self>) {
        let side = if rebasing == mine { "--theirs" } else { "--ours" };
        self.run_git(
            tr("Resolve"),
            Refresh::Status,
            move |root| {
                git_cowork_core::log::run(root, &["checkout", side, "--", &c.path], None)?;
                git_cowork_core::log::run(root, &["add", "--", &c.path], None).map(|_| ())
            },
            |_, _, _, _| {},
            window,
            cx,
        );
    }

    /// RepoActions.ignore: adds the patterns to this worktree's .gitignore.
    /// Only the new bytes are appended, so the rest of the file stays as it is.
    fn ignore(&mut self, patterns: Vec<String>, cx: &mut Context<Self>) {
        let file = self.repo.path.join(".gitignore");
        let old = std::fs::read(&file).unwrap_or_default();
        let old_text = String::from_utf8_lossy(&old).into_owned();
        let new = gitignore::adding(&patterns, &old_text);
        let added = new.as_bytes().get(old_text.len()..).unwrap_or_default().to_vec();
        if added.is_empty() {
            return;
        }
        let r = std::fs::OpenOptions::new().create(true).append(true).open(&file).and_then(|mut f| std::io::Write::write_all(&mut f, &added));
        match r {
            Ok(()) => self.refresh(Refresh::Status, cx),
            Err(e) => self.inform(tr("Couldn't change .gitignore").into(), e.to_string(), cx),
        }
    }
}

/// "Ignore" for new files: one file offers the file itself, every file of
/// its type, or its folder; a folder row ignores the folder; several files
/// are added one by one.
fn ignore_items(files: &[FileChange], folder: Option<&str>) -> Vec<MenuItem> {
    let item = |title: String, patterns: Vec<String>| MenuItem::new(title, move |this, _, cx| this.ignore(patterns.clone(), cx));
    if let Some(dir) = folder {
        return vec![item(tr("Ignore Folder").into(), vec![gitignore::pattern_for_folder(dir)])];
    }
    if let [f] = files {
        let mut sub = vec![item(f.file_name().to_string(), vec![gitignore::pattern_for_file(&f.path)])];
        if let Some(pattern) = gitignore::pattern_for_extension_of(&f.path) {
            sub.push(item(trf("All .%@ Files", &[&gitignore::file_extension(&f.path)]), vec![pattern]));
        }
        if let Some(dir) = gitignore::folder_of(&f.path) {
            sub.push(item(trf("Folder %@/", &[&dir]), vec![gitignore::pattern_for_folder(dir)]));
        }
        return vec![MenuItem::Submenu { title: tr("Ignore").into(), items: sub }];
    }
    vec![item(trf("Ignore %lld Files", &[&files.len()]), files.iter().map(|f| gitignore::pattern_for_file(&f.path)).collect())]
}

/// The hover button: Stage for unstaged files, Unstage for staged ones.
pub(super) fn row_action(files: &[FileChange], p: &Palette) -> Option<(&'static str, Rgba, bool)> {
    Some(match files.first()?.area {
        Area::Staged => (tr("Unstage"), p.deleted, false),
        Area::Conflicted => (tr("Mark Resolved"), p.added, true),
        _ => (tr("Stage"), p.added, true),
    })
}

/// Saves the file list's view or order and redraws every window (all lists share it).
fn set_file_view(change: impl FnOnce(&mut settings::Settings), cx: &mut App) {
    if let Err(e) = settings::update(change) {
        eprintln!("could not save settings: {e}");
    }
    cx.refresh_windows();
}
