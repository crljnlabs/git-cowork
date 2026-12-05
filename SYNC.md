# Sync with the Mac app

**Last compared:** `7764a44` — Release v0.10.0 (2026-11-27)

Areas follow the Features table of `git-cowork/README.md`.

Reference screenshots of the Mac app (v0.10.0, light and dark, 114 images)
came from the user as `git-cowork-screenshots.zip`; they are not in this repo.

| Area | Linux status |
|---|---|
| History graph (lanes, nodes, bands, badges, dimming) | Done, compared on the demo repo; layout ported from `GraphLayout.swift` |
| Sidebar (local, remote, worktrees, tasks, reviews, stashes, tags) | Display plus right-click menus from `SidebarMenu.swift` (07c) for branches, remote branches, worktrees, tags, remotes, stashes; tasks/reviews are placeholders. Missing: Edit Remote sheet, filter field |
| Commit panel (message, author, parents, refs, file list) | Display; "N uncommitted files" banner; click a file for its diff. No Tree view |
| Toolbar (pickers, History/Board/Reviews, Pull, Push, Branch, …) | Fetch, Pull (with menu, 07e), Push (with menu, 07f), Branch, Worktree, Stash, Pop, Terminal, Editor work. Pickers and Board/Reviews do nothing yet |
| Tabs, workspaces | Not started |
| Search / filter | Not started |
| Stash rows and stash panel (02g/02h) | Done (Pop, Apply, Delete with confirmation) |
| WIP rows (own and other worktrees, dashed rings and joins) | Done, compared with Mac screenshots 02/02e |
| Changes panel (stage, unstage, commit, amend) | Built from `ChangesPanel.swift`/`CommitComposer.swift`, compared with screenshot 02. Discard / Discard All with the Mac's undo snapshot, Ctrl+Z undo. Missing: sort and Tree mode, file context menus |
| Worktree panel (other worktree's files and diff, Open Here) | Built from `WorktreePanel.swift`, compared with 02e. "Open in New Tab" opens a new window until tabs exist; the "…" menu is missing |
| Diff (hunk view, stage/unstage hunks) | Built from `DiffDocument.swift`/`DiffHunkBar.swift`, compared with 02b (light and dark). Missing: Split view, Discard Hunk, "Open in Editor" button, line selection |
| Fetch, pull, push, command log | Done: fetch/pull/push with the Mac's failure classification and problem sheet (terminal output in "Details from git"), pull catching up / diverged Merge-or-Rebase question, force push confirmation, push target sheet; command log panel (Ctrl+J, 08) |
| Branches, worktrees, stashes, tags actions | Sheets (10): New Branch, New Tag, Rename, Stash, Add Worktree, Push target, Add Remote. History right-click menus (07, 07b, 07d) with checkout, merge, rebase, cherry-pick, revert, reset (submenu), delete with undo, set upstream, pull of a branch that isn't checked out. Missing: badge-only menu (right-click on a single badge), PR / release / review items, Edit Remote |
| Board, tasks, reviews, comments, inbox | Data layer ported (`crates/core/src/cowork`, codec, sync, inbox, mirror); no UI yet. `BoardLogic.ranks` not ported |
| `git cowork` CLI | Not started |
| Accounts (GitHub/GitLab) | Not started |
| Settings, keyboard shortcuts, translations (en, de) | Not started |
| Packaging (AUR, .deb/.rpm, AppImage) | Not started |
