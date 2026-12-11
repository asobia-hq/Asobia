//! The new Epic launcher ("eglv2", from version 0.132 in December 2026):
//! its install list becomes the same installed entries the old manifests
//! gave, so a game keeps its id (`AppName`) and its key in the library.
//!
//! ```text
//! <LocalAppData>\com.epicgames.eglv2\
//!   installations.jsonl                  the install list: a header line, then one JSON object per line
//!   installations.jsonl.prev             the list before the last rewrite (never read; its being there says "v2")
//!   cache\prod\catalog-cache.json        titles, categories, pictures (catalog_v2.rs)
//!   import-scan\v1-items\<id>.item       old manifests the launcher kept from its import (titles, kinds)
//!   images\<md5>.jpg                     its own copy of a cover
//!   images\heroes\<sha1 of the URL>.jpg  its own copy of a wide picture
//! ```
//!
//! Nothing else of that folder is read: it also holds the launcher's login
//! (`auth\`, `device.json`), its browser profile and its logs
//! (`docs/spec/provider-epic.md`, "Never read").
//!
//! # The install list
//!
//! The first line is a header (`{"version":1,"writtenAt":..,"entries":N}`,
//! a line without `installationId`). Every other line is one install:
//!
//! | Field | Used as |
//! |---|---|
//! | `installationId` | the line's key: a later line of the same id replaces an earlier one |
//! | `artifactId` | the game's id, the old `AppName` (required) |
//! | `itemId`, `namespace` | the old `CatalogItemId` and `CatalogNamespace` (required) |
//! | `dir` | the install folder (required) |
//! | `deleted: true` | the install is gone (a tombstone) |
//! | `complete: false`, `pendingVersion` | not ready to play (downloading, updating) |
//! | `parentInstallationId` | an add-on of another install: never a card |
//! | `platform` | on Windows only `Windows` installs are taken |
//! | `version`, `launchExecutable` | build, program (optional) |
//!
//! Other fields are not looked at; a field of the wrong type is a missing
//! field. The ids and the folder are checked as the old manifests' are
//! (`names.rs`).
//!
//! # When the list cannot be trusted
//!
//! - A line that is not JSON (one cut short while the launcher writes, or
//!   garbage), has a key twice, is too long, or is an install that cannot be
//!   one here (no or a bad id, a refused folder, a required field missing):
//!   an issue, and the scan is incomplete, so no copy is taken as gone.
//! - Fewer install lines than the header's `entries`, or more installs than
//!   [`MAX_V2_INSTALLS`]: incomplete too.
//! - The list not there, not a regular file, unreadable, or a file in which
//!   no line is a JSON object: the scan fails (`provider.host_failed`),
//!   never "no games"; the old launcher's data is not read instead.
//!   `installations.jsonl.prev` is never read: a stale one could bring back
//!   a copy that is gone.

use std::collections::{BTreeMap, BTreeSet};

use asobia_api::{
    AppKind, AssetKind, EntryKind, HostApi, HostError, HostOs, HostPath, Issue, IssueKind,
    KnownDir, LocalAsset, ProviderError, RemoteAsset,
};
use serde_json::{Map, Value};

use crate::catalog::{COVER_TYPE, HERO_TYPE, is_cdn_url, pictures_of};
use crate::catalog_v2::{self, CatalogItem};
use crate::issues::Issues;
use crate::item::{InstalledGame, ItemHints, clean_text, parse_hints};
use crate::limits::{
    MAX_ITEM_BYTES, MAX_LOCAL_PICTURE_BYTES, MAX_V2_INSTALLS, MAX_V2_LINE_BYTES, MAX_V2_LINES,
    MAX_V2_LIST_BYTES,
};
use crate::names::{
    is_epic_id, is_home_or_above, is_plain_name, is_safe_folder_path, is_safe_relative_path,
};
use crate::sha1::sha1_hex;

