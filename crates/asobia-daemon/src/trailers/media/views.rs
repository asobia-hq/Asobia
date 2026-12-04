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
}

/// One view: playlists of a download in progress, handed out by one answer.
#[derive(Debug, Clone)]
struct View {
    n: u32,
    made: Instant,
    /// Pieces per track as last written (none yet: `None`).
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
    /// Pieces there, per track.
    pub(super) done: Vec<usize>,
    views: Vec<View>,
    next_view: u32,
    /// The download ended (completed or failed): views get their end.
    pub(super) ended: bool,
    /// How long a new view holds back.
    hold: Duration,
    /// The window's asks for this download: when the current run of them began and when
    /// the last came (`Live::asked`, `Live::abandoned`). `None`: none yet.
    asks: Option<(Instant, Instant)>,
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

    /// Nobody wants this download any more: no ask for `gap`, and the asks stopped
    /// before `follow_limit` into their run, so the page that asked was closed. (A window
    /// stops asking on its own after it followed a download for a while, `TRAILER_WAIT`
    /// in the window's code; a run that long may still be playing, so it is never taken as
    /// gone.)
    pub(super) fn abandoned(&self, now: Instant, gap: Duration, follow_limit: Duration) -> bool {
        match self.lock().asks {
            Some((first, last)) => {
                now.saturating_duration_since(last) >= gap
                    && last.saturating_duration_since(first) < follow_limit
            }
            None => false,
        }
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
                let ok =
                    write_view(&self.folder, &shape, w.n, &w.listing, w.ended, patience).is_ok();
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

    /// The view an answer hands out: the newest while it still holds back
    /// (any window may open it), else a new one; `None` when there is not
    /// enough to play yet. With `playing`, never a new one: the asker plays
    /// a view already (each view costs a rewrite per piece).
    pub(super) fn view_for_answer(&self, now: Instant, playing: bool) -> Option<u32> {
        let _writing = self.lock_writing();
        let (shape, mut view, ended) = {
            let mut state = self.lock();
            if !state.playable() {
                return None;
            }
            if let Some(last) = state.views.last()
                && last.listed.is_some()
                && (playing
                    || now.saturating_duration_since(last.made) < state.hold
                    || state.next_view >= MAX_VIEWS)
            {
                return Some(last.n);
            }
            if playing {
                return None;
            }
            let n = state.next_view;
            state.next_view += 1;
            let view = View {
                n,
                made: now,
                listed: None,
                ended: false,
                written: now,
            };
            (state.shape.clone()?, view, state.ended)
        };
        let listing = self.lock().listing(&view, now);
        write_view(
            &self.folder,
            &shape,
            view.n,
            &listing,
            ended,
            REWRITE_PATIENCE,
        )
        .ok()?;
        view.listed = Some(listing);
        view.ended = ended;
        let n = view.n;
        self.lock().views.push(view);
        Some(n)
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

    pub(super) fn progress(&self) -> Option<f32> {
        let shape = self.shape.as_ref()?;
        let total: f64 = shape.tracks.iter().map(TrackShape::total).sum();
        let have: f64 = shape
            .tracks
            .iter()
            .zip(&self.done)
            .map(|(t, &n)| t.seconds_of(n))
            .sum();
        (total > 0.0).then(|| (have / total).clamp(0.0, 1.0) as f32)
    }

    /// Enough of every track to start: [`READY_AHEAD_S`], or all of it.
    fn playable(&self) -> bool {
        let Some(shape) = self.shape.as_ref() else {
            return false;
        };
        self.init_done
            && shape
                .tracks
                .iter()
                .zip(&self.done)
                .all(|(t, &n)| n > 0 && (n == t.seconds.len() || t.seconds_of(n) >= READY_AHEAD_S))
    }

    /// The pieces per track a view lists now.
    fn listing(&self, view: &View, now: Instant) -> Vec<usize> {
        let held = now.saturating_duration_since(view.made) < self.hold;
        self.done
            .iter()
            .map(|&n| {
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
    /// piece), but not before its first full listing after the hold.
    fn due_writes(&self, now: Instant) -> Vec<Write> {
        let mut out = Vec::new();
        for (index, view) in self.views.iter().enumerate() {
            let listing = self.listing(view, now);
            if view.listed.as_ref() == Some(&listing) && view.ended == self.ended {
                continue;
            }
            let early = view.written.saturating_duration_since(view.made) < self.hold
                || view
                    .listed
                    .as_ref()
                    .is_none_or(|l| l.iter().any(|&n| n < VIEW_LEAD));
            let due = now.saturating_duration_since(view.written) >= VIEW_REFRESH;
            if self.ended || early || due {
                out.push(Write {
                    index,
                    n: view.n,
                    listing,
                    ended: self.ended,
                });
            }
        }
        out
    }
}

/// A view's playlists: its media playlists first, then its master, so a
/// master that exists names playlists that exist. `ended`: the download is
/// over (complete, or failed: then the view ends where the pieces end, and
/// a window playing it reaches its end instead of waiting).
fn write_view(
    dir: &PlainDir,
    shape: &Shape,
    n: u32,
    listing: &[usize],
    ended: bool,
    patience: Duration,
) -> Result<(), MediaError> {
    for (t, &count) in shape.tracks.iter().zip(listing) {
        let listed = t.durations.get(..count).unwrap_or(&t.durations);
        let text = hls::render_media(t.letter, t.target_duration, t.has_init, listed, ended);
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
