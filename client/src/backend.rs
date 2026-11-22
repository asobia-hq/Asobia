//! `Backend`: the window's one Rust object in QML. It is the list model behind the library
//! grid and the door to the daemon (through `daemon_link`, on a background thread).
//!
//! Ported from the prototype's `GameLibrary` (`experiments/qt-material-ui/src/bridge.rs`):
//! the same roles, the same filter, sort and row diff, so the approved grid behaves the same.
//! What changed: the data comes from the daemon protocol instead of a Steam scan, games are
//! keyed by their string id, and a trailer is a location the daemon gives (`trailer` role).
//!
//! Later this splits into the bridge objects of the client plan (`Session`, `LibraryModel`,
//! `GameView`, ...); one object is enough for the skeleton.

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++Qt" {
        include!(<QtCore/QAbstractListModel>);
        #[qobject]
        type QAbstractListModel;
    }

    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qmodelindex.h");
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qhash.h");
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qstringlist.h");
        type QStringList = cxx_qt_lib::QStringList;
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        // "idle", "connecting", "ready" or "failed".
        #[qproperty(QString, status)]
        // Machine key of the last failure ("link.connect_failed", "rpc.internal", ...).
        #[qproperty(QString, error_kind, cxx_name = "errorKind")]
        // Name of the daemon that answered core.hello.
        #[qproperty(QString, server_name, cxx_name = "serverName")]
        // Rows shown / rows in the library.
        #[qproperty(i32, count)]
        #[qproperty(i32, total)]
        // The most recently played game: the window opens in its colours.
        #[qproperty(QString, start_id, cxx_name = "startId")]
        #[qproperty(QString, start_name, cxx_name = "startName")]
        // Dynamic scheme variant: content (default), tonalspot, vibrant, expressive, fidelity.
        #[qproperty(QString, variant)]
        // The stores (provider ids) the library has games from, the most games first: the
        // filter sheet's store options come from here, not from a list in the window.
        #[qproperty(QStringList, stores)]
        // The store accounts (the daemon's keys) the library's games have, the most games
        // first: the filter sheet's account options.
        #[qproperty(QStringList, accounts)]
        // The daemon opens a store's download (`game.install`, protocol 1.1).
        #[qproperty(bool, can_install, cxx_name = "canInstall")]
        // The daemon looks trailers up online (`game.trailer`, protocol 1.1).
        #[qproperty(bool, can_trailers, cxx_name = "canTrailers")]
        type Backend = super::BackendRust;
    }

    impl cxx_qt::Threading for Backend {}

    unsafe extern "RustQt" {
        /// The library arrived (status "ready") or loading failed (status "failed").
        #[qsignal]
        fn loaded(self: Pin<&mut Backend>);

        /// What `requestTrailer` learnt, each time it changes: `state` "pending" (nothing to
        /// play yet), "partial" (`url` plays while the rest downloads), "complete" (`url` is
        /// the whole trailer) or "none" (no trailer, or the download failed: the window shows
        /// the cover). `url` is a URL the player may open, "" with "pending" and "none";
        /// `progress` 0 to 100 while it downloads, -1 when unknown.
        #[qsignal]
        #[cxx_name = "trailerState"]
        fn trailer_state(
            self: Pin<&mut Backend>,
            id: QString,
            url: QString,
            state: QString,
            progress: i32,
        );

        /// The answer to `install`: `error_kind` is "" when the store's download was opened,
        /// else the machine key the window translates.
        #[qsignal]
        #[cxx_name = "installFinished"]
        fn install_finished(self: Pin<&mut Backend>, id: QString, error_kind: QString);

        /// The colour of a game's cover is known (or known to be missing): `requestScheme`
        /// answers for it now.
        #[qsignal]
        #[cxx_name = "schemeReady"]
        fn scheme_ready(self: Pin<&mut Backend>, game_id: QString);
    }

    extern "RustQt" {
        /// Connects to the daemon and fetches the library in the background; ends with
        /// `loaded`.
        #[qinvokable]
        fn load(self: Pin<&mut Backend>);

        /// Search text + filters + sort (see `library_rows` for the values). `stores` are the
        /// provider ids to show, `accounts` the account keys; empty shows every store, every
        /// account.
        #[qinvokable]
        #[cxx_name = "setFilter"]
        fn set_filter(
            self: Pin<&mut Backend>,
            query: &QString,
            flags: i32,
            stores: &QStringList,
            accounts: &QStringList,
            sort: i32,
        );

        /// How many games `setFilter` with these values would show, without showing them
        /// (the filter sheet's "Show N games").
        #[qinvokable]
        #[cxx_name = "countMatching"]
        fn count_matching(
            self: &Backend,
            query: &QString,
            flags: i32,
            stores: &QStringList,
            accounts: &QStringList,
        ) -> i32;

        /// The daemon's name of a store in `stores` (plain text), "" when it sent none.
        #[qinvokable]
        #[cxx_name = "storeName"]
        fn store_name(self: &Backend, id: &QString) -> QString;

        /// The name of an account in `accounts` (plain text), "" when the daemon sent none.
        #[qinvokable]
        #[cxx_name = "accountName"]
        fn account_name(self: &Backend, key: &QString) -> QString;

        /// The accounts of a game, one line each, played ones first:
        /// `<1 played | 0>\t<seconds>\t<name>` (names are one plain line, see
        /// `library_rows::account_name`). "" for none or an unknown id.
        #[qinvokable]
        #[cxx_name = "gameAccounts"]
        fn game_accounts(self: &Backend, id: &QString) -> QString;

        /// 1 when the game is installed, 0 when not, -1 for an unknown id.
        #[qinvokable]
        #[cxx_name = "isInstalled"]
        fn is_installed(self: &Backend, id: &QString) -> i32;

        /// Asks the daemon to open the store's download of a game that is not installed
        /// (`game.install`); ends with `installFinished`. Only on the user's press.
        #[qinvokable]
        fn install(self: Pin<&mut Backend>, id: &QString);

        /// Asks the daemon for the game's trailer (`game.trailer`, when the game page opens);
        /// follows it with `trailerState` until it is complete or none. A complete answer
        /// already in hand comes at once.
        #[qinvokable]
        #[cxx_name = "requestTrailer"]
        fn request_trailer(self: Pin<&mut Backend>, id: &QString);

        /// Packed M3 scheme of the game (see `scheme.rs`), "" for an unknown id, and "" while
        /// the colour of its cover is being worked out: `schemeReady` follows.
        #[qinvokable]
        #[cxx_name = "requestScheme"]
        fn request_scheme(self: Pin<&mut Backend>, id: &QString) -> QString;

        /// Where the game's colour comes from: "daemon", "cover", "hue" (its own hue: no cover,
        /// or the cover gave none), "pending" (the cover is on its way, or not asked for yet),
        /// "" for an unknown id.
        #[qinvokable]
        #[cxx_name = "seedSource"]
        fn seed_source(self: &Backend, id: &QString) -> QString;

        /// Packed scheme of the brand colour.
        #[qinvokable]
        #[cxx_name = "brandScheme"]
        fn brand_scheme(self: &Backend) -> QString;

        /// Switches to the next scheme variant; returns its name.
        #[qinvokable]
        #[cxx_name = "cycleVariant"]
        fn cycle_variant(self: Pin<&mut Backend>) -> QString;

        /// Row of the game among the shown rows, -1 when hidden or unknown.
        #[qinvokable]
        #[cxx_name = "indexOf"]
        fn index_of(self: &Backend, id: &QString) -> i32;

        #[qinvokable]
        fn env(self: &Backend, name: &QString) -> QString;

        /// One line to stderr (and to `ASOBIA_LOG`, see `main.rs`).
        #[qinvokable]
        fn log(self: &Backend, message: &QString);

        /// Smoke test only (`ASOBIA_SMOKE=1`; otherwise it does nothing): types one key
        /// into the window, with Qt key and modifier codes.
        #[qinvokable]
        #[cxx_name = "smokeKey"]
        fn smoke_key(self: &Backend, key: i32, modifiers: i32);

        /// Smoke test only (`ASOBIA_SMOKE=1`; otherwise it does nothing): one mouse event at
        /// `x`, `y` in window coordinates; `kind` 0 moves (no button held), 1 presses the
        /// left button, 2 releases it, 3 moves with the left button held, 4 is the second press
        /// of a double click.
        #[qinvokable]
        #[cxx_name = "smokePointer"]
        fn smoke_pointer(self: &Backend, kind: i32, x: f64, y: f64);

        /// Smoke test only (`ASOBIA_SMOKE=1`; otherwise it does nothing): one wheel event at
        /// `x`, `y` in window coordinates; `angle` in eighths of a degree (a mouse notch is
        /// 120), `pixels` as a precision touchpad gives them (0 for a mouse), Qt modifiers.
        #[qinvokable]
        #[cxx_name = "smokeWheel"]
        fn smoke_wheel(self: &Backend, x: f64, y: f64, angle: i32, pixels: i32, modifiers: i32);

        /// Smoke test only (`ASOBIA_SMOKE=1`; otherwise -1): the colour the window shows at
        /// `x`, `y` in window coordinates, as 0xRRGGBB, rendered now.
        #[qinvokable]
        #[cxx_name = "smokePixel"]
        fn smoke_pixel(self: &Backend, x: f64, y: f64) -> i32;

        /// Smoke test only (`ASOBIA_SMOKE=1`; otherwise false): renders the window and saves
        /// the part `x`, `y`, `w`, `h` (window coordinates) to the PNG file `path`, each pixel
        /// blown up `zoom` times (nearest neighbour, to see single pixels). A hidden window is
        /// rendered offscreen by the graphics API in use (QQuickWindow::grabWindow), so this
        /// also shows the GPU renderers' output headless.
        #[qinvokable]
        #[cxx_name = "smokeGrab"]
        fn smoke_grab(
            self: &Backend,
            path: &QString,
            x: f64,
            y: f64,
            w: f64,
            h: f64,
            zoom: i32,
        ) -> bool;

        /// Smoke test only (`ASOBIA_SMOKE=1`; otherwise -1): the process's private memory in
        /// MB, to see leaks over repeated cycles.
        #[qinvokable]
        #[cxx_name = "smokeMemoryMb"]
        fn smoke_memory_mb(self: &Backend) -> f64;

        /// Smoke test only (`ASOBIA_SMOKE=1`; otherwise -1): how many threads the process has
        /// (a video decoder that was not freed keeps its threads).
        #[qinvokable]
        #[cxx_name = "smokeThreads"]
        fn smoke_threads(self: &Backend) -> i32;
    }

    extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Backend>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Backend>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Backend>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Backend>);
        #[inherit]
        #[cxx_name = "beginMoveRows"]
        unsafe fn begin_move_rows(
            self: Pin<&mut Backend>,
            source_parent: &QModelIndex,
            source_first: i32,
            source_last: i32,
            destination_parent: &QModelIndex,
            destination_child: i32,
        ) -> bool;
        #[inherit]
        #[cxx_name = "endMoveRows"]
        unsafe fn end_move_rows(self: Pin<&mut Backend>);
        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut Backend>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut Backend>);
    }

    extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Backend, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Backend) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Backend, parent: &QModelIndex) -> i32;
    }
}

