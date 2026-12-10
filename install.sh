#!/bin/bash
# Installs or updates git-cowork from the newest GitHub release, as the
# Mac app's install.sh does:
#
#   curl -fsSL https://raw.githubusercontent.com/crljnlabs/git-cowork/main/install.sh | bash
#
# Linux (x86_64): the app, the `git cowork` command, a menu entry and icons
#   in ~/.local (no root needed).
# macOS (Apple Silicon): git-cowork.app in /Applications, or
#   ~/Applications if you can't write there. Downloading with curl (not a
#   browser) means macOS doesn't quarantine it; it is notarized anyway.
# Windows: install.ps1.
#
# Running the same line again updates. Optional settings (environment variables):
#   GIT_COWORK_VERSION=0.2.0       a specific release instead of the newest
#   GIT_COWORK_PREFIX=DIR          where it goes (Linux default ~/.local: DIR/bin,
#                                  DIR/lib/git-cowork, DIR/share; macOS: the
#                                  folder for the .app)
#   GIT_COWORK_REPO=owner/name     install from a fork
set -euo pipefail

say() { printf '%s\n' "$*"; }
fail() { printf 'git-cowork install: %s\n' "$*" >&2; exit 1; }

# Everything runs from main, called on the last line: if the download of
# this script stops halfway (curl | bash), nothing runs at all.
main() {
  local REPO="${GIT_COWORK_REPO:-crljnlabs/git-cowork}"
  # For testing against a local copy of the release files.
  local DOWNLOADS="${GIT_COWORK_DOWNLOAD_BASE:-https://github.com/$REPO/releases/download}"
  local API="${GIT_COWORK_API_BASE:-https://api.github.com/repos/$REPO}"

  local OS ARCH
  OS="$(uname -s)"
  ARCH="$(uname -m)"
  case "$OS/$ARCH" in
    Linux/x86_64) ;;
    Darwin/arm64) ;;
    Linux/*) fail "there are only x86_64 builds for Linux so far (this is $ARCH). Build it yourself: see README.md." ;;
    Darwin/*) fail "the macOS build needs an Apple Silicon Mac." ;;
    *) fail "$OS isn't supported here. On Windows, use install.ps1." ;;
  esac
  command -v curl >/dev/null || fail "needs curl."

  # Which version: the one asked for, or the newest release. The list, not
  # /releases/latest: that one leaves out pre-releases, and all are so far.
  local VERSION="${GIT_COWORK_VERSION:-}"
  if [ -z "$VERSION" ]; then
    VERSION="$(curl -fsSL "$API/releases?per_page=1" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"v\{0,1\}\([^"]*\)".*/\1/p' | head -1)" || true
    [ -n "$VERSION" ] || fail "couldn't find a release of $REPO."
  fi
  VERSION="${VERSION#v}"
  # It becomes part of URLs and file names, so only plain versions.
  [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || fail "\"$VERSION\" isn't a version number like 1.2.3."

  local WORK
  WORK="$(mktemp -d "${TMPDIR:-/tmp}/git-cowork-install.XXXXXX")"
  CLEANUP_WORK="$WORK"
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP

  if [ "$OS" = Darwin ]; then
    install_mac
  else
    install_linux
  fi
}

# Downloads FILE of the release and its FILE.sha256 into $WORK, and checks it.
fetch() {
  local file=$1
  say "→ Downloading $file"
  curl -fSL --progress-bar -o "$WORK/$file" "$DOWNLOADS/v$VERSION/$file" \
    || fail "download failed: $DOWNLOADS/v$VERSION/$file (does release v$VERSION have a build for this system?)"
  curl -fsSL -o "$WORK/$file.sha256" "$DOWNLOADS/v$VERSION/$file.sha256" || fail "checksum download failed."
  local want got
  want="$(cut -d' ' -f1 < "$WORK/$file.sha256")"
  if command -v sha256sum >/dev/null; then
    got="$(sha256sum "$WORK/$file" | cut -d' ' -f1)"
  else
    got="$(shasum -a 256 "$WORK/$file" | cut -d' ' -f1)"
  fi
  [ -n "$want" ] && [ "$want" = "$got" ] || fail "checksum doesn't match; the download is damaged. Try again."
}

