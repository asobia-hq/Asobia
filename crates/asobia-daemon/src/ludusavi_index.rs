//! A compact index of the ludusavi manifest, kept in a file and read a game at a time.
//!
//! The manifest is 18 MB of YAML with 53 000 games, and the library has a few hundred.
//! Reading it into memory costs about 100 MB for as long as the daemon runs
//! (`LudusaviManifest`), for lookups that touch a handful of games. So the daemon reads
//! it once (when the copy changes), writes this index next to it, and answers every
//! lookup from the file: a binary search in a sorted table of keys, then one record.
//!
//! It is a cache that can be rebuilt from the manifest copy, never a source of truth:
//! the file names the hash of the manifest it came from and ends with the hash of
//! itself, and a file that does not match either, or does not decode, is not used and is
//! made again.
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

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

use asobia_saves::SaveRule;
use asobia_saves::ludusavi::{
    Condition, FileRule, GameEntry, LudusaviManifest, Os, Store, Tag, loose_key,
};

const MAGIC: &[u8; 8] = b"ASOLUDX1";

/// Bumped whenever what the index holds changes, or `asobia_saves::ludusavi` reads a
/// manifest differently (which paths become rules, how names are matched): an index of
/// another version is made again. The hash of the manifest cannot tell: the same file
/// would give the same index in the old reader and a different one in the new.
const VERSION: u32 = 1;

const HASH_LEN: usize = 32;
const HEADER_LEN: usize = 8 + 4 + 4 + HASH_LEN + 4 * 8 + 4 * 8;
const GAME_ROW: u64 = 8;
const KEY_ROW: u64 = 12;

/// The longest record read. The real ones are under 20 KB; a bigger length is a damaged
/// file.
const MAX_RECORD: u32 = 4 * 1024 * 1024;

/// The most games one key may point to (the real manifest has ids shared by about ten).
const MAX_MATCHES: usize = 4096;

/// A hash of a manifest file.
pub type Hash = [u8; HASH_LEN];

/// The hash of a file, read in small pieces.
pub fn hash_file(path: &Path) -> io::Result<Hash> {
    hash_reader(File::open(path)?, u64::MAX)
}