/// The new launcher's data folder, under the user's local application data.
pub(crate) const V2_FOLDER: &str = "com.epicgames.eglv2";
/// The install list, and the list before its last rewrite (only looked at to
/// tell that the new launcher is here, never read).
pub(crate) const LIST_FILE: &str = "installations.jsonl";
pub(crate) const PREV_FILE: &str = "installations.jsonl.prev";
/// Old manifests the new launcher kept from its import.
pub(crate) const V1_ITEMS_DIR: &str = "import-scan/v1-items";
/// The launcher's own copies of covers, and of wide pictures below it.
pub(crate) const IMAGES_DIR: &str = "images";
pub(crate) const HEROES_DIR: &str = "images/heroes";

/// The one list version seen (December 2026). Another is read all the same,
/// with an issue: the five fields this provider needs may well be there.
const KNOWN_LIST_VERSION: u64 = 1;

/// One install of the new launcher, checked, with what the scan needs to
/// find its pictures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct V2Game {
    pub(crate) game: InstalledGame,
    /// The catalog's pictures by address (playable games only).
    pub(crate) remote: Vec<RemoteAsset>,
    /// The name of the launcher's own copy of the cover (`images/<md5>.jpg`).
    pub(crate) cover_md5: Option<String>,
    /// The address of the wide picture, whose SHA-1 names the launcher's copy.
    pub(crate) hero_url: Option<String>,
}

/// What the new launcher's files gave.
pub(crate) struct V2Installed {
    /// Sorted by `AppName`.
    pub(crate) games: Vec<V2Game>,
    /// False when something could not be looked at whole: a game missing
    /// from `games` may still be installed.
    pub(crate) complete: bool,
    /// The catalog's items of the installs and of the `more_items` asked
    /// for, by item id (read once for both).
    pub(crate) catalog: BTreeMap<String, CatalogItem>,
}

/// Every install of the new launcher that can be read and trusted, with the
/// title, kind and pictures its catalog (or its old manifest) gives. The
/// catalog's items of `more_items` (item ids) are read on the same pass.
pub(crate) fn read_installed(
    host: &dyn HostApi,
    root: &HostPath,
    more_items: &BTreeSet<String>,
    issues: &mut Issues,
) -> Result<V2Installed, ProviderError> {
    let os = host.os();
    let list = read_list(host, root, os)?;
    let mut complete = list.complete;
    issues.extend(list.issues);

    let mut wanted: BTreeSet<String> = list
        .entries
        .iter()
        .filter(|entry| entry.parent.is_none())
        .map(|entry| entry.item_id.clone())
        .collect();
    wanted.extend(more_items.iter().cloned());
    let catalog = catalog_v2::read_items(host, root, &wanted, issues);
    let app_of_install: BTreeMap<&str, &str> = list
        .entries
        .iter()
        .map(|e| (e.installation_id.as_str(), e.app_name.as_str()))
        .collect();

    // The user's home, to refuse it (and the folders above it) as a game's folder.
    let home = host.known_dir(KnownDir::Home).ok();
    let mut seen = BTreeSet::new();
    let mut games = Vec::new();
    for entry in &list.entries {
        let id = asobia_api::ExternalId(entry.app_name.clone());
        if home
            .as_ref()
            .is_some_and(|home| is_home_or_above(&entry.dir, home, os))
        {
            issues.push(Issue::new(IssueKind::RefusedPath, LIST_FILE).for_game(id));
            complete = false;
            continue;
        }
        // Two installs of one `AppName`: the first by install id wins, so
        // two scans of one disk agree.
        if !seen.insert(entry.app_name.clone()) {
            issues.push(Issue::new(IssueKind::EntrySkipped, LIST_FILE).for_game(id));
            continue;
        }
        let item = catalog.get(&entry.item_id).filter(|item| {
            item.namespace
                .as_ref()
                .is_none_or(|ns| *ns == entry.namespace)
        });
        let child = entry.parent.is_some();
        let hints = if !child && item.is_none_or(|i| i.title.is_none() || i.kind().is_none()) {
            read_hints(host, root, entry, issues)
        } else {
            None
        };
        let kind = if child {
            AppKind::Dlc
        } else if let Some(kind) = item.and_then(CatalogItem::kind) {
            kind
        } else if let Some(kind) = hints.as_ref().and_then(|h| h.kind) {
            kind
        } else {
            // Without this, a game would vanish each time the launcher's
            // cache drops it (it is rewritten every half hour).
            issues.push(Issue::new(IssueKind::Missing, catalog_v2::SUBJECT).for_game(id.clone()));
            AppKind::Game
        };
        let title = item
            .and_then(|i| i.title.clone())
            .or_else(|| hints.as_ref().and_then(|h| h.title.clone()))
            .or_else(|| folder_name(&entry.dir, os));
        let main_game = entry
            .parent
            .as_deref()
            .and_then(|parent| app_of_install.get(parent))
            .filter(|main| **main != entry.app_name)
            .map(|main| (*main).to_owned());
        let game = InstalledGame {
            app_name: entry.app_name.clone(),
            title,
            version: entry.version.clone(),
            install_location: entry.dir.clone(),
            launch_executable: entry.launch_executable.clone(),
            catalog_namespace: Some(entry.namespace.clone()),
            catalog_item_id: Some(entry.item_id.clone()),
            main_game,
            kind,
            incomplete: entry.incomplete,
            size_bytes: hints.as_ref().and_then(|h| h.size_bytes),
        };
        let playable = kind.is_playable();
        let images = item.map(|i| i.images.as_slice()).unwrap_or_default();
        games.push(V2Game {
            remote: if playable {
                pictures_of(images)
            } else {
                Vec::new()
            },
            cover_md5: playable.then(|| cover_md5(images)).flatten(),
            hero_url: playable.then(|| hero_url(images)).flatten(),
            game,
        });
    }
    games.sort_by(|a, b| a.game.app_name.cmp(&b.game.app_name));
    Ok(V2Installed {
        games,
        complete,
        catalog,
    })
}

