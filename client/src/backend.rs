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
        include!("cxx-qt-lib/qlist.h");
        type QList_f64 = cxx_qt_lib::QList<f64>;
        type QList_i32 = cxx_qt_lib::QList<i32>;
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
        // Rows shown / rows in the library. The games the user hid or removed are out of
        // the library (the "show hidden" filter brings a hidden one back), so `count` meets
        // `total` with nothing chosen, as the filter sheet's "Show N games" does.
        #[qproperty(i32, count)]
        #[qproperty(i32, total)]
        // The most recently played game: the window opens in its colours.
        #[qproperty(QString, start_id, cxx_name = "startId")]
        #[qproperty(QString, start_name, cxx_name = "startName")]
        // The game whose hero art is sampled for the game page's spot (`heroShade`,
        // `heroBusy`); a change means a new sample.
        #[qproperty(QString, hero_sample_id, cxx_name = "heroSampleId")]
        // The game whose logo's margins are known (`logoTrim`).
        #[qproperty(QString, logo_trim_id, cxx_name = "logoTrimId")]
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
        // The daemon downloads the games of every store but Steam itself (protocol 1.16, feature
        // `installs`): their Download queues a job, and the jobs show (`installJobs`).
        #[qproperty(bool, can_queue, cxx_name = "canQueue")]
        // The daemon answers the Download dialog's questions (`installs.plan` and
        // `installs.start`, draft, feature `install_plan`): disks, folder, sizes.
        #[qproperty(bool, can_plan, cxx_name = "canPlan")]
        // The jobs of Asobia's own downloads as one JSON array, in the order they came
        // (`install_link::to_json`: job, game, verb, state, stage, done, total, rate, eta,
        // error). "[]" without them.
        #[qproperty(QString, install_jobs, cxx_name = "installJobs")]
        // The daemon signs Epic accounts in through legendary (protocol 1.17, feature
        // `epic_accounts`): the settings' "Epic accounts".
        #[qproperty(bool, can_epic, cxx_name = "canEpic")]
        // The daemon also signs Epic in through the browser, with a code the player pastes
        // (protocol 1.18, feature `epic_sign_in_ways`): the dialog offers that way too.
        #[qproperty(bool, can_epic_ways, cxx_name = "canEpicWays")]
        // Epic's accounts, legendary and the last sign-in as one JSON object
        // (`epic_link::to_json`); "{}" without them.
        #[qproperty(QString, epic_state, cxx_name = "epicState")]
        // The daemon looks trailers up online (`game.trailer`, protocol 1.1).
        #[qproperty(bool, can_trailers, cxx_name = "canTrailers")]
        // The daemon answers `game.get` with the game page's pictures (protocol 1.3).
        #[qproperty(bool, can_details, cxx_name = "canDetails")]
        /// The daemon launches games (protocol 1.4, feature `launch`): Play calls it.
        #[qproperty(bool, can_launch, cxx_name = "canLaunch")]
        // The settings (`settings.get`, protocol 1.2) as one JSON object, every key of the
        // allowlist with a value that fits it: the daemon's, or the default. Set once per
        // load; the window keeps the values it changes itself.
        #[qproperty(QString, settings_json, cxx_name = "settingsJson")]
        // "idle" (not asked yet), "ready" (the daemon's values) or "unavailable" (no daemon,
        // or one without settings: the defaults, and changes are not kept).
        #[qproperty(QString, settings_state, cxx_name = "settingsState")]
        // The daemon sizes and clears its trailer cache (`trailers.cache.*`, protocol 1.2).
        #[qproperty(bool, can_trailer_cache, cxx_name = "canTrailerCache")]
        // The daemon adds games the user drops or picks (`library.inspect`, `library.add`,
        // protocol 1.5).
        #[qproperty(bool, can_add_games, cxx_name = "canAddGames")]
        // The daemon answers the Saves page (protocol 1.6, feature `saves`).
        #[qproperty(bool, can_saves, cxx_name = "canSaves")]
        // The daemon hides, removes and un-saves games on the window's word
        // (`game.set_hidden`, `game.remove`, `game.set_no_saves`; protocol 1.6, feature
        // `game_actions`), and lists hidden games when asked: the card menu offers it.
        #[qproperty(bool, can_game_actions, cxx_name = "canGameActions")]
        // The daemon answers the game page's History tab (`game.sessions`; protocol 1.7,
        // feature `history`).
        #[qproperty(bool, can_history, cxx_name = "canHistory")]
        // The daemon answers the game page's About tab (`game.about`; protocol 1.7, feature
        // `about`).
        #[qproperty(bool, can_about, cxx_name = "canAbout")]
        // The daemon shows a game's folder in the file manager (`game.open_folder`; protocol
        // 1.7, feature `open_folder`): the game page's folder button.
        #[qproperty(bool, can_open_folder, cxx_name = "canOpenFolder")]
        // The daemon gives the About tab's screenshots and trailers' stills as local files
        // (`game.media`; protocol 1.8, feature `media`).
        #[qproperty(bool, can_media, cxx_name = "canMedia")]
        // The daemon plays the About tab's trailers by id (`game.trailer`'s `movie`; protocol
        // 1.9, feature `movies`).
        #[qproperty(bool, can_movies, cxx_name = "canMovies")]
        // The daemon takes a trailer quality: the setting `trailers.quality`, one asked for a
        // trailer of the About tab, and it says the quality it gave (protocol 1.10, feature
        // `trailer_quality`).
        #[qproperty(bool, can_trailer_quality, cxx_name = "canTrailerQuality")]
        // The daemon plays another quality of a trailer from where the viewer is (a file that
        // starts there, `game.trailer`'s `from_ms`) and lets a download go when asked
        // (`release`; protocol 1.12, feature `trailer_switch`).
        #[qproperty(bool, can_trailer_switch, cxx_name = "canTrailerSwitch")]
        // Counts the times the library was loaded again (a scan may change which games are
        // installed): QML reads it so what depends on `isInstalled` is worked out again.
        #[qproperty(i32, library_revision, cxx_name = "libraryRevision")]
        type Backend = super::BackendRust;
    }

    impl cxx_qt::Threading for Backend {}

    unsafe extern "RustQt" {
        /// The library arrived (status "ready") or loading failed (status "failed").
        #[qsignal]
        fn loaded(self: Pin<&mut Backend>);

        /// The games changed on the daemon's side (`library.changed`) and the grid is about to
        /// start over (cards came or went), then has: the window keeps its scroll position
        /// across the two.
        #[qsignal]
        #[cxx_name = "libraryRestarting"]
        fn library_restarting(self: Pin<&mut Backend>);
        #[qsignal]
        #[cxx_name = "libraryRestarted"]
        fn library_restarted(self: Pin<&mut Backend>);

        /// What `requestTrailer` learnt, each time it changes: `state` "pending" (nothing to
        /// play yet), "partial" (`url` plays while the rest downloads), "complete" (`url` is
        /// the whole trailer), "none" (no trailer, or the download failed: the window shows
        /// the cover) or "stalled" (no news came in time: keep what plays, stop waiting).
        /// `url` is a URL the player may open, "" with "pending", "none" and "stalled";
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

        /// The answer to `requestDetails`: the hero art and the logo as URLs the window may
        /// load ("" for none, or for a location it must not load),
        /// how many save snapshots the game has and when the newest was taken (Unix seconds,
        /// 0 for none). `snapshots` is -1 when the daemon could not say (an older daemon, a
        /// failed call): the page then shows nothing about snapshots.
        #[qsignal]
        #[cxx_name = "detailsReady"]
        fn details_ready(
            self: Pin<&mut Backend>,
            id: QString,
            hero: QString,
            logo: QString,
            snapshots: i32,
            last_snapshot: f64,
        );

        /// Where the store sets the logo of `requestDetails`'s game (protocol 1.14), sent just
        /// before its `detailsReady`: "<pin>:<width %>:<height %>" with the pin one of
        /// `bottom_left`, `upper_center`, `center_center`, `bottom_center` and the logo's box
        /// in whole percent of the art (0 when the store does not say), or "" for the page's
        /// own place.
        #[qsignal]
        #[cxx_name = "logoPlaceReady"]
        fn logo_place_ready(self: Pin<&mut Backend>, id: QString, place: QString);

        /// The answer to `requestHistory`: the daemon's `game.sessions` result as compact JSON,
        /// `{"sessions":[{"started_at","ended_at"?,"played_s"}],"count","total_s","longest_s"}`
        /// (times are RFC 3339 text, the newest session first; a session without `ended_at`
        /// still runs), or `{"error":"<kind>"}` when it could not be had.
        #[qsignal]
        #[cxx_name = "historyReady"]
        fn history_ready(self: Pin<&mut Backend>, id: QString, json: QString);

        /// The answer to `requestAbout`: the daemon's `game.about` result as compact JSON,
        /// `{}` (no text for this game) or `{"about":{"description"?,"developers","publishers",
        /// "release"?,"genres","requirements_min"?,"requirements_rec"?}}`, all plain text, or
        /// `{"error":"<kind>"}` when it could not be had. `lang` is the language it was asked
        /// in: an answer in a language the page no longer shows (a slow one from the store
        /// after a fast one from the cache) is not the page's.
        #[qsignal]
        #[cxx_name = "aboutReady"]
        fn about_ready(self: Pin<&mut Backend>, id: QString, lang: QString, json: QString);

        /// The answer to `requestMedia`: `path` is the picture's local file (an absolute path,
        /// read it as a file URL) and `error_kind` is "", or `path` is "" and `error_kind`
        /// the machine key the window translates (`net.unavailable`, `net.rate_limited`,
        /// `rpc.invalid_params`, `link.unsupported`, ...). `size` is "thumb" or "full" as asked.
        #[qsignal]
        #[cxx_name = "mediaReady"]
        fn media_ready(
            self: Pin<&mut Backend>,
            id: QString,
            media_id: QString,
            size: QString,
            path: QString,
            error_kind: QString,
        );

        /// What `requestMovie` learnt of the trailer it follows (its `ticket`), each time it
        /// changes: `state` as `trailerState`'s ("pending", "partial", "complete", "none",
        /// "stalled") or "error", when `error_kind` says why there is none (the machine key
        /// the window translates: `net.unavailable`, `net.rate_limited`, ...). `url` is a URL
        /// the player may open, "" otherwise; `progress` 0 to 100, -1 when unknown.
        #[qsignal]
        #[cxx_name = "movieState"]
        fn movie_state(
            self: Pin<&mut Backend>,
            ticket: i32,
            url: QString,
            state: QString,
            progress: i32,
            error_kind: QString,
        );

        /// The whole play time (ms) of the trailer `requestMovie` follows (its `ticket`), while
        /// a growing file of it plays (its player cannot tell it; protocol 1.9 `length_ms`).
        /// Sent just before the `movieState` it came with, only when the daemon says it.
        #[qsignal]
        #[cxx_name = "movieLength"]
        fn movie_length(self: Pin<&mut Backend>, ticket: i32, length_ms: i32);

        /// The quality the file of the trailer `requestMovie` follows (its `ticket`) really
        /// has: its height in lines as digits ("720", "360"; protocol 1.10). Sent just before
        /// the `movieState` it came with, only when the daemon says it.
        #[qsignal]
        #[cxx_name = "movieQuality"]
        fn movie_quality(self: Pin<&mut Backend>, ticket: i32, quality: QString);

        /// Where the growing file of the trailer `requestMovie` follows (its `ticket`) starts
        /// in the trailer (ms), when it was asked to play from later (`from_ms`, protocol 1.12)
        /// and does not start at the beginning: its player counts its position from there.
        /// Sent just before the `movieState` it came with, only then.
        #[qsignal]
        #[cxx_name = "movieStart"]
        fn movie_start(self: Pin<&mut Backend>, ticket: i32, start_ms: i32);

        /// The answer to `install`: `error_kind` is "" when the store's download was opened
        /// or (protocol 1.16) a job of Asobia's queue took it (`job`, "" for the store's own
        /// dialog), else the machine key the window translates.
        /// The answer to `installPlan`: the plan as JSON (`install_link::plan_json`), or ""
        /// with the machine key the window translates.
        #[qsignal]
        #[cxx_name = "installPlanned"]
        fn install_planned(
            self: Pin<&mut Backend>,
            id: QString,
            plan: QString,
            error_kind: QString,
        );

        #[qsignal]
        #[cxx_name = "installFinished"]
        fn install_finished(
            self: Pin<&mut Backend>,
            id: QString,
            error_kind: QString,
            job: QString,
        );

        /// The answer to `installAct` (`verb`: `update`, `repair`, `uninstall`): `error_kind`
        /// is "" when a job took it, else the machine key the window translates.
        #[qsignal]
        #[cxx_name = "installActed"]
        fn install_acted(self: Pin<&mut Backend>, id: QString, verb: QString, error_kind: QString);

        /// The answer to an Epic account call (`action`: `sign_in`, `sign_in_code`, `cancel`,
        /// `sign_out`): `error_kind` is "" when the daemon took it, else the machine key the
        /// window translates (`epic.code_bad`: no code in what was pasted).
        #[qsignal]
        #[cxx_name = "epicActed"]
        fn epic_acted(self: Pin<&mut Backend>, action: QString, error_kind: QString);

        /// The answer to `installControl` (`action`: `pause`, `resume`, `cancel`).
        #[qsignal]
        #[cxx_name = "installControlled"]
        fn install_controlled(
            self: Pin<&mut Backend>,
            job: QString,
            action: QString,
            error_kind: QString,
        );

        /// The answer to `openFolder`: `error_kind` is "" when the file manager was asked to
        /// show the folder, else the machine key the window translates.
        #[qsignal]
        #[cxx_name = "folderOpened"]
        fn folder_opened(self: Pin<&mut Backend>, id: QString, error_kind: QString);

        /// A game's play state changed (protocol 1.4): `launching`, `running`, `exiting` or
        /// `idle`. With `idle` after a session: its play time in seconds and its last play
        /// in Unix seconds; -1 otherwise.
        #[qsignal]
        #[cxx_name = "playStateChanged"]
        fn play_state_changed(
            self: Pin<&mut Backend>,
            id: QString,
            state: QString,
            playtime: f64,
            last_played: f64,
        );

        /// A launch was refused at once or failed later: the error kind, and for a copy
        /// that would be incomplete how many items it would miss (-1 when not said).
        #[qsignal]
        #[cxx_name = "launchFailed"]
        fn launch_failed(self: Pin<&mut Backend>, id: QString, error_kind: QString, missing: i32);

        /// The rows of a game changed (its play state, its play time).
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Backend>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QList_i32,
        );

        #[inherit]
        fn index(self: &Backend, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;

        /// The colour of a game's cover is known (or known to be missing): `requestScheme`
        /// answers for it now.
        #[qsignal]
        #[cxx_name = "schemeReady"]
        fn scheme_ready(self: Pin<&mut Backend>, game_id: QString);

        /// The answer to `setSetting`: the value as stored (JSON) and "" when the daemon kept
        /// it, else the machine key of the failure and the value that was asked for.
        #[qsignal]
        #[cxx_name = "settingSaved"]
        fn setting_saved(
            self: Pin<&mut Backend>,
            key: QString,
            value: QString,
            error_kind: QString,
        );

        /// The answer to `requestTrailerCache`: bytes, trailers and the cache's limit, or the
        /// failure's machine key (then the numbers are 0).
        #[qsignal]
        #[cxx_name = "trailerCacheReady"]
        fn trailer_cache_ready(
            self: Pin<&mut Backend>,
            bytes: f64,
            trailers: i32,
            limit: f64,
            error_kind: QString,
        );

        /// The settings were read (or reading them failed): `settingsJson` and
        /// `settingsState` hold the result now. Sent after every reading, also when the
        /// values did not change.
        #[qsignal]
        #[cxx_name = "settingsLoaded"]
        fn settings_loaded(self: Pin<&mut Backend>);

        /// The answer to `clearTrailerCache`: bytes freed and left, or the failure's key.
        #[qsignal]
        #[cxx_name = "trailerCacheCleared"]
        fn trailer_cache_cleared(
            self: Pin<&mut Backend>,
            freed: f64,
            left: f64,
            error_kind: QString,
        );

        /// The answer to `inspectFile` (`add_game.rs`): `path` is the local path it looked at
        /// ("" when the URL named none); `found` a JSON object: `kind` "program" (`title`,
        /// `fileName`, `icon` URL, `seedColor` `#rrggbb`, `fromShortcut`) or "steam", and
        /// `inLibrary` the library's game it already is, or "". On a refusal `found` is "" and
        /// `error_kind` the machine key (`add.unsupported_file`, ...), `error_ext` the file's
        /// extension when the daemon named it.
        #[qsignal]
        #[cxx_name = "fileInspected"]
        fn file_inspected(
            self: Pin<&mut Backend>,
            path: QString,
            found: QString,
            error_kind: QString,
            error_ext: QString,
        );

        /// The answer to `identifyFile`: the daemon's guesses of what the program is, a JSON
        /// array (best first, at most 3) of `{title, steam_app?, source, save_rules}` as the
        /// protocol has them, each cleaned (plain titles, digits for the app id); "[]" for
        /// none. `error_kind` is "" or the machine key of why there are none.
        #[qsignal]
        #[cxx_name = "fileIdentified"]
        fn file_identified(
            self: Pin<&mut Backend>,
            path: QString,
            guesses: QString,
            error_kind: QString,
        );

        /// The answer to `addGame`: the new game's id (its row is in the grid already) and
        /// "", or "" and the failure's key (`add.already_added`: `error_game` is the game).
        #[qsignal]
        #[cxx_name = "gameAdded"]
        fn game_added(
            self: Pin<&mut Backend>,
            path: QString,
            id: QString,
            error_kind: QString,
            error_game: QString,
        );

        /// The answer to `savesRequest`: the result as the protocol's JSON and "", or "" and
        /// the failure's machine key.
        #[qsignal]
        #[cxx_name = "savesAnswer"]
        fn saves_answer(
            self: Pin<&mut Backend>,
            tag: QString,
            result_json: QString,
            error_kind: QString,
        );

        /// A restore, an undo or a copy on request of a game ended: `operation`
        /// `saves.restore`, `saves.undo` or `saves.snapshot`, `state` `done`, `failed` or
        /// `cancelled`, the failure's machine key, and what came of it as a JSON object:
        /// `waiting`, how many files of Steam Cloud's folder wait for Steam to close (a
        /// restore while Steam runs), and `unchanged`, whether a copy on request found
        /// nothing changed since the newest copy (none made).
        #[qsignal]
        #[cxx_name = "savesJobEnded"]
        fn saves_job_ended(
            self: Pin<&mut Backend>,
            game: QString,
            operation: QString,
            state: QString,
            error_kind: QString,
            outcome: QString,
        );

        /// The answer to `pickGameFile`: the path picked, "" when the dialog was cancelled or
        /// failed (then `error_kind` says why).
        #[qsignal]
        #[cxx_name = "filePicked"]
        fn file_picked(self: Pin<&mut Backend>, path: QString, error_kind: QString);

        /// The answer to `setHidden`, `removeGame` and `setNoSaves` (protocol 1.6): the game
        /// the action was for, which of them it was (`hidden`, `removed`, `no_saves`) and
        /// the machine key of its failure, "" when it went through. The window's rows
        /// already show the change.
        #[qsignal]
        #[cxx_name = "gameActionFinished"]
        fn game_action_finished(
            self: Pin<&mut Backend>,
            id: QString,
            action: QString,
            error_kind: QString,
        );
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

        /// The avatar of an account in `accounts` as a `file:` URL, "" when the daemon
        /// sent none (or something the window does not load).
        #[qinvokable]
        #[cxx_name = "accountAvatar"]
        fn account_avatar(self: &Backend, key: &QString) -> QString;

        /// The accounts of a game, one line each, played ones first:
        /// `<1 played | 0>\t<seconds>\t<avatar URL>\t<name>` (names are one plain
        /// line, see `library_rows::account_name`; the avatar is a `file:` URL,
        /// "" for none). "" for none or an unknown id.
        #[qinvokable]
        #[cxx_name = "gameAccounts"]
        fn game_accounts(self: &Backend, id: &QString) -> QString;

        /// 1 when the game is installed, 0 when not, -1 for an unknown id.
        #[qinvokable]
        #[cxx_name = "isInstalled"]
        fn is_installed(self: &Backend, id: &QString) -> i32;

        /// 1 when the user keeps the game out of the library, 0 when not, -1 for an unknown id
        /// (the game page's menu: Hide or Return).
        #[qinvokable]
        #[cxx_name = "hiddenOf"]
        fn hidden_of(self: &Backend, id: &QString) -> i32;

        /// The protection state of a game's saves as the library's last load says
        /// (`protected`, `off`, ...); "" for an unknown id (the game page's menu).
        #[qinvokable]
        #[cxx_name = "protectionOf"]
        fn protection_of(self: &Backend, id: &QString) -> QString;

        /// Why a game that is not installed has no Download (protocol 1.15): `later`,
        /// `folder_missing`, `unfinished`, `store_missing` or `other`; "" when Download is offered, for an
        /// installed game and for an unknown id.
        #[qinvokable]
        #[cxx_name = "installBlockOf"]
        fn install_block_of(self: &Backend, id: &QString) -> QString;

        /// Asks the daemon to open the store's download of a game that is not installed
        /// (`game.install`); ends with `installFinished`. Only on the user's press.
        #[qinvokable]
        fn install(self: Pin<&mut Backend>, id: &QString);

        /// Asks what a download of the game takes and where it could go (`installs.plan`):
        /// `disk` "" for the daemon's choice, `pick_folder` lets the daemon ask the user for a
        /// folder first. Ends with `installPlanned`.
        #[qinvokable]
        #[cxx_name = "installPlan"]
        fn install_plan(self: Pin<&mut Backend>, id: &QString, disk: &QString, pick_folder: bool);

        /// Starts the download a plan described (`installs.start`, its token); ends with
        /// `installFinished`. Only on the user's press.
        #[qinvokable]
        #[cxx_name = "installStart"]
        fn install_start(self: Pin<&mut Backend>, id: &QString, plan: &QString);

        /// The install engine of Asobia that installed the game (protocol 1.16), such as
        /// `legendary`; "" for none and for an unknown id. Only then can Asobia remove it.
        #[qinvokable]
        #[cxx_name = "installedByOf"]
        fn installed_by_of(self: &Backend, id: &QString) -> QString;

        /// `game.update`, `game.repair` or `game.uninstall` (`verb`) of a game an engine of
        /// Asobia installed; `policy` is the copy of the saves an uninstall demands
        /// (`required`, `allow_incomplete`, `skip`). Ends with `installActed`. Only on the
        /// user's press (an uninstall after the user said yes).
        #[qinvokable]
        #[cxx_name = "installAct"]
        fn install_act(self: Pin<&mut Backend>, verb: &QString, id: &QString, policy: &QString);

        /// Pauses, resumes or cancels a job of the queue (`action`: `pause`, `resume`,
        /// `cancel`); ends with `installControlled`.
        #[qinvokable]
        #[cxx_name = "installControl"]
        fn install_control(self: Pin<&mut Backend>, action: &QString, job: &QString);

        /// Reads the Epic accounts again (`epic.accounts`) into `epicState`.
        #[qinvokable]
        #[cxx_name = "epicRefresh"]
        fn epic_refresh(self: Pin<&mut Backend>);

        /// Starts an Epic sign-in (`epic.sign_in`): `get_tool` once the user agreed to
        /// download legendary; `account` signs an account in again ("" for a new one); `way`
        /// is "window" (Asobia's sign-in window) or "browser" (only with `canEpicWays`: the
        /// system browser, and the code pasted back). Ends with `epicActed("sign_in", ...)`;
        /// its steps come in `epicState`. Only on the user's press.
        #[qinvokable]
        #[cxx_name = "epicSignIn"]
        fn epic_sign_in(self: Pin<&mut Backend>, get_tool: bool, account: &QString, way: &QString);

        /// Hands what the player pasted to the browser way's sign-in (`epic.sign_in_code`);
        /// ends with `epicActed("sign_in_code", ...)`. The text is a secret: it is sent and
        /// dropped, never logged and never kept in a property.
        #[qinvokable]
        #[cxx_name = "epicSignInCode"]
        fn epic_sign_in_code(self: Pin<&mut Backend>, text: &QString);

        /// Cancels the Epic sign-in on its way; ends with `epicActed("cancel", ...)`.
        #[qinvokable]
        #[cxx_name = "epicSignInCancel"]
        fn epic_sign_in_cancel(self: Pin<&mut Backend>);

        /// Signs an Epic account out (`epic.sign_out`); ends with `epicActed("sign_out",
        /// ...)`. Only after the user said yes.
        #[qinvokable]
        #[cxx_name = "epicSignOut"]
        fn epic_sign_out(self: Pin<&mut Backend>, account: &QString);

        /// Shows the game's install folder in the file manager (`game.open_folder`); ends with
        /// `folderOpened`, also when it cannot ask. Only on the user's press.
        #[qinvokable]
        #[cxx_name = "openFolder"]
        fn open_folder(self: Pin<&mut Backend>, id: &QString);

        /// Play (protocol 1.4): asks the daemon to launch the game. `pre_snapshot` is
        /// `required` (the default), `allow_incomplete` or `skip`, as the user answered.
        /// The news come as `playStateChanged` and `launchFailed`.
        #[qinvokable]
        fn play(self: Pin<&mut Backend>, id: &QString, pre_snapshot: &QString);

        /// What the daemon does with the game now: `idle`, `launching`, `running`,
        /// `exiting`.
        #[qinvokable]
        #[cxx_name = "playStateOf"]
        fn play_state_of(self: &Backend, id: &QString) -> QString;

        /// The game's title as the library shows it ("" for a game it does not have).
        #[qinvokable]
        #[cxx_name = "gameName"]
        fn game_name(self: &Backend, id: &QString) -> QString;

        /// The game's cover as the card shows it (a `file:` URL, or the address of the card
        /// drawn for a game without one; "" for a game the library does not have): the rail's
        /// Continue shows it small.
        #[qinvokable]
        #[cxx_name = "gameCover"]
        fn game_cover(self: &Backend, id: &QString) -> QString;

        /// The card a game will get when it is added from `path` with this title: the address
        /// of a picture. `icon` and `seed` (`#rrggbb`) as `fileInspected` gave them.
        #[qinvokable]
        #[cxx_name = "previewCard"]
        fn preview_card(
            self: &Backend,
            path: &QString,
            title: &QString,
            icon: &QString,
            seed: &QString,
        ) -> QString;

        /// The program's icon of a game added by hand as the card shows it (a `file:` URL, ""
        /// for none or a game the library does not have): the rail's Continue shows it when
        /// the game has no cover.
        #[qinvokable]
        #[cxx_name = "gameIcon"]
        fn game_icon(self: &Backend, id: &QString) -> QString;

        /// The hue (0..1) of the game's own colour, -1 for a game the library does not have.
        #[qinvokable]
        #[cxx_name = "gameHue"]
        fn game_hue(self: &Backend, id: &QString) -> f64;

        /// The game's play time in seconds as the listing has it, -1 for a game it does not have.
        #[qinvokable]
        #[cxx_name = "gamePlaytime"]
        fn game_playtime(self: &Backend, id: &QString) -> f64;

        /// Asks the daemon what the game's page shows besides the listing (`game.get`, each
        /// time the page opens); answers with `detailsReady`, also when it cannot ask.
        #[qinvokable]
        #[cxx_name = "requestDetails"]
        fn request_details(self: Pin<&mut Backend>, id: &QString);

        /// Asks the daemon for the game's play sessions (`game.sessions`, when the History tab
        /// opens); answers with `historyReady`, also when it cannot ask.
        #[qinvokable]
        #[cxx_name = "requestHistory"]
        fn request_history(self: Pin<&mut Backend>, id: &QString);

        /// Asks the daemon for the game's store text (`game.about`, when the About tab opens)
        /// in `lang` (a language tag such as "ru" or "pt-BR"; "" for English); answers with
        /// `aboutReady`, also when it cannot ask.
        #[qinvokable]
        #[cxx_name = "requestAbout"]
        fn request_about(self: Pin<&mut Backend>, id: &QString, lang: &QString);

        /// Asks the daemon for a picture the About tab lists (`game.media`): `media_id` is a
        /// screenshot's or a trailer still's id from `aboutReady`'s lists (`s<n>`, `t<n>`),
        /// `size` "thumb" or "full", `lang` the tag `requestAbout` was asked with. The window
        /// sends no URL and opens no connection; answers with `mediaReady`, also when it
        /// cannot ask. It may take seconds (the daemon downloads the picture) and many asks
        /// may be open at once. `retry`: the user asked for it again (a daemon of 1.9 then
        /// forgets a failure it remembered of it).
        #[qinvokable]
        #[cxx_name = "requestMedia"]
        fn request_media(
            self: Pin<&mut Backend>,
            id: &QString,
            media_id: &QString,
            size: &QString,
            lang: &QString,
            retry: bool,
        );

        /// Follows one of the About tab's trailers (`game.trailer` with `movie`, protocol 1.9):
        /// `movie_id` is an id from `aboutReady`'s `movies` (`m<n>`), `lang` the tag
        /// `requestAbout` was asked with. `quality` ("480", "720", "1080") asks for that
        /// quality instead of the setting's (protocol 1.10; "" or anything else, or a daemon
        /// without the feature: the setting's). `from_ms` (more than 0): play from there (the
        /// viewer switching quality where the trailer is; protocol 1.12, else ignored): a
        /// growing file then starts at the piece that holds that time (`movieStart`). Returns
        /// a ticket (more than 0) that `movieState` names, until a final state ("complete",
        /// "none", "error") or "stalled", or until `stopMovie`. A daemon without the feature:
        /// "error" with `link.unsupported`.
        #[qinvokable]
        #[cxx_name = "requestMovie"]
        fn request_movie(
            self: Pin<&mut Backend>,
            id: &QString,
            movie_id: &QString,
            lang: &QString,
            quality: &QString,
            from_ms: i32,
        ) -> i32;

        /// Stops following the trailer of `ticket`: no more `movieState` for it, no more
        /// asks, and a download that was not whole yet is let go (protocol 1.12, `release`:
        /// the daemon stops it within seconds; before, after its patience).
        #[qinvokable]
        #[cxx_name = "stopMovie"]
        fn stop_movie(self: Pin<&mut Backend>, ticket: i32);

        /// How many of the About tab's trailers are being followed now (the smoke test: none
        /// once the viewer closed and the pointer left the tiles).
        #[qinvokable]
        #[cxx_name = "moviesFollowed"]
        fn movies_followed(self: &Backend) -> i32;

        /// Smoke test: how many downloads of the fake daemon run now in this process (none
        /// left over after quick quality switches; `fake_stream.rs`).
        #[qinvokable]
        #[cxx_name = "smokeFakeDownloads"]
        fn smoke_fake_downloads(self: &Backend) -> i32;

        /// Asks the daemon for the game's trailer (`game.trailer`, each time the game page
        /// opens); follows it with `trailerState` until it is complete or none, or ends with
        /// "stalled" when the wait runs out.
        #[qinvokable]
        #[cxx_name = "requestTrailer"]
        fn request_trailer(self: Pin<&mut Backend>, id: &QString);

        /// Stops following every trailer (the page closed, or video went off): no more
        /// `trailerState` for them, no more asks.
        #[qinvokable]
        #[cxx_name = "stopTrailers"]
        fn stop_trailers(self: Pin<&mut Backend>);

        /// How many trailers are being followed now (the smoke test: none after the page
        /// closed).
        #[qinvokable]
        #[cxx_name = "trailersFollowed"]
        fn trailers_followed(self: &Backend) -> i32;

        /// Packed M3 scheme of the game (see `scheme.rs`), "" for an unknown id, and "" while
        /// the colour of its cover is being worked out: `schemeReady` follows.
        #[qinvokable]
        #[cxx_name = "requestScheme"]
        fn request_scheme(self: Pin<&mut Backend>, id: &QString) -> QString;

        /// Packed M3 scheme of the colour of game `id`'s hero (the game page's banner), "" while
        /// it is not known: the page has not read its hero yet (`heroSampleId` follows), the
        /// game has none, or it gave no colour. The game page wears it; the library wears the
        /// cover's (`requestScheme`).
        #[qinvokable]
        #[cxx_name = "requestHeroScheme"]
        fn request_hero_scheme(self: &Backend, id: &QString) -> QString;

        /// Where the game's colour comes from: "daemon", "cover", "hue" (its own hue: no cover,
        /// or the cover gave none), "pending" (the cover is on its way, or not asked for yet),
        /// "" for an unknown id.
        #[qinvokable]
        #[cxx_name = "seedSource"]
        fn seed_source(self: &Backend, id: &QString) -> QString;

        /// How dark the game page's spot must be (0..1) for its text to read on the art
        /// (`hero_shade.rs`): `geometry` as `hero_shade::query_from` takes it, colours as
        /// `#rrggbb`. With `art_seen` false, or no sample of this game's hero yet, the art is
        /// taken as the worst it could be. 1 when the query is malformed.
        #[qinvokable]
        #[cxx_name = "heroShade"]
        fn hero_shade(
            self: &Backend,
            id: &QString,
            geometry: &QList_f64,
            text: &QString,
            veil: &QString,
            fade: &QString,
            art_seen: bool,
        ) -> f64;

        /// How busy the game's hero is in `region` (left, top, right, bottom on the art, 0..1),
        /// 0..1 (`hero_shade::busyness`); -1 while its hero is not sampled.
        #[qinvokable]
        #[cxx_name = "heroBusy"]
        fn hero_busy(self: &Backend, id: &QString, region: &QList_f64) -> f64;

        /// The drawn part of the game's logo: left, top, right, bottom (0..1 of the picture) and
        /// the picture's width / height; empty while unknown (`hero_shade::logo`).
        #[qinvokable]
        #[cxx_name = "logoTrim"]
        fn logo_trim(self: &Backend, id: &QString) -> QList_f64;

        /// The halo the game's logo needs where it stands (`place`: its drawn part's box on the
        /// art, 0..1): `[strength 0..1, 1 for a light halo]`; empty while the logo or the art is
        /// not read (`hero_shade::logo_halo`).
        #[qinvokable]
        #[cxx_name = "logoHalo"]
        fn logo_halo(self: &Backend, id: &QString, place: &QList_f64) -> QList_f64;

        /// Every setting's default, as JSON (the protocol's allowlist), for the window to use
        /// before (or without) the daemon's values.
        #[qinvokable]
        #[cxx_name = "settingDefaults"]
        fn setting_defaults(self: &Backend) -> QString;

        /// The appearance the window kept from its last run (`look_cache.rs`), as JSON:
        /// theme, colour source, less motion, language. "{}" when there is none.
        #[qinvokable]
        #[cxx_name = "keptLook"]
        fn kept_look(self: &Backend) -> QString;

        /// Keeps the appearance for the next start (JSON of the same keys); the daemon
        /// stays the owner of the settings.
        #[qinvokable]
        #[cxx_name = "keepLook"]
        fn keep_look(self: &Backend, look: &QString);

        /// What the window did with the jobs that ended, kept from its last run
        /// (`jobs_cache.rs`), as JSON: `{unseen, cleared, known}`.
        #[qinvokable]
        #[cxx_name = "keptJobs"]
        fn kept_jobs(self: &Backend) -> QString;

        /// Keeps that state for the next start of the window (JSON of the same shape).
        #[qinvokable]
        #[cxx_name = "keepJobs"]
        fn keep_jobs(self: &Backend, state: &QString);

        /// The language the window started in ("en", "ru", "zh_CN", ... , "" for the system's).
        #[qinvokable]
        #[cxx_name = "startLanguage"]
        fn start_language(self: &Backend) -> QString;

        /// Reads the settings from the daemon again (`settings.get`): `settingsJson` and
        /// `settingsState` follow.
        #[qinvokable]
        #[cxx_name = "reloadSettings"]
        fn reload_settings(self: Pin<&mut Backend>);

        /// Keeps one setting (`settings.set`): `value` is JSON. Ends with `settingSaved`.
        #[qinvokable]
        #[cxx_name = "setSetting"]
        fn set_setting(self: Pin<&mut Backend>, key: &QString, value: &QString);

        /// What the settings ask of the library: games that are not installed shown or not,
        /// and the accounts whose games are hidden. Applies at once, like `setFilter`.
        #[qinvokable]
        #[cxx_name = "setLibraryBase"]
        fn set_library_base(
            self: Pin<&mut Backend>,
            show_not_installed: bool,
            hidden: &QStringList,
        );

        /// One call of the Saves page (`saves_link::METHODS` only; params a JSON object); ends
        /// with `savesAnswer` carrying the same `tag`.
        #[qinvokable]
        #[cxx_name = "savesRequest"]
        fn saves_request(
            self: Pin<&mut Backend>,
            tag: &QString,
            method: &QString,
            params_json: &QString,
        );

        /// Asks the daemon how much its trailer cache holds; ends with `trailerCacheReady`.
        #[qinvokable]
        #[cxx_name = "requestTrailerCache"]
        fn request_trailer_cache(self: Pin<&mut Backend>);

        /// Asks the daemon to delete its trailer files; ends with `trailerCacheCleared`.
        #[qinvokable]
        #[cxx_name = "clearTrailerCache"]
        fn clear_trailer_cache(self: Pin<&mut Backend>);

        /// What files dragged over the window are, by their names only (`add_game::drop_kind`):
        /// "game", "other", "many" or "none". Asks nobody: it answers on every move.
        #[qinvokable]
        #[cxx_name = "dropKind"]
        fn drop_kind(self: &Backend, urls: &QStringList) -> QString;

        /// Asks the daemon what a dropped or picked file is (a `file:` URL or a local path);
        /// ends with `fileInspected`.
        #[qinvokable]
        #[cxx_name = "inspectFile"]
        fn inspect_file(self: Pin<&mut Backend>, url: &QString);

        /// Asks the daemon what the program `inspectFile` looked at may be (protocol 1.6,
        /// feature `identify`); ends with `fileIdentified`. Only a guess, applied by nothing.
        #[qinvokable]
        #[cxx_name = "identifyFile"]
        fn identify_file(self: Pin<&mut Backend>, path: &QString);

        /// Adds the file `inspectFile` looked at with the title the user kept, and the guess
        /// the user said yes to ("Is it X?": one of `fileIdentified`'s, as JSON; "" for
        /// none); ends with `gameAdded`, the new game's row already in the grid.
        #[qinvokable]
        #[cxx_name = "addGame"]
        fn add_game(self: Pin<&mut Backend>, path: &QString, title: &QString, guess: &QString);

        /// Opens the system's file dialog for a program or a shortcut (titles in the window's
        /// language); ends with `filePicked`. The smoke test never opens it: it answers
        /// `ASOBIA_SMOKE_PICK` (or a cancel) instead.
        #[qinvokable]
        #[cxx_name = "pickGameFile"]
        fn pick_game_file(self: Pin<&mut Backend>, title: &QString, filter: &QString);

        /// The provider of a game of the library (`steam`, `manual`), "" for an unknown id.
        #[qinvokable]
        #[cxx_name = "gameProvider"]
        fn game_provider(self: &Backend, id: &QString) -> QString;

        /// Hides a game from the library, or brings it back (`game.set_hidden`, protocol
        /// 1.6): the card leaves the grid (or joins it, with the "show hidden" filter on).
        /// Ends with `gameActionFinished`.
        #[qinvokable]
        #[cxx_name = "setHidden"]
        fn set_hidden(self: Pin<&mut Backend>, id: &QString, hidden: bool);

        /// Removes a game added by hand from the library (`game.remove`, protocol 1.6):
        /// its entry goes from the daemon's games file; its copies of the saves stay.
        /// Ends with `gameActionFinished`.
        #[qinvokable]
        #[cxx_name = "removeGame"]
        fn remove_game(self: Pin<&mut Backend>, id: &QString);

        /// The user's word that a game keeps no saves, or its taking back
        /// (`game.set_no_saves`, protocol 1.6): its launches copy nothing and ask
        /// nothing, and its card says the protection is off. Ends with
        /// `gameActionFinished`.
        #[qinvokable]
        #[cxx_name = "setNoSaves"]
        fn set_no_saves(self: Pin<&mut Backend>, id: &QString, no_saves: bool);

        /// Switches the window's language now ("en", "ru", "" for the system's): the new
        /// translation replaces the old and every translated text is evaluated again.
        #[qinvokable]
        #[cxx_name = "setLanguage"]
        fn set_language(self: &Backend, lang: &QString) -> bool;

        /// The window's version.
        #[qinvokable]
        #[cxx_name = "appVersion"]
        fn app_version(self: &Backend) -> QString;

        /// The daemon's version from its hello (plain text), "" without a daemon.
        #[qinvokable]
        #[cxx_name = "serverVersion"]
        fn server_version(self: &Backend) -> QString;

        /// Packed scheme of a seed colour (`#rrggbb`, the `ui.color_seed`
        /// setting); "" (or anything the scheme builder cannot read) gives the
        /// default seed, the window's idle colour.
        #[qinvokable]
        #[cxx_name = "seedScheme"]
        fn seed_scheme(self: &Backend, color: &QString) -> QString;

        /// Row of the game among the shown rows, -1 when hidden or unknown.
        #[qinvokable]
        #[cxx_name = "indexOf"]
        fn index_of(self: &Backend, id: &QString) -> i32;

        #[qinvokable]
        fn env(self: &Backend, name: &QString) -> QString;

        /// One line to stderr (and to `ASOBIA_LOG`, see `main.rs`).
        #[qinvokable]
        fn log(self: &Backend, message: &QString);

        /// Smoke test only (`ASOBIA_SMOKE=1`; otherwise ""): the games the fake daemon was
        /// asked to show the folder of, in order, joined with a comma.
        #[qinvokable]
        #[cxx_name = "smokeFolderCalls"]
        fn smoke_folder_calls(self: &Backend) -> QString;

        /// Smoke test only (`ASOBIA_SMOKE=1`; otherwise ""): the games the fake daemon was
        /// asked to download (`game.install`), in order, whatever it answered, joined with a
        /// comma.
        #[qinvokable]
        #[cxx_name = "smokeInstallCalls"]
        fn smoke_install_calls(self: &Backend) -> QString;

        /// Smoke test only (`ASOBIA_SMOKE=1`; otherwise it does nothing): puts the given jobs
        /// (the JSON of `installJobs`) in place of the queue's, so a probe can show cards and
        /// pages in every state of a download. The next news of the daemon replaces them.
        #[qinvokable]
        #[cxx_name = "smokeSetJobs"]
        fn smoke_set_jobs(self: Pin<&mut Backend>, json: &QString);

        /// Smoke test only (`ASOBIA_SMOKE=1`; otherwise it does nothing): whether the fake
        /// daemon's sign-in window can open (`false`: the window way fails with
        /// `epic.window_unavailable`, as on a computer without WebView2).
        #[qinvokable]
        #[cxx_name = "smokeEpicWindow"]
        fn smoke_epic_window(self: &Backend, available: bool);

        /// Smoke test only (`ASOBIA_SMOKE=1`; otherwise it does nothing): types one key
        /// into the window, with Qt key and modifier codes.
        #[qinvokable]
        #[cxx_name = "smokeKey"]
        fn smoke_key(self: &Backend, key: i32, modifiers: i32);

        /// Smoke test only (`ASOBIA_SMOKE=1`; otherwise it does nothing): one mouse event at
        /// `x`, `y` in window coordinates; `kind` 0 moves (no button held), 1 presses the left
        /// button, 2 releases it, 3 moves with the left button held, 4 is the second press of
        /// a double click, 5 presses the right button, 6 releases it, 7 presses the side button
        /// "back", 8 releases it.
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
    QByteArray, QHash, QHashPair_i32_QByteArray, QList, QModelIndex, QString, QStringList, QVariant,
};

