#!/bin/bash
# Builds the macOS installer: a disk image with git-cowork.app, signed
# with a Developer ID and notarized by Apple, so it opens without a warning
# on any Mac (offline too: the ticket is stapled to it).
#
#   scripts/package-mac.sh [VERSION] [OUTDIR] [--no-notarize] [--upload]
#   -> OUTDIR/git-cowork-VERSION-macos-ARCH.dmg and .dmg.sha256
#      (dist/git-cowork.app, built on the way, is removed again)
#
# VERSION defaults to crates/app/Cargo.toml's, OUTDIR to dist.
#
# The certificate, first found wins:
#   MACOS_SIGN_IDENTITY   name or SHA-1 of a certificate in the keychain
#   else the first valid "Developer ID Application: …" in the keychain
#
# Notarization, first found wins:
#   MACOS_NOTARY_KEY (path of the .p8), MACOS_NOTARY_KEY_ID, MACOS_NOTARY_ISSUER
#                         an App Store Connect API key, for CI
#   MACOS_NOTARY_PROFILE  a keychain profile (default crljn-notary), made once with
#                         xcrun notarytool store-credentials crljn-notary --key … --key-id … --issuer …
#
# --no-notarize: signed with the Developer ID but not sent to Apple. Fine for
# a test on this Mac, not for a download (Gatekeeper warns).
#
# --upload: adds the .dmg and its .sha256 to the GitHub release vVERSION,
# which the Packages workflow made for the tag (install.sh downloads it from
# there). Needs `gh`, signed in.
set -euo pipefail
cd "$(dirname "$0")/.."

[ "$(uname -s)" = Darwin ] || { echo "macOS only" >&2; exit 1; }

notarize=1
upload=0
args=()
for a in "$@"; do
  case $a in
    --no-notarize) notarize=0 ;;
    --upload) upload=1 ;;
    -*) echo "unknown option $a" >&2; exit 2 ;;
    *) args+=("$a") ;;
  esac
done
version="${args[0]:-$(sed -n 's/^version = "\(.*\)"/\1/p' crates/app/Cargo.toml | head -1)}"
version="${version#v}"
out="${args[1]:-dist}"
arch="$(uname -m)"
[ $upload = 0 ] || [ $notarize = 1 ] || { echo "--upload needs notarization: a download others get must open without a warning" >&2; exit 2; }

say() { printf '==> %s\n' "$*"; }
fail() { printf 'error: %s\n' "$*" >&2; exit 1; }

# The certificate, by SHA-1: after a renewal two certificates share a name,
# and codesign refuses an ambiguous one.
identities="$(security find-identity -v -p codesigning)"
if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
  line="$(printf '%s\n' "$identities" | grep -F -e "\"$MACOS_SIGN_IDENTITY\"" -e " $MACOS_SIGN_IDENTITY " | head -1 || true)"
  [ -n "$line" ] || fail "no valid certificate \"$MACOS_SIGN_IDENTITY\" in the keychain"
else
  line="$(printf '%s\n' "$identities" | grep -F '"Developer ID Application: ' | head -1 || true)"
  [ -n "$line" ] || fail "no Developer ID Application certificate in the keychain (Apple Developer Program; or set MACOS_SIGN_IDENTITY)"
fi
sha1="$(printf '%s\n' "$line" | awk '{print $2}')"
name="$(printf '%s\n' "$line" | sed 's/^[^"]*"\(.*\)"$/\1/')"
case $name in "Developer ID Application: "*) ;; *) [ $notarize = 0 ] || fail "\"$name\" is no Developer ID: Apple only notarizes those (or use --no-notarize)" ;; esac

# Checked before building, so a release never comes out unnotarized after
# minutes of work.
credentials=()
if [ $notarize = 1 ]; then
  if [ -n "${MACOS_NOTARY_KEY:-}" ] && [ -n "${MACOS_NOTARY_KEY_ID:-}" ] && [ -n "${MACOS_NOTARY_ISSUER:-}" ]; then
    credentials=(--key "$MACOS_NOTARY_KEY" --key-id "$MACOS_NOTARY_KEY_ID" --issuer "$MACOS_NOTARY_ISSUER")
  else
    profile="${MACOS_NOTARY_PROFILE:-crljn-notary}"
    # The profile lives where `security` can't see it; asking Apple is the one way to know.
    xcrun notarytool history --keychain-profile "$profile" >/dev/null 2>&1 \
      || fail "can't notarize: no keychain profile \"$profile\" (or the keychain is locked). Make it once with
    xcrun notarytool store-credentials $profile --key AuthKey_X.p8 --key-id X --issuer X
or build with --no-notarize"
    credentials=(--keychain-profile "$profile")
  fi
fi

VERSION="$version" scripts/build-mac-app.sh
app="dist/git-cowork.app"
# The .dmg carries the app. A copy left in dist shows in Spotlight as a
# second git-cowork, and opening it starts this build instead of the
# installed app.
trap 'rm -rf "$app"' EXIT

# Hardened runtime and Apple's timestamp: both required for notarization. The
# app needs no entitlements: no JIT, no plug-ins, it only starts programs.
say "Signing with \"$name\""
codesign --force --options runtime --timestamp --sign "$sha1" "$app"
codesign --verify --deep --strict --verbose=1 "$app"

mkdir -p "$out"
dmg="$out/git-cowork-$version-macos-$arch.dmg"
say "Making $dmg"
stage="$(mktemp -d)"
trap 'rm -rf "$stage" "$app"' EXIT
cp -R "$app" "$stage/"
# Drag the app onto this to install.
ln -s /Applications "$stage/Applications"
rm -f "$dmg"
hdiutil create -quiet -volname "git-cowork $version" -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$dmg"
codesign --force --timestamp --sign "$sha1" "$dmg"

if [ $notarize = 1 ]; then
  say "Notarizing with Apple (a few minutes, the first times up to an hour)"
  answer="$stage/notary.json"
  xcrun notarytool submit "$dmg" "${credentials[@]}" --wait --output-format json > "$answer" || true
  status="$(plutil -extract status raw -o - "$answer" 2>/dev/null || echo "no answer")"
  if [ "$status" != Accepted ]; then
    cat "$answer" >&2 || true
    id="$(plutil -extract id raw -o - "$answer" 2>/dev/null || true)"
    [ -z "$id" ] || xcrun notarytool log "$id" "${credentials[@]}" >&2 || true
    fail "Apple didn't notarize $dmg: $status"
  fi
  xcrun stapler staple -q "$dmg"
  xcrun stapler validate -q "$dmg"
  # What Gatekeeper will say to someone who downloaded it.
  spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"
  say "Notarized and stapled"
else
  say "Not notarized (--no-notarize): fine for a test here, Gatekeeper warns on other Macs"
fi

(cd "$out" && shasum -a 256 "$(basename "$dmg")" > "$(basename "$dmg").sha256")
if [ $upload = 1 ]; then
  say "Uploading to the release v$version"
  gh release upload "v$version" "$dmg" "$dmg.sha256" --clobber
fi
say "Done: $dmg"
