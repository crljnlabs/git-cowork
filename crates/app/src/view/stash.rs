//! StashPanel.swift: a stash's message, author, files (click for the diff),
//! and Pop / Apply / Delete.

use git_cowork_core::i18n::{tr, trf};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::stash::{self, StashContents};

use super::changes::{DiffTarget, Refresh, action_button, neutral_button, primary_button};
use super::parts::{author_block, files_header, message_card};
use super::{HistoryView, text};
use crate::theme::{self, Palette, metrics as m};

impl HistoryView {
    /// RepoModel.stashContents, in the background.
    pub(super) fn load_stash(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(s) = self.repo.stashes.get(ix).cloned() else { return };
        let root = self.repo.path.clone();
        self.stash_contents = None;
        self.details_task = Some(cx.spawn(async move |this, cx| {
            let sha = s.sha.clone();
            let c = cx.background_executor().spawn(async move { stash::contents(&root, &s) }).await;
            this.update(cx, |this, cx| {
                this.stash_contents = c.map(|c| (sha, c));
                cx.notify();
            })
            .ok();
        }));
    }

    /// RepoActions.popStash: with conflicts git keeps the stash; Changes
    /// then says so and offers to drop it.
    pub(super) fn pop_stash(&mut self, selector: String, window: &mut Window, cx: &mut Context<Self>) {
        let sha = self.repo.stashes.iter().find(|s| s.selector == selector).map(|s| s.sha.clone());
        self.run_git("Pop stash", Refresh::All, move |root| stash::pop(root, Some(&selector)), move |this, ok, _, cx| this.note_stash_conflict(ok.is_none(), sha, cx), window, cx);
    }

    pub(super) fn apply_stash(&mut self, selector: String, window: &mut Window, cx: &mut Context<Self>) {
        let sha = self.repo.stashes.iter().find(|s| s.selector == selector).map(|s| s.sha.clone());
        self.run_git("Apply stash", Refresh::All, move |root| stash::apply(root, &selector), move |this, ok, _, cx| this.note_stash_conflict(ok.is_none(), sha, cx), window, cx);
    }

    /// After a failed pop or apply: remembers the stash if git left conflicts.
    pub(super) fn note_stash_conflict(&mut self, failed: bool, sha: Option<String>, cx: &mut Context<Self>) {
        let (true, Some(sha)) = (failed, sha) else { return };
        let root = self.repo.path.clone();
        cx.spawn(async move |this, cx| {
            let st = cx.background_executor().spawn(async move { git_cowork_core::status::WorkingStatus::load(&root) }).await;
            this.update(cx, |this, cx| {
                if !st.conflicted.is_empty() {
                    this.stash_conflict = Some(sha);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// RepoActions.dropStash: asks first.
    pub(super) fn drop_stash(&mut self, selector: String, message: String, cx: &mut Context<Self>) {
        self.ask(
            trf("Delete %@?", &[&selector]),
            message,
            tr("Delete"),
            move |this, window, cx| {
                this.run_git("Delete stash", Refresh::All, move |root| stash::drop(root, &selector), |_, _, _, _| {}, window, cx);
            },
            cx,
        );
    }

    pub(super) fn stash_panel(&self, ix: usize, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = self.repo.stashes.get(ix) else { return div().into_any_element() };
        let pad = px(m::PANEL_PADDING);
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(m::PANEL_HEADER + 1.))
            .px(pad)
            .bg(p.panel_header)
            .border_b_1()
            .border_color(p.separator)
            .child(text(tr("Stash"), 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(text(s.selector.clone(), 13., p.secondary).font_family(theme::MONO));

        let contents: Option<&StashContents> = self.stash_contents.as_ref().filter(|(sha, _)| *sha == s.sha).map(|(_, c)| c);
        let body: AnyElement = match contents {
            None => div().flex_1().into_any_element(),
            Some(c) => {
                let (pop, apply, drop) = (s.selector.clone(), s.selector.clone(), s.selector.clone());
                let message = s.message.clone();
                let busy = self.busy;
                let buttons = div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        primary_button("stash-pop", tr("Pop"), None, p.accent, p)
                            .tooltip(super::help::help(tr("Put the changes back and delete the stash"), p.dark))
                            .when(!busy, |d| d.on_click(cx.listener(move |this, _, window, cx| this.pop_stash(pop.clone(), window, cx)))),
                    )
                    .child(
                        neutral_button("stash-apply", tr("Apply"), p)
                            .tooltip(super::help::help(tr("Put the changes back and keep the stash"), p.dark))
                            .when(!busy, |d| d.on_click(cx.listener(move |this, _, window, cx| this.apply_stash(apply.clone(), window, cx)))),
                    )
                    .child(div().flex_1())
                    .child(action_button("stash-drop", tr("Delete…"), None, p.deleted, p).when(!busy, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| this.drop_stash(drop.clone(), message.clone(), cx)))
                    }));
                let top = div()
                    .flex()
                    .flex_col()
                    .gap(px(m::SECTION_GAP))
                    .p(pad)
                    .bg(p.panel_header)
                    .child(message_card(
                        s.title().unwrap_or(tr("Stashed changes")).to_string(),
                        s.branch().map(|b| trf("On %@", &[&b])),
                        p,
                    ))
                    .child(author_block(&c.author, &c.email, &c.stamp, None, self.parent_links(std::slice::from_ref(&c.parts.base), p, cx), p))
                    .child(buttons);
                let c2 = c.clone();
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(top)
                    .child(files_header(&c.files, self.file_view_controls(p, cx), p))
                    .child(self.file_list(
                        "stash-files",
                        c.files.clone(),
                        move |f| {
                            let (id, parent) = c2.source(f);
                            DiffTarget::Commit { id, parent, file: f.clone() }
                        },
                        p,
                        cx,
                    ))
                    .into_any_element()
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .h_full()
            .bg(p.content)
            .child(header)
            .children(self.working_copy_banner(p, cx))
            .child(body)
            .into_any_element()
    }
}
