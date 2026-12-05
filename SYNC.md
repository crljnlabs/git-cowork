# Sync with the Mac app

**Last compared:** `7764a44` — Release v0.10.0 (2026-11-27)

Areas follow the Features table of `git-cowork/README.md`.

Reference screenshots of the Mac app (v0.10.0, light and dark, 114 images)
came from the user as `git-cowork-screenshots.zip`; they are not in this repo.

| Area | Linux status |
|---|---|
| History graph (lanes, nodes, bands, badges, dimming) | Done, compared on the demo repo; layout ported from `GraphLayout.swift` |
| Sidebar (local, remote, worktrees, tasks, reviews, stashes, tags) | Display only; tasks/reviews are placeholders |
| Commit panel (message, author, parents, refs, file list) | Display; "N uncommitted files" banner; click a file for its diff. No Tree view |
| Toolbar (pickers, History/Board/Reviews, Pull, Push, Branch, …) | Display only, buttons do nothing |
| Tabs, workspaces | Not started |
| Search / filter | Not started |
| Stash rows and stash panel (02g/02h) | Not started |
| WIP rows (own and other worktrees, dashed rings and joins) | Done, compared with Mac screenshots 02/02e |
| Changes panel (stage, unstage, commit, amend) | Built from `ChangesPanel.swift`/`CommitComposer.swift`, compared with screenshot 02. Git calls tested in core against temp repos; the buttons themselves not click-tested yet. Missing: Discard (needs the Mac's confirmation and undo snapshot), sort and Tree mode, context menus |
| Worktree panel (other worktree's files and diff, Open Here) | Built from `WorktreePanel.swift`, compared with 02e. "Open in New Tab" opens a new window until tabs exist; the "…" menu is missing |
| Diff (hunk view, stage/unstage hunks) | Built from `DiffDocument.swift`/`DiffHunkBar.swift`, compared with 02b (light and dark). Missing: Split view, Discard Hunk, "Open in Editor" button, line selection |
| Fetch, pull, push, command log | Not started |
| Branches, worktrees, stashes, tags actions | Not started |
| Board, tasks, reviews, comments, inbox | Not started; the cowork codec must be ported first |
| `git cowork` CLI | Not started |
| Accounts (GitHub/GitLab) | Not started |
| Settings, keyboard shortcuts, translations (en, de) | Not started |
| Packaging (AUR, .deb/.rpm, AppImage) | Not started |
