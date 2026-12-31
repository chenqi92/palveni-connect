#!/usr/bin/env bash
# Regenerate the checked-in assets with librsvg after changing palveni-node.svg.
set -euo pipefail
cd "$(dirname "$0")/../.."

icons=packaging/icons
source_svg="$icons/palveni-node.svg"
android=android/app/src/main/res/drawable-nodpi

for size in 16 24 32 48 64 72 256; do
  rsvg-convert -w "$size" -h "$size" -o "$icons/icon_$size.png" "$source_svg"
done
for app in server node; do
  cp "$source_svg" "crates/connect-$app/web/icon.svg"
done

mkdir -p "$android"
cp "$icons/icon_256.png" "$android/ic_brand.png"
# Android supplies the background and mask. Keep the link visible when tinted.
rsvg-convert -s <(echo '#tile { display: none; }') \
  -o "$android/ic_connect.png" "$source_svg"
rsvg-convert -s <(echo '#tile, #connect circle { display: none; } #emblem path { fill: white; }') \
  -o "$android/ic_connect_mono.png" "$source_svg"