use asobia_rpc::methods::library::{LogoPin, LogoPosition, TrailerQuality};
use asobia_rpc::methods::settings::{self, SETTINGS};
use asobia_rpc::methods::tabs::MediaSize;
use material_colors::color::Argb;
use serde_json::{Map, Value};

use crate::add_game;
use crate::card_art;
use crate::cover_seed::{self, SeedWorker};
use crate::daemon_link::{self, Link, LinkError, TrailerState};
use crate::epic_link;
use crate::hero_shade;
use crate::install_link;
use crate::jobs_cache;
use crate::launch_link::{self, News};
use crate::library_rows::{self, Filter, Row, SORT_BY_NAME};
use crate::look_cache;
use crate::saves_link;
use crate::scheme;

/// What `historyReady` and `aboutReady` carry when the window cannot ask (no daemon, or one
/// without the method): the QML shows its "not available" text.
const NOT_ASKED: &str = r#"{"error":"link.unsupported"}"#;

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
const ROLE_PROTECTION: i32 = 0x0108;
const ROLE_PROVIDER: i32 = 0x0109;
const ROLE_PROVIDER_NAME: i32 = 0x010A;
const ROLE_TRAILER: i32 = 0x010B;
const ROLE_PLAY_STATE: i32 = 0x010C;
const ROLE_ICON: i32 = 0x010D;
const ROLE_HIDDEN: i32 = 0x010E;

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
    /// `cpp/translations.cpp`.
    fn asobia_switch_translator(lang: *const std::ffi::c_char) -> bool;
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
    can_queue: bool,
    can_plan: bool,
    /// The last `installs.plan` asked: an older answer (a dialog closed and opened again, a
    /// disk picked twice) is dropped.
    plan_seq: u64,
    install_jobs: QString,
    can_epic: bool,
    can_epic_ways: bool,
    epic_state: QString,
    /// How many `epic.changed` events were applied: a reading of `epic.accounts` asked
    /// before the last of them is older than what the window shows, and is dropped (the
    /// event and the answer come on different threads, in no set order).
    epic_news: u64,
    /// The queue's jobs behind `install_jobs`: the newest listing and the news over it
    /// (`install_link::Jobs`).
    jobs: install_link::Jobs,
    can_trailers: bool,
    can_details: bool,
    can_launch: bool,
    /// The `state_seq` of the listing on screen: only newer `game.state` events apply.
    listing_seq: u64,
    settings_json: QString,
    settings_state: QString,
    can_trailer_cache: bool,
    can_add_games: bool,
    can_saves: bool,
    can_game_actions: bool,
    can_history: bool,
    can_about: bool,
    can_open_folder: bool,
    can_media: bool,
    can_movies: bool,
    can_trailer_quality: bool,
    can_trailer_switch: bool,
    library_revision: i32,
    /// Changes of settings go to the daemon one after another, in the order they were
    /// made, on one worker thread (started on the first change).
    setting_queue: Option<std::sync::mpsc::Sender<SettingJob>>,
    /// The settings' part of the library's filter (`setLibraryBase`): games that are not
    /// installed hidden, and the accounts whose games are hidden.
    hide_not_installed: bool,
    hidden_accounts: Vec<String>,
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
    /// Games whose trailer is being followed now, each with its flag: set, that follower
    /// stops (the page opened again and asks anew).
    trailers_asked: HashMap<String, Arc<AtomicBool>>,
    /// The About tab's trailers being followed now (`requestMovie`), by ticket, each with
    /// its flag: set, that follower stops.
    movies_asked: HashMap<i32, Arc<AtomicBool>>,
    /// The last ticket handed out.
    movie_ticket: i32,
    /// Games whose launch now takes no copy of the saves (the daemon said `copy: false`,
    /// protocol 1.6): the window then never says a copy is being made, and words the
    /// launch's failures without one.
    launches_without_copy: std::collections::HashSet<String>,
    /// Colours taken from covers, by game id, with the cover each came from (a reload with a
    /// new cover asks again). `None`: the cover gave none, the game wears its own hue.
    cover_seeds: HashMap<String, (String, Option<Argb>)>,
    /// Works covers out in the background; started on the first cover asked for.
    seed_worker: Option<SeedWorker>,
    /// The latest game page's hero, decoded small and at its own size, and its game
    /// (`hero_shade.rs`).
    hero_sample: Option<(String, cover_seed::Sample, cover_seed::Sample)>,
    hero_sample_id: QString,
    /// Colours taken from heroes, by game id (`None`: the hero gave none). Kept past the page,
    /// so a page opened again wears its banner's colour at once.
    hero_seeds: HashMap<String, Option<Argb>>,
    /// The latest game page's logo, small, with its margins, and its game.
    logo_trim: Option<(String, cover_seed::Sample, [f64; 5])>,
    logo_trim_id: QString,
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
            can_queue: false,
            can_plan: false,
            plan_seq: 0,
            install_jobs: QString::from("[]"),
            can_epic: false,
            can_epic_ways: false,
            epic_state: QString::from("{}"),
            epic_news: 0,
            jobs: install_link::Jobs::default(),
            can_trailers: false,
            can_details: false,
            can_launch: false,
            listing_seq: 0,
            settings_json: QString::from(&defaults_json()),
            settings_state: QString::from("idle"),
            can_trailer_cache: false,
            can_add_games: false,
            can_saves: false,
            can_game_actions: false,
            can_history: false,
            can_about: false,
            can_open_folder: false,
            can_media: false,
            can_movies: false,
            can_trailer_quality: false,
            can_trailer_switch: false,
            library_revision: 0,
            setting_queue: None,
            hide_not_installed: false,
            hidden_accounts: Vec::new(),
            rows: Vec::new(),
            visible: Vec::new(),
            query: String::new(),
            filter: Filter::default(),
            sort: SORT_BY_NAME,
            link: None,
            trailers_asked: HashMap::new(),
            movies_asked: HashMap::new(),
            movie_ticket: 0,
            launches_without_copy: std::collections::HashSet::new(),
            cover_seeds: HashMap::new(),
            seed_worker: None,
            hero_sample: None,
            hero_sample_id: QString::default(),
            hero_seeds: HashMap::new(),
            logo_trim: None,
            logo_trim_id: QString::default(),
        }
    }
}

