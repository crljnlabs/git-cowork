#!/bin/bash
# Builds dist/git-cowork.app on macOS (release, this Mac's architecture)
# and signs it ad-hoc, like the Mac app's Scripts/build-app.sh. Apps you
# build yourself aren't quarantined, so it opens without a developer account.
# The bundle id stays com.crljnlabs.git-cowork-linux from before the rename
# (the app was git-cowork-linux.app): macOS keeps its keychain access and
# permissions, and it stays apart from the former Swift app (ai.smao.git-cowork).
# --install puts it into /Applications as well, in place of the one there.
# That copy doesn't offer updates: a release would replace your own build.
set -euo pipefail
cd "$(dirname "$0")/.."

INSTALL=""
case "${1:-}" in
  "") ;;
  --install) INSTALL="/Applications/git-cowork.app"; export GIT_COWORK_OWN_BUILD=1 ;;
  *) echo "usage: $0 [--install]"; exit 2 ;;
esac

[ "$(uname -s)" = Darwin ] || { echo "macOS only"; exit 1; }
# Homebrew's rustup leaves cargo out of PATH (keg-only); rustup.rs puts it
# in ~/.cargo/bin.
if ! command -v cargo >/dev/null; then
  for d in "$HOME/.cargo/bin" /opt/homebrew/opt/rustup/bin /usr/local/opt/rustup/bin; do
    if [ -x "$d/cargo" ]; then export PATH="$d:$PATH"; break; fi
  done
fi
command -v cargo >/dev/null || { echo "cargo is missing: install Rust with rustup (brew install rustup, then rustup default stable)"; exit 1; }

APP="dist/git-cowork.app"
echo "→ Building release binary"
cargo build --release -p git-cowork
BIN="target/release/git-cowork"
[ -x "$BIN" ] || { echo "Build failed"; exit 1; }

echo "→ Assembling $APP"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/git-cowork"

# VERSION from the caller (scripts/package-mac.sh), else Cargo.toml. The
# bundle version takes digits and dots only: 0.2.0-beta.1 shows as 0.2.0.
VERSION="${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' crates/app/Cargo.toml | head -1)}"
VERSION="${VERSION#v}"
VERSION="${VERSION%%-*}"
BUILD="$(git describe --always --dirty --abbrev=7 --exclude '*' 2>/dev/null || echo unknown)"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>git-cowork</string>
  <key>CFBundleDisplayName</key><string>git-cowork</string>
  <key>CFBundleIdentifier</key><string>com.crljnlabs.git-cowork-linux</string>
  <key>CFBundleExecutable</key><string>git-cowork</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$BUILD</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleLocalizations</key><array><string>en</string><string>de</string></array>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint -s "$APP/Contents/Info.plist"

# The icon from packaging/icons (largest is 512 px, so no 512@2x).
echo "→ Making icon"
ICONSET="target/AppIcon.iconset"
rm -rf "$ICONSET"; mkdir -p "$ICONSET"
SRC="packaging/icons/git-cowork-512.png"
for s in 16 32 128 256; do
  sips -z $s $s "$SRC" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  sips -z $((s*2)) $((s*2)) "$SRC" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
cp "$SRC" "$ICONSET/icon_512x512.png"
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

echo "→ Signing (ad-hoc)"
codesign --force --sign - --timestamp=none "$APP"
echo "✓ Built $APP ($VERSION, $BUILD)"

if [ -n "$INSTALL" ]; then
  if pgrep -qf "^$INSTALL/Contents/MacOS/git-cowork"; then
    echo "git-cowork is running: quit it (⌘Q), then run this again"; exit 1
  fi
  # Copied beside it first: a copy that fails leaves the installed app alone.
  rm -rf "$INSTALL.new"
  ditto "$APP" "$INSTALL.new"
  rm -rf "$INSTALL"
  mv "$INSTALL.new" "$INSTALL"
  echo "✓ Installed $INSTALL"
fi
