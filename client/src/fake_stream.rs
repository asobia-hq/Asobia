//! The fake daemon's online trailer that downloads: a growing local HLS stream, as the real
//! daemon writes one (`crates/asobia-daemon/src/trailers/media.rs`), for the smoke test and
//! for development.
//!
//! The pieces come from a folder of a trailer cut like Steam's (`assets/trailers/stream`, made
//! by `scripts/make-trailers.ps1`: fragmented MP4, the video and a silent audio track apart,
//! one init piece each). From the first `game.trailer` on, one piece of each track is copied
//! into the stream's own folder every [`FakeStream::every`], and the playlists are written
//! again after each: the pieces so far and no `#EXT-X-ENDLIST`, which Qt's FFmpeg plays as a
//! live stream; the end once all are there. Like the daemon's views, the playlists list at
//! most [`LEAD`] pieces for [`HOLD`] after they were first handed out, so FFmpeg starts at
//! the first piece. Every file is written whole (a draft renamed over it, again while the
//! window's FFmpeg holds it open).
//!
//! `game.trailer` answers `pending` (with the progress) until [`READY_PIECES`] of each track
//! are there, then the stream's master playlist with `complete: false` and the whole
//! trailer's length (`length_ms`, as the daemon reads it from the source's playlists), and at
//! the end `complete: true` with playlists of the whole trailer of their own (`whole.m3u8`), as
//! the daemon hands out its entry's master after a view: the window moves over to them.
//!
//! Like the daemon of protocol 1.12 (`trailers/media/views.rs`): an ask with `from_ms` (the
//! viewer switching quality where the trailer is) makes the download copy the pieces from the
//! one that holds that time first, and is answered with playlists of their own that start
//! there (`from-<k>.m3u8`, `start_ms`); `release` stops the download unless another ask comes
//! within [`RELEASE_GRACE`], and the next ask starts it again. [`running_downloads`] counts the
//! downloads that run (the smoke test: none left over after quick switches).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asobia_rpc::methods::library::GameTrailerResult;

/// Pieces of each track there before the stream is handed out.
pub const READY_PIECES: usize = 2;

/// The most pieces the playlists list while they hold back.
pub const LEAD: usize = 3;

/// How long they hold back after the first hand-out.
pub const HOLD: Duration = Duration::from_millis(1500);

/// The time between two pieces of the fake download.
pub const EVERY: Duration = Duration::from_millis(400);

const MASTER: &str = "stream.m3u8";

/// The whole trailer's master playlist, written once every piece is there.
const WHOLE: &str = "whole.m3u8";

/// How long a download let go of (`release`) waits for another ask before it stops.
pub const RELEASE_GRACE: Duration = Duration::from_millis(1500);

/// The fake downloads running now, in this process.
static RUNNING: AtomicUsize = AtomicUsize::new(0);

/// How many fake downloads run now (in this process).
pub fn running_downloads() -> usize {
    RUNNING.load(Ordering::Acquire)
}

/// Counts a running download while it lives.
struct Running;

impl Running {
    fn new() -> Running {
        RUNNING.fetch_add(1, Ordering::AcqRel);
        Running
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::AcqRel);
    }
}

/// One track of the source: its letter (the file names' first letter) and its pieces.
struct Track {
    letter: char,
    target: u32,
    /// (duration as written, file name).
    pieces: Vec<(String, String)>,
}

#[derive(Default)]
struct State {
    started: Option<Instant>,
    /// When the stream was first handed out.
    handed_out: Option<Instant>,
    /// Which pieces are copied, per track.
    have: Vec<Vec<bool>>,
    /// Where a window wants to play from (seconds): copied from there first.
    from: Option<f64>,
    /// The views that start later (their first video piece), and when each was handed out.
    later: Vec<(usize, Instant)>,
    finished: bool,
    failed: bool,
    /// Each start of the download has its own number: a thread of an earlier one stops.
    generation: u64,
    /// When a window let the download go (`release`), until the next ask.
    released: Option<Instant>,
    /// The download stopped because it was let go: the next ask starts it again.
    stopped: bool,
}

