//! Cards for games without a real portrait cover: the store's wide picture, the program's icon
//! or just the title, inside one of ten drawn patterns.
//!
//! Which games: no cover at all, or a cover that is not one (`portrait.rs`: for many older
//! games Steam's portrait is the wide picture over its own blur).
//!
//! **One game, one look.** A game's pattern and palette are picked when its card is drawn for
//! the first time and kept (`looks.rs`), whatever happens to its pictures or to the set of
//! patterns later. Should the file they are kept in be lost, a store's game gets the same
//! pattern again, worked out from its id alone ([`Pattern::of`]); one added by hand, which got
//! its look from its program file, may get another.
//!
//! **A card is a picture like any other.** [`dress`] runs on the thread that reads the
//! library and puts an `image://asobia-card/<key>` address into [`Row::cover`]; the window
//! shows it wherever it shows a cover. Qt asks for the picture on its own loading thread
//! (`cpp/card_painter.cpp`), which calls back here for the drawing (`scene.rs`). Nothing is
//! drawn per frame.

mod looks;
mod painter;
mod palette;
mod path;
mod pixels;
mod portrait;
mod scene;
mod sprites;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use material_colors::color::Argb;

use crate::cover_seed;
use crate::library_rows::Row;
use looks::{Look, Looks};
pub use painter::install;
use palette::Palette;

/// What the addresses of drawn cards start with. `cpp/card_painter.cpp` registers the
/// provider under the host part.
const URL_PREFIX: &str = "image://asobia-card/";

/// The provider of games added by hand.
const ADDED_BY_HAND: &str = "manual";

/// The patterns. The codes are the author's names for them on the drafts; they are written to
/// disk and take part in the choice, so they never change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Pattern {
    /// Seventies stripes bending round the logo.
    Seventies,
    /// Two pixel things above the picture, the cookie and one or two more around.
    PixelMiddle,
    /// The large pixel cookie among small things.
    Inventory,
    /// Soft shapes round the cookie.
    Company,
    /// Waves spreading from the corner.
    Ripples,
    /// Shapes with eyes that look up at the picture.
    Peekers,
    /// The cookie as a sun behind hills.
    Hills,
    /// A dotted gradient, as old computers drew it.
    Dither,
    Cassettes,
    Floppies,
}

impl Pattern {
    const ALL: [Self; 10] = [
        Self::Seventies,
        Self::PixelMiddle,
        Self::Inventory,
        Self::Company,
        Self::Ripples,
        Self::Peekers,
        Self::Hills,
        Self::Dither,
        Self::Cassettes,
        Self::Floppies,
    ];

    const fn code(self) -> &'static str {
        match self {
            Self::Seventies => "p2",
            Self::PixelMiddle => "q1",
            Self::Inventory => "q4",
            Self::Company => "u1",
            Self::Ripples => "u2",
            Self::Peekers => "u3",
            Self::Hills => "c3",
            Self::Dither => "x3",
            Self::Cassettes => "r3",
            Self::Floppies => "r4",
        }
    }

    fn by_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.code() == code)
    }

    /// The pattern of a game, from its id alone: the one whose hash with the id is highest.
    /// A pattern added later so takes only its own share of the games, and the rest keep
    /// theirs even without the file.
    fn of(id: &str) -> Self {
        let key = seed_key(id);
        Self::ALL
            .into_iter()
            .max_by_key(|p| mix_hash(&format!("{}:{key}", p.code())))
            .unwrap_or(Self::Seventies)
    }
}

/// What the choices are made from: a Steam game's app id, any other game's whole id.
fn seed_key(id: &str) -> &str {
    id.strip_prefix("steam-").unwrap_or(id)
}

/// FNV-1a with a strong finish: neighbouring ids must land far apart.
fn mix_hash(text: &str) -> u32 {
    let mut h = text.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    h ^= h >> 15;
    h = h.wrapping_mul(0x85eb_ca77);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

/// The number a game's details are rolled from: a Steam app id as it is, the hash of any other.
fn dice_of(id: &str) -> u32 {
    let key = seed_key(id);
    key.parse().unwrap_or_else(|_| mix_hash(key) >> 1)
}

/// What stands in the place of the cover.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Art {
    /// The store's wide picture.
    Wide(PathBuf),
    /// The program's icon.
    Icon(PathBuf),
    None,
}

impl Art {
    /// From the addresses of the two pictures, the wide one first; empty for none.
    fn of(wide: &str, icon: &str) -> Self {
        if let Some(path) = cover_seed::cover_path(wide) {
            Self::Wide(path)
        } else if let Some(path) = cover_seed::cover_path(icon) {
            Self::Icon(path)
        } else {
            Self::None
        }
    }

    fn path(&self) -> Option<&Path> {
        match self {
            Self::Wide(path) | Self::Icon(path) => Some(path),
            Self::None => None,
        }
    }
}

/// All a card is drawn from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Spec {
    name: String,
    look: Look,
    art: Art,
}

/// The cards addresses were given out for, by key. Grows only when a game, its title or its
/// picture changes.
fn registry() -> &'static Mutex<HashMap<String, Arc<Spec>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Arc<Spec>>>> = OnceLock::new();
    REGISTRY.get_or_init(Mutex::default)
}