fn hash_reader(mut reader: impl Read, limit: u64) -> io::Result<Hash> {
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut left = limit;
    while left > 0 {
        let want = usize::try_from(left).map_or(buffer.len(), |l| l.min(buffer.len()));
        let got = reader.read(&mut buffer[..want])?;
        if got == 0 {
            break;
        }
        hasher.update(&buffer[..got]);
        left -= got as u64;
    }
    Ok(*hasher.finalize().as_bytes())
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

/// Reads a record's bytes back; every method says `None` at the first thing that does
/// not fit, and nothing is allocated before the bytes to fill it are known to exist.
struct Reader<'a> {
    bytes: &'a [u8],
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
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

fn decode_record(bytes: &[u8]) -> Option<GameEntry> {
    let mut r = Reader { bytes };
    let name = r.string()?;
    let mut install_dirs = Vec::new();
    for _ in 0..r.count(4)? {
        install_dirs.push(r.string()?);
    }
    let mut steam_ids = Vec::new();
    for _ in 0..r.count(8)? {
        steam_ids.push(r.u64()?);
    }
    let mut files = Vec::new();
    for _ in 0..r.count(12)? {
        let rule = SaveRule::parse(&r.string()?).ok()?;
        let mut tags = Vec::new();
        for _ in 0..r.count(1)? {
            tags.push(match r.u8()? {
                0 => Tag::Other(r.string()?),
                1 => Tag::Save,
                2 => Tag::Config,
                _ => return None,
            });
        }
        let mut when = Vec::new();
        for _ in 0..r.count(2)? {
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

enum Backing {
    File(Mutex<File>),
    Memory(Vec<u8>),
}

impl Backing {
    /// Fills `buffer` from `at`, or says it cannot (a file cut short, a read error).
    fn read_at(&self, at: u64, buffer: &mut [u8]) -> Option<()> {
        match self {
            Self::Memory(bytes) => {
                let from = usize::try_from(at).ok()?;
                let end = from.checked_add(buffer.len())?;
                buffer.copy_from_slice(bytes.get(from..end)?);
                Some(())
            }
            Self::File(file) => {
                let mut file = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                file.seek(SeekFrom::Start(at)).ok()?;
                file.read_exact(buffer).ok()
            }
        }
    }
}

/// A table of rows (key u64, game u32): where it is and how many rows it has.
#[derive(Debug, Clone, Copy)]
struct Table {
    at: u64,
    rows: u64,
}

/// The index, open: lookups read the file a few bytes at a time.
pub struct ManifestIndex {
    backing: Backing,
    games: Table,
    steam: Table,
    names: Table,
    folders: Table,
    /// Where the records end (the trailer starts).
    end: u64,
}

impl ManifestIndex {
    /// The index as bytes in memory (for tests, and for a disk that cannot be written).
    /// The bytes are the file's own; they are checked like a file.
    pub fn from_bytes(bytes: Vec<u8>, source: &Hash) -> Result<Self, &'static str> {
        let end = bytes
            .len()
            .checked_sub(HASH_LEN)
            .ok_or("ludusavi.index_short")?;
        let (body, trailer) = bytes.split_at(end);
        if blake3::hash(body).as_bytes() != trailer {
            return Err("ludusavi.index_damaged");
        }
        Self::with_backing(Backing::Memory(bytes), source)
    }

    /// Where the tables end and the records start.
    #[cfg(test)]
    fn folders_end(&self) -> u64 {
        self.folders.at + self.folders.rows * KEY_ROW
    }

    /// The index of a manifest text, in memory, for the tests of the modules that ask it.
    #[cfg(test)]
    pub(crate) fn for_tests(yaml: &str) -> Self {
        let manifest = LudusaviManifest::parse(yaml.as_bytes()).unwrap();
        Self::from_bytes(encode(&manifest, &[0; HASH_LEN]), &[0; HASH_LEN]).unwrap()
    }

    /// Opens the index file, checking it end to end first (a streaming hash, a few
    /// milliseconds): the manifest it came from must be the one with the hash `source`.
    pub fn open(path: &Path, source: &Hash) -> Result<Self, &'static str> {
        let mut file = File::open(path).map_err(|_| "ludusavi.index_missing")?;
        let len = file.metadata().map_err(|_| "ludusavi.index_missing")?.len();
        let body = len
            .checked_sub(HASH_LEN as u64)
            .ok_or("ludusavi.index_short")?;
        let hash = hash_reader(&mut file, body).map_err(|_| "ludusavi.index_missing")?;
        let mut trailer = [0_u8; HASH_LEN];
        file.read_exact(&mut trailer)
            .map_err(|_| "ludusavi.index_missing")?;
        if hash != trailer {
            return Err("ludusavi.index_damaged");
        }
        Self::with_backing(Backing::File(Mutex::new(file)), source)
    }

    /// Checks the header (the whole body was already checked by its hash).
    fn with_backing(backing: Backing, source: &Hash) -> Result<Self, &'static str> {
        let mut header = [0_u8; HEADER_LEN];
        backing
            .read_at(0, &mut header)
            .ok_or("ludusavi.index_short")?;
        let mut r = Reader { bytes: &header };
        let magic_ok = r.take(8) == Some(MAGIC.as_slice());
        let ok = |value: Option<u64>| value.ok_or("ludusavi.index_short");
        let version = r.u32().ok_or("ludusavi.index_short")?;
        if !magic_ok || version != VERSION {
            return Err("ludusavi.index_old");
        }
        r.take(4);
        if r.take(HASH_LEN) != Some(source.as_slice()) {
            return Err("ludusavi.index_other_manifest");
        }
        let (games, steam, names, folders) =
            (ok(r.u64())?, ok(r.u64())?, ok(r.u64())?, ok(r.u64())?);
        let (games_at, steam_at, names_at, folders_at) =
            (ok(r.u64())?, ok(r.u64())?, ok(r.u64())?, ok(r.u64())?);
        let end = match &backing {
            Backing::Memory(bytes) => bytes.len() as u64,
            Backing::File(file) => file
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .metadata()
                .map_err(|_| "ludusavi.index_missing")?
                .len(),
        }
        .saturating_sub(HASH_LEN as u64);
        let index = Self {
            backing,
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
            folders: Table {
                at: folders_at,
                rows: folders,
            },
            end,
        };
        index.check_layout()?;
        Ok(index)
    }

    /// The tables must lie in order inside the file, so no read can wander.
    fn check_layout(&self) -> Result<(), &'static str> {
        let mut at = HEADER_LEN as u64;
        for (table, row) in [
            (self.games, GAME_ROW),
            (self.steam, KEY_ROW),
            (self.names, KEY_ROW),
            (self.folders, KEY_ROW),
        ] {
            let size = table.rows.checked_mul(row);
            let next = size.and_then(|size| table.at.checked_add(size));
            match next {
                Some(next) if table.at == at && next <= self.end => at = next,
                _ => return Err("ludusavi.index_damaged"),
            }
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

    fn u64_at(&self, at: u64) -> Option<u64> {
        let mut bytes = [0_u8; 8];
        self.backing.read_at(at, &mut bytes)?;
        Some(u64::from_le_bytes(bytes))
    }

    /// The row `n` of a key table.
    fn row(&self, table: Table, n: u64) -> Option<(u64, u32)> {
        let mut bytes = [0_u8; KEY_ROW as usize];
        self.backing.read_at(table.at + n * KEY_ROW, &mut bytes)?;
        let (key, game) = bytes.split_at(8);
        Some((
            u64::from_le_bytes(key.try_into().ok()?),
            u32::from_le_bytes(game.try_into().ok()?),
        ))
    }

    /// The games the rows of `key` name, in the manifest's order, each once.
    fn games_of(&self, table: Table, key: u64) -> Vec<GameEntry> {
        // The first row whose key is not below `key`.
        let (mut low, mut high) = (0_u64, table.rows);
        while low < high {
            let mid = low + (high - low) / 2;
            match self.row(table, mid) {
                Some((found, _)) if found < key => low = mid + 1,
                Some(_) => high = mid,
                None => return Vec::new(),
            }
        }
        let mut games: Vec<u32> = Vec::new();
        let mut n = low;
        while n < table.rows && games.len() < MAX_MATCHES {
            match self.row(table, n) {
                Some((found, game)) if found == key => {
                    if games.last() != Some(&game) {
                        games.push(game);
                    }
                }
                _ => break,
            }
            n += 1;
        }
        games.into_iter().filter_map(|g| self.game(g)).collect()
    }

    /// The game at a position, if its record reads.
    fn game(&self, game: u32) -> Option<GameEntry> {
        let game = u64::from(game);
        if game >= self.games.rows {
            return None;
        }
        let at = self.u64_at(self.games.at + game * GAME_ROW)?;
        let mut length = [0_u8; 4];
        self.backing.read_at(at, &mut length)?;
        let length = u32::from_le_bytes(length);
        let body_at = at.checked_add(4)?;
        if length > MAX_RECORD || body_at.checked_add(u64::from(length))? > self.end {
            return None;
        }
        let mut record = vec![0_u8; usize::try_from(length).ok()?];
        self.backing.read_at(body_at, &mut record)?;
        decode_record(&record)
    }

    /// The games that list this Steam app id, main or extra.
    pub fn games_by_steam_id(&self, app_id: u64) -> Vec<GameEntry> {
        self.games_of(self.steam, app_id)
            .into_iter()
            .filter(|g| g.steam_ids.contains(&app_id))
            .collect()
    }

    /// The games whose name matches `title` loosely (`loose_key`).
    pub fn games_by_loose_name(&self, title: &str) -> Vec<GameEntry> {
        let key = loose_key(title);
        if key.is_empty() {
            return Vec::new();
        }
        self.games_of(self.names, key_of(&key))
            .into_iter()
            .filter(|g| loose_key(&g.name) == key)
            .collect()
    }

    /// The games that install into a folder named like `folder`, loosely.
    pub fn games_by_install_dir(&self, folder: &str) -> Vec<GameEntry> {
        let key = loose_key(folder);
        if key.is_empty() {
            return Vec::new();
        }
        self.games_of(self.folders, key_of(&key))
            .into_iter()
            .filter(|g| g.install_dirs.iter().any(|d| loose_key(d) == key))
            .collect()
    }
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

    /// What the index keeps of a game; the rest of the entry is empty.
    fn kept(entry: &GameEntry) -> GameEntry {
        GameEntry {
            name: entry.name.clone(),
            install_dirs: entry.install_dirs.clone(),
            steam_ids: entry.steam_ids.clone(),
            files: entry.files.clone(),
            ..GameEntry::default()
        }
    }

    fn kept_all<'a>(entries: impl Iterator<Item = &'a GameEntry>) -> Vec<GameEntry> {
        entries.filter(|e| e.alias_of.is_none()).map(kept).collect()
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

    /// A file whose hash is right (someone rewrote it whole, or a bug) but whose insides
    /// lie: counts and offsets past the end, a record that does not decode. Lookups say
    /// nothing, and nothing panics or allocates what the file claims.
    #[test]
    fn a_file_that_lies_inside_gives_no_games() {
        let seal = |mut body: Vec<u8>| {
            let hash = blake3::hash(&body);
            body.extend_from_slice(hash.as_bytes());
            ManifestIndex::from_bytes(body, &HASH)
        };
        let good = encode(&manifest(), &HASH);
        let body = &good[..good.len() - HASH_LEN];
        // Tables that run past the end.
        let mut long = body.to_vec();
        long[48..56].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(seal(long).is_err());
        // Records replaced by bytes that do not decode: the tables are fine.
        let records_at = usize::try_from(index().folders_end()).unwrap();
        let mut cut = body[..records_at].to_vec();
        cut.extend_from_slice(&[9, 0, 0, 0, 1, 2, 3]);
        let index = seal(cut).unwrap();
        assert!(index.games_by_steam_id(2300).is_empty());
        assert!(index.games_by_loose_name("Doom").is_empty());
        // A record that claims a huge count.
        let mut huge = body[..records_at].to_vec();
        let mut record = Vec::new();
        put_str(&mut record, "X");
        record.extend_from_slice(&u32::MAX.to_le_bytes());
        huge.extend_from_slice(&u32::try_from(record.len()).unwrap().to_le_bytes());
        huge.extend_from_slice(&record);
        assert!(seal(huge).unwrap().games_by_steam_id(77).is_empty());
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
