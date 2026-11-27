//! Reading the ludusavi manifest: the community list of where games keep
//! their saves, turned into Asobia save rules.
//!
//! The manifest (github.com/mtkennerly/ludusavi-manifest) is one large YAML
//! file that maps game names to save paths, registry keys, install folder
//! names and store ids. Its path syntax is the one [`SaveRule`] reads, so
//! almost all paths become rules as they are. Where the two differ is
//! listed in `docs/spec/save-paths.md`.
//!
//! # Where the file comes from
//!
//! The data is collected from PCGamingWiki under CC BY-NC-SA. It is never
//! part of the repository or a release: the user's computer downloads it
//! (decision D10). This module reads bytes or a reader the caller hands
//! over; it never opens files or the network itself.
//!
//! Reading the full manifest takes two to three seconds and about 120 MB of
//! memory. Do it on a worker thread, never on the thread that answers the
//! window (RPC) or draws it, and keep the result instead of reading again.
//!
//! # What is kept, and what is not
//!
//! - File paths become [`FileRule`]s, with their tags and conditions.
//! - A path [`SaveRule::parse`] refuses becomes a [`RefusedPath`] with the
//!   reason. Nothing is dropped silently: a game whose only paths are
//!   refused must show up as "paths unknown", not as "nothing to back up".
//! - Registry keys become [`RegistryRule`]s, also the ones written by
//!   mistake under `files` (they start with `HKEY_`). They are recognised
//!   and counted, never read or written here.
//! - A game with a value that does not fit the schema becomes a
//!   [`RefusedGame`]; the rest of the file is still read. Which problems
//!   cost a game and which cost the whole file is listed in `format.rs`.
//! - Launch commands and fields this module does not know are ignored, as
//!   the manifest's README asks.
//!
//! # Finding a game
//!
//! By Steam app id ([`LudusaviManifest::games_by_steam_id`]), or by the
//! exact name ([`LudusaviManifest::game`]). Known limits of the name
//! lookup: letter case must match, and names are not Unicode-normalised
//! ("é" written as one or two characters are different names). The
//! manifest has about 56 pairs of names that differ only in case, so
//! ignoring case would need a rule for which one wins. Matching manual
//! games by a cleaned-up name or by install folder is a later feature.
//!
//! The YAML is read in `yaml` (any value, as a tree) and checked in
//! `format` (the manifest's schema); [`Stats`] counts what a manifest holds.

mod format;
mod stats;
mod yaml;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::Read;

use crate::error::SavesError;
use crate::rules::{RuleError, SaveRule};

use format::{RawCondition, RawEntry, RawGame, RawManifest};

pub use stats::{GameProblemGroup, RefusalGroup, Stats};

/// The largest manifest this module reads.
///
/// The real one is about 18 MB (November 2026). The cap leaves room to
/// grow and keeps a broken download from eating the computer's memory:
/// reading takes about six times the file size.
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024 * 1024;

/// The longest game name kept, in bytes. The real manifest's longest is
/// about 250. A longer name refuses the game.
pub const MAX_NAME_BYTES: usize = 1024;

/// The most extra ids one game may list per store (`steamExtra`,
/// `gogExtra`). More refuses the game.
pub const MAX_IDS_PER_GAME: usize = format::MAX_IDS_PER_GAME;

/// How much of a too-long name a [`RefusedGame`] keeps.
const SHORT_NAME_CHARS: usize = 64;

/// The parsed manifest, with lookups by name and by Steam app id.
#[derive(Debug, Clone, Default)]
pub struct LudusaviManifest {
    /// Sorted by name, so a name is found by binary search.
    entries: Vec<GameEntry>,
    refused_games: Vec<RefusedGame>,
    /// Steam app id to positions in `entries`. Positions, not names: a
    /// game with thousands of ids must not copy its name thousands of times.
    by_steam_id: BTreeMap<u64, Vec<usize>>,
    /// [`loose_key`] of a game's name to positions (games only, no aliases).
    by_loose_name: BTreeMap<String, Vec<usize>>,
    /// [`loose_key`] of an install folder name to positions.
    by_install_dir: BTreeMap<String, Vec<usize>>,
}

