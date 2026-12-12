//! The games the player owns, installed or not, from the new launcher's own
//! cache of its library (v2, `com.epicgames.eglv2`). No sign-in, no network:
//! the launcher wrote these files the last time it ran with someone signed in.
//!
//! ```text
//! <LocalAppData>\com.epicgames.eglv2\cache\prod\account\
//!   <32 hex digits>\                      one folder per Epic account that signed in here (its id)
//!     library-cache.json                  the owned list (read)
//!     platform-availability-cache.json    which owned games run on this system (read)
//!     anything else                       never read (`playtime-cache.json` too: it
//!                                         holds the account's id in every entry)
//! ```
//!
//! The folder names are personal ids: they are only compared here, never
//! put into a copy, an issue or a log. Through the plugin they are opaque
//! names the host made up (`docs/spec/plugins.md`, `account_files`).
//!
//! # One account, never a mix
//!
//! A computer may keep the folders of every account that ever signed in (a
//! sibling's, an old one). Nothing in the files this provider may read says
//! whose is whose, so the lists are never merged: only the folder whose
//! `library-cache.json` changed last is read (the account that used the
//! launcher last), and an issue counts the others. Two lists changed at the
//! very same time cannot be told apart: none is read (the list is not whole),
//! never one picked by a name the plugin's host makes up anew at each start.
//!
//! # The owned list
//!
//! `library-cache.json`: `{"items": [...], "schemaVersion": 3, ...}`; each
//! item:
//!
//! | Field | Used as |
//! |---|---|
//! | `appId.appName` | the game's id (`AppName`), the copy's key as for an install |
//! | `appId.itemId`, `appId.namespaceId` | the catalog item (title, kind, pictures) and the store page |
//! | `owned` | `true`: owned; `false`: not taken; anything else: a doubt (below) |
//! | `recordType` | only `APPLICATION` (any case) is taken when it is text |
//! | `title` | a title when the catalog lacks one |
//!
//! Nothing else of an item is read into anything (the date of purchase, the
//! tags, the relationship id), and nothing of the file's other fields (the
//! times, the state token).
//!
//! # When the list cannot be trusted
//!
//! The list is "not whole" (the scan then says `not_installed_incomplete`:
//! a not-installed copy it does not give is never taken as gone) when no
//! folder or no list is there, one cannot be looked at, the file is not
//! JSON (or not an object where one is read), has a key twice in a part
//! that is read, its `schemaVersion` is not 3, it has more than
//! [`MAX_OWNED_ENTRIES`] items, or an item has an id that is not a plain id
//! or an `owned` that is no flag. Installed games are never touched by it.
//!
//! One owned game that cannot be shown yet (the catalog cache does not hold
//! its item, or gives it no kind this provider knows) does not make the
//! whole list doubtful: its `AppName` is "kept" (`not_installed_kept`), so
//! its copy stays as it is while every other copy the list no longer has
//! goes (a refund, another account's games).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::marker::PhantomData;

use asobia_api::{
    AppKind, CloudInfo, CopyFlags, CopyRecord, EntryKind, ExternalId, HostApi, HostError, HostOs,
    HostPath, InstallState, IssueKind, MAX_ACCOUNT_FOLDERS, SaveRoots, StorePageRef,
    is_account_folder_name,
};
use serde::Deserialize;
use serde::de::{self, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::catalog::{Lenient, pictures_of};
use crate::catalog_v2::{self, CatalogItem};
use crate::issues::Issues;
use crate::item::clean_text;
use crate::limits::{MAX_OWNED_ENTRIES, MAX_OWNED_GAMES, MAX_OWNED_LIST_BYTES};
use crate::names::is_epic_id;
use crate::v2::{cover_md5, hero_url, local_pictures_of};

/// The folder of the account folders, under the new launcher's data folder.
pub(crate) const ACCOUNTS_DIR: &str = "cache/prod/account";
/// The files of one account folder the grant names. Never one that holds
/// the account's id (the plugin sees the folder under an opaque name only;
/// checked on real files, `docs/spec/provider-epic.md`).
pub(crate) const LIBRARY_FILE: &str = "library-cache.json";
pub(crate) const AVAILABILITY_FILE: &str = "platform-availability-cache.json";

/// The one schema version of the list seen (December 2026).
const KNOWN_SCHEMA: u64 = 3;

/// The most entries of the folder of account folders looked at.
const MAX_FOLDER_ENTRIES: u32 = 256;

/// One owned game of the list, checked: three plain ids and a title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnedEntry {
    pub(crate) app_name: String,
    pub(crate) item_id: String,
    pub(crate) namespace: String,
    pub(crate) title: Option<String>,
}

