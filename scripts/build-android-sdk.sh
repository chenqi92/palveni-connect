#!/usr/bin/env bash
# Builds libpalveni_connect_ffi.so for Android ABIs and generates UniFFI Kotlin
# bindings into android/connect-sdk/src/main/{jniLibs,java}.
#
#   scripts/build-android-sdk.sh                          # arm64-v8a + armeabi-v7a + x86_64
#   ABIS="arm64-v8a armeabi-v7a" scripts/build-android-sdk.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ABIS="${ABIS:-arm64-v8a armeabi-v7a x86_64}"
API_LEVEL="${ANDROID_API_LEVEL:-26}"
JNI_DIR="$ROOT/android/connect-sdk/src/main/jniLibs"
KOTLIN_OUT="$ROOT/android/connect-sdk/src/main/java"

find_ndk() {
  if [[ -n "${ANDROID_NDK_LATEST_HOME:-}" && -d "$ANDROID_NDK_LATEST_HOME" ]]; then
    echo "$ANDROID_NDK_LATEST_HOME"; return
  fi
  if [[ -n "${ANDROID_NDK_HOME:-}" && -d "$ANDROID_NDK_HOME" ]]; then
    echo "$ANDROID_NDK_HOME"; return
  fi
  if [[ -n "${ANDROID_NDK_ROOT:-}" && -d "$ANDROID_NDK_ROOT" ]]; then
    echo "$ANDROID_NDK_ROOT"; return
  fi
  local sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
  if [[ -n "$sdk" && -d "$sdk/ndk" ]]; then
    local latest
    latest="$(ls -1 "$sdk/ndk" | sort -V | tail -n 1)"
    if [[ -n "$latest" && -d "$sdk/ndk/$latest" ]]; then
      echo "$sdk/ndk/$latest"; return
    fi
  fi
  for mac_sdk in "$HOME/Library/Android/sdk" "/opt/homebrew/share/android-commandlinetools"; do
    if [[ -d "$mac_sdk/ndk" ]]; then
      local latest
      latest="$(ls -1 "$mac_sdk/ndk" | sort -V | tail -n 1)"
      if [[ -n "$latest" && -d "$mac_sdk/ndk/$latest" ]]; then
        echo "$mac_sdk/ndk/$latest"; return
      fi
    fi
  done
  echo "Android NDK not found: set ANDROID_NDK_HOME or install NDK under ANDROID_HOME/ndk" >&2
  exit 1
}

NDK="$(find_ndk)"
PREBUILT="$(ls -1d "$NDK"/toolchains/llvm/prebuilt/* | head -n 1)"
BIN="$PREBUILT/bin"
AR="$BIN/llvm-ar"
STRIP="$BIN/llvm-strip"

triple_for_abi() {
  case "$1" in
    arm64-v8a) echo "aarch64-linux-android" ;;
    armeabi-v7a) echo "armv7-linux-androideabi" ;;
    x86_64) echo "x86_64-linux-android" ;;
    *) echo "unsupported ABI: $1" >&2; exit 1 ;;
  esac
}

clang_for_abi() {
  case "$1" in
    arm64-v8a) echo "$BIN/aarch64-linux-android${API_LEVEL}-clang" ;;
    armeabi-v7a) echo "$BIN/armv7a-linux-androideabi${API_LEVEL}-clang" ;;
    x86_64) echo "$BIN/x86_64-linux-android${API_LEVEL}-clang" ;;
    *) echo "unsupported ABI: $1" >&2; exit 1 ;;
  esac
}

cd "$ROOT"

triples=()
for abi in $ABIS; do
  triples+=("$(triple_for_abi "$abi")")
done
rustup target add "${triples[@]}" >/dev/null

rm -rf "$JNI_DIR"
for abi in $ABIS; do
  triple="$(triple_for_abi "$abi")"
  clang="$(clang_for_abi "$abi")"
  if [[ ! -x "$clang" ]]; then
    echo "NDK compiler not found: $clang" >&2
    exit 1
  fi
  under="${triple//-/_}"
  upper="$(echo "$under" | tr '[:lower:]' '[:upper:]')"
  echo "==> Building connect-ffi $abi ($triple)"

  # 16 KB ELF alignment for Android 15+ on 64-bit ABIs.
  rustflags=""
  if [[ "$abi" == "arm64-v8a" || "$abi" == "x86_64" ]]; then
    rustflags="-C link-arg=-Wl,-z,max-page-size=16384"
  fi

  env \
    "CARGO_PROFILE_RELEASE_STRIP=false" \
    "CC_${under}=$clang" \
    "AR_${under}=$AR" \
    "CARGO_TARGET_${upper}_LINKER=$clang" \
    "CARGO_TARGET_${upper}_AR=$AR" \
    "CARGO_TARGET_${upper}_RUSTFLAGS=$rustflags" \
    cargo build --release --locked -p palveni-connect-ffi --lib --target "$triple"

  mkdir -p "$JNI_DIR/$abi"
  cp "target/$triple/release/libpalveni_connect_ffi.so" "$JNI_DIR/$abi/libpalveni_connect_ffi.so"
  if [[ -x "$STRIP" ]]; then
    "$STRIP" --strip-all "$JNI_DIR/$abi/libpalveni_connect_ffi.so"
  fi
  echo "    $(du -h "$JNI_DIR/$abi/libpalveni_connect_ffi.so" | cut -f1)  $JNI_DIR/$abi/libpalveni_connect_ffi.so"
done

bindgen_lib="target/${triples[0]}/release/libpalveni_connect_ffi.so"
echo "==> Generating UniFFI Kotlin bindings from $bindgen_lib"
mkdir -p "$KOTLIN_OUT"
rm -rf "$KOTLIN_OUT/uniffi/palveni_connect_ffi"
cargo run --locked -p palveni-connect-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library "$bindgen_lib" \
  --language kotlin --out-dir "$KOTLIN_OUT"

# Fix upstream UniFFI Kotlin codegen collision when an Error variant field is
# named `message` (clashes with `override val message` on java.lang.Exception).
python3 -I - "$KOTLIN_OUT/uniffi/palveni_connect_ffi/palveni_connect_ffi.kt" <<'PY'
import pathlib, sys

kt = pathlib.Path(sys.argv[1])
text = kt.read_text(encoding="utf-8")
start = text.index("sealed class ConnectException")
end = text.index("enum class ConnectPathKind", start)
block = text[start:end]
block = (
    block.replace("val `message`: kotlin.String", "val `detail`: kotlin.String")
    .replace("${ `message` }", "${ `detail` }")
    .replace("value.`message`", "value.`detail`")
)
kt.write_text(text[:start] + block + text[end:], encoding="utf-8")
PY

echo "Generated Android Connect Client SDK libraries and Kotlin bindings cleanly."
