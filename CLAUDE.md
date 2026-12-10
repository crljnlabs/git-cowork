# git-cowork

The git client with a task board and reviews stored in the repo, for Linux,
macOS and Windows, written in Rust with GPUI (via `gpui-kit`). It began as
the Linux port of the Swift Mac app
([michael-smao/git-cowork](https://github.com/michael-smao/git-cowork), no
longer developed) and is now git-cowork itself (until 2026-12-10 the app
was called git-cowork-linux). It keeps the Mac app's features and clean
look, and full compatibility on the shared data in `refs/cowork/main`.

## Layout

| Path | What |
|---|---|
| `crates/core/i18n/` | German text: `mac-de.strings` (the Mac app's Localizable.strings, copied) and `de.strings` (Linux text; wins). |
| `crates/core` | No UI: git access, repository model, graph layout, later the cowork codec. Mirrors `Sources/GitCoworkCore`. |
| `crates/app` | The GPUI app. Theme values in `theme.rs` come from `Theme.swift` / `GraphStyle.swift`. |
| `scripts/demo-repo.sh DIR` | Builds the demo repository of the Mac screenshots (the Mac app's `docs/images/history.webp`); `docs/images/history.webp` is this app on it (README). |
| `scripts/snapshot.sh OUT.png [--scale 2] [--size WxH] -- ARGS` | Screenshot of the app in a hidden KWin. Opens nothing on the desktop. |
| `scripts/build-mac-app.sh` | macOS only: `dist/git-cowork.app` (bundle id still `com.crljnlabs.git-cowork-linux`). |
| `scripts/package.sh` / `package-mac.sh` / `package-windows.ps1` | Installers: .deb/.rpm/AppImage; signed and notarized .dmg; Inno Setup .exe and .zip. CI: `.github/workflows/packages.yml` (Linux, Windows). |
| `scripts/release.sh [VERSION] [--prerelease\|--stable] [--dry-run]` | macOS: a whole release. Version commit on `main`, tag `vX.Y.Z` (the Packages workflow makes the release), notarized .dmg added to it, marked as pre-release or normal (asked), cask in the Homebrew tap updated. |
| `install.sh` / `install.ps1` | One-line install from the newest release (like the Mac app's install.sh). Live on `main`: people run them from there. |
| `SYNC.md` | What was ported from the Mac app, up to its last compared commit (2026-12-10). |

## Commands

```bash
cargo build --release
cargo test --release                       # includes graph tests against this repository's history
./target/release/git-cowork PATH [--dark|--light] [--select N] [--window WxH] [--measure]
GRAPH_TEST_REPO=/path/to/big/repo cargo test --release big_repo
```

## Rules

- **Never write to any real repository** while testing: no commit, stage, stash, discard, push. Test write actions
  only in throwaway repositories (`scripts/demo-repo.sh` in a temp dir has a
  local bare `origin.git`).
- **Never take screenshots of the user's desktop** (`spectacle -a` captures
  whatever window is active). Use `scripts/snapshot.sh`.
- **The Mac app is the reference, and it is being phased out** (2026-12-10).
  Where it has a feature, match how it looks and behaves: read its Swift
  source ([michael-smao/git-cowork](https://github.com/michael-smao/git-cowork),
  no longer a submodule) and name the file in the commit message. Compare on
  the same data (`demo-repo.sh`) at `--scale 2`. Changes of this app's own
  are fine when the user asks for them; say so in the commit message.
- **No SF Symbols, no SF fonts** (Apple's license allows them only on Apple
  platforms). Inter replaces SF, JetBrains Mono replaces SF Mono. Lucide
  icons are placeholders until our own SVG icons exist.
- **The cowork data format is a contract.** Tasks, reviews and comments in
  `refs/cowork/main` are written by Mac and Linux users alike. Port the codec
  and merge byte for byte, keep unknown header fields, and test against the
  Mac's test cases. A format change needs matching tests on both sides.
- Work on branches; ask before merging into `main`.
- Commit messages in English, explain why.
