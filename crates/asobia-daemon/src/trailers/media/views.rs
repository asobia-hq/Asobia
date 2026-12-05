//! A download of this run and its views: the playlists of the pieces so far
//! that the answers hand out while it runs (see the parent module's docs,
//! "Playing while it downloads").
//!
//! Two locks: `state` for the bookkeeping (what is there, which views exist
//! and what each lists), held only for moments; `writing` for the files,
//! held while a playlist is written. A rewrite may wait up to its patience
//! for the window to let go of the file (Windows refuses a rename over an
//! open file), and that wait never holds `state`: the download thread marks
//! its pieces and the answers read the progress meanwhile (red team M1).
//!
//! **Playing from a later place** (1.12, `game.trailer`'s `from_ms`: the
//! viewer switching to another quality where the trailer is). A view may
//! start at a later piece than the first: the piece of the video that holds
//! the time asked, and the other tracks' pieces that hold that piece's start.
//! Its playlists number their pieces from there (`#EXT-X-MEDIA-SEQUENCE`),
//! and the download fetches from there first (then what comes before), so the
//! new quality can play where the old one is long before the whole file is
//! there. A player counts the position of such a view from its start; the
//! answer says where that is (`start_ms`).

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use asobia_platform::plain_dir::PlainDir;

use super::super::hls;
use super::{
    MAX_VIEWS, MediaError, READY_AHEAD_S, REWRITE_PATIENCE, VIEW_LEAD, VIEW_REFRESH, write_whole,
};

/// What a download's playlists say, once its source's playlists were read:
/// everything a view needs.
#[derive(Debug, Clone)]
pub(super) struct Shape {
    pub(super) bandwidth: u64,
    pub(super) resolution: Option<(u32, u32)>,
    pub(super) codecs: Option<String>,
    /// Video first, then the audio when it is separate.
    pub(super) tracks: Vec<TrackShape>,
}

#[derive(Debug, Clone)]
pub(super) struct TrackShape {
    pub(super) letter: char,
    pub(super) target_duration: u32,
    pub(super) has_init: bool,
    /// Every piece's duration, as written.
    pub(super) durations: Vec<String>,
    /// The same in seconds.
    pub(super) seconds: Vec<f64>,
}

impl TrackShape {
    pub(super) fn seconds_of(&self, pieces: usize) -> f64 {
        self.seconds.iter().take(pieces).sum()
    }
    pub(super) fn total(&self) -> f64 {
        self.seconds.iter().sum()
    }
    /// The piece whose start is nearest to `at` seconds (tracks are cut at about the same
    /// times, not exactly: an audio piece of 3.008 s against a video piece of 3 s).
    pub(super) fn piece_near(&self, at: f64) -> usize {
        let k = self.piece_at(at);
        let next = (k + 1).min(self.seconds.len().saturating_sub(1));
        if (self.seconds_of(next) - at).abs() < (at - self.seconds_of(k)).abs() {
            next
        } else {
            k
        }
    }
    /// The piece that plays at `at` seconds (the last one at or past the end).
    pub(super) fn piece_at(&self, at: f64) -> usize {
        let mut start = 0.0;
        for (i, s) in self.seconds.iter().enumerate() {
            if at < start + s {
                return i;
            }
            start += s;
        }
        self.seconds.len().saturating_sub(1)
    }
}

/// The first piece of each track for playing from `from` seconds on (`None`, or not past the
/// start: every track from its first piece): the video's piece that holds that time, and the
/// other tracks' pieces that start nearest to that one's start, so a view starts its tracks
/// together.
pub(super) fn firsts(shape: &Shape, from: Option<f64>) -> Vec<usize> {
    let Some(from) = from.filter(|f| *f > 0.0) else {
        return vec![0; shape.tracks.len()];
    };
    let start = shape
        .tracks
        .first()
        .map_or(0.0, |video| video.seconds_of(video.piece_at(from)));
    shape.tracks.iter().map(|t| t.piece_near(start)).collect()
}

/// Where a view that starts at `first` starts on the trailer's timeline, in seconds: the
/// earliest of its tracks' first pieces (a player counts its position from there).
pub(super) fn start_of(shape: &Shape, first: &[usize]) -> f64 {
    let start = shape
        .tracks
        .iter()
        .zip(first)
        .map(|(t, &k)| t.seconds_of(k))
        .fold(f64::INFINITY, f64::min);
    if start.is_finite() { start } else { 0.0 }
}

/// One view: playlists of a download in progress, handed out by one answer.
#[derive(Debug, Clone)]
struct View {
    n: u32,
    made: Instant,
    /// Its first piece per track: all 0, or where a window wanted to play from.
    first: Vec<usize>,
    /// Pieces per track from `first` as last written (none yet: `None`).
    listed: Option<Vec<usize>>,
    ended: bool,
    /// When it was last written.
    written: Instant,
}

