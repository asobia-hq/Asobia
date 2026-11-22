//! Windows only: a playlist the window's FFmpeg holds open cannot be renamed
//! over (the reason `replace` tries again). A test file of its own because
//! OS-specific code lives in `asobia-platform` (`cargo xtask check-deps`
//! allows OS `cfg` only in listed test files).
#![cfg(windows)]

use std::os::windows::fs::OpenOptionsExt;
use std::time::Duration;

use super::{MediaError, draft_of, write_whole};

#[test]
fn a_playlist_the_window_reads_is_rewritten_once_it_lets_go() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view-0-v.m3u8");
    std::fs::write(&path, b"old").unwrap();
    // As FFmpeg opens a file: shared for reading and writing, not for delete.
    let open = || {
        std::fs::File::options()
            .read(true)
            .share_mode(0x1 | 0x2)
            .open(&path)
            .unwrap()
    };
    // Held: the rename over it fails (what the measurement ran into).
    let held = open();
    std::fs::write(dir.path().join("x.draft"), b"x").unwrap();
    assert!(std::fs::rename(dir.path().join("x.draft"), &path).is_err());
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        drop(held);
    });
    // (A patience well over the hold, for a slow test machine.)
    write_whole(&path, b"new", Duration::from_secs(5)).unwrap();
    release.join().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
    // Held for longer than the patience: refused, the old text whole, no draft left.
    let held = open();
    assert_eq!(
        write_whole(&path, b"newer", Duration::from_millis(50)),
        Err(MediaError::Io)
    );
    drop(held);
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
    assert!(!draft_of(&path).exists());
}
