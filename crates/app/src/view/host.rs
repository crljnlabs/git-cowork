//! HostStatus.swift and RepoHosting.swift: open pull requests and CI of a
//! repository on its host. One per repository (host and path): every tab of
//! it shares the same entity, so they don't each ask the host.
//!
//! Asking the host needs a signed-in account (not ported yet); until then a
//! status says "signed out". GIT_COWORK_DEBUG_HOST=1 fills in the Mac's
//! sample data (DebugSnapshot.applyHostDemo), "sheet" also opens Create
//! Pull Request.

use std::collections::HashMap;

use gpui_kit::*;

use git_cowork_core::git::{SidebarHost, SidebarHostState};
use git_cowork_core::host::{CICheck, CIResult, CIState, HostAccount, HostPull};
use git_cowork_core::remote_links::{HostKind, RemoteLinks};

use crate::theme::Palette;

pub struct HostStatus {
    pub links: RemoteLinks,
    pub state: SidebarHostState,
    pub pulls: Vec<HostPull>,
    /// By full commit id; only commits something asked about.
    pub ci: HashMap<String, CIResult>,
    /// The account this repository uses on the host.
    pub account: Option<HostAccount>,
    /// Sample data (GIT_COWORK_DEBUG_HOST): no account needed.
    pub demo: bool,
}

/// Every repository's status, by "kind:host/path".
#[derive(Default)]
struct HostStatuses(HashMap<String, Entity<HostStatus>>);

impl Global for HostStatuses {}

impl HostStatus {
    /// HostStatus.of: the shared status for a remote. None for a host of unknown kind.
    pub fn of(links: &RemoteLinks, cx: &mut App) -> Option<Entity<HostStatus>> {
        let kind = links.kind?;
        let key = format!("{}:{}/{}", kind_name(kind), links.host, links.path).to_lowercase();
        if let Some(e) = cx.default_global::<HostStatuses>().0.get(&key) {
            return Some(e.clone());
        }
        let links = links.clone();
        let e = cx.new(|_| HostStatus { links, state: SidebarHostState::SignedOut, pulls: Vec::new(), ci: HashMap::new(), account: None, demo: false });
        cx.default_global::<HostStatuses>().0.insert(key, e.clone());
        Some(e)
    }

    /// The open request from this branch of this repository.
    pub fn pull_for_branch(&self, name: &str) -> Option<&HostPull> {
        self.pulls.iter().find(|p| !p.is_from_fork && p.branch == name)
    }

    pub fn ci_state(&self, sha: &str) -> Option<CIState> {
        self.ci.get(sha).and_then(|r| r.state())
    }

    /// HostStatus.createPull. Talking to the host comes with signing in;
    /// until then there is never an account, as in the Mac's demo.
    pub fn create_pull(&self, _title: &str, _description: &str, _branch: &str, _base: &str, _draft: bool) -> Result<HostPull, String> {
        let Some(account) = &self.account else { return Err(no_token(&self.links.host)) };
        Err(no_token(&account.host))
    }

    pub fn can_create_pulls(&self) -> bool {
        self.demo || self.account.is_some()
    }

    pub fn is_gitlab(&self) -> bool {
        self.links.kind == Some(HostKind::Gitlab)
    }

    /// What the sidebar shows.
    pub fn sidebar(&self) -> SidebarHost {
        let ci = self.pulls.iter().filter_map(|p| Some((p.head_sha.clone(), self.ci_state(&p.head_sha)?))).collect();
        SidebarHost { state: self.state.clone(), pulls: self.pulls.clone(), ci, gitlab: self.is_gitlab() }
    }

    /// HostStatus.showDemo.
    pub fn show_demo(&mut self, pulls: Vec<HostPull>, ci: HashMap<String, CIResult>, cx: &mut Context<Self>) {
        self.demo = true;
        self.pulls = pulls;
        self.ci = ci;
        self.state = SidebarHostState::Ready;
        cx.notify();
    }
}

fn kind_name(k: HostKind) -> &'static str {
    match k {
        HostKind::Github => "github",
        HostKind::Gitlab => "gitlab",
        HostKind::Gitea => "gitea",
    }
}

