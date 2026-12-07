//! InboxPopover.swift and CoworkNotifier.swift: things teammates did that
//! concern me, behind the bell in the toolbar. What I've seen and what was
//! already notified is remembered per repository under $XDG_STATE_HOME;
//! new items show as desktop notifications through `notify-send`.

use git_cowork_core::i18n::{tr, trf};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::cowork::inbox::{self, InboxItem, InboxKind};
use git_cowork_core::cowork::models::{ReviewVerdict, TaskStatus};

use super::changes::empty_state;
use super::cowork_parts::{avatar, status_style, system_gray, verdict_style};
use super::task_panel::relative_date;
use super::{HistoryView, icon, text};
use crate::theme::{self, Palette, metrics as m};

/// At most this many ids are kept per repository (oldest dropped first).
const KEEP: usize = 2000;

#[derive(Default)]
pub struct Inbox {
    pub items: Vec<InboxItem>,
    pub seen: HashSet<String>,
    /// Where the popover is open (below the bell).
    pub open_at: Option<Point<Pixels>>,
    /// The repository the stored lists belong to (its main worktree).
    key: Option<PathBuf>,
}

impl Inbox {
    pub fn unseen(&self) -> usize {
        self.items.iter().filter(|i| !self.seen.contains(&i.id)).count()
    }
}

/// Throwaway repos (snapshots, tests) leave nothing behind.
fn persist() -> bool {
    std::env::var_os("GIT_COWORK_NO_RECENT").is_none()
}

fn state_file(key: &std::path::Path, kind: &str) -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("state")))?;
    // FNV-1a of the path: a stable file name without the path's characters.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in key.to_string_lossy().bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    Some(base.join("git-cowork").join("inbox").join(format!("{h:016x}.{kind}")))
}

fn read_list(key: &std::path::Path, kind: &str) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(state_file(key, kind)?).ok()?;
    Some(text.lines().filter(|l| !l.is_empty()).map(str::to_string).collect())
}

fn write_list(key: &std::path::Path, kind: &str, list: &[String]) {
    if !persist() {
        return;
    }
    let Some(file) = state_file(key, kind) else { return };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let start = list.len().saturating_sub(KEEP);
    let _ = std::fs::write(file, list[start..].join("\n") + "\n");
}