impl State {
    /// The pieces of track `t` there in a row from piece `first` on.
    fn run_from(&self, t: usize, first: usize) -> usize {
        self.have
            .get(t)
            .and_then(|h| h.get(first..))
            .map_or(0, |rest| rest.iter().take_while(|x| **x).count())
    }
}

/// A growing online trailer; see the module docs.
pub struct FakeStream {
    source: PathBuf,
    dir: PathBuf,
    every: Duration,
    tracks: Vec<Track>,
    state: Mutex<State>,
}

impl FakeStream {
    /// The stream of the environment: the pieces from `stream` in `ASOBIA_FAKE_TRAILERS`,
    /// written to a folder of its own (one per fake daemon of this process) in
    /// `ASOBIA_FAKE_STREAM`, else in the temp folder. `None` when there are no pieces.
    pub fn from_env() -> Option<Arc<FakeStream>> {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let trailers = std::env::var_os("ASOBIA_FAKE_TRAILERS").filter(|f| !f.is_empty())?;
        let base = std::env::var_os("ASOBIA_FAKE_STREAM")
            .filter(|f| !f.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("asobia-fake-stream"));
        let n = MADE.fetch_add(1, Ordering::AcqRel);
        if n == 0 {
            clean_up(&base);
        }
        let dir = base.join(format!("{}-{n}", std::process::id()));
        FakeStream::new(&Path::new(&trailers).join("stream"), &dir, EVERY)
    }

