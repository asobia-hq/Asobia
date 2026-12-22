//! The rows behind the library grid, without Qt: what each row holds, and which rows a search,
//! the filters and the sort buttons show, in which order. The window's filter sheet asks here
//! too: which stores and accounts the library has games from, and how many games a choice
//! would show.
//!
//! The bridge (`backend.rs`) turns the result into fine-grained model signals so the grid can
//! animate the cards that stay.

use asobia_rpc::methods::library::{GameSummary, InstallBlock, PlayState, Protection};
use material_colors::color::Argb;

use crate::scheme;

/// Filter flag: installed games only.
pub const FILTER_INSTALLED: i32 = 1;
/// Filter flag: played in the last [`RECENT_DAYS`] days.
pub const FILTER_RECENT: i32 = 2;
/// Filter flag: also the games the user hid from the library (the daemon sends them
/// marked, protocol 1.6); without it they are out of the grid.
pub const FILTER_HIDDEN: i32 = 4;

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
    /// 0..1, the hue of a game without a colour of its own (stable per game id).
    pub hue: f64,
    /// The daemon's source colour for the game's scheme, if it sent one. Without it the window
    /// takes one from the cover (`cover_seed.rs`), or from `hue` when there is no cover.
    pub seed: Option<Argb>,
    /// The protection state as its wire name (`protected`, `stale`, ...).
    pub protection: &'static str,
    /// The trailer as a URL the player takes (`file:///...` or `https://...`), empty when
    /// there is none or the daemon sent something the window does not play ([`trailer_url`]).
    pub trailer: String,
    /// The cover as a `file:` URL of a local picture, empty when there is none or the daemon
    /// sent something else ([`cover_url`]): the card then draws one from the title.
    pub cover: String,
    /// The program's icon of a game added by hand (protocol 1.5) as a `file:` URL, under the
    /// cover's rules ([`cover_url`]); empty for none. A card drawn for the game shows it (`card_art`).
    pub icon: String,
    /// The store's wide picture as a `file:` URL, under the cover's rules; empty for none. A
    /// game without a real cover is drawn a card around it (`card_art`), whose address then
    /// takes the place of [`Row::cover`].
    pub header: String,
    /// The store accounts of this computer that have the game, as the daemon ordered them
    /// (played first), at most [`MAX_GAME_ACCOUNTS`] with distinct keys.
    pub accounts: Vec<AccountRow>,
    /// What the daemon does with the game now, as its wire name (`idle`, `launching`,
    /// `running`, `exiting`; protocol 1.4), kept up to date by `game.state` events.
    pub play_state: &'static str,
    /// The user hid the game from the library (protocol 1.6): the row is out of the grid
    /// unless the "show hidden" filter is on, and its card's menu offers to bring it back.
    pub hidden: bool,
    /// Why a game that is not installed has no Download, as its wire name (`later`,
    /// `folder_missing`, `unfinished`, `store_missing`, `other`; protocol 1.15); empty when Download is offered
    /// (or the game is installed).
    pub install_block: &'static str,
    /// The install engine of Asobia that installed the game (protocol 1.16), such as
    /// `legendary`: the card menu offers to remove it from the disk only then. Empty for
    /// none, and for a word that is not a plain engine id ([`engine_id`]).
    pub installed_by: String,
}

/// One account of a game, as the window shows it.
#[derive(Clone, PartialEq)]
pub struct AccountRow {
    /// The daemon's opaque key (the filter's value), at most [`MAX_ACCOUNT_KEY_CHARS`].
    pub key: String,
    /// Plain one-line text ([`account_name`]); empty when the daemon sent none.
    pub name: String,
    /// The account's avatar as a `file:` URL of a local picture, under the
    /// cover's rules ([`cover_url`]); empty when there is none.
    pub avatar: String,
    pub played: bool,
    pub playtime_s: u64,
}

/// Never prints the name (personal data; it must not reach a log through `{:?}`).
impl std::fmt::Debug for AccountRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountRow")
            .field("key", &self.key)
            .field("played", &self.played)
            .field("playtime_s", &self.playtime_s)
            .finish_non_exhaustive()
    }
}

/// The most accounts the window keeps per game (the daemon sends at most as many).
pub const MAX_GAME_ACCOUNTS: usize = 16;
/// The longest account key the window takes; a longer one drops the account.
pub const MAX_ACCOUNT_KEY_CHARS: usize = 64;
/// The longest account name the window keeps.
pub const MAX_ACCOUNT_NAME_CHARS: usize = 64;

/// An account name from the daemon made safe to show: one plain line (control characters
/// become spaces, see `plain_text`), without the invisible characters that reorder or hide
/// text (bidi controls, zero-width marks), spaces joined, at most [`MAX_ACCOUNT_NAME_CHARS`].
/// The daemon cleans names the same way; the window does not rely on it.
pub fn account_name(raw: &str) -> String {
    use unicode_normalization::char::is_combining_mark;
    let plain = crate::plain_text(raw, MAX_ACCOUNT_NAME_CHARS * 4);
    // Invisible and blank-drawing characters out; at most MAX_MARKS_PER_LETTER combining
    // marks on one letter, none without one.
    let mut visible = String::new();
    let mut marks = 0;
    let mut after_letter = false;
    for c in plain.chars().filter(|&c| !is_invisible(c)) {
        if is_combining_mark(c) {
            if after_letter && marks < MAX_MARKS_PER_LETTER {
                visible.push(c);
                marks += 1;
            }
            continue;
        }
        after_letter = !c.is_whitespace();
        marks = 0;
        visible.push(c);
    }
    let joined = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = joined.chars().take(MAX_ACCOUNT_NAME_CHARS).collect();
    short.trim_end().to_owned()
}

