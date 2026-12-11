//! Tells a real portrait cover from a made-up one: for many older games Steam's portrait is
//! the wide picture laid over its own blur, always at the same place. Held against the wide
//! picture there, the two are compared by what is drawn (their correlation), not by how
//! bright they are: the mean difference took some dark covers for made-up ones and missed
//! made-up ones Steam had brightened. Over 1169 pairs of a Steam cache (11.12.2026) the
//! made-up ones come out at 0.79 and above (two with a wide picture changed since at 0.54 and
//! 0.65, which keep their covers), the drawn ones at 0.73 at most, nearly all below 0.5.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use material_colors::color::Argb;

use super::looks::{Looks, Verdict};
use crate::cover_seed::{self, Sample};
use crate::library_rows::Row;

/// The way covers are compared, kept with each verdict. One more when anything below changes
/// what counts as made up: every cover is then compared again.
pub const METHOD: u64 = 1;
/// Both pictures are compared this wide.
const WIDTH: i32 = 100;
/// The height a portrait of that width has.
const HEIGHT: i32 = WIDTH * 3 / 2;
/// Where the wide picture starts in a made-up portrait of that size, and how far it may be off.
const TOP: i32 = 22;
const SLACK: i32 = 2;
/// The likeness from which the cover is the wide picture.
const SAME: f64 = 0.78;
/// Threads that read pictures, the first time a library is seen.
const THREADS: usize = 4;
/// The library waits this long for covers to be compared. The rest (a large library on a slow
/// disk) keep their covers until the next listing.
const PATIENCE: Duration = Duration::from_millis(1500);

pub struct Verdicts {
    /// One for each row: its cover is made up.
    pub made_up: Vec<bool>,
    /// How many covers were read now.
    pub compared: usize,
}

/// A file as it is now: enough to notice that another picture took its place.
pub fn stamp(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let changed = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some(format!("{}-{}", meta.len(), changed.as_millis()))
}

/// A cover to hold against its wide picture.
struct Job {
    row: usize,
    cover: (PathBuf, String),
    wide: (PathBuf, String),
}

/// Judges every row that has both pictures, reading only those not judged before.
pub fn judge(rows: &[Row], looks: &mut Looks) -> Verdicts {
    let picture = |url: &str| {
        let path = cover_seed::cover_path(url)?;
        let stamp = stamp(&path)?;
        Some((path, stamp))
    };
    let mut made_up = vec![false; rows.len()];
    let mut jobs = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let Some(cover) = picture(&row.cover) else {
            continue;
        };
        let wide = picture(&row.header);
        let known = looks.is_made_up(&row.id, &cover.1, wide.as_ref().map(|w| w.1.as_str()));
        match (known, wide) {
            (Some(known), _) => made_up[i] = known,
            (None, Some(wide)) => jobs.push(Job {
                row: i,
                cover,
                wide,
            }),
            (None, None) => {}
        }
    }
    let judged = read_all(jobs, Instant::now() + PATIENCE);
    let compared = judged.len();
    for (job, verdict) in judged {
        made_up[job.row] = verdict;
        looks.judge(
            &rows[job.row].id,
            Verdict {
                cover: job.cover.1,
                wide: job.wide.1,
                made_up: verdict,
            },
        );
    }
    Verdicts { made_up, compared }
}

