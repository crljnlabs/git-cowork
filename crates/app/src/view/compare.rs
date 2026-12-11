//! Compare (this app's own; the Mac app has none): two states of the
//! repository, commits, branches or tags, side by side as the files that
//! differ; a click opens a file's diff in the diff view.
//!
//! Two ways in: ⌘-click (Ctrl-click on Linux and Windows) a second commit
//! in the history, or "Mark … for Comparison" in a commit's, branch's or
//! tag's menu, then "Compare with …" on another. Branches are kept by name,
//! so after a fetch the comparison shows where they are now.

use git_cowork_core::i18n::{tr, trf};

use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::compare::{self, Comparison};
use git_cowork_core::history::HistoryRow;
use git_cowork_core::status::FileChange;

use super::changes::DiffTarget;
use super::menu::MenuItem;
use super::{CenterMode, HistoryView, help, icon, parts, text};
use crate::theme::{self, Palette, alpha, metrics as m};

/// One side: what git resolves (a full ref name or a sha) and what people read.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Side {
    pub rev: String,
    pub label: String,
    pub icon: &'static str,
}

impl Side {
    pub fn branch(name: &str) -> Side {
        Side { rev: format!("refs/heads/{name}"), label: name.to_string(), icon: "git-branch" }
    }
    pub fn remote_branch(full: &str) -> Side {
        Side { rev: format!("refs/remotes/{full}"), label: full.to_string(), icon: "cloud" }
    }
    pub fn tag(name: &str) -> Side {
        Side { rev: format!("refs/tags/{name}"), label: name.to_string(), icon: "tag" }
    }
    pub fn commit(sha: &str) -> Side {
        Side { rev: sha.to_string(), label: sha.chars().take(7).collect(), icon: "git-commit-horizontal" }
    }
}

pub(super) struct CompareState {
    pub from: Side,
    pub to: Side,
    /// An ancestor of the other side becomes `from`; off once swapped by hand.
    auto: bool,
    /// Only what `to` changed since the commit both share.
    since_base: bool,
    pub result: Option<Result<Comparison, String>>,
    _task: Option<Task<()>>,
}

impl CompareState {
    fn key(&self) -> (String, String, bool, bool) {
        (self.from.rev.clone(), self.to.rev.clone(), self.auto, self.since_base)
    }

    fn done(&self) -> Option<&Comparison> {
        self.result.as_ref()?.as_ref().ok()
    }
}

impl HistoryView {
    /// The checked-out branch (by name), or the commit HEAD is on.
    fn head_side(&self) -> Side {
        match self.repo.status.branch.as_deref() {
            Some(b) => Side::branch(b),
            None => Side::commit(&self.repo.head_id),
        }
    }

    pub(super) fn start_compare(&mut self, from: Side, to: Side, cx: &mut Context<Self>) {
        self.compare_mark = None;
        self.open_diff = None;
        self.compare = Some(CompareState { from, to, auto: true, since_base: false, result: None, _task: None });
        self.load_compare(cx);
    }