/// The pictures of `game` the launcher keeps on disk, when they are there:
/// plain files (no link, which the host refuses anyway) of a sane size whose
/// first bytes are JPEG or PNG. The launcher names every copy `.jpg`, but keeps
/// some as WebP, which the window cannot draw (its Qt has no WebP plugin): such
/// a copy is left out, and the picture the daemon downloads from the catalog's
/// address (a JPEG) stands in.
pub(crate) fn local_pictures(
    host: &dyn HostApi,
    root: &HostPath,
    game: &V2Game,
) -> Vec<LocalAsset> {
    local_pictures_of(
        host,
        root,
        game.cover_md5.as_deref(),
        game.hero_url.as_deref(),
    )
}

/// [`local_pictures`] by the name of the cover's copy and the address of the
/// wide picture.
pub(crate) fn local_pictures_of(
    host: &dyn HostApi,
    root: &HostPath,
    cover_md5: Option<&str>,
    hero_url: Option<&str>,
) -> Vec<LocalAsset> {
    let mut out = Vec::new();
    let cover = cover_md5.map(|md5| {
        (
            AssetKind::Cover,
            root.join(&format!("{IMAGES_DIR}/{md5}.jpg")),
        )
    });
    let hero = hero_url.map(|url| {
        let name = sha1_hex(url.as_bytes());
        (
            AssetKind::Hero,
            root.join(&format!("{HEROES_DIR}/{name}.jpg")),
        )
    });
    for (kind, path) in cover.into_iter().chain(hero) {
        let fits = host.stat(&path).is_ok_and(|stat| {
            stat.kind == EntryKind::File && (1..=MAX_LOCAL_PICTURE_BYTES).contains(&stat.size)
        }) && host
            .read_file(&path, MAX_LOCAL_PICTURE_BYTES)
            .is_ok_and(|bytes| drawable(&bytes));
        if fits {
            out.push(LocalAsset {
                kind,
                language: None,
                high_res: false,
                path,
            });
        }
    }
    out
}