/// The most combining marks kept on one letter (more stack into a tower over the lines around).
pub const MAX_MARKS_PER_LETTER: usize = 2;

/// Characters that hide or reorder the text around them, or draw nothing: such format
/// characters (Unicode Cf), Hangul fillers, the blank Braille pattern, the combining grapheme
/// joiner and variation selectors. A name of only these shows as "Unnamed account".
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{AD}'
            | '\u{34F}'
            | '\u{61C}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

/// The accounts of a game as the daemon sent them: odd keys (empty, too long, control
/// characters or spaces, a key twice) dropped, at most [`MAX_GAME_ACCOUNTS`].
fn account_rows(game: &GameSummary) -> Vec<AccountRow> {
    let mut out: Vec<AccountRow> = Vec::new();
    for account in &game.accounts {
        if out.len() == MAX_GAME_ACCOUNTS {
            break;
        }
        let key = &account.key;
        if key.is_empty()
            || key.chars().count() > MAX_ACCOUNT_KEY_CHARS
            || key.chars().any(|c| c.is_control() || c.is_whitespace())
            || out.iter().any(|a| &a.key == key)
        {
            continue;
        }
        out.push(AccountRow {
            key: key.clone(),
            name: account
                .name
                .as_deref()
                .map(account_name)
                .unwrap_or_default(),
            avatar: account
                .avatar
                .as_deref()
                .and_then(cover_url)
                .unwrap_or_default(),
            played: account.played,
            playtime_s: account.playtime_s,
        });
    }
    out
}

impl Row {
    pub fn new(game: &GameSummary) -> Self {
        let seed = game.seed_color.as_deref().and_then(scheme::parse_hex);
        let icon = game.icon.as_deref().and_then(cover_url).unwrap_or_default();
        // A game with the program's icon wears the icon's colour.
        let hue = match seed {
            Some(seed) if !icon.is_empty() => scheme::hue_of(seed),
            _ => hue_of(&game.id.0),
        };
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
            cover: game
                .cover
                .as_deref()
                .and_then(cover_url)
                .unwrap_or_default(),
            icon,
            header: game
                .header
                .as_deref()
                .and_then(cover_url)
                .unwrap_or_default(),
            accounts: account_rows(game),
            play_state: play_state_name(game.state),
            hidden: game.hidden,
            // An installed game keeps only "start_later" (Asobia downloaded it but cannot
            // start it yet): Play must not be promised. Every other reason is about Download.
            install_block: match (game.installed, game.install_block) {
                (true, Some(InstallBlock::StartLater)) => "start_later",
                (true, _) => "",
                (false, block) => block.map_or("", install_block_name),
            },
            installed_by: game
                .installed_by
                .as_deref()
                .filter(|e| engine_id(e))
                .unwrap_or_default()
                .to_owned(),
        }
    }

    fn matches(&self, tokens: &[String], filter: &Filter, recent_after: f64) -> bool {
        let flags = filter.flags;
        if !filter.stores.is_empty() && !filter.stores.contains(&self.provider) {
            return false;
        }
        if !filter.accounts.is_empty()
            && !self
                .accounts
                .iter()
                .any(|a| filter.accounts.contains(&a.key))
        {
            return false;
        }
        if self.accounts.is_empty() && self.provider == "epic" && filter.hide_unassigned_epic {
            return false;
        }
        if !filter.hidden.is_empty()
            && !self.accounts.is_empty()
            && self.accounts.iter().all(|a| filter.hidden.contains(&a.key))
        {
            return false;
        }
        if flags & FILTER_INSTALLED != 0 && !self.installed {
            return false;
        }
        if flags & FILTER_RECENT != 0 && self.last_played < recent_after {
            return false;
        }
        if flags & FILTER_HIDDEN == 0 && self.hidden {
            return false;
        }
        tokens.iter().all(|t| self.search_key.contains(t.as_str()))
    }
}

/// The longest title the window keeps (a daemon could send megabytes).
pub const MAX_TITLE_CHARS: usize = 300;

/// The longest trailer location the window takes.
pub const MAX_TRAILER_CHARS: usize = 2048;

/// The daemon's trailer as a URL the player may open, or `None`: only the absolute local path
/// of a file in the daemon's media cache, made a `file:` URL here (see [`local_file_url`]).
/// Never a URL of any scheme: the window opens no network connection (red team H1: Qt's
/// FFmpeg checks no certificate and follows a playlist anywhere), and a `file:` URL could name
/// a network share in disguise (`file:////server/share`, `file://localhost/C$/...`), which
/// would send the user's credentials there (`docs/spec/ipc.md`, "Trailers").
pub fn trailer_url(raw: &str) -> Option<String> {
    local_file_url(raw)
}

