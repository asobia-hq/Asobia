use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use asobia_rpc::methods::GameId;
use asobia_rpc::methods::library::{GameSummary, PlayState, Protection};

use super::path::{Path as Outline, Point, Rect};
use super::scene::{self, Held, Paint, TextBlock};
use super::*;

fn game(id: &str, title: &str) -> GameSummary {
    GameSummary {
        id: GameId(id.into()),
        title: title.into(),
        sort_title: title.to_lowercase(),
        provider: "steam".into(),
        provider_name: None,
        installed: true,
        playtime_s: 0,
        last_played: None,
        cover: None,
        seed_color: None,
        protection: Protection::UnknownPaths,
        trailer: None,
        accounts: Vec::new(),
        icon: None,
        header: None,
        state: PlayState::Idle,
        hidden: false,
        install_block: None,
        installed_by: None,
    }
}

/// A 24-bit BMP, every pixel `pixel(x, y)` (0xRRGGBB).
fn bmp(w: u32, h: u32, pixel: impl Fn(u32, u32) -> u32) -> Vec<u8> {
    let row = (w * 3).div_ceil(4) * 4;
    let mut out = b"BM".to_vec();
    for n in [54 + row * h, 0, 54, 40, w, h] {
        out.extend_from_slice(&n.to_le_bytes());
    }
    out.extend_from_slice(&[1, 0, 24, 0]);
    out.extend_from_slice(&[0; 24]);
    for y in (0..h).rev() {
        let start = out.len();
        for x in 0..w {
            let p = pixel(x, y);
            out.extend_from_slice(&[p as u8, (p >> 8) as u8, (p >> 16) as u8]);
        }
        out.resize(start + row as usize, 0);
    }
    out
}

/// A folder of pictures for one test, gone afterwards.
struct Pictures(PathBuf);

