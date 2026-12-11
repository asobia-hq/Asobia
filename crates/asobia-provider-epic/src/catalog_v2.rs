//! The new launcher's catalog cache (v2, `com.epicgames.eglv2`):
//!
//! ```text
//! <LocalAppData>\com.epicgames.eglv2\cache\prod\catalog-cache.json
//!   { "schemaVersion": 1, "locale": "...",
//!     "items": { "<itemId>": { "cachedAt", "expiresAt",
//!                "item": { id, namespace, title, categories: [{path}],
//!                          mainGameItem, keyImages: [{type, url, md5, ...}], ... } } } }
//! ```
//!
//! Plain JSON (the old `catcache.bin` was base64 of a list). It gives what
//! the new install list lacks: the title, the categories (the kind), whether
//! the item is an add-on of another game (`mainGameItem`), and the pictures
//! (`keyImages`, the same types and addresses as the old cache, plus the
//! `md5` the launcher names its own copy of a picture by). The launcher
//! rewrites it about every 30 minutes; an item it dropped is simply not
//! there, and the scan falls back to other sources (`v2.rs`).
//!
//! Only the items of installed games are kept, found by their `itemId`.
//! Nothing else of the cache becomes anything: it is not the user's library.
//!
//! **The file is hostile**, like the old one: at most
//! [`MAX_V2_CATALOG_BYTES`] are read; the typed reader keeps only the fields
//! it needs of the wanted items and reads everything else past without
//! building a tree; at most [`MAX_CATALOG_ITEMS`] items, [`MAX_IMAGES_PER_ITEM`]
//! images and [`MAX_LIST_ENTRIES`] categories are looked at; a field of the
//! wrong type is a missing field; nesting stops at `serde_json`'s 128 levels.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use asobia_api::{AppKind, HostApi, HostError, HostPath, IssueKind};
use serde::Deserialize;
use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::catalog::{Image, Images, KeysSeen, Lenient, skip_scalars};
use crate::issues::Issues;
use crate::item::clean_text;
use crate::limits::{MAX_CATALOG_ITEMS, MAX_ID_CHARS, MAX_LIST_ENTRIES, MAX_V2_CATALOG_BYTES};

/// The cache's place under the new launcher's data folder.
pub(crate) const CATALOG_FILE: &str = "cache/prod/catalog-cache.json";

/// What the issues name: a label, never a path.
pub(crate) const SUBJECT: &str = "catalog-cache.json";

/// The one schema version seen (December 2026). Another is read all the
/// same, with an issue.
const KNOWN_SCHEMA: u64 = 1;

/// What the cache says about one item.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CatalogItem {
    pub(crate) namespace: Option<String>,
    /// Cleaned of control and invisible characters, cut short.
    pub(crate) title: Option<String>,
    /// The `path` of each category, in lower case (`games`, `applications`).
    pub(crate) categories: Vec<String>,
    /// `mainGameItem` names another item: this one is an add-on.
    pub(crate) add_on: bool,
    pub(crate) images: Vec<Image>,
}

impl CatalogItem {
    /// The kind the categories say, or `None` when they say nothing that
    /// tells. The same words as the old manifests' `AppCategories`.
    pub(crate) fn kind(&self) -> Option<AppKind> {
        let has = |word: &str| self.categories.iter().any(|c| c == word);
        if self.add_on || has("addons") {
            Some(AppKind::Dlc)
        } else if has("plugins") || has("engines") {
            Some(AppKind::Tool)
        } else if has("games") {
            Some(AppKind::Game)
        } else if has("applications") || has("software") {
            Some(AppKind::Application)
        } else {
            None
        }
    }
}

