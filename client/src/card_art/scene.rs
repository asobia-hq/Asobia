//! The ten patterns, in a card of 100 by 150 units. Numbers here are places on the author's
//! approved drafts; the details that differ between games come from its look ([`Dice`]).
//!
//! The picture is always whole and straight. Without a wide picture its place holds a plate
//! with the program's icon, or a paper label with the title ([`Card::picture`]).

use super::Pattern;
use super::looks::Look;
use super::palette::{Ink, Inks};
use super::path::{Path, Point, Rect, rect};
use super::pixels::{TONES, cookie_on_dots, cookie_tile, item_tile};
use super::sprites::{ITEMS, Item};

pub const WIDTH: f64 = 100.0;
pub const HEIGHT: f64 = 150.0;
/// The wide picture's height for a width (Steam's header, 460 by 215).
const WIDE: f64 = 215.0 / 460.0;
/// The whites of eyes.
const EYE: Ink = 0xff_faf2;

/// What a pattern is drawn with: Qt's painter (`painter.rs`), or a note-taker in the tests.
pub trait Paint {
    /// Screen pixels in a unit, for pixel art.
    fn scale(&self) -> f64;
    fn fill(&mut self, path: &Path, ink: Ink);
    /// Filled from one point's colour to the other's through the stops between (0 to 1).
    fn fill_fade(&mut self, path: &Path, from: Point, to: Point, stops: [(f64, Ink); 3]);
    /// A line of a width along the path; `round`: with round ends and corners.
    fn stroke(&mut self, path: &Path, ink: Ink, width: f64, round: bool);
    /// Everything until `unclip` stays inside the path.
    fn clip(&mut self, path: &Path);
    fn unclip(&mut self);
    /// The card's picture (the wide one or the icon), whole, in a rectangle with round corners.
    fn picture(&mut self, place: Rect, radius: f64);
    fn text(&mut self, text: &str, block: &TextBlock);
}

/// A title's place: the largest size that fits is taken.
#[derive(Debug, Clone, PartialEq)]
pub struct TextBlock {
    pub place: Rect,
    /// The largest letters (the height of a line, about).
    pub largest: f64,
    pub lines: u32,
    pub ink: Ink,
    /// In the middle of the place, else from its top left corner.
    pub centred: bool,
}

/// What the card has of the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Wide,
    /// `square`: the icon is a full square, not a cut-out shape.
    Icon {
        square: bool,
    },
    Nothing,
}

/// Draws a card: everything but its round corners, which the window cuts.
pub fn draw(p: &mut dyn Paint, look: Look, held: Held, name: &str) {
    let inks = look.palette.inks();
    let pattern = look.pattern;
    let mut card = Card {
        p,
        pattern,
        i: inks,
        held,
        dice: look.dice,
        name,
    };
    card.frame(0.0, 0.0, WIDTH, HEIGHT, inks.ground, 0.0);
    match pattern {
        Pattern::Seventies => card.seventies(),
        Pattern::PixelMiddle => card.pixel_middle(),
        Pattern::Inventory => card.inventory(),
        Pattern::Company => card.company(),
        Pattern::Ripples => card.ripples(),
        Pattern::Peekers => card.peekers(),
        Pattern::Hills => card.hills(),
        Pattern::Dither => card.dither(),
        Pattern::Cassettes => card.cassettes(),
        Pattern::Floppies => card.floppies(),
    }
}

/// The same numbers every time for the same game.
struct Dice(f64);

impl Dice {
    fn of(look: u32) -> Self {
        Self(f64::from(look))
    }

    /// The next number, from 0 up to 1.
    fn roll(&mut self) -> f64 {
        self.0 = (self.0 * 1_103_515_245.0 + 12_345.0) % 2_147_483_648.0;
        self.0 / 2_147_483_648.0
    }

    /// One of `n`.
    fn one_of(&mut self, n: usize) -> usize {
        ((self.roll() * n as f64) as usize).min(n.saturating_sub(1))
    }