install_linux() {
  local PREFIX="${GIT_COWORK_PREFIX:-$HOME/.local}"
  local name="git-cowork-$VERSION-linux-x86_64"
  fetch "$name.tar.gz"
  mkdir -p "$WORK/unpacked"
  tar -xzf "$WORK/$name.tar.gz" -C "$WORK/unpacked" || fail "couldn't unpack the download."
  local src="$WORK/unpacked/$name"
  [ -x "$src/lib/git-cowork/git-cowork" ] && [ -x "$src/bin/git-cowork" ] || fail "the download doesn't contain git-cowork."

  mkdir -p "$PREFIX/bin" "$PREFIX/lib/git-cowork" 2>/dev/null && [ -w "$PREFIX/bin" ] && [ -w "$PREFIX/lib/git-cowork" ] \
    || fail "can't write to $PREFIX. Install somewhere you can: GIT_COWORK_PREFIX=~/.local"
  local verb=Installing
  if [ -e "$PREFIX/lib/git-cowork/git-cowork" ]; then verb=Updating; fi
  say "→ $verb in $PREFIX"
  # Each program copied next to its place, then renamed over it: a running
  # app keeps its old file and the new one is there for the next start.
  local f
  for f in lib/git-cowork/git-cowork bin/git-cowork; do
    cp "$src/$f" "$PREFIX/$f.new" && chmod 755 "$PREFIX/$f.new" && mv -f "$PREFIX/$f.new" "$PREFIX/$f" \
      || fail "couldn't write $PREFIX/$f."
  done
  # The menu entry starts the app where it now is.
  mkdir -p "$PREFIX/share/applications"
  sed "s|^Exec=.*|Exec=\"$PREFIX/lib/git-cowork/git-cowork\" %f|" "$src/share/applications/git-cowork.desktop" \
    > "$PREFIX/share/applications/git-cowork.desktop"
  # Each icon keeps the name the release's menu entry gives it: git-cowork
  # up to 0.1.1, then io.github.crljnlabs.GitCowork (an icon theme without
  # it made KDE fall back from git-cowork to the theme's plain git icon).
  local icon
  for icon in "$src"/share/icons/hicolor/*/apps/*.png; do
    local size
    size="$(basename "$(dirname "$(dirname "$icon")")")"
    mkdir -p "$PREFIX/share/icons/hicolor/$size/apps"
    cp "$icon" "$PREFIX/share/icons/hicolor/$size/apps/$(basename "$icon")"
    # An older install's icon under the old name.
    if [ "$(basename "$icon")" != git-cowork.png ]; then
      rm -f "$PREFIX/share/icons/hicolor/$size/apps/git-cowork.png"
    fi
  done
  mkdir -p "$PREFIX/share/doc/git-cowork"
  cp -R "$src/share/doc/git-cowork/." "$PREFIX/share/doc/git-cowork/"
  command -v update-desktop-database >/dev/null && update-desktop-database -q "$PREFIX/share/applications" 2>/dev/null || true
  command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$PREFIX/share/icons/hicolor" 2>/dev/null || true

  say "✓ git-cowork $VERSION installed in $PREFIX"
  say "  Start it from the application menu, or with: git cowork open"
  case ":$PATH:" in
    *":$PREFIX/bin:"*) ;;
    *) say "  To use \`git cowork\` in a terminal, add $PREFIX/bin to your PATH:"
       say "    echo 'export PATH=\"$PREFIX/bin:\$PATH\"' >> ~/.bashrc" ;;
  esac
  if [ -x /usr/lib/git-cowork/git-cowork ]; then
    say "  A package of git-cowork is installed too (/usr/lib/git-cowork); whichever comes first on PATH runs."
  fi
  command -v git >/dev/null || say "  git-cowork needs git: install it with your package manager."
  # The libraries the app loads (the .deb and .rpm name them as dependencies).
  local missing
  missing="$(ldd "$PREFIX/lib/git-cowork/git-cowork" 2>/dev/null | sed -n 's/^[[:space:]]*\([^ ]*\) => not found.*/\1/p' | tr '\n' ' ')"
  if [ -n "$missing" ]; then
    say "  Missing libraries: $missing"
    say "  Debian/Ubuntu: sudo apt install libxcb1 libxkbcommon0 libxkbcommon-x11-0 libvulkan1 libwayland-client0 libfontconfig1"
    say "  Fedora: sudo dnf install libxcb libxkbcommon libxkbcommon-x11 vulkan-loader libwayland-client fontconfig"
  fi
  if pgrep -x git-cowork >/dev/null 2>&1; then
    say "  git-cowork is running; quit and reopen it to use the new version."
  fi
}

