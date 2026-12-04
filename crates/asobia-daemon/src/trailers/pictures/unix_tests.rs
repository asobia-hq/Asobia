//! Unix only: the cache folder swapped for a link while a picture downloads. (Windows does not
//! let a folder that holds an open file be renamed at all, so the swap cannot be staged there.)
//! A test file of its own because OS-specific code lives in `asobia-platform`
//! (`cargo xtask check-deps` allows OS `cfg` only in listed test files).
#![cfg(unix)]

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use asobia_rpc::methods::tabs::MediaSize;

use super::tests::{Streaming, U1, get, jpeg, numbered, streaming};

/// The cache folder swapped for a link while a picture downloads: the picture lands in the
/// folder that was checked and nothing reaches the folder the link points to. (Windows does
/// not let a folder with an open file in it be renamed at all, so the swap can only be
/// staged on Unix.)
#[test]
fn a_folder_swapped_for_a_link_mid_download_gets_nothing_written_through_it() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let target = elsewhere.path().to_path_buf();
    let fake = Arc::new(Streaming {
        body: jpeg(60),
        fail: None,
        on_stream: Box::new(move || {
            let folder = data.join("cache").join("steam-media");
            std::fs::rename(&folder, data.join("cache").join("aside")).unwrap();
            asobia_platform::links::make_dir_link(&target, &folder).unwrap();
        }),
        asked: AtomicUsize::new(0),
    });
    let p = streaming(dir.path(), fake);
    assert!(get(&p, MediaSize::Thumb, U1).is_ok());
    assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    let aside = dir.path().join("cache").join("aside");
    assert_eq!(std::fs::read_dir(aside).unwrap().count(), 1);
    // And what is asked for next is refused, as a link is.
    assert!(get(&p, MediaSize::Thumb, &numbered(3)).is_err());
    assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}