/// What the owned list of the newest folder gave.
#[derive(Debug, Default)]
pub(crate) struct OwnedList {
    /// Sorted by `AppName`.
    pub(crate) entries: Vec<OwnedEntry>,
    /// The `AppName`s the launcher says do not run on this system.
    pub(crate) not_for_here: BTreeSet<String>,
    /// False when the list could not be looked at whole (see the module).
    pub(crate) complete: bool,
}

/// The owned list of the account that used the launcher last, under the new
/// launcher's data folder `root`. Never fails: what went wrong is an issue
/// and a list that is not whole.
pub(crate) fn read_owned(host: &dyn HostApi, root: &HostPath, issues: &mut Issues) -> OwnedList {
    let mut list = OwnedList::default();
    let Some(folder) = newest_folder(host, root, issues) else {
        return list;
    };
    let bytes = match host.read_file(&folder.join(LIBRARY_FILE), MAX_OWNED_LIST_BYTES) {
        Ok(bytes) => bytes,
        Err(error) => {
            issues.host(error, LIBRARY_FILE);
            return list;
        }
    };
    let Some(parsed) = parse_library(&bytes) else {
        issues.add(IssueKind::Malformed, LIBRARY_FILE);
        return list;
    };
    let mut complete = true;
    if parsed.schema != Some(KNOWN_SCHEMA) {
        issues.add(IssueKind::UnknownFormat, LIBRARY_FILE);
        complete = false;
    }
    if parsed.cut {
        issues.add(IssueKind::TooLarge, LIBRARY_FILE);
        complete = false;
    }
    let Some(items) = parsed.items else {
        issues.add(IssueKind::Malformed, LIBRARY_FILE);
        return list;
    };
    let mut seen = BTreeSet::new();
    for raw in items {
        match entry_of(raw) {
            Ok(Some(entry)) => {
                if seen.insert(entry.app_name.clone()) {
                    list.entries.push(entry);
                } else {
                    let id = asobia_api::ExternalId(entry.app_name);
                    issues.push(
                        asobia_api::Issue::new(IssueKind::EntrySkipped, LIBRARY_FILE).for_game(id),
                    );
                }
            }
            Ok(None) => {}
            Err(kind) => {
                issues.add(kind, LIBRARY_FILE);
                complete = false;
            }
        }
    }
    list.entries.sort_by(|a, b| a.app_name.cmp(&b.app_name));
    list.not_for_here = read_availability(host, &folder, issues);
    list.complete = complete;
    list
}

/// What the owned list adds to a scan.
pub(crate) struct NotInstalled {
    /// One copy per owned game that is not installed, sorted by `AppName`.
    pub(crate) copies: Vec<CopyRecord>,
    /// The `AppName`s of owned items that cannot be shown yet: the catalog
    /// cache does not hold them (it is rewritten about every half hour) or
    /// gives them no kind this provider knows. A copy of one is kept as it
    /// is, never taken as gone. Sorted.
    pub(crate) kept: Vec<ExternalId>,
    /// False when a not-installed game may be missing from `copies` and
    /// `kept`: the list was not whole, or there were more than
    /// [`MAX_OWNED_GAMES`] games (or as many items kept).
    pub(crate) complete: bool,
}

