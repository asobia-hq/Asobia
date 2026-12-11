//! The drawn cards as Qt sees them: an image provider (`cpp/card_painter.cpp`) asks for a key
//! on Qt's loading thread, [`asobia_card_draw`] finds the card and draws it with the calls
//! below.

use std::ffi::{c_char, c_int, c_void};
use std::pin::Pin;

use cxx_qt_lib::QQmlApplicationEngine;

use super::palette::Ink;
use super::path::{Path, Point, Rect, Segment};
use super::scene::{self, Held, Paint, TextBlock};
use super::{Art, spec_of};
use crate::cover_seed;

unsafe extern "C" {
    fn asobia_card_install(engine: *mut c_void);
    fn asobia_card_fill(p: *mut c_void, path: *const f64, len: usize, ink: u32);
    fn asobia_card_fill_fade(
        p: *mut c_void,
        path: *const f64,
        len: usize,
        ends: *const f64,
        places: *const f64,
        inks: *const u32,
    );
    fn asobia_card_stroke(
        p: *mut c_void,
        path: *const f64,
        len: usize,
        ink: u32,
        width: f64,
        round: bool,
    );
    fn asobia_card_clip(p: *mut c_void, path: *const f64, len: usize);
    fn asobia_card_unclip(p: *mut c_void);
    fn asobia_card_picture(
        p: *mut c_void,
        data: *const u8,
        len: usize,
        max_pixels: i64,
        place: *const f64,
        radius: f64,
    );
    fn asobia_card_text(
        p: *mut c_void,
        text: *const c_char,
        len: usize,
        place: *const f64,
        largest: f64,
        lines: c_int,
        ink: u32,
        centred: bool,
    );
}

/// Teaches the engine to load `image://asobia-card/...`. Before the window is loaded.
pub fn install(engine: Pin<&mut QQmlApplicationEngine>) {
    // SAFETY: the engine is a live C++ QQmlApplicationEngine; it is not moved, only its
    // address is passed. The provider belongs to the engine from here on.
    unsafe {
        let engine = std::ptr::from_mut(engine.get_unchecked_mut()).cast::<c_void>();
        asobia_card_install(engine);
    }
}

/// Draws the card with this key. Called by the image provider, on Qt's loading thread.
///
/// # Safety
///
/// `key` must be valid for `len` bytes, and `painter` the C++ painter of a picture being
/// drawn, both for the time of the call.
#[unsafe(no_mangle)]
unsafe extern "C" fn asobia_card_draw(
    key: *const c_char,
    len: usize,
    painter: *mut c_void,
    scale: f64,
) -> bool {
    if key.is_null() || painter.is_null() {
        return false;
    }
    // SAFETY: the caller's promise.
    let key = unsafe { std::slice::from_raw_parts(key.cast::<u8>(), len) };
    // A panic must not cross into C++: the card then stays empty.
    std::panic::catch_unwind(|| draw(key, painter, scale)).unwrap_or(false)
}

fn draw(key: &[u8], painter: *mut c_void, scale: f64) -> bool {
    let Some(spec) = std::str::from_utf8(key).ok().and_then(spec_of) else {
        return false;
    };
    // A picture that cannot be read any more: the card as if there were none.
    let bytes = spec
        .art
        .path()
        .and_then(|path| cover_seed::read_capped(path).ok());
    let sample = bytes
        .as_deref()
        .and_then(|bytes| cover_seed::decode_at(bytes, 32).ok());
    let held = match (&spec.art, &sample) {
        (Art::Wide(_), Some(_)) => Held::Wide,
        (Art::Icon(_), Some(sample)) => Held::Icon {
            square: is_square(sample),
        },
        _ => Held::Nothing,
    };
    let mut paint = QtPaint {
        painter,
        scale,
        bytes: bytes.unwrap_or_default(),
    };
    scene::draw(&mut paint, spec.look, held, &spec.name);
    true
}

/// Whether an icon fills its square: as wide as high, every corner opaque (a little way in,
/// for icons with round corners of their own).
fn is_square(sample: &cover_seed::Sample) -> bool {
    let (w, h) = (sample.width, sample.height);
    let (x, y) = (w / 16, h / 16);
    w == h
        && [
            (x, y),
            (w - 1 - x, y),
            (x, h - 1 - y),
            (w - 1 - x, h - 1 - y),
        ]
        .into_iter()
        .all(|(x, y)| {
            usize::try_from(y * w + x)
                .ok()
                .and_then(|at| sample.pixels.get(at))
                .is_some_and(|p| p.alpha > 200)
        })
}