/// What the background thread hands back to the Qt thread: the connection (when it could
/// be opened, kept even if the listing failed, so Try again reuses it) and the rows with
/// the listing's `state_seq`, or the error kind.
type LoadResult = (Option<Link>, Result<(Vec<Row>, u64), String>);

/// A trailer's state as a page gets it: (URL, state, progress). Only a location the window
/// plays (`trailer_url`); anything else is none.
fn shown_trailer(state: &TrailerState) -> (String, &'static str, i32) {
    let percent = |p: &Option<u8>| p.map_or(-1, i32::from);
    let url = |path: &str| library_rows::trailer_url(path).unwrap_or_default();
    match state {
        TrailerState::Pending(p) => (String::new(), "pending", percent(p)),
        TrailerState::Partial { path, progress, .. } => match url(path) {
            u if u.is_empty() => (u, "none", -1),
            u => (u, "partial", percent(progress)),
        },
        TrailerState::Complete(path) => match url(path) {
            u if u.is_empty() => (u, "none", -1),
            u => (u, "complete", -1),
        },
        TrailerState::None => (String::new(), "none", -1),
    }
}

/// The whole trailer's play time in ms while a growing file plays, -1 when not known.
fn trailer_length(state: &TrailerState) -> i32 {
    match state {
        TrailerState::Partial {
            length_ms: Some(ms),
            ..
        } => i32::try_from(*ms).unwrap_or(i32::MAX),
        _ => -1,
    }
}

