//! `trailers.cache.get` and `trailers.cache.clear` (protocol 1.2, feature
//! `trailer_cache`): how much room the daemon's trailer cache takes, and
//! emptying it.
//!
//! Clearing touches only the daemon's media cache folder
//! (`media/trailers/` in its data folder), and there only folders and
//! files with the names the daemon itself gives them; anything else and
//! any link stays untouched. A file in use (a trailer playing right now)
//! and a download running at that moment stay too (`left_bytes`). A
//! cleared trailer is downloaded again the next time it is wanted (while
//! `trailers.download` is on).

use serde::{Deserialize, Serialize};

use crate::method::{Method, NoParams};

pub struct TrailerCacheGet;

impl Method for TrailerCacheGet {
    const NAME: &'static str = "trailers.cache.get";
    type Params = NoParams;
    type Result = TrailerCache;
}

pub struct TrailerCacheClear;

impl Method for TrailerCacheClear {
    const NAME: &'static str = "trailers.cache.clear";
    type Params = NoParams;
    type Result = TrailerCacheCleared;
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrailerCache {
    /// The bytes of the daemon's files in the cache.
    pub bytes: u64,
    /// How many trailers that is (complete ones and downloads under way).
    pub trailers: u32,
    /// The most the cache keeps; the least recently played go first.
    pub limit_bytes: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrailerCacheCleared {
    pub freed_bytes: u64,
    /// What stayed of the daemon's files: a download under way, a file in
    /// use. (Files that are not the daemon's are neither touched nor
    /// counted.)
    pub left_bytes: u64,
}
