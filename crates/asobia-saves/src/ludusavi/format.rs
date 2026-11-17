//! The ludusavi manifest as YAML: plain serde structs, one per level.
//!
//! These types mirror `schema.yaml` of the manifest and nothing more.
//! They are private: the rest of the crate sees the checked types in
//! [`super`]. Two rules keep them tolerant, as the manifest's README asks
//! ("new values in the manifest do not break older tools"):
//!
//! - every field is optional (`#[serde(default)]`), and fields this file
//!   does not name (`launch`, future ones) are ignored, which is serde's
//!   default;
//! - every value that is an open list in the schema (tags, operating
//!   systems, stores) is read as a plain string, and only turned into an
//!   enum later, with a fallback for values we do not know yet.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::de::IgnoredAny;

/// The whole file: game name to game.
///
/// `Option` because an empty secondary manifest (`.ludusavi.yaml` with
/// only a comment in it) is YAML `null`, and that is a valid empty file.
pub(super) type RawManifest = Option<BTreeMap<String, RawGame>>;

/// One game. Field names follow the manifest (`installDir`).
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct RawGame {
    /// Save path to its tags and conditions. The value is `Option`: a path
    /// with nothing after the colon is YAML `null`, and means "no tags, no
    /// conditions", the same as `{}`.
    pub files: BTreeMap<String, Option<RawEntry>>,
    /// Registry key to its tags and conditions.
    pub registry: BTreeMap<String, Option<RawEntry>>,
    /// Folder names the game installs into. The values are always `{}`.
    pub install_dir: BTreeMap<String, IgnoredAny>,
    pub steam: RawStoreId,
    pub gog: RawStoreId,
    /// More store ids of the same game (`steamExtra`, `gogExtra`).
    pub id: RawExtraIds,
    /// Store name to "this store syncs the saves in its cloud".
    pub cloud: BTreeMap<String, bool>,
    /// Set when this entry is only another name for the game named here.
    pub alias: Option<String>,
    pub notes: Vec<RawNote>,
}

/// A file or registry entry: what it holds, and when it applies.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawEntry {
    pub tags: Vec<String>,
    pub when: Vec<RawCondition>,
}

/// One condition. All fields set must hold at once.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawCondition {
    pub os: Option<String>,
    pub store: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawStoreId {
    pub id: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct RawExtraIds {
    pub steam_extra: Vec<u64>,
    pub gog_extra: Vec<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawNote {
    pub message: String,
}
