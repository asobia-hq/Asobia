//! Providers in their own process: the plugin protocol, the plugin's side
//! and the daemon's side. The protocol is described in
//! `docs/spec/plugins.md`.
//!
//! A plugin is a program that serves one [`LibraryProvider`] over its
//! standard input and output, JSON-RPC 2.0 with one message per line (the
//! codec of `asobia-rpc`). It reaches the computer only through `host.*`
//! calls back to the daemon, and the daemon answers only what the plugin's
//! manifest grants. The built-in Steam provider runs this way
//! (`asobia-plugin-steam`).
//!
//! # Map of the crate
//!
//! | Module | What it holds |
//! |---|---|
//! | [`protocol`] | method names, the handshake, each call and answer as JSON-RPC, error codes |
//! | [`manifest`] | [`PluginManifest`]: id, license, runtime, capabilities, granted permissions |
//! | [`guard`] | [`GuardedHost`]: every host call checked against the grants |
//! | [`guest`] | the plugin's side: [`guest::serve`] a provider over two byte streams |
//! | [`host`] | the daemon's side: [`ProcessProvider`], a provider whose answers come from a plugin process |
//!
//! No OS code lives here: the daemon hands [`ProcessProvider`] a [`Spawn`]
//! that starts the program (`asobia-platform`'s plugin process: no window,
//! pipes, a Job Object on Windows), and tests hand it a thread.
//!
//! [`LibraryProvider`]: asobia_api::LibraryProvider

#![forbid(unsafe_code)]

pub mod guard;
pub mod guest;
pub mod host;
pub mod manifest;
pub mod protocol;

pub use guard::{Grants, GuardedHost};
pub use host::{Limits, LogFn, PluginChild, PluginSetup, ProcessProvider, Spawn, Spawned, Timing};
pub use manifest::{MAX_MEDIA_HOSTS, PluginManifest, Provides, Runtime, is_media_host};
