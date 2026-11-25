//! How strong the game page's left fade has to be (`qml/pages/Game.qml`, the hero's fades).
//!
//! The page's own text stands on the art at the left: the meta line, and the game's name when
//! it has no logo. The fade turns the art there towards the page's colour. It used to be as
//! strong as a white field of snow needs, on every art; now it is as strong as this art needs
//! for that text to read, and no stronger (the author, 25.11.2026). On a dark art in the dark
//! theme (or a light one in the light theme) it nearly vanishes.
//!
//! The rule: every pixel of the art behind the text, seen through both fades (the left one,
//! scaled by the strength asked for here, and the bottom one, fixed), must stand
//! [`TEXT_CONTRAST`] to 1 against the text's colour (WCAG's contrast ratio, as for small text),
//! or as much as the page's own colour does when that is less (a quieter text colour).
//! A few pixels may fail (a spark, a star: [`ALLOWED_FAILING`]): the strength is the one that
//! [`1 - ALLOWED_FAILING`] of them need.
//!
//! The art is the hero decoded small ([`HERO_SAMPLE_SIDE`] wide), on the details thread. Without
//! it (no hero yet, a trailer playing over it, the blurred cover in its place) every pixel is
//! taken as the worst it could be: black and white both.
//!
//! The fades are drawn by `kit/shaders/herofade.frag`; the bottom fade's curve there and here
//! is the same smoothstep ([`smoothstep`]), and the left one's stops come from QML to both.

use material_colors::color::Argb;

use crate::cover_seed::{self, Sample, SeedError};

/// The contrast the text must have against the art behind it (WCAG AA, small text).
pub const TEXT_CONTRAST: f64 = 4.5;

/// The share of pixels behind the text allowed to fall short.
pub const ALLOWED_FAILING: f64 = 0.05;

/// The hero is decoded at most this many pixels wide and high: Steam's 1920 by 620 becomes
/// 256 by 83, a pixel of the sample about 7 of the page at 1600 px.
pub const HERO_SAMPLE_SIDE: i32 = 256;

/// Where the text stands, and how the fades lie there.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    /// The text's box on the art, in the art's own coordinates (0..1 of its width and height,
    /// as the picture is cropped to fill the hero): left, top, right, bottom.
    pub region: [f64; 4],
    /// The left fade's coordinate (0..1 of its width) at the box's left and right edges.
    pub left: [f64; 2],
    /// The bottom fade's coordinate (0..1 of its height) at the box's top and bottom edges.
    pub bottom: [f64; 2],
    /// Where the bottom fade starts and where it is full (0..1 of its height).
    pub bottom_curve: [f64; 2],
    /// The left fade's stops: (position 0..1, alpha), in order.
    pub left_stops: Vec<(f64, f64)>,
    /// The text's colour.
    pub text: Argb,
    /// The fades' colour (the page's).
    pub fade: Argb,
}

/// The hero at `url` decoded small, by the cover's rules: only a `file:` URL the window made,
/// read with a size cap, its size checked before decoding (`cover_seed.rs`).
pub fn sample(url: &str) -> Result<Sample, SeedError> {
    let path = cover_seed::cover_path(url).ok_or(SeedError::NotLocal)?;
    let bytes = cover_seed::read_capped(&path)?;
    cover_seed::decode_at(&bytes, HERO_SAMPLE_SIDE)
}

/// The query from what QML passes (`Backend::hero_shade`): `geometry` is the box (4), the left
/// fade's coordinates at its edges (2), the bottom fade's (2) and the bottom fade's curve (2);
/// `stops` the left fade's stops as position, alpha pairs. `None` when either is malformed.
pub fn query_from(geometry: &[f64], stops: &[f64], text: Argb, fade: Argb) -> Option<Query> {
    if geometry.len() != 10 || stops.is_empty() || !stops.len().is_multiple_of(2) {
        return None;
    }
    if geometry.iter().chain(stops).any(|v| !v.is_finite()) {
        return None;
    }
    let g = geometry;
    Some(Query {
        region: [g[0], g[1], g[2], g[3]],
        left: [g[4], g[5]],
        bottom: [g[6], g[7]],
        bottom_curve: [g[8], g[9]],
        left_stops: stops.chunks(2).map(|c| (c[0], c[1])).collect(),
        text,
        fade,
    })
}

