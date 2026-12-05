//! A compact index of the ludusavi manifest, held in memory and read a game at a time.
//!
//! The manifest is 18 MB of YAML with 53 000 games, and the library has a few hundred.
//! Parsed, it costs about 100 MB for as long as the daemon runs (`LudusaviManifest`),
//! for lookups that touch a handful of games. So the daemon parses it once (when the
//! copy changes), writes this index next to it, and keeps only the index bytes (8 MB):
//! a lookup is a binary search in a sorted table of keys, then the records of the
//! games found, decoded one by one against a budget.
//!
//! It is a cache that can be rebuilt from the manifest copy, never a source of truth:
//! the file names the hash of the manifest it came from and ends with the hash of
//! itself, and a file that does not match either, or does not decode, is not used and is
//! made again. A lookup the index cannot answer (an answer over the budget, or an index
//! that does not fit itself) is answered by the old way, from the copy, never in part.
//!
//! # What is kept
//!
//! What the daemon asks of a game (`save_sources.rs`, `identify.rs`): the name, the
//! install folder names, the Steam app ids, and the paths that became save rules, each
//! with its tags and conditions. Aliases (other names of a game, with nothing else in
//! them) are not asked for by any lookup of the daemon and are left out; so are refused
//! paths, registry keys, notes and GOG ids. A game comes back as a [`GameEntry`] with
//! the other fields empty.
//!
//! # File layout (little endian)
//!
//! ```text
//! header   magic "ASOLUDX1", version, 0, hash of the manifest (32 bytes), the number of
//!          games and of rows in the three key tables, the offset of each section
//! games    per game, the offset of its record (u64)
//! steam    rows (Steam app id u64, game u32), sorted
//! names    rows (hash of the loose key of the name u64, game u32), sorted
//! folders  rows (hash of the loose key of an install folder u64, game u32), sorted
//! records  per game: length (u32), then the name, folders, ids and rules
//! trailer  blake3 of everything before it (32 bytes)
//! ```
//!
//! "Game" is a position in the manifest's order of names without the aliases, so rows
//! sorted by key and game give the games in the order `LudusaviManifest` gave them. A
//! name or folder key is a hash, so a row only says "maybe": the record is read and the
//! key compared as text before a game is returned.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use asobia_saves::SaveRule;
use asobia_saves::ludusavi::{
    Condition, FileRule, GameEntry, LudusaviManifest, MAX_MANIFEST_BYTES, Os, Store, Tag, loose_key,
};

const MAGIC: &[u8; 8] = b"ASOLUDX1";

/// Bumped whenever what the index holds changes, or `asobia_saves::ludusavi` reads a
/// manifest differently (which paths become rules, how names are matched): an index of
/// another version is made again. (2: indexes of version 1 could be made from a copy
/// other than the one their hash names; they are made again once.) The hash of the manifest cannot tell: the same file
/// would give the same index in the old reader and a different one in the new.
const VERSION: u32 = 2;

const HASH_LEN: usize = 32;
const HEADER_LEN: usize = 8 + 4 + 4 + HASH_LEN + 4 * 8 + 4 * 8;
const GAME_ROW: u64 = 8;
const KEY_ROW: u64 = 12;

/// A hash of a manifest file.
pub type Hash = [u8; HASH_LEN];

/// The hash of the bytes of a manifest copy.
pub fn hash_bytes(bytes: &[u8]) -> Hash {
    *blake3::hash(bytes).as_bytes()
}

/// The key of a name in the tables: the start of the hash of its loose key.
fn key_of(loose: &str) -> u64 {
    let hash = blake3::hash(loose.as_bytes());
    let mut first = [0_u8; 8];
    first.copy_from_slice(&hash.as_bytes()[..8]);
    u64::from_le_bytes(first)
}

// ---------------------------------------------------------------- writing

/// The index of `manifest`, which has the hash `source`, as the bytes of the file.
pub fn encode(manifest: &LudusaviManifest, source: &Hash) -> Vec<u8> {
    let mut records: Vec<u8> = Vec::new();
    let mut record_at: Vec<u64> = Vec::new();
    let mut steam: Vec<(u64, u32)> = Vec::new();
    let mut names: Vec<(u64, u32)> = Vec::new();
    let mut folders: Vec<(u64, u32)> = Vec::new();
    // The entries come sorted by name; aliases are left out, the rest keep their order.
    for entry in manifest.entries().filter(|e| e.alias_of.is_none()) {
        let game = u32::try_from(record_at.len()).unwrap_or(u32::MAX);
        record_at.push(records.len() as u64);
        steam.extend(entry.steam_ids.iter().map(|id| (*id, game)));
        let name = loose_key(&entry.name);
        if !name.is_empty() {
            names.push((key_of(&name), game));
        }
        for dir in &entry.install_dirs {
            let dir = loose_key(dir);
            if !dir.is_empty() {
                folders.push((key_of(&dir), game));
            }
        }
        let record = encode_record(entry);
        records.extend_from_slice(&(record.len() as u32).to_le_bytes());
        records.extend_from_slice(&record);
    }
    for rows in [&mut steam, &mut names, &mut folders] {
        rows.sort_unstable();
        rows.dedup();
    }

    let games_off = HEADER_LEN as u64;
    let steam_off = games_off + record_at.len() as u64 * GAME_ROW;
    let names_off = steam_off + steam.len() as u64 * KEY_ROW;
    let folders_off = names_off + names.len() as u64 * KEY_ROW;
    let records_off = folders_off + folders.len() as u64 * KEY_ROW;

    let mut out = Vec::with_capacity(records_off as usize + records.len() + HASH_LEN);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(source);
    for count in [record_at.len(), steam.len(), names.len(), folders.len()] {
        out.extend_from_slice(&(count as u64).to_le_bytes());
    }
    for off in [games_off, steam_off, names_off, folders_off] {
        // The three key tables and the games table; the records follow them.
        out.extend_from_slice(&off.to_le_bytes());
    }
    for at in &record_at {
        out.extend_from_slice(&(records_off + at).to_le_bytes());
    }
    for rows in [&steam, &names, &folders] {
        for (key, game) in rows {
            out.extend_from_slice(&key.to_le_bytes());
            out.extend_from_slice(&game.to_le_bytes());
        }
    }
    out.extend_from_slice(&records);
    let trailer = blake3::hash(&out);
    out.extend_from_slice(trailer.as_bytes());
    out
}

