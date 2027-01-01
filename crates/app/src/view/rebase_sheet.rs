//! Interactive Rebase… (this app's own): the commits from the one clicked up
//! to HEAD, newest on top as in the history, each with what to do with it.
//! core::rebase runs it; a conflict stops it like any other rebase, and the
//! card above the changes continues, skips or aborts.

use git_cowork_core::i18n::{tr, trf};

use gpui_kit::base::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::rebase::{self, Action, Plan};
use git_cowork_core::run::GitError;

use super::changes::Refresh;
use super::sheets::{field_frame, popup, push_button};
use super::{HistoryView, icon, text};
use crate::theme::{self, Palette, alpha};

actions!(rebase, [RebaseUp, RebaseDown, RebaseMoveUp, RebaseMoveDown, RebaseCancel, RebaseStart]);

pub fn bind_rebase_keys(cx: &mut App) {
    let sheet = Some("RebaseSheet");
    // Not while the message is typed: there they move the cursor.
    let list = Some("RebaseSheet && !Input");
    cx.bind_keys([
        KeyBinding::new("up", RebaseUp, list),
        KeyBinding::new("down", RebaseDown, list),
        KeyBinding::new("alt-up", RebaseMoveUp, list),
        KeyBinding::new("alt-down", RebaseMoveDown, list),
        KeyBinding::new("escape", RebaseCancel, sheet),
        KeyBinding::new(git_cowork_core::shortcuts::binding("ctrl-enter"), RebaseStart, sheet),
    ]);
}

pub enum RebaseEvent {
    Start(Plan),
    Cancel,
}

#[derive(Clone)]
struct DraggedStep {
    from: usize,
    subject: SharedString,
    dark: bool,
}

impl Render for DraggedStep {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = if self.dark { Palette::dark() } else { Palette::light() };
        div().px(px(10.)).py(px(4.)).rounded(px(6.)).bg(p.menu).border_1().border_color(p.accent).shadow_md().font_family(theme::FONT).child(text(self.subject.clone(), 13., p.text))
    }
}

pub struct RebaseSheet {
    force_dark: Option<bool>,
    branch: String,
    plan: Plan,
    /// The messages as they are, by commit.
    messages: std::collections::HashMap<String, String>,
    /// In `plan.steps` (oldest first).
    selected: usize,
    /// The action picker open for this step.
    picking: Option<(usize, Point<Pixels>)>,
    message: Entity<TextareaState>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _sub: Subscription,
}

impl EventEmitter<RebaseEvent> for RebaseSheet {}

fn title(a: Action) -> &'static str {
    match a {
        Action::Pick => tr("Keep"),
        Action::Reword => tr("Reword"),
        Action::Squash => tr("Squash"),
        Action::Fixup => tr("Fixup"),
        Action::Drop => tr("Drop"),
    }
}

fn explain(a: Action) -> &'static str {
    match a {
        Action::Pick => tr("as it is"),
        Action::Reword => tr("with a new message"),
        Action::Squash => tr("into the one below, both messages"),
        Action::Fixup => tr("into the one below, without its message"),
        Action::Drop => tr("remove the commit"),
    }
}