#[derive(Debug, Default)]
pub(super) struct LiveState {
    pub(super) shape: Option<Shape>,
    /// The init pieces are there.
    pub(super) init_done: bool,
    /// Which pieces are there, per track. They come in the order they play: from the start,
    /// or first from where a window wants to play (`from`), then what comes before.
    pub(super) have: Vec<Vec<bool>>,
    /// Where a window wants to play from, in seconds (`game.trailer`'s `from_ms`): the
    /// download fetches from there first. `None`: from the start.
    pub(super) from: Option<f64>,
    views: Vec<View>,
    next_view: u32,
    /// The download ended (completed or failed): views get their end.
    pub(super) ended: bool,
    /// How long a new view holds back.
    hold: Duration,
    /// The window's asks for this download: when the current run of them began and when
    /// the last came (`Live::asked`, `Live::abandoned`). `None`: none yet.
    asks: Option<(Instant, Instant)>,
    /// When a window said it follows this download no more (`game.trailer`'s `release`).
    released: Option<Instant>,
}

/// A download of this run, shared by its thread and the answers.
pub(super) struct Live {
    pub(super) dir: PathBuf,
    /// The entry folder, open: every file of the download is made and renamed relative to
    /// this handle, so a swap of the folder's path for a link changes nothing.
    pub(super) folder: PlainDir,
    state: Mutex<LiveState>,
    writing: Mutex<()>,
}

/// One rewrite: which view, what it lists, with its end or not.
struct Write {
    index: usize,
    n: u32,
    first: Vec<usize>,
    listing: Vec<usize>,
    ended: bool,
}

impl Live {
    /// A new download, started because a window asked for it now.
    pub(super) fn new(dir: PathBuf, folder: PlainDir, hold: Duration) -> Live {
        let now = Instant::now();
        Live {
            dir,
            folder,
            state: Mutex::new(LiveState {
                hold,
                asks: Some((now, now)),
                ..LiveState::default()
            }),
            writing: Mutex::new(()),
        }
    }

    /// A window asked how this download stands at `now`. Asks closer together than
    /// `gap` are one run of them (one page following it); a later one starts a new run.
    pub(super) fn asked(&self, now: Instant, gap: Duration) {
        let mut state = self.lock();
        state.asks = Some(match state.asks {
            Some((first, last)) if now.saturating_duration_since(last) < gap => (first, now),
            _ => (now, now),
        });
    }

    /// A window follows this download no more (it switched to another quality, or left the
    /// trailer). Unless another ask comes after it, the download stops (`abandoned`).
    pub(super) fn release(&self, now: Instant) {
        self.lock().released = Some(now);
    }

