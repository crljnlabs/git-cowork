# git-cowork-linux

A Linux version of [git-cowork](https://github.com/michael-smao/git-cowork), the
small, fast git client with a task board and code reviews that live inside
your repo. Work in progress.

The Mac app is included as a git submodule in `git-cowork/`. It is the
reference: tasks and reviews on `refs/cowork/main` must stay compatible with it.

```bash
git clone --recurse-submodules <this repo>
# or, in an existing clone:
git submodule update --init
```

## Install

One line, as for the Mac app: it downloads the newest release, checks its
checksum and installs the app (on Linux and Windows also the `git cowork`
command), without root or administrator. Running it again updates.

```bash
# Linux (x86_64) and macOS (Apple Silicon), in a terminal
curl -fsSL https://raw.githubusercontent.com/crljnlabs/git-cowork-linux/main/install.sh | bash
```

```powershell
# Windows, in PowerShell
irm https://raw.githubusercontent.com/crljnlabs/git-cowork-linux/main/install.ps1 | iex
```

- **Linux**: into `~/.local`: the app in `lib/git-cowork`, `git cowork` in
  `bin`, a menu entry and icons. Needs glibc 2.35 or newer (Debian 12,
  Ubuntu 22.04, Fedora 36 and newer).
- **macOS**: `git-cowork-linux.app` in `/Applications` (or `~/Applications`),
  signed and notarized. The Mac app itself is
  [git-cowork](https://github.com/michael-smao/git-cowork); this is the port.
- **Windows**: for your user in `%LOCALAPPDATA%\Programs\git-cowork`, with a
  Start menu entry and `git cowork` on PATH. Remove it in Settings › Apps.

`GIT_COWORK_VERSION=0.2.0` installs a specific release, `GIT_COWORK_PREFIX=DIR`
(install.sh) another folder.

Each release also has the files themselves: a `.deb`, an `.rpm`, an AppImage,
the Windows setup `.exe` and a `.zip`, the macOS `.dmg`, each with a `.sha256`.
On Arch, `packaging/aur/PKGBUILD` builds the newest commit.

On a Mac (Apple silicon) also with Homebrew. The same line updates, and
`--force` replaces a `git-cowork-linux.app` that was installed another way:

```bash
brew install --cask --force crljnlabs/tap/git-cowork-linux
```

Once a day git-cowork asks GitHub for a newer release (Settings › Updates
turns it off; nothing about you or your repositories is sent). Then the
status bar shows "Update to X": its panel has the line that updates this
copy to copy (the Homebrew line, `install.sh` or `install.ps1`), or for a
`.deb`, `.rpm`, AppImage or `.zip` the link to the release.

`git cowork open [PATH]` starts the app; `git cowork` alone is a command line
tool for the same tasks and reviews (`git cowork list`, `git cowork inbox`).
The AppImage starts the app directly; `git-cowork-x86_64.AppImage cli list`
runs the command line tool.

## Build

Needs Rust (stable, from [rustup](https://rustup.rs)) and git. Libraries and
tools for the build:

```bash
# Debian 13, Ubuntu 24.04
sudo apt install build-essential pkg-config cmake libxcb1-dev libxkbcommon-dev \
  libxkbcommon-x11-dev libwayland-dev libfontconfig-dev libfreetype-dev
# Fedora 45
sudo dnf install gcc gcc-c++ make pkgconf-pkg-config cmake libxcb-devel \
  libxkbcommon-devel libxkbcommon-x11-devel wayland-devel fontconfig-devel freetype-devel
# Arch
sudo pacman -S --needed base-devel cmake libxcb libxkbcommon libxkbcommon-x11 wayland fontconfig freetype2
```

The Mac app is a submodule (its translations are built in):
`git clone --recurse-submodules`, or `git submodule update --init` in a
clone.

```bash
cargo build --release
scripts/package.sh 0.1.0 dist deb       # or rpm, appimage
```

A local build needs the glibc of the machine it was built on. For packages
that run on older systems, use the `Packages` workflow: a tag `v*` builds
them and makes a release, and once the workflow is on the default branch it
can also be started from Actions.

### Release

On a Mac with the Developer ID certificate, in a clean checkout of `main`:

```bash
scripts/release.sh            # asks for the version; Enter raises the last number
scripts/release.sh --dry-run  # shows what it would do, changes nothing
```

It does, in order:

1. Sets the version in the crates and `Cargo.lock`, commits "Release vX.Y.Z"
   and pushes it to `main` (Settings shows the version; the workflow refuses
   a tag that differs).
2. Tags `vX.Y.Z` and pushes the tag. The `Packages` workflow builds and tests
   the Linux and Windows files, tries `install.sh` and `install.ps1` on them,
   and makes the release.
3. Builds the notarized `.dmg` (`scripts/package-mac.sh`) and, once the
   workflow is done, adds it to the release.
4. Writes `Casks/git-cowork-linux.rb` in the Homebrew tap
   ([crljnlabs/homebrew-tap](https://github.com/crljnlabs/homebrew-tap)) with
   the new version and the `.dmg`'s checksum, and pushes it. The tap folder is
   asked once and remembered, like Anydeck's.

After a failure, run it again with the same version: what is done is kept.

The Windows installer isn't signed: a browser download gets one SmartScreen
warning ("More info" › "Run anyway"). With `install.ps1` there should be
none, since Windows marks only browser downloads (not seen on a real PC yet).
