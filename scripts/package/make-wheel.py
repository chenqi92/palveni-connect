#!/usr/bin/env python3
"""Packs sdk/python/palveni_connect into a PEP 427 platform binary Wheel (.whl)."""

from __future__ import annotations

import base64
import hashlib
import pathlib
import sys
import zipfile


def sha256_b64_nopad(data: bytes) -> str:
    digest = hashlib.sha256(data).digest()
    return base64.urlsafe_b64encode(digest).rstrip(b"=").decode("ascii")


def build_wheel(
    sdk_dir: pathlib.Path,
    version: str,
    platform_tag: str,
    out_dir: pathlib.Path,
    dist_name: str = "palveni_connect",
    pkg_title: str = "palveni-connect",
) -> pathlib.Path:
    pkg_dir = sdk_dir / "palveni_connect"
    readme = (sdk_dir / "README.md").read_text(encoding="utf-8")

    native_files = (
        list(pkg_dir.glob("*.so"))
        + list(pkg_dir.glob("*.dylib"))
        + list(pkg_dir.glob("*.dll"))
    )
    if not native_files:
        raise RuntimeError(f"No native library (.so/.dylib/.dll) found in {pkg_dir}")
    if not (pkg_dir / "palveni_connect_ffi.py").is_file():
        raise RuntimeError(f"Generated binding palveni_connect_ffi.py missing in {pkg_dir}")

    tag = f"py3-none-{platform_tag}"
    wheel_name = f"{dist_name}-{version}-{tag}.whl"
    dist_info = f"{dist_name}-{version}.dist-info"
    out_dir.mkdir(parents=True, exist_ok=True)
    wheel_path = out_dir / wheel_name

    metadata = "\n".join(
        [
            "Metadata-Version: 2.1",
            f"Name: {pkg_title}",
            f"Version: {version}",
            "Summary: Python client SDK for opening encrypted QUIC tunnels to Palveni Connect home nodes",
            "Home-page: https://github.com/chenqi92/palveni-connect",
            "Author: chenqi92",
            "Author-email: hi@kkape.com",
            "License: MPL-2.0",
            "Requires-Python: >=3.9",
            "Classifier: Development Status :: 4 - Beta",
            "Classifier: Intended Audience :: Developers",
            "Classifier: License :: OSI Approved :: Mozilla Public License 2.0 (MPL 2.0)",
            "Classifier: Programming Language :: Python :: 3",
            "Classifier: Programming Language :: Rust",
            "Description-Content-Type: text/markdown",
            "",
            readme,
        ]
    ).encode("utf-8")

    wheel_meta = "\n".join(
        [
            "Wheel-Version: 1.0",
            "Generator: palveni-make-wheel",
            "Root-Is-Purelib: false",
            f"Tag: {tag}",
            "",
        ]
    ).encode("utf-8")

    records: list[str] = []

    def add_entry(zf: zipfile.ZipFile, arc_path: str, payload: bytes, exec_bit: bool = False) -> None:
        info = zipfile.ZipInfo(arc_path, date_time=(2026, 1, 1, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        mode = 0o755 if exec_bit else 0o644
        info.external_attr = (mode & 0xFFFF) << 16
        zf.writestr(info, payload, compresslevel=9)
        records.append(f"{arc_path},sha256={sha256_b64_nopad(payload)},{len(payload)}")

    if wheel_path.exists():
        wheel_path.unlink()

    with zipfile.ZipFile(wheel_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for file_path in sorted(pkg_dir.rglob("*")):
            if not file_path.is_file():
                continue
            if "__pycache__" in file_path.parts or file_path.suffix in {".pyc", ".pyo"}:
                continue
            rel = file_path.relative_to(sdk_dir).as_posix()
            is_native = file_path.suffix in {".so", ".dylib", ".dll"}
            add_entry(zf, rel, file_path.read_bytes(), exec_bit=is_native)

        add_entry(zf, f"{dist_info}/METADATA", metadata)
        add_entry(zf, f"{dist_info}/WHEEL", wheel_meta)

        record_arc = f"{dist_info}/RECORD"
        records.append(f"{record_arc},,")
        record_bytes = ("\n".join(records) + "\n").encode("utf-8")
        info = zipfile.ZipInfo(record_arc, date_time=(2026, 1, 1, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        info.external_attr = (0o644 & 0xFFFF) << 16
        zf.writestr(info, record_bytes, compresslevel=9)

    return wheel_path


def main() -> int:
    if len(sys.argv) != 5:
        print(
            "usage: make-wheel.py <sdk/python-dir> <version> <platform-tag> <out-dir>",
            file=sys.stderr,
        )
        return 1
    sdk_dir = pathlib.Path(sys.argv[1])
    version = sys.argv[2]
    platform_tag = sys.argv[3]
    out_dir = pathlib.Path(sys.argv[4])
    whl = build_wheel(sdk_dir, version, platform_tag, out_dir)
    print(f"Built wheel: {whl}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
