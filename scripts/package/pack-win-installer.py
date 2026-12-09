#!/usr/bin/env python3
"""Appends a raw-DEFLATE + CRC32 payload archive to installer-stub.exe."""

import pathlib
import struct
import sys
import zlib

MAGIC = b"PALVENI_SETUP_V1"


def raw_deflate(data: bytes) -> bytes:
    comp = zlib.compressobj(level=9, method=zlib.DEFLATED, wbits=-15)
    return comp.compress(data) + comp.flush()


def pack(stub_path: pathlib.Path, out_path: pathlib.Path, entries: list[tuple[str, pathlib.Path]]) -> None:
    stub = stub_path.read_bytes()
    if stub[:2] != b"MZ":
        raise ValueError(f"{stub_path} is not a PE executable")

    payload = bytearray()
    payload.extend(struct.pack("<I", len(entries)))

    for arc_name, src_path in entries:
        name_bytes = arc_name.encode("utf-8")
        raw = src_path.read_bytes()
        comp = raw_deflate(raw)
        crc = zlib.crc32(raw) & 0xFFFFFFFF

        # Verify round-trip decompression immediately at build time.
        check = zlib.decompress(comp, wbits=-15)
        if check != raw:
            raise RuntimeError(f"DEFLATE verification failed for {arc_name}")

        payload.extend(struct.pack("<H", len(name_bytes)))
        payload.extend(name_bytes)
        payload.extend(struct.pack("<III", len(raw), len(comp), crc))
        payload.extend(comp)

    offset = len(stub)
    size = len(payload)
    trailer = MAGIC + struct.pack("<QQ", offset, size)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(stub + bytes(payload) + trailer)


def main() -> int:
    if len(sys.argv) < 4:
        print("usage: pack-win-installer.py <stub.exe> <out-setup.exe> <arcname=path> ...", file=sys.stderr)
        return 1
    stub = pathlib.Path(sys.argv[1])
    out = pathlib.Path(sys.argv[2])
    entries: list[tuple[str, pathlib.Path]] = []
    for spec in sys.argv[3:]:
        if "=" not in spec:
            raise ValueError(f"expected arcname=path, got {spec}")
        name, path = spec.split("=", 1)
        entries.append((name, pathlib.Path(path)))
    pack(stub, out, entries)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