    /// The pieces of `source` (FFmpeg's `video.m3u8` and `audio.m3u8` there name them),
    /// written to `dir` one each `every`.
    pub fn new(source: &Path, dir: &Path, every: Duration) -> Option<Arc<FakeStream>> {
        let tracks = ["video", "audio"]
            .iter()
            .filter_map(|name| read_track(&source.join(format!("{name}.m3u8"))))
            .collect::<Vec<_>>();
        if tracks.is_empty() || !dir.is_absolute() {
            return None;
        }
        Some(Arc::new(FakeStream {
            source: source.to_owned(),
            dir: dir.to_owned(),
            every,
            tracks,
            state: Mutex::new(State::default()),
        }))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// What `game.trailer` answers now; the first call starts the download.
    pub fn answer(self: &Arc<Self>) -> GameTrailerResult {
        self.answer_from(None)
    }

    /// The window follows this download no more (`release`): it stops unless another ask
    /// comes within [`RELEASE_GRACE`].
    pub fn release(&self) {
        let mut state = self.lock();
        if state.started.is_some() && !state.finished {
            state.released = Some(Instant::now());
        }
    }

    /// The first piece of each track for playing from `ms` on (all 0 for the start): the
    /// video's piece that holds that time, and the pieces of the others that hold its start.
    fn firsts(&self, ms: Option<u32>) -> Vec<usize> {
        let Some(at) = ms.filter(|&ms| ms > 0).map(|ms| f64::from(ms) / 1000.0) else {
            return vec![0; self.tracks.len()];
        };
        let start = self
            .tracks
            .first()
            .map_or(0.0, |v| v.start_of(v.piece_at(at)));
        self.tracks.iter().map(|t| t.piece_near(start)).collect()
    }

    /// [`FakeStream::answer`] for a window that wants to play from `from_ms` on (1.12).
    pub fn answer_from(self: &Arc<Self>, from_ms: Option<u32>) -> GameTrailerResult {
        let mut state = self.lock();
        if state.started.is_none() || (state.stopped && !state.finished) {
            *state = State {
                started: Some(Instant::now()),
                have: self
                    .tracks
                    .iter()
                    .map(|t| vec![false; t.pieces.len()])
                    .collect(),
                generation: state.generation + 1,
                ..State::default()
            };
            let (this, generation) = (Arc::clone(self), state.generation);
            if std::thread::Builder::new()
                .name("fake trailer download".into())
                .spawn(move || this.grow(generation))
                .is_err()
            {
                state.failed = true;
            }
        }
        state.released = None;
        if state.failed {
            return GameTrailerResult::default();
        }
        let total: usize = self.tracks.iter().map(|t| t.pieces.len()).sum();
        let have: usize = state.have.iter().flatten().filter(|x| **x).count();
        let progress = u8::try_from(have * 100 / total.max(1)).ok();
        if state.finished {
            return GameTrailerResult {
                trailer: Some(self.dir.join(WHOLE).to_string_lossy().into_owned()),
                complete: Some(true),
                ..GameTrailerResult::default()
            };
        }
        let first = self.firsts(from_ms);
        if first.iter().any(|&k| k > 0) {
            state.from = from_ms.map(|ms| f64::from(ms) / 1000.0);
        }
        let ready = self.tracks.iter().enumerate().all(|(t, track)| {
            let k = first.get(t).copied().unwrap_or(0);
            state.run_from(t, k) >= READY_PIECES.min(track.pieces.len().saturating_sub(k))
        });
        if !ready {
            return GameTrailerResult {
                trailer: None,
                pending: true,
                complete: None,
                progress,
                ..GameTrailerResult::default()
            };
        }
        let kv = first.first().copied().unwrap_or(0);
        let (path, start_ms) = if kv == 0 {
            state.handed_out.get_or_insert_with(Instant::now);
            (self.dir.join(MASTER), None)
        } else {
            if !state.later.iter().any(|(k, _)| *k == kv) {
                state.later.push((kv, Instant::now()));
                // Written now: the path handed out names files that are there.
                if self.write_later(&state, kv).is_err() {
                    return GameTrailerResult::default();
                }
            }
            let start = self
                .tracks
                .iter()
                .zip(&first)
                .map(|(t, &k)| t.start_of(k))
                .fold(f64::INFINITY, f64::min);
            let ms = (start * 1000.0).round().clamp(0.0, f64::from(u32::MAX)) as u32;
            (
                self.dir.join(later_master(kv)),
                Some(ms).filter(|&ms| ms > 0),
            )
        };
        GameTrailerResult {
            trailer: Some(path.to_string_lossy().into_owned()),
            pending: false,
            complete: Some(false),
            progress,
            length_ms: Some(self.length_ms()),
            start_ms,
            ..GameTrailerResult::default()
        }
    }

    /// The whole trailer's play time: its longest track's pieces added up.
    fn length_ms(&self) -> u32 {
        let seconds = self
            .tracks
            .iter()
            .map(|t| {
                t.pieces
                    .iter()
                    .filter_map(|(d, _)| d.parse::<f64>().ok())
                    .sum::<f64>()
            })
            .fold(0.0, f64::max);
        (seconds * 1000.0).round().clamp(0.0, f64::from(u32::MAX)) as u32
    }

    /// The fake download: the init pieces, then a piece of each track every `every`, in the
    /// order they play: from where a window wants to play first (`from`), then from the start.
    /// It stops when a later start replaced it, or when it was let go and nobody asked again.
    fn grow(&self, generation: u64) {
        let _running = Running::new();
        let fail = |this: &Self| {
            this.lock().failed = true;
            crate::log("fake trailer: the stream could not be written");
        };
        if std::fs::create_dir_all(&self.dir).is_err() {
            return fail(self);
        }
        // Playlists of an earlier run go first: only what this run writes is handed out.
        if let Ok(list) = std::fs::read_dir(&self.dir) {
            for item in list.flatten() {
                if item.file_name().to_string_lossy().ends_with(".m3u8") {
                    let _ = std::fs::remove_file(item.path());
                }
            }
        }
        for t in &self.tracks {
            if self.copy(&format!("{}-init.mp4", t.letter)).is_err() {
                return fail(self);
            }
        }
        loop {
            std::thread::sleep(self.every);
            let next: Vec<(usize, usize)> = {
                let state = self.lock();
                if state.generation != generation {
                    return;
                }
                if state
                    .released
                    .is_some_and(|at| at.elapsed() >= RELEASE_GRACE)
                {
                    drop(state);
                    self.lock().stopped = true;
                    crate::log("fake trailer: download stopped: let go");
                    return;
                }
                let first = self.firsts(state.from.map(|s| (s * 1000.0) as u32));
                self.tracks
                    .iter()
                    .enumerate()
                    .filter_map(|(t, track)| {
                        let have = state.have.get(t)?;
                        let k = first.get(t).copied().unwrap_or(0);
                        (k..track.pieces.len())
                            .chain(0..k)
                            .find(|&i| !have.get(i).copied().unwrap_or(true))
                            .map(|i| (t, i))
                    })
                    .collect()
            };
            if next.is_empty() {
                break;
            }
            for (t, i) in next {
                let Some((_, name)) = self.tracks.get(t).and_then(|tr| tr.pieces.get(i)) else {
                    continue;
                };
                if self.copy(name).is_err() {
                    return fail(self);
                }
                if let Some(there) = self.lock().have.get_mut(t).and_then(|h| h.get_mut(i)) {
                    *there = true;
                }
            }
            let ended = self.lock().have.iter().flatten().all(|x| *x);
            if self.write_playlists(ended).is_err()
                || (ended && self.write_whole_playlists().is_err())
            {
                return fail(self);
            }
            if ended {
                self.lock().finished = true;
                return;
            }
        }
    }

    /// The playlists of what is there, from the start and from each later start; while one
    /// holds back (after it was first handed out), at most [`LEAD`] pieces.
    fn write_playlists(&self, ended: bool) -> std::io::Result<()> {
        let state = self.lock();
        let held = state.handed_out.is_none_or(|at| at.elapsed() < HOLD) && !ended;
        for (t, track) in self.tracks.iter().enumerate() {
            let n = state.run_from(t, 0);
            let count = if held { n.min(LEAD) } else { n };
            write_whole(
                &self.dir.join(playlist(track.letter)),
                track_text(track, 0, count, ended).as_bytes(),
            )?;
        }
        let master = self.dir.join(MASTER);
        if !master.exists() {
            write_whole(&master, self.master_text(playlist).as_bytes())?;
        }
        for (kv, _) in &state.later {
            self.write_later(&state, *kv)?;
        }
        Ok(())
    }

    /// The playlists of a view that starts at the video's piece `kv`: the pieces there in a
    /// row from its first ones, at most [`LEAD`] while it holds back, with the end once it
    /// reaches the end of every track.
    fn write_later(&self, state: &State, kv: usize) -> std::io::Result<()> {
        let at = self.tracks.first().map_or(0.0, |v| v.start_of(kv));
        let first = self.firsts(Some((at * 1000.0).round() as u32 + 1));
        let held = state
            .later
            .iter()
            .find(|(k, _)| *k == kv)
            .is_none_or(|(_, made)| made.elapsed() < HOLD);
        let counts: Vec<usize> = (0..self.tracks.len())
            .map(|t| state.run_from(t, first.get(t).copied().unwrap_or(0)))
            .collect();
        let ended = self.tracks.iter().enumerate().all(|(t, tr)| {
            first.get(t).copied().unwrap_or(0) + counts.get(t).copied().unwrap_or(0)
                >= tr.pieces.len()
        });
        for (t, track) in self.tracks.iter().enumerate() {
            let n = counts.get(t).copied().unwrap_or(0);
            let count = if held && !ended { n.min(LEAD) } else { n };
            write_whole(
                &self.dir.join(later_playlist(kv, track.letter)),
                track_text(track, first.get(t).copied().unwrap_or(0), count, ended).as_bytes(),
            )?;
        }
        let master = self.dir.join(later_master(kv));
        if !master.exists() {
            write_whole(
                &master,
                self.master_text_of(&|l| later_playlist(kv, l)).as_bytes(),
            )?;
        }
        Ok(())
    }

    /// The whole trailer's own playlists, every piece and the end, once all are there.
    fn write_whole_playlists(&self) -> std::io::Result<()> {
        for t in &self.tracks {
            write_whole(
                &self.dir.join(whole_playlist(t.letter)),
                track_text(t, 0, t.pieces.len(), true).as_bytes(),
            )?;
        }
        write_whole(
            &self.dir.join(WHOLE),
            self.master_text(whole_playlist).as_bytes(),
        )
    }

    /// A master playlist naming the tracks' playlists by `name`.
    fn master_text(&self, name: fn(char) -> String) -> String {
        self.master_text_of(&name)
    }

    fn master_text_of(&self, name: &dyn Fn(char) -> String) -> String {
        let audio = self.tracks.iter().any(|t| t.letter == 'a');
        let mut text = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n");
        if audio {
            text.push_str(&format!(
                "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Default\",AUTOSELECT=YES,DEFAULT=YES,URI=\"{}\"\n",
                name('a')
            ));
        }
        text.push_str("#EXT-X-STREAM-INF:BANDWIDTH=200000,RESOLUTION=640x360");
        if audio {
            text.push_str(",AUDIO=\"audio\"");
        }
        text.push_str(&format!("\n{}\n", name('v')));
        text
    }

    fn copy(&self, name: &str) -> std::io::Result<()> {
        let bytes = std::fs::read(self.source.join(name))?;
        write_whole(&self.dir.join(name), &bytes)
    }
}

/// Folders earlier runs left in `base` (`<pid>-<n>`, a stream each), once
/// nothing wrote to them for [`STALE`]: a run still going writes its stream
/// within seconds (red team M7). Only names of that shape are touched.
fn clean_up(base: &Path) {
    clean_up_older_than(base, STALE);
}

fn clean_up_older_than(base: &Path, age: Duration) {
    let Ok(list) = std::fs::read_dir(base) else {
        return;
    };
    let ours = format!("{}-", std::process::id());
    for item in list.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        let shaped = name
            .split_once('-')
            .is_some_and(|(pid, n)| is_number(pid) && is_number(n));
        let stale = item
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|old| old >= age));
        if shaped && !name.starts_with(&ours) && stale {
            let _ = std::fs::remove_dir_all(item.path());
        }
    }
}

