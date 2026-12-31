<p align="center">
  <img src="packaging/icons/git-cowork-128.png" width="128" height="128" alt="git-cowork icon">
</p>

<h1 align="center">git-cowork</h1>

<p align="center">
  The small, fast git client with a task board and code reviews that live inside your repo, for Linux, Windows and Mac.<br>
  It continues the <a href="https://github.com/michael-smao/git-cowork">Swift Mac app</a>, which is no longer developed: same tasks and reviews, in the same repository. Work in progress.
</p>

<p align="center">
  <a href="https://github.com/crljnlabs/git-cowork/releases"><img src="https://img.shields.io/github/v/release/crljnlabs/git-cowork?include_prereleases&label=release" alt="Newest release"></a>
  <img src="https://img.shields.io/badge/Linux-x86__64-black?logo=linux&logoColor=white" alt="Linux x86_64">
  <img src="https://img.shields.io/badge/Windows-x86__64-black" alt="Windows x86_64">
  <img src="https://img.shields.io/badge/macOS-14%2B-black?logo=apple" alt="macOS 14+">
  <img src="https://img.shields.io/badge/Apple%20Silicon-arm64-black" alt="Apple Silicon">
  <img src="https://img.shields.io/badge/Rust-GPUI-B7410E?logo=rust&logoColor=white" alt="Rust with GPUI">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>

<p align="center">
  <img src="docs/images/history.webp" alt="History view: commit graph with branches, worktrees and uncommitted changes">
</p>

## Install

**Mac** (Apple Silicon, macOS 14 or newer), with Homebrew:

```bash
brew install --cask --force crljnlabs/tap/git-cowork
```

The same line updates, and `--force` replaces a `git-cowork.app` that
was installed another way.

**Windows** (x86_64), in PowerShell, without administrator:

```powershell
irm https://raw.githubusercontent.com/crljnlabs/git-cowork/main/install.ps1 | iex
```

The Debian and Fedora lines download the newest release and install it with the system's package
manager; running the same line again updates.

**Debian and Ubuntu** (x86_64, Debian 12 / Ubuntu 22.04 or newer):

```bash
v=$(curl -fsSL https://api.github.com/repos/crljnlabs/git-cowork/releases | sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p' | head -1)
curl -fLo /tmp/git-cowork.deb https://github.com/crljnlabs/git-cowork/releases/download/v$v/git-cowork_${v}_amd64.deb
sudo apt install /tmp/git-cowork.deb
```

**Fedora** (x86_64, Fedora 36 or newer):

```bash
v=$(curl -fsSL https://api.github.com/repos/crljnlabs/git-cowork/releases | sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p' | head -1)
sudo dnf install https://github.com/crljnlabs/git-cowork/releases/download/v$v/git-cowork-$v-1.x86_64.rpm
```