/// A name as loose matching compares it: lower case, only letters and digits
/// (any script), with single spaces between the runs. `"DOOM™ Eternal"`,
/// `"doom eternal"` and `"Doom: Eternal"` give the same key. Marks and
/// punctuation never count; `&` counts as `and`.
pub fn loose_key(name: &str) -> String {
    let mut key = String::with_capacity(name.len());
    let mut gap = false;
    for c in name.replace('&', " and ").chars() {
        if c.is_alphanumeric() {
            if gap && !key.is_empty() {
                key.push(' ');
            }
            gap = false;
            key.extend(c.to_lowercase());
        } else {
            gap = true;
        }
    }
    key
}

/// One entry of the manifest: a game, or an alias of one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameEntry {
    /// The name the manifest knows the game by (the PCGamingWiki title).
    pub name: String,
    /// Set when this entry is only another name for that game. The other
    /// fields of such an entry are then empty, as the README asks.
    pub alias_of: Option<String>,
    /// Paths that became save rules.
    pub files: Vec<FileRule>,
    /// Paths that could not become save rules, with the reason.
    pub refused_files: Vec<RefusedPath>,
    /// Registry keys (Windows). Recognised, not executed.
    pub registry: Vec<RegistryRule>,
    /// The `installDir` names: folders the game installs into. Some games
    /// have several. See [`GameEntry::game_placeholder_values`].
    pub install_dirs: Vec<String>,
    /// Steam app ids: the main one first, then the extra ones, no repeats.
    pub steam_ids: Vec<u64>,
    /// GOG ids: the main one first, then the extra ones, no repeats.
    pub gog_ids: Vec<u64>,
    /// Stores that keep this game's saves in their own cloud.
    pub cloud: Vec<Store>,
    /// Notes for the user, as the manifest writes them.
    pub notes: Vec<String>,
}

/// A manifest path that became a save rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRule {
    pub rule: SaveRule,
    pub tags: Vec<Tag>,
    /// When the rule applies; see [`FileRule::applies_on`].
    pub when: Vec<Condition>,
}

/// A manifest path that [`SaveRule::parse`] refused.
///
/// The path is kept as written, so the user can see it and point at the
/// folder by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedPath {
    pub text: String,
    pub error: RuleError,
    pub tags: Vec<Tag>,
    pub when: Vec<Condition>,
}

/// A registry key, such as `HKEY_CURRENT_USER/Software/Game`, kept as
/// written.
///
/// The key is **not checked** in any way: it may name any hive, hold `..`
/// or odd characters, or point at keys no game owns. Code that reads or
/// restores registry keys later must validate it itself and must not
/// trust it because it came from this list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryRule {
    pub key: String,
    pub tags: Vec<Tag>,
    pub when: Vec<Condition>,
    /// True when the manifest listed it under `files` by mistake.
    pub listed_under_files: bool,
}

/// A game left out because one of its values does not fit the schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedGame {
    /// The game's name; a name over [`MAX_NAME_BYTES`] is shortened.
    pub name: String,
    pub problem: GameProblem,
}

/// What is wrong with a game: a field and what is wrong with it. Both are
/// fixed texts, so problems can be counted and grouped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GameProblem {
    pub field: &'static str,
    pub problem: &'static str,
}