/// The copies of the owned games of `owned` that are not among `installed`
/// (`AppName`s), each `not_installed`, under the same key an install of it
/// has (no account, the `AppName`): an owned game that gets installed stays
/// one copy. Only games: add-ons, tools, programs, Unreal Engine items and
/// games that do not run on this system are left out and counted in an issue;
/// owned items that cannot be shown yet are kept (see [`NotInstalled::kept`]).
pub(crate) fn not_installed_copies(
    host: &dyn HostApi,
    root: &HostPath,
    owned: &OwnedList,
    installed: &BTreeSet<&str>,
    catalog: &BTreeMap<String, CatalogItem>,
    issues: &mut Issues,
) -> NotInstalled {
    let mut complete = owned.complete;
    let mut copies = Vec::new();
    let mut kept = Vec::new();
    let (mut add_ons, mut not_games, mut not_here) = (0usize, 0usize, 0usize);
    let (mut not_in_catalog, mut no_kind) = (0usize, 0usize);
    for entry in &owned.entries {
        if installed.contains(entry.app_name.as_str()) {
            continue;
        }
        let item = catalog.get(&entry.item_id).filter(|item| {
            item.namespace
                .as_ref()
                .is_none_or(|ns| *ns == entry.namespace)
        });
        let kind = match item {
            None => {
                not_in_catalog += 1;
                None
            }
            Some(item) => match item.kind() {
                Some(kind) => Some((item, kind)),
                None => {
                    no_kind += 1;
                    None
                }
            },
        };
        let Some((item, kind)) = kind else {
            if kept.len() >= MAX_OWNED_GAMES {
                issues.add(IssueKind::TooLarge, LIBRARY_FILE);
                complete = false;
                break;
            }
            kept.push(ExternalId(entry.app_name.clone()));
            continue;
        };
        match kind {
            AppKind::Game if entry.namespace != UNREAL_NAMESPACE => {}
            AppKind::Dlc => {
                add_ons += 1;
                continue;
            }
            _ => {
                not_games += 1;
                continue;
            }
        }
        if owned.not_for_here.contains(&entry.app_name) {
            not_here += 1;
            continue;
        }
        if copies.len() >= MAX_OWNED_GAMES {
            issues.add(IssueKind::TooLarge, LIBRARY_FILE);
            complete = false;
            break;
        }
        copies.push(copy_of(host, root, entry, item));
    }
    for (count, what) in [
        (add_ons, "add-ons"),
        (not_games, "not games"),
        (not_here, "not for this system"),
    ] {
        if count > 0 {
            issues.add(
                IssueKind::EntrySkipped,
                format!("{LIBRARY_FILE}: {count} {what} (not shown)"),
            );
        }
    }
    if not_in_catalog > 0 {
        issues.add(
            IssueKind::Missing,
            format!(
                "{LIBRARY_FILE}: {not_in_catalog} unknown to {} (not shown, kept)",
                catalog_v2::SUBJECT
            ),
        );
    }
    if no_kind > 0 {
        issues.add(
            IssueKind::UnknownFormat,
            format!(
                "{LIBRARY_FILE}: {no_kind} of no kind {} names (not shown, kept)",
                catalog_v2::SUBJECT
            ),
        );
    }
    NotInstalled {
        copies,
        kept,
        complete,
    }
}

/// The namespace of Unreal Engine's own items (the engine, its samples):
/// never games of the library.
const UNREAL_NAMESPACE: &str = "ue";

