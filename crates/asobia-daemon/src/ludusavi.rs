//! The ludusavi manifest on this computer (layer 2 of decision D10): downloaded
//! from its own project's repository, kept in the data folder, read once per run.
//!
//! ```text
//! start -> thread "ludusavi":
//!   cache/ludusavi/manifest.yaml checked less than a day ago? -> read it
//!   else GET MANIFEST_URL (If-None-Match with the ETag of the copy, through asobia-net)
//!     304              -> the copy is current: read it
//!     200              -> into a draft; read the draft (a file that does not read is
//!                         thrown away, the old copy stays); the draft replaces the copy
//!     failure          -> the old copy, if any; asked again after an hour
//!   a copy said current that does not read -> downloaded again, without validators
//!   -> its index (`index.bin`, `ludusavi_index.rs`) kept if it names this copy, else made
//!      from the copy (the only time the whole YAML is read) -> SaveSources::set_manifest,
//!      or manifest_unavailable when there is no copy
//! ```
//!
//! The daemon keeps no parsed manifest: 53 000 games cost about 100 MB of memory, for a
//! library that asks about a few hundred. It keeps the index file open and reads one
//! game at a time.
//!
//! The file is someone else's data from the internet: at most
//! [`MAX_MANIFEST_BYTES`] (the download stops one byte later), read with the
//! reader's own limits (`asobia_saves::ludusavi`), and only ever turned into save
//! rules, which a guessed layer never lets take a whole known folder. It is
//! never part of a release: the data comes from PCGamingWiki under CC BY-NC-SA,
//! and the window names that source where it shows rules from it.
//!
//! Nothing here deletes anything but its own drafts, and a cache folder that is
//! a link or a junction is not used.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use asobia_net::{Fetch, Freshness, HttpsUrl, Validators};
use asobia_saves::LudusaviManifest;
use asobia_saves::ludusavi::MAX_MANIFEST_BYTES;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::log::Log;
use crate::ludusavi_index::{self, ManifestIndex};
use crate::save_sources::SaveSources;

/// Where the manifest is published (the ludusavi project's own repository).
pub const MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/mtkennerly/ludusavi-manifest/master/data/manifest.yaml";

/// The one host this module asks.
const HOSTS: &[&str] = &["raw.githubusercontent.com"];

/// The folder of the copy, under the data folder.
pub const CACHE_FOLDER: [&str; 2] = ["cache", "ludusavi"];

const MANIFEST_FILE: &str = "manifest.yaml";
const STATE_FILE: &str = "state.json";
const INDEX_FILE: &str = "index.bin";

/// A copy checked this recently is used without asking the network.
const CHECK_EVERY: SignedDuration = SignedDuration::from_hours(24);

/// After a failed download, the next start asks again only this much later.
const RETRY_AFTER: SignedDuration = SignedDuration::from_hours(1);

/// A leftover draft is removed only when it is this old.
const DRAFT_STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// What is known about the copy (`state.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    etag: Option<String>,
    #[serde(default)]
    last_modified: Option<String>,
    /// The hash of the copy these validators are of. They are used only for the copy
    /// that has this hash: another process may have replaced the copy and written its
    /// own validators between ours.
    #[serde(default)]
    copy_hash: Option<String>,
    /// When the network last said the copy is current (or gave a new one).
    #[serde(default)]
    checked_at: Option<Timestamp>,
    /// When the last download failed.
    #[serde(default)]
    failed_at: Option<Timestamp>,
}

/// What one refresh did, for the log and the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refreshed {
    /// The copy was checked recently: the network was not asked.
    Fresh,
    /// The server said the copy is current.
    NotModified,
    /// A new copy was downloaded and read.
    Downloaded,
    /// The download failed or did not read; the old copy (if any) is used.
    Failed(&'static str),
    /// The cache folder cannot be used (a link, not writable).
    NoFolder,
}

