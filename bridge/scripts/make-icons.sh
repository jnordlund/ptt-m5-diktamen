#!/usr/bin/env bash
# Regenerate macos/AppIcon.icns and macos/menubar/*.png from macos/make-icons.swift.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
swift macos/make-icons.swift "$work"

set_dir="$work/AppIcon.iconset"
mkdir "$set_dir"
for px in 16 32 128 256 512; do
  sips -z $px $px "$work/AppIcon-1024.png" --out "$set_dir/icon_${px}x${px}.png" >/dev/null
  double=$((px * 2))
  sips -z $double $double "$work/AppIcon-1024.png" --out "$set_dir/icon_${px}x${px}@2x.png" >/dev/null
done
iconutil -c icns "$set_dir" -o macos/AppIcon.icns

mkdir -p macos/menubar
cp "$work"/menubar-*.png macos/menubar/
echo "Wrote macos/AppIcon.icns and macos/menubar/"
