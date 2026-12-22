"""Draws the icons the bundled Material Symbols subset has no glyphs for yet.

Run (from the client folder): python -I kit/tools/drawn_icons.py
It writes kit/qml/DrawnGlyphs.qml: one SVG path per icon name, which the kit's Icon
draws as a stroke (kit/qml/Icon.qml). Edit the shapes here, never the generated file.
Solid icons ("add", "pause") are not strokes: Icon.qml draws them as plain bars.

The shapes sit on the Material Symbols grid (24 by 24) and are drawn as strokes of
width STROKE with round ends and joins, which is how a Rounded symbol of weight 400
looks. An icon with a slash ("visibility_off") leaves a gap on both sides of the
slash, as the real symbols do, so the slash still reads at 18 px: every line of the
icon is cut where it comes closer to the slash than CUT.

Once the font subset is made again with these names (kit/assets/fonts/NOTICE.txt),
the real glyphs can replace these and this file can go.
"""

import math
from pathlib import Path

HERE = Path(__file__).resolve().parent
OUT = HERE.parent / "qml" / "DrawnGlyphs.qml"

STROKE = 2.0
# How far from the slash's centre line the other lines stop (in grid units): half the
# slash, the round cap of the cut line, and a little air between them.
CUT = 2.6
# A piece of a cut line shorter than this is left out (grid units).
MIN_PIECE = 1.0
# The slash of the "_off" icons: top left to bottom right, as in Material Symbols.
SLASH = ((3.5, 3.5), (20.5, 20.5))

# ---------------------------------------------------------------- building shapes
# A shape is a list of subpaths; a subpath is {"closed": bool, "segs": [...]}, and a
# segment is ("L", p0, p1) or ("C", p0, p1, p2, p3) with points as (x, y).


class Pen:
    def __init__(self):
        self.subpaths = []
        self.at = None

    def move(self, x, y):
        self.subpaths.append({"closed": False, "segs": []})
        self.at = (x, y)
        return self

    def line(self, x, y):
        self.subpaths[-1]["segs"].append(("L", self.at, (x, y)))
        self.at = (x, y)
        return self

    def curve(self, c1, c2, end):
        self.subpaths[-1]["segs"].append(("C", self.at, c1, c2, end))
        self.at = end
        return self

    def arc(self, cx, cy, r, a0, a1):
        """An arc around (cx, cy) from angle a0 to a1 (degrees, y down), from the pen."""
        steps = max(1, math.ceil(abs(a1 - a0) / 90 - 1e-9))
        da = math.radians(a1 - a0) / steps
        k = 4 / 3 * math.tan(da / 4)
        a = math.radians(a0)
        for _ in range(steps):
            b = a + da
            p0 = (cx + r * math.cos(a), cy + r * math.sin(a))
            p3 = (cx + r * math.cos(b), cy + r * math.sin(b))
            c1 = (p0[0] - k * r * math.sin(a), p0[1] + k * r * math.cos(a))
            c2 = (p3[0] + k * r * math.sin(b), p3[1] - k * r * math.cos(b))
            self.subpaths[-1]["segs"].append(("C", p0, c1, c2, p3))
            a = b
        self.at = (cx + r * math.cos(a), cy + r * math.sin(a))
        return self

    def close(self):
        first = self.subpaths[-1]["segs"][0][1]
        if math.dist(first, self.at) > 1e-6:
            self.line(*first)
        self.subpaths[-1]["closed"] = True
        return self

    def circle(self, cx, cy, r):
        self.move(cx + r, cy).arc(cx, cy, r, 0, 360)
        self.subpaths[-1]["closed"] = True
        return self


def eye(pen):
    """The almond of an eye with its pupil (Material's "visibility")."""
    pen.move(2.5, 12)
    pen.curve((4.6, 7.9), (8.0, 5.5), (12, 5.5))
    pen.curve((16.0, 5.5), (19.4, 7.9), (21.5, 12))
    pen.curve((19.4, 16.1), (16.0, 18.5), (12, 18.5))
    pen.curve((8.0, 18.5), (4.6, 16.1), (2.5, 12))
    pen.close()
    pen.circle(12, 12, 3)
    return pen


