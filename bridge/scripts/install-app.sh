#!/usr/bin/env bash
# Build, sign and install "PTT Bridge.app" in /Applications, and retire the
# old LaunchAgent (spec.md §9 "Installation, signing & start at login").
#
# Usage: scripts/install-app.sh [--build-only]
#   --build-only   Build and sign target/release/PTT Bridge.app; do not install.
#
# Signing identity: $PTT_SIGN_IDENTITY if set (a name or SHA-1 hash from
# `security find-identity -v -p codesigning`), else the first "Apple
# Development:" identity, else ad hoc ("-").
set -euo pipefail

BUNDLE_ID="se.jnordlund.ptt-bridge"
APP_NAME="PTT Bridge.app"
INSTALL_DIR="/Applications"
LAUNCH_AGENT="$HOME/Library/LaunchAgents/$BUNDLE_ID.plist"

build_only=false
case "${1:-}" in
  "") ;;
  --build-only) build_only=true ;;
  *) echo "usage: $0 [--build-only]" >&2; exit 2 ;;
esac

cd "$(dirname "$0")/.."

step() { printf '\n==> %s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }

# 1. Build and assemble the bundle -------------------------------------------
step "Building ptt-bridge (release)"
# Without this, the C++ parts target the macOS version of the build machine.
MACOSX_DEPLOYMENT_TARGET=$(plutil -extract LSMinimumSystemVersion raw macos/Info.plist)
export MACOSX_DEPLOYMENT_TARGET
cargo build --release

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
app="target/release/$APP_NAME"
step "Assembling $app (version $version)"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/ptt-bridge "$app/Contents/MacOS/ptt-bridge"
sed "s/__VERSION__/$version/g" macos/Info.plist > "$app/Contents/Info.plist"
cp macos/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
plutil -lint -s "$app/Contents/Info.plist"

# 2. Sign ----------------------------------------------------------------------
identity="${PTT_SIGN_IDENTITY:-}"
if [[ -z "$identity" ]]; then
  identity=$(security find-identity -v -p codesigning \
    | awk -F'"' '/"Apple Development: / { print $2; exit }')
fi
if [[ -z "$identity" ]]; then
  identity="-"
  warn "no signing identity found; signing ad hoc."
  warn "macOS may ask for the Accessibility grant again after every build."
fi
step "Signing with: $identity"
timestamp=--timestamp=none
if [[ "${PTT_SIGN_TIMESTAMP:-}" == 1 ]]; then
  timestamp=--timestamp # notarization requires a secure timestamp (release.sh)
fi
codesign --force --options runtime "$timestamp" --sign "$identity" "$app"
codesign --verify --deep --strict "$app"
codesign --display --requirements - "$app" 2>/dev/null | sed -n 's/^designated => /designated requirement: /p'

if $build_only; then
  step "Built $app (not installed)"
  exit 0
fi

# 3. Stop running copies -------------------------------------------------------
if [[ -f "$LAUNCH_AGENT" ]]; then
  step "Retiring the old LaunchAgent $BUNDLE_ID"
  launchctl bootout "gui/$(id -u)/$BUNDLE_ID" 2>/dev/null || true
  rm -f "$LAUNCH_AGENT"
  retired_agent=true
else
  retired_agent=false
fi

installed_exe="$INSTALL_DIR/$APP_NAME/Contents/MacOS/ptt-bridge"
if pgrep -f "$installed_exe" >/dev/null; then
  step "Quitting the running $APP_NAME"
  # SIGTERM takes the same graceful shutdown path as "Quit PTT Bridge".
  pkill -TERM -f "$installed_exe" || true
  for _ in {1..50}; do
    pgrep -f "$installed_exe" >/dev/null || break
    sleep 0.1
  done
  if pgrep -f "$installed_exe" >/dev/null; then
    warn "still running after 5 s; killing it"
    pkill -KILL -f "$installed_exe" || true
  fi
fi

# 4. Install and start ---------------------------------------------------------
step "Installing to $INSTALL_DIR/$APP_NAME"
rm -rf "${INSTALL_DIR:?}/$APP_NAME"
ditto "$app" "$INSTALL_DIR/$APP_NAME"

step "Starting $APP_NAME"
open "$INSTALL_DIR/$APP_NAME"

if $retired_agent; then
  cat <<EOF

The old LaunchAgent is gone. Optional clean-up:
  - delete the old binary:  rm ~/.local/bin/ptt-bridge
  - remove its old "ptt-bridge" entry under
    System Settings → Privacy & Security → Accessibility
EOF
fi
if [[ "$identity" == "-" ]]; then
  echo
  warn "signed ad hoc: grant Accessibility to \"PTT Bridge\" again if pasting stops working."
fi