/// The manifest's folder in the data folder. `None` when it is a link or a
/// junction, or cannot be made.
fn cache_dir(data_dir: &Path) -> Option<PathBuf> {
    let mut dir = data_dir.to_path_buf();
    for part in CACHE_FOLDER {
        dir.push(part);
        match fs::symlink_metadata(&dir) {
            Ok(meta) if asobia_platform::links::is_link(&meta) || !meta.is_dir() => return None,
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if fs::create_dir(&dir).is_err() && !dir.is_dir() {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
    Some(dir)
}

fn read_state(dir: &Path) -> State {
    fs::read(dir.join(STATE_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<State>(&bytes).ok())
        .unwrap_or_default()
}

fn write_state(dir: &Path, state: &State) {
    if let Ok(text) = serde_json::to_vec_pretty(state) {
        let draft = dir.join(format!("{STATE_FILE}.{}.part", Uuid::now_v7()));
        if fs::write(&draft, text).is_ok() && fs::rename(&draft, dir.join(STATE_FILE)).is_err() {
            let _ = fs::remove_file(&draft);
        }
    }
}

/// How the index of a copy was had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IndexHow {
    /// The index file already named this copy.
    Kept,
    /// Made from the copy and written next to it.
    Made,
    /// Made from the copy, but the file could not be published (the disk, or another
    /// process in the way): the index just made and checked is used from memory.
    NotPublished,
}

/// An index of a copy, with the hash of the copy it is of.
struct Prepared {
    index: ManifestIndex,
    how: IndexHow,
    hash: ludusavi_index::Hash,
}

/// The index of the copy at `copy`: the file in `dir` when it names this very copy (by
/// its hash) and reads, else one made from the copy now. The copy is read once into
/// memory and that one snapshot is both hashed and parsed, so the index is of the bytes
/// its hash names whatever happens to the file meanwhile. A copy that does not read as a
/// manifest is an error.
fn prepare_index(dir: &Path, copy: &Path) -> Result<Prepared, &'static str> {
    let snapshot = ludusavi_index::read_snapshot(copy)?;
    let hash = ludusavi_index::hash_bytes(&snapshot);
    let index_path = dir.join(INDEX_FILE);
    if let Ok(index) = ManifestIndex::open(&index_path, &hash) {
        let index = index.with_origin(index_path, copy.to_path_buf());
        return Ok(Prepared {
            index,
            how: IndexHow::Kept,
            hash,
        });
    }
    // The only place the whole YAML is parsed. The parsed manifest and the snapshot are
    // dropped before this function returns: only the bytes of the index outlive them.
    let manifest = LudusaviManifest::parse(&snapshot).map_err(|_| "ludusavi.not_a_manifest")?;
    drop(snapshot);
    let bytes = ludusavi_index::encode(&manifest, &hash);
    drop(manifest);
    let draft = dir.join(format!("{INDEX_FILE}.{}.part", Uuid::now_v7()));
    let published = File::create_new(&draft)
        .and_then(|mut file| {
            file.write_all(&bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&draft, &index_path));
    if published.is_err() {
        let _ = fs::remove_file(&draft);
    }
    // What is used is what was just made and is checked here, not what the file may be
    // by now (another process may have published its own in the meantime).
    let index =
        ManifestIndex::from_bytes(bytes, &hash)?.with_origin(index_path, copy.to_path_buf());
    let how = if published.is_ok() {
        IndexHow::Made
    } else {
        IndexHow::NotPublished
    };
    Ok(Prepared { index, how, hash })
}

fn hex(hash: &ludusavi_index::Hash) -> String {
    blake3::Hash::from_bytes(*hash).to_hex().to_string()
}

/// Brings the copy up to date (at most once a day) and hands it to `sources`.
///
/// One daemon at a time uses this cache folder, so the copy, its index and `state.json`
/// are not changed by another process while this runs (the review's races between two
/// daemons cannot happen): the daemon takes the local channel before it starts this
/// thread (`serve::take_channel`) and exits (`AlreadyRunning`) when another copy of
/// itself holds it, and a second daemon that finds the channel held by a stranger takes
/// the alternative name, which only one daemon can hold. The command line never reads or
/// writes this folder (`asobia saves ludusavi-stats` reads a file it is given). Two
/// daemons on different `--channel` names with one data folder are for tests only.
pub fn refresh_and_load(
    data_dir: &Path,
    fetch: &dyn Fetch,
    sources: &SaveSources,
    log: &Log,
    now: Timestamp,
) -> Refreshed {
    let Some(dir) = cache_dir(data_dir) else {
        log.line("ludusavi: the cache folder cannot be used");
        sources.manifest_unavailable();
        return Refreshed::NoFolder;
    };
    let copy = dir.join(MANIFEST_FILE);
    let mut state = read_state(&dir);
    let have_copy = copy.is_file();
    let recent = |at: Option<Timestamp>, within: SignedDuration| {
        at.is_some_and(|at| now.duration_since(at) < within && at <= now)
    };
    // The index a download made already, so that it is not made again from the copy.
    let mut made = None;
    let mut outcome = if have_copy && recent(state.checked_at, CHECK_EVERY) {
        Refreshed::Fresh
    } else if recent(state.failed_at, RETRY_AFTER) {
        Refreshed::Failed("ludusavi.retry_later")
    } else {
        download(&dir, fetch, &mut state, have_copy, now, &mut made)
    };
    let started = Instant::now();
    let mut read = made.take().map_or_else(|| prepare_index(&dir, &copy), Ok);
    if read.is_err() && matches!(outcome, Refreshed::Fresh | Refreshed::NotModified) {
        // The copy said current does not read (damaged, or a stricter reader
        // since): its validators would only earn 304s for ever. Forget them
        // and download it once more in full.
        state = State::default();
        outcome = download(&dir, fetch, &mut state, false, now, &mut made);
        read = made.take().map_or_else(|| prepare_index(&dir, &copy), Ok);
    }
    write_state(&dir, &state);
    match read {
        Ok(Prepared { index, how, .. }) => {
            log.line(&format!(
                "ludusavi: {outcome:?}, {} games indexed ({how:?}) in {} ms",
                index.len(),
                started.elapsed().as_millis()
            ));
            sources.set_manifest(Arc::new(index));
        }
        Err(key) => {
            log.line(&format!("ludusavi: {outcome:?}, no copy to read ({key})"));
            sources.manifest_unavailable();
        }
    }
    outcome
}

/// One conditional download into a draft that replaces the copy only once it
/// reads as a manifest.
fn download(
    dir: &Path,
    fetch: &dyn Fetch,
    state: &mut State,
    have_copy: bool,
    now: Timestamp,
    made: &mut Option<Prepared>,
) -> Refreshed {
    let Some(url) = HttpsUrl::new(MANIFEST_URL, HOSTS) else {
        return Refreshed::Failed("net.refused_url");
    };
    // Without a copy, validators would only earn a 304 for nothing to read; and
    // validators of another copy than the one on disk would earn a 304 for the wrong one.
    let copy_is_theirs = have_copy
        && state.copy_hash.is_some()
        && state.copy_hash
            == ludusavi_index::read_snapshot(&dir.join(MANIFEST_FILE))
                .ok()
                .map(|bytes| hex(&ludusavi_index::hash_bytes(&bytes)));
    let known = if copy_is_theirs {
        Validators {
            etag: state.etag.clone(),
            last_modified: state.last_modified.clone(),
        }
    } else {
        Validators::default()
    };
    let draft = dir.join(format!("{MANIFEST_FILE}.{}.part", Uuid::now_v7()));
    let failed = |state: &mut State, key: &'static str, draft: &Path| {
        let _ = fs::remove_file(draft);
        state.failed_at = Some(now);
        Refreshed::Failed(key)
    };
    let Ok(file) = OpenOptions::new().write(true).create_new(true).open(&draft) else {
        return failed(state, "ludusavi.not_saved", &draft);
    };
    let mut sink = BufWriter::new(file);
    let answer = fetch.get_into_if_changed(&url, MAX_MANIFEST_BYTES as u64, &known, &mut sink);
    let flushed = sink
        .into_inner()
        .map_err(|_| ())
        .and_then(|f| f.sync_all().map_err(|_| ()));
    match answer {
        Ok(Freshness::NotModified) => {
            let _ = fs::remove_file(&draft);
            state.checked_at = Some(now);
            state.failed_at = None;
            Refreshed::NotModified
        }
        Ok(Freshness::Changed { validators, .. }) => {
            if flushed.is_err() {
                return failed(state, "ludusavi.not_saved", &draft);
            }
            // The draft must read as a manifest; its index is made now, once, and the next
            // read of the copy finds it by the copy's hash.
            let mut prepared = match prepare_index(dir, &draft) {
                Ok(prepared) => prepared,
                Err(key) => return failed(state, key, &draft),
            };
            let copy = dir.join(MANIFEST_FILE);
            if fs::rename(&draft, &copy).is_err() {
                return failed(state, "ludusavi.not_saved", &draft);
            }
            let hash = prepared.hash;
            // The index was made from the draft, which is the copy now.
            prepared.index = prepared.index.with_origin(dir.join(INDEX_FILE), copy);
            *made = Some(prepared);
            *state = State {
                etag: validators.etag,
                last_modified: validators.last_modified,
                copy_hash: Some(hex(&hash)),
                checked_at: Some(now),
                failed_at: None,
            };
            Refreshed::Downloaded
        }
        Err(e) => failed(state, e.key(), &draft),
    }
}

/// `<manifest.yaml, state.json or index.bin>.<uuid>.part`, exactly the names this module
/// makes for its drafts (a file someone else named `index.bin.backup.part` is not ours).
fn is_our_draft(name: &str) -> bool {
    [MANIFEST_FILE, STATE_FILE, INDEX_FILE].iter().any(|own| {
        name.strip_prefix(own)
            .and_then(|rest| rest.strip_prefix('.'))
            .and_then(|rest| rest.strip_suffix(".part"))
            .is_some_and(|id| Uuid::try_parse(id).is_ok())
    })
}

/// Drafts an earlier run left (a download cut off by a stop). Only names this
/// module makes.
pub fn remove_old_drafts(data_dir: &Path) {
    let Some(dir) = cache_dir(data_dir) else {
        return;
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let ours = is_our_draft(name);
        // A draft younger than this may be another process's, between its write and its
        // rename: left alone.
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > DRAFT_STALE_AFTER));
        if ours && stale && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use asobia_api::HostOs;
    use asobia_net::NetError;

    use super::*;

    const MANIFEST: &str = "\
Some Game:
  files:
    <winDocuments>/My Games/Some Game: {}
  steam:
    id: 10
";

    /// A server with one body and an ETag; counts the requests.
    struct FakeServer {
        body: Mutex<Result<Vec<u8>, NetError>>,
        etag: &'static str,
        asked: AtomicUsize,
        sent_etag: Mutex<Option<String>>,
    }

    impl FakeServer {
        fn new(body: Result<&[u8], NetError>) -> Self {
            Self {
                body: Mutex::new(body.map(<[u8]>::to_vec)),
                etag: "\"v1\"",
                asked: AtomicUsize::new(0),
                sent_etag: Mutex::new(None),
            }
        }
    }

    impl Fetch for FakeServer {
        fn get(&self, _url: &HttpsUrl, _max: u64) -> Result<Vec<u8>, NetError> {
            Err(NetError::Failed)
        }

        fn get_into_if_changed(
            &self,
            url: &HttpsUrl,
            max_bytes: u64,
            known: &Validators,
            sink: &mut dyn Write,
        ) -> Result<Freshness, NetError> {
            assert_eq!(url.as_str(), MANIFEST_URL);
            assert_eq!(max_bytes, MAX_MANIFEST_BYTES as u64);
            self.asked.fetch_add(1, Ordering::SeqCst);
            *self.sent_etag.lock().unwrap() = known.etag.clone();
            if known.etag.as_deref() == Some(self.etag) {
                return Ok(Freshness::NotModified);
            }
            let body = self.body.lock().unwrap().clone()?;
            sink.write_all(&body).map_err(|_| NetError::Failed)?;
            Ok(Freshness::Changed {
                bytes: body.len() as u64,
                validators: Validators {
                    etag: Some(self.etag.into()),
                    last_modified: None,
                },
            })
        }
    }

    fn quiet_log(dir: &Path) -> Log {
        Log::open(dir, false)
    }

    fn day(n: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + n * 86_400).unwrap()
    }

    #[test]
    fn a_manifest_is_downloaded_kept_and_checked_once_a_day() {
        let data = tempfile::tempdir().unwrap();
        let log = quiet_log(data.path());
        let server = FakeServer::new(Ok(MANIFEST.as_bytes()));
        let sources = SaveSources::new(HostOs::Windows);
        let first = refresh_and_load(data.path(), &server, &sources, &log, day(0));
        assert_eq!(first, Refreshed::Downloaded);
        assert_eq!(sources.guessed(Some("10")).rules.len(), 1);
        assert_eq!(*server.sent_etag.lock().unwrap(), None);
        // The same day: no request.
        let again = SaveSources::new(HostOs::Windows);
        let fresh = refresh_and_load(data.path(), &server, &again, &log, day(0));
        assert_eq!(fresh, Refreshed::Fresh);
        assert_eq!(server.asked.load(Ordering::SeqCst), 1);
        assert_eq!(again.guessed(Some("10")).rules.len(), 1);
        // A day later: asked with the ETag, and the copy is current.
        let later = refresh_and_load(data.path(), &server, &again, &log, day(1));
        assert_eq!(later, Refreshed::NotModified);
        assert_eq!(server.sent_etag.lock().unwrap().as_deref(), Some("\"v1\""));
        // No draft is left behind.
        let dir = data.path().join("cache").join("ludusavi");
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(names.iter().all(|n| !n.ends_with(".part")), "{names:?}");
    }

    #[test]
    fn a_download_that_does_not_read_keeps_the_old_copy() {
        let data = tempfile::tempdir().unwrap();
        let log = quiet_log(data.path());
        let good = FakeServer::new(Ok(MANIFEST.as_bytes()));
        let sources = SaveSources::new(HostOs::Windows);
        refresh_and_load(data.path(), &good, &sources, &log, day(0));
        for (i, bad) in [Ok(&b"- not: [a map"[..]), Err(NetError::Timeout)]
            .into_iter()
            .enumerate()
        {
            let mut server = FakeServer::new(bad);
            server.etag = "\"v2\"";
            let sources = SaveSources::new(HostOs::Windows);
            let outcome = refresh_and_load(data.path(), &server, &sources, &log, day(2 + i as i64));
            assert!(matches!(outcome, Refreshed::Failed(_)), "{outcome:?}");
            assert_eq!(sources.guessed(Some("10")).rules.len(), 1, "case {i}");
        }
        // Right after a failure the network is not asked again.
        let server = FakeServer::new(Ok(MANIFEST.as_bytes()));
        let sources = SaveSources::new(HostOs::Windows);
        let outcome = refresh_and_load(data.path(), &server, &sources, &log, day(3));
        assert_eq!(outcome, Refreshed::Failed("ludusavi.retry_later"));
        assert_eq!(server.asked.load(Ordering::SeqCst), 0);
    }

    /// Red team: a copy that no longer reads (damaged on disk, or a stricter
    /// reader in a newer Asobia) kept its ETag, so every check earned a 304
    /// and the manifest stayed unavailable until the file changed upstream.
    #[test]
    fn a_copy_that_does_not_read_is_downloaded_again() {
        let data = tempfile::tempdir().unwrap();
        let log = quiet_log(data.path());
        let server = FakeServer::new(Ok(MANIFEST.as_bytes()));
        refresh_and_load(
            data.path(),
            &server,
            &SaveSources::new(HostOs::Windows),
            &log,
            day(0),
        );
        let copy = data
            .path()
            .join("cache")
            .join("ludusavi")
            .join(MANIFEST_FILE);
        for at in [day(0), day(1)] {
            // The same day (checked recently) and a day later (a 304 would come).
            fs::write(&copy, "- not: [a map").unwrap();
            let sources = SaveSources::new(HostOs::Windows);
            let outcome = refresh_and_load(data.path(), &server, &sources, &log, at);
            assert_eq!(outcome, Refreshed::Downloaded, "{at}");
            assert_eq!(sources.guessed(Some("10")).rules.len(), 1, "{at}");
            assert_eq!(*server.sent_etag.lock().unwrap(), None, "{at}");
        }
    }

    fn index_state(data: &Path) -> (std::time::SystemTime, u64) {
        let meta = fs::metadata(data.join("cache/ludusavi").join(INDEX_FILE)).unwrap();
        (meta.modified().unwrap(), meta.len())
    }

    /// The index is made once per copy: kept while it names the copy and reads, made
    /// again when it is damaged, gone, or of another copy.
    #[test]
    fn the_index_is_made_once_per_copy_and_made_again_when_it_does_not_fit() {
        let data = tempfile::tempdir().unwrap();
        let log = quiet_log(data.path());
        let server = FakeServer::new(Ok(MANIFEST.as_bytes()));
        let load = |at: Timestamp| {
            let sources = SaveSources::new(HostOs::Windows);
            refresh_and_load(data.path(), &server, &sources, &log, at);
            sources
        };
        load(day(0));
        let index_file = data.path().join("cache/ludusavi").join(INDEX_FILE);
        let first = index_state(data.path());
        // The same copy again: the index is not touched, and answers.
        let again = load(day(0));
        assert_eq!(index_state(data.path()), first);
        assert_eq!(again.guessed(Some("10")).rules.len(), 1);
        // A damaged index, a missing one: made again, same answers.
        let mut bytes = fs::read(&index_file).unwrap();
        let last = bytes.len() / 2;
        bytes[last] ^= 0xff;
        fs::write(&index_file, &bytes).unwrap();
        assert_eq!(load(day(0)).guessed(Some("10")).rules.len(), 1);
        assert_eq!(fs::read(&index_file).unwrap().len(), first.1 as usize);
        assert_ne!(fs::read(&index_file).unwrap(), bytes);
        fs::remove_file(&index_file).unwrap();
        assert_eq!(load(day(0)).guessed(Some("10")).rules.len(), 1);
        assert!(index_file.is_file());
        // The index of another manifest (the copy was changed on disk): not trusted.
        let other = "Other:
  files:
    <base>/o: {}
  steam:
    id: 20
";
        fs::write(
            data.path().join("cache/ludusavi").join(MANIFEST_FILE),
            other,
        )
        .unwrap();
        let after = load(day(0));
        assert_eq!(after.guessed(Some("20")).rules.len(), 1);
        assert!(after.guessed(Some("10")).is_empty());
    }

    /// When the index cannot be put in place (here a folder is in its way, as another
    /// process's file could be), the index just made and checked is used, from memory.
    #[test]
    fn an_index_that_cannot_be_published_is_still_used_from_memory() {
        let data = tempfile::tempdir().unwrap();
        let log = quiet_log(data.path());
        let dir = cache_dir(data.path()).unwrap();
        fs::create_dir(dir.join(INDEX_FILE)).unwrap();
        let copy = dir.join(MANIFEST_FILE);
        fs::write(&copy, MANIFEST).unwrap();
        let prepared = prepare_index(&dir, &copy).unwrap();
        assert_eq!(prepared.how, IndexHow::NotPublished);
        assert_eq!(prepared.index.games_by_steam_id(10).len(), 1);
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(names.iter().all(|n| !n.ends_with(".part")), "{names:?}");
        // The whole refresh serves from it too.
        let server = FakeServer::new(Err(NetError::Unreachable));
        let sources = SaveSources::new(HostOs::Windows);
        refresh_and_load(data.path(), &server, &sources, &log, day(0));
        assert_eq!(sources.guessed(Some("10")).rules.len(), 1);
    }

    /// Validators are of one copy: if another process replaced the copy (and its own
    /// validators were then overwritten by ours), the ETag would earn a 304 for a copy
    /// that is not the one it names. They are used only while the copy has the hash
    /// stored with them.
    #[test]
    fn validators_are_used_only_for_the_copy_they_were_stored_with() {
        let data = tempfile::tempdir().unwrap();
        let log = quiet_log(data.path());
        let server = FakeServer::new(Ok(MANIFEST.as_bytes()));
        let load = |at: Timestamp| {
            let sources = SaveSources::new(HostOs::Windows);
            let outcome = refresh_and_load(data.path(), &server, &sources, &log, at);
            (outcome, sources)
        };
        assert_eq!(load(day(0)).0, Refreshed::Downloaded);
        assert_eq!(load(day(1)).0, Refreshed::NotModified);
        assert_eq!(server.sent_etag.lock().unwrap().as_deref(), Some("\"v1\""));
        // Another process put another copy in place: the ETag is not offered for it, so
        // the server sends the file whole.
        let other = "Other:
  files:
    <base>/o: {}
  steam:
    id: 20
";
        fs::write(
            data.path().join("cache/ludusavi").join(MANIFEST_FILE),
            other,
        )
        .unwrap();
        let (outcome, sources) = load(day(2));
        assert_eq!(outcome, Refreshed::Downloaded);
        assert_eq!(*server.sent_etag.lock().unwrap(), None);
        assert_eq!(sources.guessed(Some("10")).rules.len(), 1);
        assert!(sources.guessed(Some("20")).is_empty());
    }

    /// A download that does not read must not cost the index of the copy that does.
    #[test]
    fn a_bad_download_leaves_the_index_of_the_old_copy() {
        let data = tempfile::tempdir().unwrap();
        let log = quiet_log(data.path());
        let good = FakeServer::new(Ok(MANIFEST.as_bytes()));
        refresh_and_load(
            data.path(),
            &good,
            &SaveSources::new(HostOs::Windows),
            &log,
            day(0),
        );
        let before = fs::read(data.path().join("cache/ludusavi").join(INDEX_FILE)).unwrap();
        let mut bad = FakeServer::new(Ok(b"- not: [a map"));
        bad.etag = "\"v2\"";
        refresh_and_load(
            data.path(),
            &bad,
            &SaveSources::new(HostOs::Windows),
            &log,
            day(2),
        );
        let after = fs::read(data.path().join("cache/ludusavi").join(INDEX_FILE)).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn without_any_copy_the_manifest_is_unavailable() {
        let data = tempfile::tempdir().unwrap();
        let log = quiet_log(data.path());
        let server = FakeServer::new(Err(NetError::Unreachable));
        let sources = SaveSources::new(HostOs::Windows);
        let outcome = refresh_and_load(data.path(), &server, &sources, &log, day(0));
        assert_eq!(outcome, Refreshed::Failed("net.unreachable"));
        assert_eq!(
            sources.manifest_state(),
            crate::save_sources::ManifestState::Unavailable
        );
    }

    #[test]
    fn old_drafts_go_and_nothing_else() {
        let data = tempfile::tempdir().unwrap();
        let dir = cache_dir(data.path()).unwrap();
        let old = std::time::SystemTime::now() - 2 * DRAFT_STALE_AFTER;
        for name in [
            "manifest.yaml.01936b3e-0000-7000-8000-000000000001.part",
            "index.bin.01936b3e-0000-7000-8000-000000000002.part",
        ] {
            fs::write(dir.join(name), "x").unwrap();
            File::options()
                .write(true)
                .open(dir.join(name))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        // A draft that is being written or waits for its rename (maybe another
        // process's) is left alone.
        fs::write(
            dir.join("index.bin.01936b3e-0000-7000-8000-000000000003.part"),
            "x",
        )
        .unwrap();
        fs::write(dir.join("manifest.yaml"), "keep").unwrap();
        fs::write(dir.join("notes.part"), "keep").unwrap();
        // Only the exact names of our drafts, even when old.
        fs::write(dir.join("index.bin.backup.part"), "keep").unwrap();
        File::options()
            .write(true)
            .open(dir.join("index.bin.backup.part"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        remove_old_drafts(data.path());
        assert!(dir.join("index.bin.backup.part").exists());
        assert!(
            !dir.join("manifest.yaml.01936b3e-0000-7000-8000-000000000001.part")
                .exists()
        );
        assert!(
            !dir.join("index.bin.01936b3e-0000-7000-8000-000000000002.part")
                .exists()
        );
        assert!(
            dir.join("index.bin.01936b3e-0000-7000-8000-000000000003.part")
                .exists()
        );
        assert!(dir.join("manifest.yaml").exists());
        assert!(dir.join("notes.part").exists());
    }
}
