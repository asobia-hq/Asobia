//! Outlines for the drawn cards: straight lines and cubic curves, in the card's units (a card
//! is 100 wide and 150 high).

use std::f64::consts::{FRAC_PI_2, TAU};

pub type Point = (f64, f64);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Segment {
    Move(Point),
    Line(Point),
    Curve(Point, Point, Point),
    Close,
}

/// A rectangle: left, top, width, height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub const fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { x, y, w, h }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Path(pub Vec<Segment>);

/// How far a cubic's handles stand off to follow a quarter of a circle of radius 1.
const QUARTER: f64 = 0.552_284_749_8;

/// The logo's outline, from `assets/logo/asobia-mark.svg` (a circle of nine bumps around
/// 60, 60, reaching 54.5 from there).
const CLOUD: &str = "M102.13 49.15 A12 12 0 0 1 102.13 70.85 A6 6 0 0 0 99.25 78.77 A12 12 0 0 1 85.30 95.39 A6 6 0 0 0 78.00 99.61 A12 12 0 0 1 56.63 103.38 A6 6 0 0 0 48.33 101.91 A12 12 0 0 1 29.54 91.07 A6 6 0 0 0 24.12 84.60 A12 12 0 0 1 16.70 64.22 A6 6 0 0 0 16.70 55.78 A12 12 0 0 1 24.12 35.40 A6 6 0 0 0 29.54 28.93 A12 12 0 0 1 48.33 18.09 A6 6 0 0 0 56.63 16.62 A12 12 0 0 1 78.00 20.39 A6 6 0 0 0 85.30 24.61 A12 12 0 0 1 99.25 41.23 A6 6 0 0 0 102.13 49.15 Z";
const CLOUD_RADIUS: f64 = 54.5;
/// The triangle inside it (a stroke 11 wide), around its own middle.
const SPIRAL: &str = "M-26 32 L-26 -26 Q-26 -34 -17.2 -29.2 L27.2 -4.8 Q36 0 27.2 4.8 L-6 23.1 Q-13 26.9 -13 18.9 L-13 -3.9 Q-13 -11.9 -5.9 -8.1 L7 -1";

impl Path {
    /// Reads the SVG path commands the drawings use: `M L H V Q A Z`, absolute, arcs of
    /// circles only. Anything else ends the path there (the texts are ours, the tests read
    /// them all).
    pub fn svg(text: &str) -> Self {
        let mut out = Self::default();
        let spaced: String = text
            .chars()
            .flat_map(|c| {
                let pad = c.is_ascii_alphabetic();
                let c = if c == ',' { ' ' } else { c };
                [pad.then_some(' '), Some(c), pad.then_some(' ')]
            })
            .flatten()
            .collect();
        let mut tokens = spaced.split_ascii_whitespace().peekable();
        let mut at = (0.0, 0.0);
        let mut command = "";
        while let Some(&token) = tokens.peek() {
            if token.starts_with(|c: char| c.is_ascii_alphabetic()) {
                command = token;
                tokens.next();
                if command == "Z" {
                    out.0.push(Segment::Close);
                    continue;
                }
            }
            let wanted = match command {
                "M" | "L" => 2,
                "H" | "V" => 1,
                "Q" => 4,
                "A" => 7,
                _ => break,
            };
            let n: Vec<f64> = tokens
                .by_ref()
                .take(wanted)
                .map_while(|t| t.parse().ok())
                .collect();
            match (command, n.as_slice()) {
                ("M", &[x, y]) => {
                    at = (x, y);
                    out.0.push(Segment::Move(at));
                }
                ("L", &[x, y]) => at = out.line(x, y),
                ("H", &[x]) => at = out.line(x, at.1),
                ("V", &[y]) => at = out.line(at.0, y),
                ("Q", &[cx, cy, x, y]) => {
                    let near =
                        |(px, py): Point| (px + (cx - px) * 2.0 / 3.0, py + (cy - py) * 2.0 / 3.0);
                    out.0.push(Segment::Curve(near(at), near((x, y)), (x, y)));
                    at = (x, y);
                }
                ("A", &[r, _, _, large, sweep, x, y]) => {
                    out.arc(at, (x, y), r, large != 0.0, sweep != 0.0);
                    at = (x, y);
                }
                _ => break,
            }
        }
        out
    }

