//! The save engine: the snapshot vault today; walking save folders,
//! restore, garbage collection and retention next.
//!
//! Invariants and tests come first here, code second. The invariants are
//! listed in `docs/spec/saves-invariants.md`, the on-disk format in
//! `docs/spec/vault-format.md`.
//!
//! # Map of the crate
//!
//! | Module | What it does |
//! |---|---|
//! | [`fs`] | the only door to the disk; tests swap in a file system that "crashes" |
//! | [`names`] | checked names: game keys, root tokens and relative paths |
//! | [`object_id`] | the BLAKE3 name of a stored file |
//! | [`manifest`] | the snapshot manifest: what one snapshot contains |
//! | [`vault`] | the vault itself: opening, objects, manifests, passports |
//! | [`writer`] | builds one snapshot: files first, manifest last |
//! | [`export`] | lays a snapshot out as plain folders |
//! | [`verify`] | checks that every manifest and object is intact |
//! | `hashing` | stream adapters that hash and remember which side failed |
//!
//! # How features are added
//!
//! Each feature is its own module with its own `impl Vault` block, the way
//! `writer`, `export` and `verify` are. The next ones, in order:
//!
//! 1. path expansion: turning a rule like `<winAppData>/Game` into a real
//!    folder. The known folders come from `asobia-platform` (which may use
//!    OS APIs); this crate gets them as plain values.
//! 2. the walker: finding the files under a root and handing them to
//!    [`SnapshotWriter`]. Names that [`RelPath`] refuses become
//!    [`SkipReason::UnsupportedName`] skips, never silent drops.
//! 3. restore, garbage collection, retention (see the invariants).
//!
//! Rules for every module: disk access only through [`fs::Fs`]; never
//! delete a file this crate did not create; write through a draft and a
//! rename; follow the pattern of `export.rs` when writing outside the
//! vault.

#![forbid(unsafe_code)]

pub mod error;
pub mod export;
pub mod fs;
mod hashing;
pub mod manifest;
pub mod names;
pub mod object_id;
pub mod vault;
pub mod verify;
pub mod writer;

#[cfg(test)]
mod crash_tests;
#[cfg(test)]
mod test_support;

// Every type a caller has to name is available from the crate root.
pub use error::SavesError;
pub use export::ExportSummary;
pub use fs::{Fs, StdFs};
pub use manifest::{
    Entry, GameInfo, RootInfo, SkipReason, Skipped, SnapshotKind, SnapshotManifest,
};
pub use names::{GameKey, InvalidName, RelPath, RootToken};
pub use object_id::ObjectId;
pub use vault::{DeviceInfo, ManifestRef, StoredObject, Vault};
pub use verify::{Problem, VerifyReport};
pub use writer::{NewSnapshot, SnapshotWriter};
