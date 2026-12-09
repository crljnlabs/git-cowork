//! The toolbar's "Filter commits" field (RepoView searchText, HistoryCenter,
//! SearchNote): words filter the loaded commits, file: and change: ask git
//! over the whole history, after a pause in typing.

use git_cowork_core::i18n::{tr, trf};
use std::collections::HashSet;
use std::time::Duration;

/// The search field's narrowest (a full toolbar shrinks it to this first).
pub(super) const SEARCH_MIN: f32 = 140.;
/// NSSearchToolbarItem's width when there is room (measured on git-cowork).
pub(super) const SEARCH_WIDTH: f32 = 325.;

use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::query::{self, CommitQuery};

use super::{HistoryView, icon};
use crate::theme::Palette;

pub struct Search {
    pub input: Entity<InputState>,
    /// The same field on the board: "Search tasks" (RepoModel.taskQuery).
    pub task_input: Entity<InputState>,
    /// "Search reviews" (RepoModel.reviewQuery).
    pub review_input: Entity<InputState>,
    /// The sidebar's "Filter (Ctrl+Alt+F)" (SidebarView filter).
    pub sidebar_input: Entity<InputState>,
    pub query: CommitQuery,
    /// Result of the last history search: its key and the commits found.
    pub found: Option<(String, HashSet<String>)>,
    pub running: bool,
    task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl Search {
    pub fn new(window: &mut Window, cx: &mut Context<HistoryView>) -> Search {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Filter commits")));
        let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, _, cx| {
            if let InputEvent::Change = e {
                this.search_changed(cx);
            }
        });
        let task_input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search tasks")));
        let task_sub = cx.subscribe_in(&task_input, window, |_, _, e: &InputEvent, _, cx| {
            if let InputEvent::Change = e {
                cx.notify();
            }
        });
        let review_input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search reviews")));
        let review_sub = cx.subscribe_in(&review_input, window, |_, _, e: &InputEvent, _, cx| {
            if let InputEvent::Change = e {
                cx.notify();
            }
        });
        let sidebar_input = cx.new(|cx| InputState::new(window, cx).placeholder(git_cowork_core::shortcuts::labels(tr("Filter (Ctrl+Alt+F)"))));
        let sidebar_sub = cx.subscribe_in(&sidebar_input, window, |_, _, e: &InputEvent, _, cx| {
            if let InputEvent::Change = e {
                cx.notify();
            }
        });
        Search {
            input,
            task_input,
            review_input,
            sidebar_input,
            query: CommitQuery::default(),
            found: None,
            running: false,
            task: None,
            _subs: vec![sub, task_sub, review_sub, sidebar_sub],
        }
    }

    pub fn filtering(&self) -> bool {
        !self.query.is_empty()
    }

    /// The loaded commits the query shows, None when not filtering.
    pub fn visible(&self, commits: &[git_cowork_core::git::Commit]) -> Option<Vec<usize>> {
        if !self.filtering() {
            return None;
        }
        let key = self.query.history_key();
        let found = self.found.as_ref().filter(|(k, _)| Some(k) == key.as_ref()).map(|(_, f)| f);
        Some(query::filter(commits, &self.query, found))
    }
}

impl HistoryView {
    pub(super) fn search_changed(&mut self, cx: &mut Context<Self>) {
        let q = CommitQuery::new(&self.search.input.read(cx).value());
        if q == self.search.query {
            return;
        }
        let new_key = q.history_key();
        self.search.query = q.clone();
        if new_key.is_some() && self.search.found.as_ref().map(|(k, _)| k) != new_key.as_ref() {
            self.run_history_search(cx);
        } else if new_key.is_none() {
            self.search.task = None;
            self.search.running = false;
        }
        self.rebuild_rows();
        cx.notify();
    }

    /// file: / change: through git log; again when the history changed.
    pub(super) fn run_history_search(&mut self, cx: &mut Context<Self>) {
        let q = self.search.query.clone();
        let Some(key) = q.history_key() else { return };
        let root = self.repo.path.clone();
        self.search.running = true;
        self.search.task = Some(cx.spawn(async move |this, cx| {
            // Still typing: wait for a pause before starting git.
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let ids = cx.background_executor().spawn(async move { query::search_history(&root, &q) }).await;
            this.update(cx, |this, cx| {
                if this.search.query.history_key().as_ref() != Some(&key) {
                    return;
                }
                this.search.found = Some((key, ids.into_iter().collect()));
                this.search.running = false;
                this.rebuild_rows();
                cx.notify();
            })
            .ok();
        }));
    }

