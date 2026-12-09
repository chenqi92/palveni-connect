#!/usr/bin/env bash
# Builds the fnOS package without fnpack: an .fpk is a gzip tar of the
# project fnpack lays out (manifest, cmd/, config/, wizard/, the icons) with
# app/ packed into app.tgz, whose MD5 goes into the manifest. Unsigned: fnOS
# asks before installing it by hand ("手动安装").
#   scripts/package/fpk.sh <x86|arm> <palveni-node binary> <version> <out dir>
set -euo pipefail
export COPYFILE_DISABLE=1

platform="${1:?x86 or arm}"
binary="${2:?palveni-node binary}"
version="${3:?version}"
out="${4:?out dir}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
src="$root/packaging/fnos"
icons="$root/packaging/icons"
case "$platform" in x86|arm) ;; *) echo "platform must be x86 or arm" >&2; exit 1 ;; esac
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# app/: what fnOS extracts to /var/apps/palveninode/target.
app="$work/app"
mkdir -p "$app/bin" "$app/ui/images"
install -m 755 "$binary" "$app/bin/palveni-node"
install -m 755 "$src/app/bin/paln" "$app/bin/paln"
install -m 644 "$src/app/ui/config" "$app/ui/config"
install -m 644 "$icons/icon_64.png" "$app/ui/images/icon_64.png"
install -m 644 "$icons/icon_256.png" "$app/ui/images/icon_256.png"

fpk="$work/fpk"
mkdir -p "$fpk"
tar --owner=0 --group=0 --numeric-owner -czf "$fpk/app.tgz" -C "$app" bin ui
checksum="$(md5sum "$fpk/app.tgz" | cut -d' ' -f1)"
sed -e "s/@VERSION@/$version/" -e "s/@PLATFORM@/$platform/" "$src/manifest.in" > "$fpk/manifest"
echo "checksum=$checksum" >> "$fpk/manifest"
cp -R "$src/cmd" "$src/config" "$src/wizard" "$fpk/"
chmod 755 "$fpk"/cmd/*
# The entry also at the top, as packages built by other tools carry it.
cp -R "$app/ui" "$fpk/ui"
install -m 644 "$root/LICENSE" "$fpk/LICENSE"
install -m 644 "$icons/icon_64.png" "$fpk/ICON.PNG"
install -m 644 "$icons/icon_256.png" "$fpk/ICON_256.PNG"

mkdir -p "$out"
name="palveninode_${version}_${platform}.fpk"
tar --owner=0 --group=0 --numeric-owner -czf "$out/$name" -C "$fpk" \
  manifest cmd config wizard ui app.tgz LICENSE ICON.PNG ICON_256.PNG
echo "$out/$name"
