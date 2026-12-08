#!/usr/bin/env python3
"""Writes packaging/windows/git-cowork.ico from packaging/icons/git-cowork-*.png.

The installer, its shortcuts and Apps & Features show it. Each size is stored
as the PNG itself, which Windows reads since Vista; no image library needed.
Run again when the icons change:  python3 scripts/windows-icon.py
"""

import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SIZES = [16, 24, 32, 48, 64, 128, 256]


def main() -> None:
    images = [(s, (ROOT / f"packaging/icons/git-cowork-{s}.png").read_bytes()) for s in SIZES]
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = len(header) + 16 * len(images)
    entries, data = b"", b""
    for size, png in images:
        # 256 is written as 0: the field is one byte.
        entries += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(png), offset + len(data))
        data += png
    out = ROOT / "packaging/windows/git-cowork.ico"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(header + entries + data)
    print(f"{out.relative_to(ROOT)}: {len(images)} sizes, {out.stat().st_size} bytes")


if __name__ == "__main__":
    main()
