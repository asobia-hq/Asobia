//! The source colour of a game's scheme taken from its cover, the Material way: the picture
//! decoded small by Qt (`cpp/cover_pixels.cpp`), its colours quantized (`QuantizerCelebi`: Wu,
//! then weighted k-means, 128 colours) and scored for a theme (`Score`), as
//! material-color-utilities' `sourceColorFromImage` does it.
//!
//! Only a picture the window already took as a cover is read: a `file:` URL made by
//! [`library_rows::cover_url`] from an absolute local path. Never a URL, never a network
//! share. Rust reads the file with a size cap ([`MAX_COVER_BYTES`]) and hands Qt the bytes;
//! Qt reads the picture's size from its header and refuses more than [`MAX_COVER_PIXELS`]
//! before it decodes anything. A broken picture gives no colour, and the game keeps the
//! colour of its own hue.
//!
//! The work runs on one background thread ([`SeedWorker`]), newest request first, so the
//! window never waits for a picture.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use material_colors::color::Argb;
use material_colors::quantize::{Quantizer, QuantizerCelebi};
use material_colors::score::Score;

use crate::library_rows;

/// The largest cover file read. A store's covers are well under a megabyte; 16 MB still
/// takes a 4K PNG.
pub const MAX_COVER_BYTES: u64 = 16 * 1024 * 1024;

/// The most pixels a cover may say it has (8K by 5K). Checked from the picture's header,
/// before decoding.
pub const MAX_COVER_PIXELS: i64 = 40_000_000;

/// The picture is decoded at most this many pixels wide and high (aspect kept): 128 by 128 is
/// what material-color-utilities' own image helpers scale to.
pub const SAMPLE_SIDE: i32 = 128;

/// Colours the quantizer reduces the picture to (as `sourceColorFromImage`).
const QUANTIZED_COLOURS: usize = 128;

/// Requests waiting at most; older ones are dropped (the window asks again when it needs one).
const MAX_WAITING: usize = 8;

/// What `Score` returns when no colour of the picture suits a theme: a colour it can never
/// choose itself (its chroma is far below the cut-off), so the two cannot be confused.
const NOTHING_SUITABLE: Argb = Argb::new(255, 0, 0, 1);

/// Why a cover gave no colour. The names go to the log (never the path).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeedError {
    /// Not a cover URL the window makes (`library_rows::cover_url`).
    NotLocal,
    /// Missing, not a plain file, or unreadable.
    Unreadable,
    /// More than [`MAX_COVER_BYTES`].
    TooLarge,
    /// Not one of the picture formats a store keeps covers in.
    Format,
    /// More than [`MAX_COVER_PIXELS`] by its header.
    TooManyPixels,
    /// It could not be decoded.
    Broken,
    /// Not one opaque pixel.
    NoColour,
}

impl SeedError {
    pub fn kind(self) -> &'static str {
        match self {
            Self::NotLocal => "not_local",
            Self::Unreadable => "unreadable",
            Self::TooLarge => "too_large",
            Self::Format => "format",
            Self::TooManyPixels => "too_many_pixels",
            Self::Broken => "broken",
            Self::NoColour => "no_colour",
        }
    }
}

/// The local path of a cover URL, or `None`. Undoes exactly what [`library_rows::cover_url`]
/// does to a path, and takes the path only when `cover_url` gives back this very URL: so only
/// a path the window would have accepted from the daemon is ever opened here.
pub fn cover_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file:///")?;
    let mut raw = String::with_capacity(rest.len() + 1);
    if !cfg!(windows) {
        raw.push('/');
    }
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            raw.push(c);
            continue;
        }
        let code: String = chars.by_ref().take(2).collect();
        raw.push(match code.as_str() {
            "25" => '%',
            "23" => '#',
            "3F" => '?',
            "20" => ' ',
            _ => return None,
        });
    }
    (library_rows::cover_url(&raw).as_deref() == Some(url)).then(|| PathBuf::from(raw))
}

/// The file's bytes, at most [`MAX_COVER_BYTES`]. Only a plain file: the type is looked at
/// before opening (a FIFO would block the open) and again on the open file.
pub fn read_capped(path: &Path) -> Result<Vec<u8>, SeedError> {
    let before = std::fs::metadata(path).map_err(|_| SeedError::Unreadable)?;
    if !before.is_file() {
        return Err(SeedError::Unreadable);
    }
    if before.len() > MAX_COVER_BYTES {
        return Err(SeedError::TooLarge);
    }
    let file = std::fs::File::open(path).map_err(|_| SeedError::Unreadable)?;
    let meta = file.metadata().map_err(|_| SeedError::Unreadable)?;
    if !meta.is_file() {
        return Err(SeedError::Unreadable);
    }
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    // One byte more than allowed: a file that grew since is still caught.
    file.take(MAX_COVER_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| SeedError::Unreadable)?;
    if bytes.len() as u64 > MAX_COVER_BYTES {
        return Err(SeedError::TooLarge);
    }
    Ok(bytes)
}