    /// `n` different things, in a random order.
    fn pick<T: Copy>(&mut self, all: &[T], n: usize) -> Vec<T> {
        let mut left = all.to_vec();
        let mut out = Vec::new();
        while out.len() < n && !left.is_empty() {
            out.push(left.remove(self.one_of(left.len())));
        }
        out
    }
}

/// The soft shapes around the cookie.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    Sunny,
    Clover,
    Flower,
    Circle,
    Square,
    Pill,
}

impl Shape {
    const SOFT: [Self; 5] = [
        Self::Sunny,
        Self::Clover,
        Self::Flower,
        Self::Circle,
        Self::Square,
    ];
}

struct Card<'a> {
    p: &'a mut dyn Paint,
    pattern: Pattern,
    i: Inks,
    held: Held,
    dice: u32,
    name: &'a str,
}

impl Card<'_> {
    // ---- pieces

    /// A rectangle with round corners.
    fn frame(&mut self, x: f64, y: f64, w: f64, h: f64, ink: Ink, radius: f64) {
        self.p
            .fill(&Path::round_rect(rect(x, y, w, h), radius), ink);
    }

    fn dot(&mut self, x: f64, y: f64, r: f64, ink: Ink) {
        self.p.fill(&Path::circle(x, y, r), ink);
    }

    fn cookie(&mut self, x: f64, y: f64, r: f64, ink: Ink) {
        self.p.fill(&Path::cloud(x, y, r), ink);
    }

    fn logo(&mut self, (x, y): Point, size: f64, cookie: Ink, spiral: Ink) {
        let (outline, line, width) = Path::logo(x, y, size);
        self.p.fill(&outline, cookie);
        self.p.stroke(&line, spiral, width, true);
    }

    fn shape(&mut self, shape: Shape, (x, y): Point, r: f64, ink: Ink, turn: f64) {
        let wave = |bumps, depth| Path::wave((x, y), r, bumps, depth, turn);
        let path = match shape {
            Shape::Sunny => wave(8.0, 0.1),
            Shape::Clover => wave(4.0, 0.17),
            Shape::Flower => wave(6.0, 0.13),
            Shape::Circle => Path::circle(x, y, r),
            Shape::Square => {
                let s = r * 0.86;
                Path::round_rect(rect(x - s, y - s, 2.0 * s, 2.0 * s), r * 0.45)
                    .turned((x, y), turn)
            }
            Shape::Pill => Path::round_rect(rect(x - r, y - r * 0.55, 2.0 * r, r * 1.1), r * 0.55)
                .turned((x, y), turn),
        };
        self.p.fill(&path, ink);
    }

    /// Two eyes that look up.
    fn eyes(&mut self, x: f64, y: f64, s: f64) {
        for side in [-1.0, 1.0] {
            let cx = x + side * s * 1.15;
            self.dot(cx, y, s, EYE);
            self.dot(cx - s * 0.22, y - s * 0.42, s * 0.5, self.i.ground);
        }
    }

    fn text(&mut self, place: Rect, largest: f64, lines: u32, ink: Ink, centred: bool) {
        self.p.text(
            self.name,
            &TextBlock {
                place,
                largest,
                lines,
                ink,
                centred,
            },
        );
    }

    // ---- the picture and what stands in for it

    /// Patterns with a place for the title of its own, which takes the picture's place too
    /// when there is nothing to show there.
    fn has_open_title(&self) -> bool {
        matches!(
            self.pattern,
            Pattern::Company
                | Pattern::Ripples
                | Pattern::Peekers
                | Pattern::Hills
                | Pattern::Dither
        )
    }

    /// Patterns that write the title somewhere besides the picture.
    fn has_title(&self) -> bool {
        self.has_open_title() || matches!(self.pattern, Pattern::Cassettes | Pattern::Floppies)
    }

    /// The wide picture, `w` wide; a plate with the icon; a label with the title.
    fn picture(&mut self, x: f64, y: f64, w: f64, radius: f64) {
        let place = rect(x, y, w, w * WIDE);
        match self.held {
            Held::Wide => self.p.picture(place, radius),
            Held::Icon { square } => self.plate(place, radius, square),
            Held::Nothing if self.has_open_title() => {}
            Held::Nothing => self.label(place, radius, 17.0 * w / 92.0),
        }
    }

    fn plate(&mut self, r: Rect, radius: f64, square: bool) {
        let k = r.w / 92.0;
        let i = self.i;
        self.p.clip(&Path::round_rect(r, radius));
        self.frame(r.x, r.y, r.w, r.h, i.ground3, 0.0);
        let middle = r.y + r.h / 2.0;
        if self.has_title() {
            let mut dice = Dice::of(self.dice);
            let two = dice.pick(&Shape::SOFT, 2);
            let at = |x: f64, y: f64| (r.x + r.w * x, r.y + r.h * y);
            for (shape, place, size, ink) in [
                (two[0], at(0.06, 0.9), 17.0, i.counter),
                (two[1], at(0.96, 0.12), 15.0, i.deep),
            ] {
                let turn = dice.roll();
                self.shape(shape, place, size * k, ink, turn);
            }
            self.shape(Shape::Circle, at(0.2, 0.2), 3.0 * k, i.main, 0.0);
            self.shape(Shape::Pill, at(0.83, 0.82), 5.0 * k, i.main, -0.5);
            self.icon((r.x + r.w / 2.0, middle), r.h, square);
        } else {
            self.icon((r.x + r.h * 0.53, middle), r.h, square);
            let left = r.h * 1.04;
            let place = rect(r.x + left, r.y + 3.0, r.w - left - 4.0, r.h - 6.0);
            self.text(place, 13.0 * k, 3, i.cream, false);
        }
        self.p.unclip();
    }

    /// A square icon keeps its square, a cut-out one stands on the cookie.
    fn icon(&mut self, (x, y): Point, room: f64, square: bool) {
        let size = room * if square { 0.76 } else { 0.58 };
        if !square {
            self.cookie(x, y, room * 0.45, self.i.cream);
        }
        let place = rect(x - size / 2.0, y - size / 2.0, size, size);
        self.p.picture(place, if square { size * 0.2 } else { 0.0 });
    }

    /// A paper label with the title and three stripes, as on a cassette.
    fn label(&mut self, r: Rect, radius: f64, largest: f64) {
        let k = r.w / 92.0;
        let i = self.i;
        self.p.clip(&Path::round_rect(r, radius));
        self.frame(r.x, r.y, r.w, r.h, i.cream, 0.0);
        for (n, ink) in [i.main, i.deep, i.counter].into_iter().enumerate() {
            let y = r.y + r.h - (3 - n) as f64 * 2.6 * k;
            self.frame(r.x, y, r.w, 2.7 * k, ink, 0.0);
        }
        let place = rect(r.x + 5.0 * k, r.y + 3.0 * k, r.w - 10.0 * k, r.h - 13.8 * k);
        self.text(place, largest, 3, i.ground, true);
        self.p.unclip();
    }

    /// The picture at the top, the title under it (or large in its place).
    fn picture_and_title(&mut self) {
        self.picture(4.0, 4.0, 92.0, 4.0);
        let ink = self.i.cream;
        if self.held == Held::Nothing {
            self.text(rect(6.0, 8.0, 88.0, 60.0), 21.0, 4, ink, false);
        } else {
            self.text(rect(6.0, 53.0, 88.0, 29.0), 13.0, 3, ink, false);
        }
    }

    // ---- the patterns

    fn seventies(&mut self) {
        let i = self.i;
        let mut dice = Dice::of(self.dice);
        let mirrored = dice.roll() < 0.5;
        let stripes = dice.pick(&[i.cream, i.main, i.deep, i.counter, i.ground3], 5);
        self.p
            .clip(&Path::round_rect(rect(4.0, 5.0, 92.0, 92.0), 4.0));
        self.frame(4.0, 5.0, 92.0, 92.0, i.ground2, 0.0);
        for (n, ink) in stripes.into_iter().enumerate() {
            let r = 53.0 - n as f64 * 7.5;
            let path = Path::svg(&format!(
                "M{} -5V37A{r} {r} 0 0 0 62 {}H110",
                62.0 - r,
                37.0 + r
            ))
            .mapped(|(x, y)| (if mirrored { WIDTH - x } else { x }, y));
            self.p.stroke(&path, ink, 7.7, false);
        }
        self.p.unclip();
        let x = if mirrored { 28.0 } else { 72.0 };
        self.logo((x, 29.0), 38.0, i.cream, i.deep);
        self.picture(4.0, 102.0, 92.0, 4.0);
    }

    fn pixel_middle(&mut self) {
        let mut dice = Dice::of(self.dice);
        let all: Vec<&Item> = ITEMS.iter().collect();
        let things = dice.pick(&all, 3);
        let cookie = dice.one_of(4);
        let places = [(4.0, 4.0), (51.5, 4.0), (4.0, 101.5), (51.5, 101.5)];
        let mut things = things.into_iter().enumerate();
        for (n, place) in places.into_iter().enumerate() {
            if n == cookie {
                cookie_tile(self.p, &self.i, place, 44.5);
            } else if let Some((tone, thing)) = things.next() {
                item_tile(self.p, &self.i, thing, place, 44.5, tone % TONES);
            }
        }
        self.picture(4.0, 53.5, 92.0, 4.0);
    }

    fn inventory(&mut self) {
        let mut dice = Dice::of(self.dice);
        let (column, row) = (dice.one_of(2), dice.one_of(2));
        let all: Vec<&Item> = ITEMS.iter().collect();
        let mut things = dice.pick(&all, 5).into_iter().enumerate();
        let place = |x: usize, y: usize| (4.0 + x as f64 * 32.0, 52.0 + y as f64 * 32.0);
        for y in 0..3 {
            for x in 0..3 {
                if (column..column + 2).contains(&x) && (row..row + 2).contains(&y) {
                    continue;
                }
                if let Some((tone, thing)) = things.next() {
                    item_tile(self.p, &self.i, thing, place(x, y), 28.0, tone % TONES);
                }
            }
        }
        cookie_tile(self.p, &self.i, place(column, row), 60.0);
        self.picture(4.0, 4.0, 92.0, 4.0);
    }

    fn company(&mut self) {
        let i = self.i;
        let mut dice = Dice::of(self.dice);
        let three = dice.pick(&Shape::SOFT, 3);
        let turns = [dice.roll(), dice.roll(), dice.roll()];
        self.shape(three[0], (99.0, 82.0), 15.0, i.counter, turns[0]);
        self.shape(three[1], (28.0, 141.0), 21.0, i.ground3, turns[1]);
        self.logo((80.0, 125.0), 78.0, i.main, i.ground);
        self.shape(Shape::Pill, (17.0, 112.0), 10.0, i.deep, -0.5);
        self.shape(three[2], (38.0, 108.0), 6.5, i.cream, turns[2]);
        self.picture_and_title();
    }

    fn ripples(&mut self) {
        let i = self.i;
        let at = (84.0, 131.0);
        for (n, (r, ink)) in [
            (80.0, i.ground2),
            (64.0, i.ground3),
            (48.0, i.counter),
            (36.5, i.deep),
        ]
        .into_iter()
        .enumerate()
        {
            self.p
                .fill(&Path::wave(at, r, 9.0, 0.055, n as f64 * 0.12), ink);
        }
        self.logo(at, 50.0, i.cream, i.deep);
        self.picture_and_title();
    }

    fn peekers(&mut self) {
        let i = self.i;
        let mut dice = Dice::of(self.dice);
        let kinds = [Shape::Sunny, Shape::Clover, Shape::Flower, Shape::Circle];
        let two = dice.pick(&kinds, 2);
        let turns = [dice.roll(), dice.roll()];
        self.shape(two[0], (16.0, 140.0), 21.0, i.counter, turns[0]);
        self.eyes(16.0, 132.0, 4.0);
        self.shape(two[1], (49.0, 147.0), 19.0, i.deep, turns[1]);
        self.eyes(49.0, 138.0, 3.6);
        self.cookie(82.0, 125.0, 38.0, i.main);
        self.eyes(79.0, 111.0, 6.0);
        self.picture_and_title();
    }

    fn hills(&mut self) {
        let i = self.i;
        let (x, y, r) = (74.0, 108.0, 26.0);
        self.cookie(x, y, 40.0, i.ground2);
        self.cookie(x, y, 33.0, i.ground3);
        self.p.fill_fade(
            &Path::cloud(x, y, r),
            (x, y - r),
            (x, y + r),
            [(0.1, i.cream), (0.5, i.main), (0.95, i.deep)],
        );
        let mut dice = Dice::of(self.dice);
        for (top, swing, ink) in [
            (119.0, 3.6, i.counter),
            (127.0, 3.2, i.deep),
            (135.0, 2.8, i.ground3),
            (142.5, 2.2, i.ground2),
        ] {
            let (a, b) = (dice.roll() * 6.0, dice.roll() * 6.0);
            let ridge = (0..=50).map(|n| {
                let x = f64::from(n) * 2.0;
                let wave = (x / 17.0 + a).sin() + 0.5 * (x / 8.0 + b).sin();
                (x, top + swing * wave)
            });
            let ends = [(WIDTH, HEIGHT), (0.0, HEIGHT)];
            self.p.fill(&Path::polygon(ridge.chain(ends)), ink);
        }
        self.picture_and_title();
    }

    fn dither(&mut self) {
        /// A dot, in units.
        const DOT: f64 = 2.0;
        /// How the share of the next colour spreads over four by four dots.
        const BAYER: [[f64; 4]; 4] = [
            [0.0, 8.0, 2.0, 10.0],
            [12.0, 4.0, 14.0, 6.0],
            [3.0, 11.0, 1.0, 9.0],
            [15.0, 7.0, 13.0, 5.0],
        ];
        let i = self.i;
        let colours = [i.ground, i.ground2, i.ground3, i.deep, i.main];
        let mut outlines: [Path; 5] = Default::default();
        let scale = self.p.scale();
        let whole = |cells: usize| (cells as f64 * DOT * scale).round() / scale;
        // Behind a picture it starts under it.
        let first = if self.held == Held::Nothing { 0 } else { 24 };
        for row in first..75 {
            // The colour's index at a dot: brighter towards the cookie.
            let colour = |column: usize| {
                let x = column as f64 * DOT + 1.0 - 82.0;
                let y = row as f64 * DOT + 1.0 - 128.0;
                let far = x.hypot(y) / (1.0 + 0.05 * (9.0 * y.atan2(x)).cos());
                let v = ((98.0 - far) / 19.0).clamp(0.0, 3.999);
                let dark = v.floor();
                let up = v - dark > (BAYER[row % 4][column % 4] + 0.5) / 16.0;
                dark as usize + usize::from(up)
            };
            let mut start = 0;
            for column in 1..=50 {
                if column == 50 || colour(column) != colour(start) {
                    let (x0, x1) = (whole(start), whole(column));
                    let (y0, y1) = (whole(row), whole(row + 1));
                    outlines[colour(start)].add_rect(rect(x0, y0, x1 - x0, y1 - y0));
                    start = column;
                }
            }
        }
        // The darkest is the card's own ground.
        for (path, ink) in outlines.iter().zip(colours).skip(1) {
            self.p.fill(path, ink);
        }
        cookie_on_dots(self.p, &i, (48.0, 92.0), DOT);
        self.picture_and_title();
    }

    fn cassettes(&mut self) {
        let i = self.i;
        self.picture(4.0, 4.0, 92.0, 4.0);
        self.cassette(51.0, i.ground3, i.cream, [i.main, i.deep, i.counter], true);
        self.cassette(
            113.5,
            i.ground2,
            i.main,
            [i.counter, i.cream, i.deep],
            false,
        );
    }

    fn cassette(&mut self, y: f64, body: Ink, label: Ink, stripes: [Ink; 3], titled: bool) {
        let i = self.i;
        self.frame(4.0, y, 92.0, 58.5, body, 3.5);
        self.frame(9.0, y + 5.0, 82.0, 39.0, label, 2.5);
        for (n, ink) in stripes.into_iter().enumerate() {
            self.frame(9.0, y + 33.5 + n as f64 * 3.0, 82.0, 3.0, ink, 0.0);
        }
        if !titled {
            self.frame(13.0, y + 9.5, 50.0, 1.1, stripes[0], 0.5);
            self.frame(13.0, y + 13.5, 34.0, 1.1, stripes[0], 0.5);
        } else if self.held != Held::Nothing {
            self.text(rect(13.0, y + 7.2, 74.0, 13.6), 6.5, 2, i.ground, false);
        }
        self.frame(24.0, y + 21.5, 52.0, 16.5, i.ground, 8.2);
        for (n, x) in [33.0, 67.0].into_iter().enumerate() {
            let at = (x, y + 29.75);
            self.p
                .fill(&Path::wave(at, 6.6, 9.0, 0.07, n as f64 * 0.3), i.cream);
            self.dot(x, y + 29.75, 2.5, i.ground);
        }
        self.frame(43.0, y + 25.0, 14.0, 9.5, i.ground3, 1.5);
        let foot = [
            (20.0, y + 58.5),
            (23.0, y + 48.0),
            (77.0, y + 48.0),
            (80.0, y + 58.5),
        ];
        self.p.fill(&Path::polygon(foot), i.ground);
        for x in [30.0, 70.0] {
            self.dot(x, y + 54.0, 1.7, body);
        }
        for (x, down) in [(7.0, 3.0), (93.0, 3.0), (7.0, 55.5), (93.0, 55.5)] {
            self.dot(x, y + down, 1.0, i.ground);
        }
    }

    fn floppies(&mut self) {
        let i = self.i;
        self.floppy(14.0, i.counter, i.ground3);
        self.floppy(32.0, i.deep, i.ground2);
        self.floppy(50.0, i.ground3, i.cream);
        if self.held == Held::Nothing {
            self.label(rect(8.0, 84.0, 84.0, 62.0), 2.5, 16.0);
            return;
        }
        self.text(rect(10.0, 84.5, 80.0, 20.0), 9.5, 2, i.cream, false);
        self.frame(8.0, 106.0, 84.0, 40.0, i.cream, 2.5);
        self.picture(9.5, 107.0, 81.0, 1.8);
    }

    fn floppy(&mut self, y: f64, body: Ink, shutter: Ink) {
        let (y7, y92, y96) = (y + 7.0, y + 92.5, y + 96.0);
        self.p.fill(
            &Path::svg(&format!(
                "M4 {}Q4 {y} 7.5 {y}H89L96 {y7}V{y92}Q96 {y96} 92.5 {y96}H7.5Q4 {y96} 4 {y92}Z",
                y + 3.5
            )),
            body,
        );
        let (y26, y29) = (y + 26.0, y + 29.0);
        self.p.fill(
            &Path::svg(&format!(
                "M24 {y}H72V{y26}Q72 {y29} 69 {y29}H27Q24 {y29} 24 {y26}Z"
            )),
            shutter,
        );
        self.frame(55.0, y + 4.5, 10.5, 20.0, body, 1.5);
    }
}