/// Qt's painter on one picture.
struct QtPaint {
    painter: *mut c_void,
    scale: f64,
    /// The card's picture file, checked: it decodes.
    bytes: Vec<u8>,
}

/// The path as the C++ side reads it: a kind (0 move, 1 line, 2 curve, 3 close), then its
/// points.
fn flat(path: &Path) -> Vec<f64> {
    let mut out = Vec::with_capacity(path.0.len() * 4);
    let mut put = |kind: f64, points: &[Point]| {
        out.push(kind);
        out.extend(points.iter().flat_map(|&(x, y)| [x, y]));
    };
    for segment in &path.0 {
        match *segment {
            Segment::Move(p) => put(0.0, &[p]),
            Segment::Line(p) => put(1.0, &[p]),
            Segment::Curve(a, b, p) => put(2.0, &[a, b, p]),
            Segment::Close => put(3.0, &[]),
        }
    }
    out
}

// SAFETY, for every call below: the painter is the live one `asobia_card_draw` was given, used
// on the thread that gave it; the slices outlive their call and are passed with their length
// (places are four numbers, a fade's ends four, its stops three).
impl Paint for QtPaint {
    fn scale(&self) -> f64 {
        self.scale
    }

    fn fill(&mut self, path: &Path, ink: Ink) {
        let path = flat(path);
        // SAFETY: see above.
        unsafe { asobia_card_fill(self.painter, path.as_ptr(), path.len(), ink) };
    }

    fn fill_fade(&mut self, path: &Path, from: Point, to: Point, stops: [(f64, Ink); 3]) {
        let path = flat(path);
        let ends = [from.0, from.1, to.0, to.1];
        let places = stops.map(|(at, _)| at);
        let inks = stops.map(|(_, ink)| ink);
        // SAFETY: see above.
        unsafe {
            asobia_card_fill_fade(
                self.painter,
                path.as_ptr(),
                path.len(),
                ends.as_ptr(),
                places.as_ptr(),
                inks.as_ptr(),
            );
        }
    }

    fn stroke(&mut self, path: &Path, ink: Ink, width: f64, round: bool) {
        let path = flat(path);
        // SAFETY: see above.
        unsafe {
            asobia_card_stroke(self.painter, path.as_ptr(), path.len(), ink, width, round);
        }
    }

    fn clip(&mut self, path: &Path) {
        let path = flat(path);
        // SAFETY: see above.
        unsafe { asobia_card_clip(self.painter, path.as_ptr(), path.len()) };
    }

    fn unclip(&mut self) {
        // SAFETY: see above.
        unsafe { asobia_card_unclip(self.painter) };
    }

    fn picture(&mut self, place: Rect, radius: f64) {
        let place = [place.x, place.y, place.w, place.h];
        // SAFETY: see above.
        unsafe {
            asobia_card_picture(
                self.painter,
                self.bytes.as_ptr(),
                self.bytes.len(),
                cover_seed::MAX_COVER_PIXELS,
                place.as_ptr(),
                radius,
            );
        }
    }

    fn text(&mut self, text: &str, block: &TextBlock) {
        let r = block.place;
        let place = [r.x, r.y, r.w, r.h];
        // SAFETY: see above.
        unsafe {
            asobia_card_text(
                self.painter,
                text.as_ptr().cast(),
                text.len(),
                place.as_ptr(),
                block.largest,
                c_int::try_from(block.lines).unwrap_or(1),
                block.ink,
                block.centred,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use material_colors::color::Argb;

    #[test]
    fn a_path_crosses_as_kinds_and_points() {
        let path = Path::svg("M1 2L3 4Z");
        assert_eq!(flat(&path), [0.0, 1.0, 2.0, 1.0, 3.0, 4.0, 3.0]);
    }

    #[test]
    fn an_icon_with_empty_corners_is_no_square() {
        let icon = |w: i32, h: i32, corner: u32| cover_seed::Sample {
            pixels: (0..w * h)
                .map(|n| {
                    let (x, y) = (n % w, n / w);
                    let edge = (x < 4 || x >= w - 4) && (y < 4 || y >= h - 4);
                    Argb::from_u32(if edge { corner } else { 0xff20_4060 })
                })
                .collect(),
            width: w,
            height: h,
        };
        assert!(is_square(&icon(32, 32, 0xffff_ffff)));
        assert!(!is_square(&icon(32, 32, 0)));
        assert!(!is_square(&icon(32, 16, 0xffff_ffff)));
    }
}
