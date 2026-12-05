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
    // screen), at its true size whatever the monitor.
    visible: !(smoke && appBackend.env("ASOBIA_PROBE") !== "")
             || (appBackend.env("ASOBIA_PROBE") === "layout" && appBackend.env("QT_QPA_PLATFORM") === "offscreen")
    color: Theme.surfaceContainer
    title: "Asobia"

    // The smoke test (ASOBIA_SMOKE=1) runs headless (QT_QPA_PLATFORM=offscreen). Should it ever
    // run on a real screen, the window still stays out of the way: far off-screen, without
    // focus, activation or a taskbar button.
    readonly property bool smoke: appBackend.env("ASOBIA_SMOKE") === "1"
    readonly property bool offscreen: smoke
    x: offscreen ? -30000 : Math.round((Screen.desktopAvailableWidth - width) / 2)
    y: offscreen ? 60 : Math.round((Screen.desktopAvailableHeight - height) / 2)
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
    readonly property alias settingsPage: settingsPage
    readonly property alias prefs: prefs
    readonly property bool settingsOpen: rail.current === rail.settingsIndex
    // Where Esc (or Back) from the settings goes.
    property int lastDestination: 0
    // What the daemon's launches told of each game since the listing (protocol 1.4), by id:
    // { state, playtime, lastPlayed } (-1: not told). The card has it from its row too.
    property var playNews: ({})
    readonly property alias launchSheet: launchSheet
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
        onInstallFinished: (id, errorKind) => {
            if (errorKind !== "")
                app.notify(Format.errorKind(errorKind), "info")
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
        sortChanging = true
        appBackend.setFilter(libraryPage.search.query, flagsOf(filters), storesOf(filters), accountsOf(filters), sort)
        sortChanging = false
        if (!onCards || focused) {
            const row = appBackend.indexOf(current)
            if (row >= 0 && grid.currentIndex !== row)
                grid.currentIndex = row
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
        const s = prefs.customColours ? appBackend.seedScheme(prefs.colourSeed) : appBackend.requestScheme(tintId)
        if (s !== "")
            Theme.setScheme(s, true)
    }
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

    // ---- the settings page: a destination of its own (the rail's settings button)
    function openSettings() {
        if (settingsOpen)
            return
        if (detailOpen)
            closeDetail()
        closeFilters()
        lastDestination = rail.current
        rail.current = rail.settingsIndex
        settingsPage.opened()
        settingsPage.focusStart()
    }
    function closeSettings() {
        if (!settingsOpen)
            return
        rail.current = lastDestination
        // The focus goes where the page was: the cards, or the rail's destination of a page
        // that is not built yet.
        if (rail.current === 0) {
            libraryPage.focusCards()
        } else {
            const item = rail.destinationItem(rail.current)
            if (item)
                item.forceActiveFocus()
        }
    }
    // The settings page's language row opens its choice (parts/LanguageSheet.qml): a dialog
    // over the whole window, like the other sheets. The row's button is handed over, so the
    // focus comes back to it.
    function chooseLanguage(from) {
        languageSheet.returnFocus = from
        languageSheet.begin()
        languageSheet.open = true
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
            gameId: card.gameId, name: card.name, cover: card.cover, hue: card.hue,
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
        detail.coverBaseWidth = card.coverBaseWidth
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
        tintTo(card.gameId)
        detailOpen = true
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
        if (state.settings) {
            openSettings()
            return
        }
        // The grid starts above its origin (its top margin): kept within what it can show.
        grid.contentY = Math.max(grid.originY - grid.topMargin,
                                 Math.min(state.top, grid.originY + grid.contentHeight + grid.bottomMargin - grid.height))
        const row = state.game !== "" ? appBackend.indexOf(state.game) : -1
        if (row < 0)
            return
        // Its card scrolled away meanwhile (the list changed): brought into view.
        if (!cardOf(state.game))
            grid.positionViewAtIndex(row, GridView.Contain)
        pressCard = cardOf(state.game)
        pressingId = state.game
        beginOpen(true)
    }

    // No more news of online trailers: the page closed, or video went off.
    function stopTrailers() {
        appBackend.stopTrailers()
    }
    function closeDetail() {
        // The viewer belongs to the page.
        mediaViewer.close()
        // A press that has not opened the page yet: let go.
        if (pressingId !== "") {
            pressHold.stop()
            pressingId = ""
            pressCard = null
        }
        if (!detailOpen)
            return
        // Nobody waits for the trailer any more (red team I3).
        stopTrailers()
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
    // the user's press: it starts the store's client.
    function install(game) {
        if (!game)
            return
        if (!appBackend.canInstall) {
            //% "Download “%1” in its store: this Asobia service cannot start downloads"
            notify(qsTrId("shell.no_install").arg(game.name), "download")
            return
        }
        appBackend.install(game.gameId)
        //% "Opening the download of “%1” in its store"
        notify(qsTrId("shell.installing").arg(game.name), "download")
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
        snackbar.show(text, icon)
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
        const next = Modals.top ? Modals.top.nextFocus(from, forward)
                   : from.nextItemInFocusChain(forward)
        if (next)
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
            // The search belongs to the library page: leave the game page and the filters first.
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
            else if (app.settingsOpen) {
                if (!app.settingsPage.dismiss())
                    app.closeSettings()
            } else if (app.detailOpen) {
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
            continueIcon: lastId !== "" ? appBackend.gameIcon(lastId) : ""
            continueHue: Math.max(0, appBackend.gameHue(lastId))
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
            onNavigate: index => {
                if (index === rail.settingsIndex) {
                    // The settings button again: back where you were.
                    if (app.settingsOpen)
                        app.closeSettings()
                    else
                        app.openSettings()
                    return
                }
                if (app.detailOpen)
                    app.closeDetail()
                rail.current = index
                if (index === 0)
                    libraryPage.focusCards()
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
            width: app.width - rail.width - 12
            height: app.height - 24
            radius: Theme.cornerExtraLarge
            clip: true

            // The width the pane has once the rail is still. The library lays its cards out for
            // it, so the rail growing or shrinking reflows the grid once, at its start, and the
            // spring's last fractions of a pixel cannot flip the column count at the end.
            readonly property real restWidth: app.width - (rail.expanded ? rail.expandedWidth : rail.collapsedWidth) - 12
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
                findHint: findShortcut.nativeText
                trailingInset: windowControls.visible ? windowControls.width + 16 : 0
                // While a game page grows over it, the library steps back towards the pressed
                // cover, dims and blurs (Game.qml's `recede`; nothing with less motion). The
                // blur is a layer only during that motion: at rest, or covered, there is none.
                opacity: libFade.value * (1 - (1 - Theme.openRecedeOpacity) * detail.recede)
                visible: opacity > 0.001 && !detail.covering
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
                    target: rail.current !== 0 && !savesPage.active && !app.settingsOpen ? 1 : 0
                }
                readonly property var pages: [
                    null,
                    {
                        shape: "cookie12", icon: "cloud_sync",
                        //% "Saves under protection"
                        title: qsTrId("soon.saves.title"),
                        //% "A snapshot before every launch, rollback in one click and moving between computers through your own drive."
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
                trailingInset: windowControls.visible ? windowControls.width + 16 : 0
                active: rail.current === 1 && !app.settingsOpen
                opacity: savesFade.value
                visible: opacity > 0.001
                enabled: active
                Spring {
                    id: savesFade
                    motion: "effectsDefault"
                    target: savesPage.active ? 1 : 0
                }
            }

            // ------------------------------------------------ settings
            Settings {
                id: settingsPage
                anchors.fill: parent
                shell: app
                backend: appBackend
                prefs: prefs
                side: pane.side
                findHint: findShortcut.nativeText
                trailingInset: windowControls.visible ? windowControls.width + 16 : 0
                opacity: settingsFade.value
                visible: opacity > 0.001
                enabled: app.settingsOpen
                Spring {
                    id: settingsFade
                    motion: "effectsDefault"
                    target: app.settingsOpen ? 1 : 0
                }
            }

            // ------------------------------------------------ game page
            Game {
                id: detail
                anchors.fill: parent
                game: app.selected
                open: app.detailOpen
                covered: mediaViewer.open
                shell: app
                backend: appBackend
                onClosed: app.flyingId = ""
            }

            Snackbar {
                id: snackbar
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 24
                z: 60
            }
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
            chromeInset: app.width - (pane.x + pane.width) + (pane.side - 8)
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
            x: pane.x + pane.width - (pane.side - 8) - width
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
