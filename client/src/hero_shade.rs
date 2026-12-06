//! The spot under the game page's logo and buttons (`qml/pages/Game.qml`, drawn by
//! `kit/shaders/herofade.frag`), and the logo's own size.
//!
//! The spot is the art itself, blurred, in a soft ellipse, and a veil over it (the author's
//! pick, 25.11.2026: just under the logo, the buttons and the meta line, not half the screen; a
//! rounded box with a short edge read as a grey box on light art, so its edge is long, as in the
//! concept). Since 06.12.2026 the ellipse is centred on the hero's leading bottom corner and
//! reaches just past them, a shade the art falls into there: centred on them, it floated on
//! light art as a dark blot (the design review). The page gives its geometry ([`Query::spot`]);
//! the mask is the same either way. Two numbers set it:
//!
//! - **blur**, from how busy the art is there ([`busyness`]): only art crowded with small,
//!   sharp details (a battle painting, a town) gets blurred. Most art, a beautiful painted
//!   cover included, is left exactly as it is (the author: the blur must not be always on);
//! - **veil**, from contrast ([`veil`]): as dark as the page's own text on the art needs to
//!   stand [`TEXT_CONTRAST`] to 1 (WCAG, small text), through the veil and the page's bottom
//!   fade, with [`ALLOWED_FAILING`] of the pixels allowed to fall short (a spark, a star). The
//!   blur is not counted: it only helps.
//!
//! The art is the hero decoded small ([`HERO_SAMPLE_SIDE`] wide), on the details thread. Without
//! it (not loaded, a trailer over it) every pixel is taken as the worst it could be.
//!
//! The logo: store logos come with transparent margins of any size, so the window cuts them
//! off ([`logo`]) before it sizes the logo by area (Game.qml). And a logo can be lost on its
//! art in a way no blur helps: a black logo on a dark art (the author's example, 25.11.2026).
//! Then it gets a halo of the other brightness ([`logo_halo`]): light behind a dark logo, dark
//! behind a light one.

/// The contrast most of a logo has with the art right behind it (its 75th percentile, so the
/// letters count and a dark fill around them does not) under which the halo starts, and under
/// which it is full. Measured (25.11.2026): a black logo on a dark art 1.17, every other logo
/// looked at 4.3 or more (a dark emblem with silver letters 4.30).
pub const LOGO_LOST_FROM: f64 = 2.5;
pub const LOGO_LOST_TO: f64 = 1.5;

/// A logo pixel counts for the halo from this alpha on (of 255): its body, not its soft edge.
const LOGO_BODY_ALPHA: u8 = 128;

use material_colors::color::Argb;

use crate::cover_seed::{self, Sample, SeedError};

/// The contrast the text must have against the art behind it (WCAG AA, small text).
pub const TEXT_CONTRAST: f64 = 4.5;

/// The share of pixels behind the text allowed to fall short.
pub const ALLOWED_FAILING: f64 = 0.05;

/// The hero is decoded at most this many pixels wide and high: Steam's 1920 by 620 becomes
/// 256 by 83, a pixel of the sample about 7 of the page at 1600 px.
pub const HERO_SAMPLE_SIDE: i32 = 256;

/// The logo is decoded at most this many pixels wide and high to find its margins.
pub const LOGO_SAMPLE_SIDE: i32 = 512;

/// A pixel of the logo counts as drawn from this alpha on (of 255): faint glows and shadows
/// that fade into nothing are left in the margin.
const LOGO_ALPHA: u8 = 24;

/// The hero is also decoded at up to this size for [`busyness`], which looks at fine detail
/// (a Steam hero is 1920 wide: its own size).
pub const HERO_DETAIL_SIDE: i32 = 2048;

/// A step in luminance between neighbouring pixels (right plus below) from which it counts as
/// a sharp detail.
const DETAIL_STEP: f64 = 0.06;