fn put_u32(out: &mut Vec<u8>, n: usize) {
    out.extend_from_slice(&u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, text: &str) {
    put_u32(out, text.len());
    out.extend_from_slice(text.as_bytes());
}

fn encode_record(entry: &GameEntry) -> Vec<u8> {
    let mut out = Vec::new();
    put_str(&mut out, &entry.name);
    put_u32(&mut out, entry.install_dirs.len());
    for dir in &entry.install_dirs {
        put_str(&mut out, dir);
    }
    put_u32(&mut out, entry.steam_ids.len());
    for id in &entry.steam_ids {
        out.extend_from_slice(&id.to_le_bytes());
    }
    put_u32(&mut out, entry.files.len());
    for file in &entry.files {
        put_str(&mut out, file.rule.as_str());
        put_u32(&mut out, file.tags.len());
        for tag in &file.tags {
            match tag {
                Tag::Save => out.push(1),
                Tag::Config => out.push(2),
                Tag::Other(text) => {
                    out.push(0);
                    put_str(&mut out, text);
                }
            }
        }
        put_u32(&mut out, file.when.len());
        for condition in &file.when {
            put_os(&mut out, condition.os.as_ref());
            put_store(&mut out, condition.store.as_ref());
        }
    }
    out
}

fn put_os(out: &mut Vec<u8>, os: Option<&Os>) {
    match os {
        None => out.push(0),
        Some(Os::Windows) => out.push(1),
        Some(Os::Linux) => out.push(2),
        Some(Os::Mac) => out.push(3),
        Some(Os::Dos) => out.push(4),
        Some(Os::Other(text)) => {
            out.push(5);
            put_str(out, text);
        }
    }
}

fn put_store(out: &mut Vec<u8>, store: Option<&Store>) {
    match store {
        None => out.push(0),
        Some(Store::Steam) => out.push(1),
        Some(Store::Epic) => out.push(2),
        Some(Store::Gog) => out.push(3),
        Some(Store::Microsoft) => out.push(4),
        Some(Store::Origin) => out.push(5),
        Some(Store::Uplay) => out.push(6),
        Some(Store::Discord) => out.push(7),
        Some(Store::Other(text)) => {
            out.push(8);
            put_str(out, text);
        }
    }
}

// ---------------------------------------------------------------- reading

/// Why a lookup could not be answered from the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum IndexError {
    /// Something in the index does not fit: a record that does not decode, an offset
    /// outside its section, a row that names a game that is not there.
    #[error("the index does not fit itself")]
    Corrupt,
    /// The answer would take more memory than a lookup may use ([`LOOKUP_BUDGET`]).
    #[error("the answer is bigger than a lookup may hold")]
    TooBig,
}

/// How much memory one lookup may spend on decoded games, counted as the bytes of the
/// texts plus a fixed cost per item (an estimate, kept on the high side). A lookup that
/// would spend more is [`IndexError::TooBig`] and is answered from the YAML instead.
/// The real manifest's biggest answer is a small fraction of it.
pub const LOOKUP_BUDGET: usize = 32 * 1024 * 1024;

/// What one decoded item (a rule, a name, an id) is counted as, besides its bytes.
const ITEM_COST: usize = 64;

/// Reads a record's bytes back; every method says `None` at the first thing that does
/// not fit, and nothing is allocated before the bytes to fill it are known to exist and
/// the budget has room for it.
struct Reader<'a> {
    bytes: &'a [u8],
    budget: usize,
    exceeded: bool,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8], budget: usize) -> Self {
        Self {
            bytes,
            budget,
            exceeded: false,
        }
    }

    fn spend(&mut self, n: usize) -> Option<()> {
        match self.budget.checked_sub(n) {
            Some(left) => {
                self.budget = left;
                Some(())
            }
            None => {
                self.exceeded = true;
                None
            }
        }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.bytes.split_at_checked(n)?;
        self.bytes = rest;
        Some(head)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    /// A count of things that each take at least `each` bytes.
    fn count(&mut self, each: usize) -> Option<usize> {
        let n = usize::try_from(self.u32()?).ok()?;
        (n.checked_mul(each)? <= self.bytes.len()).then_some(n)
    }

    fn string(&mut self) -> Option<String> {
        let n = usize::try_from(self.u32()?).ok()?;
        if n > self.bytes.len() {
            return None;
        }
        self.spend(n.checked_add(ITEM_COST)?)?;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }

    fn os(&mut self) -> Option<Option<Os>> {
        Some(match self.u8()? {
            0 => None,
            1 => Some(Os::Windows),
            2 => Some(Os::Linux),
            3 => Some(Os::Mac),
            4 => Some(Os::Dos),
            5 => Some(Os::Other(self.string()?)),
            _ => return None,
        })
    }

    fn store(&mut self) -> Option<Option<Store>> {
        Some(match self.u8()? {
            0 => None,
            1 => Some(Store::Steam),
            2 => Some(Store::Epic),
            3 => Some(Store::Gog),
            4 => Some(Store::Microsoft),
            5 => Some(Store::Origin),
            6 => Some(Store::Uplay),
            7 => Some(Store::Discord),
            8 => Some(Store::Other(self.string()?)),
            _ => return None,
        })
    }
}