impl RebaseSheet {
    fn new(plan: Plan, branch: String, force_dark: Option<bool>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| TextareaState::new(window, cx).placeholder(tr("Commit message")).rows(5));
        let sub = cx.subscribe(&message, |this, st, e: &InputEvent, cx| {
            if let InputEvent::Change = e
                && let Some(s) = this.plan.steps.get_mut(this.selected).filter(|s| s.action == Action::Reword)
            {
                s.message = st.read(cx).value().to_string();
                cx.notify();
            }
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let messages = plan.steps.iter().map(|s| (s.sha.clone(), s.message.clone())).collect();
        Self { force_dark, branch, selected: 0, plan, messages, picking: None, message, focus, scroll: ScrollHandle::new(), _sub: sub }
    }

    fn select(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = ix;
        if self.plan.steps[ix].action == Action::Reword {
            let text = self.plan.steps[ix].message.clone();
            self.message.update(cx, |m, cx| m.set_value(&text, window, cx));
        }
        self.scroll.scroll_to_item(self.plan.steps.len() - 1 - ix);
        cx.notify();
    }

    fn set(&mut self, ix: usize, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        self.picking = None;
        let s = &mut self.plan.steps[ix];
        if s.action != action {
            s.action = action;
            s.message = self.messages[&s.sha].clone();
        }
        self.select(ix, window, cx);
        if action == Action::Reword {
            self.message.update(cx, |m, cx| m.focus(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
    }

    /// Puts the step at `from` where the one at `to` is.
    fn move_step(&mut self, from: usize, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        if from < self.plan.steps.len() && to < self.plan.steps.len() {
            let s = self.plan.steps.remove(from);
            self.plan.steps.insert(to, s);
            self.select(to, window, cx);
        }
    }

    /// `by` in the list as shown: up is towards the newest.
    fn step(&mut self, up: bool, carry: bool, window: &mut Window, cx: &mut Context<Self>) {
        let to = if up { self.selected + 1 } else { self.selected.wrapping_sub(1) };
        if to >= self.plan.steps.len() {
        } else if carry {
            self.move_step(self.selected, to, window, cx);
        } else {
            self.select(to, window, cx);
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if rebase::problem(&self.plan.steps).is_none() {
            cx.emit(RebaseEvent::Start(self.plan.clone()));
        }
    }

    fn row(&self, ix: usize, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let s = &self.plan.steps[ix];
        let (selected, dropped) = (ix == self.selected, s.action == Action::Drop);
        let into = matches!(s.action, Action::Squash | Action::Fixup);
        let drag = DraggedStep { from: ix, subject: s.subject().to_string().into(), dark: p.dark };
        let accent = p.accent;
        div()
            .id(("rebase-step", ix))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .px(px(8.))
            .rounded(px(6.))
            .when(selected, |d| d.bg(p.selection))
            .when(!selected, |d| d.hover(|s| s.bg(p.hover)))
            .child(icon("grip-vertical", 13., p.tertiary))
            .child(popup("rebase-action", title(s.action).to_string(), p).id(("rebase-action", ix)).flex_none().w(px(128.)).justify_between().on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.select(ix, window, cx);
                this.picking = Some((ix, ev.position()));
                cx.notify();
            })))
            .when(into, |d| d.child(icon("corner-left-down", 13., p.secondary)))
            .child(text(s.subject().to_string(), 13., if dropped { p.tertiary } else { p.text }).flex_1().min_w_0().truncate().when(dropped, |d| d.line_through()))
            .child(text(s.sha[..7].to_string(), 11., p.secondary).font_family(theme::MONO).flex_none())
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.select(ix, window, cx);
            }))
            .on_drag(drag, |d: &DraggedStep, _, _, cx| cx.new(|_| d.clone()))
            .drag_over::<DraggedStep>(move |s, _, _, _| s.bg(alpha(accent, 0.18)))
            .on_drop(cx.listener(move |this, d: &DraggedStep, window, cx| this.move_step(d.from, ix, window, cx)))
    }

    fn picker(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (ix, at) = self.picking?;
        let mut card = div().flex().flex_col().p(px(5.)).rounded(px(10.)).bg(p.menu).border_1().border_color(p.separator).shadow_lg().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (i, a) in Action::ALL.into_iter().enumerate() {
            card = card.child(
                div()
                    .id(("rebase-pick", i))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(24.))
                    .px(px(9.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(text(title(a), 13., p.text).w(px(84.)))
                    .child(text(explain(a), 11., p.secondary).whitespace_nowrap())
                    .on_click(cx.listener(move |this, _, window, cx| this.set(ix, a, window, cx))),
            );
        }
        let close = cx.listener(|this, _: &MouseDownEvent, _, cx| {
            this.picking = None;
            cx.notify();
        });
        Some(
            div()
                .id("rebase-pick-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(MouseButton::Left, close)
                .child(deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(card)))
                .into_any_element(),
        )
    }
}

