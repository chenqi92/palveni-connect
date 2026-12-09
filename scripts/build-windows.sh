#!/usr/bin/env bash
# Builds the Windows x86_64 desktop application (PalveniNode.exe), CLI/TUI
# engine (palveni-node.exe + paln.exe), graphical self-extracting installer
# (palveni-node-<version>-windows-x86_64-setup.exe), and portable archive
# (palveni-node-<version>-windows-x86_64.zip).
#
# Supports:
#   - Native Windows (GitHub Actions windows-latest: MSVC or MinGW-w64 or Zig)
#   - Cross-compilation from Linux/macOS (with `zig` or `x86_64-w64-mingw32-g++`)
#
# Usage:
#   scripts/build-windows.sh [version] [out-dir]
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
OUT_DIR="${2:-$ROOT/dist}"
WORK="${WORK:-$ROOT/target/windows-pkg}"
rm -rf "$WORK"
mkdir -p "$WORK" "$OUT_DIR"

uname_s="$(uname -s)"
is_native_windows=0
case "$uname_s" in
  MINGW*|MSYS*|CYGWIN*) is_native_windows=1 ;;
esac

if [[ "$is_native_windows" == 1 ]]; then
  for mingw_dir in \
    "/c/msys64/mingw64/bin" \
    "/c/ProgramData/mingw64/mingw64/bin" \
    "/c/ProgramData/Chocolatey/lib/mingw/tools/install/mingw64/bin"
  do
    if [[ -x "$mingw_dir/g++.exe" && -x "$mingw_dir/windres.exe" ]]; then
      export PATH="$mingw_dir:$PATH"
      break
    fi
  done
  if ! command -v windres >/dev/null 2>&1; then
    found_wr="$(find /c/ProgramData /c/msys64 -maxdepth 6 -name windres.exe 2>/dev/null | head -n 1 || true)"
    if [[ -n "$found_wr" && -x "$(dirname "$found_wr")/g++.exe" ]]; then
      export PATH="$(dirname "$found_wr"):$PATH"
    fi
  fi
fi

if [[ -n "${WINDOWS_RUST_TARGET:-}" ]]; then
  TARGET="$WINDOWS_RUST_TARGET"
elif [[ "$is_native_windows" == 1 ]]; then
  TARGET="x86_64-pc-windows-msvc"
elif command -v x86_64-w64-mingw32-clang >/dev/null 2>&1; then
  TARGET="x86_64-pc-windows-gnullvm"
else
  TARGET="x86_64-pc-windows-gnu"
fi

rustup target add "$TARGET" >/dev/null

echo "==> Building palveni-node.exe ($TARGET)"
if [[ "$TARGET" == "x86_64-pc-windows-gnullvm" ]]; then
  env \
    "CC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang" \
    "CXX_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang++" \
    "AR_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-ar" \
    "CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang" \
    cargo build --release --locked -p palveni-connect-node --target "$TARGET"
elif [[ "$TARGET" == "x86_64-pc-windows-gnu" ]] && ! command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
  if ! command -v zig >/dev/null 2>&1; then
    echo "Cross-compiling to x86_64-pc-windows-gnu requires either zig or x86_64-w64-mingw32-gcc" >&2
    exit 1
  fi
  mkdir -p "$WORK/zig-wrap"
  cat > "$WORK/zig-wrap/zig-cc-win" <<'EOF'
#!/usr/bin/env bash
args=()
for arg in "$@"; do
  case "$arg" in
    --target=*|-fno-use-linker-plugin) ;;
    *.def|-Wl,*.def) ;;
    *libcompiler_builtins-*.rlib) ;;
    -nodefaultlibs|-lgcc|-lgcc_eh|-lmsvcrt|-lmingwex|-lmingw32|-l:libpthread.a) ;;
    -Wl,--nxcompat|-Wl,--dynamicbase|-Wl,--disable-auto-image-base|-Wl,--high-entropy-va|-Wl,--large-address-aware|-Wl,-Bdynamic|-Wl,-Bstatic|-Wl,-O1) ;;
    -lsynchronization) args+=("-lapi-ms-win-core-synch-l1-2-0") ;;
    *) args+=("$arg") ;;
  esac
done
exec zig cc -target x86_64-windows-gnu "${args[@]}"
EOF
  cat > "$WORK/zig-wrap/zig-ar" <<'EOF'
#!/usr/bin/env bash
exec zig ar "$@"
EOF
  cat > "$WORK/zig-wrap/x86_64-w64-mingw32-ar" <<'EOF'
#!/usr/bin/env bash
exec zig ar "$@"
EOF
  cat > "$WORK/zig-wrap/x86_64-w64-mingw32-ranlib" <<'EOF'
#!/usr/bin/env bash
exec zig ranlib "$@"
EOF
  cat > "$WORK/zig-wrap/x86_64-w64-mingw32-dlltool" <<'EOF'
