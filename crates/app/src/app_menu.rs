//! The macOS menu bar, as AppCommands.swift lays it out: the app menu,
//! File, Edit, View, Repository and Window. Each item names an action the
//! views already handle through their shortcuts; GPUI greys an item whose
//! action nothing in the front window takes, and shows its shortcut.
//! Linux and Windows get no menu bar (the user doesn't want the File / Edit
//! row there): the "⋯" button in the tab row has the app's items instead.

use git_cowork_core::i18n::tr;
use git_cowork_core::workspace::Workspace;
use gpui_kit::*;

use crate::Quit;
use crate::view::tabs::{CloneRepository, CloseTab, GoHome, NewRepository, NewTab, NewWorkspace, NextTab, OpenWorkspaceById, PreviousTab, ScanFolder, ShowProjects};
use crate::view::{
    AddWorktree, BranchPull, CheckForUpdates, CleanUpBranches, CollapseSidebar, Fetch, FocusSearch, NewBranch, NewTask, OpenEditor, OpenOnHost, OpenRepository, OpenSettings, OpenTerminal, PopStash,
    PullAction, PushAction, RebaseFromHere, Refresh, RequestReview, RevealInFiles, ShowBoard, ShowHistory, ShowReviews, ShowUncommitted,
    StageAll, StashAction, ToggleInspector, ToggleLog, TogglePanels, UnstageAll, ToggleSidebar, ToggleWorkspace,
};
use gpui_kit::base::input;

actions!(app_menu, [HideApp, HideOthers, ShowAll, Minimize, Zoom]);

/// Global handlers and, on macOS, the menu bar. After every bind_keys, so
/// the items show their shortcuts.
pub fn init(cx: &mut App) {
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("cmd-h", HideApp, None),
            KeyBinding::new("alt-cmd-h", HideOthers, None),
            KeyBinding::new("cmd-m", Minimize, None),
        ]);
    }
    refresh(cx);
    if cfg!(target_os = "macos") {
        cx.set_dock_menu(vec![item(tr("Projects"), ShowProjects), item(tr("Start Page"), GoHome), item(tr("New Tab"), NewTab)]);
    }
}

/// Sets the menu bar again: Open Workspace lists the workspaces as they are now.
pub fn refresh(cx: &mut App) {
    if cfg!(target_os = "macos") {
        cx.set_menus(menus(&git_cowork_core::workspace::load()));
    }
}

/// An item and its action (the shortcut comes from the key bindings).
fn item(name: &str, action: impl Action) -> MenuItem {
    MenuItem::action(name.to_string(), action)
}

