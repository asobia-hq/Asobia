//! The pictures of installed games, from the launcher's catalog cache:
//!
//! ```text
//! <ProgramData>\Epic\EpicGamesLauncher\Data\Catalog\catcache.bin
//!   base64( JSON array of catalog items { id, namespace, keyImages: [{type, url, width, height}] } )
//! ```
//!
//! Only the pictures of games this scan found installed are taken: the
//! item is found by the manifest's `(CatalogNamespace, CatalogItemId)` pair,
//! looked up in an index of the wanted pairs. A game whose manifest names no
//! namespace is matched by its item id alone, and only when exactly one item
//! of the catalog has that id. The cache is used for nothing
//! else: what it lists beyond the installed games is not the user's
//! library, so it is never turned into one.
//!
//! **The file is hostile.** Any program of the user may write the folder
//! (as with the manifests), so: at most [`MAX_CATALOG_BYTES`] are read; the
//! base64 is decoded once; the JSON is read by a typed reader that keeps
//! only the three fields it needs (no tree is built, everything else is
//! skipped as it streams past), keeps only items asked for, counts items
//! and images, and reads nesting only as deep as `serde_json` allows (128);
//! a field of the wrong type is a missing field. A picture is taken only
//! when its address is `https://cdn1.epicgames.com/...` ([`MEDIA_HOSTS`]),
//! with no space or odd character and no query or fragment (the real cache
//! has none), so it names neither another host, nor a user, a port or an
//! address. The daemon checks it again against the
//! plugin's manifest before asking for anything.
//!
//! **Never read:** the launcher's browser cache,
//! `%LOCALAPPDATA%\EpicGamesLauncher\Saved\webcache_*`. It holds the
//! browser's cookies and session. The provider has no permission to look
//! there and no code that names it (`docs/spec/provider-epic.md`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::marker::PhantomData;

use asobia_api::{AssetKind, HostApi, HostError, HostPath, IssueKind, RemoteAsset};
use base64::Engine;
use base64::engine::general_purpose::STANDARD_PAD_INDIFFERENT;
use serde::Deserialize;
use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::issues::Issues;
use crate::limits::{
    MAX_CATALOG_BYTES, MAX_CATALOG_ITEMS, MAX_IMAGES_PER_ITEM, MAX_PICTURES_PER_GAME, MAX_URL_CHARS,
};

/// The hosts the daemon may download this provider's pictures from: the
/// manifest's `media_hosts`.
pub const MEDIA_HOSTS: [&str; 1] = ["cdn1.epicgames.com"];

const URL_PREFIX: &str = "https://cdn1.epicgames.com/";

/// What the issues name: a label, never a path.
const SUBJECT: &str = "Catalog/catcache.bin";

pub(crate) fn catalog_file(epic_root: &HostPath) -> HostPath {
    epic_root.join("EpicGamesLauncher/Data/Catalog/catcache.bin")
}

/// An installed game the pictures are wanted for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Wanted {
    pub(crate) item_id: String,
    pub(crate) namespace: Option<String>,
}

/// The pictures found, by the wanted pair.
pub(crate) type Found = BTreeMap<Wanted, Vec<RemoteAsset>>;

/// The pictures of `wanted` from the catalog cache under `epic_root`. No
/// file, or nothing wanted, is an empty answer without a word; a file that
/// cannot be used is an issue (without its path) and an empty answer.
pub(crate) fn read_pictures(
    host: &dyn HostApi,
    epic_root: &HostPath,
    wanted: &BTreeSet<Wanted>,
    issues: &mut Issues,
) -> Found {
    if wanted.is_empty() {
        return Found::new();
    }
    let bytes = match host.read_file(&catalog_file(epic_root), MAX_CATALOG_BYTES) {
        Ok(bytes) => bytes,
        Err(HostError::NotFound) => return Found::new(),
        Err(error) => {
            issues.host(error, SUBJECT);
            return Found::new();
        }
    };
    match pictures_in(&bytes, wanted) {
        Some(found) => found,
        None => {
            issues.add(IssueKind::Malformed, SUBJECT);
            Found::new()
        }
    }
}

