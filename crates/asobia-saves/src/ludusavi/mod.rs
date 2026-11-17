//! Reading the ludusavi manifest: the community list of where games keep
//! their saves, turned into Asobia save rules.
//!
//! The manifest (github.com/mtkennerly/ludusavi-manifest) is one large YAML
//! file that maps game names to save paths, registry keys, install folder
//! names and store ids. Its path syntax is the one [`SaveRule`] reads, so
//! most paths become rules as they are.
//!
//! # Where the file comes from
//!
//! The data is collected from PCGamingWiki under CC BY-NC-SA. It is never
//! part of the repository or a release: the user's computer downloads it
//! (decision D10). This module only reads bytes the caller hands over; it
//! never touches the disk or the network.
//!
//! # What is kept, and what is not
//!
//! - File paths become [`FileRule`]s, with their tags and conditions.
//! - A path [`SaveRule::parse`] refuses becomes a [`RefusedRule`] with the
//!   reason. Nothing is dropped silently: a game whose only path we refuse
//!   must show up as "paths unknown", not as "nothing to back up".
//! - Registry keys become [`RegistryRule`]s. They are recognised and
//!   counted, never read or written here.
//! - Launch commands and fields this module does not know are ignored, as
//!   the manifest's README asks.
//!
//! The YAML shapes are in `format`; [`Stats`] counts what a manifest holds.

mod format;
mod stats;

use std::collections::BTreeMap;

use crate::error::SavesError;
use crate::rules::{RuleError, SaveRule};

use format::{RawCondition, RawEntry, RawGame, RawManifest};

pub use stats::{RefusalGroup, Stats};

/// The largest manifest this module reads.
///
/// The real one is about 18 MB (November 2026). The cap leaves room to
/// grow and keeps a broken download from eating the computer's memory:
/// reading takes about four times the file size.
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024 * 1024;

/// The parsed manifest, with lookups by name and by Steam app id.
#[derive(Debug, Clone, Default)]
pub struct LudusaviManifest {
    games: BTreeMap<String, GameEntry>,
    /// Steam app id to the names of the games that list it.
    by_steam_id: BTreeMap<u64, Vec<String>>,
}

/// One game of the manifest.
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
    pub refused: Vec<RefusedRule>,
    /// Registry keys (Windows). Recognised, not executed.
    pub registry: Vec<RegistryRule>,
    /// Folder names the game installs into (what `<game>` stands for).
    pub install_dirs: Vec<String>,
    /// Steam app ids: the main one first, then the extra ones.
    pub steam_ids: Vec<u64>,
    /// GOG ids: the main one first, then the extra ones.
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
    /// When the rule applies; see [`conditions_hold`].
    pub when: Vec<Condition>,
}

/// A manifest path that [`SaveRule::parse`] refused.
///
/// The path is kept as written, so the user can see it and point at the
/// folder by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedRule {
    pub text: String,
    pub error: RuleError,
    pub tags: Vec<Tag>,
    pub when: Vec<Condition>,
}

/// A registry key, such as `HKEY_CURRENT_USER/Software/Game`. Kept as
/// written; reading the registry is a later feature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryRule {
    pub key: String,
    pub tags: Vec<Tag>,
    pub when: Vec<Condition>,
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

/// One condition of a rule: every field that is set must hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Condition {
    pub os: Option<Os>,
    pub store: Option<Store>,
}