pub fn menus(workspaces: &[Workspace]) -> Vec<Menu> {
    let sorted = git_cowork_core::workspace::sorted(workspaces.to_vec());
    let open_workspace = Menu::new(tr("Open Workspace"))
        .items(sorted.iter().map(|w| item(&w.name, OpenWorkspaceById { id: w.id.clone() })))
        .disabled(sorted.is_empty());
    vec![
        // The app menu's title is the app's name, whatever is given here.
        Menu::new("git-cowork").items([
            item(tr("Check for Updates…"), CheckForUpdates),
            MenuItem::separator(),
            item(tr("Settings…"), OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu(tr("Services"), SystemMenuType::Services),
            MenuItem::separator(),
            item(tr("Hide git-cowork"), HideApp),
            item(tr("Hide Others"), HideOthers),
            item(tr("Show All"), ShowAll),
            MenuItem::separator(),
            item(tr("Quit git-cowork"), Quit),
        ]),
        Menu::new(tr("File")).items([
            item(tr("New Tab"), NewTab),
            item(tr("Open Repository…"), OpenRepository),
            item(tr("Clone Repository…"), CloneRepository),
            item(tr("New Repository…"), NewRepository),
            MenuItem::separator(),
            item(tr("Start Page"), GoHome),
            item(tr("Projects"), ShowProjects),
            item(tr("New Workspace…"), NewWorkspace),
            item(tr("Scan Folder…"), ScanFolder),
            MenuItem::submenu(open_workspace),
            MenuItem::separator(),
            item(tr("Close Tab"), CloseTab),
        ]),
        // The text field's own actions: only while one has the focus, so
        // Undo here never takes back a git action (⌘Z does that outside a
        // field, as before).
        Menu::new(tr("Edit")).items([
            MenuItem::os_action(tr("Undo"), input::Undo, OsAction::Undo),
            MenuItem::os_action(tr("Redo"), input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(tr("Cut"), input::Cut, OsAction::Cut),
            MenuItem::os_action(tr("Copy"), input::Copy, OsAction::Copy),
            MenuItem::os_action(tr("Paste"), input::Paste, OsAction::Paste),
            MenuItem::os_action(tr("Select All"), input::SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            item(tr("Filter Commits"), FocusSearch),
        ]),
        Menu::new(tr("View")).items([
            item(tr("Show or Hide All Panels"), TogglePanels),
            item(tr("Show or Hide Workspace"), ToggleWorkspace),
            item(tr("Show or Hide Sidebar"), ToggleSidebar),
            item(tr("Show or Hide Details"), ToggleInspector),
            item(tr("Collapse or Expand the Sidebar"), CollapseSidebar),
            MenuItem::separator(),
            item(tr("History"), ShowHistory),
            item(tr("Board"), ShowBoard),
            item(tr("Reviews"), ShowReviews),
            MenuItem::separator(),
            item(tr("Show or Hide Command Log"), ToggleLog),
        ]),
        Menu::new(tr("Repository")).items([
            item(tr("Refresh"), Refresh),
            MenuItem::separator(),
            item(tr("Fetch All"), Fetch),
            item(tr("Pull"), PullAction),
            item(tr("Push"), PushAction),
            MenuItem::separator(),
            item(tr("Stage All"), StageAll),
            item(tr("Unstage All"), UnstageAll),
            MenuItem::separator(),
            item(tr("New Branch…"), NewBranch),
            item(tr("Add worktree"), AddWorktree),
            item(tr("Clean Up Branches…"), CleanUpBranches),
            item(tr("Interactive Rebase from Here…"), RebaseFromHere),
            item(tr("Stash Changes…"), StashAction),
            item(tr("Pop Stash"), PopStash),
            MenuItem::separator(),
            item(tr("Pull Request for This Branch"), BranchPull),
            item(tr("Open Repository in Browser"), OpenOnHost),
            MenuItem::separator(),
            item(tr("New Task…"), NewTask),
            item(tr("Request Review…"), RequestReview),
            MenuItem::separator(),
            item(tr("Show Uncommitted Changes"), ShowUncommitted),
            item(tr("Open in Terminal"), OpenTerminal),
            item(tr("Open in Editor"), OpenEditor),
            item(tr("Reveal in Finder"), RevealInFiles),
        ]),
        Menu::new(tr("Window")).items([
            item(tr("Minimize"), Minimize),
            item(tr("Zoom"), Zoom),
            MenuItem::separator(),
            item(tr("Show Next Tab"), NextTab),
            item(tr("Show Previous Tab"), PreviousTab),
        ]),
    ]
}

#[cfg(test)]
mod tests {
    use super::menus;
    use git_cowork_core::workspace::Workspace;

    fn names(items: &[gpui_kit::MenuItem]) -> Vec<String> {
        items
            .iter()
            .map(|i| match i {
                gpui_kit::MenuItem::Separator => "-".to_string(),
                gpui_kit::MenuItem::Submenu(m) => format!("{} ▸", m.name),
                gpui_kit::MenuItem::SystemMenu(m) => format!("{} ▸", m.name),
                gpui_kit::MenuItem::Action { name, .. } => name.to_string(),
            })
            .collect()
    }

    #[test]
    fn the_menu_bar_has_the_mac_apps_menus() {
        let m = menus(&[]);
        let titles: Vec<String> = m.iter().map(|m| m.name.to_string()).collect();
        assert_eq!(titles, ["git-cowork", "File", "Edit", "View", "Repository", "Window"]);
        let app = names(&m[0].items);
        assert_eq!(&app[..3], ["Check for Updates…", "-", "Settings…"]);
        assert_eq!(app.last().map(String::as_str), Some("Quit git-cowork"));
        assert!(names(&m[1].items).contains(&"Open Workspace ▸".to_string()));
        assert!(names(&m[4].items).contains(&"Reveal in Finder".to_string()));
    }

    #[test]
    fn open_workspace_lists_the_workspaces_by_name() {
        let ws = |id: &str, name: &str| Workspace { id: id.into(), name: name.into(), ..Default::default() };
        fn submenu(m: &[gpui_kit::Menu]) -> &gpui_kit::Menu {
            m[1].items.iter().find_map(|i| if let gpui_kit::MenuItem::Submenu(s) = i { Some(s) } else { None }).expect("Open Workspace")
        }
        let m = menus(&[ws("2", "smao"), ws("1", "Apps")]);
        let open = submenu(&m);
        assert!(!open.disabled);
        assert_eq!(names(&open.items), ["Apps", "smao"]);
        let empty = menus(&[]);
        let open = submenu(&empty);
        assert!(open.disabled);
    }
}