/// The share of sharp-detail pixels behind the logo and buttons at which the blur starts, and
/// at which it is full. Measured on a 938-art library (25.11.2026, art at its own size): the
/// median art has 0.036, a quarter more than 0.106, a tenth more than 0.212; a crowded battle
/// painting the author called mush 0.206, a calm painted cover he called beautiful 0.037. So
/// about one art in eight gets any blur.
pub const BUSY_FROM: f64 = 0.12;
pub const BUSY_TO: f64 = 0.20;

/// Where the text stands and how the spot and the bottom fade lie, all on the art in its own
/// coordinates (0..1 of its width and height, as the picture is cropped to fill the hero).
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    /// The text's box: left, top, right, bottom.
    pub region: [f64; 4],
    /// The spot's core, an ellipse: centre x, centre y, half width, half height.
    pub spot: [f64; 4],
    /// Where the spot's soft edge ends, in the core's radii (1.7: seven tenths of a radius
    /// beyond it).
    pub spot_edge: f64,
    /// The bottom fade's coordinate (0..1 of its height) at the box's top and bottom edges.
    pub bottom: [f64; 2],
    /// Where the bottom fade starts and where it is full (0..1 of its height); past 1 for
    /// none.
    pub bottom_curve: [f64; 2],
    /// The text's colour.
    pub text: Argb,
    /// The veil's colour.
    pub veil: Argb,
    /// The bottom fade's colour (the page's).
    pub fade: Argb,
}

/// The hero at `url`, by the cover's rules: only a `file:` URL the window made, read with a
/// size cap, its size checked before decoding (`cover_seed.rs`).
/// Read once, decoded twice: small for [`veil`], at (up to) its own size for [`busyness`].
pub fn samples(url: &str) -> Result<(Sample, Sample), SeedError> {
    let bytes = read(url)?;
    Ok((
        cover_seed::decode_at(&bytes, HERO_SAMPLE_SIDE)?,
        cover_seed::decode_at(&bytes, HERO_DETAIL_SIDE)?,
    ))
}

fn read(url: &str) -> Result<Vec<u8>, SeedError> {
    let path = cover_seed::cover_path(url).ok_or(SeedError::NotLocal)?;
    cover_seed::read_capped(&path)
}

/// The query from what QML passes (`Backend::hero_shade`): `geometry` is the text's box (4),
/// the spot's core (4), where its soft edge ends (1), the bottom fade's coordinates at the text
/// box's edges (2) and its curve (2). `None` when malformed.
pub fn query_from(geometry: &[f64], text: Argb, veil: Argb, fade: Argb) -> Option<Query> {
    if geometry.len() != 13 || geometry.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let g = geometry;
    if g[6] <= 0.0 || g[7] <= 0.0 {
        return None;
    }
    Some(Query {
        region: [g[0], g[1], g[2], g[3]],
        spot: [g[4], g[5], g[6], g[7]],
        spot_edge: g[8].max(1.0 + 1e-3),
        bottom: [g[9], g[10]],
        bottom_curve: [g[11], g[12]],
        text,
        veil,
        fade,
    })
}

/// How dark the spot's veil must be, 0..1, for this art (`None`: unknown, the worst case).
pub fn veil(art: Option<&Sample>, q: &Query) -> f64 {
    let [x0, y0, x1, y1] = q.region;
    if !(x0 < x1 && y0 < y1) {
        return 1.0;
    }
    let mut needs = Vec::new();
    let mut at = |nx: f64, ny: f64, colours: &[[f64; 3]]| {
        let fy = ((ny - y0) / (y1 - y0)).clamp(0.0, 1.0);
        let v = lerp(q.bottom[0], q.bottom[1], fy);
        let b = smoothstep(q.bottom_curve[0], q.bottom_curve[1], v);
        let m = spot_mask(q, nx, ny);
        // Several colours at one point (unknown art): the worst of them is that point's need.
        let need = colours
            .iter()
            .map(|colour| veil_for(*colour, m, b, q))
            .fold(0.0, f64::max);
        needs.push(need);
    };
    match art.filter(|s| s.width > 0 && s.height > 0) {
        Some(art) => {
            for_pixels_in(art, q.region, |nx, ny, p| at(nx, ny, &[rgb(p)]));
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
                    at(lerp(x0, x1, fx), lerp(y0, y1, fy), &[[0.0; 3], [1.0; 3]]);
                }
            }
        }
    }
    percentile(&mut needs, 1.0 - ALLOWED_FAILING)
}

