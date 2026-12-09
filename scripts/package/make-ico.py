#!/usr/bin/env python3
"""Packs packaging/icons/icon_{16,24,32,48,64,256}.png into a Windows .ico file."""

import pathlib
import struct
import sys


def build_ico(icons_dir: pathlib.Path, out_path: pathlib.Path) -> None:
    sizes = [16, 24, 32, 48, 64, 256]
    payloads: list[tuple[int, bytes]] = []
    for size in sizes:
        png_path = icons_dir / f"icon_{size}.png"
        data = png_path.read_bytes()
        if data[:8] != b"\x89PNG\r\n\x1a\n":
            raise ValueError(f"{png_path} is not a valid PNG file")
        payloads.append((size, data))

    count = len(payloads)
    header = struct.pack("<HHH", 0, 1, count)
    offset = 6 + 16 * count
    directory = bytearray()
    blobs = bytearray()

    for size, data in payloads:
        dim = 0 if size >= 256 else size
        directory.extend(
            struct.pack(
                "<BBBBHHII",
                dim,
                dim,
                0,
                0,
                1,
                32,
                len(data),
                offset,
            )
        )
        blobs.extend(data)
        offset += len(data)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(header + bytes(directory) + bytes(blobs))


def main() -> int:
    if len(sys.argv) != 3:
        print("usage: make-ico.py <icons-dir> <output.ico>", file=sys.stderr)
        return 1
    build_ico(pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