/// The items of `wanted` (item ids) in the cache under `root`. No file is an
/// empty answer without a word (the launcher has not cached yet); a file
/// that cannot be used is one issue and an empty answer.
pub(crate) fn read_items(
    host: &dyn HostApi,
    root: &HostPath,
    wanted: &BTreeSet<String>,
    issues: &mut Issues,
) -> BTreeMap<String, CatalogItem> {
    if wanted.is_empty() {
        return BTreeMap::new();
    }
    let bytes = match host.read_file(&root.join(CATALOG_FILE), MAX_V2_CATALOG_BYTES) {
        Ok(bytes) => bytes,
        Err(HostError::NotFound) => return BTreeMap::new(),
        Err(error) => {
            issues.host(error, SUBJECT);
            return BTreeMap::new();
        }
    };
    match items_in(&bytes, wanted) {
        Some(parsed) => {
            if parsed.schema.is_some_and(|v| v != KNOWN_SCHEMA) {
                issues.add(IssueKind::UnknownFormat, SUBJECT);
            }
            // An item with a key twice is treated as missing (the scan's
            // fallbacks name and sort the game), with an issue.
            for _ in &parsed.refused {
                issues.add(IssueKind::Malformed, SUBJECT);
            }
            parsed.items
        }
        None => {
            issues.add(IssueKind::Malformed, SUBJECT);
            BTreeMap::new()
        }
    }
}

/// What a cache file held of the wanted items.
#[derive(Debug, Default)]
pub(crate) struct Parsed {
    pub(crate) schema: Option<u64>,
    pub(crate) items: BTreeMap<String, CatalogItem>,
    /// Wanted items not used because a key they are read by is there twice
    /// (in the item, in a part of it that is read, or the item's own id
    /// twice in `items`): which one is meant is not known.
    pub(crate) refused: BTreeSet<String>,
}

/// The wanted items of a cache file, `None` when it is not a cache (not
/// JSON, not an object, no `items` object, too many items).
pub(crate) fn items_in(file: &[u8], wanted: &BTreeSet<String>) -> Option<Parsed> {
    let file = file.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(file);
    let mut reader = serde_json::Deserializer::from_slice(file);
    let parsed = Top { wanted }.deserialize(&mut reader).ok()?;
    reader.end().ok()?;
    Some(parsed)
}

// ---- the typed reader -------------------------------------------------------

/// The whole file: `schemaVersion` and `items`, the rest read past.
struct Top<'w> {
    wanted: &'w BTreeSet<String>,
}

impl<'de> DeserializeSeed<'de> for Top<'_> {
    type Value = Parsed;

    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<Parsed, D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Top<'_> {
    type Value = Parsed;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a catalog cache")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Parsed, A::Error> {
        let mut schema = None;
        let mut items = None;
        let mut seen = KeysSeen::default();
        while let Some(key) = map.next_key::<String>()? {
            if matches!(key.as_str(), "schemaVersion" | "items") && seen.again(&key) {
                return Err(de::Error::custom("a key twice"));
            }
            match key.as_str() {
                "schemaVersion" => schema = map.next_value::<Lenient<u64>>()?.0,
                "items" => {
                    items = Some(map.next_value_seed(ItemsSeed {
                        wanted: self.wanted,
                    })?);
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        let (items, refused) = items.ok_or_else(|| de::Error::custom("no items"))?;
        Ok(Parsed {
            schema,
            items,
            refused,
        })
    }
}

/// `items`: an object by item id. Only wanted ids are read into anything.
struct ItemsSeed<'w> {
    wanted: &'w BTreeSet<String>,
}

/// The items kept, and the wanted ids refused for a key twice.
type Gathered = (BTreeMap<String, CatalogItem>, BTreeSet<String>);

impl<'de> DeserializeSeed<'de> for ItemsSeed<'_> {
    type Value = Gathered;

    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for ItemsSeed<'_> {
    type Value = Gathered;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("catalog items by id")
    }

    /// At most [`MAX_CATALOG_ITEMS`] items; one more refuses the file.
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut found = BTreeMap::new();
        let mut refused = BTreeSet::new();
        let mut seen = 0usize;
        while let Some(id) = map.next_key::<String>()? {
            seen += 1;
            if seen > MAX_CATALOG_ITEMS {
                return Err(de::Error::custom("too many items"));
            }
            if !self.wanted.contains(&id) {
                map.next_value::<IgnoredAny>()?;
                continue;
            }
            let raw = map.next_value::<Cached>()?.0;
            if raw.duplicate || found.contains_key(&id) || refused.contains(&id) {
                found.remove(&id);
                refused.insert(id);
                continue;
            }
            // An item that names another id than its key is not trusted as either.
            if raw.id.as_ref().is_some_and(|own| *own != id) {
                continue;
            }
            found.entry(id).or_insert_with(|| CatalogItem {
                namespace: raw.namespace,
                title: raw.title.as_deref().and_then(clean_text),
                categories: raw.categories,
                add_on: raw
                    .main_game
                    .is_some_and(|main| raw.id.as_ref() != Some(&main)),
                images: raw.images,
            });
        }
        Ok((found, refused))
    }
}

