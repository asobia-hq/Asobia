//! Memory bounds against hostile files.
//!
//! A user-writable Steam file must not make the provider (and so the
//! daemon) allocate far more than the file's own size. This test binary
//! counts every allocation with its own global allocator and checks the
//! peak during one call.
//!
//! It is a separate test crate on purpose: a global allocator needs
//! `unsafe impl GlobalAlloc`, and the provider crate itself forbids
//! unsafe code. Nothing here is product code.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use asobia_api::fake_host::FakeHost;
use asobia_api::{HostOs, HostPath, LibraryProvider, ScanRequest};
use asobia_provider_steam::{SteamConfig, SteamProvider};

/// The system allocator, counting the bytes in use and their peak.
struct Counting;

static IN_USE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call is passed straight to the system allocator with the
// same arguments; only two counters are updated on the side.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller keeps `alloc`'s contract; we pass it on.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let now = IN_USE.fetch_add(layout.size(), Ordering::SeqCst) + layout.size();
            PEAK.fetch_max(now, Ordering::SeqCst);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller keeps `dealloc`'s contract; we pass it on.
        unsafe { System.dealloc(ptr, layout) };
        IN_USE.fetch_sub(layout.size(), Ordering::SeqCst);
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// One measurement at a time: the counters are shared by all threads.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// The peak of bytes allocated during `f`, above what was in use before.
fn peak_during(f: impl FnOnce()) -> usize {
    let base = IN_USE.load(Ordering::SeqCst);
    PEAK.store(base, Ordering::SeqCst);
    f();
    PEAK.load(Ordering::SeqCst).saturating_sub(base)
}

const MIB: usize = 1024 * 1024;
const STEAM: &str = r"C:\Steam";
/// state, last update, token, sha1, change number, sha1 of the data.
const RECORD_HEADER: usize = 4 + 4 + 8 + 20 + 4 + 20;

/// The bound every hostile file must stay under: a few times its size
/// (the host's copy of the bytes, the parse) plus a fixed amount.
fn bound(file_len: usize) -> usize {
    4 * file_len + 8 * MIB
}

fn provider() -> SteamProvider {
    SteamProvider::new(SteamConfig {
        steam_dir: Some(HostPath::new(STEAM)),
    })
}

fn steam_with(rel: &str, bytes: Vec<u8>) -> FakeHost {
    let mut host = FakeHost::new(HostOs::Windows);
    host.add_dir(&format!(r"{STEAM}\steamapps"));
    host.add_file(&format!(r"{STEAM}\{rel}"), bytes);
    host
}

/// A v41 appinfo with one record holding `pairs` values, all under key
/// index 0, whose string is `key_len` bytes long.
fn appinfo_key_bomb(key_len: usize, pairs: usize) -> Vec<u8> {
    let mut kv = Vec::new();
    for _ in 0..pairs {
        kv.push(0x03);
        kv.extend(0u32.to_le_bytes());
        kv.extend(0f32.to_le_bytes());
    }
    kv.push(0x08);
    let mut body = 5u32.to_le_bytes().to_vec();
    body.extend(((RECORD_HEADER + kv.len()) as u32).to_le_bytes());
    body.extend([0u8; RECORD_HEADER]);
    body.extend(kv);
    body.extend(0u32.to_le_bytes());
    let mut out = 0x0756_4429u32.to_le_bytes().to_vec();
    out.extend(1u32.to_le_bytes());
    out.extend(((16 + body.len()) as u64).to_le_bytes());
    out.extend(body);
    out.extend(1u32.to_le_bytes());
    out.extend(std::iter::repeat_n(b'a', key_len));
    out.push(0);
    out
}

#[test]
fn appinfo_keys_are_never_copied() {
    let _one = ONE_AT_A_TIME.lock();
    let data = appinfo_key_bomb(64 * 1024, 4_000);
    let len = data.len();
    let host = steam_with(r"appcache\appinfo.vdf", data);
    let peak = peak_during(|| {
        let report = provider().scan(&host, &ScanRequest::default()).unwrap();
        // The record must really be walked, not refused early.
        let appinfo_issues: Vec<_> = report
            .health
            .issues
            .iter()
            .filter(|i| i.subject.as_deref() == Some("appcache/appinfo.vdf"))
            .collect();
        assert!(appinfo_issues.is_empty(), "{appinfo_issues:?}");
    });
    assert!(peak < bound(len), "file {len} bytes, peak {peak} bytes");
}

#[test]
fn an_appinfo_string_table_of_empty_strings_stays_small() {
    let _one = ONE_AT_A_TIME.lock();
    let strings = 8 * MIB;
    let mut data = 0x0756_4429u32.to_le_bytes().to_vec();
    data.extend(1u32.to_le_bytes());
    data.extend(20u64.to_le_bytes());
    data.extend(0u32.to_le_bytes()); // no records
    data.extend((strings as u32).to_le_bytes());
    data.extend(std::iter::repeat_n(0u8, strings));
    let len = data.len();
    let host = steam_with(r"appcache\appinfo.vdf", data);
    let peak = peak_during(|| {
        let _ = provider().scan(&host, &ScanRequest::default());
    });
    assert!(peak < bound(len), "file {len} bytes, peak {peak} bytes");
}

