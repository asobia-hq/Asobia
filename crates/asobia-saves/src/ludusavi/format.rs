//! The manifest's shape: which fields a game has and what each may hold
//! (`schema.yaml` of the manifest). Turns each game's [`Node`] into a
//! [`RawGame`], or into a [`GameProblem`] that costs only that game.
//!
//! What is accepted, field by field:
//!
//! - **Missing or null** is accepted everywhere and means "empty" (no
//!   files, no tags, no id). The README promises that tools keep working
//!   when data is missing; a null is missing data written out.
//! - **Unknown fields** are ignored, whatever they hold, as the README asks
//!   ("new values in the manifest do not break older tools").
//! - **Unknown values** of open lists (tags, operating systems, stores) are
//!   kept as text; `mod.rs` turns them into `Other(...)`.
//! - **A known field with the wrong kind of value** (a list where a map
//!   belongs, `-5` as a Steam id, `partial` as a cloud flag) or **a key
//!   listed twice** inside a game refuses that one game, with the reason.
//!
//! Whole-file errors are left for structural problems only: text that is
//! not YAML, a top level that is not a map of games, a game name listed
//! twice, a key that is not plain text, and the size limits.

use std::collections::HashSet;
use std::fmt;

use serde::de::{Deserialize, Deserializer, Error as _, MapAccess, Visitor};

use super::GameProblem;
use super::yaml::Node;

/// The most extra ids one game may list per store. The real manifest's
/// largest list has a little over 800 (a game with many paid add-ons).
pub(super) const MAX_IDS_PER_GAME: usize = 4096;

/// The whole file: each game's name with what reading it gave, in file
/// order.
pub(super) struct RawManifest {
    pub games: Vec<(String, Result<RawGame, GameProblem>)>,
}

/// One game, checked against the schema but not yet turned into rules.
#[derive(Debug, Default, PartialEq)]
pub(super) struct RawGame {
    /// Path to its entry, in file order.
    pub files: Vec<(String, RawEntry)>,
    /// Registry key to its entry, in file order.
    pub registry: Vec<(String, RawEntry)>,
    /// The keys of `installDir`; its values are always `{}`.
    pub install_dirs: Vec<String>,
    pub steam_id: Option<u64>,
    pub steam_extra: Vec<u64>,
    pub gog_id: Option<u64>,
    pub gog_extra: Vec<u64>,
    /// Stores whose cloud flag is `true`.
    pub cloud: Vec<String>,
    pub alias: Option<String>,
    pub notes: Vec<String>,
}

/// A file or registry entry: what it holds, and when it applies.
#[derive(Debug, Default, PartialEq)]
pub(super) struct RawEntry {
    pub tags: Vec<String>,
    pub when: Vec<RawCondition>,
}

/// One condition. Fields other than `os` and `store` are ignored.
#[derive(Debug, Default, PartialEq)]
pub(super) struct RawCondition {
    pub os: Option<String>,
    pub store: Option<String>,
}

type Read<T> = Result<T, GameProblem>;

fn bad<T>(field: &'static str, problem: &'static str) -> Read<T> {
    Err(GameProblem { field, problem })
}

impl<'de> Deserialize<'de> for RawManifest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<RawManifest, D::Error> {
        deserializer.deserialize_map(GamesVisitor)
    }
}

/// Reads the top-level map one game at a time, so only one game's tree is
/// in memory at once.
struct GamesVisitor;

impl<'de> Visitor<'de> for GamesVisitor {
    type Value = RawManifest;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a map of game names")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RawManifest, A::Error> {
        let mut seen = HashSet::new();
        let mut games = Vec::new();
        while let Some(name) = map.next_key::<String>()? {
            if !seen.insert(name.clone()) {
                return Err(A::Error::custom(format!("game {name:?} is listed twice")));
            }
            let node = map.next_value::<Node>()?;
            games.push((name, read_game(node)));
        }
        Ok(RawManifest { games })
    }
}

/// Checks one game against the schema.
pub(super) fn read_game(node: Node) -> Read<RawGame> {
    let mut game = RawGame::default();
    for (key, value) in map_of(value_or_empty(node), "game")? {
        match key.as_str() {
            "files" => game.files = entries(value, "files")?,
            "registry" => game.registry = entries(value, "registry")?,
            "installDir" => {
                game.install_dirs = map_of(value, "installDir")?
                    .into_iter()
                    .map(|(dir, _)| dir)
                    .collect();
            }
            "steam" => game.steam_id = store_id(value, "steam")?,
            "gog" => game.gog_id = store_id(value, "gog")?,
            "id" => (game.steam_extra, game.gog_extra) = extra_ids(value)?,
            "cloud" => game.cloud = cloud(value)?,
            "alias" => game.alias = text_of(value, "alias")?,
            "notes" => game.notes = notes(value)?,
            // `launch` and fields added after this was written.
            _ => {}
        }
    }
    Ok(game)
}

/// A game written as `Name:` with nothing after it is an empty game.
fn value_or_empty(node: Node) -> Node {
    match node {
        Node::Null => Node::Map(Vec::new()),
        other => other,
    }
}