    /// Nobody wants this download any more: no ask for `gap`, and the asks stopped
    /// before `follow_limit` into their run, so the page that asked was closed. (A window
    /// stops asking on its own after it followed a download for a while, `TRAILER_WAIT`
    /// in the window's code; a run that long may still be playing, so it is never taken as
    /// gone.) Or a window let it go (`release`) and no ask came for `grace` after that (another
    /// window, or another part of the same one, may follow the same download).
    pub(super) fn abandoned(
        &self,
        now: Instant,
        gap: Duration,
        follow_limit: Duration,
        grace: Duration,
    ) -> bool {
        let state = self.lock();
        let Some((first, last)) = state.asks else {
            return false;
        };
        let let_go = state.released.is_some_and(|released| {
            released >= last && now.saturating_duration_since(released) >= grace
        });
        let_go
            || (now.saturating_duration_since(last) >= gap
                && last.saturating_duration_since(first) < follow_limit)
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, LiveState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn lock_writing(&self) -> MutexGuard<'_, ()> {
        self.writing.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Views were handed out: someone may be playing this folder.
    pub(super) fn handed_out(&self) -> bool {
        !self.lock().views.is_empty()
    }

    /// A finished download with one view whose end never lands (tests of the cache's
    /// patience for it).
    #[cfg(test)]
    pub(super) fn stuck_view_for_test(&self) {
        let now = Instant::now();
        let mut state = self.lock();
        state.ended = true;
        state.views.push(View {
            n: 0,
            made: now,
            first: Vec::new(),
            listed: Some(Vec::new()),
            ended: false,
            written: now,
        });
    }

    /// Every view has its end written (or the download has not ended).
    pub(super) fn settled(&self) -> bool {
        let state = self.lock();
        !state.ended || state.views.iter().all(|v| v.ended)
    }

    /// Writes what changed in each view. A playlist the window holds open
    /// may refuse its rewrite: that view is written again next time.
    pub(super) fn refresh(&self, now: Instant, patience: Duration) {
        let _writing = self.lock_writing();
        let (shape, writes) = {
            let state = self.lock();
            let Some(shape) = state.shape.clone() else {
                return;
            };
            (shape, state.due_writes(now))
        };
        let landed: Vec<(Write, bool)> = writes
            .into_iter()
            .map(|w| {
                let ok = write_view(
                    &self.folder,
                    &shape,
                    w.n,
                    &w.first,
                    &w.listing,
                    w.ended,
                    patience,
                )
                .is_ok();
                (w, ok)
            })
            .collect();
        let mut state = self.lock();
        for (w, ok) in landed {
            if let (true, Some(view)) = (ok, state.views.get_mut(w.index)) {
                view.listed = Some(w.listing);
                view.ended = w.ended;
                view.written = now;
            }
        }
    }

    /// The view an answer hands out, and where it starts on the trailer's timeline (in
    /// seconds): the newest of the same start while it still holds back (any window may open
    /// it), else a new one; `None` when there is not enough to play yet. With `playing`,
    /// never a new one: the asker plays a view already (each view costs a rewrite per
    /// piece). `from` (seconds): the asker wants to play from there; the view starts at the
    /// piece that holds it, and the download fetches from there first.
    pub(super) fn view_for_answer(
        &self,
        now: Instant,
        playing: bool,
        from: Option<f64>,
    ) -> Option<(u32, f64)> {
        let _writing = self.lock_writing();
        let (shape, mut view, ended) = {
            let mut state = self.lock();
            if from.is_some() {
                state.from = from;
            }
            let shape = state.shape.clone()?;
            let first = firsts(&shape, from);
            let same = state
                .views
                .iter()
                .rev()
                .find(|v| v.first == first && v.listed.is_some())
                .map(|v| (v.n, v.made));
            if let Some((n, made)) = same
                && (playing || now.saturating_duration_since(made) < state.hold)
            {
                return Some((n, start_of(&shape, &first)));
            }
            if state.next_view >= MAX_VIEWS {
                // No more views: the newest, wherever it starts (the answer says where).
                return state
                    .views
                    .iter()
                    .rev()
                    .find(|v| v.listed.is_some())
                    .map(|v| (v.n, start_of(&shape, &v.first)));
            }
            if playing || !state.playable_from(&first) {
                return None;
            }
            let n = state.next_view;
            state.next_view += 1;
            let view = View {
                n,
                made: now,
                first,
                listed: None,
                ended: false,
                written: now,
            };
            (shape, view, state.ended)
        };
        let (listing, ended) = {
            let state = self.lock();
            let listing = state.listing(&view, now);
            let ended = ended || state.reaches_end(&view.first, &listing);
            (listing, ended)
        };
        write_view(
            &self.folder,
            &shape,
            view.n,
            &view.first,
            &listing,
            ended,
            REWRITE_PATIENCE,
        )
        .ok()?;
        let start = start_of(&shape, &view.first);
        view.listed = Some(listing);
        view.ended = ended;
        let n = view.n;
        self.lock().views.push(view);
        Some((n, start))
    }
}

impl LiveState {
    /// The whole trailer's play time in seconds (its longest track), once its playlists were
    /// read: a view, without its end, does not say it.
    pub(super) fn length(&self) -> Option<f64> {
        let shape = self.shape.as_ref()?;
        let length = shape
            .tracks
            .iter()
            .map(TrackShape::total)
            .fold(0.0, f64::max);
        (length > 0.0).then_some(length)
    }

    /// How much of the trailer's play time is there (0 to 1), wherever the pieces are.
    pub(super) fn progress(&self) -> Option<f32> {
        let shape = self.shape.as_ref()?;
        let total: f64 = shape.tracks.iter().map(TrackShape::total).sum();
        let have: f64 = shape
            .tracks
            .iter()
            .zip(&self.have)
            .map(|(t, have)| {
                t.seconds
                    .iter()
                    .zip(have)
                    .filter(|(_, there)| **there)
                    .map(|(s, _)| s)
                    .sum::<f64>()
            })
            .sum();
        (total > 0.0).then(|| (have / total).clamp(0.0, 1.0) as f32)
    }

    /// The pieces of track `t` there in a row from piece `first` on.
    fn run_from(&self, t: usize, first: usize) -> usize {
        self.have
            .get(t)
            .and_then(|have| have.get(first..))
            .map_or(0, |rest| rest.iter().take_while(|there| **there).count())
    }

    /// Enough of every track from `first` on to start: [`READY_AHEAD_S`], or all the rest.
    fn playable_from(&self, first: &[usize]) -> bool {
        let Some(shape) = self.shape.as_ref() else {
            return false;
        };
        self.init_done
            && shape.tracks.iter().enumerate().all(|(t, track)| {
                let k = first.get(t).copied().unwrap_or(0);
                let run = self.run_from(t, k);
                let seconds: f64 = track.seconds.iter().skip(k).take(run).sum();
                run > 0 && (k + run == track.seconds.len() || seconds >= READY_AHEAD_S)
            })
    }

