//! Unix only: the cache folder swapped for a link in the middle of a download. (Windows does
//! not let a folder that holds an open file be renamed at all, so the swap cannot be staged
//! there.) A test file of its own because OS-specific code lives in `asobia-platform`
//! (`cargo xtask check-deps` allows OS `cfg` only in listed test files).
#![cfg(unix)]

use std::sync::atomic::{AtomicUsize, Ordering};

use asobia_net::{Fetch, HttpsUrl, NetError};

use super::tests::{FakeCdn, HOSTS, cache, master, root};

/// Serves from a fake CDN and, at the `at`th request for a piece, runs `swap` once.
struct Swapping {
    cdn: FakeCdn,
    at: usize,
    pieces: AtomicUsize,
    swap: Box<dyn Fn() + Send + Sync>,
}

impl Fetch for Swapping {
    fn get(&self, url: &HttpsUrl, max_bytes: u64) -> Result<Vec<u8>, NetError> {
        if url.as_str().contains("chunk-")
            && self.pieces.fetch_add(1, Ordering::AcqRel) + 1 == self.at
        {
            (self.swap)();
        }
        self.cdn.get(url, max_bytes)
    }
}

/// The cache folder swapped for a link in the middle of a download: the pieces that come
/// after go on into the folder that was opened and nothing reaches what the link points to.
/// (Staged on Unix: Windows does not let a folder holding an open file be renamed.)
#[test]
fn a_cache_folder_swapped_for_a_link_mid_download_gets_nothing_written_through_it() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let (data, target) = (dir.path().to_path_buf(), outside.path().to_path_buf());
    let fetch = Swapping {
        cdn: FakeCdn::steam_like(),
        at: 3,
        pieces: AtomicUsize::new(0),
        swap: Box::new(move || {
            let trailers = root(&data);
            std::fs::rename(&trailers, data.join("media").join("aside")).unwrap();
            asobia_platform::links::make_dir_link(&target, &trailers).unwrap();
        }),
    };
    let cache = cache(dir.path());
    let _ = cache.download(&fetch, 1, &master(), HOSTS);
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    // The pieces went into the folder that was opened (now under another name).
    assert!(
        std::fs::read_dir(dir.path().join("media").join("aside"))
            .unwrap()
            .count()
            >= 1
    );
}