/// Where the growing file of a trailer starts in it (ms), when it does not start at the
/// beginning (protocol 1.12); -1 otherwise.
fn trailer_start(state: &TrailerState) -> i32 {
    match state {
        TrailerState::Partial {
            start_ms: Some(ms), ..
        } => i32::try_from(*ms).unwrap_or(i32::MAX),
        _ => -1,
    }
}

/// Where the store sets the logo, as `detailsReady` carries it: "<pin>:<width %>:<height %>"
/// (0: the store does not say), or "" for none or a pin this window does not know.
fn logo_place(place: Option<LogoPosition>) -> QString {
    QString::from(&logo_place_text(place))
}

/// The place of the logo the page shows (`logo`, its URL): none when the window shows no
/// logo (none given, or one at a location it must not load), so the title in words keeps
/// the page's own place.
fn shown_logo_place(logo: &str, place: Option<LogoPosition>) -> String {
    logo_place_text(place.filter(|_| !logo.is_empty()))
}

fn logo_place_text(place: Option<LogoPosition>) -> String {
    let Some(place) = place else {
        return String::new();
    };
    let pin = match place.pin {
        LogoPin::BottomLeft => "bottom_left",
        LogoPin::UpperCenter => "upper_center",
        LogoPin::CenterCenter => "center_center",
        LogoPin::BottomCenter => "bottom_center",
        LogoPin::Unknown => return String::new(),
    };
    let pct = |p: Option<u16>| p.unwrap_or(0);
    format!("{pin}:{}:{}", pct(place.width_pct), pct(place.height_pct))
}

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
        hidden: Vec::new(),
    }
}

/// Every key of the allowlist with the value `values` has for it, if it fits, else its
/// default: what the window may rely on, whatever a daemon sent.
fn settings_object(values: Option<&Map<String, Value>>) -> Map<String, Value> {
    SETTINGS
        .iter()
        .map(|spec| {
            let value = spec.read(values.and_then(|v| v.get(spec.key)));
            (spec.key.to_owned(), value)
        })
        .collect()
}

fn defaults_json() -> String {
    Value::Object(settings_object(None)).to_string()
}

/// What the background thread hands back for the settings: the values, or why there are none.
type SettingsResult = Result<Map<String, Value>, String>;

/// One change for the settings worker.
struct SettingJob {
    link: Link,
    key: String,
    value: Value,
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
                // The settings first: the window takes its theme and language before the
                // library (a first scan may keep the listing waiting).
                let settings: SettingsResult = match &link {
                    Ok(link)
                        if daemon_link::supports_since(link, 2, daemon_link::FEATURE_SETTINGS) =>
                    {
                        daemon_link::settings(link).map_err(|e| e.kind())
                    }
                    Ok(_) => Err("link.no_settings".into()),
                    Err(e) => Err(e.kind()),
                };
                if let Err(kind) = &settings {
                    crate::log(&format!("settings: the defaults ({kind})"));
                }
                let _ = qt.queue(move |this| this.apply_settings(settings));
                let listing = match &link {
                    Ok(link) => daemon_link::library(link).map_err(|e| failed(&e)),
                    Err(e) => Err(failed(e)),
                };
                let rows = listing
                    .map(|list| {
                        let (mut rows, duplicates) = library_rows::rows(&list.games);
                        card_art::dress(&mut rows);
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
                        (rows, list.state_seq)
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
            self.as_mut()
                .apply_settings(Err("link.connect_failed".into()));
            self.apply_load((None, Err("link.connect_failed".into())));
        }
    }

    /// The daemon's values, or, when they could not be read: the values the daemon gave
    /// last (a reload that fails changes nothing the user sees), else the defaults.
    fn apply_settings(mut self: Pin<&mut Self>, result: SettingsResult) {
        match &result {
            Ok(values) => {
                let json = Value::Object(settings_object(Some(values))).to_string();
                self.as_mut().set_settings_json(QString::from(&json));
                self.as_mut().set_settings_state(QString::from("ready"));
            }
            Err(_) => {
                self.as_mut()
                    .set_settings_state(QString::from("unavailable"));
            }
        }
        self.settings_loaded();
    }

    pub fn kept_look(&self) -> QString {
        QString::from(&look_cache::read().to_string())
    }

    pub fn keep_look(&self, look: &QString) {
        if let Ok(Value::Object(look)) = serde_json::from_str::<Value>(&look.to_string()) {
            look_cache::write(&look);
        }
    }

    pub fn kept_jobs(&self) -> QString {
        QString::from(&jobs_cache::read().to_string())
    }

    pub fn keep_jobs(&self, state: &QString) {
        if let Ok(state) = serde_json::from_str::<Value>(&state.to_string()) {
            jobs_cache::write(&state);
        }
    }

    pub fn start_language(&self) -> QString {
        QString::from(crate::start_language())
    }