/// How busy the art is in `region` (its own coordinates), 0 (calm) to 1 (as busy as it
/// gets): the share of its pixels with a sharp step to a neighbour ([`DETAIL_STEP`]), between
/// [`BUSY_FROM`] and [`BUSY_TO`]. Meant for the art at its own size ([`HERO_DETAIL_SIDE`]):
/// smaller, the details blur away. `None` for no art: the caller picks.
pub fn busyness(art: Option<&Sample>, region: [f64; 4]) -> Option<f64> {
    let art = art.filter(|s| s.width > 1 && s.height > 1)?;
    let w = usize::try_from(art.width).ok()?;
    let lum = |i: usize| art.pixels.get(i).map_or(0.0, |p| luminance(rgb(*p)));
    let ((x0, x1), (y0, y1)) = pixel_range(art, region);
    let (mut sharp, mut n) = (0u32, 0u32);
    // Each pixel against its right and lower neighbours (the box's last row and column look
    // just outside it).
    for y in y0..=y1.min(art.height as usize - 2) {
        for x in x0..=x1.min(w - 2) {
            let i = y * w + x;
            let step = (lum(i) - lum(i + 1)).abs() + (lum(i) - lum(i + w)).abs();
            sharp += u32::from(step > DETAIL_STEP);
            n += 1;
        }
    }
    if n == 0 {
        return None;
    }
    let raw = f64::from(sharp) / f64::from(n);
    Some(((raw - BUSY_FROM) / (BUSY_TO - BUSY_FROM)).clamp(0.0, 1.0))
}

/// The logo at `url` decoded small, with where its drawn part lies in the picture and the
/// picture's aspect: `[left, top, right, bottom, width / height]`, the box in 0..1 of the
/// picture. `None` when it cannot be read or has no drawn pixel.
pub fn logo(url: &str) -> Option<(Sample, [f64; 5])> {
    let sample = cover_seed::decode_at(&read(url).ok()?, LOGO_SAMPLE_SIDE).ok()?;
    let trim = trim_of(&sample)?;
    Some((sample, trim))
}

/// How much of a halo the logo needs where it stands on the art (`place`: its drawn part's
/// box on the art, 0..1), 0..1, and whether it is a light one (for a dark logo). `None` without
/// the art.
pub fn logo_halo(
    art: Option<&Sample>,
    logo: &Sample,
    trim: [f64; 5],
    place: [f64; 4],
) -> Option<(f64, bool)> {
    let art = art.filter(|a| a.width > 0 && a.height > 0)?;
    let (lw, lh) = (
        usize::try_from(logo.width).ok()?,
        usize::try_from(logo.height).ok()?,
    );
    let (aw, ah) = (
        usize::try_from(art.width).ok()?,
        usize::try_from(art.height).ok()?,
    );
    let (mut contrasts, mut lums) = (Vec::new(), Vec::new());
    // Every other pixel of the logo's body is plenty.
    for y in (0..lh).step_by(2) {
        for x in (0..lw).step_by(2) {
            let Some(p) = logo
                .pixels
                .get(y * lw + x)
                .filter(|p| p.alpha >= LOGO_BODY_ALPHA)
            else {
                continue;
            };
            // Where this logo pixel lands on the art.
            let fu = ((x as f64 + 0.5) / lw as f64 - trim[0]) / (trim[2] - trim[0]).max(1e-6);
            let fv = ((y as f64 + 0.5) / lh as f64 - trim[1]) / (trim[3] - trim[1]).max(1e-6);
            let nx = lerp(place[0], place[2], fu);
            let ny = lerp(place[1], place[3], fv);
            if !(0.0..1.0).contains(&nx) || !(0.0..1.0).contains(&ny) {
                continue;
            }
            // Within 0..1 times the size: a pixel of the art.
            let (ax, ay) = ((nx * aw as f64) as usize, (ny * ah as f64) as usize);
            let Some(behind) = art.pixels.get(ay * aw + ax) else {
                continue;
            };
            let l = luminance(rgb(*p));
            contrasts.push(contrast(l, luminance(rgb(*behind))));
            lums.push(l);
        }
    }
    if contrasts.is_empty() {
        return None;
    }
    let most = percentile(&mut contrasts, 0.75);
    let light = percentile(&mut lums, 0.5) < 0.4;
    let need = ((LOGO_LOST_FROM - most) / (LOGO_LOST_FROM - LOGO_LOST_TO)).clamp(0.0, 1.0);
    Some((need, light))
}

