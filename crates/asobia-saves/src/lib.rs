//! The save engine: finding save files, keeping snapshots of them in the
//! vault, and putting a snapshot back. Garbage collection and retention
//! come next.
//!
//! Invariants and tests come first here, code second. The invariants are
//! listed in `docs/spec/saves-invariants.md`, the on-disk format in
//! `docs/spec/vault-format.md`, and how rules turn into files in
//! `docs/spec/save-paths.md`.
//!
//! # The path of a snapshot
//!
//! ```text
//! ludusavi manifest  --LudusaviManifest::parse-->  FileRule (a SaveRule + tags)
//! "<winAppData>/Game"  --SaveRule::parse-->  SaveRule
//! SaveRule + Placeholders (real folders from asobia-platform)
//!     --scan-->  ScanReport (files, skips, warnings; nothing read yet)
//!     --Vault::capture_scan-->  SnapshotManifest in the vault
//!
//! And back (`docs/spec/restore.md`):
//! a fresh ScanReport + the snapshot  --Vault::plan_restore-->  RestorePlan
//! the same ScanReport  --capture_scan (kind pre_restore)-->  undo snapshot
//! snapshot + undo snapshot  --Vault::restore-->  files back on disk
//!
//! Inside `scan`, each rule is first expanded by its placeholders into a
//! real folder and a name pattern (`RootPattern`), then walked.
//! ```
//!
//! # Map of the crate
//!
//! | Module | What it does |
//! |---|---|
//! | [`fs`] | the only door to the disk; tests swap in a file system that "crashes" |
//! | [`names`] | checked names: game keys, root tokens and relative paths |
//! | [`rules`] | save rules (`<winAppData>/Game/*.sav`) and exclusions |
//! | [`placeholders`] | the placeholders' real values; turns rules into patterns |
//! | `glob` | matching names against `*`, `?` and `**` |
//! | [`mod@scan`] | finds the files the rules point at, without reading them |
//! | [`capture`] | reads what a scan found into a snapshot |
//! | [`object_id`] | the BLAKE3 name of a stored file |
//! | [`manifest`] | the snapshot manifest: what one snapshot contains |
//! | [`vault`] | the vault itself: opening, objects, manifests, passports |
//! | [`writer`] | builds one snapshot: files first, manifest last |
//! | [`export`] | lays a snapshot out as plain folders |
//! | [`restore`] | puts a snapshot back into the save folders, with a journal; undo and crash recovery |
//! | [`verify`] | checks that every manifest and object is intact |
//! | `hashing` | stream adapters that hash and remember which side failed |
//! | [`ludusavi`] | reads the ludusavi manifest (where games keep saves) into save rules |
//!
//! "Manifest" means two different things here. Alone, or in `manifest`,
//! `vault` and `verify`, it is a *snapshot manifest*: the list of files in
//! one snapshot, written by us. In `ludusavi` it is the *ludusavi
//! manifest*: the community list of save locations, downloaded by the user.
//!
//! # How features are added
//!
//! Each feature is its own module with its own `impl Vault` block, the way
//! `writer`, `export`, `verify` and `restore` are. The next ones, in
//! order: garbage collection, retention (see the invariants).
//!
//! The known folders of the computer (Documents, `%APPDATA%`) come from
//! `asobia-platform`, which may use OS APIs; this crate gets them as plain
//! paths through [`Placeholders`] and has no OS code of its own.
//!
//! Rules for every module: disk access only through [`fs::Fs`]; never
//! delete a file this crate did not create; write through a draft and a
//! rename; follow the pattern of `export.rs` when writing outside the
//! vault.

#![forbid(unsafe_code)]

pub mod capture;
pub mod error;
pub mod export;
pub mod fs;
mod glob;
mod hashing;
pub mod ludusavi;
pub mod manifest;
pub mod names;
pub mod object_id;
pub mod placeholders;
pub mod restore;
pub mod rules;
pub mod scan;
pub mod vault;
pub mod verify;
pub mod writer;

#[cfg(test)]
mod crash_tests;
#[cfg(test)]
mod test_support;

// Every type a caller has to name is available from the crate root.
pub use capture::ReadOptions;
pub use error::SavesError;
pub use export::ExportSummary;
pub use fs::{Fs, Moved, StdFs};
// Only the ludusavi manifest itself: its parts (`Tag`, `Store`, `Os`...)
// have short names that read well only as `ludusavi::Store`.
pub use ludusavi::LudusaviManifest;
pub use manifest::{
    CoveredRule, Entry, GameInfo, RootInfo, SkipReason, Skipped, SnapshotKind, SnapshotManifest,
};
pub use names::{GameKey, InvalidName, NameCase, RelPath, RootToken};
pub use object_id::ObjectId;
pub use placeholders::{BadValue, NotAbsolute, Placeholders, Unresolved};
pub use restore::{
    Abandoned, KeptFile, LeftAlone, PendingRestore, PlannedFile, Recovered, Refusal, RestorePlan,
    RestoreSummary, Settled,
};
pub use rules::{Anchor, Exclusion, RuleError, SaveRule, Var};
pub use scan::{FoundFile, Lost, ScanOptions, ScanReport, ScanWarning, UnresolvedRule, scan};
pub use vault::{DeviceInfo, ManifestRef, StoredObject, Vault};
pub use verify::{Problem, VerifyReport};
pub use writer::{NewSnapshot, SnapshotWriter};
