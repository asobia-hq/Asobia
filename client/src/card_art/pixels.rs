//! Draws the pixel pictures (`sprites.rs`): the logo as a cookie seen a little from above, and
//! the things around it. The light comes from the upper left, a side wall runs along the
//! bottom, then a short shadow.

use super::palette::{Ink, Inks, mix};
use super::path::{Path, Rect, rect};
use super::scene::Paint;
use super::sprites::{COOKIE_LARGE, COOKIE_MEDIUM, Item, Sprite};

const WHITE: Ink = 0xff_ffff;
const BLACK: Ink = 0;

/// Round corners of a tile, a share of its size.
const TILE_CORNER: f64 = 0.08;
/// Tiles below this size (in card units) take the small picture of a thing.
const SMALL_TILE: f64 = 36.0;
/// How large a cell of a thing's picture is, a share of the tile.
const LARGE_CELL: f64 = 0.0418;
const SMALL_CELL: f64 = 0.0635;
/// The colourings a thing's tile can have; tiles take turns.
pub const TONES: usize = 3;

/// The logo on a tile.
pub fn cookie_tile(p: &mut dyn Paint, inks: &Inks, at: (f64, f64), size: f64) {
    let art = if size > 50.0 {
        COOKIE_LARGE
    } else {
        COOKIE_MEDIUM
    };
    tile(p, at, size, inks.ground2);
    // The picture and its shadow fill 0.92 of the tile.
    let cell = size * 0.92 / art[0].len().max(art.len() + 1) as f64;
    let origin = centred(art, at, size, cell);
    sprite(p, art, origin, Cells::Even(cell), &|c| {
        cookie_ink(c, inks, false)
    });
}

/// The logo over the dotted gradient, its cells on the gradient's.
pub fn cookie_on_dots(p: &mut dyn Paint, inks: &Inks, at: (f64, f64), cell: f64) {
    sprite(p, COOKIE_LARGE, at, Cells::Grid(cell), &|c| {
        cookie_ink(c, inks, true)
    });
}

/// A thing on a tile, in one of the [`TONES`] colourings.
pub fn item_tile(
    p: &mut dyn Paint,
    inks: &Inks,
    item: &Item,
    at: (f64, f64),
    size: f64,
    tone: usize,
) {
    let tone = tone % TONES;
    let ground = match tone {
        0 => inks.ground2,
        1 => mix(inks.counter, 88, inks.ground),
        _ => inks.ground3,
    };
    tile(p, at, size, ground);
    let (art, share) = if size < SMALL_TILE {
        (item.small, SMALL_CELL)
    } else {
        (item.large, LARGE_CELL)
    };
    let cell = size * share;
    // These have cream parts of their own: on the counter colour their body keeps the main
    // colour, where the others turn cream.
    let mixed = matches!(item.name, "sword" | "potion" | "mushroom" | "cup");
    let origin = centred(art, at, size, cell);
    sprite(p, art, origin, Cells::Even(cell), &|c| {
        item_ink(c, inks, tone, mixed)
    });
}

fn tile(p: &mut dyn Paint, (x, y): (f64, f64), size: f64, ground: Ink) {
    p.fill(
        &Path::round_rect(rect(x, y, size, size), size * TILE_CORNER),
        ground,
    );
}

/// Where a picture starts so that it stands in the middle of a tile, its shadow included.
fn centred(art: Sprite, (x, y): (f64, f64), size: f64, cell: f64) -> (f64, f64) {
    (
        x + (size - art[0].len() as f64 * cell) / 2.0,
        y + (size - (art.len() + 1) as f64 * cell) / 2.0,
    )
}

/// How cells become screen pixels.
#[derive(Clone, Copy)]
enum Cells {
    /// All cells one whole number of pixels wide, at most a little smaller than asked for.
    Even(f64),
    /// Every edge on the nearest pixel: cells stay on the grid of what lies around.
    Grid(f64),
}

