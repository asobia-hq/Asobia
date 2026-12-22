pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Window
import QtQuick.Effects
import Asobia.Kit
import Asobia.App

// The window: navigation rail, the content pane with the library page, the game page that
// opens over it, and the snackbar. Holds the state the pages share. (From the prototype's
// Main.qml; the library page moved to pages/Library.qml, the measuring scenarios
// stayed in the prototype.)
Window {
    id: app

    // ASOBIA_WINDOW=WxH for responsive checks (default 1600x900, the shared measuring size),
    // kept within the minimum size and 8K.
    readonly property var startSize: {
        const m = /^(\d{1,5})x(\d{1,5})$/.exec(appBackend.env("ASOBIA_WINDOW"))
        if (!m)
            return [1600, 900]
        return [Math.max(minimumWidth, Math.min(7680, parseInt(m[1]))),
                Math.max(minimumHeight, Math.min(4320, parseInt(m[2])))]
    }
    width: startSize[0]
    height: startSize[1]
    minimumWidth: 960
    minimumHeight: 600
    // ASOBIA_PROBE (smoke test only, see Smoke.qml) keeps the window hidden: grabbing a hidden
    // window renders it offscreen with the GPU renderers too. The layout probe on the offscreen
    // platform is the exception: it grabs the scene, which needs the window shown (there, on no
    // screen), at its true size whatever the monitor; so are the settings sheet's probe and walk
    // (its window shortcuts need a shown window), the settings page's walks (settingswalk, accounts),
    // and the download surfaces' pictures (installui).
    // ASOBIA_PROBE_HIDDEN=1 keeps the layout (and installui) probe's window hidden on the offscreen platform too:
    // with QT_QUICK_BACKEND=rhi its pictures are then the graphics API's (Backend.smokeGrab), at
    // ASOBIA_WINDOW's size whatever the monitor, one per run (ASOBIA_PROBE_ONLY).
    visible: !(smoke && appBackend.env("ASOBIA_PROBE") !== "")
             || (["layout", "overlay", "overlaywalk", "settingswalk", "accounts", "installui", "downloads", "installdialog"].indexOf(appBackend.env("ASOBIA_PROBE")) >= 0
                 && Qt.platform.pluginName === "offscreen"
                 && !(["layout", "installui"].indexOf(appBackend.env("ASOBIA_PROBE")) >= 0 && appBackend.env("ASOBIA_PROBE_HIDDEN") === "1"))
    color: Theme.surfaceContainer
    title: "Asobia"

    // The smoke test (ASOBIA_SMOKE=1) runs headless (QT_QPA_PLATFORM=offscreen). Should it ever
    // run on a real screen, the window still stays out of the way: far off-screen, without
    // focus, activation or a taskbar button.
    readonly property bool smoke: appBackend.env("ASOBIA_SMOKE") === "1"
    readonly property bool offscreen: smoke
    // ASOBIA_WINDOW_AWAY=1: the real window with its own frame, out of the way as well (far
    // off-screen, never activated, hidden from the screen by the compositor): what the frame
    // probe measures (cpp/window_frame.h, crates/asobia-platform/examples/window_probe.rs).
    readonly property bool away: offscreen || appBackend.env("ASOBIA_WINDOW_AWAY") === "1"
    x: away ? -30000 : Math.round((Screen.desktopAvailableWidth - width) / 2)
    y: away ? 60 : Math.round((Screen.desktopAvailableHeight - height) / 2)
    flags: offscreen ? (Qt.Tool | Qt.FramelessWindowHint | Qt.WindowDoesNotAcceptFocus) : Qt.Window
    // Hover lights up cards only for a real pointer, or for the smoke test's synthetic one
    // (Backend.smokePointer) while its hover check runs.
    property bool pointerTest: false
    readonly property bool hoverLive: !offscreen || pointerTest

    // ---- shell state shared with cards, the pages and the smoke test
    property bool detailOpen: false
    property var selected: null
    // The game whose page stands in for its card's cover (from the press until the page has
    // shrunk back into it), and the card pressed to open a page, while its cover sinks.
    property string flyingId: ""
    property string pressingId: ""
    property Item pressCard: null
    readonly property bool scrolling: libraryPage.scrolling
    property int sort: 0
    // The library's filters, as the option keys of the filter sheet (parts/FilterSheet.qml):
    // "store:<provider id>" (games from these stores only; none: every store),
    // "account:<account key>" (games these store accounts have; none: every account), or a key
    // of `filterBits`. Empty: every game.
    property var filters: []
    // Option keys that are flags of library_rows.rs (FILTER_INSTALLED, FILTER_RECENT,
    // FILTER_HIDDEN).
    readonly property var filterBits: ({ installed: 1, recent: 2, hidden: 4 })
    readonly property bool filtersOpen: filterSheet.open
    readonly property alias filterSheet: filterSheet
    // The library cards' menu (parts/GameMenu.qml), opened by a right click or the keyboard
    // (GameCard.qml); the smoke test reads its state too.
    readonly property alias gameMenu: gameMenu
    // Adding a game of your own: drop anywhere, the library's Add button (parts/AddGame.qml).
    readonly property alias addGame: adder
    // The language choice of the settings page (parts/LanguageSheet.qml), opened by its row.
    readonly property alias languageSheet: languageSheet
    property Item activeCard: null
    // The game whose colours the window wears, or is about to (its cover's colour on its way).
    property string tintId: ""
    property bool animateReflow: false
    property bool entranceOpen: true
    readonly property alias grid: libraryPage.grid
    readonly property alias snackbar: snackbar
    // The room the pages keep free at their bottom while the snackbar or the downloads button
    // shows (it comes and goes on a spring): the message, its margin and a spacer above it.
    readonly property real snackbarRoom: Math.max(0, snackRoom.value)
    readonly property alias gamePage: detail
    readonly property Item libraryView: libraryPage
    readonly property int destination: rail.current
    readonly property alias windowFrame: frame
    // True while the system's modal move/size loop runs (WindowFrame.liveResize): during a
    // real drag of the window the cards jump to their places instead of gliding (Library.qml,
    // GameCard.qml).
    readonly property bool liveResize: frame.liveResize
    readonly property alias windowControls: windowControls
    readonly property alias titleBand: titleBand
    readonly property Item navRail: rail
    // The settings page (pages/Settings.qml) and the settings themselves (parts/SettingsState.qml).
    // The page is a sheet that slides in over the current screen (see openSettings); the
    // screen under it stays as it was.
    readonly property alias settingsPage: settingsPage
    readonly property alias epicAccounts: epicAccounts
    readonly property alias installDialog: installDialog
    readonly property alias settingsSheet: settingsLayer
    readonly property alias prefs: prefs
    property bool settingsOpen: false
    // What had the keyboard focus when the settings opened: it gets it back when they close.
    property Item settingsReturnFocus: null
    // What the daemon's launches told of each game since the listing (protocol 1.4), by id:
    // { state, playtime, lastPlayed } (-1: not told). The card has it from its row too.
    property var playNews: ({})
    readonly property alias launchSheet: launchSheet
    // ---- Asobia's own downloads (protocol 1.16, docs/spec/install.md, "The window"; the
    // install UI plan, 3.5, 3.6, 3.10): the queue's jobs as the backend keeps them ({ job, game,
    // verb, state, stage, done, total, rate, eta, error }), the ones on their way, the ones
    // that ended, the rail's Downloads and the downloads pane (parts/Downloads.qml).
    // Smoke test only: a queue of made-up jobs as JSON instead of the daemon's (the downloads'
    // pictures, SmokeDownloads.qml); "" for the daemon's.
    property string jobsStandIn: ""
    readonly property var installJobs: {
        try {
            const jobs = JSON.parse(jobsStandIn !== "" ? jobsStandIn : appBackend.installJobs)
            return Array.isArray(jobs) ? jobs : []
        } catch (e) {
            return []
        }
    }
    readonly property var activeJobs: installJobs.filter(j => app.jobActive(j))
    // The jobs that failed for a reason the player can fix and only wait for it (the games'
    // switch off, the disk full midway: Format.jobWaitsForFix), not dismissed, with nothing
    // newer on the way for their game. They look like waiting everywhere (install UI plan,
    // 2.2 and 3.10): with the jobs on their way in the pane, the rail's waiting ring.
    readonly property var waitingJobs: installJobs.filter(j => Format.jobWaitsForFix(j) && jobsCleared[j.job] !== true
                                                               && app.newestJobOf(j.game) === j && app.jobOf(j.game) === null)
    // The jobs that ended (done, didn't work, stopped) and were not cleared, newest first. The
    // daemon keeps the last few of its run.
    readonly property var endedJobs: installJobs.filter(j => !app.jobActive(j) && jobsCleared[j.job] !== true
                                                             && app.waitingJobs.indexOf(j) < 0).reverse()
    readonly property alias downloads: downloads
    // The room the pages keep at their top trailing corner for the window buttons; less of it
    // as the downloads pane pushes in under them (they stay in the window's corner).
    readonly property real chromeInset: windowControls.visible
                                        ? Math.max(0, windowControls.width + 16 - downloads.pushWidth) : 0
    // The state each job had when last seen: a job that ends is told once in the snackbar.
    property var jobsSeen: ({})
    // One more at every piece of news of the queue: an unknown size's segment moves on it
    // (kit ProgressMotion), nothing moves between them.
    property int jobsTick: 0
    // What the window did with the ended jobs, kept between its runs (window-jobs.json,
    // src/jobs_cache.rs): the daemon goes on while the window is closed to the tray or
    // unloaded for a game, and lists the same ended jobs to the next window.
    readonly property var jobsKept: {
        try {
            return JSON.parse(appBackend.keptJobs())
        } catch (e) {
            return ({})
        }
    }
    // The ends nobody has seen yet, by job id: "done" or "failed" (install UI plan, 3.6). Done
    // is seen once the downloads pane opens, its snackbar was shown while the window was here,
    // or the game's page opens; a failure stays until Try again or Dismiss; a job the player
    // stopped is seen at once.
    property var jobsUnseen: Object.assign({}, jobsKept.unseen || {})
    // The jobs taken off the pane (Dismiss, Clear finished), by id.
    property var jobsCleared: app.idSet(jobsKept.cleared)
    // The ended jobs this window (or the one before it) already took in, by id: a new window
    // does not tell them again.
    property var jobsKnown: app.idSet(jobsKept.known)
    function idSet(list) {
        const set = {}
        for (const id of (Array.isArray(list) ? list : []))
            set[id] = true
        return set
    }
    // Keeps the three above for the next window (newest ids last; the backend keeps the last
    // few dozen of each).
    // Only when it changed: the queue's news come a few times a second.
    property string _jobsKeptText: ""
    function keepJobsState() {
        if (jobsStandIn !== "")
            return
        const text = JSON.stringify({ unseen: jobsUnseen, cleared: Object.keys(jobsCleared), known: Object.keys(jobsKnown) })
        if (text === _jobsKeptText)
            return
        _jobsKeptText = text
        appBackend.keepJobs(text)
    }
    // The game's newest job in the queue's list (ended ones too), or null.
    function newestJobOf(id) {
        let last = null
        for (const j of installJobs) {
            if (j.game === id)
                last = j
        }
        return last
    }
    // The ends that came while the window was away (minimised, hidden, behind another
    // window), told in one snackbar when it comes back.
    property var jobsAway: []
    // The window is in front of the player: what ends now is told at once.
    readonly property bool present: visible && visibility !== Window.Minimized && visibility !== Window.Hidden
                                    && (active || offscreen)
    // Losing focus alone (e.g. to another monitor) should not interrupt a movie.
    // Some smoke probes deliberately render a hidden window.
    Binding {
        target: Theme
        property: "videoSuspended"
        value: appBackend.gameBusy || app.visibility === Window.Minimized || (!app.visible && !app.smoke)
    }
    readonly property int unseenDone: Object.keys(jobsUnseen).filter(id => jobsUnseen[id] === "done").length
    // Failures not seen yet; one that only waits for the player is waiting, not a failure
    // (it is among waitingJobs).
    readonly property int unseenFailed: Object.keys(jobsUnseen).filter(id => jobsUnseen[id] === "failed"
                                                                       && !waitingJobs.some(j => j.job === id)).length
    // How far all the jobs on their way are, by bytes, 0..1; -1 while no size is known.
    readonly property real jobsProgress: {
        let done = 0, total = 0
        for (const j of activeJobs.concat(waitingJobs)) {
            if (j.total > 0) {
                done += Math.min(j.done, j.total)
                total += j.total
            }
        }
        return total > 0 ? done / total : -1
    }
    // "2 games · 34%" (the rail's expanded Downloads, the pane's head); with no size known yet,
    // just the games.
    // The jobs that wait for the player's fix count too, as the rail's badge counts them.
    readonly property int jobsOnTheWay: activeJobs.length + waitingJobs.length
    readonly property string jobsSummary: activeJobs.length === 0 ? ""
        : jobsProgress >= 0
          //% "%n game(s) · %1%"
          ? qsTrId("downloads.summary", jobsOnTheWay).arg(Math.floor(jobsProgress * 100))
          //% "%n game(s)"
          : qsTrId("library.count", jobsOnTheWay)
    // The Saves page (pages/Saves.qml), the rail's second destination.
    readonly property alias savesPage: savesPage
    // The screenshot viewer over the window (parts/MediaViewer.qml), opened by the game
    // page's About tab.
    readonly property alias mediaViewer: mediaViewer
    function openViewer(args) {
        mediaViewer.show(args)
    }

    // No system title bar (Windows): the window draws its own buttons, and the system still
    // moves, snaps and resizes it (cpp/window_frame.h). Elsewhere the system frame stays.
    WindowFrame {
        id: frame
        window: app
        // The strip above the pane with the library's top bar, and the navigation rail: their
        // empty parts move the window (as in the Zen browser), their buttons stay the app's.
        dragAreas: [titleBand, rail]
        // A double-click maximises or restores only along the top, as on a title bar; on the
        // rail it does nothing (cpp/window_frame.h).
        doubleClickAreas: [titleBand]
        maximizeButton: windowControls.maximizeButton
        // What the system shows in strips a live resize uncovers, before Qt draws them.
        background: app.color
        onSettled: report => appBackend.log("window: " + report)
        // ASOBIA_RESIZE_TRACE=1: one line per frame of a live resize (cpp/window_frame.cpp).
        onResizeTrace: line => appBackend.log(line)
    }

    Backend {
        id: appBackend
        // A sort the backend shows as a new list: the new cards come in as a wave.
        onModelAboutToBeReset: {
            if (app.sortChanging)
                app.playEntrance()
        }
        // The daemon's games changed (a game installed, removed): the grid starts over and
        // keeps where it was scrolled to.
        property real keptTop: 0
        onLibraryRestarting: keptTop = grid.contentY
        onLibraryRestarted: Qt.callLater(() => {
            grid.contentY = Math.max(grid.originY - grid.topMargin,
                                     Math.min(keptTop, grid.originY + grid.contentHeight + grid.bottomMargin - grid.height))
        })
        onLoaded: {
            if (appBackend.status === "ready") {
                // The window opens wearing the colours of the last game played.
                app.tintTo(appBackend.startId)
                appBackend.log("qml: library ready, " + appBackend.count + " games from " + appBackend.serverName)
                if (app.liveReturn)
                    Qt.callLater(app.applyLiveReturn)
            } else {
                // The library page shows the failure; a reload that fails over a library
                // already on screen is told in the snackbar.
                if (appBackend.total > 0)
                    app.notify(Format.errorKind(appBackend.errorKind), "info")
                appBackend.log("qml: library failed: " + appBackend.errorKind)
            }
        }
        // The online trailer of the open game page (requestTrailer, see openDetail), as it
        // comes: pending, then playing while it downloads, then complete; "none" (also a
        // download that failed) leaves the hero's colour. The first file given plays on: a
        // later answer may name another file of the same download.
        onTrailerState: (id, url, state, progress) => {
            if (!app.detailOpen || !app.selected || app.selected.gameId !== id)
                return
            detail.onlineState = state
            detail.onlineProgress = progress < 0 ? -1 : progress / 100
            if (state === "none")
                detail.onlineTrailer = ""
            else if (url !== "" && detail.onlineTrailer === "")
                detail.onlineTrailer = url
        }
        // What the open page shows besides the listing (game.get): the hero art, the logo
        // and the snapshots. Late answers for another page are dropped.
        onDetailsReady: (id, hero, logo, snapshots, lastSnapshot) => {
            if (!app.selected || app.selected.gameId !== id)
                return
            detail.hero = hero
            detail.logo = logo
            detail.snapshots = snapshots
            detail.lastSnapshot = lastSnapshot
            detail.detailsKnown = true
        }
        // Download was pressed: a job of Asobia's queue took it (protocol 1.16), or the
        // store's own download opened (Steam), or it was refused.
        onInstallFinished: (id, errorKind, job) => {
            const name = appBackend.gameName(id)
            if (errorKind !== "")
                app.notify(Format.installError(errorKind, name), "info")
            else if (job !== "")
                //% "“%1” is in the downloads"
                app.notify(qsTrId("shell.queued").arg(name), "download")
            else
                // No job: the store's own download opened (Steam's dialog, also for a game
                // shown from another store that has a Steam copy too).
                //% "Opening the download of “%1” in its store"
                app.notify(qsTrId("shell.installing").arg(name), "download")
        }
        // "Delete from disk" or "Check files" was refused at once; once taken, the job's news
        // come as installJobs.
        onInstallActed: (id, verb, errorKind) => {
            if (errorKind === "")
                return
            if (verb === "uninstall" && Format.uninstallCopyFailed(errorKind))
                app.uninstallCopyFailed(id)
            app.notify(Format.installError(errorKind, appBackend.gameName(id)), "info")
        }
        onInstallControlled: (job, action, errorKind) => {
            if (errorKind === "")
                return
            app.jobPressed(job, "")
            app.notify(Format.installError(errorKind, ""), "info")
        }
        // The folder button was pressed: the file manager opens by itself; only a refusal is told.
        onFolderOpened: (id, errorKind) => {
            if (errorKind === "")
                return
            //% "This Asobia service can't open folders yet."
            app.notify(errorKind === "link.unsupported" ? qsTrId("shell.no_folder") : Format.errorKind(errorKind), "folder_open")
        }
        // A launch moved on (launching, running, exiting, idle with the new play time).
        onPlayStateChanged: (id, state, playtime, lastPlayed) => {
            const before = app.playNews[id]
            const news = Object.assign({}, app.playNews)
            news[id] = {
                state: state,
                playtime: playtime >= 0 ? playtime : (before ? before.playtime : -1),
                lastPlayed: lastPlayed >= 0 ? lastPlayed : (before ? before.lastPlayed : -1)
            }
            app.playNews = news
        }
        // A launch was refused or failed: the launch sheet asks or says why.
        onLaunchFailed: (id, errorKind, missing) => launchSheet.failed(id, errorKind, missing)
        // A cover's colour arrived: the window takes it if it still wants that game.
        onSchemeReady: gameId => {
            if (gameId === app.tintId)
                app.applyTint()
        }
        // The open page has read its hero: it now wears the banner's colour.
        onHeroSampleIdChanged: {
            if (app.detailOpen && app.selected && appBackend.heroSampleId === app.selected.gameId
                    && appBackend.heroSampleId === app.tintId)
                app.applyTint()
        }
    }

    // The user's settings: their values and what each changes. The daemon's values arrive
    // with the first load; until then (and without a daemon) the defaults apply.
    SettingsState {
        id: prefs
        backend: appBackend
        shell: app
        systemReducedMotion: frame.reducedMotion
    }

    Component.onCompleted: {
        // Placed once. Left as bindings, x and y would re-centre the window whenever it is
        // resized from an edge or moved to another screen.
        x = x
        y = y
        // The Feather mode: no trailers (later: light effects). Not a setting before release.
        Theme.feather = appBackend.env("ASOBIA_FEATHER") === "1"
        Theme.setScheme(appBackend.seedScheme(prefs.colourSeed), false)
        // The defaults (theme "system" reads ASOBIA_THEME, then the system's), until the
        // daemon's values arrive.
        prefs.applyAll(false)
        appBackend.load()
        entranceClose.start()
        libraryPage.focusCards()
    }

    // ---- entrance wave (startup and sort changes): a diagonal ripple across the first screen
    Timer {
        id: entranceClose
        interval: Theme.entranceWindow
        onTriggered: app.entranceOpen = false
    }
    function entranceDelay(card) {
        const p = card.mapToItem(grid, 0, 0)
        const row = Math.max(0, Math.floor(p.y / grid.cellHeight))
        const col = Math.max(0, Math.floor((p.x - grid.leftMargin) / grid.cellWidth))
        return Math.min(Theme.entranceMaxDelay, row * Theme.entranceRowDelay + col * Theme.entranceColumnDelay)
    }
    function playEntrance() {
        entranceOpen = true
        entranceClose.restart()
    }

    // ---- filtering
    Timer {
        id: reflowClose
        interval: Theme.reflowWindow
        onTriggered: app.animateReflow = false
    }
    // For the next Theme.reflowWindow, cards that change place or size glide there on springs
    // (filter changes, a new grid layout on resize).
    function allowReflow() {
        animateReflow = true
        reflowClose.restart()
    }
    function flagsOf(keys) {
        let flags = 0
        for (const key of keys)
            flags |= filterBits[key] || 0
        return flags
    }
    function storesOf(keys) {
        return keys.filter(key => key.indexOf("store:") === 0).map(key => key.substring(6))
    }
    function accountsOf(keys) {
        return keys.filter(key => key.indexOf("account:") === 0).map(key => key.substring(8))
    }
    function applyFilter() {
        allowReflow()
        appBackend.setFilter(libraryPage.search.query, flagsOf(filters), storesOf(filters), accountsOf(filters), sort)
    }
    // The filter sheet: opens with the filters in force as its draft; Show applies the draft.
    function openFilters() {
        if (detailOpen || filterSheet.open)
            return
        filterSheet.begin(filters)
        filterSheet.open = true
    }
    function closeFilters() {
        filterSheet.open = false
    }
    function applyFilters(keys) {
        filters = keys.slice()
        filterSheet.open = false
        applyFilter()
    }
    // A profile removed by Epic no longer has a chip to undo its filter. Keep the
    // open draft separate from the applied filters, and leave all other keys alone.
    function forgetEpicProfiles(removed) {
        const keep = key => removed.indexOf(key) < 0
        const keepFilter = key => !key.startsWith("account:") || keep(key.substring(8))
        const applied = filters.filter(keepFilter)
        if (applied.length !== filters.length) {
            filters = applied
            applyFilter()
        }
        filterSheet.draft = filterSheet.draft.filter(keepFilter)
        const hidden = prefs.hiddenAccounts.filter(keep)
        if (hidden.length !== prefs.hiddenAccounts.length)
            prefs.set("library.hidden_accounts", hidden)
    }
    // The menu of a library card, at the pointer or at the card's corner by the keyboard.
    // The menu itself (parts/GameMenu.qml) says no to a daemon without the actions.
    function openGameMenu(card, x, y) {
        gameMenu.showFor(card, x, y)
    }
    function searchChanged() {
        if (rail.current !== 0)
            rail.current = 0
        applyFilter()
    }
    // A new sort moves the rows (Backend.setFilter): the cards in view fly to their new places
    // on their springs, as after a filter change, and the ones that come into view rise in.
    // The current card stays on the same game, so the keyboard focus does too. While the
    // keyboard drives and the focus is on a card, the grid scrolls to that card; otherwise
    // (a click on the sort buttons: they take no focus, so it stays on the card it was on)
    // the grid goes to the top and its first card becomes the current one. Following the
    // current card after a click threw the grid to wherever that game landed, often the very
    // end (27.11.2026). A library too big to move row by row (Backend's MAX_SORT_MOVES) is
    // reset instead and plays the entrance wave.
    property bool sortChanging: false
    property bool cardsArriving: false
    function setSort(s) {
        if (s === sort)
            return
        sort = s
        const was = grid.currentItem
        const current = was ? was.gameId : ""
        const focused = was !== null && was.activeFocus && Theme.keyboard
        const onCards = was !== null && was.activeFocus
        // Elsewhere (the sort buttons) the focus stays: the grid gives it to its current card
        // whenever that card's row moves.
        const focusWas = activeFocusItem
        allowReflow()
        // No current card while the rows are replaced. A reset keeps the old current index,
        // and the grid then builds the cards around that row too, far from where it is going
        // (a second view of cards, 40 or so, thrown away at once).
        grid.currentIndex = -1
        sortChanging = true
        appBackend.setFilter(libraryPage.search.query, flagsOf(filters), storesOf(filters), accountsOf(filters), sort)
        sortChanging = false
        if (!onCards || focused) {
            const row = appBackend.indexOf(current)
            // The grid follows the card by the jump below, not by the glide its current-card
            // handler would start (it built the cards at the new place, went back to the
            // old one, and the jump built them again).
            grid.jumping = true
            if (row >= 0 && grid.currentIndex !== row)
                grid.currentIndex = row
            grid.jumping = false
        }
        // Lay the grid out now, so the cards that come into view know they arrive. The view
        // jumps: a glide through games of the old order would show nothing of the new one.
        cardsArriving = true
        if (focused && grid.currentItem)
            grid.ensureVisible(grid.currentIndex, true)
        else
            libraryPage.scrollToTop()
        grid.forceLayout()
        // After the layout: the grid takes the rows' moves only then, and the current index
        // moves with its row (read before, it still says where the row was).
        if (onCards && !focused && grid.count > 0)
            grid.currentIndex = 0
        // The layout may have moved the view after the rows moved: the top stays the top.
        if (!focused)
            libraryPage.scrollToTop()
        cardsArriving = false
        if (onCards)
            libraryPage.focusCards()
        else if (focusWas && activeFocusItem !== focusWas)
            focusWas.forceActiveFocus()
    }
    function resetFilters() {
        filters = []
        libraryPage.search.clearSearch()
        applyFilter()
    }

    // ---- dynamic colour: the window wears the scheme of the game you are looking at
    //
    // The library wears the colour of the game's cover, as its card shows it; the game page
    // the colour of its hero, the banner it shows (the author, 09.12.2026: a green banner on a
    // red page looked wrong). Until the page has read its hero, and for a game without one,
    // the page keeps the cover's.
    //
    // Calm on purpose. The window re-tints to the lit card's game only once the pointer has
    // stayed on it for Theme.tintDwell: lighting another card and every movement of the grid
    // (wheel, flick, scrollbar, keyboard) start the wait again, so a sweep across cards or a
    // scroll never re-tints; moving about on the same card does not. A card that lit up because the grid moved
    // under a still pointer (a scroll, a filter, a new sort, a resize), or because the game
    // page closed over it, is not looked at yet: it waits for the pointer to move. The keyboard's current card re-tints after the same
    // rest. Opening a game page tints at once. The colour of a cover is worked out in the
    // background the first time it is wanted (requestScheme answers "" meanwhile, then
    // schemeReady): until then the window keeps the colours it has, and the blend to the new
    // ones runs on Theme's spring from what is on screen.
    Timer {
        id: tintRest
        interval: Theme.tintDwell
        onTriggered: app.restedOnCard()
    }
    // The pointer moved onto the lit card or on it (not the card in under a still pointer).
    property bool pointerLooking: false
    property point restPoint: Qt.point(-1, -1)
    property real pointerMovedAt: 0
    HoverHandler {
        enabled: app.hoverLive
        onPointChanged: app.pointerMoved(point.position)
    }
    Connections {
        target: libraryPage.grid
        function onContentYChanged() {
            app.gridMoved()
        }
    }
    function pointerMoved(p) {
        if (Math.hypot(p.x - restPoint.x, p.y - restPoint.y) < Theme.tintSlop)
            return
        restPoint = p
        pointerMovedAt = Date.now()
        pointerLooking = true
        // Moving about on the same card keeps the wait running (holding the mouse dead still
        // to see a colour was too much, 22.11.2026); a new card or a moving grid starts it again.
        if (activeCard && !tintRest.running && tintId !== activeCard.gameId)
            tintRest.restart()
    }
    function gridMoved() {
        pointerLooking = false
        if (activeCard)
            tintRest.restart()
    }
    function restedOnCard() {
        const card = activeCard
        if (!card || !card.active || detailOpen || scrolling || settingsOpen)
            return
        if (pointerLooking || card.keyboardCurrent)
            tintTo(card.gameId)
    }
    function tintTo(id) {
        if (id === "")
            return
        tintId = id
        applyTint()
    }
    // The scheme of `tintId`, once it is known (see schemeReady above). With a colour of one's
    // own chosen in the settings (`ui.color_source`), the window wears it, never the game's.
    function applyTint() {
        let s = ""
        if (prefs.customColours)
            s = appBackend.seedScheme(prefs.colourSeed)
        else if (detailOpen && selected && selected.gameId === tintId)
            s = appBackend.requestHeroScheme(tintId)
        if (s === "" && !prefs.customColours)
            s = appBackend.requestScheme(tintId)
        if (s !== "")
            Theme.setScheme(s, true)
    }
    // The page closed: back to the cover's colour.
    onDetailOpenChanged: if (!detailOpen && tintId !== "") applyTint()
    function cardActivated(card) {
        activeCard = card
        // Lit by the pointer coming onto it (the move arrives just before or just after), or
        // by something moving under a pointer that stood still.
        if (Date.now() - pointerMovedAt > Theme.tintSameMove)
            pointerLooking = false
        tintRest.restart()
    }
    function cardDeactivated(card) {
        if (activeCard === card) {
            activeCard = null
            tintRest.stop()
        }
    }

    // The colour source setting changed: the colour of one's own, or back to the game's.
    function colourSourceChanged(animate) {
        if (prefs.customColours || tintId === "")
            Theme.setScheme(appBackend.seedScheme(prefs.colourSeed), animate)
        else
            applyTint()
    }
    // The colour picker's colour while it is being chosen (parts/ColourPicker.qml): worn at
    // once; the settings keep it when the picker lets go of it.
    function previewColour(hex) {
        if (prefs.customColours)
            Theme.setScheme(appBackend.seedScheme(hex), true)
    }
    // The rail's theme button, Ctrl+T: the other look, kept as a setting.
    function toggleTheme() {
        prefs.set("ui.theme", Theme.dark ? "light" : "dark")
    }

    // ---- the settings: a sheet that slides in from the right over the current screen (the
    // rail's settings button). The library, a game page and the Saves page under it stay as
    // they are, scroll and tab and all (the author, 27.11.2026: "the game page under them is
    // not closed"); closing slides the sheet back out and gives the focus back.
    function openSettings() {
        if (settingsOpen)
            return
        closeFilters()
        // A cover still sinking under a press opens nothing under the settings.
        cancelPress()
        settingsReturnFocus = activeFocusItem
        // Unseen, it takes its width at once: it slides in already as wide as it will stay.
        if (!settingsLayer.visible)
            settingsLayer.settleWidth()
        settingsOpen = true
        settingsPage.opened()
        settingsPage.focusStart()
    }
    function closeSettings() {
        if (!settingsOpen)
            return
        settingsOpen = false
        const back = settingsReturnFocus
        settingsReturnFocus = null
        // Back to what had the focus, while it is still there to take it; else to the screen.
        if (back && back.visible && back.enabled && !within(back, settingsLayer) && focusAllowed(back))
            back.forceActiveFocus()
        else
            focusDestination()
    }
    // A spatial spring's progress for something that must not swing past where it stops (the
    // settings sheet at the pane's edge): `v` until 0.8, then eased (a cubic with the same
    // slope at 0.8 and none at 1) into 1, and 1 while the spring swings past and back. As
    // the game page's window does (pages/Game.qml, `settle`).
    function settle(v) {
        const k = 0.8
        if (v <= k)
            return v
        if (v >= 1)
            return 1
        const t = (v - k) / (1 - k)
        return k + (1 - k) * (t + t * t - t * t * t)
    }
    // The keyboard's place on the current destination: the game page kept open on the
    // library, the cards, or the rail's button of another page.
    function focusDestination() {
        if (rail.current === 0) {
            if (detailOpen)
                detail.forceActiveFocus()
            else
                libraryPage.focusCards()
        } else {
            const item = rail.destinationItem(rail.current)
            if (item)
                item.forceActiveFocus()
        }
    }
    // Another destination of the rail. A game page open on the library stays open there and
    // comes back as it was (scroll, tab) when the library is chosen again: the pages cross-fade
    // (no flight into a card that is not shown).
    function goTo(index) {
        if (index === rail.current)
            return
        if (index !== 0)
            cancelPress()
        rail.current = index
        focusDestination()
    }
    // True when `item` is `ancestor` or inside it.
    function within(item, ancestor) {
        for (let p = item; p; p = p.parent)
            if (p === ancestor)
                return true
        return false
    }
    // Whether the keyboard may go to `item`: never under the open settings (only the sheet,
    // the rail, the window buttons and the snackbar outside the pane), nor into a game page
    // kept open on the library while another destination is shown.
    function focusAllowed(item) {
        if (settingsOpen)
            return within(item, settingsLayer) || within(item, snackbar) || !within(item, pane)
        return rail.current === 0 || !within(item, detail)
    }
    // Qt's own Tab, where a control passes the key on instead of the window's Tab shortcut
    // taking it (a text field), knows nothing of that: the focus it puts where it may not be
    // goes on along the chain to the next place it may be.
    property bool keepingFocus: false
    onActiveFocusItemChanged: {
        const item = activeFocusItem
        if (!item || keepingFocus || Modals.top || focusAllowed(item))
            return
        keepingFocus = true
        let next = item
        for (let i = 0; i < 2000; i++) {
            next = next.nextItemInFocusChain(true)
            if (!next || next === item || focusAllowed(next))
                break
        }
        if (next && next !== item && focusAllowed(next))
            next.forceActiveFocus(Qt.TabFocusReason)
        else
            focusDestination()
        keepingFocus = false
    }
    // The settings page's language row opens its choice (parts/LanguageSheet.qml): a dialog
    // over the whole window, like the other sheets. The row's button is handed over, so the
    // focus comes back to it.
    function chooseLanguage(from) {
        languageSheet.returnFocus = from
        languageSheet.begin()
        languageSheet.open = true
    }
    // The settings' "Epic accounts" rows open their dialogs (parts/EpicAccounts.qml, protocol
    // 1.17): Add, Sign in again, Sign out. The row's button is handed over, so the focus comes
    // back to it.
    function epicAdd(from) {
        epicAccounts.add(from)
    }
    function epicSignInAgain(account, name, from) {
        epicAccounts.signInAgain(account, name, from)
    }
    function epicSignOut(account, name, from) {
        epicAccounts.signOut(account, name, from)
    }

    // ---- game page ("Растущая 2.0", pages/Game.qml): the pressed cover sinks for a moment,
    // then the page grows out of it. With less motion it simply fades in.
    Timer {
        id: pressHold
        interval: Theme.openPressDelay
        onTriggered: app.beginOpen()
    }
    function openDetail(card) {
        if (detailOpen || pressingId !== "" || !card)
            return
        pressCard = card
        pressingId = card.gameId
        if (Theme.reducedMotion)
            beginOpen()
        else
            pressHold.restart()
    }
    // The card of a game in the grid now, or null (scrolled away, filtered out).
    function cardOf(id) {
        const row = id !== "" ? appBackend.indexOf(id) : -1
        if (row < 0)
            return null
        // The grid takes the model's changes only when it lays out (before the next frame):
        // until then the card at a row may still be the one that stood there before a game was
        // removed or moved, another game's. Laid out now, the row's card is the game's.
        let card = grid.itemAtIndex(row)
        if (!card || card.gameId !== id) {
            grid.forceLayout()
            card = grid.itemAtIndex(row)
        }
        return card && card.gameId === id ? card : null
    }
    // `instant`: no growing out of the cover, the page simply fades in (the live mode).
    function beginOpen(instant) {
        const id = pressingId
        // The pressed card may have been handed to another game meanwhile (a scroll).
        const card = pressCard && pressCard.gameId === id ? pressCard : cardOf(id)
        pressingId = ""
        pressCard = null
        if (detailOpen || !card)
            return
        const g = {
            gameId: card.gameId, name: card.name, cover: card.cover,
            playtime: card.playtime, lastPlayed: card.lastPlayed, installed: card.installed,
            protection: card.protection, provider: card.provider, providerName: card.providerName,
            trailer: card.trailer
        }
        // Start from the cover as it is on screen right now (lit, sunk under the press).
        const cover = card.coverItem
        const r = cover.mapToItem(detail, 0, 0, cover.width, cover.height)
        detail.coverRect = r
        detail.coverRadius = cover.radius * r.width / Math.max(1, cover.width)
        detail.cardCoverDecode = card.coverDecodeWidth
        detail.landsOnCard = true
        detail.plain = Theme.reducedMotion || instant === true
        selected = g
        // The page stands in for the cover while it grows from it (not in a crossfade).
        flyingId = detail.plain ? "" : card.gameId
        detail.detailsKnown = false
        detail.hero = ""
        detail.logo = ""
        detail.snapshots = -1
        detail.lastSnapshot = 0
        // A trailer from the store's data online, when the listing has none: asked once the
        // page opens (never for the whole library), and only where video plays at all.
        detail.onlineTrailer = ""
        detail.onlineState = ""
        detail.onlineProgress = -1
        tintRest.stop()
        detailOpen = true
        // After the page counts as open: it wears its banner's colour when it is known.
        tintTo(card.gameId)
        // After the page counts as open: an answer already in hand comes at once.
        appBackend.requestDetails(card.gameId)
        if (card.trailer === "" && Theme.videoAllowed && appBackend.canTrailers)
            appBackend.requestTrailer(card.gameId)
    }
    // ---- the live mode (scripts/live.ps1, cpp/live_reload.cpp): after a QML edit the window
    // is made anew; these carry what was open over to the new one. Nothing else calls them.
    property var liveReturn: null
    function liveState() {
        return {
            settings: settingsOpen,
            game: detailOpen && selected ? selected.gameId : "",
            top: grid.contentY
        }
    }
    function liveRestore(state) {
        liveReturn = state
        if (appBackend.status === "ready")
            Qt.callLater(applyLiveReturn)
    }
    function applyLiveReturn() {
        const state = liveReturn
        liveReturn = null
        if (!state)
            return
        // The grid starts above its origin (its top margin): kept within what it can show.
        grid.contentY = Math.max(grid.originY - grid.topMargin,
                                 Math.min(state.top, grid.originY + grid.contentHeight + grid.bottomMargin - grid.height))
        const row = state.game !== "" ? appBackend.indexOf(state.game) : -1
        if (row >= 0) {
            // Its card scrolled away meanwhile (the list changed): brought into view.
            if (!cardOf(state.game))
                grid.positionViewAtIndex(row, GridView.Contain)
            pressCard = cardOf(state.game)
            pressingId = state.game
            beginOpen(true)
        }
        // The settings come over whatever was under them.
        if (state.settings)
            openSettings()
    }

    // No more news of online trailers: the page closed, or video went off.
    function stopTrailers() {
        appBackend.stopTrailers()
    }
    // A press that has not opened the page yet: let go.
    function cancelPress() {
        if (pressingId !== "") {
            pressHold.stop()
            pressingId = ""
            pressCard = null
        }
    }
    function closeDetail() {
        // The viewer belongs to the page.
        mediaViewer.close()
        cancelPress()
        if (!detailOpen)
            return
        // Nobody waits for the trailer any more (red team I3).
        stopTrailers()
        // A page kept on the library while another destination is shown (Ctrl+F there, a
        // game added): it goes at once, the library comes in without a flight.
        if (rail.current !== 0) {
            detail.plain = true
            flyingId = ""
            pointerLooking = false
            detailOpen = false
            return
        }
        const item = selected ? cardOf(selected.gameId) : null
        let target = null
        if (item) {
            // Where the cover will be once the library stands where it was again: in the
            // library page's own coordinates (without its recession), the same as the game
            // page's (both fill the pane).
            const r = item.coverItem.mapToItem(libraryPage, 0, 0, item.cardWidth, item.coverHeight)
            if (r.y + r.height > 0 && r.y < detail.height)
                target = r
        }
        detail.landsOnCard = target !== null
        if (target) {
            detail.coverRect = target
        } else {
            // The card scrolled away (or was filtered out): shrink towards the middle.
            const w = grid.cardW, h = grid.cardW * 1.5
            detail.coverRect = Qt.rect(detail.width / 2 - w / 2, detail.height / 2 - h / 2, w, h)
        }
        detail.coverRadius = Theme.cornerLarge
        // The card the page lands on (or the one under a pointer that did not move) is not
        // looked at yet: the window keeps the page's game until the pointer moves.
        pointerLooking = false
        detailOpen = false
        libraryPage.focusCards()
    }

    // ---- Play: the daemon launches (parts/LaunchSheet.qml asks what it must ask). A game
    // that is not installed has Download instead of Play, wherever the button is (page, card,
    // keys).
    function play(game) {
        if (!game)
            return
        if (appBackend.isInstalled(game.gameId) === 0) {
            install(game)
            return
        }
        // An update, a check or a deletion is on its way: the game's files are not to be
        // trusted until it ends (the daemon refuses too). Every Play goes through here: the
        // page, its top bar, Enter, the card's quick play, Ctrl+Enter, the rail's Continue.
        // A game Asobia downloaded itself but cannot start yet (legendary's): say so, never a
        // launch the daemon refuses.
        if (installBlockOf(game.gameId) === "start_later") {
            //% "I can't start “%1” myself yet. That's coming soon."
            notify(qsTrId("shell.start_later").arg(game.name || appBackend.gameName(game.gameId)), "info")
            return
        }
        const job = jobOf(game.gameId)
        if (job !== null && job.verb !== "install") {
            //% "I'm working on the files of “%1”: you can play once that's done."
            notify(qsTrId("shell.play_busy").arg(game.name || appBackend.gameName(game.gameId)), "download")
            openDownloads()
            return
        }
        launchSheet.start(game)
    }
    // What the daemon does with a game now, its play time and last play: the latest news, else
    // the listing's (`fallback`).
    function playStateOf(id) {
        const news = playNews[id]
        return news ? news.state : appBackend.playStateOf(id)
    }
    function playtimeOf(id, fallback) {
        const news = playNews[id]
        return news && news.playtime >= 0 ? news.playtime : fallback
    }
    function lastPlayedOf(id, fallback) {
        const news = playNews[id]
        return news && news.lastPlayed > 0 ? news.lastPlayed : fallback
    }
    // The store accounts that have a game, played ones first:
    // [{ name, avatar, played, playtime }]. Names are one plain line (the backend
    // cleaned them), so tab and line break split safely; the avatar is a `file:` URL
    // ("" for none).
    function gameAccounts(id) {
        appBackend.libraryRevision
        const packed = appBackend.gameAccounts(id)
        if (packed === "")
            return []
        return packed.split("\n").map(line => {
            const cells = line.split("\t")
            return { played: cells[0] === "1", playtime: Number(cells[1]) || 0,
                     avatar: cells[2] || "", name: cells.slice(3).join(" ") }
        })
    }
    // The store's own download (Steam: its install dialog), opened by the daemon. Only ever on
    // the user's press: it starts the store's client. A game Asobia downloads itself asks
    // "Download “X”?" first when the daemon can plan (parts/InstallDialog.qml); `from` gets
    // the focus back when it closes.
    function install(game, from, signedIn) {
        if (!game)
            return
        // No Download for this game (protocol 1.15): say why, ask the daemon nothing. An
        // Epic game before Epic is connected: "Connect Epic" instead, then the question. Right
        // after a sign-in (`signedIn`) it never asks to connect again: the library still
        // saying "sign in" then is a listing older than the sign-in, or an account without
        // the game, and the line says so.
        const block = installBlockOf(game.gameId)
        if (block === "sign_in" && appBackend.canEpic && signedIn !== true) {
            connectEpic(game, from)
            return
        }
        if (block !== "") {
            notify(Format.installBlockText(block), "download")
            return
        }
        if (!appBackend.canInstall) {
            //% "Download “%1” in its store: this Asobia service cannot start downloads"
            notify(qsTrId("shell.no_install").arg(game.name), "download")
            return
        }
        // On its way already: the downloads pane shows it.
        if (jobOf(game.gameId) !== null) {
            openDownloads()
            return
        }
        if (appBackend.canPlan && (game.provider || appBackend.gameProvider(game.gameId)) !== "steam") {
            installDialog.ask(game, from || null, activeJobs.length > 0)
            return
        }
        // The answer says which it was: a job of Asobia's queue, or the store's own download
        // (onInstallFinished).
        appBackend.install(game.gameId)
    }
    // ---- The Download dialog, the games' switch and the fixes of failed jobs (the plan's
    // 3.7 and 3.10). "Connect Epic" (the game page's Play in its connect mode, or Download of
    // an Epic game before Epic is connected): the consent, then the sign-in; once an account
    // is there, the game's Download asks its question.
    property var gameAfterEpic: null
    function connectEpic(game, from) {
        gameAfterEpic = game || null
        epicAccounts.add(from || null, false, gameAfterEpic !== null)
    }
    // Signed in for a game: the daemon tells the sign-in's end first and lists the library
    // again after it (providers_changed), so the game's Download waits for a listing that no
    // longer says "sign in", or for Theme.signInListingWait at most.
    property var gameAfterSignIn: null
    function afterSignIn(game) {
        gameAfterSignIn = game
        signInListing.restart()
        Qt.callLater(() => app.downloadAfterSignIn(false))
    }
    function downloadAfterSignIn(waited) {
        const game = gameAfterSignIn
        if (!game || (!waited && installBlockOf(game.gameId) === "sign_in"))
            return
        gameAfterSignIn = null
        signInListing.stop()
        install(game, null, true)
    }
    Timer {
        id: signInListing
        interval: Theme.signInListingWait
        onTriggered: app.downloadAfterSignIn(true)
    }
    Connections {
        target: appBackend
        function onLibraryRevisionChanged() {
            app.downloadAfterSignIn(false)
        }
    }
    // The fix of a failed job as this daemon can keep it (Format.jobFix): without the
    // Download dialog's plan there is no other drive or folder to pick.
    function jobFixOf(job) {
        return Format.jobFix(job, appBackend.canPlan)
    }
    // The one thing that fixes a failed job (Format.jobFix): what its button does.
    function fixJob(job, from) {
        const fix = jobFixOf(job)
        if (!fix)
            return
        const game = { gameId: job.game, name: appBackend.gameName(job.game) }
        switch (fix.action) {
        case "downloads_on":
            // The waiting jobs go on once the daemon keeps the switch on (onSaved); when it is
            // on already (it was turned on before this job failed), at once.
            if (prefs.value("installs.download") === false)
                prefs.set("installs.download", true)
            else
                resumeWaitingDownloads()
            break
        case "sign_in":
            connectEpic(job.verb === "install" ? game : null, from)
            break
        default:
            if (job.verb === "install")
                install(game, from)
            else if (job.verb === "update" || job.verb === "repair")
                appBackend.installAct(job.verb, job.game, "required")
        }
    }
    // The games' switch turned back on and the daemon keeps it: the jobs that waited for it
    // go on, each as a new job of its kind (a download, an update, a check of the files; what
    // was downloaded stays, the engine goes on from it, on the disk and in the folder of the
    // game's last download). Only once the daemon said it is kept, so the new job never meets
    // the switch still off. A waiting job the player dismissed stays dismissed.
    function resumeWaitingDownloads() {
        const again = []
        for (const job of waitingJobs) {
            if (job.error !== "install.network_off")
                continue
            const installed = appBackend.isInstalled(job.game)
            if (job.verb === "install" ? installed === 0 : (job.verb === "update" || job.verb === "repair") && installed !== 0)
                again.push(job)
        }
        for (const job of again) {
            // Its waiting is over: off the pane, the card and the page.
            dismissJob(job.job)
            if (job.verb === "install")
                appBackend.install(job.game)
            else
                appBackend.installAct(job.verb, job.game, "required")
        }
    }
    Connections {
        target: prefs
        function onSaved(key, value) {
            if (key === "installs.download" && value === true)
                app.resumeWaitingDownloads()
        }
    }
    // ---- Asobia's own downloads (protocol 1.16)
    function jobActive(job) {
        return job !== null && job !== undefined
               && (job.state === "queued" || job.state === "running" || job.state === "paused" || job.state === "held")
    }
    // Both the pane and the snackbar get the end of the download before the library
    // necessarily refreshes. Use the job's own answer about starting the game.
    function jobOffersPlay(job) {
        return job.state === "done" && job.verb !== "uninstall" && job.startLater !== true
    }
    // The game's job that is on its way, or null.
    function jobOf(id) {
        for (let i = 0; i < activeJobs.length; i++) {
            if (activeJobs[i].game === id)
                return activeJobs[i]
        }
        return null
    }
    // The engine of Asobia that installed the game ("" for none): only then can Asobia check
    // its files or delete it.
    function installedBy(id) {
        appBackend.libraryRevision
        return appBackend.installedByOf(id)
    }
    function gameName(id) {
        return appBackend.gameName(id)
    }
    // Pause, go on, cancel (parts/Downloads.qml, the game page): `job` is the job's row.
    // Until its state moves (a running download stops only when its engine looks, up to a
    // second later) or the daemon says no, its buttons are off: a second press would undo
    // the first, or look like nothing happened.
    function controlJob(action, job) {
        if (!job || jobWaits(job))
            return
        jobPressed(job.job, job.state)
        appBackend.installControl(action, job.job)
    }
    // The jobs whose button was pressed, by id: the state they had then.
    property var jobsPressed: ({})
    function jobPressed(id, state) {
        const now = Object.assign({}, jobsPressed)
        if (state !== "")
            now[id] = state
        else
            delete now[id]
        jobsPressed = now
    }
    function jobWaits(job) {
        return job !== null && job !== undefined && jobsPressed[job.job] === job.state
    }
    // Games whose deletion could not copy the saves: the next "Delete from disk" asks to go
    // without a copy (parts/GameMenu.qml), by id.
    property var uninstallNoCopy: ({})
    function uninstallCopyFailed(id) {
        const now = Object.assign({}, uninstallNoCopy)
        now[id] = true
        uninstallNoCopy = now
    }
    // "Check files" (game.repair) of a game Asobia installed.
    function repair(game) {
        if (game)
            appBackend.installAct("repair", game.gameId, "required")
    }
    // "Delete from disk" (game.uninstall), after the user said yes (parts/GameMenu.qml):
    // `policy` is the copy of the saves before it (required, or skip when nobody knows where
    // the saves are).
    function uninstall(game, policy) {
        if (!game)
            return
        if (policy === "skip") {
            const now = Object.assign({}, uninstallNoCopy)
            delete now[game.gameId]
            uninstallNoCopy = now
        }
        appBackend.installAct("uninstall", game.gameId, policy)
    }
    onInstallJobsChanged: {
        const seen = {}
        const pressed = {}
        const unseen = Object.assign({}, jobsUnseen)
        const ended = []
        for (const job of installJobs) {
            const before = jobsSeen[job.job]
            seen[job.job] = job.state
            // A pressed job whose state moved works again; one that left the list is forgotten.
            if (jobsPressed[job.job] === job.state)
                pressed[job.job] = job.state
            if (jobActive(job) || before === job.state)
                continue
            // Over now: seen on its way before, or ended unseen (the first listing of this run:
            // it ended while the window was closed). A job the player stopped is seen at once.
            // One an earlier window already took in is not told again.
            const watched = before !== undefined && jobActive({ state: before })
            if (!watched && (before !== undefined || jobsKnown[job.job] === true))
                continue
            if (job.state === "failed" && job.verb === "uninstall" && Format.uninstallCopyFailed(job.error))
                uninstallCopyFailed(job.game)
            if (job.state === "done" || job.state === "failed")
                unseen[job.job] = job.state
            if (watched || job.state !== "cancelled")
                ended.push({ job: job, watched: watched })
        }
        // Gone from the daemon's list: nothing left to see.
        for (const id of Object.keys(unseen)) {
            if (seen[id] === undefined)
                delete unseen[id]
        }
        jobsSeen = seen
        jobsPressed = pressed
        jobsUnseen = unseen
        jobsTick += 1
        // Every ended job listed now is taken in.
        const known = Object.assign({}, jobsKnown)
        let knownMore = false
        for (const job of installJobs) {
            if (!jobActive(job) && known[job.job] !== true) {
                known[job.job] = true
                knownMore = true
            }
        }
        if (knownMore)
            jobsKnown = known
        keepJobsState()
        // Done while its page is open: seen there.
        for (const e of ended) {
            if (e.job.state === "done" && detailOpen && selected && selected.gameId === e.job.game)
                markSeen([e.job.job])
        }
        if (ended.length === 0)
            return
        const unwatched = ended.filter(e => !e.watched).map(e => e.job)
        const watchedNow = ended.filter(e => e.watched).map(e => e.job)
        // The window is away (or this is the first listing): told when it comes back.
        if (!present || unwatched.length > 0) {
            jobsAway = jobsAway.concat((present ? unwatched : ended.map(e => e.job)).map(j => j.job))
            if (present)
                Qt.callLater(tellAway)
            if (!present)
                return
        }
        if (watchedNow.length > 0)
            tellEnded(watchedNow, false)
    }
    // The window came back: what ended meanwhile, in one snackbar.
    onPresentChanged: if (present) Qt.callLater(tellAway)
    function tellAway() {
        if (!present || jobsAway.length === 0)
            return
        const ids = jobsAway
        jobsAway = []
        const jobs = installJobs.filter(j => ids.indexOf(j.job) >= 0 && jobsCleared[j.job] !== true
                                             && (jobsUnseen[j.job] !== undefined || j.state === "cancelled"))
        if (jobs.length > 0)
            tellEnded(jobs, true)
    }
    // Ends told in the snackbar (install UI plan, 3.10): one end in its own words with the one
    // action that helps (done: Play if available, then it hides; a failure stays until it is
    // answered or closed); several at once in one summary with "Show me" (the pane).
    function tellEnded(jobs, away) {
        const counted = jobs.filter(j => j.state === "done" || j.state === "failed")
        if (jobs.length === 1 || counted.length === 1) {
            const job = counted.length === 1 ? counted[0] : jobs[0]
            const name = appBackend.gameName(job.game)
            const text = Format.jobEnded(job, name)
            if (text === "")
                return
            if (job.state === "failed")
                tell(text, Format.jobWaitsForFix(job) ? "info" : "error", failActionLabel(job), () => app.retryJob(job), true, [])
            else if (jobOffersPlay(job))
                tell(text, "download_done", qsTrId("game.play"), () => app.play({ gameId: job.game, name: name }),
                     false, [job.job])
            else
                tell(text, job.state === "done" ? "download_done" : "info", "", null, false, job.state === "done" ? [job.job] : [])
            return
        }
        const done = counted.filter(j => j.state === "done")
        const failed = counted.length - done.length
        let text
        if (away)
            text = failed === 0
                   //% "While you were away: %1 done"
                   ? qsTrId("downloads.away_done").arg(done.length)
                   : done.length === 0
                     //% "While you were away: %1 didn't work"
                     ? qsTrId("downloads.away_failed").arg(failed)
                     //% "While you were away: %1 done, %2 didn't work"
                     : qsTrId("downloads.away_both").arg(done.length).arg(failed)
        else
            text = failed === 0
                   //% "%1 done"
                   ? qsTrId("downloads.batch_done").arg(done.length)
                   : done.length === 0
                     //% "%1 didn't work"
                     ? qsTrId("downloads.batch_failed").arg(failed)
                     //% "%1 done, %2 didn't work"
                     : qsTrId("downloads.batch_both").arg(done.length).arg(failed)
        //% "Show me"
        tell(text, failed > 0 ? "error" : "download_done", qsTrId("downloads.show"), () => app.openDownloads(),
             failed > 0, done.map(j => j.job))
    }
    // Done ends seen: off the rail. Failures stay until Try again or Dismiss.
    function markSeen(ids) {
        if (!ids || ids.length === 0)
            return
        const now = Object.assign({}, jobsUnseen)
        let changed = false
        for (const id of ids) {
            if (now[id] === "done") {
                delete now[id]
                changed = true
            }
        }
        if (changed) {
            jobsUnseen = now
            keepJobsState()
        }
    }
    function markGameSeen(gameId) {
        markSeen(Object.keys(jobsUnseen).filter(id => installJobs.some(j => j.job === id && j.game === gameId)))
    }
    Connections {
        target: app
        function onDetailOpenChanged() {
            if (app.detailOpen && app.selected)
                app.markGameSeen(app.selected.gameId)
        }
    }
    // A job the player took off the pane (Dismiss, Try again, Clear finished): its failure no
    // longer stays on the card or the game page either.
    function jobDismissed(job) {
        return job !== null && job !== undefined && jobsCleared[job.job] === true
    }
    // A job off the pane (and off the rail): Dismiss, Try again.
    function dismissJob(id) {
        const unseen = Object.assign({}, jobsUnseen)
        delete unseen[id]
        jobsUnseen = unseen
        const cleared = Object.assign({}, jobsCleared)
        cleared[id] = true
        jobsCleared = cleared
        keepJobsState()
    }
    // "Clear finished": the done and stopped ones; a failure waits for its answer.
    function clearFinished() {
        const cleared = Object.assign({}, jobsCleared)
        const unseen = Object.assign({}, jobsUnseen)
        for (const j of endedJobs) {
            if (j.state !== "failed") {
                cleared[j.job] = true
                delete unseen[j.job]
            }
        }
        jobsCleared = cleared
        jobsUnseen = unseen
        keepJobsState()
    }
    // The one action that helps a job that didn't work, on the snackbar, the pane's row, the
    // card and the game page alike (install UI plan, 3.10): its fix (Format.jobFix, done by
    // `fixJob`), or for a deletion its page (it asks first there); "" when nothing helps
    // (Dismiss is all that is left).
    function failActionLabel(job) {
        if (job && job.state === "failed" && job.verb === "uninstall")
            return qsTrId("downloads.open_game")
        const fix = jobFixOf(job)
        return fix ? fix.label : ""
    }
    function retryJob(job, from) {
        if (!job)
            return
        if (job.state === "failed" && job.verb === "uninstall") {
            openGameById(job.game)
            return
        }
        const fix = jobFixOf(job)
        if (!fix)
            return
        // Signing in again comes back to the game's Download, and the switch's waiting jobs go
        // on (and leave) once it is kept on; until then the failure stays.
        if (fix.action !== "sign_in" && fix.action !== "downloads_on")
            dismissJob(job.job)
        fixJob(job, from || null)
    }
    // "Pause all", "Resume all" (the pane's head): each job asked on its own.
    function pauseAll() {
        for (const j of activeJobs) {
            if ((j.state === "queued" || j.state === "running" || j.state === "held") && j.going !== true)
                controlJob("pause", j)
        }
    }
    function resumeAll() {
        for (const j of activeJobs) {
            if (j.state === "paused")
                controlJob("resume", j)
        }
    }
    // The downloads pane: the rail's Downloads, Ctrl+J, Play of a game with a job on its way.
    // Opened, every done end is seen.
    function openDownloads() {
        if (downloads.open)
            return
        downloads.returnFocus = null
        downloads.open = true
        markSeen(Object.keys(jobsUnseen))
    }
    function closeDownloads() {
        downloads.open = false
    }
    function toggleDownloads() {
        if (downloads.open)
            closeDownloads()
        else
            openDownloads()
    }
    // A game's page from anywhere (a row of the pane): the library, its card brought into view,
    // the page grown out of it. A narrow window's pane over the content goes first.
    function openGameById(id) {
        if (id === "")
            return
        if (downloads.modal)
            closeDownloads()
        closeSettings()
        if (rail.current !== 0)
            goTo(0)
        if (detailOpen && selected && selected.gameId === id)
            return
        if (detailOpen)
            closeDetail()
        let row = appBackend.indexOf(id)
        // Filtered out (a chip, the search): the whole library again, so the card is there.
        if (row < 0 && appBackend.gameName(id) !== "") {
            resetFilters()
            row = appBackend.indexOf(id)
        }
        if (row < 0)
            return
        if (!cardOf(id))
            grid.positionViewAtIndex(row, GridView.Contain)
        const card = cardOf(id)
        if (card)
            openDetail(card)
    }

    // Why a game that is not installed has no Download (protocol 1.15), as the library's row
    // the last load left says: "" when Download is offered (also for an unknown game).
    function installBlockOf(id) {
        appBackend.libraryRevision
        return appBackend.installBlockOf(id)
    }
    // Whether the game is installed now: the library's row as the last load left it (a scan
    // may have found it gone since the page opened), else what the page opened with.
    function installedNow(game) {
        if (!game)
            return false
        appBackend.libraryRevision
        const state = appBackend.isInstalled(game.gameId)
        return state < 0 ? game.installed !== false : state === 1
    }
    // The game page's folder button: the daemon shows the game's install folder.
    function openFolder(game) {
        if (game)
            appBackend.openFolder(game.gameId)
    }
    function notify(text, icon) {
        tell(text, icon, "", null, false, [])
    }
    // The snackbar with its one action (`action` runs when it is pressed), staying until it is
    // answered or closed when `sticky`; `seen`: done jobs it tells of, seen once it goes.
    property var snackAction: null
    property var snackSeen: []
    function tell(text, icon, actionLabel, action, sticky, seen) {
        snackGone()
        snackAction = action
        snackSeen = seen || []
        snackbar.show(text, icon, actionLabel, sticky)
    }
    function snackGone() {
        const seen = snackSeen
        snackSeen = []
        markSeen(seen)
    }
    // The game page's loading pill, pressed: trailers off everywhere (back on in Settings).
    function turnTrailersOff() {
        prefs.set("trailers.play", false)
        //% "Trailers are off. You can turn them back on in Settings."
        notify(qsTrId("shell.trailers_off"), "movie")
    }

    // ---- input mode: focus rings only while the keyboard drives. Keys reach `shellKeys`
    // (below) when the focused item does not take them; Tab and Backtab are the shortcuts
    // below; the grid sets the mode itself for the arrows. Moving or pressing the mouse ends it.
    HoverHandler {
        enabled: !app.offscreen
        onPointChanged: if (Theme.keyboard) Theme.keyboard = false
    }

    // Tab and Backtab never reach `shellKeys`: Qt moves the focus before the key could
    // bubble up. So the shell takes them as shortcuts, turns on keyboard mode and moves the
    // focus along the same chain itself.
    Shortcut {
        sequences: ["Tab"]
        onActivated: app.tabFocus(true)
    }
    Shortcut {
        sequences: ["Backtab"]
        onActivated: app.tabFocus(false)
    }
    function tabFocus(forward) {
        Theme.keyboard = true
        const from = activeFocusItem || contentItem
        // An open dialog or sheet keeps the focus inside: the topmost one, when one opened
        // over another (kit Modals).
        let next = Modals.top ? Modals.top.nextFocus(from, forward) : null
        if (!Modals.top) {
            // Past what the keyboard may not reach now (under the settings, a game page kept
            // on the library while Saves is shown; focusAllowed).
            next = from
            for (let i = 0; i < 2000; i++) {
                next = next.nextItemInFocusChain(forward)
                if (!next || next === from || focusAllowed(next))
                    break
            }
        }
        if (next && focusAllowed(next))
            next.forceActiveFocus(forward ? Qt.TabFocusReason : Qt.BacktabFocusReason)
    }

    Shortcut {
        id: findShortcut
        sequences: [StandardKey.Find]
        onActivated: {
            // On the settings page: its own search.
            if (app.settingsOpen) {
                app.settingsPage.search.focusSearch()
                return
            }
            // The search belongs to the library page: leave the game page and the filters first
            // (a game page kept on the library while Saves is shown goes at once).
            app.closeFilters()
            if (app.detailOpen)
                app.closeDetail()
            rail.current = 0
            libraryPage.search.focusSearch()
        }
    }
    Shortcut {
        sequence: "Esc"
        onActivated: {
            if (launchSheet.open)
                launchSheet.open = false
            // The screenshot viewer: back from a picture to its grid, else closed.
            else if (mediaViewer.open && mediaViewer.stage)
                mediaViewer.stage.back()
            else if (app.filtersOpen)
                app.closeFilters()
            else if (languageSheet.open)
                languageSheet.open = false
            // "Download “X”?" (its own Esc when it has the focus).
            else if (installDialog.open)
                installDialog.open = false
            // An Epic account's dialog over the settings (its own Esc when it has the focus):
            // closing it cancels a sign-in on its way, and the settings stay.
            else if (epicAccounts.open)
                epicAccounts.close()
            // The downloads pane (its own Esc when it has the focus).
            else if (downloads.open)
                app.closeDownloads()
            // The settings over the screen first: what they came over stays.
            else if (app.settingsOpen) {
                if (!app.settingsPage.dismiss())
                    app.closeSettings()
            } else if (app.detailOpen && app.destination === 0) {
                // An open question in a tab of the page first (Put back in Saves).
                if (!detail.dismiss())
                    app.closeDetail()
            } else if (savesPage.active)
                savesPage.dismiss()
            else
                libraryPage.search.clearSearch()
        }
    }
    Shortcut {
        sequence: "Ctrl+T"
        onActivated: app.toggleTheme()
    }
    // The downloads pane from anywhere (install UI plan, 3.5), and closed again.
    // Not under a dialog or the settings: the pane would take the keyboard from under them.
    Shortcut {
        sequence: "Ctrl+J"
        onActivated: {
            if ((Modals.top !== null && Modals.top !== downloads) || app.settingsOpen)
                return
            app.toggleDownloads()
        }
    }

    // ================================================================ layout
    // The window colour as an item too: grabToImage (screenshots) renders items only.
    Rectangle {
        anchors.fill: parent
        color: Theme.surfaceContainer
    }

    // Everything below sits in this item, so keys nobody took bubble up to it.
    Item {
        id: shellKeys
        anchors.fill: parent
        Keys.onPressed: event => {
            const navigation = [Qt.Key_Left, Qt.Key_Right, Qt.Key_Up,
                                Qt.Key_Down, Qt.Key_Home, Qt.Key_End, Qt.Key_PageUp, Qt.Key_PageDown]
            if (navigation.indexOf(event.key) >= 0)
                Theme.keyboard = true
            event.accepted = false
        }
        PointHandler {
            acceptedButtons: Qt.AllButtons
            onActiveChanged: if (active) Theme.keyboard = false
        }

        // Where the window can be dragged like a title bar: the strip above the pane and the
        // pane's top bar, wherever no control sits (WindowFrame finds the controls itself).
        Item {
            id: titleBand
            width: app.width
            height: pane.y + Theme.topBarHeight
            visible: frame.custom
        }

        NavRail {
            id: rail
            x: 0
            y: 0
            // Above the content pane, so its tooltips (beside the rail) are not covered;
            // below the sheets and dialogs.
            z: 2
            height: app.height
            // Collapsed until the player opens it (the menu button): a wide or maximised window
            // does not open it by itself (the author, 05.12.2026).
            expanded: false
            destinations: [
                //% "Library"
                { icon: "stadia_controller", label: qsTrId("nav.library") },
                //% "Saves"
                { icon: "cloud_sync", label: qsTrId("nav.saves") }
                // Mods and Stores come back once their pages have something in them.
            ]
            // Continue: the last played game's cover (not there without a last game).
            readonly property string lastId: appBackend.startId
            readonly property real lastPlaytime: app.playtimeOf(lastId, appBackend.gamePlaytime(lastId))
            continueShown: lastId !== "" && appBackend.gameName(lastId) !== ""
            continueTitle: appBackend.startName
            continueCover: lastId !== "" ? appBackend.gameCover(lastId) : ""
            //% "Continue"
            continueLabel: qsTrId("nav.continue")
            continueTip: lastPlaytime > 0
                         //% "Continue “%1”, %2 played"
                         ? qsTrId("nav.continue_played").arg(appBackend.startName).arg(Format.playtime(lastPlaytime))
                         //% "Continue “%1”"
                         : qsTrId("nav.continue_named").arg(appBackend.startName)
            //% "Expand the rail"
            expandTip: qsTrId("nav.expand")
            //% "Collapse the rail"
            collapseTip: qsTrId("nav.collapse")
            //% "Light theme"
            lightThemeTip: qsTrId("nav.theme_light")
            //% "Dark theme"
            darkThemeTip: qsTrId("nav.theme_dark")
            //% "Settings"
            settingsTip: qsTrId("nav.settings")
            settingsOpen: app.settingsOpen
            // Downloads (install UI plan, 3.5): while a job is on its way or an end is not seen.
            // A job that only waits for the player (the switch off, the disk full) counts as on
            // its way and waiting: the waiting ring and its words, never the red "!".
            jobsShown: app.activeJobs.length > 0 || app.waitingJobs.length > 0 || app.unseenDone > 0 || app.unseenFailed > 0
            jobsCount: app.activeJobs.length + app.waitingJobs.length
            jobsProgress: app.jobsProgress
            jobsTick: app.jobsTick
            jobsFailed: app.unseenFailed
            jobsDone: app.unseenDone > 0
            jobsWaiting: (app.activeJobs.length > 0 || app.waitingJobs.length > 0) && app.activeJobs.every(j => j.state !== "running")
            //% "Downloads"
            jobsTitle: qsTrId("downloads.title")
            // A failure not seen yet speaks first (the ring still shows how far the rest is).
            // One failure not seen: its own word (a waiting says "Paused: the disk is full").
            jobsLabel: app.unseenFailed === 1 ? Format.jobState(app.installJobs.find(j => app.jobsUnseen[j.job] === "failed"
                                                                                     && app.waitingJobs.indexOf(j) < 0) || null)
                                                || qsTrId("install.state.failed")
                       : app.unseenFailed > 0 ? qsTrId("install.state.failed")
                       : app.activeJobs.length > 0 ? app.jobsSummary
                       : app.waitingJobs.length === 1 ? Format.jobState(app.waitingJobs[0])
                       : app.waitingJobs.length > 1 ? qsTrId("library.count", app.waitingJobs.length)
                       //% "Done"
                       : qsTrId("downloads.finished")
            //% "Downloads: %1"
            jobsTip: qsTrId("downloads.tip").arg(app.activeJobs.length > 0 && app.unseenFailed > 0
                                                 ? app.jobsSummary + " · " + jobsLabel : jobsLabel)
            onJobsClicked: app.toggleDownloads()
            onNavigate: index => {
                if (index === rail.settingsIndex) {
                    // The settings button again: back where you were.
                    if (app.settingsOpen)
                        app.closeSettings()
                    else
                        app.openSettings()
                    return
                }
                // A destination under the open settings: they slide away; the one they were
                // over shows again as it was.
                const under = app.settingsOpen
                app.closeSettings()
                if (index !== rail.current) {
                    app.goTo(index)
                } else if (!under) {
                    // The library again: from a game page back to its card in the grid.
                    if (index === 0 && app.detailOpen)
                        app.closeDetail()
                    else
                        app.focusDestination()
                }
            }
            onContinueRequested: {
                //% "the last game"
                app.play({ gameId: appBackend.startId, name: appBackend.startName || qsTrId("nav.last_game") })
            }
            onThemeToggled: app.toggleTheme()
        }

        // The content pane: one big extra-large-cornered surface, as in Google's desktop apps.
        Surface {
            id: pane
            role: "surface"
            x: rail.width
            y: 12
            // Narrower beside the downloads pane while it pushes (it follows its slide).
            width: app.width - rail.width - 12 - downloads.pushWidth
            height: app.height - 24
            radius: Theme.cornerExtraLarge
            clip: true

            // The width the pane has once the rail (and the downloads pane) are still. The
            // library lays its cards out for it, so the rail growing or shrinking reflows the
            // grid once, at its start, and the spring's last fractions of a pixel cannot flip
            // the column count at the end.
            readonly property real restWidth: app.width - (rail.expanded ? rail.expandedWidth : rail.collapsedWidth) - 12
                                              - (downloads.open && downloads.pushes ? downloads.paneWidth + Theme.paneSpacer : 0)
            // The side margin of every page (Theme.paneMargin; the pages' own layouts come from
            // the kit's PaneLayout).
            readonly property real side: Theme.paneMargin

            // ------------------------------------------------ library page
            Library {
                id: libraryPage
                anchors.fill: parent
                shell: app
                backend: appBackend
                side: pane.side
                layoutWidth: pane.restWidth
                bottomInset: app.snackbarRoom
                findHint: findShortcut.nativeText
                trailingInset: app.chromeInset
                // While a game page grows over it, the library steps back towards the pressed
                // cover, dims and blurs (Game.qml's `recede`; nothing with less motion). The
                // blur is a layer only during that motion: at rest, or covered, there is none.
                opacity: libFade.value * (1 - (1 - Theme.openRecedeOpacity) * detail.recede)
                visible: opacity > 0.001 && !detail.covering && !settingsLayer.covers
                transform: Scale {
                    origin.x: detail.origin.x
                    origin.y: detail.origin.y
                    xScale: 1 - (1 - Theme.openRecedeScale) * detail.recede
                    yScale: 1 - (1 - Theme.openRecedeScale) * detail.recede
                }
                readonly property bool blurred: layer.enabled
                layer.enabled: detail.recede > 0.002 && !detail.covering && !Theme.feather
                layer.effect: MultiEffect {
                    blurEnabled: true
                    blurMax: Theme.openBlurMax
                    blur: Theme.openRecedeBlur * detail.recede
                }
                Spring {
                    id: libFade
                    motion: "effectsDefault"
                    target: rail.current === 0 ? 1 : 0
                }
            }

            // ------------------------------------------------ other destinations (not built yet)
            EmptyState {
                id: elsewhere
                anchors.fill: parent
                opacity: elseFade.value
                visible: opacity > 0.001
                Spring {
                    id: elseFade
                    motion: "effectsDefault"
                    target: rail.current !== 0 && !savesPage.active ? 1 : 0
                }
                readonly property var pages: [
                    null,
                    {
                        shape: "cookie12", icon: "cloud_sync",
                        //% "Saves under protection"
                        title: qsTrId("soon.saves.title"),
                        //% "A copy of the saves before every launch, putting one back in one click and moving between computers through your own drive."
                        body: qsTrId("soon.saves.body")
                    },
                ]
                readonly property var page: pages[Math.max(1, rail.current)] || pages[1]
                shape: page.shape
                icon: page.icon
                title: page.title
                body: page.body
            }

            // ------------------------------------------------ saves (the rail's "Saves")
            Saves {
                id: savesPage
                anchors.fill: parent
                shell: app
                backend: appBackend
                side: pane.side
                trailingInset: app.chromeInset
                bottomInset: app.snackbarRoom
                // Alive under the settings too: they come over it, it stays as it was.
                active: rail.current === 1
                opacity: savesFade.value
                visible: opacity > 0.001 && !settingsLayer.covers
                enabled: active
                Spring {
                    id: savesFade
                    motion: "effectsDefault"
                    target: savesPage.active ? 1 : 0
                }
            }

            // ------------------------------------------------ game page
            Game {
                id: detail
                anchors.fill: parent
                game: app.selected
                open: app.detailOpen
                // Nobody sees it under the viewer, on another destination or under settings
                // that cover the whole pane: its trailer stops.
                covered: mediaViewer.open || rail.current !== 0 || settingsLayer.covers
                shell: app
                backend: appBackend
                onClosed: app.flyingId = ""
                // Its top bar's Play keeps clear of the window's buttons.
                trailingInset: app.chromeInset
                bottomInset: app.snackbarRoom
                // The library's destination: a page left open there while another one is shown
                // fades with the library and takes no input; it comes back as it was. It stays
                // enabled while it is still seen fading out, so its buttons do not grey out on
                // the way; the page coming in under it gets the input once it has faded out.
                // Under settings that cover the whole pane it draws nothing either (its square
                // corners would show past the sheet's round ones).
                opacity: settingsLayer.covers ? 0 : libFade.value
                enabled: rail.current === 0 || libFade.value > 0.02
            }

            // ------------------------------------------------ settings
            // A sheet that slides in from the pane's right edge over whatever is shown (the
            // author, 27.11.2026), with a scrim over the rest. It is as wide as the page's own
            // wide layout (the list of sections and the rows at their reading width) when what
            // stays in view beside it is at least a fixed pane (M3: a floating pane for a
            // temporary task on a large window); otherwise it takes the whole pane, as a page
            // would. The sheet slides on a spatial spring that never carries it past the pane's
            // edge (`settle`); the scrim follows an effects spring. With less motion it only
            // fades, fast.
            Item {
                id: settingsLayer
                anchors.fill: parent
                z: 50
                readonly property real fullWidth: settingsPage.fullWidth
                // Beside it, the screen it came over stays in view.
                readonly property bool beside: pane.restWidth - fullWidth >= Theme.paneFixedLarge
                // Between the two (0 beside, 1 the whole pane): when the rail opens or the window
                // narrows past the line while it is in, it grows to the whole pane on a spring
                // instead of jumping (the author, 06.12.2026: "it jerks to fill the pane").
                readonly property real whole: Theme.reducedMotion ? (beside ? 0 : 1)
                                                                  : Math.max(0, Math.min(1, wholeMix.value))
                readonly property real sheetWidth: Math.min(pane.width, fullWidth + (pane.width - fullWidth) * whole)
                // How far in it is (0 out, 1 in), and how strong the scrim is.
                readonly property real shown: Theme.reducedMotion ? 1 : app.settle(slide.value)
                readonly property real fade: sheetFade.value
                readonly property bool moving: slide.moving || sheetFade.moving || wholeMix.moving
                // It covers the whole pane and stands still: nothing under it needs drawing.
                readonly property bool covers: app.settingsOpen && !beside && !moving
                                               && sheetFade.value > 0.999 && whole > 0.999
                readonly property alias sheet: sheet
                visible: app.settingsOpen || moving || sheetFade.value > 0.002
                Spring {
                    id: slide
                    motion: "spatialDefault"
                    epsilon: 0.001
                    target: app.settingsOpen ? 1 : 0
                }
                Spring {
                    id: wholeMix
                    motion: "spatialDefault"
                    epsilon: 0.001
                    target: settingsLayer.beside ? 0 : 1
                }
                function settleWidth() {
                    wholeMix.snap()
                }
                Spring {
                    id: sheetFade
                    motion: Theme.reducedMotion ? "effectsFast" : "effectsDefault"
                    target: app.settingsOpen ? 1 : 0
                }

                // The scrim takes every press, wheel turn and hover from what lies under it (as
                // the kit's dialogs do); a click on it, beside the sheet, closes the settings.
                // Presses on the sheet's own empty parts end here too and do nothing.
                Item {
                    id: scrim
                    anchors.fill: parent
                    enabled: app.settingsOpen
                    TapHandler {
                        acceptedButtons: Qt.AllButtons
                        gesturePolicy: TapHandler.WithinBounds
                        onTapped: (point, button) => {
                            if (point.position.x < sheet.x)
                                app.closeSettings()
                        }
                    }
                    MouseArea {
                        anchors.fill: parent
                        hoverEnabled: true
                        acceptedButtons: Qt.NoButton
                        onWheel: wheel => wheel.accepted = true
                    }
                    // The pane's own round corners: the window's colour past them stays as it is.
                    Rectangle {
                        anchors.fill: parent
                        radius: pane.radius
                        color: Theme.alpha(Theme.scrim, Theme.scrimOpacity * Math.max(0, Math.min(1, settingsLayer.fade)))
                    }
                }

                Item {
                    id: sheet
                    // Out: past the pane's right edge, its shadow too.
                    x: settingsLayer.width - width + (1 - settingsLayer.shown) * (width + 2 * Theme.sheetShadowBlur)
                    width: settingsLayer.sheetWidth
                    height: settingsLayer.height
                    opacity: Theme.reducedMotion ? Math.max(0, Math.min(1, settingsLayer.fade)) : 1
                    RectangularShadow {
                        anchors.fill: parent
                        radius: Theme.cornerExtraLarge
                        blur: Theme.sheetShadowBlur
                        color: Theme.alpha(Theme.shadow, Theme.sheetShadowAlpha)
                        visible: sheet.x > 0.5
                    }
                    Surface {
                        anchors.fill: parent
                        role: "surface"
                        elevation: 1
                        radius: Theme.cornerExtraLarge
                    }
                    Settings {
                        id: settingsPage
                        anchors.fill: parent
                        shell: app
                        backend: appBackend
                        prefs: prefs
                        side: pane.side
                        findHint: findShortcut.nativeText
                        trailingInset: app.chromeInset
                        bottomInset: app.snackbarRoom
                    }
                }
            }

            // At the bottom leading corner, on the page's margin, as M3 places it on a large
            // screen: in the middle it lay over the trailing buttons of a row ("Put back" of a
            // copy, the design review 06.12.2026), and rows keep their actions at their end.
            // While it shows, the pages keep room for it at their bottom (`snackbarRoom`): a
            // list at its end glides its last rows up above it instead of leaving their start
            // under it (kit ScrollEnd), and back down when it goes.
            Snackbar {
                id: snackbar
                anchors.left: parent.left
                anchors.leftMargin: pane.side
                anchors.bottom: parent.bottom
                anchors.bottomMargin: Theme.space300
                z: 60
                // Its one action (Play, Try again, Show me) and the close of one that stays
                // (app.tell); the done jobs it told of are seen once it goes.
                //% "Close"
                closeTip: qsTrId("launch.close")
                onActionTriggered: {
                    const action = app.snackAction
                    app.snackAction = null
                    if (action)
                        action()
                }
                onShownChanged: if (!shown) app.snackGone()
            }
            // The room at the pages' bottom for the snackbar.
            Spring {
                id: snackRoom
                motion: "spatialDefault"
                epsilon: 0.5
                target: snackbar.shown ? snackbar.height + 2 * Theme.space300 : 0
                onTargetChanged: if (Theme.reducedMotion) snap()
            }
        }

        // The downloads pane (parts/Downloads.qml, kit SidePane): beside the content pane on a
        // wide window (the content gives it room), over it with a scrim on a narrow one. It has
        // the window but the rail: inside the window's frame while it pushes, to the edges over
        // the content. Above the rail and the pane, below the dialogs and the window buttons.
        Downloads {
            id: downloads
            x: rail.width
            y: 0
            z: 3
            width: app.width - rail.width
            height: app.height
            windowWidth: app.width
            inset: pane.y
            scrimLeading: rail.width
            shell: app
            backend: appBackend
            // The jobs that only wait for the player stand with the ones on their way.
            jobs: app.activeJobs.concat(app.waitingJobs)
            ended: app.endedJobs
            tick: app.jobsTick
            // The window buttons over its top trailing corner.
            trailingInset: windowControls.visible
                           ? Math.max(0, downloads.x + downloads.width - downloads.frame - windowControls.x + Theme.space100) : 0
            onDismissed: app.closeDownloads()
        }

        // The screenshot viewer, over the whole window but the window buttons and the sheets.
        MediaViewer {
            id: mediaViewer
            anchors.fill: parent
            z: 64
            backend: appBackend
            downloadsOn: prefs.values["trailers.download"] !== false
            // Its top row stands on the window buttons' line, mirrored on the left.
            chromeTop: windowControls.y
            // (Worked out as WindowControls stands, not read from it: hidden, it has no width.)
            chromeInset: app.width - (pane.x + pane.width + downloads.pushWidth) + (pane.side - 8)

            // The trailers' sound, the same for every trailer and kept from one run to the
            // next: the daemon keeps it (`trailers.volume` in percent, `trailers.muted`). What
            // the user picked is kept once the hand rests (Theme.soundKeepDelay), on closing
            // the viewer and the window; only that field is kept, and until then the settings'
            // value of it does not undo it (the other one still comes in).
            property bool keepingSound: false
            function takeSound() {
                if (keepingSound)
                    return
                const percent = prefs.values["trailers.volume"]
                if (!keepSound.volume)
                    volume = typeof percent === "number" ? Math.max(0, Math.min(100, percent)) / 100 : 1
                if (!keepSound.muted)
                    muted = prefs.values["trailers.muted"] === true
            }
            function keptSound() {
                keepSound.stop()
                const keepVolume = keepSound.volume, keepMuted = keepSound.muted
                keepSound.volume = false
                keepSound.muted = false
                // Both at once: the first one's new values must not bring the second back.
                keepingSound = true
                if (keepVolume)
                    prefs.set("trailers.volume", Math.round(volume * 100))
                if (keepMuted)
                    prefs.set("trailers.muted", muted)
                keepingSound = false
                takeSound()
            }
            Component.onCompleted: takeSound()
            onSoundPicked: (mutedPicked, volumePicked) => {
                keepSound.muted = keepSound.muted || mutedPicked
                keepSound.volume = keepSound.volume || volumePicked
                keepSound.restart()
            }
            onOpenChanged: if (!open && keepSound.running) keptSound()
            Connections {
                target: prefs
                function onValuesChanged() {
                    mediaViewer.takeSound()
                }
            }
            Connections {
                target: app
                function onClosing() {
                    if (keepSound.running)
                        mediaViewer.keptSound()
                }
            }
            Timer {
                id: keepSound
                // Which of the two the user picked since the last keep.
                property bool volume: false
                property bool muted: false
                interval: Theme.soundKeepDelay
                onTriggered: mediaViewer.keptSound()
            }
        }

        // The library's filters: a modal sheet over the whole window but the window buttons.
        FilterSheet {
            id: filterSheet
            anchors.fill: parent
            z: 65
            shell: app
            backend: appBackend
            query: libraryPage.search.query
            returnFocus: libraryPage.filtersButton
            onDismissed: app.closeFilters()
        }

        // Play's questions and failures (launch without a copy, an incomplete copy, what went
        // wrong): a dialog in the middle of the window.
        LaunchSheet {
            id: launchSheet
            anchors.fill: parent
            z: 66
            shell: app
            backend: appBackend
        }

        // A game of your own, dropped on the window or picked: the overlay and the sheet.
        AddGame {
            id: adder
            anchors.fill: parent
            z: 67
            shell: app
            backend: appBackend
        }

        // The language choice of the settings page, over the whole window like the other
        // dialogs. Its one list of languages comes from the page, which owns the row's data
        // and gives the focus back onto its language row after a choice.
        LanguageSheet {
            id: languageSheet
            anchors.fill: parent
            z: 68
            prefs: prefs
            page: settingsPage
            languages: settingsPage.languages
        }

        // Epic accounts' dialogs: legendary's question, the sign-in's steps, "Epic connected",
        // the question before a sign-out (parts/EpicAccounts.qml).
        EpicAccounts {
            id: epicAccounts
            anchors.fill: parent
            z: 68
            shell: app
            backend: appBackend
            // Compare complete profile lists, never the owners of the games currently
            // listed. A signed-out profile with installations still has its own row.
            property var listedKeys: []
            onEpicChanged: {
                if (!epic || !Array.isArray(epic.accounts) || !backend.canEpic
                        || !epic.tool || epic.tool.state === "unsupported" || epic.accounts.some(a => !a.libraryKey)) {
                    listedKeys = []
                    return
                }
                const next = epic.accounts.map(a => a.libraryKey)
                const removed = listedKeys.filter(key => next.indexOf(key) < 0)
                listedKeys = next
                if (removed.length > 0)
                    app.forgetEpicProfiles(removed)
            }
            // Connected from a game's "Connect Epic": its Download asks its question next.
            onConnected: {
                const game = app.gameAfterEpic
                app.gameAfterEpic = null
                if (game)
                    app.afterSignIn(game)
            }
            onOpenChanged: if (!open && !connecting) app.gameAfterEpic = null
        }

        // "Download “X”?" (parts/InstallDialog.qml): the drives, the folder, the saves.
        InstallDialog {
            id: installDialog
            anchors.fill: parent
            z: 68
            shell: app
            backend: appBackend
        }

        // The menu of a library card: hide the game, say it has no saves, remove one added by
        // hand (parts/GameMenu.qml). Over the sheets, under the window buttons.
        GameMenu {
            id: gameMenu
            anchors.fill: parent
            z: 68
            shell: app
            backend: appBackend
        }

        // Minimise, maximise, close: top right of the pane, in line with the library's top
        // bar buttons, and above the game page too.
        WindowControls {
            id: windowControls
            visible: frame.custom
            window: app
            frame: frame
            // In the window's corner: over the downloads pane while it pushes the content.
            x: pane.x + pane.width + downloads.pushWidth - (pane.side - 8) - width
            y: pane.y + 24
            z: 70
            // They fade with the viewer's chrome over a playing trailer (parts/MediaViewer.qml).
            opacity: mediaViewer.chromeValue
        }
    }

    // ---------------------------------------------------------------- smoke test
    Loader {
        active: app.smoke
        sourceComponent: Smoke {
            shell: app
            backend: appBackend
        }
    }
}