/// DebugSnapshot.applyHostDemo: three pull requests from the first local
/// branches (the third a draft) and CI on the first two and the base.
/// `branches` are (name, tip, subject) without the base branch.
pub fn demo_data(branches: &[(String, String, String)], base: &str, base_tip: Option<&str>) -> (Vec<HostPull>, HashMap<String, CIResult>) {
    let pulls = branches
        .iter()
        .take(3)
        .enumerate()
        .map(|(n, (name, tip, subject))| HostPull {
            number: 12 + n as i64,
            title: if subject.is_empty() { name.clone() } else { subject.clone() },
            author: "anna".into(),
            branch: name.clone(),
            base: base.into(),
            head_sha: tip.clone(),
            web_url: Some(format!("https://example.com/pull/{}", 12 + n)),
            is_draft: n == 2,
            is_from_fork: false,
        })
        .collect();
    let check = |name: &str, state| CICheck::new(name, state, Some("https://example.com/run"));
    let mut ci = HashMap::new();
    if let Some((_, tip, _)) = branches.first() {
        ci.insert(tip.clone(), CIResult::new(vec![check("build", CIState::Success), check("test", CIState::Failure), check("lint", CIState::Success)]));
    }
    if let Some((_, tip, _)) = branches.get(1) {
        ci.insert(tip.clone(), CIResult::new(vec![check("build", CIState::Pending), check("lint", CIState::Success)]));
    }
    if let Some(tip) = base_tip {
        ci.insert(tip.to_string(), CIResult::new(vec![check("build", CIState::Success)]));
    }
    (pulls, ci)
}

/// CIState.symbol / .color / .title (HostMarks): lucide stand-ins for the
/// filled SF Symbols.
pub fn ci_style(s: CIState, p: &Palette) -> (&'static str, Rgba, &'static str) {
    match s {
        CIState::Success => ("circle-check", p.added, "Passed"),
        CIState::Failure => ("circle-x", p.deleted, "Failed"),
        CIState::Pending => ("clock", p.modified, "Running"),
    }
}

/// CIIcon: a filled circle in the state's color with a white glyph
/// (xmark.circle.fill, checkmark.circle.fill, clock.fill).
pub fn ci_badge(state: CIState, size: f32, opacity: f32, p: &Palette) -> gpui_kit::Div {
    use gpui_kit::prelude::*;
    let (_, c, _) = ci_style(state, p);
    let glyph = match state {
        CIState::Success => "check",
        CIState::Failure => "x",
        CIState::Pending => "clock",
    };
    gpui_kit::div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(gpui_kit::px(size))
        .rounded_full()
        .bg(crate::theme::alpha(c, opacity))
        .child(super::icon(glyph, size * 0.72, crate::theme::white(1., opacity)))
}

/// CIResult.summary: "1 failed, 4 passed".
pub fn ci_summary(r: &CIResult) -> String {
    let mut parts = Vec::new();
    for (state, word) in [(CIState::Failure, "failed"), (CIState::Pending, "running"), (CIState::Success, "passed")] {
        let n = r.count(state);
        if n > 0 {
            parts.push(format!("{n} {word}"));
        }
    }
    parts.join(", ")
}

/// PullChip's color: accent when open, grey for a draft.
pub fn pull_color(pull: &HostPull, p: &Palette) -> Rgba {
    if pull.is_draft { p.secondary } else { p.accent }
}

// ------------------------------------------------------------ inspector

use std::collections::HashSet;

use gpui_kit::prelude::*;

use super::{cowork_parts, help, icon, text, HistoryView};
use crate::theme;

/// linkableBranchNames: local branches, and remote ones with and without
/// the remote's name. Tags don't count.
pub fn linkable_branch_names(refs: &[git_cowork_core::git::RefLabel]) -> HashSet<String> {
    use git_cowork_core::git::RefKind;
    let mut names = HashSet::new();
    for r in refs {
        match r.kind {
            RefKind::Local => {
                names.insert(r.name.clone());
            }
            RefKind::Remote => {
                names.insert(r.name.clone());
                if let Some((_, rest)) = r.name.split_once('/') {
                    names.insert(rest.to_string());
                }
            }
            RefKind::Tag => {}
        }
    }
    names
}

/// Most unfinished or failed checks listed (HostLinks.shownChecks).
const SHOWN_CHECKS: usize = 5;
/// InspectorStyle.linkLabelWidth.
const LINK_LABEL: f32 = 48.;