    fn line(&mut self, x: f64, y: f64) -> Point {
        self.0.push(Segment::Line((x, y)));
        (x, y)
    }

    /// A circle's arc, as SVG's `A` means it.
    fn arc(&mut self, from: Point, to: Point, r: f64, large: bool, sweep: bool) {
        let (dx, dy) = ((to.0 - from.0) / 2.0, (to.1 - from.1) / 2.0);
        let half = dx.hypot(dy);
        if half == 0.0 {
            return;
        }
        let r = r.max(half);
        let off = (r * r - half * half).max(0.0).sqrt() / half;
        let side = if large == sweep { -1.0 } else { 1.0 };
        let centre = (from.0 + dx - side * off * dy, from.1 + dy + side * off * dx);
        let angle = |p: Point| (p.1 - centre.1).atan2(p.0 - centre.0);
        let start = angle(from);
        let mut turn = angle(to) - start;
        if sweep && turn < 0.0 {
            turn += TAU;
        } else if !sweep && turn > 0.0 {
            turn -= TAU;
        }
        // One curve for at most a quarter.
        let parts = (turn.abs() / FRAC_PI_2).ceil().max(1.0);
        let step = turn / parts;
        let handle = 4.0 / 3.0 * (step / 4.0).tan() * r;
        let on = |a: f64| (centre.0 + r * a.cos(), centre.1 + r * a.sin());
        let mut a = start;
        for _ in 0..parts as u32 {
            let b = a + step;
            let (p, q) = (on(a), on(b));
            self.0.push(Segment::Curve(
                (p.0 - handle * a.sin(), p.1 + handle * a.cos()),
                (q.0 + handle * b.sin(), q.1 - handle * b.cos()),
                q,
            ));
            a = b;
        }
    }

    pub fn polygon(points: impl IntoIterator<Item = Point>) -> Self {
        let mut out = Self::default();
        for p in points {
            out.0.push(if out.0.is_empty() {
                Segment::Move(p)
            } else {
                Segment::Line(p)
            });
        }
        out.0.push(Segment::Close);
        out
    }

    pub fn add_rect(&mut self, r: Rect) {
        self.0.extend([
            Segment::Move((r.x, r.y)),
            Segment::Line((r.x + r.w, r.y)),
            Segment::Line((r.x + r.w, r.y + r.h)),
            Segment::Line((r.x, r.y + r.h)),
            Segment::Close,
        ]);
    }

    pub fn round_rect(r: Rect, radius: f64) -> Self {
        let mut out = Self::default();
        let c = radius.min(r.w / 2.0).min(r.h / 2.0);
        if c <= 0.0 {
            out.add_rect(r);
            return out;
        }
        let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
        let k = c * (1.0 - QUARTER);
        out.0.extend([
            Segment::Move((x0 + c, y0)),
            Segment::Line((x1 - c, y0)),
            Segment::Curve((x1 - k, y0), (x1, y0 + k), (x1, y0 + c)),
            Segment::Line((x1, y1 - c)),
            Segment::Curve((x1, y1 - k), (x1 - k, y1), (x1 - c, y1)),
            Segment::Line((x0 + c, y1)),
            Segment::Curve((x0 + k, y1), (x0, y1 - k), (x0, y1 - c)),
            Segment::Line((x0, y0 + c)),
            Segment::Curve((x0, y0 + k), (x0 + k, y0), (x0 + c, y0)),
            Segment::Close,
        ]);
        out
    }

    pub fn circle(x: f64, y: f64, r: f64) -> Self {
        Self::round_rect(rect(x - r, y - r, 2.0 * r, 2.0 * r), r)
    }

    /// A soft star: the radius goes as a cosine, `bumps` times round, `depth` deep.
    pub fn wave((x, y): Point, r: f64, bumps: f64, depth: f64, turn: f64) -> Self {
        const STEPS: i32 = 144;
        Self::polygon((0..STEPS).map(|i| {
            let a = f64::from(i) / f64::from(STEPS) * TAU;
            let q = r * (1.0 - depth + depth * (bumps * a).cos());
            (x + q * (a + turn).cos(), y + q * (a + turn).sin())
        }))
    }