fn spec_of(key: &str) -> Option<Arc<Spec>> {
    registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(key)
        .cloned()
}

/// Remembers a card and gives its address: the same for the same card, another one when
/// anything it is drawn from changes (the picture's file too).
fn publish(spec: Spec) -> String {
    use std::hash::{Hash, Hasher};
    let stamp = spec.art.path().and_then(portrait::stamp);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (&spec, stamp).hash(&mut hasher);
    let key = format!("{:016x}", hasher.finish());
    let url = format!("{URL_PREFIX}{key}");
    registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, Arc::new(spec));
    url
}

/// The looks of this run.
fn looks() -> std::sync::MutexGuard<'static, Looks> {
    static LOOKS: OnceLock<Mutex<Looks>> = OnceLock::new();
    LOOKS
        .get_or_init(|| Mutex::new(Looks::open(looks::file())))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The look of a game about to be added from a file. It has no id yet, so the look comes from
/// the file: typing another title does not change it.
fn look_for_file(file: &str, art: &Art, seed: Option<Argb>) -> Look {
    let dice = mix_hash(file) >> 1;
    let id = format!("file:{dice}");
    Look {
        pattern: Pattern::of(&id),
        palette: palette_for(&id, art, seed),
        dice,
    }
}

/// The game being added by hand: the question shows its card before it has an id.
#[derive(Default)]
struct Adding {
    /// The card shown last, and the file it is for.
    shown: Option<(String, Look)>,
    /// The look of the game the daemon was just asked to add. It goes to the first game added
    /// by hand that has none: the library may list the game before the daemon's answer comes.
    expected: Option<Look>,
}

fn adding() -> std::sync::MutexGuard<'static, Adding> {
    static ADDING: Mutex<Adding> = Mutex::new(Adding {
        shown: None,
        expected: None,
    });
    ADDING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The card a game will get if it is added from this file now, for the question before it is
/// added. `icon` and `seed` are what the daemon found in the file.
pub fn preview(file: &str, title: &str, icon: &str, seed: Option<Argb>) -> String {
    let art = Art::of("", icon);
    let look = look_for_file(file, &art, seed);
    adding().shown = Some((file.to_owned(), look));
    publish(Spec {
        name: title.to_owned(),
        look,
        art,
    })
}

/// The daemon is about to be asked to add a game from this file: it gets the card that
/// [`preview`] showed.
pub fn expect(file: &str) {
    let mut adding = adding();
    adding.expected = adding
        .shown
        .as_ref()
        .filter(|(shown, _)| shown == file)
        .map(|(_, look)| *look);
}

/// The daemon answered: nothing more is expected.
pub fn expect_nothing() {
    adding().expected = None;
}

/// Gives every game without a real cover its drawn card: its address goes into the row's
/// cover, the palette's colour into its colour. Reads pictures: never on the Qt thread.
pub fn dress(rows: &mut [Row]) {
    let started = std::time::Instant::now();
    let mut looks = looks();
    looks.read_again();
    let report = dress_with(rows, &mut looks, || adding().expected.take());
    looks.save();
    if report.drawn > 0 || report.compared > 0 {
        crate::log(&format!(
            "cards: {} of {} games drawn ({} for the first time), {} covers compared, {:.1} ms",
            report.drawn,
            rows.len(),
            report.new,
            report.compared,
            started.elapsed().as_secs_f64() * 1e3
        ));
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Report {
    drawn: usize,
    /// Looks picked now, for the first time.
    new: usize,
    /// Covers held against the wide picture now (the rest were known).
    compared: usize,
}

/// `expected` gives the look kept ready for a game just added by hand, once.
fn dress_with(rows: &mut [Row], looks: &mut Looks, expected: impl Fn() -> Option<Look>) -> Report {
    let verdicts = portrait::judge(rows, looks);
    let mut report = Report {
        compared: verdicts.compared,
        ..Report::default()
    };
    for (row, made_up) in rows.iter_mut().zip(verdicts.made_up) {
        if !row.cover.is_empty() && !made_up {
            continue;
        }
        let art = Art::of(&row.header, &row.icon);
        let look = looks.of(&row.id).unwrap_or_else(|| {
            report.new += 1;
            let ready = if row.provider == ADDED_BY_HAND {
                expected()
            } else {
                None
            };
            let look = ready.unwrap_or_else(|| Look {
                pattern: Pattern::of(&row.id),
                palette: palette_for(&row.id, &art, row.seed),
                dice: dice_of(&row.id),
            });
            looks.keep(&row.id, look);
            look
        });
        row.seed = Some(look.palette.seed());
        row.cover = publish(Spec {
            name: row.name.clone(),
            look,
            art,
        });
        report.drawn += 1;
    }
    report
}

/// The palette nearest to the picture's colours, else to the colour the daemon sent, else one
/// from the id.
fn palette_for(id: &str, art: &Art, seed: Option<Argb>) -> Palette {
    let from_picture = art.path().and_then(|path| {
        let sample = cover_seed::decode_at(&cover_seed::read_capped(path).ok()?, 64).ok()?;
        Palette::of_pixels(&sample.pixels)
    });
    from_picture
        .or_else(|| Palette::of_pixels(&[seed?]))
        .unwrap_or_else(|| Palette::of_id(mix_hash(&format!("colour:{}", seed_key(id)))))
}