/// One record into a game, spending from `budget` (what is left is written back).
fn decode_record(bytes: &[u8], budget: &mut usize) -> Result<GameEntry, IndexError> {
    let mut r = Reader::new(bytes, *budget);
    let decoded = decode_fields(&mut r);
    *budget = r.budget;
    match decoded {
        Some(game) => Ok(game),
        None if r.exceeded => Err(IndexError::TooBig),
        None => Err(IndexError::Corrupt),
    }
}

fn decode_fields(r: &mut Reader<'_>) -> Option<GameEntry> {
    let name = r.string()?;
    // Each list is charged for the memory it will take (its items' own size, exactly, as
    // it is made with its final capacity) before it is made, then each text for its bytes.
    let n = r.count(4)?;
    r.spend(n.checked_mul(size_of::<String>())?)?;
    let mut install_dirs = Vec::with_capacity(n);
    for _ in 0..n {
        install_dirs.push(r.string()?);
    }
    let n = r.count(8)?;
    r.spend(n.checked_mul(size_of::<u64>())?)?;
    let mut steam_ids = Vec::with_capacity(n);
    for _ in 0..n {
        steam_ids.push(r.u64()?);
    }
    let n = r.count(12)?;
    r.spend(n.checked_mul(size_of::<FileRule>())?)?;
    let mut files = Vec::with_capacity(n);
    for _ in 0..n {
        let text = r.string()?;
        // The parsed rule is a few times the size of its text.
        r.spend(
            text.len()
                .checked_mul(4)?
                .checked_add(size_of::<SaveRule>())?,
        )?;
        let rule = SaveRule::parse(&text).ok()?;
        let n = r.count(1)?;
        r.spend(n.checked_mul(size_of::<Tag>())?)?;
        let mut tags = Vec::with_capacity(n);
        for _ in 0..n {
            tags.push(match r.u8()? {
                0 => Tag::Other(r.string()?),
                1 => Tag::Save,
                2 => Tag::Config,
                _ => return None,
            });
        }
        let n = r.count(2)?;
        r.spend(n.checked_mul(size_of::<Condition>())?)?;
        let mut when = Vec::with_capacity(n);
        for _ in 0..n {
            when.push(Condition {
                os: r.os()?,
                store: r.store()?,
            });
        }
        files.push(FileRule { rule, tags, when });
    }
    r.bytes.is_empty().then_some(GameEntry {
        name,
        install_dirs,
        steam_ids,
        files,
        ..GameEntry::default()
    })
}

/// What the index keeps of a game: the rest of the entry is empty.
pub fn slim(entry: &GameEntry) -> GameEntry {
    GameEntry {
        name: entry.name.clone(),
        install_dirs: entry.install_dirs.clone(),
        steam_ids: entry.steam_ids.clone(),
        files: entry.files.clone(),
        ..GameEntry::default()
    }
}

/// The largest index file read (the real one is 8 MB for an 18 MB manifest, and the
/// manifest may be 64 MB).
pub const MAX_INDEX_BYTES: u64 = 256 * 1024 * 1024;

/// A table of rows (key u64, game u32): where it is and how many rows it has.
#[derive(Debug, Clone, Copy)]
struct Table {
    at: u64,
    rows: u64,
}