impl fmt::Display for GameProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}` {}", self.field, self.problem)
    }
}

/// What a path holds. The schema allows values we do not know yet.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tag {
    Save,
    Config,
    Other(String),
}

/// An operating system named in a condition.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Os {
    Windows,
    Linux,
    Mac,
    Dos,
    Other(String),
}

/// A store named in a condition or in `cloud`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Store {
    Steam,
    Epic,
    Gog,
    Microsoft,
    Origin,
    Uplay,
    Discord,
    Other(String),
}

/// One condition of a rule: every field that is set must hold. A condition
/// with no field set (only fields we do not know, or none) holds
/// everywhere.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Condition {
    pub os: Option<Os>,
    pub store: Option<Store>,
}

impl LudusaviManifest {
    /// Reads a manifest from its bytes (UTF-8 YAML).
    ///
    /// The whole file is refused only for structural problems (see
    /// `format.rs`); a game with a bad value becomes a [`RefusedGame`], and
    /// a path we cannot use a [`RefusedPath`].
    pub fn parse(bytes: &[u8]) -> Result<LudusaviManifest, SavesError> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(SavesError::LudusaviTooLarge {
                limit: MAX_MANIFEST_BYTES,
            });
        }
        let raw: Option<RawManifest> =
            serde_saphyr::from_slice_with_options(bytes, yaml_options()).map_err(yaml_error)?;
        let mut manifest = LudusaviManifest::default();
        for (name, outcome) in raw.map(|r| r.games).unwrap_or_default() {
            if name.len() > MAX_NAME_BYTES {
                manifest.refused_games.push(RefusedGame {
                    name: shorten(&name),
                    problem: GameProblem {
                        field: "name",
                        problem: "is too long",
                    },
                });
                continue;
            }
            match outcome {
                Ok(raw) => manifest.entries.push(GameEntry::from_raw(name, raw)),
                Err(problem) => manifest.refused_games.push(RefusedGame { name, problem }),
            }
        }
        manifest.index();
        Ok(manifest)
    }

    /// Reads a manifest from a reader, stopping one byte past
    /// [`MAX_MANIFEST_BYTES`]: a huge or endless source is refused without
    /// being read into memory first. Callers that open a file should also
    /// check its size before reading.
    pub fn from_reader(reader: impl Read) -> Result<LudusaviManifest, SavesError> {
        let mut bytes = Vec::new();
        let limit = u64::try_from(MAX_MANIFEST_BYTES).unwrap_or(u64::MAX);
        reader
            .take(limit.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(SavesError::LudusaviRead)?;
        LudusaviManifest::parse(&bytes)
    }

    /// Sorts the entries and builds the indexes: Steam ids, and the loose
    /// keys of names and install folders ([`loose_key`]) of games that are
    /// not aliases.
    fn index(&mut self) {
        self.entries.sort_by(|a, b| a.name.cmp(&b.name));
        for (position, entry) in self.entries.iter().enumerate() {
            for id in &entry.steam_ids {
                self.by_steam_id.entry(*id).or_default().push(position);
            }
            if entry.alias_of.is_some() {
                continue;
            }
            let key = loose_key(&entry.name);
            if !key.is_empty() {
                self.by_loose_name.entry(key).or_default().push(position);
            }
            for dir in &entry.install_dirs {
                let key = loose_key(dir);
                if !key.is_empty() {
                    let found = self.by_install_dir.entry(key).or_default();
                    if found.last() != Some(&position) {
                        found.push(position);
                    }
                }
            }
        }
    }

    /// The games whose name matches `title` loosely ([`loose_key`]: letter
    /// case, marks such as ™ and punctuation do not count). For guessing
    /// what a game added by hand is; a person confirms the guess.
    pub fn games_by_loose_name(&self, title: &str) -> impl Iterator<Item = &GameEntry> {
        self.by_loose_name
            .get(&loose_key(title))
            .into_iter()
            .flatten()
            .filter_map(|&position| self.entries.get(position))
    }

    /// The games that install into a folder named like `folder`, loosely
    /// ([`loose_key`]). For guessing what a game added by hand is.
    pub fn games_by_install_dir(&self, folder: &str) -> impl Iterator<Item = &GameEntry> {
        self.by_install_dir
            .get(&loose_key(folder))
            .into_iter()
            .flatten()
            .filter_map(|&position| self.entries.get(position))
    }

    /// The number of entries, aliases included, refused games not.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every entry, aliases included, sorted by name.
    pub fn entries(&self) -> impl Iterator<Item = &GameEntry> {
        self.entries.iter()
    }

    /// Games left out because a value did not fit the schema.
    pub fn refused_games(&self) -> &[RefusedGame] {
        &self.refused_games
    }

    /// The game with exactly this name (letter case included).
    ///
    /// An alias leads to the game it names, one step only. The README lets
    /// tools refuse recursive aliases, and the main manifest never chains
    /// them; one step cannot loop. An alias to a missing game, or to
    /// another alias, gives `None`.
    pub fn game(&self, name: &str) -> Option<&GameEntry> {
        let entry = self.entry(name)?;
        match &entry.alias_of {
            Some(target) => self.entry(target).filter(|g| g.alias_of.is_none()),
            None => Some(entry),
        }
    }

    fn entry(&self, name: &str) -> Option<&GameEntry> {
        self.entries
            .binary_search_by(|e| e.name.as_str().cmp(name))
            .ok()
            .and_then(|i| self.entries.get(i))
    }

    /// The games that list this Steam app id, main or extra. Usually one;
    /// the manifest does not promise that ids are unique (170 are shared).
    pub fn games_by_steam_id(&self, app_id: u64) -> impl Iterator<Item = &GameEntry> {
        self.by_steam_id
            .get(&app_id)
            .into_iter()
            .flatten()
            .filter_map(|&position| self.entries.get(position))
    }

    /// Counts what the manifest holds; see [`Stats`].
    pub fn stats(&self) -> Stats {
        Stats::of(self)
    }
}

/// Settings for the YAML reader.
fn yaml_options() -> serde_saphyr::Options {
    serde_saphyr::options! {
        // Its defaults are made for config files (one million parser
        // events); the real manifest has about 2.6 million events and 1.9
        // million nodes. These leave room to grow, in step with
        // MAX_MANIFEST_BYTES, and still stop a hostile file.
        budget: serde_saphyr::budget! {
            max_events: 16_000_000,
            max_nodes: 12_000_000,
            max_total_scalar_bytes: MAX_MANIFEST_BYTES,
        },
        // Repeated keys reach our own code, which decides: a game name
        // listed twice fails the file, a key repeated inside a game costs
        // that game (see format.rs).
        duplicate_keys: serde_saphyr::DuplicateKeyPolicy::PassThrough,
        // Plain values are typed by guessing (`1942` is a number). Keep the
        // guesses narrow: only true/false are booleans (not yes/no), and
        // `007` or `1_000` stay text.
        strict_booleans: true,
        leading_zero_numbers_as_strings: true,
        underscored_numbers_as_strings: true,
        // The error then says line, column and what was wrong, without an
        // excerpt of the file.
        with_snippet: false,
    }
}

/// The longest reason kept from the YAML reader's message.
const MAX_REASON_CHARS: usize = 200;

/// Turns the YAML reader's error into ours: "line L, column C: reason".
///
/// Its message ends with " at line L, column C" and sometimes carries
/// advice for programmers (", set DuplicateKeyPolicy in Options ..."),
/// which means nothing to a user. Both are cut; the place is added back
/// in our own words.
fn yaml_error(error: serde_saphyr::Error) -> SavesError {
    let text = error.to_string();
    let reason = text.split(" at line ").next().unwrap_or(&text);
    let reason = reason.split(", set ").next().unwrap_or(reason);
    let reason: String = reason.chars().take(MAX_REASON_CHARS).collect();
    let message = match error.location().filter(|l| l.line() > 0) {
        Some(at) => format!("line {}, column {}: {reason}", at.line(), at.column()),
        None => reason,
    };
    SavesError::BadLudusavi(message)
}

fn shorten(name: &str) -> String {
    let mut short: String = name.chars().take(SHORT_NAME_CHARS).collect();
    short.push_str("...");
    short
}

impl GameEntry {
    fn from_raw(name: String, raw: RawGame) -> GameEntry {
        if let Some(target) = raw.alias {
            return GameEntry {
                name,
                alias_of: Some(target),
                ..GameEntry::default()
            };
        }
        let mut game = GameEntry {
            name,
            install_dirs: raw.install_dirs,
            steam_ids: unique_ids(raw.steam_id, raw.steam_extra),
            gog_ids: unique_ids(raw.gog_id, raw.gog_extra),
            cloud: raw.cloud.iter().map(|s| Store::from_name(s)).collect(),
            notes: raw.notes,
            ..GameEntry::default()
        };
        for (text, entry) in raw.files {
            game.add_file(text, entry);
        }
        for (key, entry) in raw.registry {
            let (tags, when) = tags_and_conditions(entry);
            game.registry.push(RegistryRule {
                key,
                tags,
                when,
                listed_under_files: false,
            });
        }
        game
    }

    fn add_file(&mut self, text: String, entry: RawEntry) {
        let (tags, when) = tags_and_conditions(entry);
        // The wiki sometimes lists a registry key among the files. Counted
        // as what it is, so its refusal reason is not a confusing "must
        // start with a folder placeholder".
        if text.starts_with("HKEY_") {
            self.registry.push(RegistryRule {
                key: text,
                tags,
                when,
                listed_under_files: true,
            });
            return;
        }
        match SaveRule::parse(&text) {
            Ok(rule) => self.files.push(FileRule { rule, tags, when }),
            Err(error) => self.refused_files.push(RefusedPath {
                text,
                error,
                tags,
                when,
            }),
        }
    }

    /// True when the manifest names any place at all for this game: a
    /// rule, a refused path, or a registry key. False means the manifest
    /// knows nothing about its saves.
    pub fn lists_any_location(&self) -> bool {
        !(self.files.is_empty() && self.refused_files.is_empty() && self.registry.is_empty())
    }

    /// True when at least one path became a rule we can scan. A game with
    /// only registry keys or only refused paths has none.
    pub fn has_usable_rules(&self) -> bool {
        !self.files.is_empty()
    }

    /// The values of the `<game>` placeholder for this game.
    ///
    /// Per the manifest's README, `<game>` is the `installDir`, or the
    /// game's name when there is none. A game with several install folders
    /// gives several values; a rule then expands once per value.
    pub fn game_placeholder_values(&self) -> Vec<&str> {
        if self.install_dirs.is_empty() {
            vec![self.name.as_str()]
        } else {
            self.install_dirs.iter().map(String::as_str).collect()
        }
    }
}

impl FileRule {
    /// True when the rule should be scanned on `os`, for a game from
    /// `store` (`None`: not from a store). See [`conditions_hold`].
    pub fn applies_on(&self, os: &Os, store: Option<&Store>) -> bool {
        conditions_hold(&self.when, os, store)
    }
}

impl RegistryRule {
    /// True when the key should be read for a game from `store`; see
    /// [`conditions_hold`].
    pub fn applies_on(&self, os: &Os, store: Option<&Store>) -> bool {
        conditions_hold(&self.when, os, store)
    }
}

/// The main id first, then the extra ones, without repeats.
fn unique_ids(main: Option<u64>, extra: Vec<u64>) -> Vec<u64> {
    let mut seen = BTreeSet::new();
    main.into_iter()
        .chain(extra)
        .filter(|id| seen.insert(*id))
        .collect()
}

fn tags_and_conditions(entry: RawEntry) -> (Vec<Tag>, Vec<Condition>) {
    let tags = entry.tags.iter().map(|t| Tag::from_name(t)).collect();
    let when = entry.when.into_iter().map(Condition::from_raw).collect();
    (tags, when)
}

/// True when a rule with these conditions applies on `os`, for a game
/// from `store` (`None`: not from a store).
///
/// The manifest's meaning: no conditions means "always"; otherwise at
/// least one condition must hold. We use it as a filter: a rule marked
/// only `os: linux` is not scanned on Windows. The README allows checking
/// such paths anyway (the data is often incomplete); we do not, because
/// thousands of `<home>` rules are marked Linux or Mac only, and scanning
/// them on Windows would mostly find unrelated folders.
pub fn conditions_hold(when: &[Condition], os: &Os, store: Option<&Store>) -> bool {
    when.is_empty() || when.iter().any(|c| c.holds(os, store))
}

impl Condition {
    fn from_raw(raw: RawCondition) -> Condition {
        Condition {
            os: raw.os.as_deref().map(Os::from_name),
            store: raw.store.as_deref().map(Store::from_name),
        }
    }

    /// True when every field that is set matches.
    pub fn holds(&self, os: &Os, store: Option<&Store>) -> bool {
        let os_ok = self.os.as_ref().is_none_or(|want| want == os);
        let store_ok = self.store.as_ref().is_none_or(|want| Some(want) == store);
        os_ok && store_ok
    }
}

impl Tag {
    pub fn from_name(name: &str) -> Tag {
        match name {
            "save" => Tag::Save,
            "config" => Tag::Config,
            other => Tag::Other(other.to_owned()),
        }
    }
}

impl Os {
    pub fn from_name(name: &str) -> Os {
        match name {
            "windows" => Os::Windows,
            "linux" => Os::Linux,
            "mac" => Os::Mac,
            "dos" => Os::Dos,
            other => Os::Other(other.to_owned()),
        }
    }
}

impl Store {
    pub fn from_name(name: &str) -> Store {
        match name {
            "steam" => Store::Steam,
            "epic" => Store::Epic,
            "gog" => Store::Gog,
            "microsoft" => Store::Microsoft,
            "origin" => Store::Origin,
            "uplay" => Store::Uplay,
            "discord" => Store::Discord,
            other => Store::Other(other.to_owned()),
        }
    }
}

#[cfg(test)]
mod tests;
