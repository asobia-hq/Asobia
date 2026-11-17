//! The rows behind the library grid, without Qt: what each row holds, and which rows a search,
//! the filter chips and the sort buttons show, in which order.
//!
//! The bridge (`backend.rs`) turns the result into fine-grained model signals so the grid can
//! animate the cards that stay.

use asobia_rpc::methods::library::{GameSummary, Protection};
use material_colors::color::Argb;

use crate::scheme;

/// Filter chip: installed games only.
pub const FILTER_INSTALLED: i32 = 1;
/// Filter chip: played in the last [`RECENT_DAYS`] days.
pub const FILTER_RECENT: i32 = 2;
/// Filter chip "Steam" switched off: hide games from Steam.
pub const FILTER_NO_STEAM: i32 = 4;

/// Sort buttons: 0 by name, 1 last played first, 2 most played first.
pub const SORT_BY_NAME: i32 = 0;
pub const SORT_RECENT: i32 = 1;
pub const SORT_PLAYTIME: i32 = 2;

pub const RECENT_DAYS: i64 = 30;

/// One game as the grid needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: String,
    /// The title as shown: plain text, control characters replaced, at most
    /// [`MAX_TITLE_CHARS`] characters.
    pub name: String,
    /// The title folded for search (see [`fold`]), computed once.
    pub search_key: String,
    /// Lower case, for sorting by name.
    pub sort_title: String,
    pub provider: String,
    /// The daemon's name for the provider (plain text), empty when it sent none.
    pub provider_name: String,
    pub installed: bool,
    pub playtime_s: u64,
    /// Unix seconds, 0 when never played (QML gets a number).
    pub last_played: f64,
    /// 0..1, the hue of the generated cover (stable per game id).
    pub hue: f64,
    /// Source colour of the game's scheme: the daemon's, or one from `hue`.
    pub seed: Argb,
    /// The protection state as its wire name (`protected`, `stale`, ...).
    pub protection: &'static str,
}

impl Row {
    pub fn new(game: &GameSummary) -> Self {
        let hue = hue_of(&game.id.0);
        let seed = game
            .seed_color
            .as_deref()
            .and_then(scheme::parse_hex)
            .unwrap_or_else(|| scheme::hue_seed(hue));
        let name = crate::plain_text(&game.title, MAX_TITLE_CHARS);
        Self {
            id: game.id.0.clone(),
            search_key: fold(&name),
            name,
            sort_title: game.sort_title.to_lowercase(),
            provider: game.provider.clone(),
            provider_name: game
                .provider_name
                .as_deref()
                .map(|n| crate::plain_text(n, 64))
                .unwrap_or_default(),
            installed: game.installed,
            playtime_s: game.playtime_s,
            last_played: game
                .last_played
                .map_or(0.0, |t| t.as_second() as f64)
                .max(0.0),
            hue,
            seed,
            protection: protection_name(game.protection),
        }
    }

    fn matches(&self, tokens: &[String], flags: i32, recent_after: f64) -> bool {
        if flags & FILTER_NO_STEAM != 0 && self.provider == "steam" {
            return false;
        }
        if flags & FILTER_INSTALLED != 0 && !self.installed {
            return false;
        }
        if flags & FILTER_RECENT != 0 && self.last_played < recent_after {
            return false;
        }
        tokens.iter().all(|t| self.search_key.contains(t.as_str()))
    }
}

/// The longest title the window keeps (a daemon could send megabytes).
pub const MAX_TITLE_CHARS: usize = 300;

/// Text folded for search, on both sides of the comparison: decomposed (NFD), combining
/// marks removed (so "ё" finds "е" and "é" finds "e"), lower case.
pub fn fold(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    use unicode_normalization::char::is_combining_mark;
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// All rows, sorted by name (the order the grid starts in), and how many games were
/// dropped because their id was already taken (the first one wins).
pub fn rows(games: &[GameSummary]) -> (Vec<Row>, usize) {
    let mut seen = std::collections::HashSet::new();
    let mut rows: Vec<Row> = games
        .iter()
        .filter(|g| seen.insert(g.id.0.as_str()))
        .map(Row::new)
        .collect();
    let duplicates = games.len() - rows.len();
    rows.sort_by(|a, b| a.sort_title.cmp(&b.sort_title));
    (rows, duplicates)
}

/// What the grid shows for one search, chip set and sort.
pub struct View {
    /// Indices into the rows, in display order.
    pub visible: Vec<usize>,
    /// For every row: its position in the display order of this sort (filtered or not).
    /// Two lists ordered by rank can be merged in one walk (see the bridge's diff).
    pub rank: Vec<usize>,
}

/// `now` is Unix seconds.
pub fn view(rows: &[Row], query: &str, flags: i32, sort: i32, now: i64) -> View {
    let tokens: Vec<String> = fold(query).split_whitespace().map(str::to_owned).collect();
    let recent_after = now.saturating_sub(RECENT_DAYS * 24 * 3600) as f64;

    let mut order: Vec<usize> = (0..rows.len()).collect();
    match sort {
        SORT_RECENT => order.sort_by(|&a, &b| rows[b].last_played.total_cmp(&rows[a].last_played)),
        SORT_PLAYTIME => order.sort_by_key(|&i| std::cmp::Reverse(rows[i].playtime_s)),
        _ => {}
    }
    let mut rank = vec![0usize; rows.len()];
    for (pos, &i) in order.iter().enumerate() {
        rank[i] = pos;
    }
    let visible = order
        .into_iter()
        .filter(|&i| rows[i].matches(&tokens, flags, recent_after))
        .collect();
    View { visible, rank }
}

pub fn protection_name(p: Protection) -> &'static str {
    match p {
        Protection::Protected => "protected",
        Protection::Stale => "stale",
        Protection::Partial => "partial",
        Protection::UnknownPaths => "unknown_paths",
        Protection::NoSaves => "no_saves",
        Protection::NeedsConfirm => "needs_confirm",
        Protection::Error => "error",
        Protection::Off => "off",
        Protection::Unknown => "unknown",
    }
}

