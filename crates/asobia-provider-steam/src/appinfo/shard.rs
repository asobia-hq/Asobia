//! Version 42 of appinfo: one shard file, `appcache/appinfo/appinfo_XX.vdf`.
//!
//! From November 2026 Steam splits appinfo into 256 shards; `XX` is the
//! shard index in hex. An app's shard is the low byte of the MurmurHash3
//! finalizer of its id (we do not check it: a misplaced app is still the
//! app). When the old `appinfo.vdf` is there, Steam reads it, writes the
//! shards and deletes it.
//!
//! Source: the README and `AppInfo.cs` (`ReadShard`) of
//! SteamDatabase/SteamAppInfo (MIT), commit "Read appinfo v42 shard
//! files" of 21.11.2026. Our code is written from the description, not
//! copied. Not yet checked on a real v42 file.
//!
//! # Layout (little-endian)
//!
//! | Part | Bytes | What |
//! |---|---|---|
//! | header | 44 | eleven u32, below |
//! | index | `index size` | `app count` entries, below |
//! | string table | `string table size` | `string count` NUL-ended strings, no count in front |
//! | data | `data size` | one entry per app, at the offset its index entry gives |
//!
//! Header, in order: magic (`0x0756442A`), universe, shard index, shard
//! count, app count, index size, string count, string table size, data
//! size, CRC-32 of the index and the string table, CRC-32 of the ten
//! fields before it.
//!
//! Index entry:
//!
//! | Field | Type |
//! |---|---|
//! | app id | u32 |
//! | data offset (from the start of the data) | u32 |
//! | data size | u32 |
//! | summary size: the bytes of the rest of this entry | u32 |
//! | change number, last update, token, prerelease, sha1 of the text form | u32, u32, u64, u8, [20] |
//! | a summary of the KeyValues: type flag, parent, DLC list, release state... | |
//!
//! We read only the first four fields and skip `summary size` bytes, so
//! fields Steam adds to the summary later do not break the read. The
//! summary repeats `common.type` and `common.parent`; we take those from
//! the KeyValues, the same way for every version.
//!
//! Data entry: sha1 of the binary KeyValues [20], then the binary
//! KeyValues, keys as u32 indexes into this shard's string table.
//!
//! # Hostile shards
//!
//! The rules of the parent module, plus: both CRCs must match (a shard
//! Steam is still writing, or a damaged one, is refused whole), the shard
//! index must match the file name and be below the shard count, and the
//! sizes in the header must fit in the file. A broken index entry stops
//! the index (the entries before it are kept); a broken data entry is
//! one bad record. Data entries may not share bytes: the KeyValues read
//! add up to at most the data's size, so an index of many entries naming
//! the same big entry cannot make the read take forever (the index stops
//! there, as for a broken entry).

use super::crc32::crc32;
use super::{AppInfoFile, Keys, Reader, read_record, read_strings};

pub(crate) const MAGIC_V42: u32 = 0x0756_442A;

/// The shard count Steam uses, and the most a two-hex-digit file name
/// can number.
pub(crate) const MAX_SHARDS: u32 = 256;

/// Eleven u32 fields.
const HEADER_BYTES: usize = 11 * 4;

/// Bytes of an index entry before its summary.
const INDEX_ENTRY_BYTES: usize = 4 * 4;

/// The sha1 in front of each data entry.
const DATA_SHA1_BYTES: usize = 20;

/// A shard that was read.
#[derive(Debug)]
pub(crate) struct Shard {
    /// How many shards the header says Steam wrote.
    pub(crate) count: u32,
    pub(crate) file: AppInfoFile,
}

/// Why a shard gave nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShardError {
    /// Not version 42 (a newer Steam, an older format, or not appinfo).
    UnknownVersion,
    /// A checksum does not match: damaged, or still being written.
    BadChecksum,
    /// Cut off, or a header or string table that makes no sense.
    Malformed,
}

/// The header fields we use.
struct Header {
    index: u32,
    count: u32,
    app_count: u32,
    index_size: u32,
    string_count: u32,
    string_table_size: u32,
    data_size: u32,
    index_crc: u32,
}