unsafe extern "C" {
    /// `cpp/cover_pixels.cpp`.
    fn asobia_cover_pixels(
        data: *const u8,
        len: usize,
        max_side: std::ffi::c_int,
        max_pixels: i64,
        out: *mut u32,
        capacity: usize,
        width: *mut std::ffi::c_int,
        height: *mut std::ffi::c_int,
    ) -> std::ffi::c_int;
}

/// A picture decoded small: its pixels, row by row, and its size.
pub struct Sample {
    pub pixels: Vec<Argb>,
    pub width: i32,
    pub height: i32,
}

/// Decodes a picture at most [`SAMPLE_SIDE`] pixels wide and high.
pub fn decode(bytes: &[u8]) -> Result<Sample, SeedError> {
    decode_at(bytes, SAMPLE_SIDE)
}

/// Decodes a picture at most `max_side` pixels wide and high (the game page's hero is read
/// larger, `hero_shade.rs`).
pub fn decode_at(bytes: &[u8], max_side: i32) -> Result<Sample, SeedError> {
    let side = usize::try_from(max_side.max(1)).unwrap_or(128);
    let mut out = vec![0u32; side * side];
    let (mut width, mut height) = (0, 0);
    // SAFETY: `bytes` and `out` are valid for the lengths given and outlive the call, which
    // writes at most `out.len()` pixels into `out` and the size into `width` and `height`.
    let code = unsafe {
        asobia_cover_pixels(
            bytes.as_ptr(),
            bytes.len(),
            max_side.max(1),
            MAX_COVER_PIXELS,
            out.as_mut_ptr(),
            out.len(),
            &raw mut width,
            &raw mut height,
        )
    };
    match code {
        0 => {}
        1 => return Err(SeedError::Format),
        2 => return Err(SeedError::TooManyPixels),
        _ => return Err(SeedError::Broken),
    }
    let n = usize::try_from(width)
        .unwrap_or(0)
        .saturating_mul(usize::try_from(height).unwrap_or(0));
    if n == 0 || n > out.len() {
        return Err(SeedError::Broken);
    }
    out.truncate(n);
    Ok(Sample {
        pixels: out.into_iter().map(Argb::from_u32).collect(),
        width,
        height,
    })
}

/// The source colour of these pixels for a theme, or `None` when none is opaque. Transparent
/// and translucent pixels are left out, as material-color-utilities does. A picture with no
/// colour that suits a theme (grey, black and white, a tiny spot of colour) gives its best
/// colour anyway, unfiltered, instead of Material's Google blue: the window then looks as
/// quiet as the cover.
pub fn seed_from_pixels(pixels: &[Argb]) -> Option<Argb> {
    let opaque: Vec<Argb> = pixels.iter().copied().filter(|p| p.alpha == 255).collect();
    if opaque.is_empty() {
        return None;
    }
    let quantized = QuantizerCelebi::quantize(&opaque, QUANTIZED_COLOURS);
    if quantized.color_to_count.is_empty() {
        return None;
    }
    let colours = &quantized.color_to_count;
    match Score::score(colours, Some(1), Some(NOTHING_SUITABLE), Some(true)).first() {
        Some(&best) if best != NOTHING_SUITABLE => Some(best),
        _ => Score::score(colours, Some(1), None, Some(false))
            .first()
            .copied(),
    }
}

/// One cover worked through, with what it cost.
pub struct Outcome {
    pub id: String,
    pub cover: String,
    pub seed: Result<Argb, SeedError>,
    /// Reading the file and decoding it small.
    pub decode: Duration,
    /// Quantizing and scoring.
    pub quantize: Duration,
    /// The sample's size (0 when it was not decoded).
    pub sample: (i32, i32),
}

/// The colour of one cover, from its URL.
pub fn seed_of(id: String, cover: String) -> Outcome {
    let started = Instant::now();
    let sample = cover_path(&cover)
        .ok_or(SeedError::NotLocal)
        .and_then(|path| read_capped(&path))
        .and_then(|bytes| decode(&bytes));
    let decode = started.elapsed();
    let size = sample.as_ref().map_or((0, 0), |s| (s.width, s.height));
    let seed = sample.and_then(|s| seed_from_pixels(&s.pixels).ok_or(SeedError::NoColour));
    Outcome {
        id,
        cover,
        seed,
        decode,
        quantize: started.elapsed().saturating_sub(decode),
        sample: size,
    }
}

