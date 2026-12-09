#!/usr/bin/env bash
# Builds the Synology DSM 7 package without Synology's toolkit: an .spk is a
# tar of INFO, package.tgz (an xz tar, as Synology's pkg_make_package makes
# it), scripts/, conf/, WIZARD_UIFILES/, LICENSE and the icons.
#   scripts/package/spk.sh <x86_64|armv8> <palveni-node binary> <version> <out dir>
set -euo pipefail
export COPYFILE_DISABLE=1

arch="${1:?x86_64 or armv8}"
binary="${2:?palveni-node binary}"
version="${3:?version}"
out="${4:?out dir}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
src="$root/packaging/synology"
icons="$root/packaging/icons"
case "$arch" in x86_64|armv8) ;; *) echo "arch must be x86_64 or armv8" >&2; exit 1 ;; esac
IFS=. read -r major minor patch <<<"$version"
build=$((major * 1000000 + minor * 1000 + patch))
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# package.tgz: what DSM extracts to /var/packages/PalveniNode/target.
pkg="$work/package"
mkdir -p "$pkg/bin" "$pkg/ui/images"
install -m 755 "$binary" "$pkg/bin/palveni-node"
install -m 755 "$src/bin/paln" "$pkg/bin/paln"
install -m 644 "$src/ui/config" "$src/ui/PalveniNode.sc" "$pkg/ui/"
for size in 16 24 32 48 64 72 256; do
  install -m 644 "$icons/icon_$size.png" "$pkg/ui/images/icon_$size.png"
done

spk="$work/spk"
mkdir -p "$spk"
tar --owner=0 --group=0 --numeric-owner -cJf "$spk/package.tgz" -C "$pkg" bin ui
checksum="$(md5sum "$spk/package.tgz" | cut -d' ' -f1)"
extract_kb="$(du -sk "$pkg" | cut -f1)"
sed -e "s/@VERSION@/$version/" -e "s/@BUILD@/$build/" -e "s/@ARCH@/$arch/" "$src/INFO.in" > "$spk/INFO"
{
  echo "checksum=\"$checksum\""
  echo "extractsize=\"$extract_kb\""
} >> "$spk/INFO"
cp -R "$src/scripts" "$src/conf" "$src/WIZARD_UIFILES" "$spk/"
chmod 755 "$spk"/scripts/*
install -m 644 "$root/LICENSE" "$spk/LICENSE"
install -m 644 "$icons/icon_64.png" "$spk/PACKAGE_ICON.PNG"
install -m 644 "$icons/icon_256.png" "$spk/PACKAGE_ICON_256.PNG"

mkdir -p "$out"
name="PalveniNode-$arch-$version-$build.spk"
tar --owner=0 --group=0 --numeric-owner -cf "$out/$name" -C "$spk" \
  INFO package.tgz scripts conf WIZARD_UIFILES LICENSE PACKAGE_ICON.PNG PACKAGE_ICON_256.PNG
echo "$out/$name"