/// Whether a picture's first bytes say JPEG or PNG, the formats the window draws.
pub(crate) fn drawable(bytes: &[u8]) -> bool {
    const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF];
    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    bytes.starts_with(JPEG) || bytes.starts_with(PNG)
}

/// The launcher's name of its cover copy: the `md5` of the first cover
/// image, when it is 32 lower case hex digits (nothing else may become a
/// file name).
pub(crate) fn cover_md5(images: &[crate::catalog::Image]) -> Option<String> {
    images
        .iter()
        .find(|i| i.kind.as_deref() == Some(COVER_TYPE))
        .and_then(|i| i.md5.clone())
        .filter(|md5| {
            md5.len() == 32 && md5.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

/// The address of the first wide picture that is on Epic's picture host.
pub(crate) fn hero_url(images: &[crate::catalog::Image]) -> Option<String> {
    images
        .iter()
        .filter(|i| i.kind.as_deref() == Some(HERO_TYPE))
        .find_map(|i| i.url.clone().filter(|url| is_cdn_url(url)))
}

/// The last name of the install folder, as a title of last resort.
fn folder_name(dir: &HostPath, os: HostOs) -> Option<String> {
    let separators: &[char] = match os {
        HostOs::Windows => &['/', '\\'],
        HostOs::Linux | HostOs::MacOs => &['/'],
    };
    let name = dir
        .as_str()
        .trim_end_matches(separators)
        .rsplit(separators)
        .next()?;
    clean_text(name)
}

/// The old manifest the launcher kept for `entry`, if it is there and is
/// about the same app.
fn read_hints(
    host: &dyn HostApi,
    root: &HostPath,
    entry: &Entry,
    issues: &mut Issues,
) -> Option<ItemHints> {
    let name = format!("{}.item", entry.installation_id);
    if !is_plain_name(&name) {
        return None;
    }
    let path = root.join(&format!("{V1_ITEMS_DIR}/{name}"));
    match host.read_file(&path, MAX_ITEM_BYTES) {
        Ok(bytes) => parse_hints(&bytes, &entry.app_name),
        Err(HostError::NotFound) => None,
        Err(error) => {
            let id = asobia_api::ExternalId(entry.app_name.clone());
            issues.push(Issue::from_host(error, "v1-items").for_game(id));
            None
        }
    }
}

// ---- the list ---------------------------------------------------------------

/// One install line, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) installation_id: String,
    pub(crate) app_name: String,
    pub(crate) item_id: String,
    pub(crate) namespace: String,
    pub(crate) dir: HostPath,
    pub(crate) version: Option<String>,
    pub(crate) launch_executable: Option<String>,
    pub(crate) incomplete: bool,
    /// `parentInstallationId`: the install this one is an add-on of.
    pub(crate) parent: Option<String>,
}

/// A list that could be read.
#[derive(Debug, Default)]
pub(crate) struct ParsedList {
    /// The installs still there, sorted by install id.
    pub(crate) entries: Vec<Entry>,
    pub(crate) complete: bool,
    pub(crate) issues: Issues,
}

/// What a list file is.
#[derive(Debug)]
pub(crate) enum ListRead {
    /// Not one line of it is a JSON object (an empty file too): not a list.
    Garbage,
    List(ParsedList),
}

/// Reads the list. It is the only source of truth: when it is not there, not
/// a regular file, unreadable or no list at all, the scan fails (a provider
/// error, never "no games"), and the library keeps what it had. The list
/// before its last rewrite (`.prev`) is never read: a stale one could bring
/// back a copy that is gone.
fn read_list(host: &dyn HostApi, root: &HostPath, os: HostOs) -> Result<ParsedList, ProviderError> {
    match host.read_file(&root.join(LIST_FILE), MAX_V2_LIST_BYTES) {
        Ok(bytes) => match parse_list(&bytes, os, LIST_FILE) {
            ListRead::List(list) => Ok(list),
            ListRead::Garbage => Err(ProviderError::Host {
                cause: HostError::Io,
            }),
        },
        // `not_found` too: the list was seen when the layout was looked for
        // (or only its `.prev` was there). A rewrite caught halfway, not "Epic
        // is gone".
        Err(cause) => Err(ProviderError::Host { cause }),
    }
}

/// Reads one list file's text. `subject` names it in issues.
pub(crate) fn parse_list(bytes: &[u8], os: HostOs, subject: &str) -> ListRead {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut issues = Issues::default();
    let mut complete = true;
    let mut any_object = false;
    let mut first = true;
    let mut lines_seen = 0usize;
    // The count of installs the header names, and the install lines read.
    let mut promised: Option<u64> = None;
    let mut install_lines = 0u64;
    // The last line of each install id; `None` for a tombstone.
    let mut latest: BTreeMap<String, Option<Map<String, Value>>> = BTreeMap::new();
    for (index, line) in bytes.split(|b| *b == b'\n').enumerate() {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.trim_ascii().is_empty() {
            continue;
        }
        let at = format!("{subject} line {}", index + 1);
        if lines_seen >= MAX_V2_LINES {
            issues.add(IssueKind::TooLarge, subject);
            complete = false;
            break;
        }
        lines_seen += 1;
        let is_first = std::mem::replace(&mut first, false);
        if line.len() > MAX_V2_LINE_BYTES {
            issues.add(IssueKind::TooLarge, at);
            complete = false;
            continue;
        }
        let object = match strict_object(line) {
            Ok(object) => object,
            // Cut short while the launcher writes, garbage, or a key twice
            // (which of the two would the launcher mean?): that install may
            // well be there.
            Err(seen_json) => {
                any_object |= seen_json;
                issues.add(IssueKind::Malformed, at);
                complete = false;
                continue;
            }
        };
        any_object = true;
        let Some(id) = object.get("installationId") else {
            if is_first {
                let version = object.get("version").and_then(Value::as_u64);
                if version.is_some_and(|v| v != KNOWN_LIST_VERSION) {
                    issues.add(IssueKind::UnknownFormat, subject);
                }
                promised = object.get("entries").and_then(Value::as_u64);
            } else {
                issues.add(IssueKind::Malformed, at);
                complete = false;
            }
            continue;
        };
        install_lines += 1;
        let Some(id) = id.as_str().filter(|id| is_epic_id(id)) else {
            // A line that is an install nobody can key: a doubt, never a removal.
            issues.add(IssueKind::EntrySkipped, at);
            complete = false;
            continue;
        };
        let deleted = object.get("deleted").and_then(Value::as_bool) == Some(true);
        latest.insert(id.to_owned(), (!deleted).then_some(object));
    }
    if !any_object {
        return ListRead::Garbage;
    }
    // A read that ended early (the launcher still writing) may hold the header
    // and fewer installs than it promises.
    if promised.is_some_and(|n| install_lines < n) {
        issues.add(IssueKind::Missing, subject);
        complete = false;
    }

    let mut entries = Vec::new();
    for (id, object) in latest {
        let Some(object) = object else {
            continue;
        };
        if entries.len() >= MAX_V2_INSTALLS {
            // More than any real computer has: the rest is not looked at, and
            // nothing is taken as gone.
            issues.add(IssueKind::TooLarge, subject);
            complete = false;
            break;
        }
        match entry_of(&id, &object, os) {
            Ok(Some(entry)) => entries.push(entry),
            // An install for another system.
            Ok(None) => {}
            Err((kind, app)) => {
                let mut issue = Issue::new(kind, subject);
                if let Some(app) = app {
                    issue = issue.for_game(asobia_api::ExternalId(app));
                }
                issues.push(issue);
                // A line that is an install but cannot be one here: a doubt.
                complete = false;
            }
        }
    }
    ListRead::List(ParsedList {
        entries,
        complete,
        issues,
    })
}

/// One line as a JSON object, refusing a key that is there twice at any
/// level. The error says whether the line was an object with a key twice
/// (`true`: still a sign the file is a list) or no object at all.
fn strict_object(line: &[u8]) -> Result<Map<String, Value>, bool> {
    match serde_json::from_slice::<Strict>(line) {
        Ok(Strict(Value::Object(object))) => Ok(object),
        Ok(_) => Err(false),
        // `Strict` takes every value; the only error of data is a key twice.
        Err(error) => Err(error.is_data()),
    }
}

/// A JSON value read like `serde_json::Value`, except that an object with
/// one key twice is an error, not "the last one wins".
struct Strict(Value);

impl<'de> serde::Deserialize<'de> for Strict {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(StrictVisitor)
    }
}

struct StrictVisitor;

impl<'de> serde::de::Visitor<'de> for StrictVisitor {
    type Value = Strict;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JSON without a key twice")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Strict, E> {
        Ok(Strict(Value::Bool(v)))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Strict, E> {
        Ok(Strict(Value::from(v)))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Strict, E> {
        Ok(Strict(Value::from(v)))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Strict, E> {
        Ok(Strict(
            serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number),
        ))
    }
    fn visit_str<E>(self, v: &str) -> Result<Strict, E> {
        Ok(Strict(Value::String(v.to_owned())))
    }
    fn visit_string<E>(self, v: String) -> Result<Strict, E> {
        Ok(Strict(Value::String(v)))
    }
    fn visit_unit<E>(self) -> Result<Strict, E> {
        Ok(Strict(Value::Null))
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Strict, A::Error> {
        let mut list = Vec::new();
        while let Some(Strict(value)) = seq.next_element()? {
            list.push(value);
        }
        Ok(Strict(Value::Array(list)))
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Strict, A::Error> {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(serde::de::Error::custom("a key twice"));
            }
            let Strict(value) = map.next_value()?;
            object.insert(key, value);
        }
        Ok(Strict(Value::Object(object)))
    }
}

/// One install line's fields, checked. `Ok(None)` for an install of another
/// system; an error is the issue's kind and the app's id, when it is a
/// valid one.
fn entry_of(
    installation_id: &str,
    object: &Map<String, Value>,
    os: HostOs,
) -> Result<Option<Entry>, (IssueKind, Option<String>)> {
    let text = |key: &str| object.get(key).and_then(Value::as_str);
    let app = text("artifactId");
    let valid_app = app.filter(|a| is_epic_id(a)).map(str::to_owned);
    let fail = |kind| Err((kind, valid_app.clone()));
    let (Some(app), Some(item), Some(namespace), Some(dir)) = (
        app,
        text("itemId"),
        text("namespace"),
        text("dir").filter(|d| !d.is_empty()),
    ) else {
        return fail(IssueKind::Malformed);
    };
    if !is_epic_id(app) || !is_epic_id(item) || !is_epic_id(namespace) {
        return fail(IssueKind::EntrySkipped);
    }
    let dir = HostPath::new(dir);
    if !is_safe_folder_path(&dir, os) {
        return fail(IssueKind::RefusedPath);
    }
    if os == HostOs::Windows
        && text("platform").is_some_and(|platform| !platform.eq_ignore_ascii_case("windows"))
    {
        return Ok(None);
    }
    let pending = object.get("pendingVersion").is_some_and(|v| !v.is_null());
    let unfinished = object.get("complete").and_then(Value::as_bool) == Some(false);
    Ok(Some(Entry {
        installation_id: installation_id.to_owned(),
        app_name: app.to_owned(),
        item_id: item.to_owned(),
        namespace: namespace.to_owned(),
        dir,
        version: text("version").and_then(clean_text),
        launch_executable: text("launchExecutable")
            .filter(|exe| is_safe_relative_path(exe))
            .map(str::to_owned),
        incomplete: pending || unfinished,
        parent: text("parentInstallationId")
            .filter(|p| !p.is_empty())
            .map(str::to_owned),
    }))
}
