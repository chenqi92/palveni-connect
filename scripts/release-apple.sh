#!/usr/bin/env bash
# Builds the XCFramework for an Apple SDK release and points the root
# Package.swift at it. Run on a Mac with Xcode and rustup, at the commit to
# release:
#
#   scripts/release-apple.sh 0.1.0
#
# Then commit Package.swift and Sources/PalveniConnect/Generated, tag
# v<version>, push, and attach the printed zip to the GitHub release of that
# tag. Apps depend on the repository with an exact version; SwiftPM downloads
# the zip from the release and checks it against the checksum.
set -euo pipefail

VERSION="${1:?usage: scripts/release-apple.sh <version, e.g. 0.1.0>}"
case "$VERSION" in
  [0-9]*.[0-9]*.[0-9]*) ;;
  *) echo "version must look like 1.2.3" >&2; exit 1 ;;
esac

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PACKAGE="$ROOT/apple/PalveniConnect"
OUT="$ROOT/target/release-apple/$VERSION"
ZIP="$OUT/PalveniConnectFFI.xcframework.zip"

"$ROOT/scripts/build-xcframework.sh"

rm -rf "$OUT"
mkdir -p "$OUT"
(cd "$PACKAGE" && ditto -c -k --sequesterRsrc --keepParent PalveniConnectFFI.xcframework "$ZIP")
CHECKSUM="$(cd "$PACKAGE" && swift package compute-checksum "$ZIP")"

URL="https://github.com/chenqi92/palveni-connect/releases/download/v$VERSION/PalveniConnectFFI.xcframework.zip"
sed -i '' \
  -e "s#url: \"https://github.com/chenqi92/palveni-connect/releases/download/[^\"]*\"#url: \"$URL\"#" \
  -e "s#checksum: \"[0-9a-f]*\"#checksum: \"$CHECKSUM\"#" \
  "$ROOT/Package.swift"
grep -q "$CHECKSUM" "$ROOT/Package.swift" || { echo "Package.swift was not updated" >&2; exit 1; }

echo "zip:      $ZIP ($(du -h "$ZIP" | cut -f1))"
echo "checksum: $CHECKSUM"
echo "url:      $URL"
