//! Core services of Asobia: the game library, the launch pipeline, play
//! sessions, jobs and the event bus.
//!
//! The core sees providers, storage and the OS only through traits. It never
//! depends on `asobia-store`, `asobia-platform` or any `asobia-provider-*`.
//!
//! | Module | What it holds |
//! |---|---|
//! | [`launch`] | the launch pipeline: stages, session states, saves rules, play time |

#![forbid(unsafe_code)]

pub mod launch;