/// An absolute local path as a `file:` URL, with the characters that would end or change a
/// URL percent-encoded; `None` for anything else: a URL (`://`, `file:`), a network share or
/// device path (`\\server`, `//server`, `\\?\`), a relative path, a Windows device name such
/// as `CON`, control characters, more than [`MAX_TRAILER_CHARS`].
pub fn local_file_url(raw: &str) -> Option<String> {
    if raw.is_empty()
        || raw.chars().count() > MAX_TRAILER_CHARS
        || raw.chars().any(char::is_control)
    {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    if lower.contains("://")
        || lower.starts_with("file:")
        || raw.starts_with("\\\\")
        || raw.starts_with("//")
        || raw.starts_with("\\/")
        || raw.starts_with("/\\")
        || asobia_platform::host::has_device_name(raw)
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

/// The daemon's cover as a URL the window may load, or `None`. Only an absolute local path
/// (made a `file:` URL the way [`trailer_url`] makes one): never a URL, so the window fetches
/// nothing from the network and no `file:` URL can name a network share in disguise
/// (`file:////server/...`), never a network share or device path itself (opening one sends
/// the user's credentials to that server), never a Windows device name such as `CON`, and
/// never control characters or more than [`MAX_TRAILER_CHARS`] (`docs/spec/ipc.md`,
/// "Covers").
pub fn cover_url(raw: &str) -> Option<String> {
    local_file_url(raw)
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
    rows.sort_by(|a, b| name_order(&a.sort_title, &b.sort_title));
    (rows, duplicates)
}

/// The order of two sort titles as a person sorts names: a run of digits counts as the number
/// it is, so "Garden 2" comes before "Garden 10" and "102" before "1014" (a plain comparison put
/// part 10 before part 2, the design review 06.12.2026). Equal numbers written differently
/// ("7" and "007") fall back to the plain comparison, so the order is total and stable.
pub fn name_order(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a, b);
    while let (Some(cx), Some(cy)) = (x.chars().next(), y.chars().next()) {
        if cx.is_ascii_digit() && cy.is_ascii_digit() {
            let run_x = x.len() - x.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let run_y = y.len() - y.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let (num_x, num_y) = (
                x[..run_x].trim_start_matches('0'),
                y[..run_y].trim_start_matches('0'),
            );
            // More digits (leading zeros left out) is a bigger number; as many, the digits say.
            let order = num_x.len().cmp(&num_y.len()).then_with(|| num_x.cmp(num_y));
            if order != Ordering::Equal {
                return order;
            }
            x = &x[run_x..];
            y = &y[run_y..];
        } else {
            if cx != cy {
                return cx.cmp(&cy);
            }
            x = &x[cx.len_utf8()..];
            y = &y[cy.len_utf8()..];
        }
    }
    x.len().cmp(&y.len()).then_with(|| a.cmp(b))
}

/// The filters of the library: flags ([`FILTER_INSTALLED`], [`FILTER_RECENT`],
/// [`FILTER_HIDDEN`]), the stores (provider ids) whose games are shown, and the accounts
/// (keys) whose games are shown (a game any of them has). No stores means every store, no
/// accounts every account, as no flags means every game. `hidden` are the accounts the
/// settings hide (`library.hidden_accounts`): a game that only they have is not shown; a
/// game no account is known for stays unless all connected Epic profiles are hidden
/// and it is an Epic game. A game the user hid from the library is shown
/// only with [`FILTER_HIDDEN`] (a different thing: a game, not an account).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filter {
    pub flags: i32,
    pub stores: Vec<String>,
    pub accounts: Vec<String>,
    pub hidden: Vec<String>,
    pub hide_unassigned_epic: bool,
}

impl Filter {
    /// Settings affect both the grid and the count in the filter dialog. The Epic
    /// launcher's own games may have no known owner, especially on older profiles.
    pub fn hide_accounts(&mut self, hidden: &[String], epic: &[String]) {
        self.hidden = hidden.to_vec();
        self.hide_unassigned_epic = !epic.is_empty() && epic.iter().all(|key| hidden.contains(key));
    }
}

/// The accounts the library's games have, as (key, name): the most games first, then by key.
/// The name is the first one the daemon sent for the key, empty when it sent none.
pub fn accounts(rows: &[Row]) -> Vec<(String, String)> {
    let mut found: Vec<(String, String, usize)> = Vec::new();
    for account in rows.iter().flat_map(|r| &r.accounts) {
        match found.iter_mut().find(|(key, _, _)| *key == account.key) {
            Some((_, name, games)) => {
                *games += 1;
                if name.is_empty() {
                    name.clone_from(&account.name);
                }
            }
            None => found.push((account.key.clone(), account.name.clone(), 1)),
        }
    }
    found.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    found
        .into_iter()
        .map(|(key, name, _)| (key, name))
        .collect()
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

/// One move of rows, as `QAbstractItemModel::beginMoveRows` takes it: the rows
/// `first..first + count` go before row `to` of the list as it is before this move (`to` is
/// never inside `first..=first + count`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Move {
    pub first: usize,
    pub count: usize,
    pub to: usize,
}

/// Applies one [`Move`] to a list, the way the model does.
pub fn apply_move<T>(list: &mut Vec<T>, m: Move) {
    let block: Vec<T> = list.drain(m.first..m.first + m.count).collect();
    let at = if m.to > m.first { m.to - m.count } else { m.to };
    list.splice(at..at, block);
}