/// How old a stream folder of another run must be before it goes.
const STALE: Duration = Duration::from_secs(3600);

fn is_number(s: &str) -> bool {
    !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit())
}

fn playlist(letter: char) -> String {
    format!("stream-{letter}.m3u8")
}

fn whole_playlist(letter: char) -> String {
    format!("whole-{letter}.m3u8")
}

/// The master of a view that starts at the video's piece `kv`.
fn later_master(kv: usize) -> String {
    format!("from-{kv}.m3u8")
}

fn later_playlist(kv: usize, letter: char) -> String {
    format!("from-{kv}-{letter}.m3u8")
}

impl Track {
    /// Where piece `k` starts, in seconds.
    fn start_of(&self, k: usize) -> f64 {
        self.pieces
            .iter()
            .take(k)
            .filter_map(|(d, _)| d.parse::<f64>().ok())
            .sum()
    }

    /// The piece whose start is nearest to `at` seconds (the tracks are cut at about the
    /// same times, not exactly).
    fn piece_near(&self, at: f64) -> usize {
        let k = self.piece_at(at);
        let next = (k + 1).min(self.pieces.len().saturating_sub(1));
        if (self.start_of(next) - at).abs() < (at - self.start_of(k)).abs() {
            next
        } else {
            k
        }
    }

