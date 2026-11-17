//! Integration tests of the store, through its public API only.
//!
//! One test binary with a module per subject, so the helpers in `support`
//! are shared and compiled once. Every database and vault lives in a temp
//! folder.

// `allow-unwrap-in-tests` covers `#[test]` functions only, not the helpers
// of an integration test; there too a failure must stop the test.
#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

mod concurrency;
mod crash;
mod errors;
mod import_cli;
mod rebuild;
mod repositories;
mod support;