impl Render for RebaseSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = super::palette_for(self.force_dark, window);
        theme::match_text_fields(&p, cx);
        let small = |t: String, c: Rgba| text(t, 11., c).line_height(px(14.));
        let problem = rebase::problem(&self.plan.steps);
        let mut list = div().id("rebase-steps").flex().flex_col().gap(px(1.)).p(px(4.)).min_h_0().max_h(px(360.)).overflow_y_scroll().track_scroll(&self.scroll).rounded(px(8.)).bg(p.card_fill);
        for ix in (0..self.plan.steps.len()).rev() {
            list = list.child(self.row(ix, &p, cx));
        }
        let rewording = self.plan.steps[self.selected].action == Action::Reword;
        let ok = problem.is_none();
        let card = div()
            .id("rebase-card")
            .w(px(640.))
            .max_h(relative(0.9))
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .rounded(px(12.))
            .bg(p.content)
            .border_1()
            .border_color(p.separator)
            .shadow_lg()
            .child(text(trf("Rebase %@", &[&self.branch]), 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(small(tr("Newest on top. Drag to reorder, or ⌥↑ and ⌥↓. Keys: K keep, R reword, S squash, F fixup, D drop.").into(), p.secondary))
            .child(list)
            .when(rewording, |d| d.child(field_frame(&p).flex_none().px(px(7.)).py(px(4.)).text_size(px(13.)).text_color(p.text).child(div().flex_1().min_w_0().child(Textarea::new(&self.message)))))
            .when(self.plan.pushed, |d| d.child(div().flex().gap(px(6.)).child(icon("triangle-alert", 13., p.readable_tint(p.modified))).child(small(tr("Some of these commits are pushed already. Afterwards you need a force push, and others have to catch up.").into(), p.text).flex_1().min_w_0())))
            .children(problem.map(|t| small(t.into(), p.deleted)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().flex_1())
                    .child(push_button("rebase-cancel", tr("Cancel"), false, true, &p).on_click(cx.listener(|_, _, _, cx| cx.emit(RebaseEvent::Cancel))))
                    .child(push_button("rebase-start", tr("Start Rebase"), true, ok, &p).when(ok, |d| d.on_click(cx.listener(|this, _, _, cx| this.start(cx))))),
            );
        div()
            .id("rebase-backdrop")
            .occlude()
            .track_focus(&self.focus)
            .key_context("RebaseSheet")
            .on_action(cx.listener(|this, _: &RebaseUp, window, cx| this.step(true, false, window, cx)))
            .on_action(cx.listener(|this, _: &RebaseDown, window, cx| this.step(false, false, window, cx)))
            .on_action(cx.listener(|this, _: &RebaseMoveUp, window, cx| this.step(true, true, window, cx)))
            .on_action(cx.listener(|this, _: &RebaseMoveDown, window, cx| this.step(false, true, window, cx)))
            .on_action(cx.listener(|this, _: &RebaseStart, _, cx| this.start(cx)))
            .on_action(cx.listener(|this, _: &RebaseCancel, _, cx| {
                if this.picking.take().is_some() {
                    cx.notify();
                } else {
                    cx.emit(RebaseEvent::Cancel);
                }
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if !this.focus.is_focused(window) || ev.keystroke.modifiers.modified() {
                    return;
                }
                let action = match ev.keystroke.key.as_str() {
                    "k" => Action::Pick,
                    "r" => Action::Reword,
                    "s" => Action::Squash,
                    "f" => Action::Fixup,
                    "d" => Action::Drop,
                    _ => return,
                };
                // Or the letter would also be typed into the message.
                window.prevent_default();
                cx.stop_propagation();
                this.set(this.selected, action, window, cx);
            }))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_center()
            .bg(alpha(theme::rgb(0., 0., 0.), 0.15))
            .font_family(theme::FONT)
            .text_color(p.text)
            .child(card)
            .children(self.picker(&p, cx))
    }
}

impl HistoryView {
    /// "Interactive Rebase from Here…" on a commit.
    pub(super) fn open_rebase(&mut self, sha: String, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.repo.path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let plan = cx.background_executor().spawn(async move { rebase::load(&root, &sha) }).await;
            this.update_in(cx, |this, window, cx| match plan {
                Err(e) => this.inform(tr("Can't rebase from here").into(), e, cx),
                Ok(plan) => {
                    let (branch, force_dark) = (this.current(), this.force_dark);
                    let sheet = cx.new(|cx| RebaseSheet::new(plan, branch, force_dark, window, cx));
                    let sub = cx.subscribe_in(&sheet, window, |this, _, e: &RebaseEvent, window, cx| {
                        this.rebase = None;
                        let focus = this.focus_handle();
                        window.focus(&focus, cx);
                        if let RebaseEvent::Start(plan) = e {
                            let plan = plan.clone();
                            let job = move |root: &std::path::Path| rebase::start(root, &plan).map_err(|message| GitError { args: vec!["rebase".into(), "-i".into()], message });
                            this.run_git(tr("Interactive rebase"), Refresh::All, job, |_, _, _, _| {}, window, cx);
                        }
                        cx.notify();
                    });
                    this.rebase = Some((sheet, sub));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}