    /// The piece that plays at `at` seconds (the last one at or past the end).
    fn piece_at(&self, at: f64) -> usize {
        let mut start = 0.0;
        for (i, (d, _)) in self.pieces.iter().enumerate() {
            start += d.parse::<f64>().unwrap_or(0.0);
            if at < start {
                return i;
            }
        }
        self.pieces.len().saturating_sub(1)
    }
}

/// A track's playlist of `count` pieces from piece `first` on (numbered from there);
/// `ended`: with its end (then a VOD).
fn track_text(t: &Track, first: usize, count: usize, ended: bool) -> String {
    let mut text = format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n{}#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-TARGETDURATION:{}\n\
         #EXT-X-MEDIA-SEQUENCE:{first}\n#EXT-X-MAP:URI=\"{}-init.mp4\"\n",
        if ended {
            "#EXT-X-PLAYLIST-TYPE:VOD\n"
        } else {
            ""
        },
        t.target,
        t.letter
    );
    for (d, name) in t.pieces.iter().skip(first).take(count) {
        text.push_str(&format!("#EXTINF:{d},\n{name}\n"));
    }
    if ended {
        text.push_str("#EXT-X-ENDLIST\n");
    }
    text
}

/// A track of FFmpeg's playlist: its pieces named `<letter>-NNNNN.mp4` and their durations.
fn read_track(path: &Path) -> Option<Track> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut target = 1;
    let mut duration: Option<String> = None;
    let mut pieces = Vec::new();
    let mut letter = None;
    for line in text.lines().map(str::trim) {
        if let Some(t) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            target = t.parse().ok()?;
        } else if let Some(d) = line.strip_prefix("#EXTINF:") {
            duration = Some(d.trim_end_matches(',').to_owned());
        } else if !line.starts_with('#') && !line.is_empty() {
            let plain = line.len() == 11
                && line.ends_with(".mp4")
                && line.chars().nth(1) == Some('-')
                && line.chars().take(1).all(|c| c == 'v' || c == 'a');
            if !plain {
                return None;
            }
            letter = line.chars().next();
            pieces.push((duration.take()?, line.to_owned()));
        }
    }
    Some(Track {
        letter: letter?,
        target,
        pieces,
    })
}