def floppy_shape(ring=True):
    """A floppy disk (Material's "save"): the body with its cut corner, the shutter, the
    label's ring (left out under a slash: the ring and the slash crossing in the middle
    blur into one blot at 20 px)."""
    pen = Pen()
    pen.move(5.5, 3.5).line(15.6, 3.5).line(20.5, 8.4).line(20.5, 18.5)
    pen.arc(18.5, 18.5, 2, 0, 90).line(5.5, 20.5)
    pen.arc(5.5, 18.5, 2, 90, 180).line(3.5, 5.5)
    pen.arc(5.5, 5.5, 2, 180, 270)
    pen.close()
    # The shutter: open at the top, where it meets the body's edge.
    pen.move(7.5, 3.5).line(7.5, 6.5)
    pen.arc(8.5, 6.5, 1, 180, 90)
    pen.line(13.5, 7.5)
    pen.arc(13.5, 6.5, 1, 90, 0)
    pen.line(14.5, 3.5)
    if ring:
        pen.circle(12, 14.5, 2.5)
    return pen


def trash_shape():
    """A bin with its lid and handle (Material's "delete")."""
    pen = Pen()
    pen.move(4, 6.5).line(20, 6.5)
    pen.move(9.5, 6.5).line(9.5, 5)
    pen.arc(11, 5, 1.5, 180, 270).line(13, 3.5)
    pen.arc(13, 5, 1.5, 270, 360).line(14.5, 6.5)
    pen.move(6, 6.5).line(6, 18.5)
    pen.arc(8, 18.5, 2, 180, 90).line(16, 20.5)
    pen.arc(16, 18.5, 2, 90, 0).line(18, 6.5)
    pen.move(10, 10.5).line(10, 16.5)
    pen.move(14, 10.5).line(14, 16.5)
    return pen


def chevron(left):
    """A chevron pointing left or right (Material's "chevron_left", "chevron_right")."""
    pen = Pen()
    if left:
        pen.move(14.5, 6).line(8.5, 12).line(14.5, 18)
    else:
        pen.move(9.5, 6).line(15.5, 12).line(9.5, 18)
    return pen


def picture_shape():
    """A framed picture with a hill (Material's "image"), for "hide_image" under a slash."""
    pen = Pen()
    pen.move(5.5, 3.5).line(18.5, 3.5)
    pen.arc(18.5, 5.5, 2, 270, 360).line(20.5, 18.5)
    pen.arc(18.5, 18.5, 2, 0, 90).line(5.5, 20.5)
    pen.arc(5.5, 18.5, 2, 90, 180).line(3.5, 5.5)
    pen.arc(5.5, 5.5, 2, 180, 270)
    pen.close()
    pen.move(7, 17).line(10.5, 12.5).line(13, 15.5).line(14.5, 13.5).line(17, 17)
    return pen


def link_shape():
    """Two links of a chain and the bar between them (Material's "link")."""
    pen = Pen()
    pen.move(10.5, 16.5).line(7.5, 16.5).arc(7.5, 12, 4.5, 90, 270).line(10.5, 7.5)
    pen.move(13.5, 7.5).line(16.5, 7.5).arc(16.5, 12, 4.5, -90, 90).line(13.5, 16.5)
    pen.move(8.5, 12).line(15.5, 12)
    return pen


def refresh_shape():
    """Material's "refresh": a circle open on its right side, from about two o'clock round
    to about half past four, with a filled arrowhead at the upper end. The arrowhead is a
    right triangle with its right angle at the bottom right (Material's 13,11 / 20,11 /
    20,4), drawn as a small closed stroke that the round joins fill in, plus a stroke
    through its middle so no hole is left."""
    pen = Pen()
    cx, cy, r = 12, 12, 7
    end = 14  # degrees, y down: the lower end of the opening
    pen.move(cx + r * math.cos(math.radians(end)), cy + r * math.sin(math.radians(end)))
    pen.arc(cx, cy, r, end, 315)
    # The triangle one unit inside Material's filled one (the stroke adds the unit back).
    corner = (19, 10)
    leg = 6 - math.sqrt(2)
    pen.move(corner[0], corner[1] - leg).line(*corner).line(corner[0] - leg, corner[1]).close()
    pen.move(*corner).line(corner[0] - leg / 2, corner[1] - leg / 2)
    return pen


def error_shape():
    """Material's "error" in the outline style: a circle with an exclamation mark (a bar and
    a dot, the dot a very short stroke whose round caps make it round)."""
    pen = Pen()
    pen.circle(12, 12, 8.5)
    pen.move(12, 7.5).line(12, 12.5)
    pen.move(12, 16.2).line(12, 16.3)
    return pen


def speaker(pen):
    """A loudspeaker facing right, the body of Material's "volume_up" and "volume_off"."""
    pen.move(3.5, 9.5).line(7, 9.5).line(11.5, 5.5).line(11.5, 18.5).line(7, 14.5)
    pen.line(3.5, 14.5)
    pen.close()
    return pen


