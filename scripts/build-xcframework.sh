#!/usr/bin/env bash
# Builds apple/PalveniConnect/PalveniConnectFFI.xcframework and regenerates the
# Swift bindings. Run on a Mac with Xcode and rustup.
#
#   scripts/build-xcframework.sh            # every platform
#   PLATFORMS="ios ios-sim" scripts/build-xcframework.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PACKAGE="$ROOT/apple/PalveniConnect"
WORK="${WORK:-$ROOT/target/apple}"
PLATFORMS="${PLATFORMS:-ios ios-sim macos tvos tvos-sim}"
LIB=libpalveni_connect_ffi.a

# macOS ships bash 3.2: no associative arrays.
triples() {
  case "$1" in
    ios) echo "aarch64-apple-ios" ;;
    ios-sim) echo "aarch64-apple-ios-sim x86_64-apple-ios" ;;
    macos) echo "aarch64-apple-darwin x86_64-apple-darwin" ;;
    tvos) echo "aarch64-apple-tvos" ;;
    tvos-sim) echo "aarch64-apple-tvos-sim" ;;
    *) echo "unknown platform $1" >&2; exit 1 ;;
  esac
}

cd "$ROOT"
needed=()
for platform in $PLATFORMS; do
  for triple in $(triples "$platform"); do needed+=("$triple"); done
done
rustup target add "${needed[@]}" >/dev/null

export IPHONEOS_DEPLOYMENT_TARGET=16.0
export MACOSX_DEPLOYMENT_TARGET=13.0
export TVOS_DEPLOYMENT_TARGET=16.0

for triple in "${needed[@]}"; do
  echo "==> $triple"
  cargo build --release --locked -p palveni-connect-ffi --lib --target "$triple"
done

# Swift bindings, from the host build.
host="$(rustc -vV | sed -n 's/^host: //p')"
cargo build --release --locked -p palveni-connect-ffi --lib --target "$host"
rm -rf "$WORK/bindings"
cargo run --release --locked -p palveni-connect-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library "target/$host/release/libpalveni_connect_ffi.dylib" \
  --language swift --out-dir "$WORK/bindings"
mkdir -p "$WORK/headers"
cp "$WORK/bindings/palveni_connect_ffiFFI.h" "$WORK/headers/"
cp "$WORK/bindings/palveni_connect_ffiFFI.modulemap" "$WORK/headers/module.modulemap"
cp "$WORK/bindings/palveni_connect_ffi.swift" "$PACKAGE/Sources/PalveniConnect/Generated/"

# One static library per platform (simulators and macOS are fat).
args=()
for platform in $PLATFORMS; do
  mkdir -p "$WORK/$platform"
  inputs=()
  for triple in $(triples "$platform"); do inputs+=("target/$triple/release/$LIB"); done
  lipo -create "${inputs[@]}" -output "$WORK/$platform/$LIB"
  # Rust's prebuilt standard library carries debug info, about four fifths of
  # each library. Drop the debug sections but keep the symbol names, so crash
  # reports still name Rust functions. KEEP_DEBUG_INFO=1 keeps everything.
  if [ "${KEEP_DEBUG_INFO:-0}" != 1 ]; then xcrun strip -S "$WORK/$platform/$LIB"; fi
  args+=(-library "$WORK/$platform/$LIB" -headers "$WORK/headers")
done
rm -rf "$PACKAGE/PalveniConnectFFI.xcframework"
xcodebuild -create-xcframework "${args[@]}" -output "$PACKAGE/PalveniConnectFFI.xcframework"
echo "Built $PACKAGE/PalveniConnectFFI.xcframework"
