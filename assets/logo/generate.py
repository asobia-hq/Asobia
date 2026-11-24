"""Generates the Asobia logo SVGs in this folder.

Run: python assets/logo/generate.py
The cloud is 9 round lobes joined by small concave fillets, so the dips
between lobes are soft "u" curves instead of flat arcs.
"""

import math
from pathlib import Path

HERE = Path(__file__).resolve().parent

TILE = "#1c1b22"
CLOUD = "#fff4e6"
SPIRAL = "#ff8fab"

LOBES = 9
LOBE_DIST = 37.0  # distance from center to lobe centers
LOBE_R = 12.0  # lobe radius
FILLET_R = 6.0  # radius of the concave dip between lobes

SPIRAL_D = (
    "M-26 32 L-26 -26 Q-26 -34 -17.2 -29.2 L27.2 -4.8 Q36 0 27.2 4.8 "
    "L-6 23.1 Q-13 26.9 -13 18.9 L-13 -3.9 Q-13 -11.9 -5.9 -8.1 L7 -1"
)
SPIRAL_TRANSFORM = "translate(2 1) scale(.76)"
SPIRAL_WIDTH = 11


def cloud_path(n=LOBES, d=LOBE_DIST, rl=LOBE_R, rf=FILLET_R, cx=0.0, cy=0.0):
    step = 2 * math.pi / n
    half = step / 2
    # Fillet center distance: |F - L| = rl + rf, F on the bisector between lobes.
    b = -2 * d * math.cos(half)
    c = d * d - (rl + rf) ** 2
    df = (-b + math.sqrt(b * b - 4 * c)) / 2

    def pt(r, a):
        return (cx + r * math.cos(a), cy + r * math.sin(a))

    def toward(p, q, dist):
        vx, vy = q[0] - p[0], q[1] - p[1]
        length = math.hypot(vx, vy)
        return (p[0] + vx / length * dist, p[1] + vy / length * dist)

    start = 0.0  # first lobe points right, toward the tip of the play triangle
    lobes = [pt(d, start + i * step) for i in range(n)]
    fillets = [pt(df, start + i * step + half) for i in range(n)]
    # tangent points: lobe i meets fillet i (after) and fillet i-1 (before)
    after = [toward(lobes[i], fillets[i], rl) for i in range(n)]
    before = [toward(lobes[i], fillets[i - 1], rl) for i in range(n)]

    f = lambda p: f"{p[0]:.2f} {p[1]:.2f}"
    parts = [f"M{f(before[0])}"]
    for i in range(n):
        parts.append(f"A{rl:g} {rl:g} 0 0 1 {f(after[i])}")
        parts.append(f"A{rf:g} {rf:g} 0 0 0 {f(before[(i + 1) % n])}")
    parts.append("Z")
    return " ".join(parts)


def spiral(stroke, transform_prefix=""):
    return (
        f'<path transform="{transform_prefix}{SPIRAL_TRANSFORM}" d="{SPIRAL_D}" '
        f'fill="none" stroke="{stroke}" stroke-width="{SPIRAL_WIDTH}" '
        f'stroke-linecap="round" stroke-linejoin="round"/>'
    )


def write(out, name, body, view_box, size):
    svg = (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view_box}" '
        f'width="{size}" height="{size}">\n  <title>Asobia</title>\n{body}\n</svg>\n'
    )
    (out / name).write_text(svg, encoding="utf-8", newline="\n")


def main(out=HERE, rf=FILLET_R):
    centered = cloud_path(rf=rf, cx=60, cy=60)
    write(
        out,
        "asobia-icon.svg",
        f'  <rect width="120" height="120" rx="28" fill="{TILE}"/>\n'
        f'  <path d="{centered}" fill="{CLOUD}"/>\n'
        f"  {spiral(SPIRAL, 'translate(60 60) ')}",
        "0 0 120 120",
        512,
    )
    # Square avatar for sites that crop it themselves (GitHub: circle for accounts, rounded square
    # for organizations), so the tile fills the whole square with no corners of its own.
    write(
        out,
        "asobia-avatar.svg",
        f'  <rect width="120" height="120" fill="{TILE}"/>\n'
        f'  <path d="{centered}" fill="{CLOUD}"/>\n'
        f"  {spiral(SPIRAL, 'translate(60 60) ')}",
        "0 0 120 120",
        512,
    )
    write(
        out,
        "asobia-mark.svg",
        f'  <path d="{centered}" fill="{CLOUD}"/>\n'
        f"  {spiral(SPIRAL, 'translate(60 60) ')}",
        "10 10 100 100",
        512,
    )
    write(
        out,
        "asobia-tray.svg",
        '  <defs>\n'
        '    <mask id="cut" maskUnits="userSpaceOnUse" x="0" y="0" width="120" height="120">\n'
        '      <rect width="120" height="120" fill="#fff"/>\n'
        f"      {spiral('#000', 'translate(60 60) ')}\n"
        "    </mask>\n"
        "  </defs>\n"
        f'  <path d="{centered}" fill="currentColor" mask="url(#cut)"/>',
        "10 10 100 100",
        16,
    )


if __name__ == "__main__":
    import argparse

    ap = argparse.ArgumentParser()
    ap.add_argument("--out", type=Path, default=HERE)
    ap.add_argument("--fillet", type=float, default=FILLET_R)
    args = ap.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    main(args.out, args.fillet)
