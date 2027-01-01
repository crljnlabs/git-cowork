//! git-cowork's icon in the macOS menu bar (this app's own; Settings ›
//! General): the projects that wait for something, the open pull requests
//! and the workspaces, one click away while the app runs behind others.
//! GPUI has no status items, so this talks to AppKit through the bindings
//! GPUI is built with.

use std::cell::{OnceCell, RefCell};

use git_cowork_core::i18n::{tr, trf};
use git_cowork_core::workspace::{self as ws, WorktreeInfo};
use gpui_kit::{App, AsyncApp};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSImage, NSMenu, NSMenuDelegate, NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength};
use objc2_foundation::{NSData, NSSize, NSString};

use crate::view::host::{MenuPull, open_pulls};
use crate::view::tabs::{self, FromMenuBar};

/// Longest lists shown; the overview (⌘P) has everything.
const MAX_ROWS: usize = 12;

#[derive(Clone, Debug, PartialEq)]
enum Does {
    Show(FromMenuBar),
    Browse(String),
    Settings,
    Quit,
}

#[derive(Clone, Debug, PartialEq)]
enum Entry {
    Line,
    /// Grey, for a list below it.
    Title(String),
    Item(String, Does),
    Menu(String, Vec<(String, Does)>),
}

/// "4 changed, ↑1"; None when there is nothing to do in it.
fn waiting(i: &WorktreeInfo) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(op) = &i.in_progress {
        parts.push(trf("%@ in progress", &[&tr(op.operation.title())]));
    }
    if i.conflicts > 0 {
        parts.push(if i.conflicts == 1 { tr("1 file with a conflict").into() } else { trf("%lld files with conflicts", &[&i.conflicts]) });
    } else if i.changes > 0 {
        parts.push(trf("%lld changed", &[&i.changes]));
    }
    let arrows: Vec<String> = [("↑", i.ahead), ("↓", i.behind)].into_iter().filter(|(_, n)| *n > 0).map(|(a, n)| format!("{a}{n}")).collect();
    if !arrows.is_empty() {
        parts.push(arrows.join(" "));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_string() } else { s.chars().take(max - 1).collect::<String>() + "…" }
}

/// `projects`: path and status, in the order to show them.
fn entries(projects: &[(String, WorktreeInfo)], pulls: &[MenuPull], workspaces: &[ws::Workspace]) -> Vec<Entry> {
    let name = |p: &str| p.trim_end_matches('/').rsplit('/').next().unwrap_or(p).to_string();
    let mut out = vec![Entry::Item(tr("Search projects…").to_string(), Does::Show(FromMenuBar::Projects)), Entry::Line];
    let todo: Vec<Entry> = projects
        .iter()
        .filter_map(|(path, i)| Some(Entry::Item(format!("{}  –  {}", name(path), waiting(i)?), Does::Show(FromMenuBar::Repo(path.into())))))
        .take(MAX_ROWS)
        .collect();
    out.push(Entry::Title(if todo.is_empty() { tr("Nothing waiting in your projects") } else { tr("Waiting in your projects") }.into()));
    out.extend(todo);
    if !pulls.is_empty() {
        out.extend([Entry::Line, Entry::Title(tr("Open pull requests").into())]);
        out.extend(pulls.iter().take(MAX_ROWS).map(|p| Entry::Item(format!("{} #{}  {}{}", p.repo, p.number, short(&p.title, 50), p.mark), Does::Browse(p.url.clone()))));
    }
    out.push(Entry::Line);
    if !workspaces.is_empty() {
        out.push(Entry::Menu(tr("Open Workspace").into(), workspaces.iter().map(|w| (w.name.clone(), Does::Show(FromMenuBar::Workspace(w.id.clone())))).collect()));
    }
    out.push(Entry::Item(tr("Start Page").into(), Does::Show(FromMenuBar::Home)));
    out.push(Entry::Item(tr("Settings…").into(), Does::Settings));
    out.push(Entry::Line);
    out.push(Entry::Item(tr("Quit git-cowork").into(), Does::Quit));
    out
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and Target has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "GitCoworkMenuBarTarget"]
    struct Target;

    impl Target {
        #[unsafe(method(chosen:))]
        fn chosen(&self, item: &NSMenuItem) {
            let does = BAR.with_borrow(|b| b.as_ref().and_then(|b| b.does.get(item.tag() as usize).cloned()));
            if let Some(does) = does {
                later(move |cx| run(does, cx));
            }
        }
    }

    unsafe impl NSObjectProtocol for Target {}

    unsafe impl NSMenuDelegate for Target {
        #[unsafe(method(menuWillOpen:))]
        fn menu_will_open(&self, _menu: &NSMenu) {
            // What was known shows at once; the news come in while it is open.
            later(refresh);
        }
    }
);

struct Bar {
    item: Retained<NSStatusItem>,
    menu: Retained<NSMenu>,
    target: Retained<Target>,
    shown: Vec<Entry>,
    /// What each item does, by its tag.
    does: Vec<Does>,
}

thread_local! {
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
    static APP: OnceCell<AsyncApp> = const { OnceCell::new() };
}

/// AppKit calls from its own event loop: the app is asked on its next turn.
fn later(f: impl FnOnce(&mut App) + 'static) {
    APP.with(|a| {
        if let Some(app) = a.get() {
            app.spawn(async move |cx| cx.update(f)).detach();
        }
    });
}