    pub fn reload_settings(mut self: Pin<&mut Self>) {
        let link = self.link.clone().filter(|link| {
            !link.client.is_closed()
                && daemon_link::supports_since(link, 2, daemon_link::FEATURE_SETTINGS)
        });
        let Some(link) = link else {
            self.as_mut().apply_settings(Err("link.no_settings".into()));
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("settings".into())
            .spawn(move || {
                let settings: SettingsResult = daemon_link::settings(&link).map_err(|e| e.kind());
                let _ = qt.queue(move |this| this.apply_settings(settings));
            });
        if spawned.is_err() {
            crate::log("settings: the thread could not start");
        }
    }

    pub fn setting_defaults(&self) -> QString {
        QString::from(&defaults_json())
    }

    pub fn set_setting(mut self: Pin<&mut Self>, key: &QString, value: &QString) {
        let qkey = key.clone();
        let qvalue = value.clone();
        let key = key.to_string();
        // Checked here too: a value that does not fit never leaves the window.
        let value = serde_json::from_str::<Value>(&value.to_string())
            .ok()
            .and_then(|v| settings::check(&key, &v).ok());
        let Some(value) = value else {
            self.setting_saved(qkey, qvalue, QString::from("settings.invalid_value"));
            return;
        };
        let link = self.link.clone().filter(|link| {
            !link.client.is_closed()
                && daemon_link::supports_since(link, 2, daemon_link::FEATURE_SETTINGS)
        });
        let Some(link) = link else {
            self.setting_saved(qkey, qvalue, QString::from("link.no_settings"));
            return;
        };
        if self.setting_queue.is_none() {
            let queue = self.as_mut().start_setting_worker();
            self.as_mut().rust_mut().setting_queue = queue;
        }
        let job = SettingJob { link, key, value };
        let sent = self
            .setting_queue
            .as_ref()
            .is_some_and(|queue| queue.send(job).is_ok());
        if !sent {
            crate::log("setting: the worker is not there");
            self.as_mut().rust_mut().setting_queue = None;
            self.setting_saved(qkey, qvalue, QString::from("settings.not_saved"));
        }
    }

    /// The worker that sends changes one after another; `None` when its thread could not
    /// start.
    fn start_setting_worker(self: Pin<&mut Self>) -> Option<std::sync::mpsc::Sender<SettingJob>> {
        let (queue, jobs) = std::sync::mpsc::channel::<SettingJob>();
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("settings".into())
            .spawn(move || {
                // Ends when the Backend (the sending side) is gone.
                for job in jobs {
                    let SettingJob { link, key, value } = job;
                    let (stored, kind) = match daemon_link::set_setting(&link, &key, value.clone())
                    {
                        Ok(stored) => (stored, String::new()),
                        Err(e) => (value, e.kind()),
                    };
                    if !kind.is_empty() {
                        // The key is ours (the allowlist), never the value.
                        crate::log(&format!("setting {key} not kept: {kind}"));
                    }
                    let (qkey, stored) = (QString::from(&key), QString::from(&stored.to_string()));
                    let _ = qt.queue(move |this| {
                        this.setting_saved(qkey, stored, QString::from(&kind));
                    });
                }
            });
        match spawned {
            Ok(_) => Some(queue),
            Err(_) => {
                crate::log("setting: the thread could not start");
                None
            }
        }
    }

    pub fn set_library_base(
        mut self: Pin<&mut Self>,
        show_not_installed: bool,
        hidden: &QStringList,
    ) {
        let hidden: Vec<String> = hidden.iter().map(QString::to_string).collect();
        if self.hide_not_installed != show_not_installed && self.hidden_accounts == hidden {
            return;
        }
        {
            let mut r = self.as_mut().rust_mut();
            r.hide_not_installed = !show_not_installed;
            r.hidden_accounts = hidden;
        }
        let (query, filter, sort) = (self.query.clone(), self.filter.clone(), self.sort);
        self.show_view(query, filter, sort);
    }

    /// `filter` with the settings' part added (`setLibraryBase`).
    fn effective(&self, filter: &Filter) -> Filter {
        let mut filter = filter.clone();
        if self.hide_not_installed {
            filter.flags |= library_rows::FILTER_INSTALLED;
        }
        filter.hidden = self.hidden_accounts.clone();
        filter
    }

    pub fn saves_request(self: Pin<&mut Self>, tag: &QString, method: &QString, params: &QString) {
        let tag = tag.clone();
        let method = method.to_string();
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && saves_link::can_saves(link));
        let Some(link) = link else {
            self.saves_answer(tag, QString::default(), QString::from("link.unsupported"));
            return;
        };
        let Ok(params) = serde_json::from_str::<serde_json::Value>(&params.to_string()) else {
            self.saves_answer(tag, QString::default(), QString::from("rpc.invalid_params"));
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("saves".into())
            .spawn(move || {
                let answer = saves_link::request(&link, &method, params);
                let _ = qt.queue(move |this| match answer {
                    Ok(value) => this.saves_answer(
                        tag,
                        QString::from(&value.to_string()),
                        QString::default(),
                    ),
                    Err(kind) => {
                        // The machine key only: no game, no path.
                        crate::log(&format!("saves: {method} failed: {kind}"));
                        this.saves_answer(tag, QString::default(), QString::from(&kind))
                    }
                });
            });
        if spawned.is_err() {
            crate::log("saves: the thread could not start");
        }
    }

    pub fn request_trailer_cache(self: Pin<&mut Self>) {
        let Some(link) = self.cache_link() else {
            self.trailer_cache_ready(0.0, 0, 0.0, QString::from("link.no_cache"));
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("trailer cache".into())
            .spawn(move || {
                let answer = daemon_link::trailer_cache(&link);
                let _ = qt.queue(move |this| match answer {
                    Ok(c) => this.trailer_cache_ready(
                        c.bytes as f64,
                        i32::try_from(c.trailers).unwrap_or(i32::MAX),
                        c.limit_bytes as f64,
                        QString::default(),
                    ),
                    Err(e) => this.trailer_cache_ready(0.0, 0, 0.0, QString::from(&e.kind())),
                });
            });
        if spawned.is_err() {
            crate::log("trailer cache: the thread could not start");
            self.trailer_cache_ready(0.0, 0, 0.0, QString::from("link.no_cache"));
        }
    }

    pub fn clear_trailer_cache(self: Pin<&mut Self>) {
        let Some(link) = self.cache_link() else {
            self.trailer_cache_cleared(0.0, 0.0, QString::from("link.no_cache"));
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("trailer cache".into())
            .spawn(move || {
                let answer = daemon_link::clear_trailer_cache(&link);
                let _ = qt.queue(move |this| match answer {
                    Ok(c) => this.trailer_cache_cleared(
                        c.freed_bytes as f64,
                        c.left_bytes as f64,
                        QString::default(),
                    ),
                    Err(e) => {
                        crate::log(&format!("trailer cache: clearing failed: {}", e.kind()));
                        this.trailer_cache_cleared(0.0, 0.0, QString::from(&e.kind()));
                    }
                });
            });
        if spawned.is_err() {
            crate::log("trailer cache: the thread could not start");
            self.trailer_cache_cleared(0.0, 0.0, QString::from("link.no_cache"));
        }
    }

    fn cache_link(&self) -> Option<Link> {
        self.link.clone().filter(|link| {
            !link.client.is_closed()
                && daemon_link::supports_since(link, 2, daemon_link::FEATURE_TRAILER_CACHE)
        })
    }

    pub fn set_language(&self, lang: &QString) -> bool {
        let lang = lang.to_string();
        // Only the window's own languages; "" is the system's.
        if !lang.is_empty() && !crate::LANGUAGES.contains(&lang.as_str()) {
            return false;
        }
        let Ok(lang) = std::ffi::CString::new(lang) else {
            return false;
        };
        // SAFETY: a NUL-terminated string that outlives the call; a plain Qt call on the GUI
        // thread (QML calls this).
        unsafe { asobia_switch_translator(lang.as_ptr()) }
    }

    pub fn app_version(&self) -> QString {
        QString::from(env!("CARGO_PKG_VERSION"))
    }

    pub fn server_version(&self) -> QString {
        self.link
            .as_ref()
            .map(|link| QString::from(&crate::plain_text(&link.hello.server.version, 32)))
            .unwrap_or_default()
    }

    fn apply_load(mut self: Pin<&mut Self>, (link, result): LoadResult) {
        if link.is_some() {
            self.as_mut().rust_mut().link = link;
        }
        let (rows, listing_seq) = match result {
            Ok(listing) => listing,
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
        let n = rows.iter().filter(|r| !r.hidden).count();
        let start = rows
            .iter()
            .filter(|r| r.last_played > 0.0)
            .max_by(|a, b| a.last_played.total_cmp(&b.last_played))
            .map(|r| (QString::from(&r.id), QString::from(&r.name)));
        // The view the window asked for, even while the rows were still on their way.
        let view = library_rows::view(
            &rows,
            &self.query,
            &self.effective(&self.filter),
            self.sort,
            unix_now(),
        );
        let stores: QStringList = library_rows::stores(&rows)
            .into_iter()
            .map(|(id, _)| QString::from(&id))
            .collect();
        let accounts: QStringList = library_rows::accounts(&rows)
            .into_iter()
            .map(|(key, _)| QString::from(&key))
            .collect();
        let (can_install, can_trailers, can_details) =
            self.link.as_ref().map_or((false, false, false), |link| {
                (
                    daemon_link::supports(link, daemon_link::FEATURE_INSTALL),
                    daemon_link::supports(link, daemon_link::FEATURE_TRAILERS),
                    daemon_link::supports_since(link, 3, daemon_link::FEATURE_DETAILS),
                )
            });
        let can_trailer_cache = self.cache_link().is_some();
        let can_launch = self.link.as_ref().is_some_and(launch_link::can_launch);
        let can_queue = self
            .link
            .as_ref()
            .is_some_and(|link| !link.client.is_closed() && install_link::can_queue(link));
        let can_plan = self
            .link
            .as_ref()
            .is_some_and(|link| !link.client.is_closed() && install_link::can_plan(link));
        let can_epic = self
            .link
            .as_ref()
            .is_some_and(|link| !link.client.is_closed() && epic_link::can_epic(link));
        let can_epic_ways = self
            .link
            .as_ref()
            .is_some_and(|link| !link.client.is_closed() && epic_link::can_sign_in_ways(link));
        let can_add_games = self.add_link().is_some();
        let can_saves = self
            .link
            .as_ref()
            .is_some_and(|link| !link.client.is_closed() && saves_link::can_saves(link));
        let can_game_actions = self
            .link
            .as_ref()
            .is_some_and(|link| !link.client.is_closed() && daemon_link::can_game_actions(link));
        let (can_history, can_about) = self.link.as_ref().map_or((false, false), |link| {
            let open = !link.client.is_closed();
            (
                open && daemon_link::can_history(link),
                open && daemon_link::can_about(link),
            )
        });
        let can_open_folder = self
            .link
            .as_ref()
            .is_some_and(|link| !link.client.is_closed() && daemon_link::can_open_folder(link));
        let can_media = self
            .link
            .as_ref()
            .is_some_and(|link| !link.client.is_closed() && daemon_link::can_media(link));
        let can_movies = self
            .link
            .as_ref()
            .is_some_and(|link| !link.client.is_closed() && daemon_link::can_movies(link));
        let can_trailer_quality = self
            .link
            .as_ref()
            .is_some_and(|link| !link.client.is_closed() && daemon_link::can_trailer_quality(link));
        let can_trailer_switch = self
            .link
            .as_ref()
            .is_some_and(|link| !link.client.is_closed() && daemon_link::can_trailer_switch(link));
        // SAFETY: begin/end reset bracket the only change of the rows, on the Qt thread.
        unsafe { self.as_mut().begin_reset_model() };
        {
            let mut r = self.as_mut().rust_mut();
            r.rows = rows;
            // A launch the window knows takes no copy ends without one (see apply_news).
            let without_copy = r.launches_without_copy.clone();
            for row in r.rows.iter_mut() {
                if row.play_state == "exiting" && without_copy.contains(&row.id) {
                    row.play_state = "finishing";
                }
            }
            r.visible = view.visible;
            r.listing_seq = listing_seq;
        }
        // SAFETY: see begin_reset_model above.
        unsafe { self.as_mut().end_reset_model() };
        self.as_mut().set_total(to_i32(n));
        self.as_mut().set_stores(stores);
        self.as_mut().set_accounts(accounts);
        self.as_mut().set_can_install(can_install);
        self.as_mut().set_can_trailers(can_trailers);
        self.as_mut().set_can_details(can_details);
        self.as_mut().set_can_trailer_cache(can_trailer_cache);
        self.as_mut().set_can_launch(can_launch);
        self.as_mut().set_can_queue(can_queue);
        self.as_mut().set_can_plan(can_plan);
        self.as_mut().set_can_epic(can_epic);
        self.as_mut().set_can_epic_ways(can_epic_ways);
        if let Some(link) = self
            .link
            .clone()
            .filter(|_| can_launch || can_queue || can_epic)
        {
            self.as_mut().follow_events(&link);
        }
        if can_epic {
            self.as_mut().epic_refresh();
        } else {
            self.as_mut().set_epic_state(QString::from("{}"));
        }
        match self.link.clone().filter(|_| can_queue) {
            Some(link) => self.as_mut().list_jobs(&link),
            // A daemon without the queue (after a reconnect): no job of an earlier one stays.
            None => {
                self.as_mut().rust_mut().jobs.clear();
                self.as_mut().set_install_jobs(QString::from("[]"));
            }
        }
        self.as_mut().set_can_add_games(can_add_games);
        self.as_mut().set_can_saves(can_saves);
        self.as_mut().set_can_game_actions(can_game_actions);
        self.as_mut().set_can_history(can_history);
        self.as_mut().set_can_about(can_about);
        self.as_mut().set_can_open_folder(can_open_folder);
        self.as_mut().set_can_media(can_media);
        self.as_mut().set_can_movies(can_movies);
        self.as_mut().set_can_trailer_quality(can_trailer_quality);
        self.as_mut().set_can_trailer_switch(can_trailer_switch);
        let revision = self.library_revision.saturating_add(1);
        self.as_mut().set_library_revision(revision);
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
        self: Pin<&mut Self>,
        query: &QString,
        flags: i32,
        stores: &QStringList,
        accounts: &QStringList,
        sort: i32,
    ) {
        let query = query.to_string();
        let filter = filter_of(flags, stores, accounts);
        self.show_view(query, filter, sort);
    }

    /// Shows the rows of `query`, `filter` (with the settings' part) and `sort`, in as few
    /// model changes as the change allows (see `set_filter`).
    fn show_view(mut self: Pin<&mut Self>, query: String, filter: Filter, sort: i32) {
        let view = library_rows::view(
            &self.rows,
            &query,
            &self.effective(&filter),
            sort,
            unix_now(),
        );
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

    pub fn request_hero_scheme(&self, id: &QString) -> QString {
        let Some(Some(seed)) = self.hero_seeds.get(&id.to_string()) else {
            return QString::default();
        };
        let variant = scheme::variant_by_name(&self.variant.to_string());
        QString::from(&scheme::pack(*seed, &variant))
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

    pub fn hero_shade(
        &self,
        id: &QString,
        geometry: &QList<f64>,
        text: &QString,
        veil: &QString,
        fade: &QString,
        art_seen: bool,
    ) -> f64 {
        let geometry: Vec<f64> = geometry.iter().copied().collect();
        let colour = |c: &QString| scheme::parse_hex(&c.to_string());
        let (Some(text), Some(veil), Some(fade)) = (colour(text), colour(veil), colour(fade))
        else {
            return 1.0;
        };
        let Some(query) = hero_shade::query_from(&geometry, text, veil, fade) else {
            return 1.0;
        };
        let art = self
            .hero_sample_of(id)
            .filter(|_| art_seen)
            .map(|(small, _)| small);
        hero_shade::veil(art, &query)
    }

    pub fn hero_busy(&self, id: &QString, region: &QList<f64>) -> f64 {
        let r: Vec<f64> = region.iter().copied().collect();
        let [x0, y0, x1, y1] = r[..] else {
            return -1.0;
        };
        let full = self.hero_sample_of(id).map(|(_, full)| full);
        hero_shade::busyness(full, [x0, y0, x1, y1]).unwrap_or(-1.0)
    }

    pub fn logo_trim(&self, id: &QString) -> QList<f64> {
        let mut list = QList::default();
        let id = id.to_string();
        if let Some((_, _, trim)) = self.logo_trim.as_ref().filter(|(of, _, _)| *of == id) {
            for v in trim {
                list.append(*v);
            }
        }
        list
    }

    pub fn logo_halo(&self, id: &QString, place: &QList<f64>) -> QList<f64> {
        let mut list = QList::default();
        let p: Vec<f64> = place.iter().copied().collect();
        let [x0, y0, x1, y1] = p[..] else {
            return list;
        };
        let key = id.to_string();
        let Some((_, logo, trim)) = self.logo_trim.as_ref().filter(|(of, _, _)| *of == key) else {
            return list;
        };
        let full = self.hero_sample_of(id).map(|(_, full)| full);
        if let Some((need, light)) = hero_shade::logo_halo(full, logo, *trim, [x0, y0, x1, y1]) {
            list.append(need);
            list.append(if light { 1.0 } else { 0.0 });
        }
        list
    }

    /// The samples of game `id`'s hero, when they are the ones kept.
    fn hero_sample_of(&self, id: &QString) -> Option<(&cover_seed::Sample, &cover_seed::Sample)> {
        let id = id.to_string();
        self.hero_sample
            .as_ref()
            .filter(|(of, _, _)| *of == id)
            .map(|(_, small, full)| (small, full))
    }

    /// The hero of game `id` read (on the details thread): kept for the spot, the latest only.
    fn hero_sampled(
        mut self: Pin<&mut Self>,
        id: String,
        small: cover_seed::Sample,
        full: cover_seed::Sample,
        seed: Option<Argb>,
    ) {
        let qid = QString::from(&id);
        let seeds = &mut self.as_mut().rust_mut().hero_seeds;
        if seeds.len() >= MAX_COVER_SEEDS && !seeds.contains_key(&id) {
            seeds.clear();
        }
        seeds.insert(id.clone(), seed);
        self.as_mut().rust_mut().hero_sample = Some((id, small, full));
        self.as_mut().set_hero_sample_id(qid);
    }

    /// The margins of game `id`'s logo found (on the details thread), the latest only.
    fn logo_trimmed(
        mut self: Pin<&mut Self>,
        id: String,
        sample: cover_seed::Sample,
        trim: [f64; 5],
    ) {
        let qid = QString::from(&id);
        self.as_mut().rust_mut().logo_trim = Some((id, sample, trim));
        self.as_mut().set_logo_trim_id(qid);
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

    pub fn seed_scheme(&self, color: &QString) -> QString {
        let variant = scheme::variant_by_name(&self.variant.to_string());
        // A seed that cannot be read ("" for "no colour of my own") falls back
        // to the default one, so the window always has a scheme to wear.
        let seed = scheme::parse_hex(&color.to_string()).unwrap_or_else(scheme::default_seed);
        QString::from(&scheme::pack(seed, &variant))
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
        let filter = self.effective(&filter_of(flags, stores, accounts));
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

    pub fn account_avatar(&self, key: &QString) -> QString {
        let key = key.to_string();
        self.rows
            .iter()
            .flat_map(|r| &r.accounts)
            .find(|a| a.key == key && !a.avatar.is_empty())
            .map(|a| QString::from(&a.avatar))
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
            .map(|a| {
                format!(
                    "{}\t{}\t{}\t{}",
                    u8::from(a.played),
                    a.playtime_s,
                    a.avatar,
                    a.name
                )
            })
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

    pub fn hidden_of(&self, id: &QString) -> i32 {
        let id = id.to_string();
        self.rows
            .iter()
            .find(|r| r.id == id)
            .map_or(-1, |r| i32::from(r.hidden))
    }

    pub fn protection_of(&self, id: &QString) -> QString {
        let id = id.to_string();
        self.rows
            .iter()
            .find(|r| r.id == id)
            .map(|r| QString::from(r.protection))
            .unwrap_or_default()
    }

    pub fn install_block_of(&self, id: &QString) -> QString {
        let id = id.to_string();
        let block = self
            .rows
            .iter()
            .find(|r| r.id == id)
            .map_or("", |r| r.install_block);
        QString::from(block)
    }

    pub fn install(self: Pin<&mut Self>, id: &QString) {
        let qid = id.clone();
        let id = id.to_string();
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_install);
        let Some(link) = link else {
            self.install_finished(qid, QString::from("link.unsupported"), QString::default());
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("game install".into())
            .spawn(move || {
                let (kind, job) = match daemon_link::install(&link, &id) {
                    Ok(job) => (String::new(), job.unwrap_or_default()),
                    Err(e) => (e.kind(), String::new()),
                };
                if !kind.is_empty() {
                    crate::log(&format!("install failed: {kind}"));
                }
                let _ = qt.queue(move |this| {
                    this.install_finished(qid, QString::from(&kind), QString::from(&job));
                });
            });
        if spawned.is_err() {
            crate::log("install: the thread could not start");
        }
    }

    pub fn install_plan(mut self: Pin<&mut Self>, id: &QString, disk: &QString, pick_folder: bool) {
        let qid = id.clone();
        let failed_id = qid.clone();
        let seq = self.plan_seq.wrapping_add(1);
        self.as_mut().rust_mut().plan_seq = seq;
        let (id, disk) = (id.to_string(), disk.to_string());
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_plan);
        let Some(link) = link else {
            self.install_planned(qid, QString::default(), QString::from("link.unsupported"));
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("install plan".into())
            .spawn(move || {
                let (plan, kind) = match install_link::plan(&link, &id, &disk, pick_folder) {
                    Ok(plan) => (plan, String::new()),
                    Err(e) => (String::new(), e.kind()),
                };
                if !kind.is_empty() {
                    crate::log(&format!("install plan failed: {kind}"));
                }
                let _ = qt.queue(move |this| {
                    if this.plan_seq == seq {
                        this.install_planned(qid, QString::from(&plan), QString::from(&kind));
                    }
                });
            });
        if spawned.is_err() {
            crate::log("install plan: the thread could not start");
            // The dialog stops waiting and says so.
            self.install_planned(failed_id, QString::default(), QString::from("rpc.internal"));
        }
    }

    pub fn install_start(self: Pin<&mut Self>, id: &QString, plan: &QString) {
        let qid = id.clone();
        let failed_id = qid.clone();
        let (id, plan) = (id.to_string(), plan.to_string());
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_plan);
        let Some(link) = link else {
            self.install_finished(qid, QString::from("link.unsupported"), QString::default());
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("install start".into())
            .spawn(move || {
                let (kind, job) = match install_link::start(&link, &id, &plan) {
                    Ok(job) => (String::new(), job),
                    Err(e) => (e.kind(), String::new()),
                };
                if !kind.is_empty() {
                    crate::log(&format!("install start failed: {kind}"));
                }
                let _ = qt.queue(move |this| {
                    this.install_finished(qid, QString::from(&kind), QString::from(&job));
                });
            });
        if spawned.is_err() {
            crate::log("install start: the thread could not start");
            self.install_finished(failed_id, QString::from("rpc.internal"), QString::default());
        }
    }

    pub fn open_folder(self: Pin<&mut Self>, id: &QString) {
        let qid = id.clone();
        let id = id.to_string();
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_open_folder);
        let Some(link) = link else {
            self.folder_opened(qid, QString::from("link.unsupported"));
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("game folder".into())
            .spawn(move || {
                let kind = match daemon_link::open_folder(&link, &id) {
                    Ok(()) => String::new(),
                    Err(e) => e.kind(),
                };
                if !kind.is_empty() {
                    // The machine key only: no game id, no path.
                    crate::log(&format!("game folder failed: {kind}"));
                }
                let _ = qt.queue(move |this| this.folder_opened(qid, QString::from(&kind)));
            });
        if spawned.is_err() {
            crate::log("game folder: the thread could not start");
        }
    }

    pub fn installed_by_of(&self, id: &QString) -> QString {
        let id = id.to_string();
        self.rows
            .iter()
            .find(|r| r.id == id)
            .map(|r| QString::from(&r.installed_by))
            .unwrap_or_default()
    }

    pub fn install_act(self: Pin<&mut Self>, verb: &QString, id: &QString, policy: &QString) {
        let (qid, qverb) = (id.clone(), verb.clone());
        let verb = verb.to_string();
        let link = self.link.clone().filter(|link| {
            !link.client.is_closed()
                && self.can_queue
                && matches!(verb.as_str(), "update" | "repair" | "uninstall")
        });
        let Some(link) = link else {
            self.install_acted(qid, qverb, QString::from("link.unsupported"));
            return;
        };
        let (id, policy) = (id.to_string(), policy.to_string());
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("game install act".into())
            .spawn(move || {
                let kind = match install_link::act(&link, &verb, &id, &policy) {
                    Ok(_) => String::new(),
                    Err(e) => e.kind(),
                };
                if !kind.is_empty() {
                    // The machine key only: no game id.
                    crate::log(&format!("install {verb} refused: {kind}"));
                }
                let _ = qt.queue(move |this| this.install_acted(qid, qverb, QString::from(&kind)));
            });
        if spawned.is_err() {
            crate::log("install act: the thread could not start");
        }
    }

    pub fn epic_refresh(self: Pin<&mut Self>) {
        let Some(link) = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_epic)
        else {
            return;
        };
        let qt = self.qt_thread();
        let asked = self.epic_news;
        let spawned = std::thread::Builder::new()
            .name("epic accounts".into())
            .spawn(move || match epic_link::state(&link) {
                Ok(state) => {
                    let json = epic_link::to_json(&state);
                    let _ = qt.queue(move |this| {
                        // An event came after it was asked: the event is at least as new.
                        if epic_link::reading_is_current(asked, this.epic_news) {
                            this.set_epic_state(QString::from(&json));
                        }
                    });
                }
                Err(e) => crate::log(&format!("epic accounts failed: {}", e.kind())),
            });
        if spawned.is_err() {
            crate::log("epic accounts: the thread could not start");
        }
    }

    pub fn epic_sign_in(self: Pin<&mut Self>, get_tool: bool, account: &QString, way: &QString) {
        let account = account.to_string();
        let way = epic_link::way_of(&way.to_string());
        // The browser way only with a daemon that has it: an older one would refuse the
        // unknown field's value, or worse, ignore it and open a window.
        if way == asobia_rpc::methods::epic::EpicSignInWay::Browser && !self.can_epic_ways {
            self.epic_acted(QString::from("sign_in"), QString::from("link.unsupported"));
            return;
        }
        self.epic_call("sign_in", move |link| {
            epic_link::sign_in(link, get_tool, &account, way)
        });
    }

    pub fn epic_sign_in_code(self: Pin<&mut Self>, text: &QString) {
        // Moved into the call's thread and dropped there once sent (epic_link wipes it).
        let text = text.to_string();
        self.epic_call("sign_in_code", move |link| {
            epic_link::sign_in_code(link, text)
        });
    }

    pub fn epic_sign_in_cancel(self: Pin<&mut Self>) {
        self.epic_call("cancel", epic_link::cancel);
    }

    pub fn epic_sign_out(self: Pin<&mut Self>, account: &QString) {
        let account = account.to_string();
        self.epic_call("sign_out", move |link| epic_link::sign_out(link, &account));
    }

    /// One Epic account call on a thread; ends with `epicActed(action, kind)`, then the state
    /// is read again (the events bring the steps; this catches a daemon whose event was lost).
    fn epic_call(
        self: Pin<&mut Self>,
        action: &'static str,
        call: impl FnOnce(&Link) -> Result<(), LinkError> + Send + 'static,
    ) {
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_epic);
        let Some(link) = link else {
            self.epic_acted(QString::from(action), QString::from("link.unsupported"));
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("epic call".into())
            .spawn(move || {
                let kind = match call(&link) {
                    Ok(()) => String::new(),
                    Err(e) => e.kind(),
                };
                if !kind.is_empty() {
                    // The machine key only: no account, no name.
                    crate::log(&format!("epic {action} refused: {kind}"));
                }
                let _ = qt.queue(move |mut this| {
                    this.as_mut()
                        .epic_acted(QString::from(action), QString::from(&kind));
                    this.epic_refresh();
                });
            });
        if spawned.is_err() {
            crate::log("epic call: the thread could not start");
        }
    }

    pub fn install_control(self: Pin<&mut Self>, action: &QString, job: &QString) {
        let (qjob, qaction) = (job.clone(), action.clone());
        let action = action.to_string();
        let link = self.link.clone().filter(|link| {
            !link.client.is_closed()
                && self.can_queue
                && matches!(action.as_str(), "pause" | "resume" | "cancel")
        });
        let Some(link) = link else {
            self.install_controlled(qjob, qaction, QString::from("link.unsupported"));
            return;
        };
        let job = job.to_string();
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("install control".into())
            .spawn(move || {
                let kind = match install_link::control(&link, &action, &job) {
                    Ok(()) => String::new(),
                    Err(e) => e.kind(),
                };
                if !kind.is_empty() {
                    crate::log(&format!("install {action} refused: {kind}"));
                }
                let _ = qt.queue(move |this| {
                    this.install_controlled(qjob, qaction, QString::from(&kind));
                });
            });
        if spawned.is_err() {
            crate::log("install control: the thread could not start");
        }
    }

    /// Lists the queue in the background (at each load, and again when events were
    /// dropped); the news that came meanwhile are applied over it (`apply_jobs`). A call
    /// that fails is tried again a few times; if it never works, the news go through over
    /// what was known instead of waiting forever.
    fn list_jobs(mut self: Pin<&mut Self>, link: &Link) {
        let connection = daemon_link::connection_key(link);
        let asked = self.as_mut().rust_mut().jobs.ask_on(connection);
        let link = link.clone();
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("install list".into())
            .spawn(move || {
                for wait in [0, 1, 3] {
                    std::thread::sleep(std::time::Duration::from_secs(wait));
                    if link.client.is_closed() {
                        break;
                    }
                    match install_link::list(&link) {
                        Ok((rows, seq)) => {
                            let _ = qt.queue(move |this| this.apply_jobs(asked, rows, seq));
                            return;
                        }
                        Err(e) => crate::log(&format!("install list failed: {}", e.kind())),
                    }
                }
                let _ = qt.queue(move |this| this.jobs_list_failed(asked));
            });
        if spawned.is_err() {
            crate::log("install list: the thread could not start");
            self.jobs_list_failed(asked);
        }
    }

    /// The queue's listing `asked`, on the Qt thread: it replaces the jobs (if no newer
    /// listing was asked for since), then the news that came after it was taken apply.
    fn apply_jobs(mut self: Pin<&mut Self>, asked: u64, rows: Vec<install_link::JobRow>, seq: u64) {
        let json = {
            let mut r = self.as_mut().rust_mut();
            if !r.jobs.listed(asked, rows, seq) {
                return;
            }
            install_link::to_json(r.jobs.rows())
        };
        self.set_install_jobs(QString::from(&json));
    }

    /// The listing `asked` never came: the news that waited go through.
    fn jobs_list_failed(mut self: Pin<&mut Self>, asked: u64) {
        let json = {
            let mut r = self.as_mut().rust_mut();
            if !r.jobs.list_failed(asked) {
                return;
            }
            install_link::to_json(r.jobs.rows())
        };
        self.set_install_jobs(QString::from(&json));
    }

    /// Events were dropped: the queue is listed again (its news may be among them).
    fn relist_jobs(mut self: Pin<&mut Self>) {
        if !self.can_queue {
            return;
        }
        if let Some(link) = self.link.clone().filter(|link| !link.client.is_closed()) {
            self.as_mut().list_jobs(&link);
        }
    }

    /// One `install.changed`, on the Qt thread.
    fn apply_job(mut self: Pin<&mut Self>, seq: u64, row: install_link::JobRow) {
        let json = {
            let mut r = self.as_mut().rust_mut();
            if !r.jobs.news(seq, row) {
                return;
            }
            install_link::to_json(r.jobs.rows())
        };
        self.set_install_jobs(QString::from(&json));
    }

    pub fn smoke_install_calls(&self) -> QString {
        if std::env::var("ASOBIA_SMOKE").as_deref() != Ok("1") {
            return QString::default();
        }
        QString::from(&crate::fake_daemon::install_asks().join(","))
    }

    pub fn smoke_set_jobs(self: Pin<&mut Self>, json: &QString) {
        if std::env::var("ASOBIA_SMOKE").as_deref() != Ok("1") {
            return;
        }
        self.set_install_jobs(json.clone());
    }

    pub fn smoke_epic_window(&self, available: bool) {
        if std::env::var("ASOBIA_SMOKE").as_deref() != Ok("1") {
            return;
        }
        crate::fake_epic::set_window_available(available);
    }

    pub fn smoke_folder_calls(&self) -> QString {
        if std::env::var("ASOBIA_SMOKE").as_deref() != Ok("1") {
            return QString::default();
        }
        QString::from(&crate::fake_tabs::folder_calls().join(","))
    }

    pub fn play(self: Pin<&mut Self>, id: &QString, pre_snapshot: &QString) {
        let qid = id.clone();
        let id = id.to_string();
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_launch);
        let Some(link) = link else {
            self.launch_failed(qid, QString::from("link.no_launch"), -1);
            return;
        };
        let policy = launch_link::policy(&pre_snapshot.to_string());
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("game launch".into())
            .spawn(move || {
                // Accepted: the news come as events (`follow_events`).
                if let Err(refusal) = launch_link::launch(&link, &id, policy) {
                    // The machine key only: no game id.
                    crate::log(&format!("launch refused: {}", refusal.kind));
                    let missing = refusal
                        .missing
                        .map_or(-1, |n| i32::try_from(n).unwrap_or(i32::MAX));
                    let kind = QString::from(&refusal.kind);
                    let _ = qt.queue(move |this| this.launch_failed(qid, kind, missing));
                }
            });
        if spawned.is_err() {
            crate::log("launch: the thread could not start");
        }
    }

    pub fn game_name(&self, id: &QString) -> QString {
        let id = id.to_string();
        self.rows
            .iter()
            .find(|r| r.id == id)
            .map(|r| QString::from(&r.name))
            .unwrap_or_default()
    }

    pub fn game_cover(&self, id: &QString) -> QString {
        let id = id.to_string();
        self.rows
            .iter()
            .find(|r| r.id == id)
            .map(|r| QString::from(&r.cover))
            .unwrap_or_default()
    }

    pub fn preview_card(
        &self,
        path: &QString,
        title: &QString,
        icon: &QString,
        seed: &QString,
    ) -> QString {
        let title = crate::plain_text(&title.to_string(), library_rows::MAX_TITLE_CHARS);
        QString::from(&card_art::preview(
            &path.to_string(),
            &title,
            &icon.to_string(),
            scheme::parse_hex(&seed.to_string()),
        ))
    }

    pub fn game_icon(&self, id: &QString) -> QString {
        let id = id.to_string();
        self.rows
            .iter()
            .find(|r| r.id == id)
            .map(|r| QString::from(&r.icon))
            .unwrap_or_default()
    }

    pub fn game_hue(&self, id: &QString) -> f64 {
        let id = id.to_string();
        self.rows
            .iter()
            .find(|r| r.id == id)
            .map_or(-1.0, |r| r.hue)
    }

    pub fn game_playtime(&self, id: &QString) -> f64 {
        let id = id.to_string();
        self.rows
            .iter()
            .find(|r| r.id == id)
            .map_or(-1.0, |r| r.playtime_s as f64)
    }

    pub fn play_state_of(&self, id: &QString) -> QString {
        let id = id.to_string();
        let state = self
            .rows
            .iter()
            .find(|r| r.id == id)
            .map_or("idle", |r| r.play_state);
        QString::from(state)
    }

    /// Follows the daemon's events on a thread of their own, once per connection: the
    /// play states and the ends of launches. The thread ends when the connection does.
    fn follow_events(self: Pin<&mut Self>, link: &Link) {
        let Some(events) = daemon_link::take_events(link) else {
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("daemon events".into())
            .spawn(move || {
                use std::sync::mpsc::RecvTimeoutError;
                loop {
                    match events.recv_timeout(std::time::Duration::from_secs(1)) {
                        Ok(event) => {
                            // The daemon's scan found the games changed (1.11): list again.
                            if library_rows::is_library_changed(&event) {
                                if qt.queue(|this| this.refresh_library()).is_err() {
                                    return;
                                }
                                continue;
                            }
                            // Epic's accounts or the sign-in changed (1.17).
                            if let Some(state) = epic_link::news(&event) {
                                let json = epic_link::to_json(&state);
                                let applied = qt.queue(move |mut this| {
                                    let news = this.epic_news.wrapping_add(1);
                                    this.as_mut().rust_mut().epic_news = news;
                                    this.set_epic_state(QString::from(&json));
                                });
                                if applied.is_err() {
                                    return;
                                }
                                continue;
                            }
                            // A job of Asobia's downloads changed (1.16).
                            if let Some((seq, row)) = install_link::news(&event) {
                                if qt.queue(move |this| this.apply_job(seq, row)).is_err() {
                                    return;
                                }
                                continue;
                            }
                            let news =
                                launch_link::news(&event).or_else(|| saves_link::news(&event));
                            if let Some(news) = news {
                                // Err only when the Backend is gone: nobody listens then.
                                if qt.queue(move |this| this.apply_news(news)).is_err() {
                                    return;
                                }
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                    if events.missed() > 0 {
                        crate::log("daemon events: some were dropped; the states may lag");
                        // The downloads' end may be among them: their list is read again,
                        // and so are Epic's accounts (their news may be among them too).
                        let relisted = qt.queue(|mut this| {
                            this.as_mut().relist_jobs();
                            if this.can_epic {
                                this.epic_refresh();
                            }
                        });
                        if relisted.is_err() {
                            return;
                        }
                    }
                }
            });
        if spawned.is_err() {
            crate::log("daemon events: the thread could not start");
        }
    }

    /// `library.changed`: lists the library again in the background and shows what differs,
    /// without the loading state, the page that is open or the colours of the window.
    fn refresh_library(self: Pin<&mut Self>) {
        // A load in progress lists the new state anyway.
        if self.status.to_string() != "ready" {
            return;
        }
        let Some(link) = self.link.clone().filter(|link| !link.client.is_closed()) else {
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("library refresh".into())
            .spawn(move || match daemon_link::library(&link) {
                Ok(list) => {
                    let (mut rows, _) = library_rows::rows(&list.games);
                    card_art::dress(&mut rows);
                    let seq = list.state_seq;
                    let _ = qt.queue(move |this| this.apply_refresh(rows, seq));
                }
                Err(e) => crate::log(&format!("library refresh failed: {}", e.kind())),
            });
        if spawned.is_err() {
            crate::log("library refresh: the thread could not start");
        }
    }

    /// A listing taken after `library.changed`, on the Qt thread. Cards that stay stay: when
    /// the same games are in the same places only their data is read again; otherwise the
    /// grid starts over and the window puts its scroll position back.
    fn apply_refresh(mut self: Pin<&mut Self>, mut rows: Vec<Row>, listing_seq: u64) {
        // Older than what is shown (two listings raced), or the window is not showing one.
        if self.status.to_string() != "ready" || listing_seq < self.listing_seq {
            return;
        }
        if rows == self.rows {
            self.as_mut().rust_mut().listing_seq = listing_seq;
            return;
        }
        // A launch the window knows takes no copy ends without one (see apply_news).
        let without_copy = self.launches_without_copy.clone();
        for row in rows.iter_mut() {
            if row.play_state == "exiting" && without_copy.contains(&row.id) {
                row.play_state = "finishing";
            }
        }
        let view = library_rows::view(
            &rows,
            &self.query,
            &self.effective(&self.filter),
            self.sort,
            unix_now(),
        );
        let kind = library_rows::refresh_kind(&self.rows, &self.visible, &rows, &view.visible);
        let n = rows.iter().filter(|r| !r.hidden).count();
        let stores: QStringList = library_rows::stores(&rows)
            .into_iter()
            .map(|(id, _)| QString::from(&id))
            .collect();
        let accounts: QStringList = library_rows::accounts(&rows)
            .into_iter()
            .map(|(key, _)| QString::from(&key))
            .collect();
        match kind {
            library_rows::Refresh::InPlace => {
                {
                    let mut r = self.as_mut().rust_mut();
                    r.rows = rows;
                    r.visible = view.visible;
                    r.listing_seq = listing_seq;
                }
                if !self.visible.is_empty() {
                    let top = self.index(0, 0, &QModelIndex::default());
                    let bottom =
                        self.index(to_i32(self.visible.len()) - 1, 0, &QModelIndex::default());
                    self.as_mut().data_changed(&top, &bottom, &QList::default());
                }
            }
            library_rows::Refresh::Restart => {
                crate::log(&format!("library: changed, {} games now", rows.len()));
                self.as_mut().library_restarting();
                // SAFETY: begin/end reset bracket the only change of the rows, on the Qt thread.
                unsafe { self.as_mut().begin_reset_model() };
                {
                    let mut r = self.as_mut().rust_mut();
                    r.rows = rows;
                    r.visible = view.visible;
                    r.listing_seq = listing_seq;
                }
                // SAFETY: see begin_reset_model above.
                unsafe { self.as_mut().end_reset_model() };
                self.as_mut().library_restarted();
            }
        }
        self.as_mut().set_total(to_i32(n));
        self.as_mut().set_stores(stores);
        self.as_mut().set_accounts(accounts);
        let revision = self.library_revision.saturating_add(1);
        self.as_mut().set_library_revision(revision);
        let count = to_i32(self.visible.len());
        self.as_mut().set_count(count);
    }

    /// One piece of news on the Qt thread: the row's state (and time) and the signals.
    fn apply_news(mut self: Pin<&mut Self>, news: News) {
        match news {
            News::State {
                seq,
                game,
                state,
                playtime_s,
                last_played,
                copy,
            } => {
                match copy {
                    Some(false) => {
                        self.as_mut()
                            .rust_mut()
                            .launches_without_copy
                            .insert(game.clone());
                    }
                    Some(true) => {
                        self.as_mut().rust_mut().launches_without_copy.remove(&game);
                    }
                    None => {}
                }
                // Honest words: with no copy to make, the end of a launch is only that.
                let state = if state == "exiting" && self.launches_without_copy.contains(&game) {
                    "finishing"
                } else {
                    state
                };
                // Older than the listing on screen: it already shows this or a later state.
                if seq <= self.listing_seq {
                    return;
                }
                let Some(at) = self.rows.iter().position(|r| r.id == game) else {
                    return;
                };
                {
                    let mut r = self.as_mut().rust_mut();
                    let row = &mut r.rows[at];
                    row.play_state = state;
                    if let Some(playtime) = playtime_s {
                        row.playtime_s = playtime;
                    }
                    if let Some(last) = last_played.filter(|&t| t > 0) {
                        row.last_played = last as f64;
                    }
                }
                if let Some(shown) = self.visible.iter().position(|&i| i == at) {
                    let index = self.index(to_i32(shown), 0, &QModelIndex::default());
                    self.as_mut()
                        .data_changed(&index, &index, &QList::default());
                }
                // Once a session ended, its game is the rail's "Continue" (not while it
                // runs: the author, 27.11.2026), without waiting for the next listing.
                if state == "idle" && last_played.is_some_and(|t| t > 0) {
                    let name = QString::from(&self.rows[at].name);
                    self.as_mut().set_start_id(QString::from(&game));
                    self.as_mut().set_start_name(name);
                }
                let playtime = playtime_s.map_or(-1.0, |p| p as f64);
                let last = last_played.map_or(-1.0, |t| t as f64);
                self.play_state_changed(QString::from(&game), QString::from(state), playtime, last);
            }
            News::SavesJob {
                game,
                operation,
                state,
                error_kind,
                waiting,
                unchanged,
            } => {
                if !error_kind.is_empty() {
                    crate::log(&format!("{operation} {state}: {error_kind}"));
                }
                self.saves_job_ended(
                    QString::from(&game),
                    QString::from(&operation),
                    QString::from(state),
                    QString::from(&error_kind),
                    QString::from(
                        &serde_json::json!({ "waiting": waiting, "unchanged": unchanged })
                            .to_string(),
                    ),
                );
            }
            News::Failed { game, mut refusal } => {
                let without_copy = self.as_mut().rust_mut().launches_without_copy.remove(&game);
                if without_copy && refusal.kind == "launch.tracking_lost" {
                    // "I'll make the copy next time" would not be true.
                    refusal.kind = "launch.tracking_lost.no_copy".to_owned();
                }
                crate::log(&format!("launch failed: {}", refusal.kind));
                let missing = refusal
                    .missing
                    .map_or(-1, |n| i32::try_from(n).unwrap_or(i32::MAX));
                self.launch_failed(QString::from(&game), QString::from(&refusal.kind), missing);
            }
        }
    }

    pub fn request_details(self: Pin<&mut Self>, id: &QString) {
        let qid = id.clone();
        let id = id.to_string();
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_details);
        let Some(link) = link else {
            self.details_ready(qid, QString::default(), QString::default(), -1, 0.0);
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("game details".into())
            .spawn(move || {
                // Only locations the window loads (the cover's rules); anything else is none.
                let url = |path: Option<&str>| {
                    QString::from(&path.and_then(library_rows::cover_url).unwrap_or_default())
                };
                let (hero, logo, place, snapshots, last) = match daemon_link::details(&link, &id) {
                    Ok(d) => {
                        let logo = url(d.logo.as_deref());
                        let place = shown_logo_place(&logo.to_string(), d.logo_position);
                        (
                            url(d.hero.as_deref()),
                            logo,
                            QString::from(&place),
                            i32::try_from(d.snapshot_count).unwrap_or(i32::MAX),
                            d.last_snapshot
                                .map_or(0.0, |s| s.created_at.as_second() as f64),
                        )
                    }
                    Err(e) => {
                        // The machine key only: no game id, no path.
                        crate::log(&format!("game page details failed: {}", e.kind()));
                        (
                            QString::default(),
                            QString::default(),
                            logo_place(None),
                            -1,
                            0.0,
                        )
                    }
                };
                let (hero_url, logo_url) = (hero.to_string(), logo.to_string());
                let _ = qt.queue(move |mut this| {
                    this.as_mut().logo_place_ready(qid.clone(), place);
                    this.details_ready(qid, hero, logo, snapshots, last)
                });
                // Then the logo's margins and the art read for the spot: after the page has its
                // art to show.
                if let Some((sample, trim)) = Some(&logo_url)
                    .filter(|u| !u.is_empty())
                    .and_then(|u| hero_shade::logo(u))
                {
                    let id = id.clone();
                    let _ = qt.queue(move |this| this.logo_trimmed(id, sample, trim));
                }
                if !hero_url.is_empty() {
                    let started = std::time::Instant::now();
                    match hero_shade::samples(&hero_url) {
                        Ok((small, full)) => {
                            let read = started.elapsed();
                            // The banner's colour, for the page to wear (the small sample is
                            // plenty, as a cover's is).
                            let seed = cover_seed::seed_from_pixels(&small.pixels);
                            crate::log(&format!(
                                "hero shade: art read {}x{} in {:.1} ms, colour in {:.1} ms",
                                full.width,
                                full.height,
                                read.as_secs_f64() * 1e3,
                                started.elapsed().saturating_sub(read).as_secs_f64() * 1e3
                            ));
                            let _ = qt.queue(move |this| this.hero_sampled(id, small, full, seed));
                        }
                        // The kind only, never the path.
                        Err(e) => crate::log(&format!("hero shade: no sample ({})", e.kind())),
                    }
                }
            });
        if spawned.is_err() {
            crate::log("game page details: the thread could not start");
        }
    }

    pub fn request_history(self: Pin<&mut Self>, id: &QString) {
        tabs_trace(|| "history asked".to_owned());
        let qid = id.clone();
        let id = id.to_string();
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_history);
        let Some(link) = link else {
            self.history_ready(qid, QString::from(NOT_ASKED));
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("game history".into())
            .spawn(move || {
                let asked = std::time::Instant::now();
                let answer = daemon_link::sessions(&link, &id);
                if let Err(e) = &answer {
                    // The machine key only: no game id.
                    crate::log(&format!("game history failed: {}", e.kind()));
                }
                let json = QString::from(&daemon_link::history_json(answer));
                tabs_trace(|| {
                    format!(
                        "history answered in {:.1} ms",
                        asked.elapsed().as_secs_f64() * 1e3
                    )
                });
                let queued = std::time::Instant::now();
                let _ = qt.queue(move |this| {
                    tabs_trace(|| {
                        format!(
                            "history emitted after {:.1} ms in the queue",
                            queued.elapsed().as_secs_f64() * 1e3
                        )
                    });
                    this.history_ready(qid, json)
                });
            });
        if spawned.is_err() {
            crate::log("game history: the thread could not start");
        }
    }

    pub fn request_about(self: Pin<&mut Self>, id: &QString, lang: &QString) {
        tabs_trace(|| "about asked".to_owned());
        let (qid, qlang) = (id.clone(), lang.clone());
        let (id, lang) = (id.to_string(), lang.to_string());
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_about);
        let Some(link) = link else {
            self.about_ready(qid, qlang, QString::from(NOT_ASKED));
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("game about".into())
            .spawn(move || {
                let asked = std::time::Instant::now();
                let answer = daemon_link::about(&link, &id, &lang);
                if let Err(e) = &answer {
                    crate::log(&format!("game about failed: {}", e.kind()));
                }
                let json = QString::from(&daemon_link::about_json(answer));
                tabs_trace(|| {
                    format!(
                        "about answered in {:.1} ms",
                        asked.elapsed().as_secs_f64() * 1e3
                    )
                });
                let queued = std::time::Instant::now();
                let _ = qt.queue(move |this| {
                    tabs_trace(|| {
                        format!(
                            "about emitted after {:.1} ms in the queue",
                            queued.elapsed().as_secs_f64() * 1e3
                        )
                    });
                    this.about_ready(qid, qlang, json)
                });
            });
        if spawned.is_err() {
            crate::log("game about: the thread could not start");
        }
    }

    pub fn request_media(
        self: Pin<&mut Self>,
        id: &QString,
        media_id: &QString,
        size: &QString,
        lang: &QString,
        retry: bool,
    ) {
        let (qid, qmedia, qsize) = (id.clone(), media_id.clone(), size.clone());
        let (id, media_id, lang) = (id.to_string(), media_id.to_string(), lang.to_string());
        let size_asked = size.to_string();
        let kind = |key: &str| QString::from(key);
        let size = match size_asked.as_str() {
            "thumb" => Some(MediaSize::Thumb),
            "full" => Some(MediaSize::Full),
            _ => None,
        };
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_media);
        let (Some(link), Some(size)) = (link, size) else {
            let key = if size.is_none() {
                "rpc.invalid_params"
            } else {
                "link.unsupported"
            };
            self.media_ready(qid, qmedia, qsize, QString::default(), kind(key));
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("game media".into())
            .spawn(move || {
                let answer = daemon_link::media(&link, &id, &media_id, size, &lang, retry);
                let (path, error) = match answer {
                    Ok(answer) => (answer.path, String::new()),
                    Err(e) => {
                        crate::log(&format!("game media failed: {}", e.kind()));
                        (String::new(), e.kind())
                    }
                };
                let (path, error) = (QString::from(&path), QString::from(&error));
                let _ = qt.queue(move |this| this.media_ready(qid, qmedia, qsize, path, error));
            });
        if spawned.is_err() {
            crate::log("game media: the thread could not start");
        }
    }

    pub fn request_trailer(mut self: Pin<&mut Self>, id: &QString) {
        let qid = id.clone();
        let id = id.to_string();
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_trailers);
        let Some(link) = link else {
            self.trailer_state(qid, QString::default(), QString::from("none"), -1);
            return;
        };
        // Asked anew on every opening (red team I2): the answer marks the trailer played in
        // the daemon's cache, so a trailer that plays is not evicted, and a download that
        // still runs hands this page a view of its own that starts at the beginning. An
        // earlier follower of the game stops at its next look.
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
                // Sends one state to the page, unless this follower was stopped; `last`
                // also ends the following.
                let send = |(url, state, progress): (String, &'static str, i32), last: bool| {
                    let (id, qid, stop) = (id.clone(), qid.clone(), Arc::clone(&stop));
                    let _ = qt.queue(move |mut this| {
                        if stop.load(Ordering::Acquire) {
                            return;
                        }
                        if last {
                            this.as_mut().rust_mut().trailers_asked.remove(&id);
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
                        send(shown_trailer(state), false);
                    }
                };
                let stopped = || stop.load(Ordering::Acquire);
                let last = match daemon_link::follow_trailer(
                    &link,
                    &id,
                    daemon_link::TRAILER_WAIT,
                    &stopped,
                    &mut report,
                ) {
                    Ok(last) if last.is_final() => shown_trailer(&last),
                    // The wait ran out (or the page was closed): no more news. The page
                    // keeps what plays and hides its indicator (red team I4).
                    Ok(_) => (String::new(), "stalled", -1),
                    Err(e) => {
                        // The machine key only: no game id, no URL. The page shows the cover.
                        crate::log(&format!("trailer lookup failed: {}", e.kind()));
                        (String::new(), "none", -1)
                    }
                };
                send(last, true);
            });
        if spawned.is_err() {
            self.as_mut().rust_mut().trailers_asked.remove(&asked);
            self.trailer_state(
                QString::from(&asked),
                QString::default(),
                QString::from("none"),
                -1,
            );
        }
    }

    pub fn request_movie(
        mut self: Pin<&mut Self>,
        id: &QString,
        movie_id: &QString,
        lang: &QString,
        quality: &QString,
        from_ms: i32,
    ) -> i32 {
        let from_ms = u32::try_from(from_ms).ok().filter(|&ms| ms > 0);
        // Only a quality the protocol knows, and only to a daemon that takes one.
        let quality =
            TrailerQuality::from_tag(&quality.to_string()).filter(|_| self.can_trailer_quality);
        let ticket = self.movie_ticket.checked_add(1).unwrap_or(1).max(1);
        self.as_mut().rust_mut().movie_ticket = ticket;
        let link = self
            .link
            .clone()
            .filter(|link| !link.client.is_closed() && self.can_movies);
        let Some(link) = link else {
            // Answered once the caller has its ticket.
            let qt = self.qt_thread();
            let _ = qt.queue(move |this| {
                this.movie_state(
                    ticket,
                    QString::default(),
                    QString::from("error"),
                    -1,
                    QString::from("link.unsupported"),
                );
            });
            return ticket;
        };
        let stop = Arc::new(AtomicBool::new(false));
        self.as_mut()
            .rust_mut()
            .movies_asked
            .insert(ticket, Arc::clone(&stop));
        let (id, movie, lang) = (id.to_string(), movie_id.to_string(), lang.to_string());
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("game movie".into())
            .spawn(move || {
                // Sends one state, unless this follower was stopped; `last` also ends it.
                let send = |state: (String, &'static str, i32),
                            length: i32,
                            start: i32,
                            quality: Option<String>,
                            error: String,
                            last: bool| {
                    let stop = Arc::clone(&stop);
                    let (url, kind, progress) = state;
                    let _ = qt.queue(move |mut this| {
                        if stop.load(Ordering::Acquire) {
                            return;
                        }
                        if last {
                            this.as_mut().rust_mut().movies_asked.remove(&ticket);
                        }
                        if length > 0 {
                            this.as_mut().movie_length(ticket, length);
                        }
                        if start > 0 {
                            this.as_mut().movie_start(ticket, start);
                        }
                        if let Some(quality) = quality {
                            this.as_mut().movie_quality(ticket, QString::from(&quality));
                        }
                        this.movie_state(
                            ticket,
                            QString::from(&url),
                            QString::from(kind),
                            progress,
                            QString::from(&error),
                        );
                    });
                };
                let mut report = |state: &TrailerState, quality: Option<&str>| {
                    if !stop.load(Ordering::Acquire) {
                        send(
                            shown_trailer(state),
                            trailer_length(state),
                            trailer_start(state),
                            quality.map(str::to_owned),
                            String::new(),
                            false,
                        );
                    }
                };
                let stopped = || stop.load(Ordering::Acquire);
                let followed = daemon_link::follow_movie(
                    &link,
                    &id,
                    &movie,
                    &lang,
                    quality,
                    from_ms,
                    daemon_link::TRAILER_WAIT,
                    &stopped,
                    &mut report,
                );
                // Stopped by the window before the trailer was whole: the download is let go
                // (the viewer switched quality or left it), so it does not run on unwatched.
                if stopped()
                    && let Ok((last, _)) = &followed
                    && !last.is_final()
                    && let Err(e) = daemon_link::release_movie(&link, &id, &movie, &lang, quality)
                {
                    crate::log(&format!("movie release failed: {}", e.kind()));
                }
                match followed {
                    Ok((last, quality)) if last.is_final() => send(
                        shown_trailer(&last),
                        trailer_length(&last),
                        trailer_start(&last),
                        quality,
                        String::new(),
                        true,
                    ),
                    Ok(_) => send(
                        (String::new(), "stalled", -1),
                        -1,
                        -1,
                        None,
                        String::new(),
                        true,
                    ),
                    Err(e) => {
                        // The machine key only: no game id, no URL.
                        crate::log(&format!("movie lookup failed: {}", e.kind()));
                        send((String::new(), "error", -1), -1, -1, None, e.kind(), true);
                    }
                }
            });
        if spawned.is_err() {
            self.as_mut().rust_mut().movies_asked.remove(&ticket);
            let qt = self.qt_thread();
            let _ = qt.queue(move |this| {
                this.movie_state(
                    ticket,
                    QString::default(),
                    QString::from("error"),
                    -1,
                    QString::from("rpc.internal"),
                );
            });
        }
        ticket
    }

    pub fn stop_movie(mut self: Pin<&mut Self>, ticket: i32) {
        if let Some(stop) = self.as_mut().rust_mut().movies_asked.remove(&ticket) {
            stop.store(true, Ordering::Release);
        }
    }

    pub fn movies_followed(&self) -> i32 {
        to_i32(self.movies_asked.len())
    }

    pub fn smoke_fake_downloads(&self) -> i32 {
        to_i32(crate::fake_stream::running_downloads())
    }

    pub fn stop_trailers(mut self: Pin<&mut Self>) {
        for (_, stop) in self.as_mut().rust_mut().trailers_asked.drain() {
            stop.store(true, Ordering::Release);
        }
    }

    pub fn trailers_followed(&self) -> i32 {
        to_i32(self.trailers_asked.len())
    }

    // ---- adding the user's own games (`add_game.rs`)

    /// The open connection, when the daemon adds games (protocol 1.5).
    fn add_link(&self) -> Option<Link> {
        self.link.clone().filter(|link| {
            !link.client.is_closed()
                && daemon_link::supports_since(
                    link,
                    add_game::ADD_GAMES_MINOR,
                    add_game::FEATURE_ADD_GAMES,
                )
        })
    }

    pub fn drop_kind(&self, urls: &QStringList) -> QString {
        let urls: Vec<String> = urls.iter().map(QString::to_string).collect();
        QString::from(add_game::drop_kind(&urls))
    }

    pub fn inspect_file(self: Pin<&mut Self>, url: &QString) {
        let Some(path) = add_game::local_path(&url.to_string()) else {
            self.inspected(
                String::new(),
                Err(add_game::Refusal::default()),
                "add.not_local",
            );
            return;
        };
        let Some(link) = self.add_link() else {
            self.inspected(path, Err(add_game::Refusal::default()), "link.unsupported");
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("inspect file".into())
            .spawn(move || {
                let found = add_game::inspect(&link, &path);
                if let Err(refusal) = &found {
                    // The machine key only, never the path.
                    crate::log(&format!("add game: refused ({})", refusal.kind));
                }
                let _ = qt.queue(move |this| this.inspected(path, found, ""));
            });
        if spawned.is_err() {
            crate::log("add game: the thread could not start");
        }
    }

    /// Hands an inspection to the window; `fallback` is the key when the refusal has none.
    fn inspected(
        self: Pin<&mut Self>,
        path: String,
        found: Result<add_game::Inspected, add_game::Refusal>,
        fallback: &str,
    ) {
        let q = |s: &str| QString::from(s);
        match found {
            Ok(f) => {
                let json = serde_json::json!({
                    "kind": f.kind,
                    "title": f.title,
                    "fileName": f.file_name,
                    "icon": f.icon,
                    "seedColor": f.seed_color,
                    "inLibrary": f.in_library,
                    "fromShortcut": f.from_shortcut,
                });
                let empty = QString::default;
                self.file_inspected(q(&path), q(&json.to_string()), empty(), empty())
            }
            Err(r) => {
                let kind = if r.kind.is_empty() { fallback } else { &r.kind };
                self.file_inspected(q(&path), QString::default(), q(kind), q(&r.ext))
            }
        }
    }

    pub fn identify_file(self: Pin<&mut Self>, path: &QString) {
        let qpath = path.clone();
        let path = path.to_string();
        let Some(link) = self.add_link().filter(add_game::can_identify) else {
            self.file_identified(
                qpath,
                QString::from("[]"),
                QString::from("link.unsupported"),
            );
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("identify file".into())
            .spawn(move || {
                let found = add_game::identify(&link, &path);
                let _ = qt.queue(move |this| match found {
                    Ok(guesses) => {
                        let json = serde_json::to_string(&guesses).unwrap_or_else(|_| "[]".into());
                        this.file_identified(qpath, QString::from(&json), QString::default());
                    }
                    Err(refusal) => {
                        // The machine key only, never the path.
                        crate::log(&format!("add game: no guesses ({})", refusal.kind));
                        this.file_identified(
                            qpath,
                            QString::from("[]"),
                            QString::from(&refusal.kind),
                        );
                    }
                });
            });
        if spawned.is_err() {
            crate::log("add game: the thread could not start");
        }
    }

    pub fn add_game(self: Pin<&mut Self>, path: &QString, title: &QString, guess: &QString) {
        let qpath = path.clone();
        let (path, title) = (path.to_string(), title.to_string());
        // The guess the user said yes to, as `fileIdentified` gave it; anything else is none.
        let guess =
            serde_json::from_str::<asobia_rpc::methods::add::IdentifyCandidate>(&guess.to_string())
                .ok()
                .and_then(add_game::clean_guess);
        let Some(link) = self.add_link() else {
            let empty = QString::default;
            self.game_added(qpath, empty(), QString::from("link.unsupported"), empty());
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("add game".into())
            .spawn(move || {
                // The new game gets the card the question showed, also when the library lists
                // it before this answer comes.
                card_art::expect(&path);
                let added = add_game::add(&link, &path, &title, guess).map(|game| {
                    let mut row = Row::new(&game);
                    card_art::dress(std::slice::from_mut(&mut row));
                    row
                });
                card_art::expect_nothing();
                let _ = qt.queue(move |mut this| match added {
                    Ok(row) => {
                        let id = QString::from(&row.id);
                        crate::log("add game: added");
                        this.as_mut().insert_game(row);
                        this.game_added(qpath, id, QString::default(), QString::default());
                    }
                    Err(r) => {
                        crate::log(&format!("add game: not added ({})", r.kind));
                        this.game_added(
                            qpath,
                            QString::default(),
                            QString::from(&r.kind),
                            QString::from(&r.game),
                        );
                    }
                });
            });
        if spawned.is_err() {
            crate::log("add game: the thread could not start");
        }
    }

    /// A game the daemon just added, as a new row: the grid shows it with the change's
    /// motion (no reset), under the search, filters and sort in force.
    fn insert_game(mut self: Pin<&mut Self>, row: Row) {
        {
            let mut r = self.as_mut().rust_mut();
            match r.rows.iter().position(|old| old.id == row.id) {
                Some(i) => r.rows[i] = row,
                None => {
                    // The rows stay sorted by name, as `library_rows::rows` gives them; the
                    // shown rows' indices after it move up by one (the same games, so the
                    // model does not change).
                    let at = r.rows.partition_point(|old| {
                        library_rows::name_order(&old.sort_title, &row.sort_title).is_le()
                    });
                    r.rows.insert(at, row);
                    for shown in r.visible.iter_mut().filter(|i| **i >= at) {
                        *shown += 1;
                    }
                }
            }
        }
        let stores: QStringList = library_rows::stores(&self.rows)
            .into_iter()
            .map(|(id, _)| QString::from(&id))
            .collect();
        let total = self.rows_in_library();
        self.as_mut().set_total(total);
        self.as_mut().set_stores(stores);
        // One insert for the new game, when the search and the filters show it.
        let (query, filter, sort) = (self.query.clone(), self.filter.clone(), self.sort);
        self.show_view(query, filter, sort);
    }

    pub fn pick_game_file(self: Pin<&mut Self>, title: &QString, filter: &QString) {
        if std::env::var("ASOBIA_SMOKE").as_deref() == Ok("1") {
            // Never a dialog in the smoke test: it would take the focus.
            let pick = std::env::var("ASOBIA_SMOKE_PICK").unwrap_or_default();
            self.file_picked(QString::from(&pick), QString::default());
            return;
        }
        let texts = asobia_platform::file_picker::PickTexts {
            title: title.to_string(),
            filter: filter.to_string(),
        };
        // The window's own thread knows its active window: the dialog belongs to it.
        let owner = asobia_platform::file_picker::Owner::active();
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("file dialog".into())
            .spawn(move || {
                let picked = asobia_platform::file_picker::pick_game_file(owner, &texts);
                let (path, kind) = match picked {
                    Ok(Some(path)) => (path.to_string_lossy().into_owned(), String::new()),
                    Ok(None) => (String::new(), String::new()),
                    Err(e) => {
                        crate::log(&format!("file dialog: {e}"));
                        (String::new(), "add.no_dialog".to_owned())
                    }
                };
                let _ = qt.queue(move |this| {
                    this.file_picked(QString::from(&path), QString::from(&kind));
                });
            });
        if spawned.is_err() {
            crate::log("file dialog: the thread could not start");
        }
    }

    pub fn game_provider(&self, id: &QString) -> QString {
        let id = id.to_string();
        self.rows
            .iter()
            .find(|r| r.id == id)
            .map(|r| QString::from(&r.provider))
            .unwrap_or_default()
    }

    // ---- the card menu's actions (`game_actions`, protocol 1.6)

    /// The open connection, when the daemon hides, removes and un-saves games.
    fn game_action_link(&self) -> Option<Link> {
        self.link
            .clone()
            .filter(|link| !link.client.is_closed() && daemon_link::can_game_actions(link))
    }

    /// Rows in the library: everything the daemon lists without the games the user hid or
    /// removed (a hidden one leaves it, the "show hidden" filter brings it back; a removed
    /// one stays for its saves, marked hidden). `count` meets it with nothing chosen.
    fn rows_in_library(&self) -> i32 {
        to_i32(self.rows.iter().filter(|r| !r.hidden).count())
    }

    /// Tells the model the row of `id` changed, when the grid shows it. A flag that does
    /// not move the row (a game hidden while the "show hidden" filter shows it) changes no
    /// diff of `show_view`, so the card would never hear of it.
    fn row_changed(mut self: Pin<&mut Self>, id: &str) {
        let Some(at) = self.rows.iter().position(|r| r.id == id) else {
            return;
        };
        let Some(shown) = self.visible.iter().position(|&i| i == at) else {
            return;
        };
        let index = self.index(to_i32(shown), 0, &QModelIndex::default());
        self.as_mut()
            .data_changed(&index, &index, &QList::default());
    }

    pub fn set_hidden(self: Pin<&mut Self>, id: &QString, hidden: bool) {
        let qid = id.clone();
        let id = id.to_string();
        let Some(link) = self.game_action_link() else {
            self.game_action_finished(
                qid,
                QString::from("hidden"),
                QString::from("link.unsupported"),
            );
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("game action".into())
            .spawn(move || {
                let kind = daemon_link::set_hidden(&link, &id, hidden)
                    .err()
                    .map(|e| e.kind())
                    .unwrap_or_default();
                let _ = qt.queue(move |this| this.game_hidden(qid, id, hidden, kind));
            });
        if spawned.is_err() {
            crate::log("game action: the thread could not start");
        }
    }

    /// The answer of `setHidden`: the row wears the flag, and the grid shows the change
    /// at once (the daemon sends no event of it; a second window learns at its start).
    fn game_hidden(mut self: Pin<&mut Self>, qid: QString, id: String, hidden: bool, kind: String) {
        if kind.is_empty() {
            {
                let mut r = self.as_mut().rust_mut();
                if let Some(row) = r.rows.iter_mut().find(|row| row.id == id) {
                    row.hidden = hidden;
                }
            }
            let (query, filter, sort) = (self.query.clone(), self.filter.clone(), self.sort);
            self.as_mut().show_view(query, filter, sort);
            self.as_mut().row_changed(&id);
            let total = self.rows_in_library();
            self.as_mut().set_total(total);
        } else {
            crate::log(&format!("hiding a game failed: {kind}"));
        }
        self.game_action_finished(qid, QString::from("hidden"), QString::from(&kind));
    }

    pub fn remove_game(self: Pin<&mut Self>, id: &QString) {
        let qid = id.clone();
        let id = id.to_string();
        let Some(link) = self.game_action_link() else {
            self.game_action_finished(
                qid,
                QString::from("removed"),
                QString::from("link.unsupported"),
            );
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("game action".into())
            .spawn(move || {
                let kind = daemon_link::remove_game(&link, &id)
                    .err()
                    .map(|e| e.kind())
                    .unwrap_or_default();
                let _ = qt.queue(move |this| this.game_removed(qid, id, kind));
            });
        if spawned.is_err() {
            crate::log("game action: the thread could not start");
        }
    }

    /// The answer of `removeGame`: the daemon keeps the game's row for its saves, marked
    /// hidden; the grid shows the same, and the card leaves with the change's motion.
    fn game_removed(mut self: Pin<&mut Self>, qid: QString, id: String, kind: String) {
        if kind.is_empty() {
            {
                let mut r = self.as_mut().rust_mut();
                if let Some(row) = r.rows.iter_mut().find(|row| row.id == id) {
                    row.hidden = true;
                }
            }
            let (query, filter, sort) = (self.query.clone(), self.filter.clone(), self.sort);
            self.as_mut().show_view(query, filter, sort);
            self.as_mut().row_changed(&id);
            let total = self.rows_in_library();
            self.as_mut().set_total(total);
        } else {
            crate::log(&format!("removing a game failed: {kind}"));
        }
        self.game_action_finished(qid, QString::from("removed"), QString::from(&kind));
    }

    pub fn set_no_saves(self: Pin<&mut Self>, id: &QString, no_saves: bool) {
        let qid = id.clone();
        let id = id.to_string();
        let Some(link) = self.game_action_link() else {
            self.game_action_finished(
                qid,
                QString::from("no_saves"),
                QString::from("link.unsupported"),
            );
            return;
        };
        let qt = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("game action".into())
            .spawn(move || {
                let (kind, protection) = match daemon_link::set_no_saves(&link, &id, no_saves) {
                    Ok(()) => {
                        // Taken back, the daemon's own judgement rules again; ask it,
                        // the listing on screen is not re-read for one card.
                        let protection = if no_saves {
                            None
                        } else {
                            daemon_link::details(&link, &id)
                                .ok()
                                .map(|d| library_rows::protection_name(d.game.protection))
                        };
                        (String::new(), protection)
                    }
                    Err(e) => (e.kind(), None),
                };
                let _ = qt.queue(move |this| {
                    this.game_no_saves(qid, id, no_saves, kind, protection);
                });
            });
        if spawned.is_err() {
            crate::log("game action: the thread could not start");
        }
    }

    /// The answer of `setNoSaves`: the user's word wins while it stands; taken back, what
    /// the daemon says now. The card's protection text changes, nothing else moves.
    fn game_no_saves(
        mut self: Pin<&mut Self>,
        qid: QString,
        id: String,
        no_saves: bool,
        kind: String,
        protection: Option<&'static str>,
    ) {
        if kind.is_empty() {
            let mut found = None;
            {
                let mut r = self.as_mut().rust_mut();
                if let Some(at) = r.rows.iter().position(|row| row.id == id) {
                    let row = &mut r.rows[at];
                    let before = row.protection;
                    row.protection = match (no_saves, protection) {
                        (true, _) => "off",
                        (false, Some(seen)) => seen,
                        // The daemon could not be asked again: keep what the card
                        // says; the next listing tells the truth.
                        (false, None) => before,
                    };
                    found = Some(at);
                }
            }
            if let Some(at) = found
                && let Some(shown) = self.visible.iter().position(|&i| i == at)
            {
                let index = self.index(to_i32(shown), 0, &QModelIndex::default());
                self.as_mut()
                    .data_changed(&index, &index, &QList::default());
            }
        } else {
            crate::log(&format!("the no-saves choice failed: {kind}"));
        }
        self.game_action_finished(qid, QString::from("no_saves"), QString::from(&kind));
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
            // A local picture as a `file:` URL, or the address of a drawn card (`card_art`).
            ROLE_COVER => QVariant::from(&QString::from(&row.cover)),
            ROLE_INSTALLED => QVariant::from(&row.installed),
            ROLE_PLAYTIME => QVariant::from(&(row.playtime_s as f64)),
            ROLE_LAST_PLAYED => QVariant::from(&row.last_played),
            ROLE_PROTECTION => QVariant::from(&QString::from(row.protection)),
            ROLE_PROVIDER => QVariant::from(&QString::from(&row.provider)),
            ROLE_PROVIDER_NAME => QVariant::from(&QString::from(&row.provider_name)),
            ROLE_TRAILER => QVariant::from(&QString::from(&row.trailer)),
            ROLE_PLAY_STATE => QVariant::from(&QString::from(row.play_state)),
            ROLE_ICON => QVariant::from(&QString::from(&row.icon)),
            ROLE_HIDDEN => QVariant::from(&row.hidden),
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
            (ROLE_PROTECTION, "protection"),
            (ROLE_PROVIDER, "provider"),
            (ROLE_PROVIDER_NAME, "providerName"),
            (ROLE_TRAILER, "trailer"),
            (ROLE_PLAY_STATE, "playState"),
            (ROLE_ICON, "icon"),
            (ROLE_HIDDEN, "hidden"),
        ] {
            roles.insert(role, QByteArray::from(name));
        }
        roles
    }

    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        to_i32(self.visible.len())
    }
}

/// With `ASOBIA_TABS_TRACE=1`, a line to the log when a tab asks the daemon, when the answer
/// comes and how long it waited for the Qt thread (no ids: times only). The smoke test's tabs
/// walk adds the Qt thread's stalls (`qml/SmokeTabs.qml`).
fn tabs_trace(line: impl FnOnce() -> String) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var("ASOBIA_TABS_TRACE").as_deref() == Ok("1")) {
        crate::log(&format!("tabs trace: {}", line()));
    }
}

#[cfg(test)]
mod logo_place_tests {
    use super::*;

    #[test]
    fn the_logos_place_is_one_text_the_page_splits() {
        assert_eq!(logo_place_text(None), "");
        let place = |pin, width_pct, height_pct| {
            logo_place_text(Some(LogoPosition {
                pin,
                width_pct,
                height_pct,
            }))
        };
        assert_eq!(
            place(LogoPin::CenterCenter, Some(40), Some(60)),
            "center_center:40:60"
        );
        assert_eq!(
            place(LogoPin::BottomCenter, None, None),
            "bottom_center:0:0"
        );
        assert_eq!(
            place(LogoPin::UpperCenter, Some(7), None),
            "upper_center:7:0"
        );
        assert_eq!(
            place(LogoPin::BottomLeft, None, Some(100)),
            "bottom_left:0:100"
        );
        assert_eq!(
            place(LogoPin::Unknown, Some(1), Some(1)),
            "",
            "a pin this window does not know"
        );
    }

    #[test]
    fn a_logo_the_window_refuses_takes_its_place_with_it() {
        let centre = Some(LogoPosition {
            pin: LogoPin::CenterCenter,
            width_pct: Some(40),
            height_pct: None,
        });
        assert_eq!(
            shown_logo_place("file:///C:/S/logo.png", centre),
            "center_center:40:0"
        );
        // No logo, or one at a location the window must not load (its URL is then empty):
        // the title in words stands in the page's own place.
        assert_eq!(shown_logo_place("", centre), "");
        let refused = library_rows::cover_url(r"\\server\share\logo.png").unwrap_or_default();
        assert_eq!(shown_logo_place(&refused, centre), "");
    }
}