/// Writes a file whole: a draft renamed over it, tried again for a moment while the window's
/// FFmpeg reads it (Windows refuses a rename over an open file).
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut draft = path.as_os_str().to_owned();
    draft.push(".draft");
    let draft = PathBuf::from(draft);
    std::fs::write(&draft, bytes)?;
    let started = Instant::now();
    loop {
        match std::fs::rename(&draft, path) {
            Ok(()) => return Ok(()),
            Err(e) if started.elapsed() > Duration::from_millis(500) => {
                let _ = std::fs::remove_file(&draft);
                return Err(e);
            }
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

/// A folder of a test's own in the temp folder, removed with everything in it when dropped.
#[cfg(test)]
pub struct TestDir(PathBuf);

#[cfg(test)]
impl TestDir {
    pub fn new(name: &str) -> TestDir {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let n = MADE.fetch_add(1, Ordering::AcqRel);
        let dir =
            std::env::temp_dir().join(format!("asobia-ui-test-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("test folder: {e}"));
        TestDir(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn source() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/trailers/stream")
    }

    fn pieces(text: &str) -> usize {
        text.lines().filter(|l| !l.starts_with('#')).count()
    }

    #[test]
    fn stream_folders_of_earlier_runs_go_and_others_stay() {
        let base = TestDir::new("stream-clean");
        let ours = format!("{}-0", std::process::id());
        for name in ["1-0", "2-7", &ours, "notes", "3-x"] {
            std::fs::create_dir_all(base.path().join(name)).unwrap();
        }
        // Fresh: kept by the real age.
        clean_up(base.path());
        assert!(base.path().join("1-0").exists());
        // Old enough (any age counts here): another run's go, ours and other names stay.
        clean_up_older_than(base.path(), Duration::ZERO);
        assert!(!base.path().join("1-0").exists() && !base.path().join("2-7").exists());
        for kept in [ours.as_str(), "notes", "3-x"] {
            assert!(base.path().join(kept).exists(), "{kept}");
        }
    }

    #[test]
    fn the_stream_grows_holds_back_and_ends() {
        let dir = crate::fake_stream::TestDir::new("stream");
        let stream = FakeStream::new(&source(), dir.path(), Duration::from_millis(100)).unwrap();
        let first = stream.answer();
        assert!(first.pending && first.trailer.is_none(), "{first:?}");
        let deadline = Instant::now() + Duration::from_secs(10);
        let partial = loop {
            let answer = stream.answer();
            if answer.trailer.is_some() || Instant::now() > deadline {
                break answer;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(partial.complete, Some(false), "{partial:?}");
        assert!(partial.progress.is_some_and(|p| p < 100));
        // The whole trailer's length comes with the growing file: its longest track's pieces
        // added up.
        let seconds = ["video", "audio"]
            .iter()
            .map(|t| {
                let track = read_track(&source().join(format!("{t}.m3u8"))).unwrap();
                track
                    .pieces
                    .iter()
                    .map(|(d, _)| d.parse::<f64>().unwrap())
                    .sum::<f64>()
            })
            .fold(0.0, f64::max);
        assert!(
            partial
                .length_ms
                .is_some_and(|ms| (f64::from(ms) - seconds * 1000.0).abs() <= 1.0),
            "{partial:?} against {seconds} s"
        );
        let video = std::fs::read_to_string(dir.path().join(playlist('v'))).unwrap();
        assert!(!video.contains("ENDLIST"), "{video}");
        // Handed out: at most LEAD pieces for a while, whatever arrives.
        std::thread::sleep(Duration::from_millis(200));
        let held = std::fs::read_to_string(dir.path().join(playlist('v'))).unwrap();
        assert!(pieces(&held) <= LEAD, "{held}");
        let done = loop {
            let answer = stream.answer();
            if answer.complete == Some(true) || Instant::now() > deadline {
                break answer;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(done.complete, Some(true));
        assert_eq!(done.length_ms, None);
        let video = std::fs::read_to_string(dir.path().join(playlist('v'))).unwrap();
        assert!(
            video.ends_with("#EXT-X-ENDLIST\n") && pieces(&video) == 8,
            "{video}"
        );
        // The whole trailer has playlists of its own, as the daemon's entry after a view.
        let whole = done.trailer.unwrap();
        assert!(whole.ends_with(WHOLE), "{whole}");
        let whole_video = std::fs::read_to_string(dir.path().join(whole_playlist('v'))).unwrap();
        assert!(
            whole_video.contains("PLAYLIST-TYPE:VOD") && pieces(&whole_video) == 8,
            "{whole_video}"
        );
        // Only plain names of its own folder.
        for name in [
            MASTER.to_owned(),
            playlist('v'),
            playlist('a'),
            WHOLE.to_owned(),
            whole_playlist('v'),
            whole_playlist('a'),
        ] {
            let text = std::fs::read_to_string(dir.path().join(&name)).unwrap();
            for line in text.lines().filter(|l| !l.starts_with('#')) {
                assert!(dir.path().join(line).is_file(), "{name}: {line}");
            }
        }
    }

    /// Asked to play from 4 s on (1.12): the pieces from there come first, the answer is a
    /// stream of its own that starts there and says so, and a release stops the download.
    #[test]
    fn a_stream_asked_from_later_starts_there_and_a_release_stops_it() {
        let dir = crate::fake_stream::TestDir::new("stream-from");
        let stream = FakeStream::new(&source(), dir.path(), Duration::from_millis(400)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let later = loop {
            let answer = stream.answer_from(Some(4_200));
            if answer.trailer.is_some() || Instant::now() > deadline {
                break answer;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let path = later.trailer.clone().unwrap_or_default();
        assert!(path.ends_with(&later_master(4)), "{later:?}");
        assert!(
            later
                .start_ms
                .is_some_and(|ms| (3_990..=4_020).contains(&ms)),
            "{later:?}"
        );
        // Before the pieces of the start were all there.
        assert!(later.progress.is_some_and(|p| p < 60), "{later:?}");
        let video = std::fs::read_to_string(dir.path().join(later_playlist(4, 'v'))).unwrap();
        assert!(
            video.contains("#EXT-X-MEDIA-SEQUENCE:4\n") && !video.contains("v-00001.mp4"),
            "{video}"
        );
        // Let go: the download stops after its grace, and the next ask starts it again.
        stream.release();
        let stopped = Instant::now() + RELEASE_GRACE + Duration::from_secs(5);
        while !stream.lock().stopped && !stream.lock().finished && Instant::now() < stopped {
            std::thread::sleep(Duration::from_millis(20));
        }
        let state = stream.lock();
        assert!(
            state.stopped && !state.finished,
            "it stopped before the end"
        );
    }
}