/// CRC-32 (IEEE), bit by bit: the shard checksums must be right for the
/// shard to be walked at all.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                0xEDB8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A v42 shard (index 0 of 256) with one app holding `pairs` values, all
/// under key index 0, whose string is `key_len` bytes long.
fn appinfo_shard_key_bomb(key_len: usize, pairs: usize) -> Vec<u8> {
    let mut kv = Vec::new();
    for _ in 0..pairs {
        kv.push(0x03);
        kv.extend(0u32.to_le_bytes());
        kv.extend(0f32.to_le_bytes());
    }
    kv.push(0x08);
    let mut data = vec![0u8; 20]; // sha1
    data.extend(kv);
    let mut index = Vec::new();
    for field in [5, 0, data.len() as u32, 0] {
        index.extend(u32::to_le_bytes(field)); // app, offset, size, summary size
    }
    let mut table: Vec<u8> = std::iter::repeat_n(b'a', key_len).collect();
    table.push(0);
    let mut checked = index.clone();
    checked.extend(&table);
    let fields = [
        0x0756_442Au32,
        1,
        0,
        256,
        1,
        index.len() as u32,
        1,
        table.len() as u32,
        data.len() as u32,
        crc32(&checked),
    ];
    let mut out: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
    out.extend(crc32(&out).to_le_bytes());
    out.extend(checked);
    out.extend(data);
    out
}

#[test]
fn appinfo_shard_keys_are_never_copied() {
    let _one = ONE_AT_A_TIME.lock();
    let data = appinfo_shard_key_bomb(64 * 1024, 4_000);
    let len = data.len();
    let host = steam_with(r"appcache\appinfo\appinfo_00.vdf", data);
    let peak = peak_during(|| {
        let report = provider().scan(&host, &ScanRequest::default()).unwrap();
        // The shard must really be walked, not refused early: the only
        // appinfo issue is the 255 other shards that are not there.
        let appinfo_issues: Vec<_> = report
            .health
            .issues
            .iter()
            .filter_map(|i| i.subject.as_deref())
            .filter(|s| s.starts_with("appcache/appinfo"))
            .collect();
        assert_eq!(appinfo_issues, ["appcache/appinfo: 255 of 256 shards"]);
    });
    assert!(peak < bound(len), "file {len} bytes, peak {peak} bytes");
}

#[test]
fn a_text_vdf_full_of_tiny_pairs_stays_bounded() {
    let _one = ONE_AT_A_TIME.lock();
    // As big as `localconfig.vdf` may be (16 MiB), all three-byte pairs.
    let mut text = b"\"r\" {".to_vec();
    while text.len() < 16 * MIB - 8 {
        text.extend(b"a{}");
    }
    text.push(b'}');
    let len = text.len();
    let mut host = steam_with(r"userdata\1\config\localconfig.vdf", text);
    host.add_dir(&format!(r"{STEAM}\userdata\1"));
    let peak = peak_during(|| {
        let _ = provider().playtime(&host);
    });
    assert!(peak < bound(len), "file {len} bytes, peak {peak} bytes");
}

#[test]
fn many_accounts_and_unreachable_apps_stay_small() {
    let _one = ONE_AT_A_TIME.lock();
    let mut apps = String::new();
    for id in 0..5_000 {
        apps.push_str(&format!(r#" "{}" "1""#, 100_000 + id));
    }
    let folders =
        format!(r#""libraryfolders" {{ "1" {{ "path" "E:\\Gone" "apps" {{ {apps} }} }} }}"#);
    let len = folders.len();
    let mut host = steam_with(r"steamapps\libraryfolders.vdf", folders.into_bytes());
    for account in 1..=256 {
        host.add_dir(&format!(r"{STEAM}\userdata\{account}"));
    }
    let peak = peak_during(|| {
        let report = provider().scan(&host, &ScanRequest::default()).unwrap();
        assert_eq!(report.copies.len(), 5_000);
    });
    // Before the fix every copy carried all 512 account values: ~300 MB.
    assert!(peak < bound(len), "file {len} bytes, peak {peak} bytes");
}

/// The cap on copies from unreachable libraries (20 000 in the provider).
const MAX_UNAVAILABLE_COPIES: usize = 20_000;

#[test]
fn the_most_unavailable_copies_with_the_most_accounts_stay_under_40_mb() {
    let _one = ONE_AT_A_TIME.lock();
    let mut apps = String::new();
    for id in 0..MAX_UNAVAILABLE_COPIES + 500 {
        apps.push_str(&format!(r#" "{}" "1""#, 100_000 + id));
    }
    let folders =
        format!(r#""libraryfolders" {{ "1" {{ "path" "E:\\Gone" "apps" {{ {apps} }} }} }}"#);
    let mut host = steam_with(r"steamapps\libraryfolders.vdf", folders.into_bytes());
    for account in 1..=256 {
        host.add_dir(&format!(r"{STEAM}\userdata\{account}"));
    }
    let peak = peak_during(|| {
        let report = provider().scan(&host, &ScanRequest::default()).unwrap();
        assert_eq!(report.copies.len(), MAX_UNAVAILABLE_COPIES);
    });
    // An absolute bound: the report at the cap must stay small whatever
    // the file holds.
    assert!(peak < 40 * MIB, "peak {peak} bytes");
}