/// A desktop notification, if notify-send is there (libnotify). Its
/// default action (a click on it) is reported through `clicked`, which is
/// set once notify-send exits: Some(true) for a click, Some(false) for
/// anything else. libnotify before 0.8 (Ubuntu 22.04, Debian 12) has no
/// --action and refuses the call: then it is sent again without one.
fn notify(title: &str, body: &str, repo_name: &str) -> std::sync::Arc<std::sync::Mutex<Option<bool>>> {
    use std::process::{Command, Stdio};
    let clicked = std::sync::Arc::new(std::sync::Mutex::new(None));
    let result = clicked.clone();
    let summary = format!("{title} · {repo_name}");
    let send = |action: bool| {
        let mut c = Command::new("notify-send");
        c.args(["--app-name=git-cowork", "--icon=git-cowork"]);
        if action {
            c.arg("--action=default=Open");
        }
        c.args([summary.as_str(), body]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        c
    };
    let mut with_action = send(true);
    let mut plain = send(false);
    // Waited for off the UI thread (it lasts as long as the notification
    // does), so no zombie stays behind.
    std::thread::spawn(move || {
        let click = match with_action.spawn().and_then(|c| c.wait_with_output()) {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim() == "default",
            Ok(o) if String::from_utf8_lossy(&o.stderr).contains("--action") => {
                let _ = plain.status();
                false
            }
            _ => false,
        };
        *result.lock().unwrap() = Some(click);
    });
    clicked
}

impl HistoryView {
    fn inbox_key(&self) -> PathBuf {
        self.repo.worktrees.iter().find(|w| w.is_main).map(|w| w.path.clone()).unwrap_or_else(|| self.repo.path.clone())
    }

    /// CoworkStore.inbox after a reload, plus CoworkNotifier.deliver.
    pub(super) fn refresh_inbox(&mut self, cx: &mut Context<Self>) {
        let me = self.cowork.me.email.clone();
        let emails: Vec<String> = self.cowork.known_authors.iter().map(|(_, e)| e.clone()).collect();
        let names: HashMap<String, String> = self.cowork.known_authors.iter().map(|(n, e)| (e.to_lowercase(), n.clone())).collect();
        let items = if me.is_empty() { Vec::new() } else { inbox::items(&me, &self.cowork.snapshot, &emails, &names) };
        let key = self.inbox_key();
        if self.inbox.key.as_ref() != Some(&key) {
            self.inbox.seen = read_list(&key, "seen").unwrap_or_default().into_iter().collect();
            self.inbox.key = Some(key.clone());
        }
        // Notify each item once; the first time a repo is seen, remember
        // everything without a flood of notifications.
        if persist() {
            match read_list(&key, "notified") {
                None => write_list(&key, "notified", &items.iter().map(|i| i.id.clone()).collect::<Vec<_>>()),
                Some(mut stored) => {
                    let known: HashSet<&String> = stored.iter().collect();
                    let fresh: Vec<InboxItem> = items.iter().filter(|i| !known.contains(&i.id)).cloned().collect();
                    if !fresh.is_empty() {
                        stored.extend(fresh.iter().map(|i| i.id.clone()));
                        write_list(&key, "notified", &stored);
                        for i in fresh.iter().take(5) {
                            let clicked = notify(&i.title, &i.detail, &self.repo.name);
                            // A click brings this tab to the front and opens the item.
                            let item = i.clone();
                            cx.spawn(async move |this, cx| {
                                let click = loop {
                                    if let Some(c) = *clicked.lock().unwrap() {
                                        break c;
                                    }
                                    cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                                };
                                if click {
                                    this.update(cx, |this, cx| {
                                        cx.emit(super::tabs::TabEvent::Reveal);
                                        this.open_inbox_item(item, cx);
                                    })
                                    .ok();
                                }
                            })
                            .detach();
                        }
                    }
                }
            }
        }
        self.inbox.items = items;
    }

    fn mark_seen(&mut self, ids: Vec<String>) {
        let Some(key) = self.inbox.key.clone() else { return };
        let new: Vec<String> = ids.into_iter().filter(|i| !self.inbox.seen.contains(i)).collect();
        if new.is_empty() {
            return;
        }
        let mut list = read_list(&key, "seen").unwrap_or_default();
        list.extend(new.iter().cloned());
        write_list(&key, "seen", &list);
        self.inbox.seen.extend(new);
    }

    fn open_inbox_item(&mut self, item: InboxItem, cx: &mut Context<Self>) {
        self.mark_seen(vec![item.id.clone()]);
        self.inbox.open_at = None;
        if let Some(id) = item.target.strip_prefix("tasks/") {
            self.show_task(id, cx);
        } else if let Some(id) = item.target.strip_prefix("reviews/") {
            self.show_review(id, cx);
        }
        cx.notify();
    }

    /// The toolbar bell with the unseen count.
    pub(super) fn inbox_bell(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.inbox.unseen();
        div()
            .id("tb-inbox")
            .tooltip(super::help::help(if n > 0 { trf("Inbox: %lld new", &[&n]) } else { tr("Inbox").to_string() }, p.dark))
            .relative()
            .p(px(6.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .when(self.inbox.open_at.is_some(), |d| d.bg(p.hover))
            .child(icon("bell", 17., p.secondary))
            .when(n > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(1.))
                        .right(px(0.))
                        .min_w(px(15.))
                        .h(px(15.))
                        .px(px(3.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(p.accent)
                        .child(text(if n > 99 { "99+".to_string() } else { n.to_string() }, 9., theme::white(1., 1.)).font_weight(FontWeight::BOLD)),
                )
            })
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                this.inbox.open_at = if this.inbox.open_at.is_some() { None } else { Some(point(ev.position().x - px(330.), px(m::TABBAR + m::TOOLBAR - 2.))) };
                cx.notify();
            }))
    }

    pub(super) fn inbox_overlay(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.inbox.open_at?;
        let items = self.inbox.items.clone();
        let unread = self.inbox.unseen();
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(m::PANEL_HEADER + 4.))
            .px(px(m::PANEL_PADDING + 4.))
            .border_b_1()
            .border_color(p.separator)
            .child(text(tr("Inbox"), 13., p.text).font_weight(FontWeight::SEMIBOLD))
            .when(unread > 0, |d| d.child(text(format!("{unread} new"), 11., p.accent).font_weight(FontWeight::MEDIUM)))
            .child(div().flex_1())
            .child(
                div()
                    .id("inbox-mark-all")
                    .when(unread > 0, |d| {
                        d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                            let ids = this.inbox.items.iter().map(|i| i.id.clone()).collect();
                            this.mark_seen(ids);
                            cx.notify();
                        }))
                    })
                    .child(text(tr("Mark All as Read"), 11., if unread > 0 { p.accent } else { p.tertiary })),
            );
        let body = if items.is_empty() {
            div()
                .h(px(220.))
                .flex()
                .child(empty_state("inbox", tr("Nothing new"), Some(tr("Assignments, review requests, @mentions and comments on your things show up here.")), p))
                .into_any_element()
        } else {
            let mut list = div().flex().flex_col().py(px(4.));
            for (i, item) in items.into_iter().enumerate() {
                list = list.child(self.inbox_row(i, item, p, cx));
            }
            div().id("inbox-scroll").max_h(px(420.)).overflow_y_scroll().child(list).into_any_element()
        };
        let c = &self.cowork;
        let status = if c.syncing {
            tr("Syncing…").to_string()
        } else if c.sync_error.is_some() {
            tr("Sync failed").to_string()
        } else if let Some(t) = c.last_sync {
            let s = t.elapsed().as_secs();
            if s < 60 { tr("Synced now").into() } else if s < 3600 { trf("Synced %lldm ago", &[&(s / 60)]) } else { trf("Synced %lldh ago", &[&(s / 3600)]) }
        } else if c.remote.is_none() {
            tr("No remote: tasks stay on this computer").into()
        } else {
            tr("Not synced yet").into()
        };
        // InboxPopover: the error behind "Sync failed", the full time behind "Synced …".
        let status_help = if c.syncing {
            None
        } else if let Some(e) = &c.sync_error {
            Some(e.clone())
        } else {
            c.last_sync.map(|t| {
                let ago = t.elapsed().as_secs() as i64;
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
                super::task_panel::full_date_unix(now - ago)
            })
        };
        let can_sync = !c.syncing && c.remote.is_some();
        let footer = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(m::ROW + 8.))
            .px(px(m::PANEL_PADDING + 4.))
            .border_t_1()
            .border_color(p.separator)
            .when(c.sync_error.is_some(), |d| d.child(icon("triangle-alert", 11., p.modified)))
            .child(
                div()
                    .id("inbox-status")
                    .child(text(status, 11., p.secondary))
                    .when_some(status_help, |d, h| d.tooltip(super::help::help(h, p.dark))),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("inbox-sync")
                    .when(can_sync, |d| d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.sync_cowork(cx))))
                    .child(text(tr("Sync Now"), 11., if can_sync { p.accent } else { p.tertiary })),
            );
        let card = div()
            .id("inbox-card")
            .w(px(380.))
            .flex()
            .flex_col()
            .rounded(px(10.))
            .bg(p.menu)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .font_family(theme::FONT)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .child(footer);
        Some(
            div()
                .id("inbox-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.inbox.open_at = None;
                    cx.notify();
                }))
                .child(deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(card)).with_priority(1))
                .into_any_element(),
        )
    }

    fn inbox_row(&self, i: usize, item: InboxItem, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let unread = !self.inbox.seen.contains(&item.id);
        let approved = item.id.ends_with(ReviewVerdict::Approved.raw());
        let (sym, color) = match item.kind {
            InboxKind::Assigned => ("user", status_style(TaskStatus::Doing).1),
            InboxKind::ReviewRequested => ("eye", status_style(TaskStatus::Review).1),
            InboxKind::ReviewVerdict if approved => ("check", verdict_style(ReviewVerdict::Approved, p).1),
            InboxKind::ReviewVerdict => ("circle-alert", verdict_style(ReviewVerdict::ChangesRequested, p).1),
            InboxKind::Mention => ("at-sign", p.accent),
            InboxKind::Comment => ("message-square-text", system_gray()),
        };
        let actor = self.cowork.person(Some(&item.actor));
        let detail = item.detail.clone();
        div()
            .id(("inbox-row", i))
            .flex()
            .items_start()
            .gap(px(8.))
            .pl(px(8.))
            .pr(px(m::PANEL_PADDING + 4.))
            .py(px(8.))
            .mx(px(4.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .child(div().mt(px(8.)).size(px(6.)).rounded_full().when(unread, |d| d.bg(p.accent)))
            .child(
                div().relative().flex_none().child(avatar(actor.as_ref(), 28., p)).child(
                    div()
                        .absolute()
                        .right(px(-4.))
                        .bottom(px(-4.))
                        .size(px(14.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(color)
                        .border(px(1.5))
                        .border_color(p.menu)
                        .child(icon(sym, 8., theme::white(1., 1.))),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .text_color(p.text)
                                    .when(unread, |d| d.font_weight(FontWeight::SEMIBOLD))
                                    .line_clamp(2)
                                    .child(item.title.clone()),
                            )
                            .child(
                                div()
                                    .id(("inbox-date", i))
                                    .flex_none()
                                    .child(text(relative_date(item.date), 11., p.secondary))
                                    .tooltip(super::help::help(super::task_panel::full_date(item.date), p.dark)),
                            ),
                    )
                    .when(!detail.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(p.secondary).line_clamp(2).child(detail))),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_inbox_item(item.clone(), cx)))
            .into_any_element()
    }
}
