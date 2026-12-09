#!/usr/bin/env bash
# Builds the Palveni Connect Python Client SDK native library + UniFFI Python
# bindings, runs the Python SDK test suite, and packages a PEP 427 binary Wheel.
#
# Usage:
#   scripts/build-python-sdk.sh [version] [out-dir] [platform-tag]
set -euo pipefail

export COPYFILE_DISABLE=1

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

PYTHON_BIN=""
for cand in python3 python; do
  if command -v "$cand" >/dev/null 2>&1; then
    PYTHON_BIN="$cand"
    break
  fi
done
if [[ -z "$PYTHON_BIN" ]]; then
  echo "python3 / python not found" >&2
  exit 1
fi

VERSION="${1:-$("$PYTHON_BIN" -I -c '
import pathlib, re
text = pathlib.Path("Cargo.toml").read_text(encoding="utf-8")
m = re.search(r"\[workspace\.package\][^\[]*?\nversion\s*=\s*\"([^\"]+)\"", text)
print(m.group(1))
')}"
OUT_DIR="${2:-$ROOT/dist/sdk-python}"
CUSTOM_PLAT="${3:-}"

SDK_DIR="$ROOT/sdk/python"
PKG_DIR="$SDK_DIR/palveni_connect"

rm -f "$PKG_DIR"/*.so "$PKG_DIR"/*.dylib "$PKG_DIR"/*.dll "$PKG_DIR/palveni_connect_ffi.py"

uname_s="$(uname -s)"
uname_m="$(uname -m)"

case "$uname_s" in
  Darwin)
    export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"
    MAC_TRIPLES="${MAC_TRIPLES:-aarch64-apple-darwin x86_64-apple-darwin}"
    # shellcheck disable=SC2086
    rustup target add $MAC_TRIPLES >/dev/null
    dylibs=()
    for triple in $MAC_TRIPLES; do
      echo "==> Building palveni-connect-ffi ($triple)"
      cargo build --release --locked -p palveni-connect-ffi --lib --target "$triple"
      dylibs+=("target/$triple/release/libpalveni_connect_ffi.dylib")
    done
    if [[ "${#dylibs[@]}" -gt 1 ]]; then
      lipo -create "${dylibs[@]}" -output "$PKG_DIR/libpalveni_connect_ffi.dylib"
      default_plat="macosx_13_0_universal2"
    else
      cp "${dylibs[0]}" "$PKG_DIR/libpalveni_connect_ffi.dylib"
      default_plat="macosx_13_0_${uname_m}"
    fi
    codesign --force --sign - "$PKG_DIR/libpalveni_connect_ffi.dylib"
    bindgen_lib="${dylibs[0]}"
    ;;
  Linux)
    echo "==> Building palveni-connect-ffi (Linux $uname_m)"
    CARGO_PROFILE_RELEASE_STRIP=false cargo build --release --locked -p palveni-connect-ffi --lib
    cp "target/release/libpalveni_connect_ffi.so" "$PKG_DIR/libpalveni_connect_ffi.so"
    if command -v strip >/dev/null 2>&1; then
      strip --strip-unneeded "$PKG_DIR/libpalveni_connect_ffi.so" || true
    fi
    bindgen_lib="target/release/libpalveni_connect_ffi.so"
    case "$uname_m" in
      x86_64|amd64) default_plat="manylinux_2_28_x86_64" ;;
      aarch64|arm64) default_plat="manylinux_2_28_aarch64" ;;
      *) default_plat="linux_${uname_m}" ;;
    esac
    ;;
  MINGW*|MSYS*|CYGWIN*)
    TARGET="${WINDOWS_RUST_TARGET:-x86_64-pc-windows-msvc}"
    rustup target add "$TARGET" >/dev/null
    echo "==> Building palveni-connect-ffi ($TARGET)"
    CARGO_PROFILE_RELEASE_STRIP=false cargo build --release --locked -p palveni-connect-ffi --lib --target "$TARGET"
    cp "target/$TARGET/release/palveni_connect_ffi.dll" "$PKG_DIR/palveni_connect_ffi.dll"
    bindgen_lib="target/$TARGET/release/palveni_connect_ffi.dll"
    default_plat="win_amd64"
    ;;
  *)
    echo "Unsupported host OS: $uname_s" >&2
    exit 1
    ;;
esac

PLAT_TAG="${CUSTOM_PLAT:-$default_plat}"

echo "==> Generating UniFFI Python bindings"
cargo run --locked -p palveni-connect-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library "$bindgen_lib" \
  --language python --out-dir "$PKG_DIR"

# Sync version in pyproject.toml and __init__.py
"$PYTHON_BIN" -I - "$SDK_DIR" "$VERSION" <<'PY'
import pathlib, re, sys
sdk = pathlib.Path(sys.argv[1])
ver = sys.argv[2]
for rel, pat in [
    ("pyproject.toml", r'(^version\s*=\s*)"[^"]*"'),
    ("palveni_connect/__init__.py", r'(^__version__\s*=\s*)"[^"]*"'),
]:
    p = sdk / rel
    txt = p.read_text(encoding="utf-8")
    txt = re.sub(pat, rf'\g<1>"{ver}"', txt, count=1, flags=re.MULTILINE)
    p.write_text(txt, encoding="utf-8")
PY

echo "==> Running Python SDK unit & FFI verification tests"
PYTHONPATH="$SDK_DIR" "$PYTHON_BIN" -m unittest discover -s "$SDK_DIR/tests" -v

echo "==> Packaging Wheel ($PLAT_TAG)"
"$PYTHON_BIN" -I "$ROOT/scripts/package/make-wheel.py" "$SDK_DIR" "$VERSION" "$PLAT_TAG" "$OUT_DIR"
ls -lh "$OUT_DIR"