**Arch Linux** (x86_64): from the next release on, each release has an Arch
package, `git-cowork-VERSION-1-x86_64.pkg.tar.zst`. Download it from the
[releases](https://github.com/crljnlabs/git-cowork/releases) and install it
with pacman, which brings what it needs along:

```bash
sudo pacman -U ./git-cowork-*-x86_64.pkg.tar.zst
```

`sudo pacman -R git-cowork` removes it. Or build the newest commit with
`makepkg` and install it with pacman (needs `base-devel`):

```bash
mkdir -p /tmp/git-cowork-pkg && cd /tmp/git-cowork-pkg
curl -fLO https://raw.githubusercontent.com/crljnlabs/git-cowork/main/packaging/aur/PKGBUILD
makepkg -si
```

Running it again updates; `sudo pacman -R git-cowork-git` removes it.

**Switching from the Swift Mac app or from `git-cowork-linux`** (this app's
name until version 0.1.4): remove them first, then install as above. Tasks
and reviews live in your repositories and stay, and so do git-cowork-linux's
settings.

```bash
brew uninstall --cask michael-smao/tap/git-cowork
```

```bash
brew uninstall --cask crljnlabs/tap/git-cowork-linux
```

**Without Homebrew**, one line as for the Mac app: it downloads the newest
release, checks its checksum and installs the app (on Linux and Windows also
the `git cowork` command), without root or administrator. Running it again
updates.

```bash
# Linux (x86_64) and macOS (Apple Silicon), in a terminal
curl -fsSL https://raw.githubusercontent.com/crljnlabs/git-cowork/main/install.sh | bash
```

```powershell
# Windows, in PowerShell
irm https://raw.githubusercontent.com/crljnlabs/git-cowork/main/install.ps1 | iex
```

- **Linux**: into `~/.local`: the app in `lib/git-cowork`, `git cowork` in
  `bin`, a menu entry and icons. Needs glibc 2.35 or newer (Debian 12,
  Ubuntu 22.04, Fedora 36 and newer).
- **macOS**: `git-cowork.app` in `/Applications` (or `~/Applications`),
  signed and notarized. It replaces the former Swift app of the same name.
- **Windows**: for your user in `%LOCALAPPDATA%\Programs\git-cowork`, with a
  Start menu entry and `git cowork` on PATH. Remove it in Settings › Apps.

`GIT_COWORK_VERSION=0.2.0` installs a specific release, `GIT_COWORK_PREFIX=DIR`
(install.sh) another folder.

Each release also has the files themselves: a `.deb`, an `.rpm`, an Arch
`.pkg.tar.zst`, an AppImage,
the Windows setup `.exe` and a `.zip`, the macOS `.dmg`, each with a `.sha256`.
On Arch, `packaging/aur/PKGBUILD` builds the newest commit.

Every half hour git-cowork asks GitHub for a newer release that has the file
for your system (Settings › Updates turns it off; nothing about you or your
repositories is sent). Then the status bar shows "Update to X", and Update Now
installs it the way this copy was installed (Homebrew, `install.sh`, the
Windows setup, apt, dnf or pacman, or a new AppImage) and starts git-cowork
again. System packages ask for your password. For the Windows `.zip` it opens the release.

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
scripts/release.sh            # asks for the version (Enter raises the last number), then pre-release or not
scripts/release.sh --stable   # a normal release, shown as "Latest" on GitHub
scripts/release.sh --dry-run  # shows what it would do, changes nothing
```

**Pre-release or not.** GitHub shows a pre-release with a "Pre-release"
label and never as "Latest"; downloads, the install lines and Homebrew work
the same either way. The script asks, and Enter keeps what the newest
release is. `--prerelease` or `--stable` answer beforehand. To change a
release that's out: on its page on GitHub, Edit › "Set as a pre-release" or
"Set as the latest release", or
`gh release edit v0.1.0 --prerelease=false --latest`.

It does, in order:

1. Sets the version in the crates and `Cargo.lock`, commits "Release vX.Y.Z"
   and pushes it to `main` (Settings shows the version; the workflow refuses
   a tag that differs).
2. Tags `vX.Y.Z` and pushes the tag. The `Packages` workflow builds and tests
   the Linux and Windows files, tries `install.sh` and `install.ps1` on them,
   and makes the release.
3. Builds the notarized `.dmg` (`scripts/package-mac.sh`) and, once the
   workflow is done, adds it to the release. Only then marks it as asked
   (the workflow makes every release a pre-release, so it is never "Latest"
   without its `.dmg`).
4. Writes `Casks/git-cowork.rb` in the Homebrew tap
   ([crljnlabs/homebrew-tap](https://github.com/crljnlabs/homebrew-tap)) with
   the new version and the `.dmg`'s checksum, and pushes it. The tap folder is
   asked once and remembered, like Anydeck's.

After a failure, run it again with the same version: what is done is kept.
Give `--stable` or `--prerelease` again: the release made the first time is a
pre-release until the end, so Enter would take that.

The Windows installer isn't signed: a browser download gets one SmartScreen
warning ("More info" › "Run anyway"). With `install.ps1` there should be
none, since Windows marks only browser downloads (not seen on a real PC yet).