/// The pictures of `wanted` in the text of a catalog cache, `None` when it
/// is not a catalog cache (not base64, not JSON, not an array, too many
/// items).
pub(crate) fn pictures_in(file: &[u8], wanted: &BTreeSet<Wanted>) -> Option<Found> {
    // Windows programs sometimes write a byte-order mark; base64 text may end
    // with a line break.
    let file = file.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(file);
    let file = file.trim_ascii();
    let json = STANDARD_PAD_INDIFFERENT.decode(file).ok()?;
    let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&json);
    let mut reader = serde_json::Deserializer::from_slice(json);
    let index = Index {
        exact: wanted
            .iter()
            .filter_map(|w| Some((w.namespace.clone()?, w.item_id.clone())))
            .collect(),
        id_only: wanted
            .iter()
            .filter(|w| w.namespace.is_none())
            .map(|w| w.item_id.clone())
            .collect(),
    };
    let gathered = index.deserialize(&mut reader).ok()?;
    reader.end().ok()?;
    let mut found = Found::new();
    for w in wanted {
        let item = match &w.namespace {
            Some(ns) => gathered.exact.get(&(ns.clone(), w.item_id.clone())),
            // No namespace to tell two items of one id apart: only a single one will do.
            None => match gathered.by_id.get(&w.item_id).map(Vec::as_slice) {
                Some([only]) => Some(only),
                _ => None,
            },
        };
        let pictures = item
            .map(|item| pictures_of(&item.images))
            .unwrap_or_default();
        if !pictures.is_empty() {
            found.insert(w.clone(), pictures);
        }
    }
    Some(found)
}

/// The image type of the tall cover and of the wide hero, in the catalog of
/// either launcher.
pub(crate) const COVER_TYPE: &str = "DieselGameBoxTall";
pub(crate) const HERO_TYPE: &str = "DieselGameBox";

/// The cover and the hero of an item: the first picture of each type that
/// has an acceptable address. Other types (`Thumbnail`, `ESRB`, offer
/// images, icons) are not used. At most [`MAX_PICTURES_PER_GAME`].
pub(crate) fn pictures_of(images: &[Image]) -> Vec<RemoteAsset> {
    let mut out: Vec<RemoteAsset> = Vec::new();
    for (kind_word, kind) in [(COVER_TYPE, AssetKind::Cover), (HERO_TYPE, AssetKind::Hero)] {
        let picture = images
            .iter()
            .filter(|i| i.kind.as_deref() == Some(kind_word) && !i.duplicate_key)
            .find_map(|i| {
                let url = i.url.as_deref().filter(|u| is_cdn_url(u))?;
                Some(RemoteAsset {
                    kind,
                    url: url.to_owned(),
                    language: None,
                    width: i.width,
                    height: i.height,
                })
            });
        if let Some(picture) = picture
            && out.len() < MAX_PICTURES_PER_GAME
        {
            out.push(picture);
        }
    }
    out
}

/// Whether `url` is `https://cdn1.epicgames.com/<path>`: visible ASCII
/// only, none of the characters a request line may not carry, no query and no
/// fragment (the real cache has neither), not longer than [`MAX_URL_CHARS`]. The host is the fixed prefix, so a
/// user part, a port or an address cannot be in it.
pub(crate) fn is_cdn_url(url: &str) -> bool {
    let Some(path) = url.strip_prefix(URL_PREFIX) else {
        return false;
    };
    url.len() <= MAX_URL_CHARS
        && !path.is_empty()
        && path.bytes().all(|b| {
            b.is_ascii_graphic()
                && !matches!(
                    b,
                    b'\\' | b'"' | b'<' | b'>' | b'^' | b'`' | b'{' | b'|' | b'}' | b'#' | b'?'
                )
        })
}

// ---- the typed reader -------------------------------------------------------