#!/usr/bin/env bash
exec zig dlltool "$@"
EOF
  cat > "$WORK/zig-wrap/dlltool" <<'EOF'
#!/usr/bin/env bash
exec zig dlltool "$@"
EOF
  chmod +x \
    "$WORK/zig-wrap/zig-cc-win" \
    "$WORK/zig-wrap/zig-ar" \
    "$WORK/zig-wrap/x86_64-w64-mingw32-ar" \
    "$WORK/zig-wrap/x86_64-w64-mingw32-ranlib" \
    "$WORK/zig-wrap/x86_64-w64-mingw32-dlltool" \
    "$WORK/zig-wrap/dlltool"
  export PATH="$WORK/zig-wrap:$PATH"
  env \
    "CC_x86_64_pc_windows_gnu=$WORK/zig-wrap/zig-cc-win" \
    "AR_x86_64_pc_windows_gnu=$WORK/zig-wrap/zig-ar" \
    "CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=$WORK/zig-wrap/zig-cc-win" \
    "CARGO_TARGET_X86_64_PC_WINDOWS_GNU_AR=$WORK/zig-wrap/zig-ar" \
    "CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS=-C link-self-contained=no" \
    cargo build --release --locked -p palveni-connect-node --target "$TARGET"
else
  cargo build --release --locked -p palveni-connect-node --target "$TARGET"
fi

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
NODE_EXE="$TARGET_DIR/$TARGET/release/palveni-node.exe"
if [[ ! -f "$NODE_EXE" ]]; then
  echo "Expected binary missing: $NODE_EXE" >&2
  exit 1
fi

echo "==> Generating multi-resolution Windows icon"
"$PYTHON_BIN" -I "$ROOT/scripts/package/make-ico.py" "$ROOT/packaging/icons" "$WORK/palveni-node.ico"
cp "$ROOT/windows/app.manifest" "$WORK/app.manifest"
cp "$ROOT/windows/app.rc" "$WORK/app.rc"

GUI_EXE="$WORK/PalveniNode.exe"
STUB_EXE="$WORK/installer-stub.exe"
PALN_EXE="$WORK/paln.exe"
WIN_LIBS=(-lcomctl32 -lshell32 -lole32 -luuid -lgdi32 -luser32 -ladvapi32 -ldwmapi)

echo "==> Compiling native Win32 GUI (PalveniNode.exe), paln.exe shim, and installer stub"
if command -v x86_64-w64-mingw32-g++ >/dev/null 2>&1 && command -v x86_64-w64-mingw32-windres >/dev/null 2>&1; then
  (cd "$WORK" && x86_64-w64-mingw32-windres app.rc -O coff -o app.res)
  x86_64-w64-mingw32-g++ -std=c++17 -O2 -s -static -municode -mwindows \
    -I"$ROOT/windows" \
    "$ROOT/windows/PalveniNode.cpp" "$WORK/app.res" \
    "${WIN_LIBS[@]}" \
    -o "$GUI_EXE"
  x86_64-w64-mingw32-g++ -std=c++17 -O2 -s -static -municode -mwindows \
    -DPALVENI_VERSION_STR="\"$VERSION\"" \
    -I"$ROOT/windows" \
    "$ROOT/windows/installer.cpp" "$WORK/app.res" \
    "${WIN_LIBS[@]}" \
    -o "$STUB_EXE"
  x86_64-w64-mingw32-g++ -std=c++17 -O2 -s -static -municode -mconsole \
    "$ROOT/windows/paln_shim.cpp" \
    -o "$PALN_EXE"
elif command -v zig >/dev/null 2>&1; then
  (cd "$WORK" && zig rc app.rc app.res)
  zig c++ -target x86_64-windows-gnu -std=c++17 -O2 -s -municode -mwindows \
    -I"$ROOT/windows" \
    "$ROOT/windows/PalveniNode.cpp" "$WORK/app.res" \
    "${WIN_LIBS[@]}" \
    -o "$GUI_EXE"
  zig c++ -target x86_64-windows-gnu -std=c++17 -O2 -s -municode -mwindows \
    -DPALVENI_VERSION_STR="\"$VERSION\"" \
    -I"$ROOT/windows" \
    "$ROOT/windows/installer.cpp" "$WORK/app.res" \
    "${WIN_LIBS[@]}" \
    -o "$STUB_EXE"
  zig c++ -target x86_64-windows-gnu -std=c++17 -O2 -s -municode -mconsole \
    "$ROOT/windows/paln_shim.cpp" \
    -o "$PALN_EXE"
