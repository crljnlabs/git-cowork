# Sync with the Mac app

**Last compared:** `7764a44` — Release v0.10.0 (2026-11-27)

Areas follow the Features table of `git-cowork/README.md`.

Reference screenshots of the Mac app (v0.10.0, light and dark, 114 images)
came from the user as `git-cowork-screenshots.zip`; they are not in this repo.

| Area | Linux status |
|---|---|
| History graph (lanes, nodes, bands, badges, dimming) | Done, compared on the demo repo; layout ported from `GraphLayout.swift` |
| Sidebar (local, remote, worktrees, tasks, reviews, stashes, tags) | Display plus right-click menus from `SidebarMenu.swift` (07c) for branches, remote branches, worktrees, tags, remotes, stashes; Tasks (my open tasks) and Reviews (waiting for me with the accent badge, then my requests with approvals) from `SidebarCowork`, rows open the task or review, All Tasks… / All Reviews… switch modes. Missing: task/review right-click menus, Team section. Missing: Edit Remote sheet, filter field |
| Commit panel (message, author, parents, refs, file list) | Display; "N uncommitted files" banner; click a file for its diff. No Tree view |
| Toolbar (pickers, History/Board/Reviews, Pull, Push, Branch, …) | Fetch, Pull (menu 07e), Push (menu 07f), Branch, Worktree, Stash, Pop, Terminal, Editor work. Repository, worktree and branch pickers (07h, 07i) work. History, Board and Reviews switch (Ctrl+1/2/3). Missing: the worktree picker's ✕ (leave worktree) |
| Tabs, workspaces | Not started |
| Search / filter | Done for words, `file:` and `change:` (CommitQuery), one lane while filtering (01c), SearchNote texts. Limitation: `file:`/`change:` only show matches among the loaded commits (20,000), the Mac shows every commit git finds. Missing: sidebar filter field |
| Stash rows and stash panel (02g/02h) | Done (Pop, Apply, Delete with confirmation) |
| WIP rows (own and other worktrees, dashed rings and joins) | Done, compared with Mac screenshots 02/02e |
| Changes panel (stage, unstage, commit, amend) | Built from `ChangesPanel.swift`/`CommitComposer.swift`, compared with screenshot 02. Discard / Discard All with the Mac's undo snapshot, Ctrl+Z undo. Missing: sort and Tree mode, file context menus |
| Worktree panel (other worktree's files and diff, Open Here) | Built from `WorktreePanel.swift`, compared with 02e. "Open in New Tab" opens a new window until tabs exist; the "…" menu is missing |
| Diff (hunk view, stage/unstage hunks) | Built from `DiffDocument.swift`/`DiffHunkBar.swift`, compared with 02b (light and dark). Split view (02c, toggled with real clicks) and Discard Hunk done. Missing: "Open in Editor" button, line selection |
| Fetch, pull, push, command log | Done: fetch/pull/push with the Mac's failure classification and problem sheet (terminal output in "Details from git"), pull catching up / diverged Merge-or-Rebase question, force push confirmation, push target sheet; command log panel (Ctrl+J, 08) |
| Branches, worktrees, stashes, tags actions | Sheets (10): New Branch, New Tag, Rename, Stash, Add Worktree, Push target, Add Remote. History right-click menus (07, 07b, 07d) with checkout, merge, rebase, cherry-pick, revert, reset (submenu), delete with undo, set upstream, pull of a branch that isn't checked out. Missing: badge-only menu (right-click on a single badge), PR / release / review items, Edit Remote |
| Board, tasks, reviews, comments, inbox | Board (03, light and dark): columns, cards, assignee and label filters, "Search tasks", drag and drop between and within columns (`BoardLogic.ranks` in `cowork/board.rs`, tested with real mouse drags), right-click Move To / Assign To / Copy ID / Delete. Task panel (03): title, status, assignee, labels with suggestions, repos (read-only), linked branch with Checkout / Show in History / Open Worktree / unlink / Link Branch, description (saves 4 s after typing or on blur), comments with @mention highlight, composer (Ctrl+Enter). New Task sheet (Ctrl+Shift+T; labels comma-separated instead of chips). Writes run one at a time in call order; a failed write keeps the New Task sheet open with the Mac's message and puts a comment back in the composer; the status bar shows "Tasks synced 2m ago" / "Syncing tasks…" / "Task sync failed" (click to sync). Sync: on open, every 60 s and 0.8 s after a write (off with GIT_COWORK_NO_SYNC=1, which the scripts set). Checked with real input on throwaway repos: every edit path above writes its commit; a locked ref and an unreachable remote; a push to a throwaway bare remote lands within 3 s. Reviews (04/04b, light and dark): list with Waiting for me / Mine / All open / Closed and counts, "Search reviews", rows with verdict, people and comments; review panel with reviewers (Add, right-click Remove), linked task, Your review (Approve / Request Changes / Comment with a note), Show in History, Checkout, the files changed since the merge base (click opens the diff next to the panel, `branch_changes.rs`), comments and composer, ⋯ menu (copy, Close/Reopen). Request Review sheet (10): base, title, reviewers, note, task, "isn't on the remote yet" with Push Branch. Tested with real input: request with two reviewers and a task, approve with a note, opening a changed file. Missing: Start Task / In New Worktree, "Open Pull Request on <host>" (needs RemoteLinks), "N commits not pushed yet" in the sheet, sharing with other repositories (CoworkHub), @mention completion, keyboard navigation on the board, team sheet. Inbox (07g): bell with the unseen count, popover with unread dots, kind badges, Mark All as Read, Sync Now; a row opens the task or review. Seen and notified ids are kept per repository in `$XDG_STATE_HOME/git-cowork/inbox/`; new items become desktop notifications through `notify-send` (libnotify), five at most, none the first time a repository is opened (clicking one doesn't open the item yet) |
| `git cowork` CLI | Ported in `crates/cli` (binary `git-cowork-cli` for now): every command, option and exit code, `--json`; smoke-tested on a throwaway repo including sync between two clones (per the porting agent's report; its 16 tests pass here) |
| Accounts (GitHub/GitLab) | Not started |
| Settings, keyboard shortcuts, translations (en, de) | Shortcuts from AppCommands.swift with Ctrl for ⌘ (F, R, Shift+F/L/P/B/S, Alt+Shift+S, Alt+T, Alt+E, O, J, Z); they wait while a menu, sheet or alert is open. Settings and translations not started |
| Packaging (AUR, .deb/.rpm, AppImage) | Not started |

## Known gaps and interim behaviour

- Pull from a branch's menu when it is checked out always pulls its upstream; the Mac's `checkoutAndPull` for another remote branch is missing.
- Missing menu items: Remove Worktree and Delete <branch>…, Edit Remote…, PR / release / review / task items, Open on <host>.
- Right-click on a single branch badge shows the whole row's menu (the Mac limits it to that badge).
- Menus don't scroll when they are taller than the window.
- Sheets: the default button is accent blue, as in an active macOS window; the Mac screenshots were taken of inactive windows, where it is grey.
- `scripts/drive.py` drives the app with real X11 input in Xvfb. Checked that way: typing in the search field filters, the clear button, right-click selects a row and opens its menu, submenus open on hover, Esc closes menus and sheets, the branch picker, typing in the New Branch sheet with its name-taken note, the sidebar branch menu. Not checked: the file portal (Choose…, Open Repository…), git actions started from menus against a real remote.
- While a filter hides the selected commit the inspector shows "Select a commit"; the Mac keeps showing it.