install_mac() {
  local PREFIX="${GIT_COWORK_PREFIX:-}"
  if [ -z "$PREFIX" ]; then
    if [ -w /Applications ]; then PREFIX=/Applications; else PREFIX="$HOME/Applications"; fi
  fi
  mkdir -p "$PREFIX" 2>/dev/null || fail "couldn't create $PREFIX. Install somewhere you can write: GIT_COWORK_PREFIX=~/Applications"
  local APP="$PREFIX/git-cowork.app"
  if [ ! -w "$PREFIX" ] || { [ -e "$APP" ] && [ ! -w "$APP" ]; }; then
    fail "can't write to $APP (it may belong to another user). Install into your own folder instead: GIT_COWORK_PREFIX=~/Applications"
  fi

  local dmg="git-cowork-$VERSION-macos-arm64.dmg"
  fetch "$dmg"
  local mnt="$WORK/mnt"
  mkdir -p "$mnt"
  hdiutil attach -quiet -nobrowse -readonly -noautoopen -mountpoint "$mnt" "$WORK/$dmg" || fail "couldn't open the disk image."
  CLEANUP_MOUNT="$mnt"
  [ -d "$mnt/git-cowork.app" ] || fail "the download doesn't contain git-cowork.app."
  codesign --verify --deep --strict "$mnt/git-cowork.app" 2>/dev/null || fail "the app's signature doesn't verify."

  # Swap in the new app: copy it next to the old one first, then two renames.
  # Until the last rename the old app stays where it is.
  local NEW="$PREFIX/.git-cowork.app.new" OLD="$PREFIX/.git-cowork.app.old"
  CLEANUP_NEW="$NEW" CLEANUP_OLD="$OLD" CLEANUP_APP="$APP"
  rm -rf "$NEW" "$OLD"
  ditto "$mnt/git-cowork.app" "$NEW" || fail "couldn't write to $PREFIX. Install somewhere you can write: GIT_COWORK_PREFIX=~/Applications"
  xattr -dr com.apple.quarantine "$NEW" 2>/dev/null || true
  if [ -e "$APP" ]; then
    # The Swift app of the same name, no longer developed: this one follows it.
    if [ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$APP/Contents/Info.plist" 2>/dev/null)" = ai.smao.git-cowork ]; then
      say "→ Replacing the former Swift git-cowork (no longer developed; tasks and reviews in your repositories stay)"
    fi
    say "→ Replacing $APP"
    mv "$APP" "$OLD" || fail "couldn't move the old $APP aside. Quit git-cowork, or install with GIT_COWORK_PREFIX=~/Applications"
  else
    say "→ Installing to $APP"
  fi
  mv "$NEW" "$APP" || fail "couldn't put the new app in place."
  CLEANUP_OLD=""   # done: the old app is not restored any more
  rm -rf "$OLD"

  say "✓ git-cowork $VERSION installed in $APP"
  if ! xcode-select -p >/dev/null 2>&1; then
    say "  git-cowork needs git. Install Apple's command line tools:  xcode-select --install"
  fi
  if pgrep -f "git-cowork.app/Contents/MacOS/" >/dev/null 2>&1; then
    say "  git-cowork is running; quit and reopen it to use the new version."
  fi
}

CLEANUP_WORK="" CLEANUP_MOUNT="" CLEANUP_NEW="" CLEANUP_OLD="" CLEANUP_APP=""
cleanup() {
  [ -n "$CLEANUP_MOUNT" ] && hdiutil detach -quiet "$CLEANUP_MOUNT" 2>/dev/null
  [ -n "$CLEANUP_NEW" ] && rm -rf "$CLEANUP_NEW"
  if [ -n "$CLEANUP_OLD" ] && [ -d "$CLEANUP_OLD" ]; then
    # Moved aside but the new app never arrived: put the old one back.
    if [ -e "$CLEANUP_APP" ]; then rm -rf "$CLEANUP_OLD"; else mv "$CLEANUP_OLD" "$CLEANUP_APP"; fi
  fi
  [ -n "$CLEANUP_WORK" ] && rm -rf "$CLEANUP_WORK"
  return 0
}

main "$@"
