//! The save engine: finding save files, keeping snapshots of them in the
//! vault, putting a snapshot back (restore), and letting old snapshots go
//! safely (retention and garbage collection).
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
//! | [`compare`] | whether the files differ from a snapshot, and whether they stopped changing (read-only) |
//! | [`object_id`] | the BLAKE3 name of a stored file |
//! | [`manifest`] | the snapshot manifest: what one snapshot contains |
//! | [`vault`] | the vault itself: opening, objects, manifests, passports, pins, the quarantine |
//! | [`writer`] | builds one snapshot: files first, manifest last |
//! | [`export`] | lays a snapshot out as plain folders |
//! | [`restore`] | puts a snapshot back into the save folders, with a journal; undo and crash recovery |
//! | [`verify`] | checks that every manifest and object is intact |
//! | [`retention`] | which old snapshots to drop (pure), and dropping them into the quarantine |
//! | [`gc`] | moves objects no manifest uses into the quarantine; empties due batches (one-device vaults only) |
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
//! `writer`, `export`, `verify`, `restore`, `retention` and `gc` are.
//!
//! # How the vault shrinks
//!
//! ```text
//! Vault::apply_retention   dropped manifests  --> trash/<batch>/snapshots/...
//! Vault::collect_garbage   unused objects     --> trash/<batch>/objects/...
//!                          due batches        --> deleted (see the spec)
//! ```
//!
//! Both take `&mut Vault`, so no snapshot can be written meanwhile. The
//! rules and the reasons are in `docs/spec/retention-and-gc.md`.
//!
//! The known folders of the computer (Documents, `%APPDATA%`) come from
//! `asobia-platform`, which may use OS APIs; this crate gets them as plain
//! paths through [`Placeholders`] and has no OS code of its own.
//!
//! Rules for every module: disk access only through [`fs::Fs`]; never
//! delete a file this crate did not create, and delete published files
//! only through the quarantine (pins are the one exception: a label, not
//! data); write through a draft and a rename; follow the pattern of `export.rs` when writing outside the
//! vault.

#![forbid(unsafe_code)]

pub mod capture;
pub mod compare;
pub mod error;
pub mod export;
pub mod fs;
pub mod gc;
mod glob;
mod hashing;
pub mod ludusavi;
pub mod manifest;
pub mod names;
pub mod object_id;
pub mod placeholders;
pub mod restore;
pub mod retention;
pub mod rules;
pub mod scan;
pub mod steam_cloud;
pub mod vault;
pub mod verify;
pub mod writer;

#[cfg(test)]
mod crash_tests;
#[cfg(test)]
mod test_support;

// Every type a caller has to name is available from the crate root.
pub use capture::ReadOptions;
pub use compare::{Comparison, Fingerprint, fingerprint};
pub use error::SavesError;
pub use export::ExportSummary;
pub use fs::{Fs, Moved, StdFs};
pub use gc::{GcReport, TrashEmptying};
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
    Abandoned, KeptFile, LeftAlone, PendingRestore, PlannedFile, Recovered, Refusal,
    RestoreOptions, RestorePlan, RestoreSummary, Settled, StoreClient,
};
pub use retention::{
    KeepReason, RetentionPlan, RetentionPolicy, SkippedGame, SnapshotFacts, Verdict,
};
pub use rules::{Anchor, Exclusion, RuleError, SaveRule, Var};
pub use scan::{FoundFile, Lost, ScanOptions, ScanReport, ScanWarning, UnresolvedRule, scan};
pub use vault::{DeviceInfo, ManifestRef, QUARANTINE_DAYS, StoredObject, Vault};
pub use verify::{Problem, VerifyReport};
pub use writer::{NewSnapshot, SnapshotWriter};