/// Draws one picture: its shadow first, then every colour as one outline.
fn sprite(
    p: &mut dyn Paint,
    art: Sprite,
    (x, y): (f64, f64),
    cells: Cells,
    ink: &dyn Fn(char) -> Ink,
) {
    let scale = p.scale();
    let whole = |v: f64| (v * scale).round() / scale;
    let (x, y, cell, grid) = match cells {
        Cells::Grid(cell) => (x, y, cell, true),
        Cells::Even(cell) => {
            let near = (cell * scale).round();
            // Never so much larger that it runs over its tile.
            let px = if near > cell * scale * 1.04 {
                near - 1.0
            } else {
                near
            };
            if px >= 2.0 {
                let snapped = px / scale;
                let (w, h) = (art[0].len() as f64, (art.len() + 1) as f64);
                let shift = (cell - snapped) / 2.0;
                (whole(x + w * shift), whole(y + h * shift), snapped, false)
            } else {
                (x, y, cell, false)
            }
        }
    };
    let place = |i: usize, j: usize, n: usize| -> Rect {
        let (mut x0, mut y0) = (x + i as f64 * cell, y + j as f64 * cell);
        let (mut x1, mut y1) = (x0 + n as f64 * cell, y0 + cell);
        if grid {
            (x0, y0, x1, y1) = (whole(x0), whole(y0), whole(x1), whole(y1));
        }
        rect(x0, y0, x1 - x0, y1 - y0)
    };
    let outline = |wanted: &dyn Fn(char) -> bool, down: usize| {
        let mut path = Path::default();
        for (j, row) in art.iter().enumerate() {
            runs(row, wanted, |i, n| path.add_rect(place(i, j + down, n)));
        }
        path
    };
    p.fill(&outline(&|c| c != '.', 1), ink('z'));
    let mut done = Vec::new();
    for c in art.iter().flat_map(|row| row.chars()).filter(|c| *c != '.') {
        if !done.contains(&c) {
            done.push(c);
            p.fill(&outline(&|k| k == c, 0), ink(c));
        }
    }
}

/// Calls `found` with the start and length of every run of wanted cells in a row.
fn runs(row: &str, wanted: &dyn Fn(char) -> bool, mut found: impl FnMut(usize, usize)) {
    let mut start = None;
    // The drawings are ASCII: a character is a cell.
    for (i, c) in row.chars().chain(std::iter::once('.')).enumerate() {
        let on = c != '.' && wanted(c);
        match (on, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                found(s, i - s);
                start = None;
            }
            _ => {}
        }
    }
}

/// The colours of the cookie. `bright`: on a bright ground its side is darker.
///
/// `c` cream top, `w` its lit upper left edge, `d` its soft lower right one, `s` the side,
/// `t` the side's lower row, `p` the spiral, `g` the hair gap between its turns, `a` a soft
/// step on its slopes, `z` the shadow.
fn cookie_ink(c: char, i: &Inks, bright: bool) -> Ink {
    match (c, bright) {
        ('w', _) => mix(i.cream, 45, WHITE),
        ('d', false) => mix(i.cream, 80, i.main),
        ('d', true) => mix(i.cream, 84, i.deep),
        ('s', false) => i.main,
        ('s', true) => mix(i.deep, 78, i.ground),
        ('t', false) => mix(i.main, 62, i.deep),
        ('t', true) => mix(i.deep, 52, i.ground),
        ('p', _) => i.deep,
        ('g', _) => mix(i.deep, 28, i.cream),
        ('a', _) => mix(i.deep, 47, i.cream),
        ('z', false) => i.ground,
        ('z', true) => mix(i.deep, 25, i.ground),
        _ => i.cream,
    }
}