/// A game whose cover's colour is wanted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: String,
    pub cover: String,
}

struct Queue {
    jobs: Vec<Job>,
    closed: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

/// One background thread that works out cover colours, the newest request first. Dropping it
/// stops the thread after the cover it is on.
pub struct SeedWorker {
    shared: Arc<Shared>,
}

impl SeedWorker {
    /// Starts the thread; `done` gets each outcome on it. `None` when no thread could start.
    pub fn start(done: impl Fn(Outcome) + Send + 'static) -> Option<Self> {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue {
                jobs: Vec::new(),
                closed: false,
            }),
            wake: Condvar::new(),
        });
        let theirs = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("cover seeds".into())
            .spawn(move || {
                while let Some(job) = next_job(&theirs) {
                    done(seed_of(job.id, job.cover));
                }
            })
            .ok()?;
        Some(Self { shared })
    }

    /// Asks for a cover's colour. Asking again for a game already waiting moves it to the
    /// front; the oldest requests beyond [`MAX_WAITING`] are dropped.
    pub fn request(&self, job: Job) {
        let mut queue = self
            .shared
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        queue.jobs.retain(|j| j.id != job.id);
        queue.jobs.push(job);
        let extra = queue.jobs.len().saturating_sub(MAX_WAITING);
        queue.jobs.drain(..extra);
        self.shared.wake.notify_one();
    }
}

impl Drop for SeedWorker {
    fn drop(&mut self) {
        let mut queue = self
            .shared
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        queue.closed = true;
        queue.jobs.clear();
        self.shared.wake.notify_all();
    }
}

