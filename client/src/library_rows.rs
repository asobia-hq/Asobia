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
    pub name: String,
    /// Lower case, for search and for sorting by name.
    pub sort_title: String,
    pub provider: String,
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
        Self {
            id: game.id.0.clone(),
            name: game.title.clone(),
            sort_title: game.sort_title.to_lowercase(),
            provider: game.provider.clone(),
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
        let name = self.name.to_lowercase();
        tokens.iter().all(|t| name.contains(t.as_str()))
    }
}

/// All rows, sorted by name (the order the grid starts in).
pub fn rows(games: &[GameSummary]) -> Vec<Row> {
    let mut rows: Vec<Row> = games.iter().map(Row::new).collect();
    rows.sort_by(|a, b| a.sort_title.cmp(&b.sort_title));
    rows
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
    let tokens: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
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
