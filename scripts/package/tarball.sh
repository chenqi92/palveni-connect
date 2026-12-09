#!/usr/bin/env bash
# Packs the home node for direct installs:
#   scripts/package/tarball.sh <platform> <palveni-node binary> <version> <out dir>
# platform: linux-x86_64, linux-aarch64 or macos-universal.
# Writes <out dir>/palveni-node-<version>-<platform>.tar.gz.
set -euo pipefail
export COPYFILE_DISABLE=1

platform="${1:?platform}"
binary="${2:?palveni-node binary}"
version="${3:?version}"
out="${4:?out dir}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
name="palveni-node-$version-$platform"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/$name" "$out"
install -m 755 "$binary" "$work/$name/palveni-node"
ln -s palveni-node "$work/$name/paln"
install -m 644 "$root/LICENSE" "$work/$name/LICENSE"
install -m 644 "$root/packaging/README-node.txt" "$work/$name/README.txt"
case "$platform" in
  linux-*)
    sed 's|^data_dir = .*|data_dir = "/var/lib/palveni-node"|' "$root/deploy/node.toml" > "$work/$name/node.toml"
    install -m 644 "$root/packaging/linux/palveni-node.service" "$work/$name/palveni-node.service"
    install -m 644 "$root/packaging/linux/palveni-node-update.service" "$work/$name/palveni-node-update.service"
    install -m 644 "$root/packaging/linux/palveni-node-update.timer" "$work/$name/palveni-node-update.timer"
    ;;
  macos-*)
    sed 's|^data_dir = .*|data_dir = "data"   # relative to where you start it; autostart uses ~/Library/Application Support/Palveni Node/data|' \
      "$root/deploy/node.toml" > "$work/$name/node.toml"
    ;;
  *) echo "unknown platform $platform" >&2; exit 1 ;;
esac
# Reproducible-ish: fixed owner and order.
tar --sort=name --owner=0 --group=0 --numeric-owner -C "$work" -czf "$out/$name.tar.gz" "$name" 2>/dev/null \
  || tar -C "$work" -czf "$out/$name.tar.gz" "$name"
echo "$out/$name.tar.gz"