fn trim_of(sample: &Sample) -> Option<[f64; 5]> {
    let (w, h) = (
        usize::try_from(sample.width).ok()?,
        usize::try_from(sample.height).ok()?,
    );
    if w == 0 || h == 0 {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (i, p) in sample.pixels.iter().enumerate().take(w * h) {
        if p.alpha >= LOGO_ALPHA {
            let (x, y) = (i % w, i / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (wf, hf) = (w as f64, h as f64);
    Some([
        x0 as f64 / wf,
        y0 as f64 / hf,
        x1 as f64 / wf,
        y1 as f64 / hf,
        wf / hf,
    ])
}

/// Calls `f` with the centre (0..1) and colour of every sample pixel whose centre lies in the
/// box, or of the one nearest to it when none does.
fn for_pixels_in(art: &Sample, region: [f64; 4], mut f: impl FnMut(f64, f64, Argb)) {
    let ((x0, x1), (y0, y1)) = pixel_range(art, region);
    let (w, h) = (f64::from(art.width), f64::from(art.height));
    let stride = usize::try_from(art.width).unwrap_or(0);
    for y in y0..=y1 {
        for x in x0..=x1 {
            if let Some(p) = art.pixels.get(y * stride + x).filter(|p| p.alpha > 0) {
                f((x as f64 + 0.5) / w, (y as f64 + 0.5) / h, *p);
            }
        }
    }
}

/// The columns and rows (inclusive) of the sample pixels whose centres lie in the box, at
/// least the one nearest to it.
fn pixel_range(art: &Sample, region: [f64; 4]) -> ((usize, usize), (usize, usize)) {
    let [x0, y0, x1, y1] = region;
    let axis = |a: f64, b: f64, n: i32| {
        let n = f64::from(n.max(1));
        let first = (a * n - 0.5).ceil().clamp(0.0, n - 1.0);
        let last = (b * n - 0.5).floor().clamp(0.0, n - 1.0).max(first);
        // Whole numbers within 0..n.
        (first as usize, last as usize)
    };
    (axis(x0, x1, art.width), axis(y0, y1, art.height))
}

/// The spot's coverage at a point of the art: full in its core ellipse, thinning to nothing by
/// [`Query::spot_edge`] of its radii (the shader's curve: the distance in radii, then a
/// smoothstep).
pub fn spot_mask(q: &Query, nx: f64, ny: f64) -> f64 {
    let [cx, cy, hx, hy] = q.spot;
    if hx <= 0.0 || hy <= 0.0 {
        return 0.0;
    }
    let r = ((nx - cx) / hx).hypot((ny - cy) / hy);
    1.0 - smoothstep(1.0, q.spot_edge, r)
}

/// The veil one pixel of art `colour` needs where the spot covers `m` of it and the bottom
/// fade's alpha is `b`.
fn veil_for(colour: [f64; 3], m: f64, b: f64, q: &Query) -> f64 {
    let text = luminance(rgb(q.text));
    let (veil, fade) = (rgb(q.veil), rgb(q.fade));
    // Through the veil (alpha a), then the bottom fade (b), as the shader stacks them.
    let seen = |a: f64| luminance(mix(mix(colour, veil, a), fade, b));
    // As good as on the veil itself, when even that is below the mark.
    let target = TEXT_CONTRAST.min(contrast(text, seen(1.0)) - 1e-6);
    let reads = |a: f64| contrast(text, seen(a)) >= target;
    if reads(0.0) {
        return 0.0;
    }
    let (mut lo, mut needed) = (0.0, 1.0);
    for _ in 0..16 {
        let mid = (lo + needed) / 2.0;
        if reads(mid) {
            needed = mid;
        } else {
            lo = mid;
        }
    }
    if m <= f64::EPSILON {
        return 1.0; // the spot does not reach this pixel: as dark as it gets
    }
    (needed / m).clamp(0.0, 1.0)
}

/// GLSL's smoothstep, as the shader computes the bottom fade and the spot's rim.
pub fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    if edge1 <= edge0 {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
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
    /// The dark theme's page, near enough.
    const DARK_PAGE: Argb = Argb::new(255, 15, 17, 22);

    /// White text, a dark veil and page; the spot well around the box; the bottom fade as the
    /// dark theme has it, or none.
    fn query(bottom_fade: bool) -> Query {
        Query {
            region: [0.05, 0.6, 0.35, 0.8],
            spot: [0.2, 0.7, 0.2, 0.15],
            spot_edge: 1.5,
            bottom: [0.55, 0.75],
            bottom_curve: if bottom_fade { [0.5, 0.97] } else { [2.0, 3.0] },
            text: WHITE,
            veil: DARK_PAGE,
            fade: DARK_PAGE,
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
    fn dark_art_needs_no_veil_and_light_art_does() {
        assert!(veil(Some(&flat(BLACK)), &query(false)) < 0.01);
        assert!(veil(Some(&flat(WHITE)), &query(false)) > 0.5);
    }

    #[test]
    fn unknown_art_takes_the_worst_case() {
        let worst = veil(None, &query(false));
        let white = veil(Some(&flat(WHITE)), &query(false));
        assert!(worst >= white - 1e-9, "{worst} < {white}");
    }

    #[test]
    fn the_bottom_fade_alone_can_be_enough() {
        let mut q = query(true);
        q.bottom = [0.96, 1.0];
        assert!(veil(Some(&flat(WHITE)), &q) < 0.01);
    }

    #[test]
    fn the_veil_found_gives_the_contrast() {
        let q = query(false);
        let grey = Argb::new(255, 160, 160, 160);
        let k = veil(Some(&flat(grey)), &q);
        assert!(k > 0.0 && k < 1.0, "{k}");
        // The box's middle reads.
        let (nx, ny) = (0.2, 0.7);
        let m = spot_mask(&q, nx, ny);
        let seen = luminance(mix(rgb(grey), rgb(DARK_PAGE), k * m));
        assert!(contrast(luminance(rgb(WHITE)), seen) >= TEXT_CONTRAST - 1e-3);
    }

    #[test]
    fn a_few_bright_specks_do_not_darken_the_veil() {
        let mut art = flat(BLACK);
        for p in art.pixels.iter_mut().step_by(50) {
            *p = WHITE; // 2 %
        }
        assert!(veil(Some(&art), &query(false)) < 0.01);
    }

    #[test]
    fn busyness_tells_a_crowd_from_a_sky() {
        let region = [0.0, 0.0, 1.0, 1.0];
        let calm = flat(Argb::new(255, 40, 60, 90));
        assert_eq!(busyness(Some(&calm), region), Some(0.0));
        // Every other pixel white, like a checkerboard: every pixel has a sharp step.
        let mut crowd = flat(BLACK);
        for (i, p) in crowd.pixels.iter_mut().enumerate() {
            if (i % 64 + i / 64) % 2 == 0 {
                *p = WHITE;
            }
        }
        assert_eq!(busyness(Some(&crowd), region), Some(1.0));
        assert_eq!(busyness(None, region), None);
    }

    #[test]
    fn the_logo_trim_finds_the_drawn_part() {
        // 10 by 4, drawn in columns 2..7 and rows 1..3.
        let mut s = Sample {
            pixels: vec![Argb::new(0, 0, 0, 0); 40],
            width: 10,
            height: 4,
        };
        for y in 1..3 {
            for x in 2..7 {
                s.pixels[y * 10 + x] = WHITE;
            }
        }
        // A faint glow in the corner stays in the margin.
        s.pixels[0] = Argb::new(10, 255, 255, 255);
        assert_eq!(trim_of(&s), Some([0.2, 0.25, 0.7, 0.75, 2.5]));
        s.pixels.iter_mut().for_each(|p| *p = Argb::new(0, 0, 0, 0));
        assert_eq!(trim_of(&s), None);
    }

    /// A 20 by 10 logo, drawn in its middle 10 by 6 in `colour`.
    fn logo_of(colour: Argb) -> (Sample, [f64; 5]) {
        let mut s = Sample {
            pixels: vec![Argb::new(0, 0, 0, 0); 200],
            width: 20,
            height: 10,
        };
        for y in 2..8 {
            for x in 5..15 {
                s.pixels[y * 20 + x] = colour;
            }
        }
        let trim = trim_of(&s).unwrap_or([0.0, 0.0, 1.0, 1.0, 2.0]);
        (s, trim)
    }

    #[test]
    fn a_black_logo_on_dark_art_gets_a_light_halo_and_others_none() {
        let place = [0.1, 0.5, 0.4, 0.8];
        let (black, trim) = logo_of(BLACK);
        let dark = flat(Argb::new(255, 12, 12, 14));
        assert_eq!(
            logo_halo(Some(&dark), &black, trim, place),
            Some((1.0, true))
        );
        // The same black logo on a light art reads: no halo.
        let (need, _) = logo_halo(Some(&flat(WHITE)), &black, trim, place).unwrap_or((1.0, false));
        assert!(need < 0.01);
        // A white logo lost on white art: a dark halo.
        let (white, trim) = logo_of(WHITE);
        assert_eq!(
            logo_halo(Some(&flat(WHITE)), &white, trim, place),
            Some((1.0, false))
        );
        assert_eq!(logo_halo(None, &white, trim, place), None);
    }

    #[test]
    fn dark_text_on_light_art_needs_no_veil_and_white_text_does() {
        // The light theme's island picks the text's colour by the art (Game.qml): on snow, dark
        // text with a light veil instead of white text under a grey one.
        let snow = flat(Argb::new(255, 230, 236, 238));
        let mut dark = query(false);
        dark.text = Argb::new(255, 40, 42, 46);
        dark.veil = WHITE;
        assert_eq!(veil(Some(&snow), &dark), 0.0);
        assert!(veil(Some(&snow), &query(false)) > 0.5);
    }

    #[test]
    fn spot_is_full_in_its_core_and_nothing_past_its_edge() {
        let q = query(false);
        assert!((spot_mask(&q, 0.2, 0.7) - 1.0).abs() < 1e-9);
        // On the core's rim (one radius right, then up): still full.
        assert!((spot_mask(&q, 0.4, 0.7) - 1.0).abs() < 1e-9);
        assert!((spot_mask(&q, 0.2, 0.55) - 1.0).abs() < 1e-9);
        // Half way through the edge (1.25 radii of 1 to 1.5): half.
        assert!((spot_mask(&q, 0.45, 0.7) - 0.5).abs() < 1e-6);
        assert!(spot_mask(&q, 0.5, 0.7).abs() < 1e-9);
        assert!(spot_mask(&q, 0.9, 0.7).abs() < 1e-9);
    }

    #[test]
    fn contrast_is_wcags() {
        let (w, b) = (luminance([1.0; 3]), luminance([0.0; 3]));
        assert!((contrast(w, b) - 21.0).abs() < 1e-9);
    }
}