impl HistoryView {
    /// CoworkLinks + HostLinks: the tasks and open reviews of a commit's
    /// branches, their pull requests and its CI. None when nothing is known.
    pub(super) fn commit_links(&self, sha: &str, refs: &[git_cowork_core::git::RefLabel], p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        use git_cowork_core::cowork::models::ReviewStatus;
        let branches = linkable_branch_names(refs);
        let mut rows: Vec<AnyElement> = Vec::new();
        let row = |id: SharedString, label: &'static str, chip: Div, tag: Option<String>, title: String, tooltip: String, p: &Palette| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(super::m::ROW))
                .cursor_pointer()
                .group("link")
                .child(text(label, 11., p.secondary).w(px(LINK_LABEL)).flex_none())
                .child(chip)
                .when_some(tag, |d, t| d.child(text(t, 11., p.secondary).font_family(theme::MONO).font_weight(FontWeight::MEDIUM).flex_none()))
                .child(text(title, 13., p.text).flex_1().min_w_0().truncate().group_hover("link", |s| s.underline()))
                .child(icon("chevron-right", 10., p.tertiary))
                .tooltip(help::help(tooltip, p.dark))
        };
        if !branches.is_empty() {
            let snap = &self.cowork.snapshot;
            for t in snap.tasks.iter().filter(|t| t.branch.as_ref().is_some_and(|b| branches.contains(b))) {
                let (ic, c) = cowork_parts::status_style(t.status);
                let id = t.id.clone();
                rows.push(
                    row(format!("link-task-{}", t.id).into(), "Task", cowork_parts::chip(t.status.title(), Some(ic), c, p), Some(t.id.clone()), t.title.clone(), format!("Show {} on the board", t.id), p)
                        .on_click(cx.listener(move |this, _, _, cx| this.show_task(&id, cx)))
                        .into_any_element(),
                );
            }
            for r in snap.reviews.iter().filter(|r| r.status == ReviewStatus::Open && branches.contains(&r.branch)) {
                let (ic, c, title) = cowork_parts::verdict_style(r.overall(), p);
                let id = r.id.clone();
                rows.push(
                    row(format!("link-review-{}", r.id).into(), "Review", cowork_parts::chip(title, Some(ic), c, p), None, r.title.clone(), format!("Show the review of {}", r.branch), p)
                        .on_click(cx.listener(move |this, _, _, cx| this.show_review(&id, cx)))
                        .into_any_element(),
                );
            }
        }
        if let Some(h) = &self.host {
            let h = h.read(cx);
            let open_on = format!("Open on {}", h.links.host);
            let mut pulls: Vec<&HostPull> = branches.iter().filter_map(|b| h.pull_for_branch(b)).collect();
            pulls.sort_by_key(|pl| pl.number);
            pulls.dedup_by_key(|pl| pl.number);
            for pl in pulls {
                let chip = if pl.is_draft { cowork_parts::chip("Draft", Some("pencil"), p.secondary, p) } else { cowork_parts::chip("Open", Some("circle"), p.accent, p) };
                let url = pl.web_url.clone();
                rows.push(
                    row(format!("link-pull-{}", pl.number).into(), if h.is_gitlab() { "MR" } else { "PR" }, chip, Some(format!("#{}", pl.number)), pl.title.clone(), open_on.clone(), p)
                        .on_click(move |_, _, _| {
                            if let Some(u) = &url {
                                let _ = crate::external::open(u);
                            }
                        })
                        .into_any_element(),
                );
            }
            if let Some(result) = h.ci.get(sha)
                && let Some(state) = result.state()
            {
                let (ic, c, title) = ci_style(state, p);
                let open: Vec<&CICheck> = result.checks.iter().filter(|ch| ch.state != CIState::Success).collect();
                let target = open.first().and_then(|ch| ch.url.clone()).unwrap_or_else(|| h.links.commit_url(sha));
                rows.push(
                    row("link-ci".into(), "CI", cowork_parts::chip(title, Some(ic), c, p), None, ci_summary(result), open_on.clone(), p)
                        .on_click(move |_, _, _| {
                            let _ = crate::external::open(&target);
                        })
                        .into_any_element(),
                );
                for (n, check) in open.into_iter().take(SHOWN_CHECKS).enumerate() {
                    let (ic, c, title) = ci_style(check.state, p);
                    let url = check.url.clone();
                    rows.push(
                        div()
                            .id(("link-check", n))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(super::m::ROW))
                            .when(url.is_some(), |d| d.cursor_pointer().hover(|s| s.underline()))
                            .child(div().w(px(LINK_LABEL)).flex_none())
                            .child(icon(ic, 12., c))
                            .child(text(check.name.clone(), 11., p.secondary).min_w_0().truncate())
                            .tooltip(help::help(format!("{}: {title}", check.name), p.dark))
                            .on_click(move |_, _, _| {
                                if let Some(u) = &url {
                                    let _ = crate::external::open(u);
                                }
                            })
                            .into_any_element(),
                    );
                }
            }
        }
        (!rows.is_empty()).then(|| div().flex().flex_col().children(rows))
    }
}

/// AccountError.noToken.
pub fn no_token(host: &str) -> String {
    format!("No token for {host} in the keyring. Sign in again in Settings › Accounts.")
}