/// What a lookup asks for.
#[derive(Debug, Clone, Copy)]
enum Ask<'a> {
    Steam(u64),
    Name(&'a str),
    Folder(&'a str),
}

/// Where the index and its manifest copy are on disk, for what goes wrong in a lookup.
#[derive(Debug, Clone)]
struct Origin {
    index: PathBuf,
    yaml: PathBuf,
}

/// The index, open.
///
/// The whole verified file is held in memory (8 MB for the real manifest, against the
/// 100 MB of the parsed one), not read from the file at each lookup. Reading from the
/// file would trust bytes that something else may have changed after they were
/// checked; the bytes held here are the ones whose hash was checked, and nothing can
/// change them. Opening the file without sharing writes would leave the same gap on
/// Unix and cost a handle for the life of the daemon.
pub struct ManifestIndex {
    bytes: Vec<u8>,
    games: Table,
    steam: Table,
    names: Table,
    folders: Table,
    /// Where the records start and where they end (the trailer starts).
    records: (u64, u64),
    /// The hash of the manifest the index was made from.
    source: Hash,
    budget: usize,
    origin: Option<Origin>,
    /// Set by the first lookup that found the index not fitting itself.
    broken: AtomicBool,
    /// One answer from the YAML at a time (each takes a hundred megabytes).
    from_yaml: Mutex<()>,
}

impl ManifestIndex {
    /// The index as bytes in memory (the file's own bytes, or a freshly made index). They
    /// are checked like a file: header, hash, layout, and every table and record offset.
    pub fn from_bytes(bytes: Vec<u8>, source: &Hash) -> Result<Self, &'static str> {
        if bytes.len() < HEADER_LEN + HASH_LEN {
            return Err("ludusavi.index_short");
        }
        let end = bytes.len() - HASH_LEN;
        // The cheap checks before the hash.
        let mut r = Reader::new(&bytes[..HEADER_LEN], usize::MAX);
        let magic_ok = r.take(8) == Some(MAGIC.as_slice());
        let version = r.u32().ok_or("ludusavi.index_short")?;
        if !magic_ok || version != VERSION {
            return Err("ludusavi.index_old");
        }
        r.take(4);
        if r.take(HASH_LEN) != Some(source.as_slice()) {
            return Err("ludusavi.index_other_manifest");
        }
        let mut next = || r.u64().ok_or("ludusavi.index_short");
        let (games, steam, names, folders) = (next()?, next()?, next()?, next()?);
        let (games_at, steam_at, names_at, folders_at) = (next()?, next()?, next()?, next()?);
        if blake3::hash(&bytes[..end]).as_bytes() != &bytes[end..] {
            return Err("ludusavi.index_damaged");
        }
        let folders = Table {
            at: folders_at,
            rows: folders,
        };
        let index = Self {
            games: Table {
                at: games_at,
                rows: games,
            },
            steam: Table {
                at: steam_at,
                rows: steam,
            },
            names: Table {
                at: names_at,
                rows: names,
            },
            folders,
            records: (
                folders_at.saturating_add(folders.rows.saturating_mul(KEY_ROW)),
                end as u64,
            ),
            bytes,
            source: *source,
            budget: LOOKUP_BUDGET,
            origin: None,
            broken: AtomicBool::new(false),
            from_yaml: Mutex::new(()),
        };
        index.validate()?;
        Ok(index)
    }

    /// Reads the index file (a regular file, not a link, of a sane size, with a header
    /// that fits before anything is hashed) into memory and checks it.
    pub fn open(path: &Path, source: &Hash) -> Result<Self, &'static str> {
        let meta = fs::symlink_metadata(path).map_err(|_| "ludusavi.index_missing")?;
        if !meta.is_file() || asobia_platform::links::is_link(&meta) {
            return Err("ludusavi.index_missing");
        }
        if meta.len() > MAX_INDEX_BYTES {
            return Err("ludusavi.index_damaged");
        }
        let file = File::open(path).map_err(|_| "ludusavi.index_missing")?;
        let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
        file.take(MAX_INDEX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "ludusavi.index_missing")?;
        if bytes.len() as u64 > MAX_INDEX_BYTES {
            return Err("ludusavi.index_damaged");
        }
        Self::from_bytes(bytes, source)
    }

    /// Says where the index and its manifest copy are: a lookup the index cannot answer
    /// (too big, or an index that does not fit itself) is then answered from the copy,
    /// and a broken index file is removed so that the next start makes it again.
    #[must_use]
    pub fn with_origin(mut self, index: PathBuf, yaml: PathBuf) -> Self {
        self.origin = Some(Origin { index, yaml });
        self
    }

    /// The index of a manifest text, in memory, for the tests of the modules that ask it.
    #[cfg(test)]
    pub(crate) fn for_tests(yaml: &str) -> Self {
        let manifest = LudusaviManifest::parse(yaml.as_bytes()).unwrap();
        Self::from_bytes(encode(&manifest, &[0; HASH_LEN]), &[0; HASH_LEN]).unwrap()
    }

    /// The tables must lie in order inside the file, their rows must be sorted and name
    /// games that exist, and the records must tile the rest of the file exactly, so that
    /// no lookup can read outside its section. A few milliseconds for the real manifest.
    fn validate(&self) -> Result<(), &'static str> {
        const BAD: &str = "ludusavi.index_damaged";
        let mut at = HEADER_LEN as u64;
        for (table, row) in [
            (self.games, GAME_ROW),
            (self.steam, KEY_ROW),
            (self.names, KEY_ROW),
            (self.folders, KEY_ROW),
        ] {
            let next = table
                .rows
                .checked_mul(row)
                .and_then(|size| table.at.checked_add(size));
            match next {
                Some(next) if table.at == at && next <= self.records.1 => at = next,
                _ => return Err(BAD),
            }
        }
        if at != self.records.0 {
            return Err(BAD);
        }
        for table in [self.steam, self.names, self.folders] {
            let mut last: Option<(u64, u32)> = None;
            for n in 0..table.rows {
                let row = self.row(table, n).ok_or(BAD)?;
                if u64::from(row.1) >= self.games.rows || last.is_some_and(|last| last >= row) {
                    return Err(BAD);
                }
                last = Some(row);
            }
        }
        let mut next_record = self.records.0;
        for game in 0..self.games.rows {
            let at = self.u64_at(self.games.at + game * GAME_ROW).ok_or(BAD)?;
            let length = self.record_bounds(at).ok_or(BAD)?;
            if at != next_record {
                return Err(BAD);
            }
            next_record = length.1;
        }
        if next_record != self.records.1 {
            return Err(BAD);
        }
        Ok(())
    }

    /// The number of games (aliases are not kept).
    pub fn len(&self) -> usize {
        usize::try_from(self.games.rows).unwrap_or(usize::MAX)
    }

    pub fn is_empty(&self) -> bool {
        self.games.rows == 0
    }

    fn slice(&self, at: u64, len: u64) -> Option<&[u8]> {
        let from = usize::try_from(at).ok()?;
        let to = usize::try_from(at.checked_add(len)?).ok()?;
        self.bytes.get(from..to)
    }

    fn u64_at(&self, at: u64) -> Option<u64> {
        Some(u64::from_le_bytes(self.slice(at, 8)?.try_into().ok()?))
    }

    /// The row `n` of a key table.
    fn row(&self, table: Table, n: u64) -> Option<(u64, u32)> {
        let bytes = self.slice(table.at.checked_add(n.checked_mul(KEY_ROW)?)?, KEY_ROW)?;
        let (key, game) = bytes.split_at(8);
        Some((
            u64::from_le_bytes(key.try_into().ok()?),
            u32::from_le_bytes(game.try_into().ok()?),
        ))
    }

    /// Where the body of the record at `at` starts and ends, if it lies in the records.
    fn record_bounds(&self, at: u64) -> Option<(u64, u64)> {
        if at < self.records.0 {
            return None;
        }
        let length = u32::from_le_bytes(self.slice(at, 4)?.try_into().ok()?);
        let body = at.checked_add(4)?;
        let end = body.checked_add(u64::from(length))?;
        (end <= self.records.1).then_some((body, end))
    }

    /// The game at a position.
    fn game(&self, game: u32, budget: &mut usize) -> Result<GameEntry, IndexError> {
        let game = u64::from(game);
        if game >= self.games.rows {
            return Err(IndexError::Corrupt);
        }
        let at = self
            .u64_at(self.games.at + game * GAME_ROW)
            .ok_or(IndexError::Corrupt)?;
        let (from, to) = self.record_bounds(at).ok_or(IndexError::Corrupt)?;
        let body = self.slice(from, to - from).ok_or(IndexError::Corrupt)?;
        decode_record(body, budget)
    }

    /// The games the rows of `key` name, in the manifest's order, each once, every one
    /// that the manifest has: the range is read to its end, however long, and the games
    /// are decoded one by one against the lookup's budget.
    fn games_of(&self, table: Table, key: u64) -> Result<Vec<GameEntry>, IndexError> {
        // The first row whose key is not below `key`.
        let (mut low, mut high) = (0_u64, table.rows);
        while low < high {
            let mid = low + (high - low) / 2;
            let (found, _) = self.row(table, mid).ok_or(IndexError::Corrupt)?;
            if found < key {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        // How many rows, first: the list of games is charged to the budget before it is
        // made, with its final capacity (no growing by doubling).
        let mut end = low;
        while end < table.rows && self.row(table, end).ok_or(IndexError::Corrupt)?.0 == key {
            end += 1;
        }
        let count = usize::try_from(end - low).map_err(|_| IndexError::TooBig)?;
        let mut budget = count
            .checked_mul(size_of::<GameEntry>() + size_of::<u32>())
            .and_then(|list| self.budget.checked_sub(list))
            .ok_or(IndexError::TooBig)?;
        let mut games = Vec::with_capacity(count);
        for n in low..end {
            let (_, game) = self.row(table, n).ok_or(IndexError::Corrupt)?;
            games.push(self.game(game, &mut budget)?);
        }
        Ok(games)
    }

    /// The answer to one question from the index alone.
    fn lookup(&self, ask: Ask<'_>) -> Result<Vec<GameEntry>, IndexError> {
        match ask {
            Ask::Steam(id) => {
                let games = self.games_of(self.steam, id)?;
                // A row for an id the game does not list is not a hash collision (ids
                // are not hashed): the index does not fit itself.
                if games.iter().any(|g| !g.steam_ids.contains(&id)) {
                    return Err(IndexError::Corrupt);
                }
                Ok(games)
            }
            Ask::Name(title) => {
                let key = loose_key(title);
                if key.is_empty() {
                    return Ok(Vec::new());
                }
                let mut games = self.games_of(self.names, key_of(&key))?;
                games.retain(|g| loose_key(&g.name) == key);
                Ok(games)
            }
            Ask::Folder(folder) => {
                let key = loose_key(folder);
                if key.is_empty() {
                    return Ok(Vec::new());
                }
                let mut games = self.games_of(self.folders, key_of(&key))?;
                games.retain(|g| g.install_dirs.iter().any(|d| loose_key(d) == key));
                Ok(games)
            }
        }
    }

    /// The answer, from the index, or when it cannot give it (too big for a lookup, or
    /// the index does not fit itself) from the manifest copy it was made from. Never a
    /// part of an answer.
    fn answer(&self, ask: Ask<'_>) -> Vec<GameEntry> {
        if !self.broken.load(Ordering::Acquire) {
            match self.lookup(ask) {
                Ok(games) => return games,
                Err(IndexError::TooBig) => {}
                Err(IndexError::Corrupt) => self.mark_broken(),
            }
        }
        self.answer_from_yaml(ask)
    }

    /// The index does not fit itself: from now on lookups go to the copy, and the file is
    /// removed so that the next start makes it again.
    fn mark_broken(&self) {
        if !self.broken.swap(true, Ordering::AcqRel)
            && let Some(origin) = &self.origin
        {
            let _ = fs::remove_file(&origin.index);
        }
    }

    /// The old way, for the rare question the index cannot answer: the copy is read once
    /// into memory, checked against the hash the index names (a copy changed since is
    /// not used), parsed, asked, and dropped.
    fn answer_from_yaml(&self, ask: Ask<'_>) -> Vec<GameEntry> {
        let Some(origin) = &self.origin else {
            return Vec::new();
        };
        let _one_at_a_time = self
            .from_yaml
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Ok(snapshot) = read_snapshot(&origin.yaml) else {
            return Vec::new();
        };
        if blake3::hash(&snapshot).as_bytes() != &self.source {
            return Vec::new();
        }
        let Ok(manifest) = LudusaviManifest::parse(&snapshot) else {
            return Vec::new();
        };
        drop(snapshot);
        let found: Vec<&GameEntry> = match ask {
            Ask::Steam(id) => manifest.games_by_steam_id(id).collect(),
            Ask::Name(title) => manifest.games_by_loose_name(title).collect(),
            Ask::Folder(folder) => manifest.games_by_install_dir(folder).collect(),
        };
        found
            .into_iter()
            .filter(|e| e.alias_of.is_none())
            .map(slim)
            .collect()
    }

    /// The games that list this Steam app id, main or extra.
    pub fn games_by_steam_id(&self, app_id: u64) -> Vec<GameEntry> {
        self.answer(Ask::Steam(app_id))
    }

    /// The games whose name matches `title` loosely (`loose_key`).
    pub fn games_by_loose_name(&self, title: &str) -> Vec<GameEntry> {
        self.answer(Ask::Name(title))
    }

    /// The games that install into a folder named like `folder`, loosely.
    pub fn games_by_install_dir(&self, folder: &str) -> Vec<GameEntry> {
        self.answer(Ask::Folder(folder))
    }

    /// Whether a lookup found the index not fitting itself.
    pub fn is_broken(&self) -> bool {
        self.broken.load(Ordering::Acquire)
    }
}

/// A manifest copy read once, whole, into memory, at most [`MAX_MANIFEST_BYTES`]: the
/// bytes that are hashed are the bytes that are parsed, whatever happens to the file
/// meanwhile. Only a regular file is read.
pub fn read_snapshot(path: &Path) -> Result<Vec<u8>, &'static str> {
    let meta = fs::symlink_metadata(path).map_err(|_| "ludusavi.unreadable")?;
    if !meta.is_file() || asobia_platform::links::is_link(&meta) {
        return Err("ludusavi.unreadable");
    }
    if meta.len() > MAX_MANIFEST_BYTES as u64 {
        return Err("ludusavi.too_large");
    }
    let file = File::open(path).map_err(|_| "ludusavi.unreadable")?;
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    file.take(MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "ludusavi.unreadable")?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err("ludusavi.too_large");
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Aliases, shared and extra ids, several install folders, tags and conditions of every
    /// kind, a refused path, registry keys, names that differ by case or marks, a name
    /// with no letters, and a game with nothing in it.
    const MANIFEST: &str = "\
Doom:
  files:
    <winDocuments>/id/Doom: {tags: [save, config]}
    <home>/.doom: {when: [{os: linux}, {os: mac, store: steam}]}
    <base>/x: {tags: [weird], when: [{store: gog}, {os: dos}, {os: plan9, store: someshop}]}
    C:/absolute/refused: {}
    HKEY_CURRENT_USER/Software/Doom: {}
  registry:
    HKEY_CURRENT_USER/Software/Doom2: {}
  installDir:
    DOOM: {}
    Doom Classic: {}
  steam:
    id: 2280
  id:
    steamExtra: [2290, 2300, 2280]
  gog:
    id: 1
DOOM:
  files:
    <base>/uppercase: {}
  steam:
    id: 2300
Doom II:
  alias: Doom
\"Doom\\u2122 Eternal\":
  files:
    <winLocalAppData>/Eternal: {when: [{os: windows, store: epic}, {store: microsoft}, {store: origin}, {store: uplay}, {store: discord}]}
  installDir:
    DOOMEternal: {}
  cloud:
    steam: true
\"Caf\\u00e9 Noir\":
  files:
    <base>/cafe: {}
  steam:
    id: 77
\"!!!\":
  files:
    <base>/bang: {}
Empty Game:
  steam:
    id: 5
";

    fn manifest() -> LudusaviManifest {
        LudusaviManifest::parse(MANIFEST.as_bytes()).unwrap()
    }

    const HASH: Hash = [7; HASH_LEN];

    fn index() -> ManifestIndex {
        ManifestIndex::from_bytes(encode(&manifest(), &HASH), &HASH).unwrap()
    }

    fn kept_all<'a>(entries: impl Iterator<Item = &'a GameEntry>) -> Vec<GameEntry> {
        entries.filter(|e| e.alias_of.is_none()).map(slim).collect()
    }

    /// The point of the index: every lookup answers what `LudusaviManifest` answers, in the
    /// same order, for the ids, names and folders the manifest has, in other spellings, and
    /// for what it does not have.
    #[test]
    fn every_lookup_answers_what_the_parsed_manifest_does() {
        let manifest = manifest();
        let index = index();
        assert!(
            manifest.refused_games().is_empty(),
            "{:?}",
            manifest.refused_games()
        );
        assert_eq!(index.len(), 6, "the alias is not kept");
        let mut ids: Vec<u64> = vec![0, 1, 3, 99_999];
        let mut titles: Vec<String> = vec![
            String::new(),
            "   ".into(),
            "!!!".into(),
            "nothing like it".into(),
            "doom ii".into(),
        ];
        for entry in manifest.entries() {
            ids.extend(&entry.steam_ids);
            for name in std::iter::once(&entry.name).chain(&entry.install_dirs) {
                titles.push(name.clone());
                titles.push(name.to_uppercase());
                titles.push(format!("  {name}: the game\u{2122} "));
            }
        }
        for id in ids {
            assert_eq!(
                index.games_by_steam_id(id),
                kept_all(manifest.games_by_steam_id(id)),
                "steam {id}"
            );
        }
        for title in titles {
            assert_eq!(
                index.games_by_loose_name(&title),
                kept_all(manifest.games_by_loose_name(&title)),
                "name {title:?}"
            );
            assert_eq!(
                index.games_by_install_dir(&title),
                kept_all(manifest.games_by_install_dir(&title)),
                "folder {title:?}"
            );
        }
        // Spot checks, so the comparison above is not two empty lists.
        assert_eq!(index.games_by_steam_id(2300).len(), 2);
        assert_eq!(
            index.games_by_steam_id(2280).len(),
            1,
            "a repeated id counts once"
        );
        assert_eq!(index.games_by_loose_name("doom eternal").len(), 1);
        assert_eq!(index.games_by_install_dir("doom").len(), 1);
        assert_eq!(index.games_by_install_dir("doometernal").len(), 1);
        let doom = &index.games_by_steam_id(2290)[0];
        assert_eq!(
            doom.files.len(),
            3,
            "the refused path and the registry keys are left"
        );
        assert_eq!(doom.install_dirs, ["DOOM", "Doom Classic"]);
    }

    #[test]
    fn the_index_file_is_used_while_it_names_the_manifest_and_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.bin");
        let bytes = encode(&manifest(), &HASH);
        std::fs::write(&path, &bytes).unwrap();
        let from_file = ManifestIndex::open(&path, &HASH).unwrap();
        assert_eq!(
            from_file.games_by_steam_id(2300),
            index().games_by_steam_id(2300)
        );
        // Another manifest, an older format, a damaged byte, a cut file, other files:
        // none is used, none panics.
        assert!(ManifestIndex::open(&path, &[8; HASH_LEN]).is_err());
        let bad = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            ManifestIndex::open(&path, &HASH).is_err()
        };
        for at in [
            0,
            9,
            20,
            60,
            130,
            bytes.len() / 2,
            bytes.len() - 40,
            bytes.len() - 1,
        ] {
            let mut flipped = bytes.clone();
            flipped[at] ^= 0x55;
            assert!(bad(&flipped), "byte {at}");
        }
        assert!(bad(&bytes[..bytes.len() - 1]));
        assert!(bad(&bytes[..HEADER_LEN]));
        assert!(bad(&[]));
        assert!(bad(&[b'x'; 200]));
        assert!(ManifestIndex::open(&dir.path().join("nothing"), &HASH).is_err());
    }

    /// The index re-sealed with a changed body (the hash is made right again, so only the
    /// checks of the layout and of the records can see what was done).
    fn sealed(index: &ManifestIndex, change: impl FnOnce(&mut Vec<u8>)) -> ManifestIndex {
        let mut body = index.bytes[..index.bytes.len() - HASH_LEN].to_vec();
        change(&mut body);
        let hash = blake3::hash(&body);
        body.extend_from_slice(hash.as_bytes());
        ManifestIndex::from_bytes(body, &HASH).unwrap()
    }

    /// The game with a Steam id in `index`, by position.
    fn game_of_steam_id(index: &ManifestIndex, id: u64) -> u32 {
        (0..index.steam.rows)
            .filter_map(|n| index.row(index.steam, n))
            .find(|(key, _)| *key == id)
            .unwrap()
            .1
    }

    /// Where the body of a game's record starts.
    fn record_body(index: &ManifestIndex, game: u32) -> usize {
        let at = index
            .u64_at(index.games.at + u64::from(game) * GAME_ROW)
            .unwrap();
        usize::try_from(at).unwrap() + 4
    }

    /// A file whose hash is right (rewritten whole, or a bug) but whose insides lie. What
    /// can be seen at load is refused at load; what is in a record is found by the lookup
    /// that reads it, which is then an error (never a part of an answer): the index is
    /// marked broken, its file goes so that it is made again, and the answer comes from the
    /// manifest copy.
    #[test]
    fn an_index_that_lies_inside_is_refused_or_found_out_and_never_answers_in_part() {
        let good = encode(&manifest(), &HASH);
        let seal = |body: &[u8]| {
            let mut bytes = body.to_vec();
            bytes.extend_from_slice(blake3::hash(body).as_bytes());
            ManifestIndex::from_bytes(bytes, &HASH)
        };
        let body = &good[..good.len() - HASH_LEN];
        // Tables that run past the end.
        let mut long = body.to_vec();
        long[48..56].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(seal(&long).is_err());
        // Records that do not tile the end of the file, or point outside it.
        let reference = index();
        let records_at = usize::try_from(reference.records.0).unwrap();
        assert!(seal(&body[..records_at]).is_err());
        let mut tail = body.to_vec();
        tail.push(0);
        assert!(seal(&tail).is_err());
        let first = record_body(&reference, 0);
        let mut moved = body.to_vec();
        let games_at = usize::try_from(reference.games.at).unwrap();
        moved[games_at..games_at + 8].copy_from_slice(&(first as u64 + 1).to_le_bytes());
        assert!(seal(&moved).is_err());
        // Rows out of order, or naming a game that is not there.
        let mut unsorted = body.to_vec();
        let steam_at = usize::try_from(reference.steam.at).unwrap();
        let first_row: Vec<u8> = unsorted[steam_at..steam_at + 12].to_vec();
        unsorted.copy_within(steam_at + 12..steam_at + 24, steam_at);
        unsorted[steam_at + 12..steam_at + 24].copy_from_slice(&first_row);
        assert!(seal(&unsorted).is_err());
        let mut absent = body.to_vec();
        absent[steam_at + 8..steam_at + 12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(seal(&absent).is_err());

        // What only a lookup can see, with the manifest copy on disk to answer instead.
        let dir = tempfile::tempdir().unwrap();
        let yaml = dir.path().join("manifest.yaml");
        std::fs::write(&yaml, MANIFEST).unwrap();
        let yaml_hash = hash_bytes(MANIFEST.as_bytes());
        let cafe = game_of_steam_id(&reference, 77);
        let make = |change: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = encode(&manifest(), &yaml_hash);
            bytes.truncate(bytes.len() - HASH_LEN);
            change(&mut bytes);
            let hash = blake3::hash(&bytes);
            bytes.extend_from_slice(hash.as_bytes());
            let file = dir.path().join("index.bin");
            std::fs::write(&file, &bytes).unwrap();
            ManifestIndex::open(&file, &yaml_hash)
                .unwrap()
                .with_origin(file, yaml.clone())
        };
        type Change<'a> = &'a dyn Fn(&mut Vec<u8>);
        let cases: [(&str, u64, Change); 2] = [
            ("a record that does not decode", 77, &|bytes| {
                let at = record_body(&reference, cafe);
                bytes[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            }),
            ("a row for an id the game does not list", 5, &|bytes| {
                // The first row (id 5, "Empty Game") now names the game of id 77.
                let at = usize::try_from(reference.steam.at).unwrap();
                bytes[at + 8..at + 12].copy_from_slice(&cafe.to_le_bytes());
            }),
        ];
        for (what, id, change) in cases {
            let index = make(change);
            assert_eq!(
                index.lookup(Ask::Steam(id)),
                Err(IndexError::Corrupt),
                "{what}"
            );
            assert!(!index.is_broken());
            // The public answer is the copy's, whole, and the index is out of use.
            let answer = index.games_by_steam_id(id);
            assert_eq!(answer.len(), 1, "{what}");
            assert_eq!(answer, kept_all(manifest().games_by_steam_id(id)), "{what}");
            assert!(index.is_broken(), "{what}");
            assert!(!dir.path().join("index.bin").exists(), "{what}");
        }
        // Without a copy to answer from, an index that does not fit says nothing.
        let alone = sealed(&reference, |bytes| {
            let at = record_body(&reference, cafe);
            bytes[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        });
        assert!(alone.games_by_steam_id(77).is_empty());
        assert!(alone.is_broken());
    }

    fn yaml_of_shared_id(games: usize) -> String {
        let mut yaml = String::new();
        for n in 0..games {
            yaml.push_str(&format!(
                "Game {n:05}:\n  files:\n    <base>/save{n}: {{}}\n  steam:\n    id: 5\n"
            ));
        }
        yaml
    }

    /// The old lookups returned every game of an id, however many; the index must too
    /// (a cap would be a silent difference).
    #[test]
    fn an_id_shared_by_thousands_of_games_gives_all_of_them() {
        let manifest = LudusaviManifest::parse(yaml_of_shared_id(4097).as_bytes()).unwrap();
        let index = ManifestIndex::from_bytes(encode(&manifest, &HASH), &HASH).unwrap();
        let answer = index.games_by_steam_id(5);
        assert_eq!(answer.len(), 4097);
        assert_eq!(answer, kept_all(manifest.games_by_steam_id(5)));
        assert!(!index.is_broken(), "answered by the index, not the copy");
    }

    /// A lookup spends at most [`LOOKUP_BUDGET`]: a bigger answer is a typed error, never a
    /// huge allocation, and is answered from the copy as the old lookups did, whole. One
    /// game with a huge record, and fifty shared games that are big together.
    #[test]
    fn an_answer_over_the_budget_is_an_error_and_comes_from_the_copy_whole() {
        let mut yaml = String::from("Big Game:\n  files:\n");
        for n in 0..3000 {
            yaml.push_str(&format!(
                "    <winDocuments>/{}/{n}: {{}}\n",
                "x".repeat(400)
            ));
        }
        yaml.push_str("  steam:\n    id: 9\n");
        yaml.push_str(&yaml_of_shared_id(50));
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("manifest.yaml");
        std::fs::write(&copy, &yaml).unwrap();
        let hash = hash_bytes(yaml.as_bytes());
        let manifest = LudusaviManifest::parse(yaml.as_bytes()).unwrap();
        let file = dir.path().join("index.bin");
        std::fs::write(&file, encode(&manifest, &hash)).unwrap();
        let mut index = ManifestIndex::open(&file, &hash)
            .unwrap()
            .with_origin(file, copy);
        index.budget = 256 * 1024;
        assert_eq!(index.lookup(Ask::Steam(9)), Err(IndexError::TooBig));
        assert_eq!(
            index.games_by_steam_id(9),
            kept_all(manifest.games_by_steam_id(9))
        );
        assert_eq!(index.games_by_steam_id(9)[0].files.len(), 3000);
        assert!(index.lookup(Ask::Steam(5)).is_ok());
        // The shared id, over a budget that holds only some of its games.
        index.budget = 4 * 1024;
        assert_eq!(index.lookup(Ask::Steam(5)), Err(IndexError::TooBig));
        assert_eq!(
            index.games_by_steam_id(5),
            kept_all(manifest.games_by_steam_id(5))
        );
        assert_eq!(index.games_by_steam_id(5).len(), 50);
        assert!(!index.is_broken(), "too big is not broken");
        // A copy that is no longer the one the index is of is not used to answer.
        std::fs::write(
            dir.path().join("manifest.yaml"),
            "Other:\n  steam:\n    id: 9\n",
        )
        .unwrap();
        assert!(index.games_by_steam_id(9).is_empty());
    }

    /// The budget counts the memory really taken, the size of the items included: a
    /// thousand tiny games with one id cost the size of a thousand games, not their bytes.
    #[test]
    fn the_budget_counts_the_size_of_the_items_too() {
        let manifest = LudusaviManifest::parse(yaml_of_shared_id(1000).as_bytes()).unwrap();
        let mut index = ManifestIndex::from_bytes(encode(&manifest, &HASH), &HASH).unwrap();
        index.budget = 1000 * size_of::<GameEntry>();
        assert_eq!(index.lookup(Ask::Steam(5)), Err(IndexError::TooBig));
        index.budget = LOOKUP_BUDGET;
        assert_eq!(index.lookup(Ask::Steam(5)).unwrap().len(), 1000);
    }

    /// Only a regular file is read as the index or the copy: not a folder.
    #[test]
    fn only_a_regular_file_is_read_as_the_index() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("index.bin");
        std::fs::create_dir(&folder).unwrap();
        assert!(ManifestIndex::open(&folder, &HASH).is_err());
        assert!(read_snapshot(&folder).is_err());
    }

    /// The same comparison on the real manifest, which is not in the repository (run
    /// with `ASOBIA_TEST_MANIFEST=<path of manifest.yaml>` and `--ignored`): every id,
    /// name and install folder of its 53 000 games, and the time a lookup takes.
    #[test]
    #[ignore = "needs a downloaded ludusavi manifest, named by ASOBIA_TEST_MANIFEST"]
    fn the_real_manifest_answers_the_same_through_the_index() {
        let path = std::env::var_os("ASOBIA_TEST_MANIFEST").expect("ASOBIA_TEST_MANIFEST");
        let manifest = LudusaviManifest::from_reader(File::open(&path).unwrap()).unwrap();
        let index = ManifestIndex::from_bytes(encode(&manifest, &HASH), &HASH).unwrap();
        let mut asked = 0_u32;
        let started = std::time::Instant::now();
        for entry in manifest.entries() {
            for id in &entry.steam_ids {
                assert_eq!(
                    index.games_by_steam_id(*id),
                    kept_all(manifest.games_by_steam_id(*id)),
                    "steam {id}"
                );
                asked += 1;
            }
            for title in std::iter::once(&entry.name).chain(&entry.install_dirs) {
                assert_eq!(
                    index.games_by_loose_name(title),
                    kept_all(manifest.games_by_loose_name(title)),
                    "name {title:?}"
                );
                assert_eq!(
                    index.games_by_install_dir(title),
                    kept_all(manifest.games_by_install_dir(title)),
                    "folder {title:?}"
                );
                asked += 2;
            }
        }
        println!(
            "{asked} lookups, all equal, {} us each (in memory)",
            started.elapsed().as_micros() / u128::from(asked.max(1))
        );
    }

    #[test]
    fn an_empty_manifest_gives_an_empty_index() {
        let empty = LudusaviManifest::parse(b"{}").unwrap();
        let index = ManifestIndex::from_bytes(encode(&empty, &HASH), &HASH).unwrap();
        assert!(index.is_empty());
        assert!(index.games_by_steam_id(1).is_empty());
        assert!(index.games_by_loose_name("x").is_empty());
    }
}