/// The copy of one owned game that is not installed: its title, its
/// pictures (the launcher's own copies when it keeps them, else by address,
/// downloaded by the daemon) and its store page.
fn copy_of(
    host: &dyn HostApi,
    root: &HostPath,
    entry: &OwnedEntry,
    item: &CatalogItem,
) -> CopyRecord {
    let images = item.images.as_slice();
    CopyRecord {
        external_id: ExternalId(entry.app_name.clone()),
        account: None,
        title: item.title.clone().or_else(|| entry.title.clone()),
        kind: AppKind::Game,
        install: InstallState::NotInstalled,
        save_roots: SaveRoots::default(),
        local_assets: local_pictures_of(
            host,
            root,
            cover_md5(images).as_deref(),
            hero_url(images).as_deref(),
        ),
        remote_assets: pictures_of(images),
        store_page: Some(StorePageRef {
            namespace: entry.namespace.clone(),
            item_id: Some(entry.item_id.clone()),
            app_name: Some(entry.app_name.clone()),
        }),
        store_art: None,
        cloud: CloudInfo::default(),
        flags: CopyFlags::default(),
    }
}

/// The account folder whose list changed last, or `None` (with an issue)
/// when there is none to read or the newest cannot be told.
fn newest_folder(host: &dyn HostApi, root: &HostPath, issues: &mut Issues) -> Option<HostPath> {
    let dir = root.join(ACCOUNTS_DIR);
    let entries = match host.list_dir(&dir, MAX_FOLDER_ENTRIES) {
        Ok(entries) => entries,
        // Nobody ever signed in to the new launcher here, or the folder went.
        Err(HostError::NotFound) => {
            issues.add(IssueKind::Missing, LIBRARY_FILE);
            return None;
        }
        Err(error) => {
            issues.host(error, LIBRARY_FILE);
            return None;
        }
    };
    let names: Vec<&str> = entries
        .iter()
        .filter(|e| e.kind == EntryKind::Dir && is_account_folder_name(&e.name))
        .map(|e| e.name.as_str())
        .collect();
    if names.len() > MAX_ACCOUNT_FOLDERS {
        issues.add(IssueKind::TooLarge, LIBRARY_FILE);
        return None;
    }
    let mut lists = Vec::new();
    for name in names {
        let folder = dir.join(name);
        match host.stat(&folder.join(LIBRARY_FILE)) {
            Ok(stat) if stat.kind == EntryKind::File => {
                lists.push((stat.modified_unix, stat.modified_nanos, folder));
            }
            // A folder without a list (signed in, never got that far).
            Ok(_) | Err(HostError::NotFound) => {}
            // Which list is the newest cannot be told: none is read.
            Err(error) => {
                issues.host(error, LIBRARY_FILE);
                return None;
            }
        }
    }
    // By time alone: a name says nothing about which account used the launcher
    // last (through the plugin it is made up anew at each start).
    lists.sort_by_key(|(secs, nanos, _)| (*secs, *nanos));
    let others = lists.len().saturating_sub(1);
    if others > 0 {
        issues.add(
            IssueKind::EntrySkipped,
            format!("{LIBRARY_FILE} of {others} other Epic sign-ins (not shown)"),
        );
    }
    let newest = lists.pop();
    match (newest, lists.last()) {
        // Two lists changed at the very same time (copied or restored together): which
        // account is the current one cannot be told, so none is read.
        (Some((secs, nanos, _)), Some((other_secs, other_nanos, _)))
            if (secs, nanos) == (*other_secs, *other_nanos) =>
        {
            issues.add(
                IssueKind::EntrySkipped,
                format!("{LIBRARY_FILE}: two Epic sign-ins changed at the same time (none shown)"),
            );
            None
        }
        (Some((.., folder)), _) => Some(folder),
        (None, _) => {
            issues.add(IssueKind::Missing, LIBRARY_FILE);
            None
        }
    }
}