/// One cache entry, `{cachedAt, expiresAt, item}`: only `item` is read.
#[derive(Default)]
struct Cached(RawItem);

impl<'de> Deserialize<'de> for Cached {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct CachedVisitor;

        impl<'de> Visitor<'de> for CachedVisitor {
            type Value = Cached;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a cache entry")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Cached, A::Error> {
                let mut item = RawItem::default();
                let mut twice = false;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "item" {
                        twice |= item.read;
                        item = map.next_value()?;
                        item.read = true;
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                item.duplicate |= twice;
                Ok(Cached(item))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Cached, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Cached::default())
            }

            skip_scalars!(Cached, Cached::default());
        }

        d.deserialize_any(CachedVisitor)
    }
}

/// The fields of an item this provider uses, each lenient.
#[derive(Default)]
struct RawItem {
    id: Option<String>,
    namespace: Option<String>,
    title: Option<String>,
    categories: Vec<String>,
    /// `mainGameItem`: `Some` when it is an object, with its id if it has one
    /// (an empty text when it has none).
    main_game: Option<String>,
    images: Vec<Image>,
    /// A key this reader uses was there twice, here or in a part it reads.
    duplicate: bool,
    /// Set by the entry once `item` was read (to tell `item` twice).
    read: bool,
}

/// An id is kept only as a short text; anything longer is no id of Epic's.
fn short(text: Option<String>) -> Option<String> {
    text.filter(|t| t.chars().count() <= MAX_ID_CHARS)
}

impl<'de> Deserialize<'de> for RawItem {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct ItemVisitor;

        impl<'de> Visitor<'de> for ItemVisitor {
            type Value = RawItem;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a catalog item")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RawItem, A::Error> {
                let mut item = RawItem::default();
                let mut seen = KeysSeen::default();
                while let Some(key) = map.next_key::<String>()? {
                    if matches!(
                        key.as_str(),
                        "id" | "namespace" | "title" | "categories" | "mainGameItem" | "keyImages"
                    ) && seen.again(&key)
                    {
                        item.duplicate = true;
                    }
                    match key.as_str() {
                        "id" => item.id = short(map.next_value::<Lenient<String>>()?.0),
                        "namespace" => {
                            item.namespace = short(map.next_value::<Lenient<String>>()?.0);
                        }
                        "title" => item.title = map.next_value::<Lenient<String>>()?.0,
                        "categories" => {
                            let categories = map.next_value::<Categories>()?;
                            item.duplicate |= categories.1;
                            item.categories = categories.0;
                        }
                        "mainGameItem" => {
                            let main = map.next_value::<MainGame>()?;
                            item.duplicate |= main.1;
                            item.main_game = main.0;
                        }
                        "keyImages" => {
                            item.images = map.next_value::<Images>()?.0;
                            item.duplicate |= item.images.iter().any(|i| i.duplicate_key);
                        }
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(item)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<RawItem, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(RawItem::default())
            }

            skip_scalars!(RawItem, RawItem::default());
        }

        d.deserialize_any(ItemVisitor)
    }
}

/// `categories`: a list of `{path}`, the paths in lower case, cut short; at
/// most [`MAX_LIST_ENTRIES`] are kept, the rest read past.
#[derive(Default)]
struct Categories(Vec<String>, bool);

impl<'de> Deserialize<'de> for Categories {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct CategoriesVisitor;

        impl<'de> Visitor<'de> for CategoriesVisitor {
            type Value = Categories;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a list of categories")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Categories, A::Error> {
                let mut paths = Vec::new();
                let mut twice = false;
                loop {
                    if paths.len() >= MAX_LIST_ENTRIES {
                        while seq.next_element::<IgnoredAny>()?.is_some() {}
                        break;
                    }
                    match seq.next_element::<Category>()? {
                        Some(Category(_, true)) => twice = true,
                        Some(Category(Some(path), false)) => paths.push(
                            path.chars()
                                .take(MAX_ID_CHARS)
                                .collect::<String>()
                                .to_lowercase(),
                        ),
                        Some(Category(None, false)) => {}
                        None => break,
                    }
                }
                Ok(Categories(paths, twice))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Categories, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Categories::default())
            }

            skip_scalars!(Categories, Categories::default());
        }

        d.deserialize_any(CategoriesVisitor)
    }
}