use core::pin::Pin;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QStringList, QVariant,
};

use material_colors::color::Argb;

use crate::cover_seed::{self, SeedWorker};
use crate::daemon_link::{self, Link, TrailerState};
use crate::library_rows::{self, Filter, Row, SORT_BY_NAME};
use crate::scheme;

/// The most remove and insert batches a filter change is shown with; more make a reset.
const MAX_DIFF_BATCHES: usize = 200;

/// The most row moves a sort change is shown with; more make a reset (and the entrance wave).
///
/// Measured 18.11.2026 (smoke test, software rendering, the big fake library at 250 to 30000
/// games): the grid takes a sort as moves in about 15 ms plus 35 us a move (730 moves 32 ms,
/// 1500 moves 55 ms, 2900 moves 110 ms), rising with the moves; a reset costs 80 to 150 ms
/// whatever the size, as every card in view is built again. Working the moves out costs up to
/// 22 ms more in a library of 30000 games. Up to 2000 moves the cards fly and the change is
/// still quicker than the reset it replaces; a library of thousands of games in a new,
/// scattered order (30000 games: about as many moves) is reset and stays as quick as before.
const MAX_SORT_MOVES: usize = 2000;

const ROLE_ID: i32 = 0x0101;
const ROLE_NAME: i32 = 0x0102;
const ROLE_COVER: i32 = 0x0103;
const ROLE_INSTALLED: i32 = 0x0104;
const ROLE_PLAYTIME: i32 = 0x0105;
const ROLE_LAST_PLAYED: i32 = 0x0106;
const ROLE_HUE: i32 = 0x0107;
const ROLE_PROTECTION: i32 = 0x0108;
const ROLE_PROVIDER: i32 = 0x0109;
const ROLE_PROVIDER_NAME: i32 = 0x010A;
const ROLE_TRAILER: i32 = 0x010B;