/// One item of the list: `Ok(None)` for one that is not an owned app; an
/// error for one that should be a game but cannot be trusted.
fn entry_of(raw: RawItem) -> Result<Option<OwnedEntry>, IssueKind> {
    match raw.owned.0 {
        Some(true) => {}
        Some(false) => return Ok(None),
        // No flag (missing, or of another type): whether it is owned cannot be told.
        None => return Err(IssueKind::Malformed),
    }
    if raw
        .record_type
        .0
        .as_deref()
        .is_some_and(|kind| !kind.eq_ignore_ascii_case("APPLICATION"))
    {
        return Ok(None);
    }
    let Some(Object(ids)) = raw.app_id else {
        return Err(IssueKind::Malformed);
    };
    let (Some(app), Some(item), Some(namespace)) = (ids.app.0, ids.item.0, ids.namespace.0) else {
        return Err(IssueKind::Malformed);
    };
    if !is_epic_id(&app) || !is_epic_id(&item) || !is_epic_id(&namespace) {
        return Err(IssueKind::EntrySkipped);
    }
    Ok(Some(OwnedEntry {
        app_name: app,
        item_id: item,
        namespace,
        title: raw.title.0.as_deref().and_then(clean_text),
    }))
}

/// The `AppName`s `platform-availability-cache.json` of `folder` says do not
/// run on this system. No file, or one that cannot be used, hides nothing
/// (the worst is a card of a game that does not run here).
fn read_availability(
    host: &dyn HostApi,
    folder: &HostPath,
    issues: &mut Issues,
) -> BTreeSet<String> {
    let bytes = match host.read_file(&folder.join(AVAILABILITY_FILE), MAX_OWNED_LIST_BYTES) {
        Ok(bytes) => bytes,
        Err(HostError::NotFound) => return BTreeSet::new(),
        Err(error) => {
            issues.host(error, AVAILABILITY_FILE);
            return BTreeSet::new();
        }
    };
    let Some(file) = parse_availability(&bytes) else {
        issues.add(IssueKind::Malformed, AVAILABILITY_FILE);
        return BTreeSet::new();
    };
    let system = match host.os() {
        HostOs::Windows => "windows",
        HostOs::MacOs => "mac",
        HostOs::Linux => "linux",
    };
    if file
        .platform
        .0
        .as_deref()
        .is_some_and(|p| !p.eq_ignore_ascii_case(system))
    {
        // The answers are about another system: none of them is used.
        issues.add(IssueKind::UnknownFormat, AVAILABILITY_FILE);
        return BTreeSet::new();
    }
    file.statuses
        .into_iter()
        .filter(|s| s.status.0.as_deref() == Some("incompatible"))
        .filter_map(|s| s.app_id.and_then(|Object(ids)| ids.app.0))
        .filter(|app| is_epic_id(app))
        .collect()
}

// ---- the typed readers ------------------------------------------------------

/// What `library-cache.json` held.
#[derive(Default)]
pub(crate) struct ParsedLibrary {
    pub(crate) schema: Option<u64>,
    /// `None` when there is no `items` list.
    pub(crate) items: Option<Vec<RawItem>>,
    /// More than [`MAX_OWNED_ENTRIES`] items: the rest was read past.
    pub(crate) cut: bool,
}

/// The file as a list, `None` when it is not one: not JSON, not an object
/// (an array is never read as the fields in order), a key this reader uses
/// there twice, or an item of an odd shape (an item or its `appId` that is
/// no object). Every other field is read past without a tree.
pub(crate) fn parse_library(file: &[u8]) -> Option<ParsedLibrary> {
    let file = file.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(file);
    let Object(raw): Object<RawLibrary> = serde_json::from_slice(file).ok()?;
    let (items, cut) = match raw.items {
        Some(Items(items, cut)) => (Some(items), cut),
        None => (None, false),
    };
    Some(ParsedLibrary {
        schema: raw.schema.0,
        items,
        cut,
    })
}

#[derive(Deserialize)]
struct RawLibrary {
    #[serde(default, rename = "schemaVersion")]
    schema: Lenient<u64>,
    #[serde(default)]
    items: Option<Items>,
}