    pub(super) fn search_field(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let input = match self.center {
            super::CenterMode::Board => self.search.task_input.clone(),
            super::CenterMode::Reviews => self.search.review_input.clone(),
            super::CenterMode::History => self.search.input.clone(),
        };
        let board = self.center != super::CenterMode::History;
        let has_text = !input.read(cx).value().is_empty();
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            // NSSearchToolbarItem: narrower when the toolbar is full, down
            // to the magnifier, never past the window's edge.
            .w(px(SEARCH_WIDTH))
            .min_w(px(SEARCH_MIN))
            .flex_shrink(1.)
            .overflow_hidden()
            // Theme.Metrics.buttonHeight, as measured on git-cowork's.
            .h(px(22.))
            .px(px(8.))
            .ml(px(6.))
            .rounded(px(7.))
            .bg(p.control)
            .text_size(px(13.))
            .child(icon("search", 14., p.secondary))
            .child(div().flex_1().min_w_0().child(Input::new(&input)))
            .when(has_text, |d| {
                d.child(
                    div()
                        .id("search-clear")
                        .cursor_pointer()
                        .child(icon("circle-x", 14., p.secondary))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            input.update(cx, |s, cx| s.set_value("", window, cx));
                            // set_value doesn't send Change.
                            if board {
                                cx.notify();
                            } else {
                                this.search_changed(cx);
                            }
                        })),
                )
            })
    }

    /// SearchNote: in place of the list when a search shows no rows.
    /// RepoView.EmptyRepoState: a repository without any commit (a fresh
    /// `git init`, or a clone of an empty one). One button makes the first
    /// commit, with a README if needed.
    pub(super) fn empty_repo_state(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.repo.status.head_oid.is_some() || !self.repo.commits.is_empty() {
            return None;
        }
        let button = super::changes::primary_button("initial-commit", tr("Create Initial Commit"), None, p.accent, p)
            .on_click(cx.listener(|this, _, window, cx| this.make_initial_commit(window, cx)));
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .bg(p.content)
                .child(super::changes::empty_state_with(
                    "sparkles",
                    tr("No commits yet"),
                    Some(tr("Make the first commit to start the history. If there's no README.md yet, git-cowork adds one with the repository's name.").into()),
                    Some(360.),
                    Some(button.into_any_element()),
                    p,
                ))
                .into_any_element(),
        )
    }

    pub(super) fn search_note(&self, p: &Palette) -> Option<AnyElement> {
        let q = &self.search.query;
        if q.is_empty() || !self.rows.rows.is_empty() {
            return None;
        }
        let (title, message) = if q.searches_history() {
            if self.search.running {
                (tr("Searching the whole history…").to_string(), None)
            } else {
                let m = match (&q.file, &q.change, q.text.is_empty()) {
                    (Some(f), None, true) => trf("No commit on any branch changed a file with “%@” in its path.", &[&f]),
                    (None, Some(c), true) => trf("No commit on any branch added or removed “%@”.", &[&c]),
                    _ => tr("No commit on any branch matches every part of the search.").to_string(),
                };
                (tr("No commits found").to_string(), Some(m))
            }
        } else {
            let n = self.repo.commits.len();
            (
                tr("No commits match").to_string(),
                Some(trf("Words look at the message, author and SHA of the newest %lld commits.\n\nType file:name to find commits that changed a file, or change:text to find commits that added or removed that text, anywhere in the history.", &[&n])),
            )
        };
        Some(
            div()
                .absolute()
                .top(px(crate::theme::metrics::PANEL_HEADER + 1.))
                .left_0()
                .right_0()
                .bottom_0()
                .flex()
                .bg(p.content)
                // HistoryCenter: EmptyState(messageWidth: 420).
                .child(super::changes::empty_state_with("search", title, message.map(SharedString::from), Some(420.), None, p))
                .into_any_element(),
        )
    }
}