/// Reads the pictures on a few threads, until a time. Those that cannot be read now or are not
/// reached are left out: the game keeps its cover and is asked about again next time.
fn read_all(jobs: Vec<Job>, until: Instant) -> Vec<(Job, bool)> {
    let share = jobs.len().div_ceil(THREADS).max(1);
    let mut jobs = jobs.into_iter();
    let mut parts = Vec::new();
    loop {
        let part: Vec<Job> = jobs.by_ref().take(share).collect();
        if part.is_empty() {
            break;
        }
        parts.push(part);
    }
    std::thread::scope(|scope| {
        let threads: Vec<_> = parts
            .into_iter()
            .map(|part| {
                scope.spawn(move || {
                    part.into_iter()
                        .take_while(|_| Instant::now() < until)
                        .filter_map(|job| {
                            let verdict = is_made_up(&job.cover.0, &job.wide.0)?;
                            Some((job, verdict))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().unwrap_or_default())
            .collect()
    })
}

fn is_made_up(cover: &Path, wide: &Path) -> Option<bool> {
    Some(compare(cover, wide)?.is_some_and(|likeness| likeness >= SAME))
}

/// How alike the two pictures are; `None` when one cannot be read.
fn compare(cover: &Path, wide: &Path) -> Option<Option<f64>> {
    // Qt shrinks a JPEG roughly: read up to four times as large, then averaged, fine
    // lettering stays alike in both.
    let read = |path: &Path, side| {
        let large = cover_seed::decode_at(&cover_seed::read_capped(path).ok()?, side * 4).ok()?;
        Some(averaged(&large))
    };
    let cover = read(cover, HEIGHT)?;
    let wide = read(wide, WIDTH)?;
    Some(likeness(&cover, &wide))
}

/// A picture [`WIDTH`] wide, every pixel the mean of those it stands for. One that is not
/// wider stays as it is.
fn averaged(s: &Sample) -> Sample {
    let (width, height) = if s.width > WIDTH {
        (WIDTH, (s.height * WIDTH + s.width / 2) / s.width)
    } else {
        (s.width, s.height)
    };
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0u32; 3];
            let mut count = 0;
            for sy in y * s.height / height..(y + 1) * s.height / height {
                for sx in x * s.width / width..(x + 1) * s.width / width {
                    let at = usize::try_from(sy * s.width + sx).ok();
                    if let Some(p) = at.and_then(|at| s.pixels.get(at)) {
                        for (sum, channel) in sum.iter_mut().zip([p.red, p.green, p.blue]) {
                            *sum += u32::from(channel);
                        }
                        count += 1;
                    }
                }
            }
            // The mean of bytes is a byte.
            let [red, green, blue] = sum.map(|c| (c / count.max(1)) as u8);
            pixels.push(Argb::new(255, red, green, blue));
        }
    }
    Sample {
        pixels,
        width,
        height,
    }
}

/// How alike the wide picture and the place in the cover it would be at are: their
/// correlation, 1 for the same drawing, around 0 for two that have nothing to do with each
/// other. `None` for shapes that cannot hold each other.
fn likeness(cover: &Sample, wide: &Sample) -> Option<f64> {
    if (cover.width - WIDTH).abs() > 2 || (cover.height - HEIGHT).abs() > 2 {
        return None;
    }
    if wide.width != WIDTH || TOP + SLACK + wide.height > cover.height {
        return None;
    }
    let width = wide.width.min(cover.width);
    let wide_part = part(wide, 0, width, wide.height)?;
    (TOP - SLACK..=TOP + SLACK)
        .filter_map(|top| {
            let cover_part = part(cover, top, width, wide.height)?;
            Some(correlation(&cover_part, &wide_part))
        })
        .max_by(f64::total_cmp)
}

/// Some rows of a picture from its left edge, each channel less its mean: only the drawing
/// counts, not the ground it is on.
fn part(s: &Sample, top: i32, width: i32, height: i32) -> Option<Vec<[f64; 3]>> {
    let mut out = Vec::new();
    for y in top..top + height {
        let start = usize::try_from(y * s.width).ok()?;
        let row = s.pixels.get(start..start + usize::try_from(width).ok()?)?;
        out.extend(row.iter().map(|p| [p.red, p.green, p.blue].map(f64::from)));
    }
    let count = out.len().max(1) as f64;
    let mean = [0, 1, 2].map(|c| out.iter().map(|p| p[c]).sum::<f64>() / count);
    for p in &mut out {
        for c in 0..3 {
            p[c] -= mean[c];
        }
    }
    Some(out)
}

/// 0 when one of the two is a plain ground.
fn correlation(a: &[[f64; 3]], b: &[[f64; 3]]) -> f64 {
    let dot = |a: &[[f64; 3]], b: &[[f64; 3]]| -> f64 {
        a.iter()
            .zip(b)
            .map(|(p, q)| p[0] * q[0] + p[1] * q[1] + p[2] * q[2])
            .sum()
    };
    let size = (dot(a, a) * dot(b, b)).sqrt();
    if size > 0.0 { dot(a, b) / size } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(width: i32, height: i32, pixel: impl Fn(i32, i32) -> i32) -> Sample {
        let mut pixels = Vec::new();
        for y in 0..height {
            for x in 0..width {
                pixels.push(Argb::from_u32(0xff00_0000 | pixel(x, y) as u32));
            }
        }
        Sample {
            pixels,
            width,
            height,
        }
    }

    /// A picture with something going on everywhere.
    fn busy(x: i32, y: i32) -> i32 {
        ((x * 7) % 256) << 16 | ((y * 13) % 256) << 8 | ((x * y) % 256)
    }

    /// The wide picture is 47 high at this width.
    const WIDE: i32 = 47;

    fn made_up(top: i32, pixel: impl Fn(i32, i32) -> i32) -> Sample {
        sample(WIDTH, HEIGHT, |x, y| {
            if (top..top + WIDE).contains(&y) {
                pixel(x, y - top)
            } else {
                0x10_1010
            }
        })
    }

    #[test]
    fn the_wide_picture_over_its_blur_is_no_cover() {
        let wide = sample(WIDTH, WIDE, busy);
        for top in [TOP - 1, TOP, TOP + 2] {
            assert!(
                likeness(&made_up(top, busy), &wide).unwrap() > 0.99,
                "{top}"
            );
        }
        let real = sample(WIDTH, HEIGHT, |x, y| busy(y, x));
        assert!(likeness(&real, &wide).unwrap() < 0.5);
    }

    #[test]
    fn a_picture_is_averaged_down() {
        let stripes = |x: i32, _| if x % 2 == 0 { 0xff_0000 } else { 0x00_0040 };
        let small = averaged(&sample(4 * WIDTH, 600, stripes));
        assert_eq!((small.width, small.height), (WIDTH, HEIGHT));
        assert!(
            small
                .pixels
                .iter()
                .all(|p| *p == Argb::new(255, 127, 0, 32))
        );
        // Steam's two sizes of a wide picture's shape, and one too small to shrink.
        assert_eq!(averaged(&sample(460, 215, stripes)).height, WIDE);
        assert_eq!(averaged(&sample(400, 187, stripes)).height, WIDE);
        assert_eq!(averaged(&sample(50, 20, stripes)).width, 50);
    }

    #[test]
    fn brightness_does_not_count() {
        // White letters on black at two places: next to no difference in brightness.
        let letters = |x: i32, y: i32, at: i32| {
            let on = (at..at + 30).contains(&x) && (20..26).contains(&y);
            if on { 0xff_ffff } else { 0 }
        };
        let wide = sample(WIDTH, WIDE, |x, y| letters(x, y, 10));
        let dark = made_up(TOP, |x, y| letters(x, y, 60));
        assert!(likeness(&dark, &wide).unwrap() < 0.1);
        // The same picture, made brighter by the store.
        let half = sample(WIDTH, WIDE, |x, y| (busy(x, y) >> 1) & 0x7f_7f7f);
        assert!(likeness(&made_up(TOP, busy), &half).unwrap() > 0.95);
        // Nothing drawn at all.
        let plain = sample(WIDTH, WIDE, |_, _| 0);
        assert_eq!(likeness(&made_up(TOP, busy), &plain), Some(0.0));
    }

    #[test]
    fn pictures_of_other_shapes_are_left_alone() {
        let cover = sample(WIDTH, HEIGHT, busy);
        let wide = sample(WIDTH, WIDE, busy);
        assert_eq!(likeness(&sample(150, 150, busy), &wide), None);
        assert_eq!(likeness(&cover, &sample(50, 100, busy)), None);
        assert_eq!(likeness(&cover, &sample(WIDTH, 140, busy)), None);
    }

    /// Run by hand over a real Steam cache (`ASOBIA_STEAM_CACHE`, its `librarycache` folder):
    /// prints how alike the covers and their wide pictures are. Read-only.
    #[test]
    #[ignore = "reads the Steam cache of this computer"]
    fn a_real_cache() {
        fn find(dir: &Path, names: &[&str], deeper: bool) -> Option<PathBuf> {
            let entries: Vec<PathBuf> = std::fs::read_dir(dir)
                .ok()?
                .flatten()
                .map(|e| e.path())
                .collect();
            let here = names.iter().find_map(|n| {
                entries
                    .iter()
                    .find(|p| p.file_name().is_some_and(|f| f == *n))
                    .cloned()
            });
            here.or_else(|| {
                entries
                    .iter()
                    .filter(|p| deeper && p.is_dir())
                    .find_map(|p| find(p, names, false))
            })
        }
        let root = PathBuf::from(std::env::var_os("ASOBIA_STEAM_CACHE").unwrap());
        let mut found = Vec::new();
        for app in std::fs::read_dir(root).unwrap().flatten() {
            let covers = ["library_600x900.jpg", "library_capsule.jpg"];
            let (Some(cover), Some(wide)) = (
                find(&app.path(), &covers, true),
                find(&app.path(), &["header.jpg", "library_header.jpg"], true),
            ) else {
                continue;
            };
            if let Some(Some(d)) = compare(&cover, &wide) {
                found.push(d);
            }
        }
        let between = |from: f64, to: f64| {
            let count = found.iter().filter(|d| (from..to).contains(*d)).count();
            println!("{from} to {to}: {count}");
        };
        println!("{} covers, by how alike they are:", found.len());
        let steps = [-1.0, 0.5, 0.7, 0.74, SAME, 0.85, 0.95, 1.01];
        for pair in steps.windows(2) {
            between(pair[0], pair[1]);
        }
    }
}
