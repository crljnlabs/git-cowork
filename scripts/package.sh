#!/usr/bin/env bash
# Builds release packages from an existing `cargo build --release`:
#
#   scripts/package.sh VERSION OUTDIR [deb] [rpm] [appimage] [tar]
#
# Each package gets a FILE.sha256 next to it, which install.sh checks.
#
# The same layout as packaging/aur/PKGBUILD: `git-cowork` on PATH is the
# command line tool (so `git cowork list` works, `git cowork open` starts the
# app), the app itself is /usr/lib/git-cowork/git-cowork.
#
# Needs dpkg-deb for deb, rpmbuild for rpm, and appimagetool (or
# APPIMAGETOOL=/path) for appimage. Binaries come from target/release, or
# from TARGET_DIR. Nothing outside OUTDIR and a temporary folder is written.
set -euo pipefail
# Failures inside $(…) stop the script too (each package is built in one).
shopt -s inherit_errexit

version=${1:?usage: scripts/package.sh VERSION OUTDIR [deb] [rpm] [appimage] [tar]}
out=${2:?usage: scripts/package.sh VERSION OUTDIR [deb] [rpm] [appimage] [tar]}
shift 2
kinds=("$@")
[ ${#kinds[@]} -eq 0 ] && kinds=(deb rpm appimage tar)

root=$(cd "$(dirname "$0")/.." && pwd)
bin=${TARGET_DIR:-$root/target/release}
for f in git-cowork git-cowork-cli; do
  [ -x "$bin/$f" ] || { echo "missing $bin/$f: run cargo build --release first" >&2; exit 1; }
done
# Debian and RPM versions can't hold "-" the way tags do (v0.1.0-beta.1).
version=${version#v}
pkgver=${version//-/\~}
arch=$(uname -m)
mkdir -p "$out"
out=$(cd "$out" && pwd)
work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT

summary='Git client with a task board and code reviews that live in the repository'

# The installed tree, shared by all three.
stage() {
  local d=$1
  install -Dm755 "$bin/git-cowork" "$d/usr/lib/git-cowork/git-cowork"
  install -Dm755 "$bin/git-cowork-cli" "$d/usr/bin/git-cowork"
  # Like makepkg: no symbols in the package.
  if command -v strip >/dev/null; then
    strip --strip-unneeded "$d/usr/lib/git-cowork/git-cowork" "$d/usr/bin/git-cowork"
  fi
  install -Dm644 "$root/packaging/git-cowork.desktop" "$d/usr/share/applications/git-cowork.desktop"
  for s in 16 24 32 48 64 128 256 512; do
    install -Dm644 "$root/packaging/icons/git-cowork-$s.png" "$d/usr/share/icons/hicolor/${s}x${s}/apps/io.github.crljnlabs.GitCowork.png"
  done
  install -Dm644 "$root/LICENSE" "$d/usr/share/doc/git-cowork/LICENSE"
  install -Dm644 "$root/THIRD-PARTY.md" "$d/usr/share/doc/git-cowork/THIRD-PARTY.md"
  install -Dm644 "$root/crates/app/assets/fonts/Inter-LICENSE.txt" "$d/usr/share/doc/git-cowork/Inter-LICENSE.txt"
  install -Dm644 "$root/crates/app/assets/fonts/JetBrainsMono-LICENSE.txt" "$d/usr/share/doc/git-cowork/JetBrainsMono-LICENSE.txt"
}

deb() {
  local d=$work/deb debarch
  case $arch in x86_64) debarch=amd64 ;; aarch64) debarch=arm64 ;; *) debarch=$arch ;; esac
  stage "$d"
  mkdir -p "$d/DEBIAN"
  local size
  size=$(du -sk --exclude=DEBIAN "$d" | cut -f1)
  # Linked: libxcb and xkbcommon. Loaded at run time: Vulkan, Wayland,
  # fontconfig. The rest are programs it runs.
  cat > "$d/DEBIAN/control" <<EOF
Package: git-cowork
Version: $pkgver
Architecture: $debarch
Maintainer: crljn.labs <crljn.labs@gmail.com>
Installed-Size: $size
Depends: git, libc6, libgcc-s1, libxcb1, libxkbcommon0, libxkbcommon-x11-0, libvulkan1, libwayland-client0, libfontconfig1
Recommends: libnotify-bin, xdg-utils, libsecret-tools, curl, openssh-client
Section: vcs
Priority: optional
Homepage: https://github.com/crljnlabs/git-cowork-linux
Description: $summary
 Linux port of git-cowork: history graph, branches, worktrees and stashes,
 with tasks, reviews and comments stored in the repository and shared with
 the Mac app. \`git cowork open\` starts it; \`git cowork\` is also a command
 line tool for the same tasks and reviews.
EOF
  dpkg-deb --root-owner-group -Zxz --build "$d" "$out/git-cowork_${pkgver}_${debarch}.deb" >/dev/null
  echo "$out/git-cowork_${pkgver}_${debarch}.deb"
}

rpm() {
  local top=$work/rpm
  mkdir -p "$top"/{BUILD,RPMS,SOURCES,SPECS,SRPMS,BUILDROOT}
  stage "$top/tree"
  cat > "$top/SPECS/git-cowork.spec" <<EOF
Name:           git-cowork
Version:        $pkgver
Release:        1
Summary:        $summary
License:        MIT
URL:            https://github.com/crljnlabs/git-cowork-linux
Requires:       git
Requires:       libxcb
Requires:       libxkbcommon
Requires:       libxkbcommon-x11
Requires:       vulkan-loader
Requires:       libwayland-client
Requires:       fontconfig
Recommends:     libnotify
Recommends:     xdg-utils
Recommends:     libsecret
Recommends:     curl
Recommends:     openssh-clients
AutoReqProv:    no

%description
Linux port of git-cowork: history graph, branches, worktrees and stashes,
with tasks, reviews and comments stored in the repository and shared with
the Mac app. "git cowork open" starts it; "git cowork" is also a command
line tool for the same tasks and reviews.

%install
cp -a $top/tree/. %{buildroot}/

%files
/usr/lib/git-cowork
/usr/bin/git-cowork
/usr/share/applications/git-cowork.desktop
/usr/share/icons/hicolor/*/apps/io.github.crljnlabs.GitCowork.png
%doc /usr/share/doc/git-cowork
EOF
  rpmbuild --quiet --define "_topdir $top" --define "debug_package %{nil}" --define "__strip /bin/true" \
    -bb "$top/SPECS/git-cowork.spec"
  local f
  f=$(find "$top/RPMS" -name '*.rpm' | head -n1)
  cp "$f" "$out/"
  echo "$out/$(basename "$f")"
}

appimage() {
  local d=$work/AppDir tool=${APPIMAGETOOL:-appimagetool}
  stage "$d"
  cp "$root/packaging/git-cowork.desktop" "$d/git-cowork.desktop"
  # In the AppImage the app isn't in /usr/lib: AppRun starts it.
  sed -i 's|^Exec=.*|Exec=git-cowork %f|' "$d/git-cowork.desktop"
  cp "$root/packaging/icons/git-cowork-256.png" "$d/io.github.crljnlabs.GitCowork.png"
  cat > "$d/AppRun" <<'EOF'
#!/bin/sh
# `git-cowork-x86_64.AppImage cli …` runs the command line tool instead.
here=$(dirname "$(readlink -f "$0")")
if [ "${1:-}" = cli ]; then
  shift
  GIT_COWORK_APP="$APPIMAGE" exec "$here/usr/bin/git-cowork" "$@"
fi
exec "$here/usr/lib/git-cowork/git-cowork" "$@"
EOF
  chmod 755 "$d/AppRun"
  ARCH=$arch "$tool" --no-appstream "$d" "$out/git-cowork-$version-$arch.AppImage" >/dev/null
  echo "$out/git-cowork-$version-$arch.AppImage"
}

# For install.sh: the tree under one folder, unpacked into ~/.local
# (bin/, lib/git-cowork/, share/). Its version is the tag's, as given.
tarball() {
  local name="git-cowork-$version-linux-$arch" d=$work/tar
  stage "$d/stage"
  mkdir -p "$d/$name"
  cp -a "$d/stage/usr/." "$d/$name/"
  tar -C "$d" --owner=0 --group=0 -czf "$out/$name.tar.gz" "$name"
  echo "$out/$name.tar.gz"
}

for k in "${kinds[@]}"; do
  case $k in
    deb) f=$(deb | tail -n1) ;;
    rpm) f=$(rpm | tail -n1) ;;
    appimage) f=$(appimage | tail -n1) ;;
    tar) f=$(tarball | tail -n1) ;;
    *) echo "unknown package kind: $k" >&2; exit 1 ;;
  esac
  (cd "$out" && sha256sum "$(basename "$f")" > "$(basename "$f").sha256")
  echo "$f"
done