    /// A view that starts at `first` and lists `listing` reaches the end of every track.
    fn reaches_end(&self, first: &[usize], listing: &[usize]) -> bool {
        let Some(shape) = self.shape.as_ref() else {
            return false;
        };
        shape.tracks.iter().enumerate().all(|(t, track)| {
            first.get(t).copied().unwrap_or(0) + listing.get(t).copied().unwrap_or(0)
                >= track.seconds.len()
        })
    }

    /// The pieces per track a view lists now, from its first ones.
    fn listing(&self, view: &View, now: Instant) -> Vec<usize> {
        let held = now.saturating_duration_since(view.made) < self.hold;
        (0..self.have.len())
            .map(|t| {
                let n = self.run_from(t, view.first.get(t).copied().unwrap_or(0));
                if held && !self.ended {
                    n.min(VIEW_LEAD)
                } else {
                    n
                }
            })
            .collect()
    }

    /// The views to write now: those whose listing or end changed. A view
    /// well ahead of its start is written at most every [`VIEW_REFRESH`]
    /// (each write is a new file, and every view would be written for every
    /// piece), but not before its first full listing after the hold. A view that lists the
    /// last pieces of every track gets its end then (a download that started further on may
    /// still be fetching what comes before its start).
    fn due_writes(&self, now: Instant) -> Vec<Write> {
        let mut out = Vec::new();
        for (index, view) in self.views.iter().enumerate() {
            let listing = self.listing(view, now);
            let ended = self.ended || self.reaches_end(&view.first, &listing);
            if view.listed.as_ref() == Some(&listing) && view.ended == ended {
                continue;
            }
            let early = view.written.saturating_duration_since(view.made) < self.hold
                || view
                    .listed
                    .as_ref()
                    .is_none_or(|l| l.iter().any(|&n| n < VIEW_LEAD));
            let due = now.saturating_duration_since(view.written) >= VIEW_REFRESH;
            if ended || early || due {
                out.push(Write {
                    index,
                    n: view.n,
                    first: view.first.clone(),
                    listing,
                    ended,
                });
            }
        }
        out
    }
}

/// The next piece to fetch, `(track, index)`, `None` when all are there: the pieces in the
/// order they play, always the track that is behind in time (video first when even); from
/// where a window wants to play (`from`) to the end first, then from the start.
pub(super) fn next_piece(
    shape: &Shape,
    have: &[Vec<bool>],
    from: Option<f64>,
) -> Option<(usize, usize)> {
    let first = firsts(shape, from);
    shape
        .tracks
        .iter()
        .enumerate()
        .filter_map(|(t, track)| {
            let have = have.get(t)?;
            let k = first.get(t).copied().unwrap_or(0);
            let missing = |range: std::ops::Range<usize>| {
                range
                    .into_iter()
                    .find(|&i| !have.get(i).copied().unwrap_or(true))
            };
            match missing(k..track.seconds.len()) {
                Some(i) => Some((false, track.seconds_of(i), t, i)),
                None => missing(0..k).map(|i| (true, track.seconds_of(i), t, i)),
            }
        })
        .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)))
        .map(|(_, _, t, i)| (t, i))
}

/// A view's playlists: its media playlists first, then its master, so a
/// master that exists names playlists that exist. `ended`: the download is
/// over (complete, or failed: then the view ends where the pieces end, and
/// a window playing it reaches its end instead of waiting), or the view reaches the end of
/// every track. `first`: each track's first piece in the view.
fn write_view(
    dir: &PlainDir,
    shape: &Shape,
    n: u32,
    first: &[usize],
    listing: &[usize],
    ended: bool,
    patience: Duration,
) -> Result<(), MediaError> {
    for (i, (t, &count)) in shape.tracks.iter().zip(listing).enumerate() {
        let k = first.get(i).copied().unwrap_or(0).min(t.durations.len());
        let rest = t.durations.get(k..).unwrap_or_default();
        let listed = rest.get(..count).unwrap_or(rest);
        let text =
            hls::render_media_from(t.letter, t.target_duration, t.has_init, k, listed, ended);
        write_whole(
            dir,
            &hls::playlist_name(t.letter, Some(n)),
            text.as_bytes(),
            patience,
        )?;
    }
    let master = hls::view_master_name(n);
    if dir.open_file(&master).is_err() {
        let text = hls::render_master(
            shape.bandwidth,
            shape.resolution,
            shape.codecs.as_deref(),
            shape.tracks.len() > 1,
            Some(n),
        );
        write_whole(dir, &master, text.as_bytes(), patience)?;
    }
    Ok(())
}