fn run(does: Does, cx: &mut App) {
    match does {
        Does::Show(what) => {
            cx.activate(true);
            tabs::show_from_menu_bar(what, cx);
        }
        Does::Browse(url) => drop(crate::external::open(&url)),
        Does::Settings => {
            cx.activate(true);
            crate::view::settings_window::open_settings(None, cx);
        }
        Does::Quit => cx.quit(),
    }
}

/// Shows or removes the icon, as Settings has it.
pub fn apply(cx: &mut App) {
    APP.with(|a| drop(a.set(cx.to_async())));
    let on = git_cowork_core::settings::current().menu_bar;
    if on == BAR.with_borrow(Option::is_some) {
        return;
    }
    if !on {
        if let Some(bar) = BAR.take() {
            NSStatusBar::systemStatusBar().removeStatusItem(&bar.item);
        }
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else { return };
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    // SAFETY: NSObject's init, on a class without instance variables.
    let target: Retained<Target> = unsafe { msg_send![Target::alloc(mtm), init] };
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    menu.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    item.setMenu(Some(&menu));
    if let Some(button) = item.button(mtm) {
        match NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(include_bytes!("../assets/icons/git-branch.svg"))) {
            Some(image) => {
                image.setSize(NSSize::new(16., 16.));
                // Black or white as the menu bar needs it.
                image.setTemplate(true);
                button.setImage(Some(&image));
            }
            None => button.setTitle(&NSString::from_str("git")),
        }
        button.setToolTip(Some(&NSString::from_str("git-cowork")));
    }
    BAR.set(Some(Bar { item, menu, target, shown: vec![], does: vec![] }));
    refresh(cx);
}

/// Reads the projects' status in the background, then fills the menu.
fn refresh(cx: &mut App) {
    let projects = tabs::project_paths();
    let pulls = open_pulls(cx);
    if BAR.with_borrow(|b| b.as_ref().is_some_and(|b| b.shown.is_empty())) {
        fill(entries(&[], &pulls, &ws::sorted(ws::load())));
    }
    cx.spawn(async move |cx| {
        let projects = cx
            .background_executor()
            .spawn(async move {
                let mut found = ws::each(&projects, ws::status_of);
                projects.into_iter().filter_map(|p| found.remove(&p).map(|i| (p, i))).collect::<Vec<_>>()
            })
            .await;
        fill(entries(&projects, &pulls, &ws::sorted(ws::load())));
    })
    .detach();
}

fn fill(entries: Vec<Entry>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    BAR.with_borrow_mut(|bar| {
        let Some(bar) = bar.as_mut().filter(|b| b.shown != entries) else { return };
        bar.menu.removeAllItems();
        bar.does.clear();
        let Bar { menu, target, does, .. } = bar;
        let mut item = |title: &str, what: Option<Does>| {
            let i = NSMenuItem::new(mtm);
            i.setTitle(&NSString::from_str(title));
            i.setEnabled(what.is_some());
            if let Some(what) = what {
                i.setTag(does.len() as isize);
                does.push(what);
                // SAFETY: Target has `chosen:` and lives as long as the menu (Bar).
                unsafe {
                    i.setTarget(Some(target));
                    i.setAction(Some(sel!(chosen:)));
                }
            }
            i
        };
        for e in &entries {
            match e {
                Entry::Line => menu.addItem(&NSMenuItem::separatorItem(mtm)),
                Entry::Title(t) => menu.addItem(&item(t, None)),
                Entry::Item(t, d) => menu.addItem(&item(t, Some(d.clone()))),
                Entry::Menu(t, items) => {
                    let sub = NSMenu::new(mtm);
                    sub.setAutoenablesItems(false);
                    for (t, d) in items {
                        sub.addItem(&item(t, Some(d.clone())));
                    }
                    let parent = item(t, None);
                    parent.setEnabled(true);
                    parent.setSubmenu(Some(&sub));
                    menu.addItem(&parent);
                }
            }
        }
        bar.shown = entries;
    });
}

#[cfg(test)]
mod tests {
    use super::{Does, Entry, entries, short, waiting};
    use crate::view::host::MenuPull;
    use crate::view::tabs::FromMenuBar;
    use git_cowork_core::workspace::{Workspace, WorktreeInfo};

    #[test]
    fn only_projects_with_something_to_do_are_listed() {
        let busy = WorktreeInfo { changes: 4, ahead: 1, behind: 2, ..Default::default() };
        assert_eq!(waiting(&busy).as_deref(), Some("4 changed, ↑1 ↓2"));
        assert_eq!(waiting(&WorktreeInfo::default()), None);
        let projects = [("/w/shop".to_string(), busy), ("/w/blog".to_string(), WorktreeInfo::default())];
        let pull = MenuPull { repo: "shop".into(), number: 7, title: "Fix it".into(), url: "https://x/7".into(), mark: " ✓" };
        let ws = Workspace { id: "1".into(), name: "Work".into(), ..Default::default() };
        let all = entries(&projects, &[pull], &[ws]);
        let items: Vec<&str> = all.iter().filter_map(|e| if let Entry::Item(t, _) = e { Some(t.as_str()) } else { None }).collect();
        assert_eq!(items, ["Search projects…", "shop  –  4 changed, ↑1 ↓2", "shop #7  Fix it ✓", "Start Page", "Settings…", "Quit git-cowork"]);
        assert!(all.contains(&Entry::Menu("Open Workspace".into(), vec![("Work".into(), Does::Show(FromMenuBar::Workspace("1".into())))])));
        assert!(entries(&[], &[], &[]).contains(&Entry::Title("Nothing waiting in your projects".into())));
        assert_eq!(short("größer", 4), "grö…");
    }
}
