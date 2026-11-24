"""Renders the app icon into PNGs and a Windows .ico.

Run from the repository root:  python -I assets/logo/build-ico.py

Needs `resvg` (the SVG renderer, `cargo install resvg`; Apache-2.0 OR MIT) in PATH or in the
RESVG environment variable. Everything else is the Python standard library.

In:   asobia-icon.svg (made by generate.py; never edit it by hand)
      asobia-icon-small.svg, if it exists: used instead for the sizes up to SMALL_MAX
      (a simplified variant for 16-24 px; there is none yet, see the client README)
Out:  icon/asobia-<size>.png for every size below, and asobia.ico holding all of them.
      asobia-avatar-1024.png from asobia-avatar.svg: the square avatar for GitHub and other
      sites (they take PNG, not SVG, up to 1 MB).

The outputs are committed, so a normal build needs neither resvg nor Python: the client's
build.rs embeds asobia.ico into the exe and the PNGs into the window (Linux taskbars).
"""

import os
import shutil
import struct
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent

# Windows picks from these for Explorer (16-256 at every DPI scale), the taskbar, Alt+Tab.
SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
SMALL_MAX = 24
AVATAR_SIZE = 1024


def resvg_path():
    exe = os.environ.get("RESVG") or shutil.which("resvg")
    if not exe:
        sys.exit("resvg not found: cargo install resvg (or set RESVG)")
    return exe


def render(resvg, svg, size, out):
    subprocess.run([resvg, "-w", str(size), "-h", str(size), str(svg), str(out)], check=True)


def write_ico(pngs, out):
    """An .ico whose entries are PNG images (Windows Vista and later read them at any size)."""
    header = struct.pack("<HHH", 0, 1, len(pngs))
    offset = len(header) + 16 * len(pngs)
    entries, blobs = b"", b""
    for size, data in pngs:
        # Width and height are one byte each; 0 means 256.
        side = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(data), offset)
        blobs += data
        offset += len(data)
    out.write_bytes(header + entries + blobs)


def main():
    resvg = resvg_path()
    full = HERE / "asobia-icon.svg"
    small = HERE / "asobia-icon-small.svg"
    folder = HERE / "icon"
    folder.mkdir(exist_ok=True)
    pngs = []
    for size in SIZES:
        svg = small if size <= SMALL_MAX and small.exists() else full
        png = folder / f"asobia-{size}.png"
        render(resvg, svg, size, png)
        pngs.append((size, png.read_bytes()))
    write_ico(pngs, HERE / "asobia.ico")
    render(resvg, HERE / "asobia-avatar.svg", AVATAR_SIZE, HERE / "asobia-avatar-1024.png")


if __name__ == "__main__":
    main()