/// `files` or `registry`: path or key to `{tags, when}`.
fn entries(node: Node, field: &'static str) -> Read<Vec<(String, RawEntry)>> {
    map_of(node, field)?
        .into_iter()
        .map(|(path, value)| Ok((path, entry(value)?)))
        .collect()
}

fn entry(node: Node) -> Read<RawEntry> {
    let mut entry = RawEntry::default();
    for (key, value) in map_of(node, "entry")? {
        match key.as_str() {
            "tags" => entry.tags = texts(value, "tags")?,
            "when" => {
                entry.when = list_of(value, "when")?
                    .into_iter()
                    .map(condition)
                    .collect::<Read<_>>()?;
            }
            _ => {}
        }
    }
    Ok(entry)
}

fn condition(node: Node) -> Read<RawCondition> {
    let mut condition = RawCondition::default();
    for (key, value) in map_of(node, "when")? {
        match key.as_str() {
            "os" => condition.os = text_of(value, "os")?,
            "store" => condition.store = text_of(value, "store")?,
            // `bit` (launch only) and future ones.
            _ => {}
        }
    }
    Ok(condition)
}

/// `steam: {id: 123}`.
fn store_id(node: Node, field: &'static str) -> Read<Option<u64>> {
    let mut id = None;
    for (key, value) in map_of(node, field)? {
        if key == "id" {
            id = id_of(value, field)?;
        }
    }
    Ok(id)
}

/// `id: {steamExtra: [...], gogExtra: [...]}`. Other ids (flatpak, lutris)
/// are text and not used yet.
fn extra_ids(node: Node) -> Read<(Vec<u64>, Vec<u64>)> {
    let (mut steam, mut gog) = (Vec::new(), Vec::new());
    for (key, value) in map_of(node, "id")? {
        match key.as_str() {
            "steamExtra" => steam = ids_of(value, "steamExtra")?,
            "gogExtra" => gog = ids_of(value, "gogExtra")?,
            _ => {}
        }
    }
    Ok((steam, gog))
}

fn ids_of(node: Node, field: &'static str) -> Read<Vec<u64>> {
    let items = list_of(node, field)?;
    // Checked before reading them: a hostile file must not make us build
    // huge lists that every later step then walks.
    if items.len() > MAX_IDS_PER_GAME {
        return bad(field, "lists too many ids");
    }
    let mut ids = Vec::with_capacity(items.len());
    for item in items {
        ids.extend(id_of(item, field)?);
    }
    Ok(ids)
}

fn id_of(node: Node, field: &'static str) -> Read<Option<u64>> {
    match node {
        Node::Null => Ok(None),
        Node::Int(n) => match u64::try_from(n) {
            Ok(id) => Ok(Some(id)),
            Err(_) => bad(field, "has an id that is negative or too large"),
        },
        _ => bad(field, "has an id that is not a whole number"),
    }
}

/// `cloud: {steam: true}`: the stores whose flag is true.
fn cloud(node: Node) -> Read<Vec<String>> {
    let mut stores = Vec::new();
    for (store, value) in map_of(node, "cloud")? {
        match value {
            Node::Bool(true) => stores.push(store),
            Node::Bool(false) | Node::Null => {}
            _ => return bad("cloud", "has a flag that is not true or false"),
        }
    }
    Ok(stores)
}

/// `notes: [{message: ...}]`. A note without a message is skipped.
fn notes(node: Node) -> Read<Vec<String>> {
    let mut messages = Vec::new();
    for item in list_of(node, "notes")? {
        for (key, value) in map_of(item, "notes")? {
            if key == "message" {
                messages.extend(text_of(value, "notes")?);
            }
        }
    }
    Ok(messages)
}

/// A list of text; null items are skipped.
fn texts(node: Node, field: &'static str) -> Read<Vec<String>> {
    let mut out = Vec::new();
    for item in list_of(node, field)? {
        out.extend(text_of(item, field)?);
    }
    Ok(out)
}

/// Text, or nothing for null. A whole number is taken as its digits: a
/// hand-written manifest may say `alias: 1942` without quotes.
fn text_of(node: Node, field: &'static str) -> Read<Option<String>> {
    match node {
        Node::Null => Ok(None),
        Node::Text(text) => Ok(Some(text)),
        Node::Int(n) => Ok(Some(n.to_string())),
        _ => bad(field, "is not text"),
    }
}

fn list_of(node: Node, field: &'static str) -> Read<Vec<Node>> {
    match node {
        Node::Null => Ok(Vec::new()),
        Node::List(items) => Ok(items),
        _ => bad(field, "is not a list"),
    }
}

/// A map's entries, refusing a key listed twice: which of the two the
/// author meant is unknown, so neither is guessed.
fn map_of(node: Node, field: &'static str) -> Read<Vec<(String, Node)>> {
    let entries = match node {
        Node::Null => return Ok(Vec::new()),
        Node::Map(entries) => entries,
        _ => return bad(field, "is not a map"),
    };
    let mut seen = HashSet::with_capacity(entries.len());
    if entries.iter().any(|(key, _)| !seen.insert(key.as_str())) {
        return bad(field, "lists the same key twice");
    }
    Ok(entries)
}
