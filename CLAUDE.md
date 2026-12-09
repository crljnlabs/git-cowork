# git-cowork-linux

A Linux version of [git-cowork](https://github.com/michael-smao/git-cowork)
(native Mac git client with a task board and reviews stored in the repo),
written in Rust with GPUI (via `gpui-kit`). Goal: the same features and the
same clean look as the Mac app, and full compatibility with it on the shared
data in `refs/cowork/main`.

## Layout

| Path | What |
|---|---|
| `git-cowork/` | The Mac app as a git submodule. **Reference only.** |
| `crates/core` | No UI: git access, repository model, graph layout, later the cowork codec. Mirrors `Sources/GitCoworkCore`. |
| `crates/app` | The GPUI app. Theme values in `theme.rs` come from `Theme.swift` / `GraphStyle.swift`. |
| `scripts/demo-repo.sh DIR` | Builds the demo repository of the Mac screenshots (`git-cowork/docs/images/history.webp`); `docs/images/history.webp` is this app on it (README). |
| `scripts/snapshot.sh OUT.png [--scale 2] [--size WxH] -- ARGS` | Screenshot of the app in a hidden KWin. Opens nothing on the desktop. |
| `scripts/build-mac-app.sh` | macOS only: `dist/git-cowork-linux.app`, to try the port on a Mac. |
| `scripts/package.sh` / `package-mac.sh` / `package-windows.ps1` | Installers: .deb/.rpm/AppImage; signed and notarized .dmg; Inno Setup .exe and .zip. CI: `.github/workflows/packages.yml` (Linux, Windows). |
| `scripts/release.sh [VERSION] [--prerelease\|--stable] [--dry-run]` | macOS: a whole release. Version commit on `main`, tag `vX.Y.Z` (the Packages workflow makes the release), notarized .dmg added to it, marked as pre-release or normal (asked), cask in the Homebrew tap updated. |
| `install.sh` / `install.ps1` | One-line install from the newest release (like the Mac app's install.sh). Live on `main`: people run them from there. |
| `SYNC.md` | Which Mac commit was last compared, and what is ported. |

## Commands

```bash
cargo build --release
cargo test --release                       # includes graph tests against the submodule's history
./target/release/git-cowork PATH [--dark|--light] [--select N] [--window WxH] [--measure]
GRAPH_TEST_REPO=/path/to/big/repo cargo test --release big_repo
```

## Rules

- **Never write to the `git-cowork/` submodule** or any real repository
  while testing: no commit, stage, stash, discard, push. Test write actions
  only in throwaway repositories (`scripts/demo-repo.sh` in a temp dir has a
  local bare `origin.git`).
- **Never take screenshots of the user's desktop** (`spectacle -a` captures
  whatever window is active). Use `scripts/snapshot.sh`.
- **Match the Mac app, don't invent.** Before changing how something looks
  or behaves, read the Swift source in the submodule and name the file in the
  commit message. Compare on the same data (`demo-repo.sh`) at `--scale 2`.
  Where the Mac uses system colors, sample them from Mac screenshots.
- **No SF Symbols, no SF fonts** (Apple's license allows them only on Apple
  platforms). Inter replaces SF, JetBrains Mono replaces SF Mono. Lucide
  icons are placeholders until our own SVG icons exist.
- **The cowork data format is a contract.** Tasks, reviews and comments in
  `refs/cowork/main` are written by Mac and Linux users alike. Port the codec
  and merge byte for byte, keep unknown header fields, and test against the
  Mac's test cases. A format change needs matching tests on both sides.
- Work on branches; ask before merging into `main`.
- Commit messages in English, explain why.

## "Update" (keeping up with the Mac app)

When the user asks for an update:

1. `git submodule update --remote git-cowork` (read-only use of the submodule).
2. Read `git-cowork/CHANGELOG.md` and `git log` from the commit in `SYNC.md`
   to the new one.
3. List new or changed features; check whether any touch the cowork format
   (`Sources/GitCoworkCore/Cowork`, `Sources/CoworkKit`). Those come first.
4. Port what's missing, run `cargo test --release`, compare snapshots.
5. Update `SYNC.md` (new commit, status table) and commit the submodule bump
   together with it.