/// A hue in 0..1 from the game id (FNV-1a, spread by the golden ratio), so neighbours in the
/// grid get clearly different generated covers.
fn hue_of(id: &str) -> f64 {
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    ((hash % 1_000_003) as f64 * 0.618_033_988_75).fract()
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_rpc::methods::GameId;
    use jiff::Timestamp;

    fn game(
        id: &str,
        title: &str,
        provider: &str,
        installed: bool,
        hours: u64,
        last: Option<i64>,
    ) -> GameSummary {
        GameSummary {
            id: GameId(id.into()),
            title: title.into(),
            sort_title: title.to_lowercase(),
            provider: provider.into(),
            provider_name: None,
            installed,
            playtime_s: hours * 3600,
            last_played: last.map(|s| Timestamp::from_second(s).unwrap()),
            cover: None,
            seed_color: None,
            protection: Protection::Protected,
        }
    }

    const NOW: i64 = 2_000_000_000;

    fn sample() -> Vec<Row> {
        rows(&[
            game("a", "Bravo", "steam", true, 5, Some(NOW - 3600)),
            game("b", "Alpha", "manual", false, 50, Some(NOW - 90 * 86400)),
            game("c", "Charlie Bravo", "steam", false, 0, None),
        ])
        .0
    }

    #[test]
    fn search_folds_case_and_marks_on_both_sides() {
        let (r, _) = rows(&[
            game("a", "Ёлка Café", "steam", true, 0, None),
            game("b", "ELKA", "steam", true, 0, None),
        ]);
        let find = |q: &str| names(&r, &view(&r, q, 0, SORT_BY_NAME, NOW));
        assert_eq!(find("елка"), ["Ёлка Café"]);
        assert_eq!(find("ЁЛКА cafe"), ["Ёлка Café"]);
        assert_eq!(find("CAFÉ"), ["Ёлка Café"]);
        assert_eq!(find("elka"), ["ELKA"]);
    }

    #[test]
    fn duplicate_ids_keep_the_first_game() {
        let (r, duplicates) = rows(&[
            game("a", "First", "steam", true, 0, None),
            game("a", "Second", "steam", true, 0, None),
        ]);
        assert_eq!(duplicates, 1);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].name, "First");
    }

    #[test]
    fn titles_are_plain_short_and_without_control_characters() {
        let title = format!("A\nB\u{0}{}", "W".repeat(5000));
        let (r, _) = rows(&[game("a", &title, "steam", true, 0, None)]);
        assert!(r[0].name.starts_with("A B "), "{}", &r[0].name[..10]);
        assert_eq!(r[0].name.chars().count(), MAX_TITLE_CHARS);
    }

    fn names(rows: &[Row], v: &View) -> Vec<String> {
        v.visible.iter().map(|&i| rows[i].name.clone()).collect()
    }

    #[test]
    fn sorts_and_filters() {
        let r = sample();
        assert_eq!(
            names(&r, &view(&r, "", 0, SORT_BY_NAME, NOW)),
            ["Alpha", "Bravo", "Charlie Bravo"]
        );
        assert_eq!(
            names(&r, &view(&r, "", 0, SORT_RECENT, NOW)),
            ["Bravo", "Alpha", "Charlie Bravo"]
        );
        assert_eq!(
            names(&r, &view(&r, "", 0, SORT_PLAYTIME, NOW)),
            ["Alpha", "Bravo", "Charlie Bravo"]
        );
        assert_eq!(
            names(&r, &view(&r, "bra", 0, SORT_BY_NAME, NOW)),
            ["Bravo", "Charlie Bravo"]
        );
        assert_eq!(
            names(&r, &view(&r, "", FILTER_INSTALLED, SORT_BY_NAME, NOW)),
            ["Bravo"]
        );
        assert_eq!(
            names(&r, &view(&r, "", FILTER_RECENT, SORT_BY_NAME, NOW)),
            ["Bravo"]
        );
        assert_eq!(
            names(&r, &view(&r, "", FILTER_NO_STEAM, SORT_BY_NAME, NOW)),
            ["Alpha"]
        );
    }

    #[test]
    fn rank_covers_hidden_rows_too() {
        let r = sample();
        let v = view(&r, "alpha", 0, SORT_BY_NAME, NOW);
        assert_eq!(v.rank, [0, 1, 2]);
        assert_eq!(v.visible, [0]);
    }

    #[test]
    fn hue_is_stable_and_in_range() {
        let a = hue_of("steam-900001");
        assert_eq!(a, hue_of("steam-900001"));
        assert!((0.0..1.0).contains(&a));
        assert_ne!(a, hue_of("steam-900002"));
    }
}
