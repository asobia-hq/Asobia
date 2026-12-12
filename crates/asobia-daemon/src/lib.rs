//! The Asobia daemon: it owns the library database, reads the stores
//! through their providers and serves the window (and later the command
//! line and plugins) over the local channel with the protocol of
//! `docs/spec/ipc.md`.
//!
//! This step serves the library: at start it scans Steam (read-only,
//! never starting it) and the games added by hand (the data folder's
//! `games.json`, shared with the command line) into `asobia.db` and
//! answers `library.list` from there, each game with the store accounts
//! that have it. The window adds games to it (`library.inspect`,
//! `library.add`: a program, or a shortcut to one, dropped on it). Covers are the
//! pictures Steam already keeps on disk. On request it opens Steam's own
//! download of a game (`game.install`, on the user's press) and looks a
//! trailer up in the Steam store's public data (`game.trailer`, through
//! `asobia-net`, the only code with HTTP). It launches a game when the window
//! asks (`game.launch`: a copy of the saves before, the store's client or the
//! game's program started, the game followed, a copy after) and stays while
//! it follows one.
//!
//! # Who starts it, and when it stops
//!
//! The window connects to the channel; when nobody answers, it starts
//! `asobia-daemon` from its own folder (in the background, without a
//! console or focus) and waits for the channel up to 2 s. The first daemon
//! owns the channel, a second one exits at once (exit code 3). The daemon
//! stops by itself once no client was connected for 30 s (`--linger-ms`),
//! closing every connection and the database first. Later the tray keeps
//! it alive.
//!
//! # Map of the crate
//!
//! | Module | What it does |
//! |---|---|
//! | `config` | options and variables: channel, data folder, Steam folder, where Steam runs |
//! | `plugins` | the Steam provider in its own process (`asobia-plugin-steam`) or inside the daemon; its manifest |
//! | `serve` | one run: the channel, the threads, the hello deadline, the idle stop |
//! | `library` | Steam scan into the store, and the store into the served list |
//! | `live` | the library kept up to date: a cheap poll of what Steam's files say, a rescan once it settles, `library.changed` |
//! | `accounts` | the store accounts of each game, with their names cleaned |
//! | `manual` | the games added by hand: the games file into the store, `library.inspect`, `library.add` |
//! | `identify` | `library.identify` (a prototype): what a game added by hand may be, from the ludusavi manifest or the Steam store |
//! | `ludusavi` | the ludusavi manifest: downloaded at most once a day into the data folder, read on a thread |
//! | `ludusavi_index` | the manifest's compact index on disk: the daemon asks it for a game at a time instead of keeping the whole manifest in memory |
//! | `save_sources` | where saves are when nobody gave rules: Steam Cloud of the last scan, the ludusavi manifest |
//! | `methods` | the protocol methods: `library.list` with paging, `game.install`, `game.trailer`, `settings.*`, `trailers.cache.*`, `game.sessions`, `game.about`, the `installs` methods |
//! | `epic` | (1.17, 1.18) Epic's accounts through legendary (`asobia-legendary`): sign-in with a code from Asobia's sign-in window (`asobia-signin`, `epic/window.rs`) or a paste on the browser way, sign-out, the download of legendary itself; its install engine for Epic games |
//! | `install` | `game.install`: Steam's own dialog for a Steam game, else Asobia's own queue (1.16: `game.update`, `game.repair`, `game.uninstall`, `installs.*`, `install.changed`; `docs/spec/install.md`) |
//! | `launch` | `game.launch`, `jobs.cancel`: the launch pipeline on a thread per game, the providers that launch, where the saves are |
//! | `trailers` | `game.trailer`: Steam store movies, rate-limited, cached on disk; the trailer cache's size and clearing; `game.about`: the store's text (`trailers/store/about.rs`) |
//! | `plain_text` | the store's HTML as plain text, bounded (`game.about`) |
//! | `media_plan` | which picture of each kind a game shows, its sources in order, and how the kinds that come by address are downloaded: one table |
//! | `steam_art` | Steam's own pictures for the player's Steam games that lack them: appinfo's names become `steam-store` wants on Steam's CDN, and where each logo sits |
//! | `store_media` | the pictures stores publish at an address (Epic's covers, later Steam's CDN): a queue of (owner, URL, kind, game), each owner on its own hosts (a plugin's `media_hosts`, or the daemon's fixed ones), downloaded in the background, given to the window as local files |
//! | `settings` | `settings.get` / `settings.set`: the allowlist's keys in the database; the network switch of trailers |
//! | `trust` | what the daemon takes of a provider's word about saves: `<root>`, `<base>`, Steam Cloud entries, account ids |
//! | `log` | `logs/daemon.log`, lines without paths, titles or account names |

#![forbid(unsafe_code)]

pub mod accounts;
pub mod config;
pub mod epic;
pub mod folder;
pub mod identify;
pub mod install;
pub mod launch;
pub mod library;
pub mod live;
pub mod log;
pub mod ludusavi;
pub mod ludusavi_index;
pub mod manual;
pub mod media_plan;
pub mod methods;
pub mod plain_text;
pub mod plugins;
pub mod quiet;
pub mod save_sources;
pub mod serve;
pub mod settings;
pub mod steam_art;
pub mod store_media;
pub mod trailers;
pub mod trust;

pub use config::{Config, EpicRuns, SteamRuns};
pub use launch::LaunchWorld;
pub use quiet::NoQuiet;
pub use serve::{
    Outcome, Outside, run, run_until, run_with, run_with_installs, run_with_launch, run_with_parts,
};

/// Exit codes of the program.
pub mod exit {
    pub const STOPPED: i32 = 0;
    pub const USAGE: i32 = 2;
    pub const ALREADY_RUNNING: i32 = 3;
    pub const FAILED: i32 = 4;
}