unsafe extern "C" {
    /// `cpp/app_support.cpp`.
    fn asobia_send_key(key: std::ffi::c_int, modifiers: std::ffi::c_int);
    /// `cpp/app_support.cpp`.
    fn asobia_send_pointer(kind: std::ffi::c_int, x: f64, y: f64);
    /// `cpp/app_support.cpp`.
    fn asobia_send_wheel(
        x: f64,
        y: f64,
        angle: std::ffi::c_int,
        pixels: std::ffi::c_int,
        modifiers: std::ffi::c_int,
    );
    /// `cpp/app_support.cpp`.
    fn asobia_pixel_at(x: f64, y: f64) -> std::ffi::c_int;
    /// `cpp/app_support.cpp`.
    fn asobia_grab(
        path: *const std::ffi::c_char,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        zoom: std::ffi::c_int,
    ) -> bool;
    /// `cpp/app_support.cpp`.
    fn asobia_private_mb() -> f64;
    /// `cpp/app_support.cpp`.
    fn asobia_thread_count() -> std::ffi::c_int;
}

pub struct BackendRust {
    status: QString,
    error_kind: QString,
    server_name: QString,
    count: i32,
    total: i32,
    start_id: QString,
    start_name: QString,
    variant: QString,
    stores: QStringList,
    accounts: QStringList,
    can_install: bool,
    can_trailers: bool,
    rows: Vec<Row>,
    /// Indices into `rows` of the rows currently exposed to QML.
    visible: Vec<usize>,
    /// The search, filters and sort the window asked for last (`setFilter`), kept so the
    /// rows that arrive later show the same view.
    query: String,
    filter: Filter,
    sort: i32,
    /// Kept open for the calls the window will make next (game page, snapshots).
    link: Option<Link>,
    /// Trailers the daemon answered this session, by game id ("" for none), so a page that
    /// opens again asks nothing. Failures are not kept: the next opening asks again.
    trailers: HashMap<String, String>,
    /// Games whose trailer is being followed now, each with its flag: set, that follower
    /// stops (the page opened again and asks anew).
    trailers_asked: HashMap<String, Arc<AtomicBool>>,
    /// Colours taken from covers, by game id, with the cover each came from (a reload with a
    /// new cover asks again). `None`: the cover gave none, the game wears its own hue.
    cover_seeds: HashMap<String, (String, Option<Argb>)>,
    /// Works covers out in the background; started on the first cover asked for.
    seed_worker: Option<SeedWorker>,
}

/// The most cover colours kept; beyond it the cache starts over (each is a few dozen bytes,
/// and only covers the window asked for are in it).
const MAX_COVER_SEEDS: usize = 4096;

/// Where a game's colour comes from now.
enum Seed {
    Daemon(Argb),
    Cover(Argb),
    Hue(Argb),
    /// The cover's colour is not known yet.
    Pending(cover_seed::Job),
}