/// The moves that turn the shown rows `old` into `new`, the same rows in another order (a
/// new sort), so the grid can fly every card that stays in view to its new place instead of
/// starting over. `None` when the two lists do not hold the same rows, or when it takes more
/// than `max` moves (each move is a model signal the grid handles on its own; past a point a
/// reset is faster, see the bridge).
///
/// The rows of the longest run that is already in the new order (the longest increasing
/// subsequence of their new positions) stay put; every other row moves once, right after
/// the row that comes before it in the new order. Rows that move together and stand together
/// move as one block.
pub fn sort_moves(old: &[usize], new: &[usize], max: usize) -> Option<Vec<Move>> {
    if old.len() != new.len() {
        return None;
    }
    let n = new.len();
    let size = old.iter().chain(new).max().map_or(0, |&m| m + 1);
    let mut target = vec![usize::MAX; size];
    for (pos, &row) in new.iter().enumerate() {
        if target[row] != usize::MAX {
            return None; // a row twice
        }
        target[row] = pos;
    }
    let mut seen = vec![false; size];
    for &row in old {
        if target[row] == usize::MAX || seen[row] {
            return None;
        }
        seen[row] = true;
    }
    // Every place where the next row of the new order is not the next row of the old one
    // must be mended, and one move mends at most three of them (it takes a block out between
    // two rows and puts it between two others): so far too many moves show here, in one pass,
    // before working out the moves (which costs n per move).
    let mut old_pos = vec![0usize; size];
    for (pos, &row) in old.iter().enumerate() {
        old_pos[row] = pos;
    }
    let breaks = new
        .windows(2)
        .filter(|w| old_pos[w[1]] != old_pos[w[0]] + 1)
        .count()
        + usize::from(new.first().is_some_and(|&r| old_pos[r] != 0));
    if breaks.div_ceil(3) > max {
        return None;
    }
    let stay = longest_in_order(old, &target, size);
    let mut cur = old.to_vec();
    let mut moves = Vec::new();
    let mut j = 0;
    while j < n {
        let row = new[j];
        if stay[row] {
            j += 1;
            continue;
        }
        let at = position(&cur, row);
        let mut count = 1;
        while j + count < n
            && !stay[new[j + count]]
            && at + count < cur.len()
            && cur[at + count] == new[j + count]
        {
            count += 1;
        }
        let to = if j == 0 {
            0
        } else {
            position(&cur, new[j - 1]) + 1
        };
        if to != at {
            let m = Move {
                first: at,
                count,
                to,
            };
            apply_move(&mut cur, m);
            moves.push(m);
            if moves.len() > max {
                return None;
            }
        }
        j += count;
    }
    debug_assert_eq!(cur, new);
    Some(moves)
}

fn position(list: &[usize], row: usize) -> usize {
    list.iter().position(|&r| r == row).unwrap_or(list.len())
}

/// For every row id: whether it is in the longest run of `old` whose `target` positions
/// increase (patience sorting, n log n).
fn longest_in_order(old: &[usize], target: &[usize], size: usize) -> Vec<bool> {
    // tails[k]: index into `old` of the smallest tail of a run of length k + 1.
    let mut tails: Vec<usize> = Vec::new();
    let mut before = vec![usize::MAX; old.len()];
    for (i, &row) in old.iter().enumerate() {
        let t = target[row];
        let k = tails.partition_point(|&e| target[old[e]] < t);
        if k > 0 {
            before[i] = tails[k - 1];
        }
        if k == tails.len() {
            tails.push(i);
        } else {
            tails[k] = i;
        }
    }
    let mut stay = vec![false; size];
    let mut i = tails.last().copied().unwrap_or(usize::MAX);
    while i != usize::MAX {
        stay[old[i]] = true;
        i = before[i];
    }
    stay
}

/// A play state's wire name; one this window does not know reads as `idle` (a newer
/// daemon's state never keeps the Play button away).
pub fn play_state_name(state: PlayState) -> &'static str {
    match state {
        PlayState::Launching => "launching",
        PlayState::Running => "running",
        PlayState::Exiting => "exiting",
        PlayState::Idle | PlayState::Unknown => "idle",
    }
}

/// An install engine's id as the window takes it: 1 to 32 of `a-z`, `0-9`, `_`, `-`.
pub fn engine_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// The wire name of a reason why a game has no Download (protocol 1.15).
pub fn install_block_name(block: InstallBlock) -> &'static str {
    match block {
        InstallBlock::Later => "later",
        InstallBlock::FolderMissing => "folder_missing",
        InstallBlock::Unfinished => "unfinished",
        InstallBlock::StoreMissing => "store_missing",
        InstallBlock::SignIn => "sign_in",
        InstallBlock::StartLater => "start_later",
        InstallBlock::Other => "other",
    }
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
        Protection::Known => "known",
        Protection::Online => "online",
        Protection::Unknown => "unknown",
    }
}

/// A hue in 0..1 from the game id (FNV-1a, spread by the golden ratio), so neighbours in the
/// grid get clearly different colours.
fn hue_of(id: &str) -> f64 {
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    ((hash % 1_000_003) as f64 * 0.618_033_988_75).fract()
}

/// Whether a notification is the daemon's `library.changed` (protocol 1.11): the games
/// changed without a request, so the window lists again.
pub fn is_library_changed(event: &asobia_rpc::Notification) -> bool {
    event
        .event::<asobia_rpc::methods::events::LibraryChangedEvent>()
        .is_some_and(|parsed| parsed.is_ok())
}

/// What a listing taken after `library.changed` does to the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    /// The same games in the same places (only their fields moved, say the play time): the
    /// cards stay and only their data is read again, so the scroll position holds.
    InPlace,
    /// Games came or went, or changed their places: the grid starts over (the window keeps
    /// the scroll position across it).
    Restart,
}