    /// The logo's cookie around a middle, the first bump up.
    pub fn cloud(x: f64, y: f64, r: f64) -> Self {
        let k = r / CLOUD_RADIUS;
        Self::svg(CLOUD).mapped(|(px, py)| (x + (py - 60.0) * k, y - (px - 60.0) * k))
    }

    /// The logo `size` hundredths large around a middle, as it is drawn: the cookie, and the
    /// triangle inside with the width of its stroke.
    pub fn logo(x: f64, y: f64, size: f64) -> (Self, Self, f64) {
        const TRIANGLE: f64 = 0.76;
        let k = size / 100.0;
        let cookie = Self::svg(CLOUD).mapped(|(px, py)| (x + (px - 60.0) * k, y + (py - 60.0) * k));
        let spiral = Self::svg(SPIRAL)
            .mapped(|(px, py)| (x + (2.0 + px * TRIANGLE) * k, y + (1.0 + py * TRIANGLE) * k));
        (cookie, spiral, 11.0 * TRIANGLE * k)
    }

    pub fn mapped(mut self, f: impl Fn(Point) -> Point) -> Self {
        for s in &mut self.0 {
            *s = match *s {
                Segment::Move(p) => Segment::Move(f(p)),
                Segment::Line(p) => Segment::Line(f(p)),
                Segment::Curve(a, b, p) => Segment::Curve(f(a), f(b), f(p)),
                Segment::Close => Segment::Close,
            };
        }
        self
    }

    /// Turned around a point, in radians.
    pub fn turned(self, (cx, cy): Point, angle: f64) -> Self {
        let (sin, cos) = angle.sin_cos();
        self.mapped(|(x, y)| {
            let (dx, dy) = (x - cx, y - cy);
            (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ends(path: &Path) -> Vec<Point> {
        path.0
            .iter()
            .filter_map(|s| match *s {
                Segment::Move(p) | Segment::Line(p) | Segment::Curve(_, _, p) => Some(p),
                Segment::Close => None,
            })
            .collect()
    }

    #[test]
    fn the_logo_is_read_whole_and_stays_in_its_circle() {
        let cloud = Path::svg(CLOUD);
        assert_eq!(cloud.0.last(), Some(&Segment::Close));
        // 18 arcs: nine bumps, nine valleys.
        assert!(cloud.0.len() >= 20, "{}", cloud.0.len());
        for (x, y) in ends(&cloud) {
            let r = (x - 60.0).hypot(y - 60.0);
            assert!((38.0..=CLOUD_RADIUS + 0.1).contains(&r), "{x} {y}: {r}");
        }
        // M, 4 lines, 4 rounded corners.
        assert_eq!(Path::svg(SPIRAL).0.len(), 10);
        // The first bump (to the right) points up in the cookie that stands.
        let top = ends(&Path::cloud(0.0, 0.0, 10.0))
            .into_iter()
            .map(|(_, y)| y)
            .fold(0.0, f64::min);
        assert!(top < -7.0, "{top}");
    }

    #[test]
    fn arcs_end_where_they_say_and_keep_their_radius() {
        // A half circle over the top: sweep 1 goes clockwise on a screen.
        let path = Path::svg("M0 0A5 5 0 0 1 10 0");
        let points = ends(&path);
        let last = points[points.len() - 1];
        assert!((last.0 - 10.0).abs() < 1e-9 && last.1.abs() < 1e-9);
        assert!(points.iter().all(|&(x, y)| {
            let r = (x - 5.0).hypot(y);
            (r - 5.0).abs() < 1e-9 && y <= 1e-9
        }));
    }

    #[test]
    fn unknown_commands_end_the_path() {
        assert_eq!(Path::svg("M1 2 L3 4 X5 6 L7 8").0.len(), 2);
        assert_eq!(Path::svg("M1 2 L3").0.len(), 1);
        assert!(Path::svg("").0.is_empty());
    }
}
