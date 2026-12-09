#!/bin/bash
# Makes a release of git-cowork-linux, all the way to Homebrew:
#
#   scripts/release.sh [VERSION] [--dry-run]
#
# 1. The version: VERSION, else asked; Enter takes the proposal, the current
#    version with its last number raised (0.1.0 -> 0.1.1), or the current one
#    when it has no release yet.
# 2. Sets it in the crates and Cargo.lock, commits "Release vVERSION" and
#    pushes it to main.
# 3. Tags vVERSION and pushes the tag. GitHub's Packages workflow then builds
#    and tests the Linux and Windows files and makes the release.
# 4. Meanwhile builds the .dmg here, signed and notarized (package-mac.sh).
# 5. Waits for the workflow, then adds the .dmg to the release.
# 6. Writes Casks/git-cowork-linux.rb in the Homebrew tap with the version
#    and the .dmg's checksum, commits and pushes it. From then on:
#    brew install --cask --force crljnlabs/tap/git-cowork-linux (the same line updates)
#
# --dry-run: checks everything and shows the version change and the cask,
# changes nothing.
#
# After a failure run it again with the same VERSION: the version commit and
# the tag are kept when they are already there.
#
# Needs: macOS on Apple silicon; the Developer ID certificate and the notary
# profile (see package-mac.sh); gh, signed in; this repository clean and at
# origin/main. The tap folder (a clone of crljnlabs/homebrew-tap) is asked
# once and remembered in ~/.config/crljnlabs/homebrew-tap, the same file
# Anydeck's and actlete's build.py use; it must be clean.
set -euo pipefail
cd "$(dirname "$0")/.."

REPO="crljnlabs/git-cowork-linux"
CASK="git-cowork-linux"
TAP_CONFIG="$HOME/.config/crljnlabs/homebrew-tap"
TAP_DEFAULT="$HOME/Coding/homebrew-tap"
CRATES=(crates/app/Cargo.toml crates/cli/Cargo.toml crates/core/Cargo.toml)

say() { printf '==> %s\n' "$*"; }
fail() { printf 'error: %s\n' "$*" >&2; exit 1; }

dry=0
version=""
for a in "$@"; do
  case $a in
    --dry-run) dry=1 ;;
    -*) fail "unknown option $a" ;;
    *) version="${a#v}" ;;
  esac
done

# ---- checks, before anything changes

[ "$(uname -s)" = Darwin ] || fail "macOS only: the .dmg is built and notarized here"
[ "$(uname -m)" = arm64 ] || fail "Apple silicon only: the cask installs an arm64 build"
command -v gh >/dev/null || fail "the GitHub CLI is missing: brew install gh"
command -v cargo >/dev/null || fail "cargo is missing: install Rust with rustup (https://rustup.rs)"
gh auth status >/dev/null 2>&1 || fail "the GitHub CLI is not signed in: gh auth login"

git fetch -q origin
[ -z "$(git status --porcelain --untracked-files=no)" ] || fail "uncommitted changes here: a release is made from main as it is on GitHub"
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || fail "this checkout isn't at origin/main: git switch main && git pull"

# owner/name of a folder's GitHub remote, when it is a clone of a homebrew-* repo.
tap_repo() {
  [ -d "$1/.git" ] || return 1
  git -C "$1" remote get-url origin 2>/dev/null | sed -nE 's#.*github\.com[:/]([^/]+/homebrew-[^/]+)$#\1#p' | sed 's/\.git$//' | grep .
}

tap=""
if [ -f "$TAP_CONFIG" ]; then
  tap="$(head -1 "$TAP_CONFIG")"
  tap="${tap/#\~/$HOME}"
  tap_repo "$tap" >/dev/null || { say "The remembered tap folder $tap is gone or no clone of a homebrew-* repo"; tap=""; }
fi
while [ -z "$tap" ]; do
  read -r -p "Folder of your clone of crljnlabs/homebrew-tap [$TAP_DEFAULT]: " answer || fail "no tap folder given"
  answer="${answer:-$TAP_DEFAULT}"
  answer="${answer/#\~/$HOME}"
  if tap_repo "$answer" >/dev/null; then
    tap="$(cd "$answer" && pwd)"
    if [ $dry = 0 ]; then
      mkdir -p "$(dirname "$TAP_CONFIG")"
      printf '%s\n' "$tap" > "$TAP_CONFIG"
      say "Remembered in $TAP_CONFIG"
    fi
  else
    echo "$answer is no git clone of a GitHub repo named homebrew-*. Try again."
  fi
done
[ -z "$(git -C "$tap" status --porcelain)" ] || fail "the tap folder $tap has uncommitted changes: commit or drop them"
git -C "$tap" pull --ff-only --quiet || fail "the tap folder $tap can't be brought up to date (git pull --ff-only)"

# ---- the version

current="$(sed -n 's/^version = "\(.*\)"/\1/p' crates/app/Cargo.toml | head -1)"
tag_exists() { git rev-parse -q --verify "refs/tags/$1" >/dev/null || [ -n "$(git ls-remote --tags origin "refs/tags/$1")" ]; }

if tag_exists "v$current"; then
  IFS=. read -r major minor patch <<< "$current"
  proposal="$major.$minor.$((patch + 1))"
else
  proposal="$current"
fi
if [ -z "$version" ]; then
  [ -t 0 ] || fail "no VERSION given and nobody to ask: scripts/release.sh 1.2.3"
  # Enter takes the proposal; end of input (Ctrl-D) cancels.
  read -r -p "Version (now $current) [$proposal]: " version || { echo; fail "cancelled"; }
  version="${version:-$proposal}"
  version="${version#v}"
