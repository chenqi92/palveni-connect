#!/usr/bin/env bash
# Sets the workspace version: [workspace.package] in Cargo.toml and the
# workspace crates in Cargo.lock. The servers report it in /v1/info.
#
#   scripts/set-version.sh 0.2.0
set -euo pipefail

VERSION="${1:?usage: scripts/set-version.sh <version, e.g. 0.2.0>}"
if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "version must look like 1.2.3" >&2
  exit 1
fi
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

python3 -I - "$ROOT" "$VERSION" <<'PY'
import pathlib
import re
import sys

root, version = pathlib.Path(sys.argv[1]), sys.argv[2]

manifest = root / "Cargo.toml"
text = manifest.read_text()
text, count = re.subn(
    r'(\[workspace\.package\][^\[]*?\nversion = )"[^"]*"', rf'\g<1>"{version}"', text, count=1
)
if count != 1:
    sys.exit("Cargo.toml: no [workspace.package] version")
manifest.write_text(text)

lock = root / "Cargo.lock"
text = lock.read_text()
text, count = re.subn(
    r'(\[\[package\]\]\nname = "palveni-connect(?:-[a-z0-9-]+)?"\nversion = )"[^"]*"',
    rf'\g<1>"{version}"',
    text,
)
if count == 0:
    sys.exit("Cargo.lock: no workspace crates found")
lock.write_text(text)

for rel, pat in [
    ("sdk/python/pyproject.toml", r'(^version\s*=\s*)"[^"]*"'),
    ("sdk/python/palveni_connect/__init__.py", r'(^__version__\s*=\s*)"[^"]*"'),
]:
    target = root / rel
    if target.exists():
        txt = target.read_text(encoding="utf-8")
        txt = re.sub(pat, rf'\g<1>"{version}"', txt, count=1, flags=re.MULTILINE)
        target.write_text(txt, encoding="utf-8")

print(f"version {version}: Cargo.toml and {count} crates in Cargo.lock")
PY