/// One item as written, each field lenient (a field of the wrong type is a
/// missing field), except `appId`, which must be an object or `null`.
#[derive(Default, Deserialize)]
pub(crate) struct RawItem {
    #[serde(default, rename = "appId")]
    app_id: Option<Object<RawIds>>,
    #[serde(default, rename = "recordType")]
    record_type: Lenient<String>,
    #[serde(default)]
    title: Lenient<String>,
    #[serde(default)]
    owned: Lenient<bool>,
}

/// The three ids of an item.
#[derive(Default, Deserialize)]
struct RawIds {
    #[serde(default, rename = "namespaceId")]
    namespace: Lenient<String>,
    #[serde(default, rename = "itemId")]
    item: Lenient<String>,
    #[serde(default, rename = "appName")]
    app: Lenient<String>,
}

/// `items`: at most [`MAX_OWNED_ENTRIES`] items are kept, the rest read
/// past; the flag says some were.
struct Items(Vec<RawItem>, bool);

impl<'de> Deserialize<'de> for Items {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct ItemsVisitor;

        impl<'de> Visitor<'de> for ItemsVisitor {
            type Value = Items;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a list of owned items")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Items, A::Error> {
                let mut items = Vec::new();
                loop {
                    if items.len() >= MAX_OWNED_ENTRIES {
                        let mut cut = false;
                        while seq.next_element::<IgnoredAny>()?.is_some() {
                            cut = true;
                        }
                        return Ok(Items(items, cut));
                    }
                    match seq.next_element::<Object<RawItem>>()? {
                        Some(Object(item)) => items.push(item),
                        None => return Ok(Items(items, false)),
                    }
                }
            }
        }

        d.deserialize_seq(ItemsVisitor)
    }
}

/// What `platform-availability-cache.json` held.
struct AvailabilityFile {
    platform: Lenient<String>,
    statuses: Vec<RawStatus>,
}

#[derive(Default, Deserialize)]
struct RawStatus {
    #[serde(default, rename = "appId")]
    app_id: Option<Object<RawIds>>,
    #[serde(default)]
    status: Lenient<String>,
}

/// The file, `None` when it is not one (as [`parse_library`]).
fn parse_availability(file: &[u8]) -> Option<AvailabilityFile> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        platform: Lenient<String>,
        #[serde(default)]
        statuses: Option<Statuses>,
    }
    let file = file.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(file);
    let Object(raw): Object<Raw> = serde_json::from_slice(file).ok()?;
    Some(AvailabilityFile {
        platform: raw.platform,
        statuses: raw.statuses.map(|s| s.0).unwrap_or_default(),
    })
}

/// `statuses`: an object by the launcher's own key, at most
/// [`MAX_OWNED_ENTRIES`] values kept, the rest read past.
struct Statuses(Vec<RawStatus>);

impl<'de> Deserialize<'de> for Statuses {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct StatusesVisitor;

        impl<'de> Visitor<'de> for StatusesVisitor {
            type Value = Statuses;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("statuses by key")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Statuses, A::Error> {
                let mut statuses = Vec::new();
                while map.next_key::<IgnoredAny>()?.is_some() {
                    if statuses.len() >= MAX_OWNED_ENTRIES {
                        map.next_value::<IgnoredAny>()?;
                    } else {
                        statuses.push(map.next_value::<Object<RawStatus>>()?.0);
                    }
                }
                Ok(Statuses(statuses))
            }
        }

        d.deserialize_map(StatusesVisitor)
    }
}

/// A `T` read only from a JSON object. A derived reader also takes an array
/// as the fields in order (`[3, []]` would be a list of no items), which no
/// file of the launcher is.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct ObjectVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
            type Value = T;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
                T::deserialize(de::value::MapAccessDeserializer::new(map))
            }
        }

        d.deserialize_map(ObjectVisitor(PhantomData)).map(Object)
    }
}