/// Parses one shard whose file name says it is shard `named_index`.
pub(crate) fn parse_shard(data: &[u8], named_index: u32) -> Result<Shard, ShardError> {
    let header = read_header(data)?;
    if header.index != named_index || header.index >= header.count || header.count > MAX_SHARDS {
        return Err(ShardError::Malformed);
    }

    // The index and the string table lie side by side; one checksum
    // covers both.
    let index_size = header.index_size as usize;
    let checked_size = index_size
        .checked_add(header.string_table_size as usize)
        .ok_or(ShardError::Malformed)?;
    let mut parts = Reader::new(data.get(HEADER_BYTES..).ok_or(ShardError::Malformed)?);
    let checked = parts.take(checked_size);
    let records = parts.take(header.data_size as usize);
    let (Some(checked), Some(records)) = (checked, records) else {
        return Err(ShardError::Malformed);
    };
    if crc32(checked) != header.index_crc {
        return Err(ShardError::BadChecksum);
    }
    let (index, strings) = checked
        .split_at_checked(index_size)
        .ok_or(ShardError::Malformed)?;

    let keys = read_strings(&mut Reader::new(strings), header.string_count)
        .ok_or(ShardError::Malformed)?;
    Ok(Shard {
        count: header.count,
        file: read_index(index, header.app_count, records, &Keys::Table(keys)),
    })
}

/// The header, with its own checksum checked.
fn read_header(data: &[u8]) -> Result<Header, ShardError> {
    let mut r = Reader::new(data);
    let magic = r.u32().ok_or(ShardError::Malformed)?;
    if magic != MAGIC_V42 {
        return Err(ShardError::UnknownVersion);
    }
    let mut fields = [0u32; 10];
    fields[0] = magic;
    for field in &mut fields[1..] {
        *field = r.u32().ok_or(ShardError::Malformed)?;
    }
    let header_crc = r.u32().ok_or(ShardError::Malformed)?;
    let before_crc = data.get(..fields.len() * 4).ok_or(ShardError::Malformed)?;
    if crc32(before_crc) != header_crc {
        return Err(ShardError::BadChecksum);
    }
    let [
        _magic,
        _universe,
        index,
        count,
        app_count,
        index_size,
        string_count,
        string_table_size,
        data_size,
        index_crc,
    ] = fields;
    Ok(Header {
        index,
        count,
        app_count,
        index_size,
        string_count,
        string_table_size,
        data_size,
        index_crc,
    })
}

/// Walks the index and reads each app's data entry.
fn read_index(index: &[u8], app_count: u32, records: &[u8], keys: &Keys) -> AppInfoFile {
    let mut out = AppInfoFile::default();
    let mut r = Reader::new(index);
    // Bytes of KeyValues still to be read: entries that share no bytes fit.
    let mut budget = records.len();
    for _ in 0..app_count {
        let Some(entry) = read_index_entry(&mut r) else {
            out.truncated = true;
            return out;
        };
        let kv = data_entry(records, entry.offset, entry.size)
            .and_then(|bytes| bytes.get(DATA_SHA1_BYTES..));
        if let Some(kv) = kv {
            let Some(left) = budget.checked_sub(kv.len()) else {
                out.truncated = true;
                return out;
            };
            budget = left;
        }
        out.keep(entry.appid, kv.and_then(|kv| read_record(kv, keys)));
    }
    // Bytes left over: the index holds more than the header counts.
    out.truncated |= !r.rest().is_empty();
    out
}

/// The parts of an index entry we use.
struct IndexEntry {
    appid: u32,
    offset: u32,
    size: u32,
}

fn read_index_entry(r: &mut Reader<'_>) -> Option<IndexEntry> {
    let fixed = r.take(INDEX_ENTRY_BYTES)?;
    let mut fixed = Reader::new(fixed);
    let appid = fixed.u32()?;
    let offset = fixed.u32()?;
    let size = fixed.u32()?;
    let summary_size = fixed.u32()?;
    r.take(summary_size as usize)?;
    Some(IndexEntry {
        appid,
        offset,
        size,
    })
}

/// The `size` bytes at `offset` in the data, if they are all there.
fn data_entry(records: &[u8], offset: u32, size: u32) -> Option<&[u8]> {
    let start = offset as usize;
    let end = start.checked_add(size as usize)?;
    records.get(start..end)
}

#[cfg(test)]
mod tests;