/// How strong the left fade must be, 0..1, for this art (`None`: unknown, the worst case).
pub fn strength(art: Option<&Sample>, q: &Query) -> f64 {
    let [x0, y0, x1, y1] = q.region;
    if !(x0 < x1 && y0 < y1) || q.left_stops.is_empty() {
        return 1.0;
    }
    let mut needs = Vec::new();
    let mut at = |fx: f64, fy: f64, colours: &[[f64; 3]]| {
        let u = lerp(q.left[0], q.left[1], fx);
        let v = lerp(q.bottom[0], q.bottom[1], fy);
        let g = profile(&q.left_stops, u);
        let b = smoothstep(q.bottom_curve[0], q.bottom_curve[1], v);
        // Several colours at one point (unknown art): the worst of them is that point's need.
        let need = colours
            .iter()
            .map(|colour| strength_for(*colour, g, b, q))
            .fold(0.0, f64::max);
        needs.push(need);
    };
    match art.filter(|s| s.width > 0 && s.height > 0) {
        Some(art) => {
            let (w, h) = (f64::from(art.width), f64::from(art.height));
            // The sample's pixels whose centres fall in the box (at least one).
            let first = |a: f64, n: f64| ((a * n - 0.5).ceil().max(0.0)).min(n - 1.0);
            let last = |b: f64, n: f64| ((b * n - 0.5).floor().min(n - 1.0)).max(0.0);
            let (px0, px1) = (first(x0, w), last(x1, w).max(first(x0, w)));
            let (py0, py1) = (first(y0, h), last(y1, h).max(first(y0, h)));
            let mut py = py0;
            while py <= py1 {
                let mut px = px0;
                while px <= px1 {
                    // px and py are whole numbers within the sample.
                    let i = py as usize * art.width as usize + px as usize;
                    if let Some(p) = art.pixels.get(i).filter(|p| p.alpha > 0) {
                        let fx = (((px + 0.5) / w - x0) / (x1 - x0)).clamp(0.0, 1.0);
                        let fy = (((py + 0.5) / h - y0) / (y1 - y0)).clamp(0.0, 1.0);
                        at(fx, fy, &[rgb(*p)]);
                    }
                    px += 1.0;
                }
                py += 1.0;
            }
        }
        None => {
            // Unknown art: black and white at a grid of points over the box.
            const STEPS: u32 = 8;
            for j in 0..=STEPS {
                for i in 0..=STEPS {
                    let (fx, fy) = (
                        f64::from(i) / f64::from(STEPS),
                        f64::from(j) / f64::from(STEPS),
                    );
                    at(fx, fy, &[[0.0; 3], [1.0; 3]]);
                }
            }
        }
    }
    percentile(&mut needs, 1.0 - ALLOWED_FAILING)
}