/// What is kept of one catalog item.
#[derive(Default)]
struct Item {
    images: Vec<Image>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Image {
    pub(crate) kind: Option<String>,
    pub(crate) url: Option<String>,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
    /// The new launcher's name of its own copy of the picture
    /// (`images/<md5>.jpg`); the old catalog has none.
    pub(crate) md5: Option<String>,
    /// One of the fields above was there twice: which one is meant is not
    /// known, so the picture is not used.
    pub(crate) duplicate_key: bool,
}

/// The wanted pairs, as indexes: `(namespace, id)` for a game that names its namespace,
/// the id alone for one that does not.
struct Index {
    exact: HashSet<(String, String)>,
    id_only: HashSet<String>,
}

/// What the array held of the wanted items.
#[derive(Default)]
struct Gathered {
    exact: HashMap<(String, String), Item>,
    /// By id, for the games without a namespace: at most two are kept (two is already
    /// "not one").
    by_id: HashMap<String, Vec<Item>>,
}

impl<'de> DeserializeSeed<'de> for Index {
    type Value = Gathered;

    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Index {
    type Value = Gathered;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a list of catalog items")
    }

    /// At most [`MAX_CATALOG_ITEMS`] items are looked at; one more is an error, so a file
    /// of a million items is refused instead of half read.
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut gathered = Gathered::default();
        let mut seen = 0usize;
        while let Some(entry) = seq.next_element::<Entry>()? {
            seen += 1;
            if seen > MAX_CATALOG_ITEMS {
                return Err(de::Error::custom("too many items"));
            }
            let Entry {
                id: Some(id),
                namespace,
                images,
            } = entry
            else {
                continue;
            };
            if let Some(ns) = namespace
                && self.exact.contains(&(ns.clone(), id.clone()))
            {
                gathered.exact.entry((ns, id.clone())).or_insert(Item {
                    images: images.0.clone(),
                });
            }
            if self.id_only.contains(&id) {
                let list = gathered.by_id.entry(id).or_default();
                if list.len() < 2 {
                    list.push(Item { images: images.0 });
                }
            }
        }
        Ok(gathered)
    }
}

/// One catalog item as it is read: three fields, each lenient.
#[derive(Default)]
struct Entry {
    id: Option<String>,
    namespace: Option<String>,
    images: Images,
}

/// The visit methods of a value that is none of what a reader asked for:
/// read past, and an empty result. Also used by the new launcher's catalog
/// reader (`catalog_v2`).
macro_rules! skip_scalars {
    ($value:ty, $empty:expr) => {
        fn visit_bool<E>(self, _: bool) -> Result<$value, E> {
            Ok($empty)
        }
        fn visit_i64<E>(self, _: i64) -> Result<$value, E> {
            Ok($empty)
        }
        fn visit_u64<E>(self, _: u64) -> Result<$value, E> {
            Ok($empty)
        }
        fn visit_f64<E>(self, _: f64) -> Result<$value, E> {
            Ok($empty)
        }
        fn visit_str<E>(self, _: &str) -> Result<$value, E> {
            Ok($empty)
        }
        fn visit_unit<E>(self) -> Result<$value, E> {
            Ok($empty)
        }
    };
}
pub(crate) use skip_scalars;

impl<'de> Deserialize<'de> for Entry {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct EntryVisitor;

        impl<'de> Visitor<'de> for EntryVisitor {
            type Value = Entry;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a catalog item")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Entry, A::Error> {
                let mut entry = Entry::default();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "id" => entry.id = map.next_value::<Lenient<String>>()?.0,
                        "namespace" => entry.namespace = map.next_value::<Lenient<String>>()?.0,
                        "keyImages" => entry.images = map.next_value()?,
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(entry)
            }

            // An item that is not an object is an item without fields.
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Entry, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Entry::default())
            }

            skip_scalars!(Entry, Entry::default());
        }

        d.deserialize_any(EntryVisitor)
    }
}

/// The images of an item: at most [`MAX_IMAGES_PER_ITEM`] are kept, the rest
/// is read past. Not a list: no images.
#[derive(Default)]
pub(crate) struct Images(pub(crate) Vec<Image>);

impl<'de> Deserialize<'de> for Images {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct ImagesVisitor;

        impl<'de> Visitor<'de> for ImagesVisitor {
            type Value = Images;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a list of images")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Images, A::Error> {
                let mut images = Vec::new();
                loop {
                    // Past the limit an image is read past, never built.
                    if images.len() >= MAX_IMAGES_PER_ITEM {
                        while seq.next_element::<IgnoredAny>()?.is_some() {}
                        break;
                    }
                    match seq.next_element::<Image>()? {
                        Some(image) => images.push(image),
                        None => break,
                    }
                }
                Ok(Images(images))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Images, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Images::default())
            }

            skip_scalars!(Images, Images::default());
        }

        d.deserialize_any(ImagesVisitor)
    }
}