/// One category: its `path`, if it is text; and whether `path` came twice.
#[derive(Default)]
struct Category(Option<String>, bool);

impl<'de> Deserialize<'de> for Category {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct CategoryVisitor;

        impl<'de> Visitor<'de> for CategoryVisitor {
            type Value = Category;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a category")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Category, A::Error> {
                let mut path = None;
                let mut twice = false;
                let mut seen = false;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "path" {
                        twice |= std::mem::replace(&mut seen, true);
                        path = map.next_value::<Lenient<String>>()?.0;
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(Category(path, twice))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Category, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Category::default())
            }

            skip_scalars!(Category, Category::default());
        }

        d.deserialize_any(CategoryVisitor)
    }
}

/// `mainGameItem`: `null` for a game; an object (with the main game's `id`)
/// for an add-on. The flag: `id` came twice.
#[derive(Default)]
struct MainGame(Option<String>, bool);

impl<'de> Deserialize<'de> for MainGame {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct MainGameVisitor;

        impl<'de> Visitor<'de> for MainGameVisitor {
            type Value = MainGame;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("the main game")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<MainGame, A::Error> {
                let mut id = None;
                let mut twice = false;
                let mut seen = false;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "id" {
                        twice |= std::mem::replace(&mut seen, true);
                        id = short(map.next_value::<Lenient<String>>()?.0);
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(MainGame(Some(id.unwrap_or_default()), twice))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<MainGame, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(MainGame::default())
            }

            skip_scalars!(MainGame, MainGame::default());
        }

        d.deserialize_any(MainGameVisitor)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const ITEM: &str = "fedcba9876543210fedcba9876543210";
    const NS: &str = "0123456789abcdef0123456789abcdef";

    fn cache(items: Value) -> Vec<u8> {
        json!({"schemaVersion": 1, "locale": "en-US", "items": items})
            .to_string()
            .into_bytes()
    }

    fn entry(item: Value) -> Value {
        json!({"cachedAt": 1, "expiresAt": 2, "item": item})
    }

    fn game() -> Value {
        json!({
            "id": ITEM,
            "namespace": NS,
            "title": "Thing: The Game",
            "developer": "Someone",
            "categories": [{"path": "games"}, {"path": "applications"}],
            "mainGameItem": null,
            "customAttributes": {"CloudSaveFolder": {"type": "STRING", "value": "x"}},
            "keyImages": [
                {"type": "DieselGameBoxTall", "url": "https://cdn1.epicgames.com/a/tall.jpg",
                 "md5": "0123456789abcdef0123456789abcdef", "width": 1200, "height": 1600},
                {"type": "DieselGameBox", "url": "https://cdn1.epicgames.com/a/wide.jpg",
                 "md5": "fedcba9876543210fedcba9876543210"}
            ]
        })
    }

    fn wanted() -> BTreeSet<String> {
        [ITEM.to_owned()].into()
    }

