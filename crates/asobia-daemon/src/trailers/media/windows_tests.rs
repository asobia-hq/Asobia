//! Windows only: a playlist the window's FFmpeg holds open cannot be renamed
//! over (the reason `replace` tries again). A test file of its own because
//! OS-specific code lives in `asobia-platform` (`cargo xtask check-deps`
//! allows OS `cfg` only in listed test files).
#![cfg(windows)]

use std::os::windows::fs::OpenOptionsExt;
use std::sync::Arc;
use std::time::Duration;

use super::tests::{FakeCdn, HOSTS, master, open_dir, until};
use super::{Answer, Caps, MediaCache, MediaError, write_whole};

/// As FFmpeg opens a file: shared for reading and writing, not for delete.
fn open_like_ffmpeg(path: &std::path::Path) -> std::fs::File {
    std::fs::File::options()
        .read(true)
        .share_mode(0x1 | 0x2)
        .open(path)
        .unwrap()
}

/// Red team M2: a view whose end could not be written (the window held it
/// through the last write) stayed live for ever. Its end is written on a
/// later answer.
#[test]
fn a_view_end_that_did_not_land_is_written_later() {
    let dir = tempfile::tempdir().unwrap();
    let cdn = Arc::new(FakeCdn::gated(8));
    let cache = Arc::new(MediaCache::new(dir.path(), Caps::default()));
    let thread = {
        let (cdn, cache) = (Arc::clone(&cdn), Arc::clone(&cache));
        std::thread::spawn(move || cache.download(cdn.as_ref(), 10, &master(), HOSTS))
    };
    cdn.allow(10);
    let mut view = None;
    assert!(until(|| {
        if let Answer::Partial { path, .. } = cache.answer(
            10,
            master().as_str(),
            crate::trailers::hls::Quality::DEFAULT,
            false,
        ) {
            view = Some(path);
        }
        view.is_some()
    }));
    let folder = view.unwrap().parent().unwrap().to_path_buf();
    let video = folder.join("view-0-v.m3u8");
    let held = open_like_ffmpeg(&video);
    cdn.allow(usize::MAX);
    thread.join().unwrap().unwrap();
    assert!(!std::fs::read_to_string(&video).unwrap().contains("ENDLIST"));
    drop(held);
    // Any later answer (or trim) writes it.
    assert!(matches!(
        cache.answer(
            10,
            master().as_str(),
            crate::trailers::hls::Quality::DEFAULT,
            false
        ),
        Answer::Complete { .. }
    ));
    assert!(
        std::fs::read_to_string(&video)
            .unwrap()
            .ends_with("#EXT-X-ENDLIST\n")
    );
}

#[test]
fn a_playlist_the_window_reads_is_rewritten_once_it_lets_go() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view-0-v.m3u8");
    std::fs::write(&path, b"old").unwrap();
    let open = || open_like_ffmpeg(&path);
    // Held: the rename over it fails (what the measurement ran into).
    let held = open();
    std::fs::write(dir.path().join("x.draft"), b"x").unwrap();
    assert!(std::fs::rename(dir.path().join("x.draft"), &path).is_err());
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        drop(held);
    });
    // (A patience well over the hold, for a slow test machine.)
    write_whole(
        &open_dir(dir.path()),
        "view-0-v.m3u8",
        b"new",
        Duration::from_secs(5),
    )
    .unwrap();
    release.join().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
    // Held for longer than the patience: refused, the old text whole, no draft left.
    let held = open();
    assert_eq!(
        write_whole(
            &open_dir(dir.path()),
            "view-0-v.m3u8",
            b"newer",
            Duration::from_millis(50)
        ),
        Err(MediaError::Io)
    );
    drop(held);
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
    assert!(!dir.path().join("view-0-v.m3u8.draft").exists());
}
