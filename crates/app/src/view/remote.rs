//! Fetch, Pull, Push and Pop from the toolbar (RepoActions.swift "Remote"),
//! and failed actions in plain words (RepoProblems.swift).

use git_cowork_core::i18n::{tr, trf};
use gpui_kit::prelude::*;
use gpui_kit::*;

use git_cowork_core::failure::GitFailure;
use git_cowork_core::remote::{self, PullMode, PullResult};
use git_cowork_core::run::GitError;
use git_cowork_core::ssh_host;
use git_cowork_core::stash;

use super::HistoryView;
use super::changes::Refresh;
use super::menu::MenuItem;
use super::parts::{AlertButton, Role};
use crate::external;

impl HistoryView {
    pub(super) fn fetch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Then the submodules' servers, for "↓N" (they don't move).
        self.run_git(tr("Fetch"), Refresh::All, |root| remote::perform(root, remote::FETCH_ALL), |this, ok, _, cx| {
            if ok.is_some() {
                this.count_submodule_news(true, cx);
            }
        }, window, cx);
    }

    /// Pull ▾ variants run as chosen. The plain Pull fast-forwards when it can
    /// and asks merge or rebase when both sides have new commits, unless the
    /// user set pull.rebase or pull.ff (then plain `git pull` follows that).
    pub(super) fn pull(&mut self, mode: PullMode, window: &mut Window, cx: &mut Context<Self>) {
        if mode != PullMode::Default || self.repo.status.upstream.is_none() {
            self.run_pull(move |root| remote::perform(root, mode.args()), |_| true, |_, _, _, _| {}, window, cx);
            return;
        }
        let name = self.repo.status.upstream.clone().unwrap_or_default();
        self.run_pull(
            |root| {
                if remote::has_pull_preference(root) {
                    remote::perform(root, PullMode::Default.args()).map(|_| PullResult::Done)
                } else {
                    remote::pull_catching_up(root)
                }
            },
            |r| matches!(r, PullResult::Done),
            move |this, result, _, cx| match result {
                Some(PullResult::UpstreamGone) => this.inform(
                    trf("%@ doesn't exist anymore", &[&name]),
                    tr("It was probably deleted on the server, for example after its pull request was merged. Nothing was pulled. Push to create it again, or switch to another branch.").into(),
                    cx,
                ),
                Some(PullResult::Diverged { ahead, behind }) => this.ask_merge_or_rebase(&name, None, ahead, behind, false, cx),
                _ => {}
            },
            window,
            cx,
        );
    }

    /// `target`: the branch to merge or rebase onto and the branch checked
    /// out by then (the status may not show it yet); None for the upstream.
    pub(super) fn ask_merge_or_rebase(&mut self, name: &str, target: Option<(String, String)>, ahead: usize, behind: usize, then_push: bool, cx: &mut Context<Self>) {
        let branch = match &target {
            Some((_, b)) => b.clone(),
            None => self.repo.status.branch.clone().unwrap_or_else(|| "HEAD".into()),
        };
        let target = target.map(|(t, _)| t);
        let t2 = target.clone();
        self.alert(
            trf("%@ and %@ both have new commits", &[&branch, &name]),
            trf("%@ has %lld commits that %@ doesn't, and %@ has %lld new ones. Merge joins them with a merge commit. Rebase puts your %lld commits on top of %@. Nothing is lost either way.", &[&branch, &ahead, &name, &name, &behind, &ahead, &name]),
            None,
            vec![
                AlertButton::cancel(tr("Cancel")),
                AlertButton::new(tr("Rebase"), Role::Normal, move |this, window, cx| {
                    this.run_pull(move |root| remote::rebase_onto(root, t2.as_deref().unwrap_or("@{upstream}")), |_| true, move |this, done, window, cx| if done.is_some() && then_push { this.push(false, window, cx) }, window, cx)
                }),
                AlertButton::new(tr("Merge"), Role::Primary, move |this, window, cx| {
                    this.run_pull(move |root| remote::merge_with(root, target.as_deref().unwrap_or("@{upstream}")), |_| true, move |this, done, window, cx| if done.is_some() && then_push { this.push(false, window, cx) }, window, cx)
                }),
            ],
            cx,
        );
    }

    /// A branch without an upstream asks where to push first. One that
    /// follows a remote branch with another name asks which of the two.
    pub(super) fn push(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let st = self.repo.status.clone();
        let Some(branch) = st.branch.clone() else {
            // Nothing has run yet.
            self.last_action = (0, 0);
            self.problem(
                tr("Not on a branch").into(),
                tr("You're on a commit, not a branch, so there's nothing to push. Create a branch here first.").into(),
                false,
                None,
                vec![],
                cx,
            );
            return;
        };
        let remotes = self.repo.remote_names.clone();
        let label = if force { "Force push" } else { tr("Push") };
        // Linux: a branch of the same name on the remote is where the branch
        // goes, without asking, and it follows that one from now on. A branch
        // made from origin/development that was pushed as origin/<name>
        // once still follows origin/development, and the question came back
        // on every push (and lost the force of a Force Push).
        let upstream = st.upstream.clone();
        let remote_of_upstream = upstream.as_ref().and_then(|u| remote::split_remote(u, &remotes)).map(|(r, _)| r.to_string());
        let same_name = remote_of_upstream.or_else(|| self.default_remote()).filter(|r| self.repo.remotes.contains(&format!("{r}/{branch}")));
        let Some(upstream) = upstream else {
            if let Some(r) = same_name {
                self.push_as(branch, r, force, window, cx);
                return;
            }
            // Ask where to push first (like GitKraken); without a remote,
            // publish it on a signed-in account's server or add one.
            if remotes.is_empty() {
                self.publish_or_add_remote(Some(branch), window, cx);
            } else {
                self.open_sheet(super::sheets::SheetKind::PushTarget { branch, force, other: false }, window, cx);
            }
            return;
        };
        if let Some((remote, upstream_branch)) = remote::split_remote(&upstream, &remotes)
            && upstream_branch != branch
        {
            match same_name {
                Some(r) => self.push_as(branch, r, force, window, cx),
                None => {
                    let remote = remote.to_string();
                    self.ask_push_target(branch, upstream, remote, force, cx);
                }
            }
            return;
        }
        if !force && let Some((remote, upstream_branch)) = remote::split_remote(&upstream, &remotes) {
            let (remote, upstream_branch) = (remote.to_string(), upstream_branch.to_string());
            self.push_checked(branch, remote, upstream_branch, window, cx);
            return;
        }
        self.run_git(label, Refresh::All, move |root| remote::push(root, force), |_, _, _, _| {}, window, cx);
    }

    /// Pushes; when the server's branch has commits this one lacks, it was
    /// fetched just now and the sheet says what they are and what fits.
    pub(super) fn push_checked(&mut self, branch: String, remote: String, remote_branch: String, window: &mut Window, cx: &mut Context<Self>) {
        let (b, r, rb) = (branch.clone(), remote.clone(), remote_branch.clone());
        self.run_git(
            tr("Push"),
            Refresh::All,
            move |root| remote::push_checked(root, &b, &r, &rb),
            move |this, step, _, cx| {
                if let Some(remote::PushStep::Blocked(check, refused)) = step
                    && let Some((title, message, info, actions)) = this.blocked_push(&branch, &remote, &remote_branch, check, true)
                {
                    let details = refused.map(|e| (Some(format!("git {}", e.args.join(" "))), e.message));
                    this.problem(title, message, info, details, actions, cx);
                }
            },
            window,
            cx,
        );
    }

    /// Title, message, info-or-warning and buttons for a push the server's
    /// branch stands in the way of; None when nothing does. `fetched`: the
    /// check saw the server as it is now, not as last fetched.
    pub(super) fn blocked_push(&self, branch: &str, remote: &str, remote_branch: &str, check: remote::PushCheck, fetched: bool) -> Option<(String, String, bool, Vec<AlertButton>)> {
        let target = format!("{remote}/{remote_branch}");
        let current = self.repo.status.branch.as_deref() == Some(branch);
        let checked = if fetched { tr("Checked with the server just now.") } else { tr("As of the last fetch.") };
        let (branch, remote, remote_branch) = (branch.to_string(), remote.to_string(), remote_branch.to_string());
        match check {
            remote::PushCheck::Clear => None,
            remote::PushCheck::OnlyOlder { sha } => Some((
                tr("Replace the old versions on the server?").into(),
                format!(
                    "{checked} {}",
                    trf("%@ on the server only has your commits from before a rebase or an amend, and your branch has each of them in its new form. Force Push replaces them; nothing is lost.", &[&target])
                ),
                true,
                vec![AlertButton::new(tr("Force Push"), Role::Primary, move |this, window, cx| this.force_push_over(branch, remote, remote_branch, sha, window, cx))],
            )),
            remote::PushCheck::Theirs { theirs, older, .. } => {
                const SHOWN: usize = 5;
                let mut list: Vec<String> = theirs
                    .iter()
                    .take(SHOWN)
                    .map(|c| {
                        if c.newer_of_ours {
                            format!("• {} ({}; {})", c.subject, c.author, tr("a newer version of one of yours"))
                        } else {
                            format!("• {} ({})", c.subject, c.author)
                        }
                    })
                    .collect();
                if theirs.len() > SHOWN {
                    list.push(format!("• {}", trf("… and %lld more", &[&(theirs.len() - SHOWN)])));
                }
                let list = list.join("\n");
                let title: String = tr("The server has commits you don't have").into();
                let mut actions = vec![];
                let advice = if older == 0 {
                    if current {
                        actions.push(AlertButton::new(tr("Force Push…"), Role::Destructive, |this, _, cx| this.confirm_force_push(cx)));
                        actions.push(AlertButton::new(tr("Pull, Then Push"), Role::Primary, |this, window, cx| this.pull_then_push(window, cx)));
                    }
                    trf("%@ has commits that aren't on your branch:\n\n%@\n\nPull them first, then push. A force push would delete them on the server.", &[&target, &list])
                } else {
                    let mut text = trf(
                        "Besides older versions of your commits from before a rebase or an amend, %@ has commits that aren't on your branch:\n\n%@\n\nPulling would bring the old versions back next to the new ones, and a force push would delete these. Take them onto your branch first; Force Push then replaces only the old versions.",
                        &[&target, &list],
                    );
                    if theirs.iter().any(|c| c.merge || c.newer_of_ours) {
                        text.push_str("\n\n");
                        text.push_str(tr("Some of them can't simply be taken over (a merge, or one of your commits changed elsewhere): look at them in the history first."));
                    } else if current {
                        let shas: Vec<String> = theirs.iter().map(|c| c.sha.clone()).collect();
                        actions.push(AlertButton::new(tr("Take Them Over"), Role::Primary, move |this, window, cx| this.take_over(shas, window, cx)));
                    }
                    text
                };
                Some((title, format!("{checked} {advice}"), false, actions))
            }
        }
    }

    /// Force push that insists on `expect`, the server's branch as checked.
    fn force_push_over(&mut self, branch: String, remote: String, remote_branch: String, expect: String, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git("Force push", Refresh::All, move |root| remote::force_push_over(root, &branch, &remote, &remote_branch, &expect), |_, _, _, _| {}, window, cx);
    }

    /// Cherry-picks the server's other commits onto this branch, then
    /// pushes again, which checks once more (now only old versions).
    fn take_over(&mut self, shas: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git(
            tr("Cherry-pick"),
            Refresh::All,
            move |root| remote::take_over(root, &shas),
            |this, ok, window, cx| {
                if ok.is_some() {
                    this.push(false, window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// Pushes `branch` to `remote`/`branch` (with lease when `force`), which
    /// it follows from now on.
    fn push_as(&mut self, branch: String, remote: String, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !force {
            let remote_branch = branch.clone();
            self.push_checked(branch, remote, remote_branch, window, cx);
            return;
        }
        let label = "Force push";
        self.run_git(label, Refresh::All, move |root| remote::push_to_with(root, &branch, &remote, &branch, force), |_, _, _, _| {}, window, cx);
    }

    /// RepoActions.askPushTarget: the branch follows a remote branch with
    /// another name, and none of its own name is there. The new branch is
    /// the default. Linux: "Other…" instead of "Push to <upstream>" opens a
    /// field for any branch on the remote, or a new name.
    pub(super) fn ask_push_target(&mut self, branch: String, upstream: String, remote: String, force: bool, cx: &mut Context<Self>) {
        let (b1, b2, r2) = (branch.clone(), branch.clone(), remote.clone());
        self.alert(
            trf("Where should %@ go?", &[&branch]),
            trf("%@ follows %@, a branch with another name. Push your commits to a new branch %@/%@ that it follows from now on, or pick another one.", &[&branch, &upstream, &remote, &branch]),
            None,
            vec![
                AlertButton::cancel(tr("Cancel")),
                AlertButton::new(tr("Other…"), Role::Normal, move |this, window, cx| {
                    this.open_sheet(super::sheets::SheetKind::PushTarget { branch: b1, force, other: true }, window, cx)
                }),
                AlertButton::new(trf("Push as %@/%@", &[&remote, &branch]), Role::Primary, move |this, window, cx| this.push_as(b2, r2, force, window, cx)),
            ],
            cx,
        );
    }

    pub(super) fn confirm_force_push(&mut self, cx: &mut Context<Self>) {
        let branch = self.repo.status.branch.clone().unwrap_or_else(|| "HEAD".into());
        // Where push(true) goes: a branch of the same name before an
        // upstream with another name.
        let same_name = self.repo.status.upstream.as_ref().and_then(|u| remote::split_remote(u, &self.repo.remote_names)).map(|(r, _)| r.to_string()).or_else(|| self.default_remote()).map(|r| format!("{r}/{branch}")).filter(|n| self.repo.remotes.contains(n));
        let upstream = same_name.or_else(|| self.repo.status.upstream.clone()).unwrap_or_else(|| tr("the remote branch").into());
        self.ask(
            trf("Force push %@?", &[&branch]),
            trf("This replaces %@ on the server with your %@. Commits there that you don't have are removed for everyone. --force-with-lease refuses if somebody pushed since your last fetch.", &[&upstream, &branch]),
            tr("Force Push"),
            |this, window, cx| this.push(true, window, cx),
            cx,
        );
    }

    pub(super) fn pull_then_push(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_pull(
            |root| remote::pull_catching_up(root),
            |r| matches!(r, PullResult::Done),
            |this, result, window, cx| match result {
                Some(PullResult::Done) => this.push(false, window, cx),
                Some(PullResult::Diverged { ahead, behind }) => {
                    let name = this.repo.status.upstream.clone().unwrap_or_default();
                    this.ask_merge_or_rebase(&name, None, ahead, behind, true, cx)
                }
                _ => {}
            },
            window,
            cx,
        );
    }

    /// Pop latest stash (toolbar).
    pub(super) fn pop_latest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.repo.stashes.is_empty() {
            return;
        }
        let sha = self.repo.stashes.first().map(|s| s.sha.clone());
        self.run_git(tr("Pop"), Refresh::All, |root| stash::pop(root, None), move |this, ok, _, cx| this.note_stash_conflict(ok.is_none(), sha, cx), window, cx);
    }

    pub(super) fn pull_menu(&self) -> Vec<MenuItem> {
        let mut items = vec![MenuItem::new(tr("Fetch All"), |this, window, cx| this.fetch(window, cx)), MenuItem::Divider];
        for mode in PullMode::ALL {
            items.push(MenuItem::new(tr(mode.title()), move |this, window, cx| this.pull(mode, window, cx)));
        }
        items
    }

    pub(super) fn push_menu(&self) -> Vec<MenuItem> {
        vec![
            MenuItem::new(tr("Push"), |this, window, cx| this.push(false, window, cx)),
            MenuItem::new(tr("Force Push (with lease)…"), |this, _, cx| this.confirm_force_push(cx)),
        ]
    }

    pub(super) fn open_terminal(&mut self, cx: &mut Context<Self>) {
        let path = self.repo.path.clone();
        self.open_terminal_in(&path, cx);
    }

    /// A terminal in `folder`, e.g. another worktree's.
    pub(super) fn open_terminal_in(&mut self, folder: &std::path::Path, cx: &mut Context<Self>) {
        if let Err(e) = external::open_terminal(folder) {
            self.inform(tr("Couldn't open a terminal").into(), e, cx);
        }
    }

    pub(super) fn open_editor(&mut self, cx: &mut Context<Self>) {
        let path = self.repo.path.clone();
        if let Err(e) = external::open_editor(&path, &path) {
            self.inform(tr("Couldn't open an editor").into(), e, cx);
        }
    }

    /// RepoModel.report / problem(for:): a failed command in plain words
    /// with the obvious next step, git's own output under Details.
    pub(super) fn report(&mut self, label: &str, error: GitError, cx: &mut Context<Self>) {
        if GitFailure::classify(&error.message) == GitFailure::HostKeyUnknown {
            return self.ask_host_key(label.to_string(), error, cx);
        }
        self.report_as_is(label, error, cx);
    }

    /// The first SSH connection to a server (this app's own): fetches its key
    /// and asks whether to trust it, then runs the command again. Where the key
    /// can't be fetched, the terminal has to do.
    fn ask_host_key(&mut self, label: String, error: GitError, cx: &mut Context<Self>) {
        let path = self.repo.path.clone();
        let remotes = self.repo.remote_names.clone();
        let named = error.args.iter().find(|a| remotes.contains(a)).cloned();
        let upstream = self.repo.status.upstream.as_deref().and_then(|u| remote::split_remote(u, &remotes)).map(|(r, _)| r.to_string());
        let remote = named.or(upstream).or_else(|| remotes.first().cloned());
        cx.spawn(async move |this, cx| {
            let offer = cx
                .background_executor()
                .spawn(async move {
                    let url = git_cowork_core::run::text(&path, &["remote", "get-url", &remote?]);
                    ssh_host::offer(&ssh_host::target(&url)?)
                })
                .await;
            this.update(cx, |this, cx| {
                let Some(offer) = offer else { return this.report_as_is(&label, error, cx) };
                let details = Some((Some(format!("git {}", error.args.join(" "))), error.message.clone()));
                let (title, message) = host_key_question(&offer);
                let args = error.args.clone();
                let trust = AlertButton::new(tr("Trust and Continue"), Role::Primary, move |this, window, cx| {
                    if let Err(e) = ssh_host::trust(&offer) {
                        return this.inform(tr("The key couldn't be saved").into(), e.to_string(), cx);
                    }
                    this.run_git(
                        label,
                        Refresh::All,
                        move |root| {
                            let a: Vec<&str> = args.iter().map(String::as_str).collect();
                            remote::perform(root, &a)
                        },
                        |_, _, _, _| {},
                        window,
                        cx,
                    )
                });
                this.problem(title, message, true, details, vec![trust], cx);
            })
            .ok();
        })
        .detach();
    }

    fn report_as_is(&mut self, label: &str, error: GitError, cx: &mut Context<Self>) {
        let (title, message, info, actions) = self.describe(label, &error);
        let command = Some(format!("git {}", error.args.join(" ")));
        self.problem(title, message, info, Some((command, error.message)), actions, cx);
    }

    /// Title, message, info-or-warning and next-step buttons for a failure.
    pub(super) fn describe(&self, label: &str, error: &GitError) -> (String, String, bool, Vec<AlertButton>) {
        let raw = error.message.clone();
        let args = error.args.clone();
        let branch = self.repo.status.branch.clone().unwrap_or_else(|| "HEAD".into());
        let mut title = trf("%@ failed", &[&label]);
        let mut message = tr("Git stopped. Its own message is under Details.").to_string();
        let mut info = false;
        let mut actions: Vec<AlertButton> = vec![];
        let label_owned = label.to_string();
        let retry = move |label: String, args: Vec<String>| {
            move |this: &mut HistoryView, window: &mut Window, cx: &mut Context<HistoryView>| {
                this.run_git(
                    label,
                    Refresh::All,
                    move |root| {
                        let a: Vec<&str> = args.iter().map(String::as_str).collect();
                        remote::perform(root, &a)
                    },
                    |_, _, _, _| {},
                    window,
                    cx,
                )
            }
        };
        let failure = GitFailure::classify(&raw);
        let untracked = matches!(failure, GitFailure::UntrackedOverwritten { .. });
        // What stands in the way of a refused push, as last fetched (a push
        // from the toolbar fetched and checked already; this is the sheet's
        // and the sidebar's). The pushed branch from the refspec: the
        // sidebar pushes branches that aren't checked out.
        let blocked = if matches!(failure, GitFailure::PushRejected) {
            let (pushed, target) = remote::push_refspec(&args).unwrap_or_else(|| (branch.clone(), self.repo.status.upstream.clone().unwrap_or_default()));
            remote::split_remote(&target, &self.repo.remote_names)
                .and_then(|(r, rb)| self.blocked_push(&pushed, r, rb, remote::push_check(&self.repo.path, &pushed, &target), false))
        } else {
            None
        };
        match failure {
            // Linux: what the server's branch has instead of "pull first",
            // which is the wrong advice after a rebase or an amend.
            GitFailure::PushRejected if blocked.is_some() => {
                (title, message, info, actions) = blocked.unwrap_or_default();
            }
            GitFailure::PushRejected => {
                title = tr("The remote has commits you don't have yet").into();
                message = trf("Someone pushed to %@ since your last pull, so git won't push over it. Pull first, then push. Force pushing would overwrite their commits on the server.", &[&self.repo.status.upstream.clone().unwrap_or(branch.clone())]);
                actions.push(AlertButton::new(tr("Force Push…"), Role::Destructive, |this, _, cx| this.confirm_force_push(cx)));
                actions.push(AlertButton::new(tr("Pull, Then Push"), Role::Primary, |this, window, cx| this.pull_then_push(window, cx)));
            }
            GitFailure::ProtectedBranch => {
                title = trf("%@ is protected on the server", &[&branch]);
                message = tr("The server doesn't allow pushing to this branch directly. Push your work to a new branch and open a pull request instead.").into();
                let from = branch.clone();
                actions.push(AlertButton::new(tr("New Branch…"), Role::Primary, move |this, window, cx| {
                    this.open_sheet(super::sheets::SheetKind::NewBranch { from: from.clone(), label: from }, window, cx)
                }));
            }
            GitFailure::ServerRejected { reason } => {
                title = tr("The server refused the push").into();
                message = if reason.is_empty() {
                    tr("A rule or hook on the server declined the push and gave no reason. Git's output is under Details.").into()
                } else {
                    trf("A rule or hook on the server declined the push. The server says:\n\n%@", &[&reason])
                };
            }
            GitFailure::StaleLease => {
                title = tr("Someone pushed in the meantime").into();
                message = tr("Force push with lease only overwrites the server's branch if nobody pushed since your last fetch, and somebody did. Fetch, look at their commits, then decide again.").into();
                actions.push(AlertButton::new(tr("Fetch"), Role::Primary, |this, window, cx| this.fetch(window, cx)));
            }
            GitFailure::RemoteRefMissing => {
                info = true;
                title = tr("Already deleted on the server").into();
                message = tr("The branch doesn't exist on the server anymore (often deleted after its pull request was merged). The leftover entry here is cleaned up.").into();
            }
            GitFailure::NoUpstream => {
                title = trf("%@ doesn't track a remote branch", &[&branch]);
                message = tr("Git doesn't know where to pull from.").into();
                let remotes = self.repo.remote_names.clone();
                let default = remotes.iter().find(|r| *r == "origin").or(remotes.first()).cloned();
                if let Some(r) = default {
                    let name = format!("{r}/{branch}");
                    if self.repo.remotes.contains(&name) {
                        message = trf("Git doesn't know where to pull from. %@ has the same name: track it and pull?", &[&name]);
                        let target = name.clone();
                        actions.push(AlertButton::new(trf("Track %@ and Pull", &[&name]), Role::Primary, move |this, window, cx| {
                            let flag = format!("--set-upstream-to={target}");
                            this.run_git(
                                "Track",
                                Refresh::All,
                                move |root| remote::perform(root, &["branch", &flag]),
                                |this, ok, window, cx| {
                                    if ok.is_some() {
                                        this.pull(PullMode::Default, window, cx)
                                    }
                                },
                                window,
                                cx,
                            )
                        }));
                    }
                }
            }
            GitFailure::UpstreamGone => {
                title = trf("%@ doesn't exist anymore", &[&self.repo.status.upstream.clone().unwrap_or(branch.clone())]);
                message = tr("It was probably deleted on the server, for example after its pull request was merged. Nothing was pulled. Push to create it again, or switch to another branch.").into();
                // baseBranch(), when it's another local branch.
                let base = self.base_branch_name();
                if base != branch && self.repo.locals.contains(&base) {
                    actions.push(AlertButton::new(trf("Switch to %@", &[&base]), Role::Primary, move |this, window, cx| this.checkout_local(base, window, cx)));
                }
            }
            GitFailure::LocalChangesOverwritten { files } | GitFailure::UntrackedOverwritten { files } => {
                title = tr("Your uncommitted changes are in the way").into();
                let mut list = files.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
                if files.len() > 5 {
                    list.push_str(" …");
                }
                message = if files.is_empty() {
                    tr("Git would have to overwrite uncommitted changes, so it stopped. Nothing was lost.").into()
                } else {
                    trf("Git would have to overwrite your changes to %@, so it stopped. Nothing was lost.", &[&list])
                };
                actions.extend(self.changes_in_the_way(label_owned.clone(), args.clone(), untracked));
            }
            GitFailure::DirtyWorkingCopy => {
                title = tr("Commit or stash your changes first").into();
                message = trf("%@ needs a clean working copy. Put your changes aside in a stash, run it, and get them back afterwards.", &[&label]);
                actions.push(self.stash_run_restore(label_owned.clone(), args.clone()));
            }
            GitFailure::Conflicts => {
                // None left: git solved them like last time (rerere, Settings › Git).
                let solved = git_cowork_core::run::text(&self.repo.path, &["ls-files", "-u"]).is_empty();
                title = if solved { tr("Git solved the conflicts the way you did before") } else { tr("There are conflicts to resolve") }.into();
                message = if solved { tr("Check the files in Changes, then continue.") } else { tr("Resolve the conflicted files in Changes, then continue.") }.into();
            }
            GitFailure::IdentityUnknown => {
                title = tr("Git doesn't know who you are yet").into();
                message = tr("Commits are signed with a name and email. Set them once, and git-cowork commits right away.").into();
                let again = retry(label_owned.clone(), args.clone());
                actions.push(AlertButton::new(tr("Set Name and Email…"), Role::Primary, move |this, window, cx| this.ask_identity(again, window, cx)));
            }
            GitFailure::HostKeyUnknown => {
                title = tr("This server's SSH key isn't trusted yet").into();
                message = tr("It's the first SSH connection to this server from this computer. Run the command once in a terminal and answer yes after checking the fingerprint (the server's documentation lists it). The command is copied.").into();
                let command = format!("git {}", args.join(" "));
                actions.push(AlertButton::new(tr("Open Terminal"), Role::Primary, move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(command));
                    this.open_terminal(cx)
                }));
            }
            GitFailure::HostKeyChanged => {
                title = tr("This server's SSH key has changed").into();
                message = tr(HOST_KEY_CHANGED).into();
            }
            GitFailure::NoWriteAccess => {
                title = tr("Your account can't push here").into();
                message = tr("You're signed in, but this account may only read the repository. Ask its owner for write access, or pick an account that has it (status bar, or Settings > Accounts).").into();
                actions.push(open_accounts());
            }
            GitFailure::SignIn => {
                title = tr("The server wants you to sign in").into();
                message = tr("Add your account under Settings > Accounts (for SSH remotes, also Create SSH Key there), or set up an SSH key or credential helper for git.").into();
                // Credentials.hasSeveralOnOneHost.
                let mut hosts: Vec<String> = crate::accounts::all().iter().map(|a| a.host.to_lowercase()).collect();
                let n = hosts.len();
                hosts.sort();
                hosts.dedup();
                if hosts.len() < n {
                    message = format!("{message} {}", tr("If another of your accounts has access, pick it for this repository in the status bar."));
                }
                actions.push(open_accounts());
            }
            GitFailure::Offline => {
                title = tr("Can't reach the server").into();
                message = tr("Looks like you're offline, or the server isn't answering. Nothing changed. Try again when the connection is back.").into();
                actions.push(AlertButton::new(tr("Try Again"), Role::Primary, retry(label_owned.clone(), args.clone())));
            }
            GitFailure::AlreadyExists => {
                title = trf("%@ failed: the name is taken", &[&label]);
                message = tr("Something with that name already exists. Pick another name.").into();
            }
            GitFailure::NotARepository | GitFailure::Other => {}
        }
        (title, message, info, actions)
    }

    /// changesInTheWayActions: in the way of a switch, stash the changes and
    /// switch, or bring them along (`switch --merge`); to the branch's own
    /// remote branch bringing them is the default. New files in the way can
    /// only be stashed. Other commands: Stash, Run, Restore.
    fn changes_in_the_way(&self, label: String, args: Vec<String>, untracked: bool) -> Vec<AlertButton> {
        if !matches!(args.first().map(String::as_str), Some("switch" | "checkout")) {
            return vec![self.stash_run_restore(label, args)];
        }
        let target = args.last().cloned().unwrap_or_default();
        let current = self.repo.status.branch.clone().unwrap_or_else(|| "HEAD".into());
        let message = trf("Changes on %@ before switching to %@", &[&current, &target]);
        let stash = |role: Role| {
            let (label, args, message) = (label.clone(), args.clone(), message.clone());
            AlertButton::new(tr("Stash & Switch"), role, move |this, window, cx| {
                this.run_git(
                    label,
                    Refresh::All,
                    move |root| {
                        stash::push(root, &message)?;
                        let a: Vec<&str> = args.iter().map(String::as_str).collect();
                        remote::perform(root, &a)
                    },
                    |_, _, _, _| {},
                    window,
                    cx,
                )
            })
        };
        let bring = |role: Role| {
            let label = label.clone();
            let mut merged = vec![args[0].clone(), "--merge".to_string()];
            merged.extend(args[1..].iter().cloned());
            AlertButton::new(tr("Bring Changes Along"), role, move |this, window, cx| {
                this.run_git(
                    label,
                    Refresh::All,
                    move |root| {
                        let a: Vec<&str> = merged.iter().map(String::as_str).collect();
                        remote::perform(root, &a)
                    },
                    |_, _, _, _| {},
                    window,
                    cx,
                )
            })
        };
        if untracked {
            return vec![stash(Role::Primary)];
        }
        let same = self.repo.status.upstream.as_deref() == Some(target.as_str()) || self.repo.status.branch.as_deref() == Some(target.as_str());
        if same { vec![stash(Role::Normal), bring(Role::Primary)] } else { vec![bring(Role::Normal), stash(Role::Primary)] }
    }

    /// "Stash, Run, Restore" (withStashedChanges): stashes the changes,
    /// runs the command, then puts them back. If the command fails the
    /// stash stays and an alert says where the changes are; if putting them
    /// back conflicts, Changes says so (stash conflict banner).
    fn stash_run_restore(&self, label: String, args: Vec<String>) -> AlertButton {
        AlertButton::new(tr("Stash, Run, Restore"), Role::Primary, move |this, window, cx| {
            let dirty = !this.repo.status.is_clean();
            let (l2, l3) = (label.clone(), label.clone());
            this.run_git_result(
                label,
                Refresh::All,
                move |root| {
                    let sha = if dirty {
                        stash::push(root, &trf("Before %@", &[&l2]))?;
                        Some(git_cowork_core::run::text(root, &["rev-parse", "stash@{0}"]).trim().to_string())
                    } else {
                        None
                    };
                    let a: Vec<&str> = args.iter().map(String::as_str).collect();
                    let ran = remote::perform(root, &a);
                    let popped = match (&ran, dirty) {
                        (Ok(()), true) => Some(stash::pop(root, None)),
                        _ => None,
                    };
                    Ok((sha, ran, popped))
                },
                move |this, r, _, cx| match r {
                    Err(e) => this.report(&l3, e, cx),
                    Ok((sha, Err(e), _)) => {
                        this.report(&l3, e, cx);
                        if sha.is_some()
                            && let Some(c) = this.confirm.as_mut()
                            && let Some(b) = c.buttons.iter_mut().find(|b| b.role == Role::Cancel)
                        {
                            // Shown once the failure is dismissed.
                            b.action = Some(Box::new(|this: &mut HistoryView, _: &mut Window, cx: &mut Context<HistoryView>| {
                                this.inform(
                                    tr("Your changes are in a stash").into(),
                                    tr("They were put aside before the command ran. Pop the newest stash in the sidebar once you're done.").into(),
                                    cx,
                                )
                            }));
                        }
                    }
                    Ok((sha, Ok(()), Some(Err(e)))) => {
                        this.report(&tr("Pop"), e, cx);
                        this.note_stash_conflict(true, sha, cx);
                    }
                    Ok(_) => {}
                },
                window,
                cx,
            );
        })
    }
}

pub(super) const HOST_KEY_CHANGED: &str = "Nothing was sent. The server may have been set up anew, or someone is pretending to be it. Ask whoever runs the server before you remove the old key from known_hosts (ssh-keygen -R and the server's name).";

/// Title and message for a server ssh doesn't know yet.
pub(super) fn host_key_question(offer: &ssh_host::Offer) -> (String, String) {
    let first = trf("It's the first SSH connection to this server from this computer. Its key is:\n\n%@", &[&offer.fingerprint]);
    let advice = if offer.published {
        trf("That is the key %@ publishes for itself.", &[&offer.host])
    } else {
        tr("If you want to be sure it's the right server, compare the key with the one its documentation or its administrator gives you.").to_string()
    };
    (trf("Trust %@?", &[&offer.host]), format!("{first}\n\n{advice}"))
}

/// "Open Accounts" (RepoModel.openAccountsSettings): Settings, where the
/// accounts are.
fn open_accounts() -> AlertButton {
    AlertButton::new(tr("Open Accounts"), Role::Primary, |this, _, cx| super::settings_window::open_settings_at(this.force_dark, Some(super::settings_window::SettingsTab::Accounts), cx))
}