def volume_up_shape():
    """The loudspeaker with two sound waves (Material's "volume_up")."""
    pen = speaker(Pen())
    pen.move(11.5 + 4 * math.cos(math.radians(-45)), 12 + 4 * math.sin(math.radians(-45)))
    pen.arc(11.5, 12, 4, -45, 45)
    pen.move(11.5 + 8 * math.cos(math.radians(-50)), 12 + 8 * math.sin(math.radians(-50)))
    pen.arc(11.5, 12, 8, -50, 50)
    return pen


def camera_shape():
    """A video camera (Material's "videocam"), for "videocam_off" under a slash."""
    pen = Pen()
    pen.move(5.5, 6.5).line(13.5, 6.5)
    pen.arc(13.5, 8.5, 2, 270, 360).line(15.5, 15.5)
    pen.arc(13.5, 15.5, 2, 0, 90).line(5.5, 17.5)
    pen.arc(5.5, 15.5, 2, 90, 180).line(3.5, 8.5)
    pen.arc(5.5, 8.5, 2, 180, 270)
    pen.close()
    pen.move(15.5, 10.5).line(20.5, 7.5).line(20.5, 16.5).line(15.5, 13.5)
    return pen


def person_add_shape():
    """Material's "person_add" in the outline style: a head and round shoulders on the left,
    a plus on the right at the height of the head."""
    pen = Pen()
    pen.circle(9.5, 8, 3.5)
    pen.move(3.5, 19).line(3.5, 17.5)
    pen.curve((3.5, 15.3), (6.5, 13.5), (9.5, 13.5))
    pen.curve((12.5, 13.5), (15.5, 15.3), (15.5, 17.5))
    pen.line(15.5, 19)
    pen.close()
    pen.move(19.5, 7.5).line(19.5, 12.5)
    pen.move(17, 10).line(22, 10)
    return pen


def logout_shape():
    """A doorway with an arrow pointing out, for signing out of a profile."""
    pen = Pen()
    pen.move(12, 3.5).line(5.5, 3.5).arc(5.5, 5.5, 2, 270, 180)
    pen.line(3.5, 18.5).arc(5.5, 18.5, 2, 180, 90).line(12, 20.5)
    pen.move(9, 12).line(20.5, 12)
    pen.move(16.5, 8).line(20.5, 12).line(16.5, 16)
    return pen


def slash(pen):
    (x0, y0), (x1, y1) = SLASH
    pen.move(x0, y0).line(x1, y1)
    return pen


# ---------------------------------------------------------------- cutting around a slash


def point(seg, t):
    if seg[0] == "L":
        p0, p1 = seg[1], seg[2]
        return (p0[0] + (p1[0] - p0[0]) * t, p0[1] + (p1[1] - p0[1]) * t)
    p0, p1, p2, p3 = seg[1:]
    u = 1 - t
    return tuple(u**3 * p0[i] + 3 * u * u * t * p1[i] + 3 * u * t * t * p2[i] + t**3 * p3[i] for i in (0, 1))


def part(seg, t0, t1):
    """The piece of a segment between t0 and t1."""
    if seg[0] == "L":
        return ("L", point(seg, t0), point(seg, t1))

    def split(pts, t):  # de Casteljau: the curve before t and after it
        a = [pts]
        while len(a[-1]) > 1:
            prev = a[-1]
            a.append([tuple(prev[i][k] + (prev[i + 1][k] - prev[i][k]) * t for k in (0, 1)) for i in range(len(prev) - 1)])
        return [row[0] for row in a], [row[-1] for row in reversed(a)]

    pts = list(seg[1:])
    _, after = split(pts, t0)
    rest = (t1 - t0) / (1 - t0) if t0 < 1 else 0
    before, _ = split(after, rest)
    return ("C", *before)


def near(p):
    """How far a point is from the slash's centre line, within the slash's length."""
    (x0, y0), (x1, y1) = SLASH
    dx, dy = x1 - x0, y1 - y0
    length = math.hypot(dx, dy)
    along = ((p[0] - x0) * dx + (p[1] - y0) * dy) / length
    if along < -CUT or along > length + CUT:
        return math.inf
    return abs((p[0] - x0) * dy - (p[1] - y0) * dx) / length