/// The newest waiting job, waiting for one; `None` once the worker is dropped.
fn next_job(shared: &Shared) -> Option<Job> {
    let mut queue = shared.queue.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if queue.closed {
            return None;
        }
        if let Some(job) = queue.jobs.pop() {
            return Some(job);
        }
        queue = shared
            .wake
            .wait(queue)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use material_colors::hct::Hct;

    /// A 24-bit BMP of `w` by `h` pixels, every pixel `pixel(x, y)` (0xRRGGBB), bottom row
    /// first as BMP stores it. `claimed` overrides the size the header states.
    fn bmp(
        w: u32,
        h: u32,
        claimed: Option<(u32, u32)>,
        pixel: impl Fn(u32, u32) -> u32,
    ) -> Vec<u8> {
        let row = (w * 3).div_ceil(4) * 4;
        let data = row * h;
        let (cw, ch) = claimed.unwrap_or((w, h));
        let mut out = Vec::new();
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&(54 + data).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&cw.to_le_bytes());
        out.extend_from_slice(&ch.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24u16.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&data.to_le_bytes());
        out.extend_from_slice(&[0; 16]);
        for y in (0..h).rev() {
            for x in 0..w {
                let p = pixel(x, y);
                out.extend_from_slice(&[(p & 255) as u8, ((p >> 8) & 255) as u8, (p >> 16) as u8]);
            }
            out.resize(out.len() + (row - w * 3) as usize, 0);
        }
        out
    }

    fn hue(c: Argb) -> f64 {
        Hct::new(c).get_hue()
    }

    fn hue_gap(a: f64, b: f64) -> f64 {
        let d = (a - b).abs() % 360.0;
        d.min(360.0 - d)
    }

    #[test]
    fn a_mostly_orange_picture_gives_an_orange_seed() {
        let orange = Argb::from_u32(0xFFE0_622A);
        // Three quarters orange, a dark blue band, a few white pixels.
        let pixels: Vec<Argb> = (0..4000)
            .map(|i| match i % 8 {
                0 | 1 => Argb::from_u32(0xFF1A_2440),
                2 if i % 64 == 2 => Argb::from_u32(0xFFFF_FFFF),
                _ => orange,
            })
            .collect();
        let seed = seed_from_pixels(&pixels).unwrap();
        assert!(hue_gap(hue(seed), hue(orange)) < 10.0, "{seed:?}");
    }

    #[test]
    fn a_grey_picture_gives_a_quiet_seed_not_google_blue() {
        let pixels: Vec<Argb> = (0..2000)
            .map(|i| Argb::from_u32(0xFF00_0000 | ((i % 200) * 0x01_0101)))
            .collect();
        let seed = seed_from_pixels(&pixels).unwrap();
        assert!(Hct::new(seed).get_chroma() < 8.0, "{seed:?}");
        assert_ne!(seed, Argb::new(255, 66, 133, 244));
    }

    #[test]
    fn transparent_pixels_count_for_nothing() {
        assert_eq!(seed_from_pixels(&[]), None);
        assert_eq!(seed_from_pixels(&[Argb::from_u32(0x80FF_0000); 50]), None);
        let mut pixels = vec![Argb::from_u32(0x00FF_0000); 500];
        pixels.extend([Argb::from_u32(0xFF20_60D0); 20]);
        let seed = seed_from_pixels(&pixels).unwrap();
        assert!(hue_gap(hue(seed), hue(Argb::from_u32(0xFF20_60D0))) < 10.0);
    }

    #[test]
    fn decodes_small_and_keeps_the_aspect() {
        let picture = bmp(
            300,
            450,
            None,
            |x, _| if x < 150 { 0x2a8f3c } else { 0x2a8f3d },
        );
        let sample = decode(&picture).unwrap();
        assert_eq!((sample.width, sample.height), (85, 128));
        assert_eq!(sample.pixels.len(), 85 * 128);
        assert!(
            sample
                .pixels
                .iter()
                .all(|p| p.alpha == 255 && p.green > 0x80)
        );
        let small = decode(&bmp(20, 10, None, |_, _| 0xff0000)).unwrap();
        assert_eq!((small.width, small.height), (20, 10));
        assert_eq!(small.pixels[0], Argb::from_u32(0xFFFF_0000));
    }

    #[test]
    fn broken_huge_and_strange_pictures_give_no_sample() {
        let good = bmp(16, 16, None, |_, _| 0x123456);
        assert!(decode(&good).is_ok());
        assert_eq!(decode(&[]).err(), Some(SeedError::Broken));
        assert!(decode(&good[..40]).is_err());
        // A header that claims 10000 x 10000 pixels: refused before decoding.
        let huge = bmp(4, 4, Some((10_000, 10_000)), |_, _| 0);
        assert_eq!(decode(&huge).err(), Some(SeedError::TooManyPixels));
        // Not a picture, or a picture format covers never come in.
        assert_eq!(
            decode(b"hello, I am not a picture at all").err(),
            Some(SeedError::Format)
        );
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>"#;
        assert!(decode(svg).is_err());
    }

    #[test]
    fn cover_paths_are_only_what_cover_url_makes() {
        let path = if cfg!(windows) {
            r"C:\Games\Steam\appcache\librarycache\10 #1 100%?.jpg"
        } else {
            "/games/steam/appcache/librarycache/10 #1 100%?.jpg"
        };
        let url = library_rows::cover_url(path).unwrap();
        let back = cover_path(&url).unwrap();
        assert_eq!(library_rows::cover_url(&back.to_string_lossy()), Some(url));
        let mut bad = vec![
            "https://cdn.example/c.jpg",
            "file:////server/share/c.jpg",
            "file:///%5C%5Cserver/share/c.jpg",
            "file:///C:/a%2",
            "file:///C:/a%41.jpg",
            "c.jpg",
            "",
        ];
        if cfg!(windows) {
            bad.extend([
                "file:///relative.jpg",
                "file:///C:/CON",
                "file:///C:/x/nul.jpg",
            ]);
        }
        for bad in bad {
            assert_eq!(cover_path(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn missing_or_odd_files_are_read_as_errors() {
        let dir = std::env::temp_dir().join(format!("asobia-cover-seed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("missing.bmp");
        assert_eq!(read_capped(&missing).err(), Some(SeedError::Unreadable));
        assert_eq!(read_capped(&dir).err(), Some(SeedError::Unreadable));
        let file = dir.join("cover.bmp");
        std::fs::write(&file, bmp(8, 12, None, |_, _| 0x8040c0)).unwrap();
        let url = library_rows::cover_url(&file.to_string_lossy()).unwrap();
        let out = seed_of("g".into(), url);
        let seed = out.seed.unwrap();
        assert!(hue_gap(hue(seed), hue(Argb::from_u32(0xFF80_40C0))) < 10.0);
        assert_eq!(out.sample, (8, 12));
        std::fs::write(&file, b"not a picture").unwrap();
        let url = library_rows::cover_url(&file.to_string_lossy()).unwrap();
        assert_eq!(seed_of("g".into(), url).seed.err(), Some(SeedError::Format));
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn the_worker_answers_newest_first_and_stops() {
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let worker = SeedWorker::start(move |out| {
            let _ = tx.lock().unwrap().send(out.id);
        })
        .unwrap();
        for i in 0..20 {
            worker.request(Job {
                id: format!("g{i}"),
                cover: String::new(),
            });
        }
        let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(first.starts_with('g'));
        let mut seen = vec![first];
        while let Ok(id) = rx.recv_timeout(Duration::from_millis(300)) {
            seen.push(id);
        }
        // At most the one already taken plus the eight newest waiting.
        assert!(seen.len() <= 1 + MAX_WAITING, "{seen:?}");
        assert!(seen.contains(&"g19".to_string()), "{seen:?}");
        drop(worker);
    }
}