fi
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "$version isn't a version like 1.2.3"
tag="v$version"

# Higher than the current version, or the current one: its first release, or
# a second run after a failure.
if [ "$version" != "$current" ]; then
  [ "$(printf '%s\n%s\n' "$current" "$version" | sort -V | tail -1)" = "$version" ] || fail "$version is lower than the current version $current"
  ! tag_exists "$tag" || fail "the tag $tag exists already, but the crates say $current"
fi
if tag_exists "$tag"; then
  git fetch -q origin "refs/tags/$tag:refs/tags/$tag" 2>/dev/null || true
  [ "$(git rev-parse "$tag^{commit}")" = "$(git rev-parse HEAD)" ] || fail "the tag $tag exists on another commit: pick another version"
fi

dmg="dist/$CASK-$version-macos-arm64.dmg"

bump() {
  for c in "${CRATES[@]}"; do
    sed -i '' "1,/^version = /s/^version = \".*\"/version = \"$version\"/" "$c"
  done
  if ! cargo update --workspace --offline --quiet; then
    git restore -- Cargo.lock "${CRATES[@]}"
    fail "cargo couldn't update Cargo.lock for $version"
  fi
  local changed
  changed="$(git diff --name-only | sort | tr '\n' ' ')"
  if [ "$changed" != "Cargo.lock crates/app/Cargo.toml crates/cli/Cargo.toml crates/core/Cargo.toml " ]; then
    git restore -- Cargo.lock "${CRATES[@]}"
    fail "setting the version changed other files than expected: $changed"
  fi
}

cask_text() {  # $1: sha256 of the .dmg
  cat <<EOF
cask "$CASK" do
  version "$version"
  sha256 "$1"

  url "https://github.com/$REPO/releases/download/v#{version}/$CASK-#{version}-macos-arm64.dmg"
  name "$CASK"
  desc "Git client with a task board and reviews stored in the repository"
  homepage "https://github.com/$REPO"

  # Apple silicon only: there is no Intel build. macOS 14: build-mac-app.sh's
  # LSMinimumSystemVersion.
  depends_on arch: :arm64
  depends_on macos: :sonoma

  app "$CASK.app"

  zap trash: "~/Library/Application Support/git-cowork"
end
EOF
}

if [ $dry = 1 ]; then
  say "Dry run: $current -> $version, tap $tap ($(tap_repo "$tap"))"
  if [ "$version" != "$current" ]; then
    bump
    git --no-pager diff --stat
    git restore -- Cargo.lock "${CRATES[@]}"
  fi
  if tag_exists "$tag"; then say "The tag $tag is there already: it would be kept"; else say "Would tag $tag and push it"; fi
  say "Would build $dmg, add it to the release $tag and write $tap/Casks/$CASK.rb:"
  cask_text "<sha256 of the .dmg>"
  exit 0
fi

# ---- 2. version commit

if [ "$version" != "$current" ]; then
  say "Setting the version to $version"
  bump
  git add -- Cargo.lock "${CRATES[@]}"
  git commit -q -m "Release $tag"
  git push -q origin HEAD:main || fail "pushing to main failed; the commit \"Release $tag\" is only here (git reset --hard origin/main drops it)"
fi

# ---- 3. tag

if tag_exists "$tag"; then
  say "The tag $tag is there already"
else
  # -a; signed when git is set up to sign tags (tag.gpgSign).
  git tag -a "$tag" -m "$CASK $version"
  git push -q origin "refs/tags/$tag"
  say "Tagged $tag: GitHub builds the Linux and Windows files now"
fi

# ---- 4. the .dmg

scripts/package-mac.sh "$version"
[ -f "$dmg" ] || fail "package-mac.sh made no $dmg"

# ---- 5. wait for the workflow, add the .dmg

say "Looking for the Packages workflow of $tag"
run=""
for _ in $(seq 60); do
  run="$(gh run list -R "$REPO" --workflow packages.yml --branch "$tag" --limit 1 --json databaseId --jq '.[0].databaseId // empty')"
  [ -n "$run" ] && break
  sleep 5
done
[ -n "$run" ] || fail "no Packages run for $tag on GitHub after 5 minutes"
say "Waiting for it to finish (about 20 minutes): https://github.com/$REPO/actions/runs/$run"
gh run watch "$run" -R "$REPO" --exit-status --interval 30 >/dev/null \
  || fail "the Packages workflow failed: https://github.com/$REPO/actions/runs/$run (fix it, then release a new version)"
gh release view "$tag" -R "$REPO" >/dev/null 2>&1 || fail "the workflow finished but there is no release $tag"
gh release upload "$tag" -R "$REPO" "$dmg" "$dmg.sha256" --clobber
say "Added $(basename "$dmg") to https://github.com/$REPO/releases/tag/$tag"

# ---- 6. the cask

sha="$(shasum -a 256 "$dmg" | cut -d' ' -f1)"
git -C "$tap" pull --ff-only --quiet
mkdir -p "$tap/Casks"
cask_text "$sha" > "$tap/Casks/$CASK.rb"
git -C "$tap" add "Casks/$CASK.rb"
if git -C "$tap" diff --cached --quiet; then
  say "The cask already says $version with this .dmg"
else
  git -C "$tap" commit -q -m "$CASK $version"
  git -C "$tap" push -q
  say "Updated the cask in $(tap_repo "$tap")"
fi
say "Released $version: brew install --cask --force crljnlabs/tap/$CASK  (the same line updates)"