impl Pictures {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("asobia-cards-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn add(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn spec(row: &Row) -> Arc<Spec> {
    spec_of(row.cover.strip_prefix(URL_PREFIX).unwrap()).unwrap()
}

#[test]
fn every_pattern_gets_its_share_and_an_id_always_the_same_one() {
    let mut share = HashMap::new();
    for n in 0..20_000 {
        *share
            .entry(Pattern::of(&format!("steam-{}", n * 10)))
            .or_insert(0) += 1;
    }
    assert_eq!(share.len(), Pattern::ALL.len());
    for (pattern, n) in share {
        assert!((1800..2200).contains(&n), "{pattern:?}: {n}");
    }
    // Written down: a change here would give every player other cards.
    let known = [
        ("steam-21090", "p2"),
        ("steam-439250", "r4"),
        ("steam-391260", "r3"),
        ("steam-454930", "u2"),
        ("steam-559500", "x3"),
        ("steam-395980", "u1"),
        ("steam-223350", "u3"),
    ];
    for (id, code) in known {
        assert_eq!(Pattern::of(id).code(), code, "{id}");
    }
}

#[test]
fn codes_lead_back_and_are_all_different() {
    let codes: HashSet<_> = Pattern::ALL.iter().map(|p| p.code()).collect();
    assert_eq!(codes.len(), Pattern::ALL.len());
    for p in Pattern::ALL {
        assert_eq!(Pattern::by_code(p.code()), Some(p));
    }
    assert_eq!(Pattern::by_code("z9"), None);
}

#[test]
fn only_games_without_a_real_cover_are_dressed() {
    let files = Pictures::new("which");
    let busy = |x: u32, y: u32| ((x * 7) % 256) << 16 | ((y * 13) % 256) << 8 | ((x * y) % 256);
    let wide = files.add("wide.bmp", &bmp(400, 188, busy));
    let made_up = files.add(
        "made-up.bmp",
        &bmp(400, 600, |x, y| {
            if (88..276).contains(&y) {
                busy(x, y - 88)
            } else {
                0x20_2020
            }
        }),
    );
    let real = files.add("real.bmp", &bmp(400, 600, |x, y| busy(y, x)));
    let mut games = [
        game("real", "Real"),
        game("made-up", "Made up"),
        game("cover-only", "Cover only"),
        game("nothing", "Nothing"),
    ];
    games[0].cover = Some(real);
    games[0].header = Some(wide.clone());
    games[1].cover = Some(made_up.clone());
    games[1].header = Some(wide);
    games[2].cover = Some(made_up);
    let rows = |games: &[GameSummary]| games.iter().map(Row::new).collect::<Vec<_>>();
    let mut looks = Looks::default();
    let mut first = rows(&games);
    let report = dress_with(&mut first, &mut looks, || None);
    assert_eq!(
        report,
        Report {
            drawn: 2,
            new: 2,
            compared: 2
        }
    );
    let drawn = |row: &Row| row.cover.starts_with(URL_PREFIX);
    assert_eq!(
        first.iter().map(drawn).collect::<Vec<_>>(),
        [false, true, false, true]
    );
    assert!(matches!(spec(&first[1]).art, Art::Wide(_)));
    assert_eq!(spec(&first[3]).art, Art::None);
    assert_eq!(first[1].seed, Some(spec(&first[1]).look.palette.seed()));
    // The next listing reads no picture again and gives the same addresses.
    let mut again = rows(&games);
    let report = dress_with(&mut again, &mut looks, || None);
    assert_eq!(
        report,
        Report {
            drawn: 2,
            new: 0,
            compared: 0
        }
    );
    assert!(again == first);
}

#[test]
fn a_game_keeps_its_look_whatever_its_pictures_do() {
    let files = Pictures::new("keeps");
    let mut looks = Looks::default();
    let mut dressed = |game: &GameSummary| {
        let mut rows = [Row::new(game)];
        dress_with(&mut rows, &mut looks, || None);
        let [row] = rows;
        row
    };
    let mut added = game("manual-x", "A game");
    added.icon = Some(files.add("red.bmp", &bmp(32, 32, |_, _| 0xd0_2020)));
    let before = dressed(&added);
    let look = spec(&before).look;
    assert_eq!(look.palette, Palette::Red);
    // Another icon, then a wide picture of another colour, then nothing at all.
    added.icon = Some(files.add("blue.bmp", &bmp(32, 32, |_, _| 0x20_40e0)));
    let icon = dressed(&added);
    added.header = Some(files.add("green.bmp", &bmp(460, 215, |_, _| 0x20_a030)));
    let wide = dressed(&added);
    (added.icon, added.header) = (None, None);
    let bare = dressed(&added);
    for row in [&icon, &wide, &bare] {
        assert_eq!(spec(row).look, look);
        assert_ne!(row.cover, before.cover, "another picture: drawn anew");
    }
}

#[test]
fn a_game_without_pictures_takes_the_daemons_colour_or_its_own() {
    let mut blue = game("a", "A");
    blue.seed_color = Some("#3050e0".into());
    let mut rows = [Row::new(&blue), Row::new(&game("b", "B"))];
    dress_with(&mut rows, &mut Looks::default(), || None);
    assert_eq!(spec(&rows[0]).look.palette, Palette::Blue);
    let own = Palette::of_id(mix_hash("colour:b"));
    assert_eq!(spec(&rows[1]).look.palette, own);
}

/// Writes down what a card is drawn with.
#[derive(Default)]
struct Notes {
    calls: Vec<String>,
    pictures: Vec<Rect>,
    texts: Vec<TextBlock>,
    clips: i32,
}

impl Paint for Notes {
    fn scale(&self) -> f64 {
        2.2
    }
    fn fill(&mut self, path: &Outline, ink: palette::Ink) {
        assert!(
            !path.0.is_empty(),
            "nothing to fill after {:?}",
            self.calls.last()
        );
        self.calls.push(format!("fill {ink:06x} {path:?}"));
    }
    fn fill_fade(&mut self, path: &Outline, _: Point, _: Point, _: [(f64, palette::Ink); 3]) {
        self.calls.push(format!("fade {path:?}"));
    }
    fn stroke(&mut self, path: &Outline, ink: palette::Ink, width: f64, _: bool) {
        self.calls
            .push(format!("stroke {ink:06x} {width} {path:?}"));
    }
    fn clip(&mut self, _: &Outline) {
        self.clips += 1;
    }
    fn unclip(&mut self) {
        self.clips -= 1;
        assert!(self.clips >= 0);
    }
    fn picture(&mut self, place: Rect, _: f64) {
        self.pictures.push(place);
        self.calls.push(format!("picture {place:?}"));
    }
    fn text(&mut self, text: &str, block: &TextBlock) {
        self.texts.push(block.clone());
        self.calls.push(format!("text {text} {block:?}"));
    }
}

fn notes(pattern: Pattern, held: Held, dice: u32) -> Notes {
    let mut notes = Notes::default();
    let look = Look {
        pattern,
        palette: Palette::Teal,
        dice,
    };
    scene::draw(&mut notes, look, held, "Bread & Fred");
    assert_eq!(notes.clips, 0, "{pattern:?}: a clip left open");
    notes
}

#[test]
fn every_card_shows_its_picture_whole_and_says_its_name() {
    let inside = |r: &Rect| {
        r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= scene::WIDTH && r.y + r.h <= scene::HEIGHT
    };
    for pattern in Pattern::ALL {
        for id in [0, 1, 2, 3, u32::MAX] {
            let wide = notes(pattern, Held::Wide, id);
            assert_eq!(wide.pictures.len(), 1, "{pattern:?}");
            let r = wide.pictures[0];
            assert!(inside(&r) && r.w > 80.0, "{pattern:?}: {r:?}");
            assert!((r.w / r.h - 460.0 / 215.0).abs() < 1e-6, "{pattern:?}");
            for square in [false, true] {
                let icon = notes(pattern, Held::Icon { square }, id);
                assert_eq!(icon.pictures.len(), 1, "{pattern:?}");
                let r = icon.pictures[0];
                assert!(inside(&r) && (r.w - r.h).abs() < 1e-9, "{pattern:?}: {r:?}");
                assert_eq!(icon.texts.len(), 1, "{pattern:?}: one title");
            }
            let bare = notes(pattern, Held::Nothing, id);
            assert!(bare.pictures.is_empty());
            assert_eq!(bare.texts.len(), 1, "{pattern:?}: one title");
            assert!(inside(&bare.texts[0].place), "{pattern:?}");
        }
    }
}

#[test]
fn a_card_is_drawn_the_same_every_time_and_differs_between_games() {
    for pattern in Pattern::ALL {
        let draw = |dice| notes(pattern, Held::Wide, dice).calls;
        assert_eq!(draw(730), draw(730), "{pattern:?}");
        // Ripples, the gradient, the cassettes and the floppies have nothing to vary.
        let plain = [
            Pattern::Ripples,
            Pattern::Dither,
            Pattern::Cassettes,
            Pattern::Floppies,
        ];
        let kinds: HashSet<_> = (1..30).map(|n| draw(n * 10)).collect();
        assert_eq!(kinds.len() > 1, !plain.contains(&pattern), "{pattern:?}");
    }
}

#[test]
fn the_card_shown_before_a_game_is_added_is_the_one_it_gets() {
    let files = Pictures::new("adopt");
    let icon = files.add("icon.bmp", &bmp(32, 32, |_, _| 0x20_a030));
    let mut added = game("local-a-game", "A game");
    added.icon = Some(icon);
    let row = Row::new(&added);
    let file = r"C:\Games\A Game\game.exe";
    let shown = preview(file, "A game", &row.icon, row.seed);
    let typed = preview(file, "Another title", &row.icon, row.seed);
    let look = look_for_file(file, &Art::of("", &row.icon), row.seed);
    assert_eq!(look.palette, Palette::Green);
    for url in [&shown, &typed] {
        let key = url.strip_prefix(URL_PREFIX).unwrap();
        assert_eq!(spec_of(key).unwrap().look, look);
    }
    // The library lists a game of Steam's and the new one before the daemon's answer comes.
    let mut looks = Looks::default();
    let ready = std::cell::Cell::new(Some(look));
    let mut manual = added.clone();
    manual.provider = "manual".into();
    let mut rows = [Row::new(&game("steam-10", "Other")), Row::new(&manual)];
    dress_with(&mut rows, &mut looks, || ready.take());
    assert_eq!(rows[1].cover, shown, "the very same picture");
    assert_ne!(spec(&rows[0]).look, look);
    // Nothing is expected any more: it keeps the look.
    let mut rows = [Row::new(&manual)];
    dress_with(&mut rows, &mut looks, || None);
    assert_eq!(rows[0].cover, shown);
}