    /// Runs the comparison again: after a change of sides or mode, and after
    /// a reload (a fetch may have moved a branch).
    pub(super) fn load_compare(&mut self, cx: &mut Context<Self>) {
        let root = self.repo.path.clone();
        let Some(c) = self.compare.as_mut() else { return };
        let key = c.key();
        let (a, b, auto, since) = key.clone();
        c._task = Some(cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { compare::compare(&root, &a, &b, auto, since) }).await;
            this.update(cx, |this, cx| {
                let Some(c) = this.compare.as_mut().filter(|c| c.key() == key) else { return };
                if r.as_ref().is_ok_and(|r| r.swapped) {
                    std::mem::swap(&mut c.from, &mut c.to);
                }
                c.result = Some(r);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Leaves the comparison, and closes a diff opened from it.
    pub(super) fn end_compare(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.compare.take() else { return };
        if let (Some(r), Some(DiffTarget::Commit { id, parent, .. })) = (c.done(), self.open_diff.as_ref().map(|d| &d.target))
            && *id == r.to
            && parent.as_deref() == Some(r.base.as_str())
        {
            self.open_diff = None;
        }
        cx.notify();
    }

    /// The comparison's files when the diff `id` against `parent` is one of
    /// them (the diff header steps through these).
    pub(super) fn compare_files(&self, id: &str, parent: Option<&str>) -> Option<Vec<FileChange>> {
        let r = self.compare.as_ref()?.done()?;
        (r.to == id && parent == Some(r.base.as_str())).then(|| r.files.clone())
    }

    /// Whether the history row's commit is one of the compared two.
    pub(super) fn in_compare(&self, sha: &str) -> bool {
        self.compare.as_ref().and_then(|c| c.done()).is_some_and(|r| r.from == sha || r.to == sha)
    }

    /// ⌘-click (Ctrl-click) on a commit row: compare it with the selected
    /// commit, or make it the other side of the open comparison. False when
    /// there's nothing to compare it with; then it's a plain click.
    pub(super) fn compare_click(&mut self, ix: usize, cx: &mut Context<Self>) -> bool {
        let Some(HistoryRow::Commit(i)) = self.rows.rows.get(ix).cloned() else { return false };
        let to = Side::commit(&self.repo.commits[i].id);
        if let Some(c) = self.compare.as_ref() {
            if c.from.rev != to.rev {
                let from = c.from.clone();
                self.start_compare(from, to, cx);
            }
            return true;
        }
        let Some(HistoryRow::Commit(j)) = self.selected.and_then(|r| self.rows.rows.get(r)).cloned() else { return false };
        if i == j {
            return false;
        }
        let from = Side::commit(&self.repo.commits[j].id);
        self.start_compare(from, to, cx);
        true
    }

    /// "Compare with …" and "Mark … for Comparison", for a ref or commit menu.
    pub(super) fn compare_items(&self, side: Side) -> Vec<MenuItem> {
        let mut v = Vec::new();
        let mark = self.compare_mark.clone();
        if let Some(m) = mark.clone().filter(|m| m.rev != side.rev) {
            let s = side.clone();
            v.push(MenuItem::new(trf("Compare with %@", &[&m.label]), move |this, _, cx| this.start_compare(m, s, cx)));
        }
        let head = self.head_side();
        if head.rev != side.rev && mark.as_ref().is_none_or(|m| m.rev != head.rev) {
            let s = side.clone();
            v.push(MenuItem::new(trf("Compare with %@", &[&head.label]), move |this, _, cx| this.start_compare(head, s, cx)));
        }
        if mark.is_some_and(|m| m.rev == side.rev) {
            v.push(MenuItem::new(tr("Unmark for Comparison"), |this, _, cx| {
                this.compare_mark = None;
                cx.notify();
            }));
        } else {
            let label = side.label.clone();
            v.push(MenuItem::new(trf("Mark %@ for Comparison", &[&label]), move |this, _, cx| {
                this.compare_mark = Some(side);
                cx.notify();
            }));
        }
        v
    }

    /// The marked side, in the status bar, until it is used or cleared.
    pub(super) fn compare_mark_chip(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.compare_mark.as_ref()?;
        Some(
            div()
                .id("compare-mark")
                .flex()
                .items_center()
                .gap(px(4.))
                .child(icon("git-compare", 11., p.accent))
                .child(text(trf("%@ marked for comparison", &[&m.label]), 11., p.secondary))
                .child(
                    div()
                        .id("compare-mark-clear")
                        .cursor_pointer()
                        .child(icon("x", 10., p.secondary))
                        .tooltip(help::help(tr("Unmark for Comparison").to_string(), p.dark))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.compare_mark = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// The inspector while comparing: the two sides, what differs, the files.
    pub(super) fn compare_panel(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.center != CenterMode::History {
            return None;
        }
        let c = self.compare.as_ref()?;
        let pad = px(m::PANEL_PADDING);
        let button = |id: &'static str, ic: &'static str, tip: &str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .child(icon(ic, 14., p.secondary))
                .tooltip(help::help(tip.to_string(), p.dark))
        };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(m::PANEL_HEADER + 1.))
            .px(pad)
            .bg(p.panel_header)
            .border_b_1()
            .border_color(p.separator)
            .child(text(tr("Compare"), 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(div().flex_1())
            .child(button("compare-swap", "arrow-up-down", tr("Swap the two sides")).on_click(cx.listener(|this, _, _, cx| {
                if let Some(c) = this.compare.as_mut() {
                    std::mem::swap(&mut c.from, &mut c.to);
                    c.auto = false;
                }
                this.open_diff = None;
                this.load_compare(cx);
            })))
            .child(button("compare-close", "x", tr("Stop comparing (Esc)")).on_click(cx.listener(|this, _, _, cx| this.end_compare(cx))));

        let done = c.done();
        let side_row = |what: &'static str, s: &Side, sha: Option<&str>| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .min_w_0()
                .child(div().w(px(36.)).flex_none().child(text(what, 11., p.secondary)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .min_w_0()
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(alpha(p.accent, 0.12))
                        .child(icon(s.icon, 11., p.text))
                        .child(text(s.label.clone(), 12., p.text).font_weight(FontWeight::MEDIUM).min_w_0().truncate()),
                )
                .when_some(sha.filter(|_| s.icon != "git-commit-horizontal"), |d, sha| d.child(text(sha.chars().take(7).collect::<String>(), 11., p.secondary).font_family(theme::MONO).flex_none()))
                .when_some(sha.and_then(|sha| self.repo.commits.iter().find(|c| c.id == sha)), |d, commit| {
                    d.child(text(commit.subject.clone(), 11., p.secondary).min_w_0().truncate())
                })
        };
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(pad)
            .bg(p.panel_header)
            .child(side_row(tr("From"), &c.from, done.map(|r| r.from.as_str())))
            .child(side_row(tr("To"), &c.to, done.map(|r| r.to.as_str())));
        match &c.result {
            None => card = card.child(text(tr("Loading…"), 11., p.secondary)),
            Some(Err(e)) => card = card.child(text(e.clone(), 11., p.deleted).line_height(px(14.))),
            Some(Ok(r)) => {
                let line = if r.from == r.to {
                    tr("Both are the same commit.").to_string()
                } else {
                    match (r.only_from, r.only_to) {
                        (0, n) => trf("Commits only in %@: %lld", &[&c.to.label, &n]),
                        (n, 0) => trf("Commits only in %@: %lld", &[&c.from.label, &n]),
                        (a, b) => trf("Commits only in %@: %lld, only in %@: %lld", &[&c.to.label, &b, &c.from.label, &a]),
                    }
                };
                card = card.child(text(line, 11., p.secondary).line_height(px(14.)));
            }
        }
        let since = c.since_base;
        card = card.child(
            div()
                .id("compare-since-base")
                .flex()
                .items_center()
                .gap(px(6.))
                .cursor_pointer()
                .child(super::sheets::check_box(since, p))
                .child(text(trf("Only what %@ changed since they split", &[&c.to.label]), 12., p.text).min_w_0().truncate())
                .tooltip(help::help(tr("As a pull request shows it: changes made meanwhile on the other side are left out.").to_string(), p.dark))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(c) = this.compare.as_mut() {
                        c.since_base = !c.since_base;
                    }
                    this.open_diff = None;
                    this.load_compare(cx);
                })),
        );

        let files = done.map(|r| r.files.clone()).unwrap_or_default();
        let files_header = parts::files_header(&files, self.file_view_controls(p, cx), p);
        let body: AnyElement = match done {
            Some(r) if r.files.is_empty() => div().p(pad).child(text(tr("No differences in the files."), 11., p.secondary)).into_any_element(),
            Some(r) => {
                let (to, base) = (r.to.clone(), r.base.clone());
                self.file_list("compare-files", files, move |f| DiffTarget::Commit { id: to.clone(), parent: Some(base.clone()), file: f.clone() }, p, cx).into_any_element()
            }
            None => div().into_any_element(),
        };
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w_full()
                .h_full()
                .bg(p.content)
                .child(header)
                .child(card)
                .child(files_header)
                .child(body)
                .into_any_element(),
        )
    }
}