impl<'de> Deserialize<'de> for Image {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct ImageVisitor;

        impl<'de> Visitor<'de> for ImageVisitor {
            type Value = Image;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an image")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Image, A::Error> {
                let mut image = Image::default();
                let mut seen = KeysSeen::default();
                while let Some(key) = map.next_key::<String>()? {
                    image.duplicate_key |=
                        matches!(key.as_str(), "type" | "url" | "width" | "height" | "md5")
                            && seen.again(&key);
                    match key.as_str() {
                        "type" => image.kind = map.next_value::<Lenient<String>>()?.0,
                        "url" => image.url = map.next_value::<Lenient<String>>()?.0,
                        "width" => image.width = map.next_value::<Lenient<u32>>()?.0,
                        "height" => image.height = map.next_value::<Lenient<u32>>()?.0,
                        "md5" => image.md5 = map.next_value::<Lenient<String>>()?.0,
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(image)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Image, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Image::default())
            }

            skip_scalars!(Image, Image::default());
        }

        d.deserialize_any(ImageVisitor)
    }
}

/// The keys of one object read so far, to tell a key that comes twice (JSON
/// allows it, and a reader that keeps the last one could be fooled).
#[derive(Default)]
pub(crate) struct KeysSeen(Vec<String>);

impl KeysSeen {
    /// Whether `key` was seen before in this object; remembers it. Only the
    /// keys a reader uses are worth asking about (an object has a handful).
    pub(crate) fn again(&mut self, key: &str) -> bool {
        if self.0.iter().any(|k| k == key) {
            return true;
        }
        if self.0.len() < 64 {
            self.0.push(key.to_owned());
        }
        false
    }
}

/// A value of the wanted type, or `None` for anything else (read past).
pub(crate) struct Lenient<T>(pub(crate) Option<T>);

impl<T> Default for Lenient<T> {
    fn default() -> Self {
        Self(None)
    }
}

/// Which values a [`Lenient`] takes: text for strings, numbers for numbers,
/// `true` and `false` for flags.
pub(crate) trait Take: Sized {
    fn text(_: &str) -> Option<Self> {
        None
    }
    fn number(_: u64) -> Option<Self> {
        None
    }
    fn flag(_: bool) -> Option<Self> {
        None
    }
}

impl Take for bool {
    fn flag(flag: bool) -> Option<Self> {
        Some(flag)
    }
}

impl Take for String {
    fn text(text: &str) -> Option<Self> {
        Some(text.to_owned())
    }
}

impl Take for u32 {
    fn number(number: u64) -> Option<Self> {
        u32::try_from(number).ok()
    }
}

impl Take for u64 {
    fn number(number: u64) -> Option<Self> {
        Some(number)
    }
}

impl<'de, T: Take> Deserialize<'de> for Lenient<T> {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct LenientVisitor<T>(PhantomData<T>);

        impl<'de, T: Take> Visitor<'de> for LenientVisitor<T> {
            type Value = Lenient<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any value")
            }

            fn visit_str<E>(self, text: &str) -> Result<Lenient<T>, E> {
                Ok(Lenient(T::text(text)))
            }
            fn visit_u64<E>(self, number: u64) -> Result<Lenient<T>, E> {
                Ok(Lenient(T::number(number)))
            }
            fn visit_i64<E>(self, number: i64) -> Result<Lenient<T>, E> {
                Ok(Lenient(u64::try_from(number).ok().and_then(T::number)))
            }
            fn visit_bool<E>(self, flag: bool) -> Result<Lenient<T>, E> {
                Ok(Lenient(T::flag(flag)))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Lenient<T>, E> {
                Ok(Lenient(None))
            }
            fn visit_unit<E>(self) -> Result<Lenient<T>, E> {
                Ok(Lenient(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Lenient<T>, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Lenient(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Lenient<T>, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Lenient(None))
            }
        }

        d.deserialize_any(LenientVisitor(PhantomData))
    }
}