/// The colours of a thing on a tile of one of the three colourings.
///
/// The body: `h` a spark, `l` the lit edge, `m` the body, `n` its soft edge, `s` the side,
/// `t` its lower row. Cream parts: `w` `c` `d` `e` `f` in the same order. `a` an accent (cork,
/// grip, buttons), `b` its dark edge. The bomb: `p` lit edge, `o` body, `q` dark edge, `u`
/// side; `A` the fuse's spark. `g` empty glass, `y` steam, `v` nori, `V` light on it, `i`
/// blush, `k` eyes and holes, `H` a dim spark in an eye, `z` the shadow.
fn item_ink(c: char, i: &Inks, tone: usize, mixed: bool) -> Ink {
    let counter = tone == 1;
    match c {
        'h' | 'l' | 'm' | 'n' | 's' | 't' => match tone {
            1 if !mixed => cream_body(c, i),
            2 => deep_body(c, i),
            _ => main_body(c, i),
        },
        'w' => mix(i.cream, 45, WHITE),
        'd' => mix(i.cream, 72, i.main),
        'e' => mix(i.main, 70, i.deep),
        'f' => mix(i.deep, [70, 80, 60][tone], i.ground),
        'a' if counter => i.main,
        'a' => i.counter,
        'b' if counter => i.deep,
        'b' => mix(i.counter, 62, i.ground),
        'p' if counter => mix(i.ground3, 60, i.cream),
        'p' => mix(i.cream, 55, i.ground3),
        'o' if counter => i.ground2,
        'o' => mix(i.ground, 88, BLACK),
        'q' if counter => mix(i.ground2, 60, i.ground),
        'q' => mix(i.ground, 62, BLACK),
        'u' if counter => i.ground,
        'u' => mix(i.ground, 38, BLACK),
        'g' => match tone {
            0 => mix(i.cream, 22, i.ground2),
            1 => mix(i.cream, 26, i.counter),
            _ => mix(i.cream, 22, i.ground3),
        },
        'y' => match tone {
            0 => mix(i.cream, 45, i.ground2),
            1 => mix(i.cream, 55, i.counter),
            _ => mix(i.cream, 45, i.ground3),
        },
        'A' => i.main,
        'k' => i.ground,
        'H' => mix(i.ground, 45, i.cream),
        'i' => mix(i.cream, 55, i.main),
        // Nori is green on every palette: in their own colours it looked like a door.
        'v' => mix(i.ground, 45, 0x1f_4a38),
        'V' => mix(i.cream, 26, 0x2a_5c46),
        'z' if counter => mix(i.ground, 65, i.counter),
        'z' => i.ground,
        _ => i.cream,
    }
}

fn main_body(c: char, i: &Inks) -> Ink {
    match c {
        'h' => mix(i.cream, 45, WHITE),
        'l' => mix(i.main, 45, i.cream),
        'n' => mix(i.main, 66, i.deep),
        's' => i.deep,
        't' => mix(i.deep, 60, i.ground),
        _ => i.main,
    }
}

fn cream_body(c: char, i: &Inks) -> Ink {
    match c {
        'h' => WHITE,
        'l' => mix(i.cream, 45, WHITE),
        'n' => mix(i.cream, 72, i.main),
        's' => i.main,
        't' => mix(i.main, 45, i.deep),
        _ => i.cream,
    }
}

fn deep_body(c: char, i: &Inks) -> Ink {
    match c {
        'h' => mix(i.cream, 80, i.main),
        'l' => mix(i.main, 78, i.cream),
        'n' => i.deep,
        's' => mix(i.deep, 68, i.ground),
        't' => mix(i.deep, 38, i.ground),
        _ => mix(i.deep, 50, i.main),
    }
}

#[cfg(test)]
mod tests {
    use super::super::sprites::ITEMS;
    use super::*;

    #[test]
    fn the_pictures_are_whole() {
        const COOKIE: &str = ".cwdstpga";
        const THING: &str = ".hlmnstwcdefabpoquAgyvVikH";
        let check = |art: Sprite, known: &str, name: &str| {
            let width = art[0].len();
            for row in art {
                assert_eq!(row.len(), width, "{name}");
                assert!(row.chars().all(|c| known.contains(c)), "{name}: {row}");
            }
            // No empty edge, or it would not stand in the middle.
            assert!(art[0].chars().any(|c| c != '.'), "{name}");
            assert!(art[art.len() - 1].chars().any(|c| c != '.'), "{name}");
        };
        check(COOKIE_LARGE, COOKIE, "large cookie");
        check(COOKIE_MEDIUM, COOKIE, "medium cookie");
        for item in ITEMS {
            check(item.large, THING, item.name);
            check(item.small, THING, item.name);
            // Both fit their tiles with the shadow.
            let room = |share: f64| (1.0 / share) as usize;
            assert!(item.large.len() < room(LARGE_CELL), "{}", item.name);
            assert!(item.small.len() < room(SMALL_CELL), "{}", item.name);
        }
    }

    #[test]
    fn runs_join_neighbours() {
        let mut found = Vec::new();
        runs("aab.aa", &|c| c == 'a', |i, n| found.push((i, n)));
        assert_eq!(found, [(0, 2), (4, 2)]);
    }
}
