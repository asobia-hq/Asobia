//! The save engine: save rules, path expansion, the snapshot vault,
//! snapshots, rollback and retention.
//!
//! Invariants and tests come first here, code second.

#![forbid(unsafe_code)]