    #[test]
    fn a_wanted_item_gives_its_title_kind_and_pictures() {
        let other =
            json!({"id": "other", "title": "Not installed", "categories": [{"path": "games"}]});
        let file = cache(json!({ITEM: entry(game()), "other": entry(other)}));
        let parsed = items_in(&file, &wanted()).unwrap();
        assert_eq!(parsed.schema, Some(1));
        assert_eq!(parsed.items.len(), 1, "only what is wanted is kept");
        let item = &parsed.items[ITEM];
        assert_eq!(item.namespace.as_deref(), Some(NS));
        assert_eq!(item.title.as_deref(), Some("Thing: The Game"));
        assert_eq!(item.kind(), Some(AppKind::Game));
        assert!(!item.add_on);
        assert_eq!(item.images.len(), 2);
        assert_eq!(
            item.images[0].md5.as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
    }

    #[test]
    fn the_kinds_the_categories_and_the_main_game_say() {
        let kind_of = |edit: &dyn Fn(&mut Value)| {
            let mut item = game();
            edit(&mut item);
            let parsed = items_in(&cache(json!({ITEM: entry(item)})), &wanted()).unwrap();
            parsed.items[ITEM].kind()
        };
        assert_eq!(
            kind_of(&|v| v["mainGameItem"] = json!({"id": "maingame"})),
            Some(AppKind::Dlc)
        );
        assert_eq!(
            kind_of(&|v| v["mainGameItem"] = json!({"id": ITEM})),
            Some(AppKind::Game),
            "an item that names itself is no add-on"
        );
        assert_eq!(
            kind_of(&|v| v["categories"] = json!([{"path": "addons"}])),
            Some(AppKind::Dlc)
        );
        assert_eq!(
            kind_of(&|v| v["categories"] = json!([{"path": "Applications"}])),
            Some(AppKind::Application)
        );
        assert_eq!(kind_of(&|v| v["categories"] = json!([])), None);
        assert_eq!(kind_of(&|v| v["categories"] = json!("games")), None);
        assert_eq!(
            kind_of(&|v| v["categories"] = json!([7, {"path": 3}, {"path": "GAMES"}])),
            Some(AppKind::Game)
        );
    }

    #[test]
    fn what_is_not_a_cache_is_refused() {
        for bad in [
            &b""[..],
            b"[]",
            b"7",
            b"{",
            b"{\"items\": []}",
            b"{\"schemaVersion\": 1}",
            b"\xff\xfe",
        ] {
            assert!(items_in(bad, &wanted()).is_none(), "{bad:?}");
        }
        let ok = items_in(b"\xEF\xBB\xBF{\"items\": {}}", &wanted()).unwrap();
        assert!(ok.items.is_empty());
    }

    #[test]
    fn odd_fields_are_missing_fields_not_errors() {
        let item = json!({
            "id": ITEM, "namespace": 5, "title": ["x"], "categories": {"path": "games"},
            "mainGameItem": "yes", "keyImages": "none"
        });
        let parsed = items_in(&cache(json!({ITEM: entry(item)})), &wanted()).unwrap();
        let item = &parsed.items[ITEM];
        assert_eq!(item, &CatalogItem::default());
        // An entry whose item is not an object, or names another id.
        for item in [
            json!(null),
            json!("x"),
            json!([1, 2]),
            json!({"id": "other"}),
        ] {
            let parsed = items_in(&cache(json!({ITEM: entry(item.clone())})), &wanted()).unwrap();
            assert!(
                parsed
                    .items
                    .get(ITEM)
                    .is_none_or(|i| *i == CatalogItem::default()),
                "{item}"
            );
        }
        let parsed = items_in(
            &cache(json!({ITEM: entry(json!({"id": "other"}))})),
            &wanted(),
        );
        assert!(
            parsed.unwrap().items.is_empty(),
            "another id is not this item"
        );
    }

    #[test]
    fn an_item_with_a_key_twice_is_not_used() {
        let text =
            |item: &str| format!(r#"{{"schemaVersion":1,"items":{{"{ITEM}":{{"item":{item}}}}}}}"#);
        let good =
            r#"{"id":"ITEM","title":"Thing","categories":[{"path":"games"}],"mainGameItem":null}"#
                .replace("ITEM", ITEM);
        let parsed = items_in(text(&good).as_bytes(), &wanted()).unwrap();
        assert_eq!(parsed.items[ITEM].kind(), Some(AppKind::Game));
        for twice in [
            // `categories` twice: the second would make the game an add-on.
            r#"{"id":"ITEM","categories":[{"path":"games"}],"categories":[{"path":"addons"}]}"#,
            r#"{"id":"ITEM","title":"A","title":"B"}"#,
            r#"{"id":"ITEM","categories":[{"path":"games","path":"addons"}]}"#,
            r#"{"id":"ITEM","mainGameItem":{"id":"ITEM","id":"other"}}"#,
            r#"{"id":"ITEM","keyImages":[{"type":"DieselGameBoxTall","url":"https://cdn1.epicgames.com/a.jpg","url":"https://cdn1.epicgames.com/b.jpg"}]}"#,
        ] {
            let item = twice.replace("ITEM", ITEM);
            let parsed = items_in(text(&item).as_bytes(), &wanted()).unwrap();
            assert!(parsed.items.is_empty(), "{item}");
            assert!(parsed.refused.contains(ITEM), "{item}");
        }
        // The item itself twice in `items`, or `item` twice in its entry.
        for file in [
            format!(r#"{{"items":{{"{ITEM}":{{"item":{good}}},"{ITEM}":{{"item":{good}}}}}}}"#),
            format!(r#"{{"items":{{"{ITEM}":{{"item":{good},"item":{good}}}}}}}"#),
        ] {
            let parsed = items_in(file.as_bytes(), &wanted()).unwrap();
            assert!(parsed.items.is_empty(), "{file}");
        }
        // `items` twice: not a cache.
        let file = format!(r#"{{"items":{{}},"items":{{"{ITEM}":{{"item":{good}}}}}}}"#);
        assert!(items_in(file.as_bytes(), &wanted()).is_none());
        // A key the reader does not use may come twice.
        let item = r#"{"id":"ITEM","title":"Thing","developer":"a","developer":"b"}"#
            .replace("ITEM", ITEM);
        let parsed = items_in(text(&item).as_bytes(), &wanted()).unwrap();
        assert_eq!(parsed.items[ITEM].title.as_deref(), Some("Thing"));
    }

    #[test]
    fn a_title_is_cleaned_and_cut() {
        let mut item = game();
        item["title"] = json!(format!("  Th\u{202E}ing{}", "x".repeat(10_000)));
        let parsed = items_in(&cache(json!({ITEM: entry(item)})), &wanted()).unwrap();
        let title = parsed.items[ITEM].title.clone().unwrap();
        assert!(title.starts_with("Thingx"), "{title}");
        assert!(title.chars().count() <= crate::limits::MAX_TEXT_CHARS);
    }

    #[test]
    fn too_many_items_refuse_the_file_and_deep_nesting_is_read_past() {
        let mut text = String::from("{\"items\":{");
        for i in 0..=MAX_CATALOG_ITEMS {
            if i > 0 {
                text.push(',');
            }
            text.push_str(&format!("\"k{i}\":0"));
        }
        text.push_str("}}");
        assert!(items_in(text.as_bytes(), &wanted()).is_none());
        let deep = format!(
            "{{\"items\":{{\"{ITEM}\":{}{}}}}}",
            "[".repeat(100_000),
            "]".repeat(100_000)
        );
        // Read past without a deep stack or a tree: the item is just empty.
        let parsed = items_in(deep.as_bytes(), &wanted()).unwrap();
        assert_eq!(parsed.items[ITEM], CatalogItem::default());
        let deep_title = format!(
            "{{\"items\":{{\"{ITEM}\":{{\"item\":{{\"title\":{}{}}}}}}}}}",
            "[".repeat(100_000),
            "]".repeat(100_000)
        );
        let parsed = items_in(deep_title.as_bytes(), &wanted()).unwrap();
        assert_eq!(parsed.items[ITEM].title, None);
    }

    #[test]
    fn another_schema_is_read_with_an_issue() {
        let mut host = asobia_api::fake_host::FakeHost::new(asobia_api::HostOs::Windows);
        let root = HostPath::new(r"C:\Local\launcher");
        let mut file: Value = serde_json::from_slice(&cache(json!({ITEM: entry(game())}))).unwrap();
        file["schemaVersion"] = json!(2);
        host.add_file(
            r"C:\Local\launcher\cache\prod\catalog-cache.json",
            file.to_string(),
        );
        let mut issues = Issues::default();
        let items = read_items(&host, &root, &wanted(), &mut issues);
        assert_eq!(items.len(), 1);
        let issues = issues.into_vec();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].kind, IssueKind::UnknownFormat);
        assert_eq!(issues[0].subject.as_deref(), Some(SUBJECT));
    }

    proptest::proptest! {
        #[test]
        fn random_bytes_never_panic(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..2048)) {
            let _ = items_in(&bytes, &wanted());
        }

        #[test]
        fn random_json_shapes_never_panic(text in "[\\[\\]{}\":,a-z0-9 ]{0,400}") {
            let _ = items_in(text.as_bytes(), &wanted());
        }
    }
}
