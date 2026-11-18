//! The rows behind the library grid, without Qt: what each row holds, and which rows a search,
//! the filters and the sort buttons show, in which order. The window's filter sheet asks here
//! too: which stores the library has games from, and how many games a choice would show.
//!
//! The bridge (`backend.rs`) turns the result into fine-grained model signals so the grid can
//! animate the cards that stay.

use asobia_rpc::methods::library::{GameSummary, Protection};
use material_colors::color::Argb;

use crate::scheme;

/// Filter flag: installed games only.
pub const FILTER_INSTALLED: i32 = 1;
/// Filter flag: played in the last [`RECENT_DAYS`] days.
pub const FILTER_RECENT: i32 = 2;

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
    /// The trailer as a URL the player takes (`file:///...` or `https://...`), empty when
    /// there is none or the daemon sent something the window does not play ([`trailer_url`]).
    pub trailer: String,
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
            trailer: game
                .trailer
                .as_deref()
                .and_then(trailer_url)
                .unwrap_or_default(),
        }
    }

    fn matches(&self, tokens: &[String], filter: &Filter, recent_after: f64) -> bool {
        let flags = filter.flags;
        if !filter.stores.is_empty() && !filter.stores.contains(&self.provider) {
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

/// The longest trailer location the window takes.
pub const MAX_TRAILER_CHARS: usize = 2048;

/// The daemon's trailer location as a URL the player may open, or `None`: an `https://` URL
/// with a host, a `file:///` URL, or an absolute local path (made a `file:` URL here, with
/// the characters that would end or change a URL percent-encoded). Anything else (other
/// schemes such as `http:` or `qrc:`, relative paths, control characters, more than
/// [`MAX_TRAILER_CHARS`]) is not played: the protocol allows only these
/// (`docs/spec/ipc.md`, "Trailers").
pub fn trailer_url(raw: &str) -> Option<String> {
    if raw.is_empty()
        || raw.chars().count() > MAX_TRAILER_CHARS
        || raw.chars().any(char::is_control)
    {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("https://") {
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        return (!host.is_empty() && !raw.contains(char::is_whitespace)).then(|| raw.to_string());
    }
    if lower.starts_with("file:///") {
        return Some(raw.to_string());
    }
    // Not a URL, not relative, not a network share (\\server\share): the media cache is local.
    if lower.contains("://")
        || raw.starts_with("\\\\")
        || raw.starts_with("//")
        || !std::path::Path::new(raw).is_absolute()
    {
        return None;
    }
    let mut url = String::from("file:///");
    for c in raw.trim_start_matches(['/', '\\']).chars() {
        match c {
            '\\' => url.push('/'),
            '%' => url.push_str("%25"),
            '#' => url.push_str("%23"),
            '?' => url.push_str("%3F"),
            ' ' => url.push_str("%20"),
            _ => url.push(c),
        }
    }
    Some(url)
}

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

/// The filters of the library: flags ([`FILTER_INSTALLED`], [`FILTER_RECENT`]) and the stores
/// (provider ids) whose games are shown. No stores means every store, as no flags means every
/// game.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filter {
    pub flags: i32,
    pub stores: Vec<String>,
}

/// The stores (providers) the library has games from, as (id, name): the most games first,
/// then by id. The name is the daemon's (plain text), empty when it sent none.
pub fn stores(rows: &[Row]) -> Vec<(String, String)> {
    let mut found: Vec<(String, String, usize)> = Vec::new();
    for row in rows {
        match found.iter_mut().find(|(id, _, _)| *id == row.provider) {
            Some((_, name, games)) => {
                *games += 1;
                if name.is_empty() {
                    name.clone_from(&row.provider_name);
                }
            }
            None => found.push((row.provider.clone(), row.provider_name.clone(), 1)),
        }
    }
    found.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    found.into_iter().map(|(id, name, _)| (id, name)).collect()
}

/// How many games a search and filters would show (the sort does not change it).
pub fn count(rows: &[Row], query: &str, filter: &Filter, now: i64) -> usize {
    let tokens = tokens_of(query);
    let after = recent_after(now);
    rows.iter()
        .filter(|r| r.matches(&tokens, filter, after))
        .count()
}

fn tokens_of(query: &str) -> Vec<String> {
    fold(query).split_whitespace().map(str::to_owned).collect()
}

/// Unix seconds: games last played after this count as played recently.
fn recent_after(now: i64) -> f64 {
    now.saturating_sub(RECENT_DAYS * 24 * 3600) as f64
}

/// What the grid shows for one search, set of filters and sort.
pub struct View {
    /// Indices into the rows, in display order.
    pub visible: Vec<usize>,
    /// For every row: its position in the display order of this sort (filtered or not).
    /// Two lists ordered by rank can be merged in one walk (see the bridge's diff).
    pub rank: Vec<usize>,
}

/// `now` is Unix seconds.
pub fn view(rows: &[Row], query: &str, filter: &Filter, sort: i32, now: i64) -> View {
    let tokens = tokens_of(query);
    let after = recent_after(now);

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
        .filter(|&i| rows[i].matches(&tokens, filter, after))
        .collect();
    View { visible, rank }
}

/// How many contiguous remove and insert batches turn the shown rows `old` into `new` (both
/// ordered by `rank`), counted the way the bridge's diff makes them. Each batch is a model
/// signal the grid handles on its own, so a change that cuts the list into thousands of
/// pieces (one store of two that alternate, in a big library) is better shown as a reset.
pub fn diff_batches(old: &[usize], new: &[usize], rank: &[usize]) -> usize {
    let (mut i, mut j, mut batches) = (0usize, 0usize, 0usize);
    // The kind of the batch being made: Some(true) removing, Some(false) inserting.
    let mut run: Option<bool> = None;
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            i += 1;
            j += 1;
            run = None;
            continue;
        }
        let remove = j >= new.len() || (i < old.len() && rank[old[i]] < rank[new[j]]);
        if run != Some(remove) {
            batches += 1;
            run = Some(remove);
        }
        if remove {
            i += 1;
        } else {
            j += 1;
        }
    }
    batches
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
            trailer: None,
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
        let find = |q: &str| names(&r, &view(&r, q, &Filter::default(), SORT_BY_NAME, NOW));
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

    fn flags(flags: i32) -> Filter {
        Filter {
            flags,
            stores: Vec::new(),
        }
    }

    fn only(stores: &[&str]) -> Filter {
        Filter {
            flags: 0,
            stores: stores.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn sorts_and_filters() {
        let r = sample();
        let all = Filter::default();
        assert_eq!(
            names(&r, &view(&r, "", &all, SORT_BY_NAME, NOW)),
            ["Alpha", "Bravo", "Charlie Bravo"]
        );
        assert_eq!(
            names(&r, &view(&r, "", &all, SORT_RECENT, NOW)),
            ["Bravo", "Alpha", "Charlie Bravo"]
        );
        assert_eq!(
            names(&r, &view(&r, "", &all, SORT_PLAYTIME, NOW)),
            ["Alpha", "Bravo", "Charlie Bravo"]
        );
        assert_eq!(
            names(&r, &view(&r, "bra", &all, SORT_BY_NAME, NOW)),
            ["Bravo", "Charlie Bravo"]
        );
        assert_eq!(
            names(
                &r,
                &view(&r, "", &flags(FILTER_INSTALLED), SORT_BY_NAME, NOW)
            ),
            ["Bravo"]
        );
        assert_eq!(
            names(&r, &view(&r, "", &flags(FILTER_RECENT), SORT_BY_NAME, NOW)),
            ["Bravo"]
        );
        assert_eq!(
            names(&r, &view(&r, "", &only(&["manual"]), SORT_BY_NAME, NOW)),
            ["Alpha"]
        );
        assert_eq!(
            names(
                &r,
                &view(&r, "", &only(&["steam", "manual"]), SORT_BY_NAME, NOW)
            ),
            ["Alpha", "Bravo", "Charlie Bravo"]
        );
        assert!(
            view(&r, "", &only(&["gone"]), SORT_BY_NAME, NOW)
                .visible
                .is_empty()
        );
    }

    #[test]
    fn count_is_the_length_of_the_view() {
        let r = sample();
        for filter in [
            Filter::default(),
            flags(FILTER_INSTALLED),
            flags(FILTER_INSTALLED | FILTER_RECENT),
            only(&["steam"]),
            Filter {
                flags: FILTER_INSTALLED,
                stores: vec!["manual".into()],
            },
        ] {
            for query in ["", "bra", "zzz"] {
                assert_eq!(
                    count(&r, query, &filter, NOW),
                    view(&r, query, &filter, SORT_RECENT, NOW).visible.len(),
                    "{query:?} {filter:?}"
                );
            }
        }
    }

    #[test]
    fn stores_come_from_the_data_most_games_first() {
        let mut games = vec![
            game("a", "A", "manual", true, 0, None),
            game("b", "B", "steam", true, 0, None),
            game("c", "C", "steam", true, 0, None),
            game("d", "D", "plugin.example", true, 0, None),
        ];
        games[3].provider_name = Some("Example".into());
        let (r, _) = rows(&games);
        assert_eq!(
            stores(&r),
            [
                ("steam".to_owned(), String::new()),
                ("manual".to_owned(), String::new()),
                ("plugin.example".to_owned(), "Example".to_owned()),
            ]
        );
        assert!(stores(&[]).is_empty());
    }

    #[test]
    fn diff_batches_count_runs_of_removes_and_inserts() {
        let rank: Vec<usize> = (0..10).collect();
        assert_eq!(diff_batches(&[0, 1, 2], &[0, 1, 2], &rank), 0);
        assert_eq!(diff_batches(&[0, 1, 2, 3], &[0, 3], &rank), 1);
        assert_eq!(diff_batches(&[0, 3], &[0, 1, 2, 3], &rank), 1);
        // Every other row back: one insert per gap.
        assert_eq!(
            diff_batches(&[0, 2, 4, 6], &[0, 1, 2, 3, 4, 5, 6, 7], &rank),
            4
        );
        // A removal right before an insertion at the same place: two batches.
        assert_eq!(diff_batches(&[0, 1, 3], &[0, 2, 3], &rank), 2);
        assert_eq!(diff_batches(&[], &[0, 1], &rank), 1);
        assert_eq!(diff_batches(&[0, 1], &[], &rank), 1);
    }

    #[test]
    fn rank_covers_hidden_rows_too() {
        let r = sample();
        let v = view(&r, "alpha", &Filter::default(), SORT_BY_NAME, NOW);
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

    #[test]
    fn trailers_are_local_files_or_https_only() {
        let ok =
            |raw: &str, want: &str| assert_eq!(trailer_url(raw).as_deref(), Some(want), "{raw:?}");
        let no = |raw: &str| assert_eq!(trailer_url(raw), None, "{raw:?}");
        ok(
            "https://cdn.example/t/1.mp4?x=1",
            "https://cdn.example/t/1.mp4?x=1",
        );
        ok("HTTPS://cdn.example/a.webm", "HTTPS://cdn.example/a.webm");
        ok("file:///media/t.mp4", "file:///media/t.mp4");
        #[cfg(windows)]
        ok(
            r"D:\media cache\50% #1?.mp4",
            "file:///D:/media%20cache/50%25%20%231%3F.mp4",
        );
        #[cfg(not(windows))]
        ok(
            "/media cache/50% #1?.mp4",
            "file:///media%20cache/50%25%20%231%3F.mp4",
        );
        for bad in [
            "",
            "http://127.0.0.1:9/beacon.mp4",
            "https://",
            "https:///no-host",
            "https://a b/c.mp4",
            "qrc:/qt/qml/Asobia/Kit/qml/VideoLayer.qml",
            "javascript:alert(1)",
            "file://server/share/t.mp4",
            r"\\server\share\t.mp4",
            "//server/share/t.mp4",
            "media/t.mp4",
            "t.mp4",
            "file:///media/t\n.mp4",
        ] {
            no(bad);
        }
        no(&format!(
            "https://cdn.example/{}",
            "a".repeat(MAX_TRAILER_CHARS)
        ));
        // From the protocol into the row.
        let mut g = game("a", "A", "steam", true, 0, None);
        g.trailer = Some("http://example.com/t.mp4".into());
        assert_eq!(Row::new(&g).trailer, "");
        g.trailer = Some("file:///t.mp4".into());
        assert_eq!(Row::new(&g).trailer, "file:///t.mp4");
    }
}