def kept_spans(seg):
    """The t ranges of a segment that stay (far enough from the slash)."""
    n = 400
    keep = [near(point(seg, i / n)) >= CUT for i in range(n + 1)]

    def edge(a, b):  # the t between a kept and a cut sample, by bisection
        ka = near(point(seg, a)) >= CUT
        for _ in range(40):
            m = (a + b) / 2
            if (near(point(seg, m)) >= CUT) == ka:
                a = m
            else:
                b = m
        return (a + b) / 2

    spans, start = [], 0.0 if keep[0] else None
    for i in range(1, n + 1):
        if keep[i] and not keep[i - 1]:
            start = edge((i - 1) / n, i / n)
        elif not keep[i] and keep[i - 1]:
            spans.append((start, edge((i - 1) / n, i / n)))
            start = None
    if start is not None:
        spans.append((start, 1.0))
    return spans


def length(run):
    total = 0.0
    for seg in run:
        pts = [point(seg, i / 32) for i in range(33)]
        total += sum(math.dist(a, b) for a, b in zip(pts, pts[1:]))
    return total


def cut(pen):
    """The pen's lines with gaps around the slash, as new subpaths."""
    out = []
    for sub in pen.subpaths:
        # A run is a list of pieces drawn without lifting the pen; a gap starts a new run.
        runs, run = [], []
        for seg in sub["segs"]:
            for t0, t1 in kept_spans(seg):
                if t0 > 0 and run:
                    runs.append(run)
                    run = []
                run.append(seg if (t0, t1) == (0.0, 1.0) else part(seg, t0, t1))
                if t1 < 1:
                    runs.append(run)
                    run = []
        if run:
            runs.append(run)
        if len(runs) == 1 and runs[0] == sub["segs"]:
            out.append(sub)  # nothing near the slash
            continue
        # A closed shape cut open: when it was not cut at its start, its last run goes on
        # into its first.
        first, last = runs[0][0], runs[-1][-1]
        if sub["closed"] and len(runs) > 1 and first[1] == sub["segs"][0][1] and last[-1] == sub["segs"][-1][-1]:
            runs[0] = runs.pop() + runs[0]
        # A stub left between the slash and a corner would read as a dot: it goes too.
        out.extend({"closed": False, "segs": r} for r in runs if length(r) >= MIN_PIECE)
    shape = Pen()
    shape.subpaths = out
    return shape


# ---------------------------------------------------------------- writing


def num(v):
    s = f"{v:.2f}".rstrip("0").rstrip(".")
    return "0" if s in ("-0", "") else s


def svg(pen):
    parts = []
    for sub in pen.subpaths:
        segs = sub["segs"]
        if not segs:
            continue
        x, y = segs[0][1]
        parts.append(f"M{num(x)} {num(y)}")
        for seg in segs:
            if seg[0] == "L":
                parts.append(f"L{num(seg[2][0])} {num(seg[2][1])}")
            else:
                parts.append("C" + " ".join(f"{num(p[0])} {num(p[1])}" for p in seg[2:]))
        if sub["closed"]:
            parts.append("Z")
    return "".join(parts)


def with_slash(shape):
    return slash(cut(shape))


def glyphs():
    return {
        "visibility": eye(Pen()),
        "visibility_off": with_slash(eye(Pen())),
        "save": floppy_shape(),
        "save_off": with_slash(floppy_shape(ring=False)),
        "delete": trash_shape(),
        "chevron_left": chevron(True),
        "chevron_right": chevron(False),
        "hide_image": with_slash(picture_shape()),
        "volume_up": volume_up_shape(),
        "volume_off": with_slash(speaker(Pen())),
        "videocam_off": with_slash(camera_shape()),
        "link": link_shape(),
        "refresh": refresh_shape(),
        "error": error_shape(),
        "person_add": person_add_shape(),
        "logout": logout_shape(),
    }


def main():
    lines = [
        "pragma Singleton",
        "import QtQuick",
        "",
        "// Generated by kit/tools/drawn_icons.py: change the shapes there and run it again.",
        "// Icons the bundled font subset has no glyphs for yet, as SVG paths on the 24 by 24",
        "// grid of Material Symbols, drawn as round strokes of `stroke` units (kit Icon).",
        "QtObject {",
        f"    readonly property real stroke: {num(STROKE)}",
        "    readonly property var paths: ({",
    ]
    items = list(glyphs().items())
    for i, (name, pen) in enumerate(items):
        comma = "," if i < len(items) - 1 else ""
        lines.append(f'        "{name}": "{svg(pen)}"{comma}')
    lines += ["    })", "}", ""]
    OUT.write_text("\n".join(lines), encoding="utf-8", newline="\n")
    print(f"wrote {OUT.name}: {', '.join(name for name, _ in items)}")


if __name__ == "__main__":
    main()