impl Default for BackendRust {
    fn default() -> Self {
        Self {
            status: QString::from("idle"),
            error_kind: QString::default(),
            server_name: QString::default(),
            count: 0,
            total: 0,
            start_id: QString::default(),
            start_name: QString::default(),
            variant: QString::from(scheme::VARIANTS[0]),
            stores: QStringList::default(),
            accounts: QStringList::default(),
            can_install: false,
            can_trailers: false,
            rows: Vec::new(),
            visible: Vec::new(),
            query: String::new(),
            filter: Filter::default(),
            sort: SORT_BY_NAME,
            link: None,
            trailers: HashMap::new(),
            trailers_asked: HashMap::new(),
            cover_seeds: HashMap::new(),
            seed_worker: None,
        }
    }
}

/// What the background thread hands back to the Qt thread: the connection (when it could
/// be opened, kept even if the listing failed, so Try again reuses it) and the rows or the
/// error kind.
type LoadResult = (Option<Link>, Result<Vec<Row>, String>);

fn to_i32(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

fn unix_now() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// The filters as the window sends them: flags, store ids and account keys.
fn filter_of(flags: i32, stores: &QStringList, accounts: &QStringList) -> Filter {
    Filter {
        flags,
        stores: stores.iter().map(QString::to_string).collect(),
        accounts: accounts.iter().map(QString::to_string).collect(),
    }
}

impl qobject::Backend {
    pub fn load(mut self: Pin<&mut Self>) {
        if self.status.to_string() == "connecting" {
            return;
        }
        self.as_mut().set_status(QString::from("connecting"));
        // Reuse the open connection: a reload must not start another (fake) daemon.
        let existing = self.link.clone().filter(|link| !link.client.is_closed());
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("daemon link".into())
            .spawn(move || {
                let link = match existing {
                    Some(link) => Ok(link),
                    None => daemon_link::connect(),
                };
                // The window gets the key it translates; the log also the finer one.
                let failed = |e: &daemon_link::LinkError| {
                    if e.detail() != e.kind() {
                        crate::log(&format!("daemon link: {}", e.detail()));
                    }
                    e.kind()
                };
                let listing = match &link {
                    Ok(link) => daemon_link::library(link).map_err(|e| failed(&e)),
                    Err(e) => Err(failed(e)),
                };
                let rows = listing
                    .map(|list| {
                        let (rows, duplicates) = library_rows::rows(&list.games);
                        // Events newer than this seq will update the rows (next step).
                        crate::log(&format!(
                            "library: {} games at state_seq {}",
                            rows.len(),
                            list.state_seq
                        ));
                        if duplicates > 0 {
                            crate::log(&format!(
                                "library: {duplicates} duplicate game ids dropped"
                            ));
                        }
                        rows
                    })
                    .inspect_err(|kind| {
                        // Only the machine key: the display text may quote daemon data.
                        crate::log(&format!("daemon link failed: {kind}"));
                    });
                let result: LoadResult = (link.ok(), rows);
                // Err only when the Backend is already gone; then nobody waits.
                let _ = qt.queue(move |this| this.apply_load(result));
            });
        if spawned.is_err() {
            self.apply_load((None, Err("link.connect_failed".into())));
        }
    }

    fn apply_load(mut self: Pin<&mut Self>, (link, result): LoadResult) {
        if link.is_some() {
            self.as_mut().rust_mut().link = link;
        }
        let rows = match result {
            Ok(rows) => rows,
            Err(kind) => {
                self.as_mut().set_error_kind(QString::from(&kind));
                self.as_mut().set_status(QString::from("failed"));
                self.loaded();
                return;
            }
        };
        let server = self
            .link
            .as_ref()
            .map(|link| crate::plain_text(&link.hello.server.name, 64))
            .unwrap_or_default();
        let server = QString::from(&server);
        let n = rows.len();
        let start = rows
            .iter()
            .filter(|r| r.last_played > 0.0)
            .max_by(|a, b| a.last_played.total_cmp(&b.last_played))
            .map(|r| (QString::from(&r.id), QString::from(&r.name)));
        // The view the window asked for, even while the rows were still on their way.
        let view = library_rows::view(&rows, &self.query, &self.filter, self.sort, unix_now());
        let stores: QStringList = library_rows::stores(&rows)
            .into_iter()
            .map(|(id, _)| QString::from(&id))
            .collect();
        let accounts: QStringList = library_rows::accounts(&rows)
            .into_iter()
            .map(|(key, _)| QString::from(&key))
            .collect();
        let (can_install, can_trailers) = self.link.as_ref().map_or((false, false), |link| {
            (
                daemon_link::supports(link, daemon_link::FEATURE_INSTALL),
                daemon_link::supports(link, daemon_link::FEATURE_TRAILERS),
            )
        });
        // SAFETY: begin/end reset bracket the only change of the rows, on the Qt thread.
        unsafe { self.as_mut().begin_reset_model() };
        {
            let mut r = self.as_mut().rust_mut();
            r.rows = rows;
            r.visible = view.visible;
        }
        // SAFETY: see begin_reset_model above.
        unsafe { self.as_mut().end_reset_model() };
        self.as_mut().set_total(to_i32(n));
        self.as_mut().set_stores(stores);
        self.as_mut().set_accounts(accounts);
        self.as_mut().set_can_install(can_install);
        self.as_mut().set_can_trailers(can_trailers);
        let count = to_i32(self.visible.len());
        self.as_mut().set_count(count);
        self.as_mut().set_error_kind(QString::default());
        if let Some((id, name)) = start {
            self.as_mut().set_start_id(id);
            self.as_mut().set_start_name(name);
        }
        self.as_mut().set_server_name(server);
        self.as_mut().set_status(QString::from("ready"));
        self.loaded();
    }

    pub fn set_filter(
        mut self: Pin<&mut Self>,
        query: &QString,
        flags: i32,
        stores: &QStringList,
        accounts: &QStringList,
        sort: i32,
    ) {
        let query = query.to_string();
        let filter = filter_of(flags, stores, accounts);
        let view = library_rows::view(&self.rows, &query, &filter, sort, unix_now());
        // The cards glide to their new places when the change comes in a few pieces; a change
        // in thousands of pieces (one of two alternating stores in a big library) took seconds
        // as model signals, and is a reset instead, like a new order.
        let small_change = library_rows::diff_batches(&self.visible, &view.visible, &view.rank)
            <= MAX_DIFF_BATCHES;
        let same_order = self.sort == sort;
        {
            let mut r = self.as_mut().rust_mut();
            r.query = query;
            r.filter = filter;
            r.sort = sort;
        }
        let moves = if same_order {
            None
        } else {
            library_rows::sort_moves(&self.visible, &view.visible, MAX_SORT_MOVES)
        };
        if same_order && small_change {
            self.as_mut().apply_diff(view.visible, &view.rank);
        } else if let Some(moves) = moves {
            // A new sort of the same rows: every card in view flies to its new place.
            self.as_mut().apply_moves(&moves, view.visible);
        } else {
            // Too many pieces, or a new order of other rows: reset, and the grid plays its
            // entrance wave.
            self.as_mut().reset_visible(view.visible);
        }
        let count = to_i32(self.visible.len());
        self.as_mut().set_count(count);
    }

    fn reset_visible(mut self: Pin<&mut Self>, visible: Vec<usize>) {
        // SAFETY: begin/end reset bracket the change of `visible`, on the Qt thread.
        unsafe { self.as_mut().begin_reset_model() };
        self.as_mut().rust_mut().visible = visible;
        // SAFETY: see above.
        unsafe { self.as_mut().end_reset_model() };
    }

    /// Moves the shown rows, one model move per [`library_rows::Move`], into `new` (the same
    /// rows in the order the moves make).
    fn apply_moves(mut self: Pin<&mut Self>, moves: &[library_rows::Move], new: Vec<usize>) {
        let root = QModelIndex::default();
        crate::log(&format!(
            "library: a new sort in {} row moves of {} rows",
            moves.len(),
            new.len()
        ));
        for &m in moves {
            let last = to_i32(m.first + m.count) - 1;
            // SAFETY: rows first..=last exist and `to` is outside them (sort_moves); the move
            // of `visible` below is exactly what begin/end announce.
            let ok = unsafe {
                self.as_mut()
                    .begin_move_rows(&root, to_i32(m.first), last, &root, to_i32(m.to))
            };
            if !ok {
                // Qt refused the move (it never should): show the new order as a new list.
                crate::log("library: a sort move was refused; the grid starts over");
                self.as_mut().reset_visible(new);
                return;
            }
            library_rows::apply_move(&mut self.as_mut().rust_mut().visible, m);
            // SAFETY: see begin_move_rows above.
            unsafe { self.as_mut().end_move_rows() };
        }
        debug_assert!(self.visible == new);
    }

    /// Turns the shown rows into `new` with the fewest contiguous remove and insert batches.
    /// Both lists are ordered by `rank`, so one merge walk is enough.
    fn apply_diff(mut self: Pin<&mut Self>, new: Vec<usize>, rank: &[usize]) {
        let root = QModelIndex::default();
        let (mut i, mut j) = (0usize, 0usize);
        loop {
            let cur_len = self.visible.len();
            if i >= cur_len && j >= new.len() {
                break;
            }
            if i < cur_len && j < new.len() && self.visible[i] == new[j] {
                i += 1;
                j += 1;
                continue;
            }
            let remove = j >= new.len() || (i < cur_len && rank[self.visible[i]] < rank[new[j]]);
            if remove {
                let mut end = i;
                while end < cur_len && (j >= new.len() || rank[self.visible[end]] < rank[new[j]]) {
                    end += 1;
                }
                // SAFETY: rows i..end exist; begin/end bracket exactly their removal.
                unsafe {
                    self.as_mut()
                        .begin_remove_rows(&root, to_i32(i), to_i32(end) - 1)
                };
                self.as_mut().rust_mut().visible.drain(i..end);
                // SAFETY: see above.
                unsafe { self.as_mut().end_remove_rows() };
            } else {
                let mut end = j;
                while end < new.len() && (i >= cur_len || rank[new[end]] < rank[self.visible[i]]) {
                    end += 1;
                }
                let n = end - j;
                // SAFETY: begin/end bracket exactly the insertion of n rows at i.
                unsafe {
                    self.as_mut()
                        .begin_insert_rows(&root, to_i32(i), to_i32(i + n) - 1)
                };
                self.as_mut()
                    .rust_mut()
                    .visible
                    .splice(i..i, new[j..end].iter().copied());
                // SAFETY: see above.
                unsafe { self.as_mut().end_insert_rows() };
                i += n;
                j = end;
            }
        }
    }

    /// The daemon's colour, else the cover's (worked out once, in the background), else the
    /// game's own hue. A game with a cover never gets its hue while the cover is on its way:
    /// the window keeps the colours it has until `schemeReady`.
    fn seed_of(&self, id: &str) -> Option<Seed> {
        let row = self.rows.iter().find(|r| r.id == id)?;
        let hue = || Seed::Hue(scheme::hue_seed(row.hue));
        Some(match row.seed {
            Some(seed) => Seed::Daemon(seed),
            None if row.cover.is_empty() => hue(),
            None => match self.cover_seeds.get(id) {
                Some((cover, seed)) if *cover == row.cover => seed.map_or_else(hue, Seed::Cover),
                _ => Seed::Pending(cover_seed::Job {
                    id: row.id.clone(),
                    cover: row.cover.clone(),
                }),
            },
        })
    }

    pub fn request_scheme(mut self: Pin<&mut Self>, id: &QString) -> QString {
        let seed = match self.seed_of(&id.to_string()) {
            None => return QString::default(),
            Some(Seed::Pending(job)) => {
                self.as_mut().ask_for_cover(job);
                return QString::default();
            }
            Some(Seed::Daemon(seed) | Seed::Cover(seed) | Seed::Hue(seed)) => seed,
        };
        let variant = scheme::variant_by_name(&self.variant.to_string());
        QString::from(&scheme::pack(seed, &variant))
    }

    pub fn seed_source(&self, id: &QString) -> QString {
        QString::from(match self.seed_of(&id.to_string()) {
            None => "",
            Some(Seed::Daemon(_)) => "daemon",
            Some(Seed::Cover(_)) => "cover",
            Some(Seed::Hue(_)) => "hue",
            Some(Seed::Pending(_)) => "pending",
        })
    }

    /// Hands a cover to the worker (started on the first one). Asking again for one already
    /// on its way only moves it to the front.
    fn ask_for_cover(mut self: Pin<&mut Self>, job: cover_seed::Job) {
        if self.seed_worker.is_none() {
            let qt = self.qt_thread();
            let worker = SeedWorker::start(move |outcome| {
                // Err only when the Backend is already gone; then nobody waits.
                let _ = qt.queue(move |this| this.cover_done(outcome));
            });
            if worker.is_none() {
                crate::log("scheme: no thread for cover colours; games wear their own hues");
            }
            self.as_mut().rust_mut().seed_worker = worker;
        }
        match &self.seed_worker {
            Some(worker) => worker.request(job),
            None => {
                // No worker: the game wears its own hue, as if the cover had no colour.
                let id = QString::from(&job.id);
                self.as_mut()
                    .rust_mut()
                    .cover_seeds
                    .insert(job.id, (job.cover, None));
                self.as_mut().scheme_ready(id);
            }
        }
    }

    fn cover_done(mut self: Pin<&mut Self>, outcome: cover_seed::Outcome) {
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
        // Never the path or the title: the cost, the sample's size and the result.
        let total = ms(outcome.decode + outcome.quantize);
        match outcome.seed {
            Ok(seed) => crate::log(&format!(
                "scheme: cover colour #{:02x}{:02x}{:02x} in {total:.1} ms (read and decode \
                 {:.1} ms to {}x{} px, quantize and score {:.1} ms)",
                seed.red,
                seed.green,
                seed.blue,
                ms(outcome.decode),
                outcome.sample.0,
                outcome.sample.1,
                ms(outcome.quantize)
            )),
            Err(e) => crate::log(&format!(
                "scheme: the cover gave no colour ({}, {total:.1} ms); the game wears its own hue",
                e.kind()
            )),
        }
        let id = QString::from(&outcome.id);
        {
            let mut r = self.as_mut().rust_mut();
            if r.cover_seeds.len() >= MAX_COVER_SEEDS {
                r.cover_seeds.clear();
            }
            r.cover_seeds
                .insert(outcome.id, (outcome.cover, outcome.seed.ok()));
        }
        self.as_mut().scheme_ready(id);
    }

    pub fn brand_scheme(&self) -> QString {
        let variant = scheme::variant_by_name(&self.variant.to_string());
        QString::from(&scheme::pack(scheme::brand_seed(), &variant))
    }

    pub fn cycle_variant(mut self: Pin<&mut Self>) -> QString {
        let next = QString::from(scheme::next_variant(&self.variant.to_string()));
        self.as_mut().set_variant(next.clone());
        next
    }

    pub fn index_of(&self, id: &QString) -> i32 {
        let id = id.to_string();
        self.visible
            .iter()
            .position(|&i| self.rows[i].id == id)
            .map_or(-1, to_i32)
    }

    /// Only `ASOBIA_*` variables: QML has no business reading the rest of the environment.
    pub fn env(&self, name: &QString) -> QString {
        let name = name.to_string();
        if !name.starts_with("ASOBIA_") {
            return QString::default();
        }
        QString::from(&std::env::var(name).unwrap_or_default())
    }

    pub fn smoke_key(&self, key: i32, modifiers: i32) {
        if std::env::var("ASOBIA_SMOKE").as_deref() == Ok("1") {
            // SAFETY: a plain Qt call on the GUI thread (QML calls this).
            unsafe { asobia_send_key(key, modifiers) };
        }
    }

    pub fn smoke_pointer(&self, kind: i32, x: f64, y: f64) {
        if std::env::var("ASOBIA_SMOKE").as_deref() == Ok("1") {
            // SAFETY: a plain Qt call on the GUI thread (QML calls this).
            unsafe { asobia_send_pointer(kind, x, y) };
        }
    }

    pub fn smoke_wheel(&self, x: f64, y: f64, angle: i32, pixels: i32, modifiers: i32) {
        if std::env::var("ASOBIA_SMOKE").as_deref() == Ok("1") {
            // SAFETY: a plain Qt call on the GUI thread (QML calls this).
            unsafe { asobia_send_wheel(x, y, angle, pixels, modifiers) };
        }
    }

    pub fn smoke_pixel(&self, x: f64, y: f64) -> i32 {
        if std::env::var("ASOBIA_SMOKE").as_deref() != Ok("1") {
            return -1;
        }
        // SAFETY: a plain Qt call on the GUI thread (QML calls this).
        unsafe { asobia_pixel_at(x, y) }
    }

    pub fn smoke_grab(&self, path: &QString, x: f64, y: f64, w: f64, h: f64, zoom: i32) -> bool {
        if std::env::var("ASOBIA_SMOKE").as_deref() != Ok("1") {
            return false;
        }
        let Ok(path) = std::ffi::CString::new(path.to_string()) else {
            return false;
        };
        // SAFETY: a NUL-terminated string that outlives the call; a plain Qt call on the GUI
        // thread (QML calls this).
        unsafe { asobia_grab(path.as_ptr(), x, y, w, h, zoom) }
    }

    pub fn smoke_memory_mb(&self) -> f64 {
        if std::env::var("ASOBIA_SMOKE").as_deref() != Ok("1") {
            return -1.0;
        }
        // SAFETY: a plain system query, no arguments.
        unsafe { asobia_private_mb() }
    }

    pub fn smoke_threads(&self) -> i32 {
        if std::env::var("ASOBIA_SMOKE").as_deref() != Ok("1") {
            return -1;
        }
        // SAFETY: a plain system query, no arguments.
        unsafe { asobia_thread_count() }
    }

    pub fn count_matching(
        &self,
        query: &QString,
        flags: i32,
        stores: &QStringList,
        accounts: &QStringList,
    ) -> i32 {
        let filter = filter_of(flags, stores, accounts);
        to_i32(library_rows::count(
            &self.rows,
            &query.to_string(),
            &filter,
            unix_now(),
        ))
    }

    pub fn store_name(&self, id: &QString) -> QString {
        let id = id.to_string();
        self.rows
            .iter()
            .find(|r| r.provider == id && !r.provider_name.is_empty())
            .map(|r| QString::from(&r.provider_name))
            .unwrap_or_default()
    }

    pub fn account_name(&self, key: &QString) -> QString {
        let key = key.to_string();
        self.rows
            .iter()
            .flat_map(|r| &r.accounts)
            .find(|a| a.key == key && !a.name.is_empty())
            .map(|a| QString::from(&a.name))
            .unwrap_or_default()
    }

    pub fn game_accounts(&self, id: &QString) -> QString {
        let id = id.to_string();
        let Some(row) = self.rows.iter().find(|r| r.id == id) else {
            return QString::default();
        };
        let lines: Vec<String> = row
            .accounts
            .iter()
            .map(|a| format!("{}\t{}\t{}", u8::from(a.played), a.playtime_s, a.name))
            .collect();
        QString::from(&lines.join("\n"))
    }

    pub fn is_installed(&self, id: &QString) -> i32 {
        let id = id.to_string();
        self.rows
            .iter()
            .find(|r| r.id == id)
            .map_or(-1, |r| i32::from(r.installed))
    }

    pub fn install(self: Pin<&mut Self>, id: &QString) {
        let qid = id.clone();
        let id = id.to_string();
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_install);
        let Some(link) = link else {
            self.install_finished(qid, QString::from("link.unsupported"));
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("game install".into())
            .spawn(move || {
                let kind = match daemon_link::install(&link, &id) {
                    Ok(()) => String::new(),
                    Err(e) => e.kind(),
                };
                if !kind.is_empty() {
                    crate::log(&format!("install failed: {kind}"));
                }
                let _ = qt.queue(move |this| this.install_finished(qid, QString::from(&kind)));
            });
        if spawned.is_err() {
            crate::log("install: the thread could not start");
        }
    }

    pub fn request_trailer(mut self: Pin<&mut Self>, id: &QString) {
        let qid = id.clone();
        let id = id.to_string();
        if let Some(url) = self.trailers.get(&id).cloned() {
            let state = if url.is_empty() { "none" } else { "complete" };
            self.trailer_state(qid, QString::from(&url), QString::from(state), -1);
            return;
        }
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_trailers);
        let Some(link) = link else {
            self.trailer_state(qid, QString::default(), QString::from("none"), -1);
            return;
        };
        // A page opened again while the trailer still downloads asks anew: the daemon hands
        // each answer a view of its own that starts at the beginning. The earlier follower
        // stops at its next look.
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(earlier) = self
            .as_mut()
            .rust_mut()
            .trailers_asked
            .insert(id.clone(), Arc::clone(&stop))
        {
            earlier.store(true, Ordering::Release);
        }
        let qt = self.qt_thread();
        let asked = id.clone();
        let spawned = std::thread::Builder::new()
            .name("game trailer".into())
            .spawn(move || {
                // Only a location the window plays (`trailer_url`); anything else is none.
                let shown = |state: &TrailerState| -> (String, &'static str, i32) {
                    let percent = |p: &Option<u8>| p.map_or(-1, i32::from);
                    let url = |path: &str| library_rows::trailer_url(path).unwrap_or_default();
                    match state {
                        TrailerState::Pending(p) => (String::new(), "pending", percent(p)),
                        TrailerState::Partial { path, progress } => match url(path) {
                            u if u.is_empty() => (u, "none", -1),
                            u => (u, "partial", percent(progress)),
                        },
                        TrailerState::Complete(path) => match url(path) {
                            u if u.is_empty() => (u, "none", -1),
                            u => (u, "complete", -1),
                        },
                        TrailerState::None => (String::new(), "none", -1),
                    }
                };
                let send = |shown: (String, &'static str, i32), keep: bool| {
                    let (id, qid, stop) = (id.clone(), qid.clone(), Arc::clone(&stop));
                    let _ = qt.queue(move |mut this| {
                        if stop.load(Ordering::Acquire) {
                            return;
                        }
                        let (url, state, progress) = shown;
                        if keep {
                            this.as_mut().rust_mut().trailers_asked.remove(&id);
                            if state != "pending" && state != "partial" {
                                this.as_mut().rust_mut().trailers.insert(id, url.clone());
                            }
                        }
                        this.trailer_state(
                            qid,
                            QString::from(&url),
                            QString::from(state),
                            progress,
                        );
                    });
                };
                let mut report = |state: &TrailerState| {
                    if !stop.load(Ordering::Acquire) {
                        send(shown(state), false);
                    }
                };
                let stopped = || stop.load(Ordering::Acquire);
                match daemon_link::follow_trailer(
                    &link,
                    &id,
                    daemon_link::TRAILER_WAIT,
                    &stopped,
                    &mut report,
                ) {
                    // Complete or none is kept for the session (a page opened again asks
                    // nothing); anything else asks again next time.
                    Ok(last) if last.is_final() => send(shown(&last), true),
                    Ok(_) => {
                        let id = id.clone();
                        let stop = Arc::clone(&stop);
                        let _ = qt.queue(move |mut this| {
                            if !stop.load(Ordering::Acquire) {
                                this.as_mut().rust_mut().trailers_asked.remove(&id);
                            }
                        });
                    }
                    Err(e) => {
                        // The machine key only: no game id, no URL. The window shows the cover.
                        crate::log(&format!("trailer lookup failed: {}", e.kind()));
                        let id = id.clone();
                        let (qid, stop) = (qid.clone(), Arc::clone(&stop));
                        let _ = qt.queue(move |mut this| {
                            if stop.load(Ordering::Acquire) {
                                return;
                            }
                            this.as_mut().rust_mut().trailers_asked.remove(&id);
                            this.trailer_state(qid, QString::default(), QString::from("none"), -1);
                        });
                    }
                }
            });
        if spawned.is_err() {
            self.as_mut().rust_mut().trailers_asked.remove(&asked);
        }
    }

    pub fn log(&self, message: &QString) {
        crate::log(&message.to_string());
    }

    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(row) = usize::try_from(index.row())
            .ok()
            .and_then(|r| self.visible.get(r))
            .and_then(|&i| self.rows.get(i))
        else {
            return QVariant::default();
        };
        match role {
            ROLE_ID => QVariant::from(&QString::from(&row.id)),
            ROLE_NAME => QVariant::from(&QString::from(&row.name)),
            // A local picture as a `file:` URL, or "" for the generated cover.
            ROLE_COVER => QVariant::from(&QString::from(&row.cover)),
            ROLE_INSTALLED => QVariant::from(&row.installed),
            ROLE_PLAYTIME => QVariant::from(&(row.playtime_s as f64)),
            ROLE_LAST_PLAYED => QVariant::from(&row.last_played),
            ROLE_HUE => QVariant::from(&row.hue),
            ROLE_PROTECTION => QVariant::from(&QString::from(row.protection)),
            ROLE_PROVIDER => QVariant::from(&QString::from(&row.provider)),
            ROLE_PROVIDER_NAME => QVariant::from(&QString::from(&row.provider_name)),
            ROLE_TRAILER => QVariant::from(&QString::from(&row.trailer)),
            _ => QVariant::default(),
        }
    }

    pub fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in [
            (ROLE_ID, "gameId"),
            (ROLE_NAME, "name"),
            (ROLE_COVER, "cover"),
            (ROLE_INSTALLED, "installed"),
            (ROLE_PLAYTIME, "playtime"),
            (ROLE_LAST_PLAYED, "lastPlayed"),
            (ROLE_HUE, "hue"),
            (ROLE_PROTECTION, "protection"),
            (ROLE_PROVIDER, "provider"),
            (ROLE_PROVIDER_NAME, "providerName"),
            (ROLE_TRAILER, "trailer"),
        ] {
            roles.insert(role, QByteArray::from(name));
        }
        roles
    }

    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        to_i32(self.visible.len())
    }
}