/// How to show `new_visible` (of `new_rows`) in place of `old_visible` (of `old_rows`).
pub fn refresh_kind(
    old_rows: &[Row],
    old_visible: &[usize],
    new_rows: &[Row],
    new_visible: &[usize],
) -> Refresh {
    let same = old_visible.len() == new_visible.len()
        && old_visible.iter().zip(new_visible).all(|(&a, &b)| {
            match (old_rows.get(a), new_rows.get(b)) {
                (Some(old), Some(new)) => old.id == new.id,
                _ => false,
            }
        });
    if same {
        Refresh::InPlace
    } else {
        Refresh::Restart
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_rpc::methods::GameId;
    use asobia_rpc::methods::library::GameAccount;
    use jiff::Timestamp;

    #[test]
    fn names_sort_with_numbers_as_numbers() {
        let mut names = vec![
            "clockwork garden 1014",
            "clockwork garden 102",
            "clockwork garden 2",
            "clockwork garden",
            "clockwork garden 10",
            "clockwork garden 007",
            "clockwork garden 7",
            "ёлка 2",
            "ёлка 10",
            "a2b10",
            "a2b9",
        ];
        names.sort_by(|a, b| name_order(a, b));
        assert_eq!(
            names,
            [
                "a2b9",
                "a2b10",
                "clockwork garden",
                "clockwork garden 2",
                "clockwork garden 007",
                "clockwork garden 7",
                "clockwork garden 10",
                "clockwork garden 102",
                "clockwork garden 1014",
                "ёлка 2",
                "ёлка 10",
            ]
        );
        // A total order: equal only for the same text.
        assert_eq!(name_order("x 7", "x 007"), name_order("x 7", "x 007"));
        assert_ne!(name_order("x 7", "x 007"), std::cmp::Ordering::Equal);
        assert_eq!(name_order("x 7", "x 7"), std::cmp::Ordering::Equal);
    }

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
            accounts: Vec::new(),
            icon: None,
            header: None,
            state: PlayState::Idle,
            hidden: false,
            install_block: None,
            installed_by: None,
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

    fn shown(rows: &[Row]) -> Vec<usize> {
        view(rows, "", &Filter::default(), SORT_BY_NAME, NOW).visible
    }

    #[test]
    fn a_reason_for_no_download_is_kept_only_for_a_game_that_is_not_installed() {
        // ... but an installed game Asobia cannot start yet keeps "start_later": no Play is
        // promised for it (the author's 20 Minutes Till Dawn, 13.12.2026).
        let mut later = game("j", "Juliett", "epic", true, 0, None);
        later.install_block = Some(InstallBlock::StartLater);
        let mut owned = game("e", "Echo", "epic", false, 0, None);
        owned.install_block = Some(InstallBlock::Later);
        let mut unplugged = game("f", "Foxtrot", "epic", false, 0, None);
        unplugged.install_block = Some(InstallBlock::FolderMissing);
        // A daemon that says a reason for an installed game: it has Play all the same.
        let mut odd = game("g", "Golf", "epic", true, 0, None);
        odd.install_block = Some(InstallBlock::Unfinished);
        let newer: GameSummary = serde_json::from_value(serde_json::json!({
            "id": "h", "title": "Hotel", "sort_title": "hotel", "provider": "epic",
            "installed": false, "protection": "protected", "install_block": "from_the_future"
        }))
        .unwrap();
        let plain = game("i", "India", "steam", false, 0, None);
        let blocks: Vec<&str> = rows(&[owned, unplugged, odd, newer, plain, later])
            .0
            .iter()
            .map(|r| r.install_block)
            .collect();
        assert_eq!(
            blocks,
            ["later", "folder_missing", "", "other", "", "start_later"]
        );
    }

    #[test]
    fn a_listing_with_the_same_games_in_the_same_places_is_read_in_place() {
        let old = sample();
        let mut changed = vec![
            game("a", "Bravo", "steam", true, 6, Some(NOW)),
            game("b", "Alpha", "manual", false, 50, Some(NOW - 90 * 86400)),
            game("c", "Charlie Bravo", "steam", false, 0, None),
        ];
        let new = rows(&changed).0;
        assert_eq!(
            refresh_kind(&old, &shown(&old), &new, &shown(&new)),
            Refresh::InPlace,
            "a new play time moves no card"
        );
        changed.push(game("d", "Delta", "steam", true, 0, None));
        let more = rows(&changed).0;
        assert_eq!(
            refresh_kind(&old, &shown(&old), &more, &shown(&more)),
            Refresh::Restart,
            "a game came"
        );
        let fewer = rows(&changed[1..]).0;
        assert_eq!(
            refresh_kind(&old, &shown(&old), &fewer, &shown(&fewer)),
            Refresh::Restart,
            "a game went"
        );
        // The same games, another order (sorted by last play, the one just played first).
        let by_play = |r: &[Row]| view(r, "", &Filter::default(), SORT_RECENT, NOW).visible;
        let played = rows(&[
            game("a", "Bravo", "steam", true, 5, Some(NOW - 3600)),
            game("b", "Alpha", "manual", false, 50, Some(NOW)),
            game("c", "Charlie Bravo", "steam", false, 0, None),
        ])
        .0;
        assert_eq!(
            refresh_kind(&old, &by_play(&old), &played, &by_play(&played)),
            Refresh::Restart
        );
    }

    #[test]
    fn library_changed_is_known_by_its_name_and_nothing_else_is() {
        use asobia_rpc::Notification;
        let note = |method: &str, params: serde_json::Value| Notification {
            method: method.into(),
            params: params.as_object().cloned().unwrap_or_default(),
        };
        assert!(is_library_changed(&note(
            "library.changed",
            serde_json::json!({"seq": 9})
        )));
        assert!(!is_library_changed(&note(
            "game.state",
            serde_json::json!({"seq": 9})
        )));
        // No seq: not an event of the protocol.
        assert!(!is_library_changed(&note(
            "library.changed",
            serde_json::json!({})
        )));
    }

    #[test]
    fn the_event_the_fake_daemon_sends_reaches_the_window_as_library_changed() {
        use asobia_rpc::methods::events::{LibraryChanged, LibraryChangedEvent};
        let (transport, bus) =
            crate::fake_daemon::start_in(crate::fake_daemon::Mode::Normal).unwrap();
        let link = crate::daemon_link::connect_over(transport).unwrap();
        let events = crate::daemon_link::take_events(&link).unwrap();
        bus.emit::<LibraryChangedEvent>(LibraryChanged {}).unwrap();
        let event = events
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert!(is_library_changed(&event));
    }

    #[test]
    fn an_icon_is_taken_under_the_covers_rules_and_colours_the_generated_cover() {
        let mut added = game("local-a", "Added", "manual", true, 0, None);
        added.icon = Some(r"C:\Data\icons\ab.png".into());
        added.seed_color = Some("#e39b2f".into());
        let row = Row::new(&added);
        assert_eq!(row.icon, "file:///C:/Data/icons/ab.png");
        // The cover's hue is the icon colour's (HSL: amber is about 36 degrees).
        assert!((row.hue - 36.0 / 360.0).abs() < 0.01, "{}", row.hue);
        added.icon = Some(r"\\192.0.2.1\share\icon.png".into());
        let shared = Row::new(&added);
        assert_eq!(shared.icon, "");
        assert_eq!(shared.hue, hue_of("local-a"), "no icon: the game's own hue");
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
    fn hidden_games_show_only_to_the_filter_that_asks_for_them() {
        let mut hidden = game("h", "Hidden", "steam", true, 0, None);
        hidden.hidden = true;
        let (r, _) = rows(&[
            game("a", "Bravo", "steam", true, 5, Some(NOW - 3600)),
            hidden,
        ]);
        assert!(r.iter().any(|row| row.id == "h" && row.hidden));
        // Out of the grid by default, in with the "show hidden" filter.
        assert_eq!(
            names(&r, &view(&r, "", &Filter::default(), SORT_BY_NAME, NOW)),
            ["Bravo"]
        );
        assert_eq!(
            names(&r, &view(&r, "", &flags(FILTER_HIDDEN), SORT_BY_NAME, NOW)),
            ["Bravo", "Hidden"]
        );
        // A hidden game no search finds stays out, also with the filter on.
        assert_eq!(
            names(
                &r,
                &view(&r, "hid", &flags(FILTER_HIDDEN), SORT_BY_NAME, NOW)
            ),
            ["Hidden"]
        );
        assert_eq!(
            names(
                &r,
                &view(&r, "brav", &flags(FILTER_HIDDEN), SORT_BY_NAME, NOW)
            ),
            ["Bravo"]
        );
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
            ..Filter::default()
        }
    }

    fn only(stores: &[&str]) -> Filter {
        Filter {
            stores: stores.iter().map(|s| (*s).to_owned()).collect(),
            ..Filter::default()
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
                hidden: vec!["steam-1".into()],
                ..Filter::default()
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

    fn account(key: &str, name: Option<&str>, played: bool) -> GameAccount {
        GameAccount {
            key: key.into(),
            name: name.map(str::to_owned),
            played,
            playtime_s: 0,
            last_played: None,
            avatar: None,
        }
    }

    #[test]
    fn an_avatar_is_taken_under_the_covers_rules() {
        #[cfg(windows)]
        let (path, url) = (
            r"C:\Steam\config\avatarcache\76561198083722517.png",
            "file:///C:/Steam/config/avatarcache/76561198083722517.png",
        );
        #[cfg(not(windows))]
        let (path, url) = (
            "/srv/steam/config/avatarcache/76561198083722517.png",
            "file:///srv/steam/config/avatarcache/76561198083722517.png",
        );
        let mut g = game("a", "A", "steam", true, 0, None);
        let mut with = account("steam-1", Some("Kitsune"), true);
        with.avatar = Some(path.into());
        g.accounts = vec![with, account("steam-2", Some("Mori"), false)];
        let row = Row::new(&g);
        assert_eq!(row.accounts[0].avatar, url);
        assert_eq!(row.accounts[1].avatar, "", "none sent");
        // The window loads nothing from the network and no share.
        g.accounts[0].avatar = Some("https://example.org/face.png".into());
        assert_eq!(Row::new(&g).accounts[0].avatar, "");
        g.accounts[0].avatar = Some(r"\\192.0.2.1\share\face.png".into());
        assert_eq!(Row::new(&g).accounts[0].avatar, "");
        // The avatar never prints: it is a path of the user's own folder.
        g.accounts[0].avatar = Some(path.into());
        assert!(!format!("{:?}", Row::new(&g).accounts).contains("avatarcache"));
    }

    #[test]
    fn accounts_filter_and_list_most_games_first() {
        let mut games = vec![
            game("a", "A", "steam", true, 0, None),
            game("b", "B", "steam", false, 0, None),
            game("c", "C", "steam", true, 0, None),
        ];
        games[0].accounts = vec![account("steam-1", Some("Kitsune"), true)];
        games[1].accounts = vec![
            account("steam-2", Some("Mori"), true),
            account("steam-1", None, false),
        ];
        let (r, _) = rows(&games);
        assert_eq!(
            accounts(&r),
            [
                ("steam-1".to_owned(), "Kitsune".to_owned()),
                ("steam-2".to_owned(), "Mori".to_owned()),
            ]
        );
        let by = |keys: &[&str]| Filter {
            accounts: keys.iter().map(|k| (*k).to_owned()).collect(),
            ..Filter::default()
        };
        let shown = |f: &Filter| names(&r, &view(&r, "", f, SORT_BY_NAME, NOW));
        assert_eq!(shown(&by(&["steam-1"])), ["A", "B"]);
        assert_eq!(shown(&by(&["steam-2"])), ["B"]);
        assert_eq!(shown(&by(&["steam-1", "steam-2"])), ["A", "B"]);
        assert_eq!(shown(&by(&[])), ["A", "B", "C"]);
        assert!(shown(&by(&["steam-9"])).is_empty());
        assert_eq!(count(&r, "", &by(&["steam-2"]), NOW), 1);
        // Hidden by the settings: a game only hidden accounts have goes, one that another
        // account has too stays, and one without accounts always stays.
        let hide = |keys: &[&str]| Filter {
            hidden: keys.iter().map(|k| (*k).to_owned()).collect(),
            ..Filter::default()
        };
        assert_eq!(shown(&hide(&["steam-1"])), ["B", "C"]);
        assert_eq!(shown(&hide(&["steam-2"])), ["A", "B", "C"]);
        assert_eq!(shown(&hide(&["steam-1", "steam-2"])), ["C"]);
    }

    #[test]
    fn epic_visibility_uses_owners_then_the_whole_stores_switches() {
        let mut games = vec![
            game("a", "A", "epic", true, 0, None),
            game("b", "B", "epic", false, 0, None),
            game("c", "C", "epic", true, 0, None),
            game("d", "D", "steam", true, 0, None),
            game("e", "E", "manual", true, 0, None),
        ];
        let one = "epic-0123456789".to_owned();
        let two = "epic-1234567890".to_owned();
        games[0].accounts = vec![account(&one, Some("Player"), false)];
        games[1].accounts = vec![
            account(&one, Some("Player"), false),
            account(&two, Some("Player"), false),
        ];
        let (r, _) = rows(&games);
        let profiles = [one, two];
        let shown = |hidden: &[String], epic: &[String]| {
            let mut f = Filter::default();
            f.hide_accounts(hidden, epic);
            let visible = view(&r, "", &f, SORT_BY_NAME, NOW);
            assert_eq!(count(&r, "", &f, NOW), visible.visible.len());
            names(&r, &visible)
        };
        assert_eq!(shown(&[], &profiles), ["A", "B", "C", "D", "E"]);
        assert_eq!(shown(&profiles[..1], &profiles), ["B", "C", "D", "E"]);
        assert_eq!(shown(&profiles[1..], &profiles), ["A", "B", "C", "D", "E"]);
        assert_eq!(shown(&profiles, &profiles), ["D", "E"]);
        assert_eq!(shown(&profiles, &[]), ["C", "D", "E"]);
    }

    #[test]
    fn account_names_and_keys_from_the_daemon_are_checked() {
        let mut g = game("a", "A", "steam", true, 0, None);
        g.accounts = vec![
            account("steam-1", Some(" Evil\u{202E}gnp\n<b>x</b>  "), true),
            account("steam-1", Some("again"), true),
            account("", Some("no key"), true),
            account("two words", Some("space"), true),
            account(
                &"k".repeat(MAX_ACCOUNT_KEY_CHARS + 1),
                Some("long key"),
                true,
            ),
            account("steam-2", Some(&"W".repeat(500)), false),
            account("steam-3", None, false),
        ];
        for i in 0..40 {
            g.accounts.push(account(&format!("more-{i}"), None, false));
        }
        let row = Row::new(&g);
        assert_eq!(row.accounts.len(), MAX_GAME_ACCOUNTS);
        assert_eq!(row.accounts[0].name, "Evilgnp <b>x</b>");
        assert_eq!(row.accounts[1].key, "steam-2");
        assert_eq!(row.accounts[1].name.chars().count(), MAX_ACCOUNT_NAME_CHARS);
        assert_eq!(row.accounts[2].name, "");
        assert!(!format!("{:?}", row.accounts[0]).contains("Evil"));
    }

    /// Red team L4: blank-looking letters and towers of combining marks.
    #[test]
    fn blank_account_names_are_unnamed_and_mark_towers_cut() {
        for blank in [
            "\u{3164}",
            "\u{115F}\u{1160}",
            "\u{FFA0}",
            "\u{2800} \u{2800}",
            "\u{301}\u{301}",
        ] {
            assert_eq!(
                account_name(blank),
                "",
                "{:?}",
                blank.escape_unicode().to_string()
            );
        }
        assert_eq!(account_name("\u{3164}Mori\u{2800}"), "Mori");
        let zalgo = format!("a{}b", "\u{300}\u{301}\u{302}".repeat(20));
        assert_eq!(account_name(&zalgo), "a\u{300}\u{301}b");
        assert_eq!(account_name("Zoe\u{308}"), "Zoe\u{308}");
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

    fn moved(old: &[usize], moves: &[Move]) -> Vec<usize> {
        let mut list = old.to_vec();
        for &m in moves {
            assert!(
                m.count > 0 && m.first + m.count <= list.len() && m.to <= list.len(),
                "{m:?}"
            );
            assert!(
                m.to < m.first || m.to > m.first + m.count,
                "a move onto itself: {m:?}"
            );
            apply_move(&mut list, m);
        }
        list
    }

    #[test]
    fn sort_moves_turn_the_old_order_into_the_new() {
        // Nothing to do.
        assert_eq!(sort_moves(&[3, 1, 2], &[3, 1, 2], 10), Some(Vec::new()));
        // One row from the end to the front, and from the front to the end: one move each.
        let m = sort_moves(&[1, 2, 3, 4, 0], &[0, 1, 2, 3, 4], 10).expect("moves");
        assert_eq!(m.len(), 1);
        assert_eq!(moved(&[1, 2, 3, 4, 0], &m), [0, 1, 2, 3, 4]);
        let m = sort_moves(&[4, 0, 1, 2, 3], &[0, 1, 2, 3, 4], 10).expect("moves");
        assert_eq!(
            m,
            [Move {
                first: 0,
                count: 1,
                to: 5
            }]
        );
        // Two rows that stand together and move together: one block.
        let m = sort_moves(&[5, 6, 0, 1, 2], &[0, 1, 5, 6, 2], 10).expect("moves");
        assert_eq!(m.len(), 1);
        assert_eq!(moved(&[5, 6, 0, 1, 2], &m), [0, 1, 5, 6, 2]);
        // Reversed: all but one row move.
        let old: Vec<usize> = (0..6).collect();
        let new: Vec<usize> = (0..6).rev().collect();
        let m = sort_moves(&old, &new, 10).expect("moves");
        assert_eq!(moved(&old, &m), new);
        assert!(m.len() <= 5);
    }

    #[test]
    fn sort_moves_hold_for_random_orders() {
        // xorshift: the same orders every run.
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..300 {
            let n = (next() % 60) as usize;
            let old: Vec<usize> = (0..n).map(|i| i * 3 + 1).collect();
            let mut new = old.clone();
            // A shuffle, or only a few rows swapped (a sort close to the last one).
            let swaps = if round % 2 == 0 { n } else { 3 };
            for _ in 0..swaps {
                if n > 1 {
                    let a = (next() % n as u64) as usize;
                    let b = (next() % n as u64) as usize;
                    new.swap(a, b);
                }
            }
            let m = sort_moves(&old, &new, usize::MAX / 16).expect("moves");
            assert_eq!(moved(&old, &m), new, "round {round}");
            let mut target = vec![usize::MAX; 3 * n + 2];
            for (p, &r) in new.iter().enumerate() {
                target[r] = p;
            }
            let stay = longest_in_order(&old, &target, target.len());
            let staying = stay.iter().filter(|&&s| s).count();
            assert!(
                m.len() <= n - staying,
                "round {round}: more moves than rows that move"
            );
        }
    }

    #[test]
    fn sort_moves_refuse_other_rows_and_too_many_moves() {
        assert_eq!(sort_moves(&[0, 1, 2], &[0, 1], 10), None);
        assert_eq!(sort_moves(&[0, 1, 2], &[0, 1, 3], 10), None);
        assert_eq!(sort_moves(&[0, 1, 1], &[1, 0, 1], 10), None);
        let old: Vec<usize> = (0..40).collect();
        let new: Vec<usize> = (0..40).map(|i| (i * 7) % 40).collect();
        assert_eq!(sort_moves(&old, &new, 3), None);
        assert!(sort_moves(&old, &new, 40).is_some());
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

    /// Red team H1 and L1: the window plays only local files the daemon named by path; no URL
    /// of any scheme (the window opens no network connection), and no `file:` URL, which could
    /// name a network share in disguise.
    #[test]
    fn trailers_are_local_files_by_path_only() {
        let ok =
            |raw: &str, want: &str| assert_eq!(trailer_url(raw).as_deref(), Some(want), "{raw:?}");
        let no = |raw: &str| assert_eq!(trailer_url(raw), None, "{raw:?}");
        #[cfg(windows)]
        ok(
            r"D:\media cache\50% #1?.m3u8",
            "file:///D:/media%20cache/50%25%20%231%3F.m3u8",
        );
        #[cfg(not(windows))]
        ok(
            "/media cache/50% #1?.m3u8",
            "file:///media%20cache/50%25%20%231%3F.m3u8",
        );
        for bad in [
            "",
            "https://video.akamai.steamstatic.com/t/hls_264_master.m3u8",
            "HTTPS://cdn.example/a.webm",
            "http://127.0.0.1:9/beacon.mp4",
            "qrc:/qt/qml/Asobia/Kit/qml/VideoLayer.qml",
            "javascript:alert(1)",
            "file:///media/t.mp4",
            "file:////server/share/t.mp4",
            "file://server/share/t.mp4",
            "file://localhost/C$/Windows/t.mp4",
            "FILE:t.mp4",
            r"\\server\share\t.mp4",
            r"\\?\C:\t.mp4",
            r"\\.\pipe\x",
            "//server/share/t.mp4",
            r"\/server/share/t.mp4",
            r"C:\x\CON",
            "media/t.mp4",
            "t.mp4",
        ] {
            no(bad);
        }
        #[cfg(windows)]
        no("C:\\media\\t\n.mp4");
        #[cfg(windows)]
        no(&format!("C:\\{}", "a".repeat(MAX_TRAILER_CHARS)));
        // From the protocol into the row.
        let mut g = game("a", "A", "steam", true, 0, None);
        g.trailer = Some("https://video.akamai.steamstatic.com/t.m3u8".into());
        assert_eq!(Row::new(&g).trailer, "");
        g.trailer = Some("file:///t.mp4".into());
        assert_eq!(Row::new(&g).trailer, "");
    }

    #[test]
    fn covers_are_local_pictures_by_path_only() {
        #[cfg(windows)]
        let (path, url) = (
            r"C:\Program Files (x86)\Steam\appcache\librarycache\10\library_600x900.jpg",
            "file:///C:/Program%20Files%20(x86)/Steam/appcache/librarycache/10/library_600x900.jpg",
        );
        #[cfg(not(windows))]
        let (path, url) = (
            "/srv/steam/appcache/librarycache/10/library 600x900.jpg",
            "file:///srv/steam/appcache/librarycache/10/library%20600x900.jpg",
        );
        assert_eq!(cover_url(path).as_deref(), Some(url));
        for bad in [
            "https://cdn.example/c.jpg",
            "http://127.0.0.1:9/beacon.png",
            "file:///C:/c.jpg",
            "file:////server/share/c.jpg",
            "FILE:c.jpg",
            r"\\server\share\c.jpg",
            r"\\?\C:\c.jpg",
            "//server/share/c.jpg",
            r"C:\x\CON",
            "/x/nul.jpg",
            "c.jpg",
            "qrc:/c.jpg",
            "",
        ] {
            assert_eq!(cover_url(bad), None, "{bad:?}");
        }
        let mut g = game("a", "A", "steam", true, 0, None);
        g.cover = Some(path.into());
        assert_eq!(Row::new(&g).cover, url);
        g.cover = Some("https://cdn.example/c.jpg".into());
        assert_eq!(
            Row::new(&g).cover,
            "",
            "the window loads nothing from the network"
        );
    }
}