/// The strength one pixel of art `colour` needs where the left fade's profile is `g` and the
/// bottom fade's alpha `b`.
fn strength_for(colour: [f64; 3], g: f64, b: f64, q: &Query) -> f64 {
    let text = luminance(rgb(q.text));
    let fade = rgb(q.fade);
    // The least alpha of the fade's colour over this pixel that gives the text its contrast
    // (blending as the GPU does, on the colour values).
    // As good as on the page itself, when even that is below the mark (a quieter text colour).
    let target = TEXT_CONTRAST.min(contrast(text, luminance(fade)) - 1e-6);
    let reads = |a: f64| contrast(text, luminance(mix(colour, fade, a))) >= target;
    let needed = if reads(0.0) {
        0.0
    } else if !reads(1.0) {
        1.0 // not reachable at all (a page colour no text reads on): as strong as it gets
    } else {
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..16 {
            let mid = (lo + hi) / 2.0;
            if reads(mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    };
    // Both fades together: 1 - (1 - k g)(1 - b) >= needed.
    if b >= needed {
        return 0.0;
    }
    let from_left = 1.0 - (1.0 - needed) / (1.0 - b);
    if g <= f64::EPSILON {
        return 1.0;
    }
    (from_left / g).clamp(0.0, 1.0)
}

/// The left fade's alpha at `u` (0..1 of its width): linear between the stops, nothing past
/// its right edge.
pub fn profile(stops: &[(f64, f64)], u: f64) -> f64 {
    let Some(&(first_pos, first_alpha)) = stops.first() else {
        return 0.0;
    };
    if !(0.0..=1.0).contains(&u) {
        return 0.0;
    }
    if u <= first_pos {
        return first_alpha;
    }
    for pair in stops.windows(2) {
        let ((p0, a0), (p1, a1)) = (pair[0], pair[1]);
        if u <= p1 {
            let t = if p1 > p0 { (u - p0) / (p1 - p0) } else { 1.0 };
            return lerp(a0, a1, t);
        }
    }
    stops.last().map_or(0.0, |s| s.1)
}

/// GLSL's smoothstep, as the shader computes the bottom fade.
pub fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// WCAG's relative luminance of a colour (components 0..1, sRGB).
pub fn luminance(c: [f64; 3]) -> f64 {
    let lin = |v: f64| {
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// WCAG's contrast ratio of two luminances.
pub fn contrast(a: f64, b: f64) -> f64 {
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

fn rgb(c: Argb) -> [f64; 3] {
    [
        f64::from(c.red) / 255.0,
        f64::from(c.green) / 255.0,
        f64::from(c.blue) / 255.0,
    ]
}

fn mix(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
    ]
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// The value at quantile `q` (0..1) of `values`; 1 (the safe end) for none.
fn percentile(values: &mut [f64], q: f64) -> f64 {
    if values.is_empty() {
        return 1.0;
    }
    values.sort_by(f64::total_cmp);
    let i = ((values.len() - 1) as f64 * q).round() as usize;
    values[i.min(values.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Argb = Argb::new(255, 255, 255, 255);
    const BLACK: Argb = Argb::new(255, 0, 0, 0);
    /// The dark theme's page and text, near enough.
    const DARK_PAGE: Argb = Argb::new(255, 15, 17, 22);
    const LIGHT_PAGE: Argb = Argb::new(255, 255, 248, 245);

    fn query(text: Argb, fade: Argb) -> Query {
        Query {
            region: [0.05, 0.6, 0.4, 0.8],
            left: [0.1, 0.7],
            bottom: [0.55, 0.75],
            bottom_curve: [0.5, 0.97],
            left_stops: vec![(0.0, 0.97), (0.43, 0.9), (0.77, 0.35), (1.0, 0.0)],
            text,
            fade,
        }
    }

    fn flat(colour: Argb) -> Sample {
        Sample {
            pixels: vec![colour; 64 * 20],
            width: 64,
            height: 20,
        }
    }

    #[test]
    fn dark_art_needs_no_fade_for_light_text_and_a_full_one_for_dark_text() {
        let art = flat(BLACK);
        assert!(strength(Some(&art), &query(WHITE, DARK_PAGE)) < 0.01);
        assert!(strength(Some(&art), &query(BLACK, LIGHT_PAGE)) > 0.5);
    }

    #[test]
    fn light_art_is_the_other_way_round() {
        let art = flat(WHITE);
        assert!(strength(Some(&art), &query(BLACK, LIGHT_PAGE)) < 0.01);
        assert!(strength(Some(&art), &query(WHITE, DARK_PAGE)) > 0.5);
    }

    #[test]
    fn unknown_art_takes_the_worst_case() {
        let worst = strength(None, &query(WHITE, DARK_PAGE));
        let white = strength(Some(&flat(WHITE)), &query(WHITE, DARK_PAGE));
        assert!(worst >= white - 1e-9, "{worst} < {white}");
    }

    #[test]
    fn the_bottom_fade_alone_can_be_enough() {
        // The box lies where the bottom fade is all but full: nothing left for the left one.
        let mut q = query(WHITE, DARK_PAGE);
        q.bottom = [0.96, 1.0];
        assert!(strength(Some(&flat(WHITE)), &q) < 0.01);
    }

    #[test]
    fn the_strength_found_gives_the_contrast() {
        // Mid grey art behind white text: with the strength found, the box's middle reads, and
        // its worst corner (least of both fades: right edge, top) may be among the few allowed
        // to fall short, but needs more than was found only there.
        let q = query(WHITE, DARK_PAGE);
        let grey = Argb::new(255, 140, 140, 140);
        let k = strength(Some(&flat(grey)), &q);
        assert!(k > 0.0 && k < 1.0, "{k}");
        let seen_at = |fx: f64, fy: f64| {
            let g = profile(&q.left_stops, lerp(q.left[0], q.left[1], fx));
            let b = smoothstep(
                q.bottom_curve[0],
                q.bottom_curve[1],
                lerp(q.bottom[0], q.bottom[1], fy),
            );
            let a = 1.0 - (1.0 - k * g) * (1.0 - b);
            contrast(
                luminance(rgb(WHITE)),
                luminance(mix(rgb(grey), rgb(DARK_PAGE), a)),
            )
        };
        assert!(
            seen_at(0.5, 0.5) >= TEXT_CONTRAST - 1e-3,
            "{}",
            seen_at(0.5, 0.5)
        );
        let g = profile(&q.left_stops, q.left[1]);
        let b = smoothstep(q.bottom_curve[0], q.bottom_curve[1], q.bottom[0]);
        assert!(strength_for(rgb(grey), g, b, &q) >= k);
    }

    #[test]
    fn a_few_bright_specks_do_not_light_the_fade() {
        let mut art = flat(BLACK);
        for p in art.pixels.iter_mut().step_by(50) {
            *p = WHITE; // 2 %
        }
        assert!(strength(Some(&art), &query(WHITE, DARK_PAGE)) < 0.01);
    }

    #[test]
    fn profile_follows_the_stops_and_stops_at_the_edge() {
        let stops = [(0.0, 1.0), (0.5, 0.5), (1.0, 0.0)];
        assert!((profile(&stops, 0.25) - 0.75).abs() < 1e-9);
        assert!((profile(&stops, 1.0)).abs() < 1e-9);
        assert!(profile(&stops, 1.2).abs() < 1e-9);
        assert!(profile(&stops, -0.1).abs() < 1e-9);
    }

    #[test]
    fn a_quiet_text_colour_asks_only_for_what_the_page_gives() {
        // Grey text that reads 3:1 on the page: dark art like the page needs no fade.
        let grey = Argb::new(255, 120, 120, 125);
        assert!(contrast(luminance(rgb(grey)), luminance(rgb(DARK_PAGE))) < TEXT_CONTRAST);
        assert!(strength(Some(&flat(DARK_PAGE)), &query(grey, DARK_PAGE)) < 0.01);
    }

    #[test]
    fn contrast_is_wcags() {
        let (w, b) = (luminance([1.0; 3]), luminance([0.0; 3]));
        assert!((contrast(w, b) - 21.0).abs() < 1e-9);
        assert!((contrast(b, w) - 21.0).abs() < 1e-9);
    }
}
