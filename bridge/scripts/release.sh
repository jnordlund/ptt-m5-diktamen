#!/usr/bin/env bash
# Build a Developer ID signed DMG of "PTT Bridge.app" and optionally publish it.
#
# Usage: scripts/release.sh [--publish]
#   (no flag)   Build and sign the DMG in target/release-dmg/; upload nothing.
#   --publish   Also notarize and staple it, then create GitHub release v<version>.
#               Requires a clean main that matches origin/main.
#
# Signing identity: $PTT_RELEASE_IDENTITY if set, else the first "Developer ID
# Application:" identity. Notarization uses the default API key in `asc`.
set -euo pipefail

APP_NAME="PTT Bridge.app"

publish=false
case "${1:-}" in
  "") ;;
  --publish) publish=true ;;
  *) echo "usage: $0 [--publish]" >&2; exit 2 ;;
esac

cd "$(dirname "$0")/.."

step() { printf '\n==> %s\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
tag="v$version"

identity="${PTT_RELEASE_IDENTITY:-}"
if [[ -z "$identity" ]]; then
  identity=$(security find-identity -v -p codesigning \
    | awk -F'"' '/"Developer ID Application: / { print $2; exit }')
fi
[[ -n "$identity" ]] || die "no Developer ID Application identity in the keychain"

if $publish; then
  step "Checking that $tag can be released"
  git fetch --quiet --tags origin main
  [[ -z "$(git status --porcelain)" ]] || die "the working tree is not clean"
  [[ "$(git rev-parse HEAD)" == "$(git rev-parse origin/main)" ]] \
    || die "HEAD is not origin/main"
  ! git rev-parse --quiet --verify "refs/tags/$tag" >/dev/null \
    || die "$tag already exists; raise the version in Cargo.toml"
  command -v asc >/dev/null || die "asc is not installed"
  gh auth status >/dev/null || die "gh is not logged in"
fi

# Cargo does not rebuild the C++ libraries when the deployment target changes, so
# a cached build could require the build machine's macOS version.
step "Clearing the cached C++ build"
cargo clean --release -p transcribe-cpp-sys
PTT_SIGN_IDENTITY="$identity" PTT_SIGN_TIMESTAMP=1 scripts/install-app.sh --build-only

step "Building the DMG"
out="target/release-dmg"
dmg="$out/PTT_Bridge-$version.dmg"
latest="$out/PTT_Bridge-latest.dmg"
rm -rf "$out"
mkdir -p "$out/root"
ditto "target/release/$APP_NAME" "$out/root/$APP_NAME"
ln -s /Applications "$out/root/Applications"
hdiutil create -quiet -volname "PTT Bridge" -srcfolder "$out/root" -format UDZO "$dmg"
rm -rf "$out/root"
codesign --force --timestamp --sign "$identity" "$dmg"
codesign --verify --strict "$dmg"

if ! $publish; then
  step "Built $dmg (signed, not notarized or published)"
  exit 0
fi

step "Notarizing (uploads the DMG to Apple)"
asc notarization submit --file "$dmg" --wait
# Stapling fails unless Apple accepted the DMG.
xcrun stapler staple "$dmg"
# Check the source, not the exit code: with Gatekeeper off, spctl accepts anything.
assessment=$(spctl --assess --type open --context context:primary-signature --verbose "$dmg" 2>&1) || true
[[ "$assessment" == *"source=Notarized Developer ID"* ]] || die "not notarized: $assessment"
cp "$dmg" "$latest"

step "Publishing $tag"
gh release create "$tag" "$dmg" "$latest" \
  --target "$(git rev-parse HEAD)" --title "PTT Bridge $version" --generate-notes --latest
