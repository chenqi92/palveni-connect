#!/usr/bin/env bash
# Builds the Universal (arm64 + x86_64) macOS desktop app "Palveni Node.app"
# and packages it into a drag-to-Applications .dmg image.
#
#   scripts/build-macos-app.sh [version] [out-dir]
set -euo pipefail

export COPYFILE_DISABLE=1
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VERSION="${1:-$(python3 -I -c '
import pathlib, re
text = pathlib.Path("Cargo.toml").read_text()
m = re.search(r"\[workspace\.package\][^\[]*?\nversion\s*=\s*\"([^\"]+)\"", text)
print(m.group(1))
')}"
OUT_DIR="${2:-$ROOT/dist}"
WORK="${WORK:-$ROOT/target/macos-app}"
ARCHS="${ARCHS:-arm64 x86_64}"

triple_for_arch() {
  case "$1" in
    arm64) echo "aarch64-apple-darwin" ;;
    x86_64) echo "x86_64-apple-darwin" ;;
    *) echo "unsupported macOS arch: $1" >&2; exit 1 ;;
  esac
}

triples=()
for arch in $ARCHS; do
  triples+=("$(triple_for_arch "$arch")")
done
rustup target add "${triples[@]}" >/dev/null

for triple in "${triples[@]}"; do
  echo "==> Building palveni-connect-node-ffi ($triple)"
  cargo build --release --locked -p palveni-connect-node-ffi --lib --target "$triple"
done

host="$(rustc -vV | sed -n 's/^host: //p')"
if [[ ! -f "target/$host/release/libpalveni_node_ffi.dylib" ]]; then
  cargo build --release --locked -p palveni-connect-node-ffi --lib --target "$host"
fi

echo "==> Generating Swift UniFFI bindings"
rm -rf "$WORK/bindings" "$WORK/headers"
mkdir -p "$WORK/bindings" "$WORK/headers" "$WORK/bin"
cargo run --release --locked -p palveni-connect-node-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library "target/$host/release/libpalveni_node_ffi.dylib" \
  --language swift --out-dir "$WORK/bindings"
cp "$WORK/bindings/palveni_node_ffiFFI.h" "$WORK/headers/"
cp "$WORK/bindings/palveni_node_ffiFFI.modulemap" "$WORK/headers/module.modulemap"

echo "==> Generating AppIcon.icns"
ICONSET="$WORK/AppIcon.iconset"
rm -rf "$ICONSET" "$WORK/AppIcon.icns"
mkdir -p "$ICONSET"
xcrun swift - "$ICONSET" "$ROOT/packaging/icons/palveni-node.svg" <<'SWIFT'
import AppKit

let outDir = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
guard let icon = NSImage(contentsOfFile: CommandLine.arguments[2])?.representations.first else {
    fatalError("Cannot load Palveni Node icon")
}

func renderIcon(px: Int) -> Data {
    let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
    )!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
    let bounds = NSRect(x: 0, y: 0, width: px, height: px)
    // Keep the Dock tile at 88% of the canvas, including the SVG's own inset.
    let inset = bounds.width * (1 - 0.88 * 256 / 240) / 2
    guard icon.draw(in: bounds.insetBy(dx: inset, dy: inset)) else {
        fatalError("Cannot render Palveni Node icon at \(px)px")
    }
    NSGraphicsContext.restoreGraphicsState()
    return bitmap.representation(using: .png, properties: [:])!
}

let entries: [(String, Int)] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
]

for (name, px) in entries {
    try renderIcon(px: px).write(to: outDir.appendingPathComponent(name))
}
SWIFT
iconutil -c icns "$ICONSET" -o "$WORK/AppIcon.icns"

SDK_PATH="$(xcrun --sdk macosx --show-sdk-path)"
SWIFT_SOURCES=("$WORK/bindings/palveni_node_ffi.swift" "$ROOT"/macos/Sources/*.swift)

slice_bins=()
for arch in $ARCHS; do
  triple="$(triple_for_arch "$arch")"
  static_lib="$WORK/libpalveni_node_ffi-${arch}.a"
  cp "target/$triple/release/libpalveni_node_ffi.a" "$static_lib"
  if [[ "${KEEP_DEBUG_INFO:-0}" != 1 ]]; then
    xcrun strip -S "$static_lib"
  fi
  out_bin="$WORK/bin/PalveniNode-${arch}"
  echo "==> Compiling Swift desktop frontend ($arch-apple-macos${MACOSX_DEPLOYMENT_TARGET})"
  xcrun swiftc \
    -O \
    -parse-as-library \
    -target "${arch}-apple-macos${MACOSX_DEPLOYMENT_TARGET}" \
    -sdk "$SDK_PATH" \
    -I "$WORK/headers" \
    "${SWIFT_SOURCES[@]}" \
    "$static_lib" \
    -framework AppKit \
    -framework SwiftUI \
    -framework Network \
    -framework IOKit \
    -framework Security \
    -framework SystemConfiguration \
    -o "$out_bin"
  slice_bins+=("$out_bin")
done

APP_NAME="Palveni Node.app"
APP_DIR="$WORK/$APP_NAME"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

if [[ "${#slice_bins[@]}" -gt 1 ]]; then
  lipo -create "${slice_bins[@]}" -output "$APP_DIR/Contents/MacOS/PalveniNode"
else
  cp "${slice_bins[0]}" "$APP_DIR/Contents/MacOS/PalveniNode"
fi
chmod 755 "$APP_DIR/Contents/MacOS/PalveniNode"

sed "s/@VERSION@/$VERSION/g" "$ROOT/macos/Info.plist.in" > "$APP_DIR/Contents/Info.plist"
printf 'APPL????' > "$APP_DIR/Contents/PkgInfo"
cp "$WORK/AppIcon.icns" "$APP_DIR/Contents/Resources/AppIcon.icns"

SIGN_ID="${MACOS_SIGN_IDENTITY:--}"
echo "==> Signing $APP_NAME ($SIGN_ID)"
codesign --force --deep --sign "$SIGN_ID" "$APP_DIR"
codesign --verify --deep --strict --verbose=2 "$APP_DIR"
lipo -info "$APP_DIR/Contents/MacOS/PalveniNode"

mkdir -p "$OUT_DIR"
DMG_PATH="$OUT_DIR/palveni-node-${VERSION}-macos-universal.dmg"
DMG_STAGE="$WORK/dmg-stage"
rm -rf "$DMG_STAGE" "$DMG_PATH"
mkdir -p "$DMG_STAGE"
cp -R "$APP_DIR" "$DMG_STAGE/$APP_NAME"
ln -s /Applications "$DMG_STAGE/Applications"

echo "==> Packaging $DMG_PATH"
hdiutil create \
  -volname "Palveni Node" \
  -srcfolder "$DMG_STAGE" \
  -ov \
  -format UDZO \
  "$DMG_PATH" >/dev/null

rm -rf "$DMG_STAGE"
echo "Built macOS app: $APP_DIR"
echo "Built macOS DMG: $DMG_PATH ($(du -h "$DMG_PATH" | cut -f1))"