elif [[ "$is_native_windows" == 1 ]] && command -v g++ >/dev/null 2>&1 && command -v windres >/dev/null 2>&1; then
  (cd "$WORK" && windres app.rc -O coff -o app.res)
  g++ -std=c++17 -O2 -s -static -municode -mwindows \
    -I"$ROOT/windows" \
    "$ROOT/windows/PalveniNode.cpp" "$WORK/app.res" \
    "${WIN_LIBS[@]}" \
    -o "$GUI_EXE"
  g++ -std=c++17 -O2 -s -static -municode -mwindows \
    -DPALVENI_VERSION_STR="\"$VERSION\"" \
    -I"$ROOT/windows" \
    "$ROOT/windows/installer.cpp" "$WORK/app.res" \
    "${WIN_LIBS[@]}" \
    -o "$STUB_EXE"
  g++ -std=c++17 -O2 -s -static -municode -mconsole \
    "$ROOT/windows/paln_shim.cpp" \
    -o "$PALN_EXE"
elif [[ "$is_native_windows" == 1 ]] && command -v cl.exe >/dev/null 2>&1; then
  (cd "$WORK" && rc.exe /nologo /fo app.res app.rc)
  cl.exe /nologo /std:c++17 /O2 /EHsc /utf-8 /DUNICODE /D_UNICODE \
    /I"$ROOT/windows" \
    "$ROOT/windows/PalveniNode.cpp" "$WORK/app.res" \
    /Fe:"$GUI_EXE" \
    /link /SUBSYSTEM:WINDOWS /ENTRY:wWinMainCRTStartup \
    comctl32.lib shell32.lib ole32.lib uuid.lib gdi32.lib user32.lib advapi32.lib dwmapi.lib
  cl.exe /nologo /std:c++17 /O2 /EHsc /utf-8 /DUNICODE /D_UNICODE \
    /DPALVENI_VERSION_STR="\"$VERSION\"" \
    /I"$ROOT/windows" \
    "$ROOT/windows/installer.cpp" "$WORK/app.res" \
    /Fe:"$STUB_EXE" \
    /link /SUBSYSTEM:WINDOWS /ENTRY:wWinMainCRTStartup \
    comctl32.lib shell32.lib ole32.lib uuid.lib gdi32.lib user32.lib advapi32.lib dwmapi.lib
  cl.exe /nologo /std:c++17 /O2 /EHsc /utf-8 /DUNICODE /D_UNICODE \
    "$ROOT/windows/paln_shim.cpp" \
    /Fe:"$PALN_EXE" \
    /link /SUBSYSTEM:CONSOLE /ENTRY:wmainCRTStartup kernel32.lib
else
  echo "No suitable Win32 C++17 compiler found (tried zig, x86_64-w64-mingw32-g++, mingw g++, cl.exe)" >&2
  exit 1
fi

STAGE="$WORK/stage/Palveni Node"
mkdir -p "$STAGE"
cp "$GUI_EXE" "$STAGE/PalveniNode.exe"
cp "$NODE_EXE" "$STAGE/palveni-node.exe"
cp "$PALN_EXE" "$STAGE/paln.exe"
cp "$ROOT/packaging/README-node.txt" "$STAGE/README.txt"

SETUP_OUT="$OUT_DIR/palveni-node-${VERSION}-windows-x86_64-setup.exe"
ZIP_OUT="$OUT_DIR/palveni-node-${VERSION}-windows-x86_64.zip"

echo "==> Packing self-extracting installer $SETUP_OUT"
"$PYTHON_BIN" -I "$ROOT/scripts/package/pack-win-installer.py" \
  "$STUB_EXE" \
  "$SETUP_OUT" \
  "PalveniNode.exe=$STAGE/PalveniNode.exe" \
  "palveni-node.exe=$STAGE/palveni-node.exe" \
  "paln.exe=$STAGE/paln.exe" \
  "README.txt=$STAGE/README.txt"

echo "==> Packing portable archive $ZIP_OUT"
"$PYTHON_BIN" -I - "$WORK/stage" "$ZIP_OUT" <<'PY'
import pathlib, sys, zipfile

stage_root = pathlib.Path(sys.argv[1])
zip_out = pathlib.Path(sys.argv[2])
if zip_out.exists():
    zip_out.unlink()

with zipfile.ZipFile(zip_out, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
    for path in sorted(stage_root.rglob("*")):
        if path.is_file():
            zf.write(path, path.relative_to(stage_root).as_posix())
PY

if [[ "$is_native_windows" == 1 ]]; then
  echo "==> Running native Windows smoke checks"
  "$STAGE/palveni-node.exe" --version
  "$STAGE/PalveniNode.exe" --smoke-test
  "$SETUP_OUT" --verify-payload
fi

echo "Built Windows installer: $SETUP_OUT ($(du -h "$SETUP_OUT" | cut -f1))"
echo "Built Windows portable:  $ZIP_OUT ($(du -h "$ZIP_OUT" | cut -f1))"