impl LudusaviManifest {
    /// Reads a manifest from its bytes (UTF-8 YAML).
    ///
    /// The whole file is refused only when it is not YAML, does not have
    /// the manifest's shape, or is too large. A single path we cannot use
    /// does not fail the file; it ends up in [`GameEntry::refused`].
    pub fn parse(bytes: &[u8]) -> Result<LudusaviManifest, SavesError> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(SavesError::LudusaviTooLarge {
                limit: MAX_MANIFEST_BYTES,
            });
        }
        let raw: RawManifest = serde_saphyr::from_slice_with_options(bytes, yaml_options())
            .map_err(|e| SavesError::BadLudusavi(e.to_string()))?;
        let games = raw
            .unwrap_or_default()
            .into_iter()
            .map(|(name, game)| (name.clone(), GameEntry::from_raw(name, game)))
            .collect();
        Ok(LudusaviManifest::from_games(games))
    }

    fn from_games(games: BTreeMap<String, GameEntry>) -> LudusaviManifest {
        let mut by_steam_id: BTreeMap<u64, Vec<String>> = BTreeMap::new();
        for game in games.values() {
            for id in &game.steam_ids {
                by_steam_id.entry(*id).or_default().push(game.name.clone());
            }
        }
        LudusaviManifest { games, by_steam_id }
    }

    /// The number of entries, aliases included.
    pub fn len(&self) -> usize {
        self.games.len()
    }

    pub fn is_empty(&self) -> bool {
        self.games.is_empty()
    }

    /// Every entry, aliases included, sorted by name.
    pub fn games(&self) -> impl Iterator<Item = &GameEntry> {
        self.games.values()
    }

    /// The game with exactly this name. An alias leads to the game it
    /// names (one step only: the manifest never chains aliases, and a
    /// chain must not loop). An alias to a missing game gives `None`.
    pub fn game(&self, name: &str) -> Option<&GameEntry> {
        let entry = self.games.get(name)?;
        match &entry.alias_of {
            Some(target) => self.games.get(target).filter(|g| g.alias_of.is_none()),
            None => Some(entry),
        }
    }

    /// The games that list this Steam app id, main or extra. Usually one;
    /// the manifest does not promise that ids are unique.
    pub fn games_by_steam_id(&self, app_id: u64) -> impl Iterator<Item = &GameEntry> {
        self.by_steam_id
            .get(&app_id)
            .into_iter()
            .flatten()
            .filter_map(|name| self.games.get(name))
    }

    /// Counts what the manifest holds; see [`Stats`].
    pub fn stats(&self) -> Stats {
        Stats::of(self)
    }
}

/// Limits for the YAML reader. Its defaults are made for config files
/// (one million parser events); the real manifest has about 2.6 million
/// events and 1.9 million nodes. The limits leave room to grow, in step
/// with [`MAX_MANIFEST_BYTES`], and still stop a hostile file.
fn yaml_options() -> serde_saphyr::Options {
    serde_saphyr::options! {
        budget: serde_saphyr::budget! {
            max_events: 16_000_000,
            max_nodes: 12_000_000,
            max_total_scalar_bytes: MAX_MANIFEST_BYTES,
        },
        // The error then says only line, column and what was wrong, without
        // an excerpt of the file.
        with_snippet: false,
    }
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
            install_dirs: raw.install_dir.into_keys().collect(),
            steam_ids: ids(raw.steam.id, raw.id.steam_extra),
            gog_ids: ids(raw.gog.id, raw.id.gog_extra),
            cloud: raw
                .cloud
                .into_iter()
                .filter(|(_, synced)| *synced)
                .map(|(store, _)| Store::from_name(&store))
                .collect(),
            notes: raw.notes.into_iter().map(|n| n.message).collect(),
            ..GameEntry::default()
        };
        for (text, entry) in raw.files {
            let (tags, when) = tags_and_conditions(entry);
            match SaveRule::parse(&text) {
                Ok(rule) => game.files.push(FileRule { rule, tags, when }),
                Err(error) => game.refused.push(RefusedRule {
                    text,
                    error,
                    tags,
                    when,
                }),
            }
        }
        for (key, entry) in raw.registry {
            let (tags, when) = tags_and_conditions(entry);
            game.registry.push(RegistryRule { key, tags, when });
        }
        game
    }

    /// True when the manifest says where the saves are, in any form we
    /// keep: a rule, a refused path, or a registry key.
    pub fn has_any_rules(&self) -> bool {
        !(self.files.is_empty() && self.refused.is_empty() && self.registry.is_empty())
    }
}

/// The main id first, then the extra ones, without repeats.
fn ids(main: Option<u64>, extra: Vec<u64>) -> Vec<u64> {
    let mut all: Vec<u64> = main.into_iter().collect();
    for id in extra {
        if !all.contains(&id) {
            all.push(id);
        }
    }
    all
}

fn tags_and_conditions(entry: Option<RawEntry>) -> (Vec<Tag>, Vec<Condition>) {
    let entry = entry.unwrap_or_default();
    let tags = entry.tags.iter().map(|t| Tag::from_name(t)).collect();
    let when = entry.when.into_iter().map(Condition::from_raw).collect();
    (tags, when)
}

/// True when a rule with these conditions applies on `os`, for a game
/// from `store` (`None`: not from a store).
///
/// The manifest's meaning: no conditions means "always"; otherwise at
/// least one condition must hold. The README allows checking a path even
/// when its conditions do not hold (the data is often incomplete), so this
/// is a hint for ordering and display, not a filter that hides saves.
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
