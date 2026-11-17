pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Window
import Asobia.Kit
import Asobia.App

// The window: navigation rail, the content pane with the library page, the game page that
// opens over it, and the snackbar. Holds the state the pages share. (From the prototype's
// Main.qml; the library page moved to pages/Library.qml, trailers and the measuring scenarios
// stayed in the prototype.)
Window {
    id: app

    // ASOBIA_WINDOW=WxH for responsive checks (default 1600x900, the shared measuring size).
    readonly property var startSize: {
        const m = /^(\d+)x(\d+)$/.exec(backend.env("ASOBIA_WINDOW"))
        return m ? [parseInt(m[1]), parseInt(m[2])] : [1600, 900]
    }
    width: startSize[0]
    height: startSize[1]
    minimumWidth: 960
    minimumHeight: 600
    visible: true
    color: Theme.surfaceContainer
    title: "Asobia"

    // The smoke test (ASOBIA_SMOKE=1) runs headless (QT_QPA_PLATFORM=offscreen). Should it ever
    // run on a real screen, the window still stays out of the way: far off-screen, without
    // focus, activation or a taskbar button.
    readonly property bool smoke: backend.env("ASOBIA_SMOKE") === "1"
    readonly property bool offscreen: smoke
    x: offscreen ? -30000 : Math.round((Screen.desktopAvailableWidth - width) / 2)
    y: offscreen ? 60 : Math.round((Screen.desktopAvailableHeight - height) / 2)
    flags: offscreen ? (Qt.Tool | Qt.FramelessWindowHint | Qt.WindowDoesNotAcceptFocus) : Qt.Window

    // ---- shell state shared with cards, the pages and the smoke test
    property bool detailOpen: false
    property var selected: null
    property string flyingId: ""
    readonly property bool scrolling: libraryPage.scrolling
    property int sort: 0
    property bool chipSteam: true
    property bool chipInstalled: false
    property bool chipRecent: false
    readonly property int filterFlags: (chipInstalled ? 1 : 0) | (chipRecent ? 2 : 0) | (chipSteam ? 0 : 4)
    property Item activeCard: null
    property string tintId: ""
    property string pendingTint: ""
    property bool animateReflow: false
    property bool entranceOpen: true
    readonly property alias grid: libraryPage.grid
    readonly property int destination: rail.current

    Backend {
        id: backend
        onLoaded: {
            if (backend.status === "ready") {
                // The window opens wearing the colours of the last game played.
                app.tintTo(backend.startId)
                backend.log("qml: library ready, " + backend.count + " games from " + backend.serverName)
            } else {
                //% "Could not reach the Asobia service (%1)"
                app.notify(qsTrId("shell.daemon_failed").arg(backend.errorKind), "info")
                backend.log("qml: library failed: " + backend.errorKind)
            }
        }
    }

    Component.onCompleted: {
        Theme.setScheme(backend.brandScheme(), false)
        if (backend.env("ASOBIA_THEME") === "light")
            Theme.setDark(false, false)
        backend.load()
        entranceClose.start()
        grid.forceActiveFocus()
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
    function applyFilter() {
        animateReflow = true
        reflowClose.restart()
        backend.setFilter(libraryPage.search.query, filterFlags, sort)
    }
    function searchChanged() {
        if (rail.current !== 0)
            rail.current = 0
        applyFilter()
    }
    function setSort(s) {
        if (s === sort)
            return
        sort = s
        playEntrance()
        backend.setFilter(libraryPage.search.query, filterFlags, sort)
        grid.positionViewAtBeginning()
    }
    function resetFilters() {
        chipInstalled = false
        chipRecent = false
        chipSteam = true
        libraryPage.search.clearSearch()
        applyFilter()
    }

    // ---- dynamic colour: the window wears the scheme of the game you are looking at
    Timer {
        id: tintDwell
        interval: Theme.tintDwell
        onTriggered: app.tintTo(app.pendingTint)
    }
    function tintTo(id) {
        if (id === "")
            return
        tintId = id
        const s = backend.requestScheme(id)
        if (s !== "")
            Theme.setScheme(s, true)
    }
    function cardActivated(card) {
        activeCard = card
        pendingTint = card.gameId
        tintDwell.restart()
    }
    function cardDeactivated(card) {
        if (activeCard === card) {
            activeCard = null
            tintDwell.stop()
        }
    }
    function cycleVariant() {
        const name = backend.cycleVariant()
        const s = tintId !== "" ? backend.requestScheme(tintId) : backend.brandScheme()
        if (s !== "")
            Theme.setScheme(s, true)
        const labels = {
            //% "Content: the cover's colour as it is"
            content: qsTrId("shell.variant.content"),
            //% "Tonal spot: calm pastel tones"
            tonalspot: qsTrId("shell.variant.tonalspot"),
            //% "Vibrant: a saturated accent"
            vibrant: qsTrId("shell.variant.vibrant"),
            //% "Expressive: shifted hues"
            expressive: qsTrId("shell.variant.expressive"),
            //% "Fidelity: closest to the cover"
            fidelity: qsTrId("shell.variant.fidelity")
        }
        //% "Scheme %1"
        notify(qsTrId("shell.variant_changed").arg(labels[name] || name), "palette")
    }

    // ---- game page (container transform)
    function openDetail(card) {
        if (detailOpen || !card)
            return
        const g = {
            gameId: card.gameId, name: card.name, cover: card.cover, hue: card.hue,
            playtime: card.playtime, lastPlayed: card.lastPlayed, installed: card.installed,
            protection: card.protection, provider: card.provider
        }
        // Start from the card's tonal container as it is on screen right now (grown or not).
        const box = card.containerItem
        detail.cardRect = box.mapToItem(detail, 0, 0, box.width, box.height)
        detail.coverRect = card.coverItem.mapToItem(detail, 0, 0, card.coverItem.width, card.coverItem.height)
        detail.cardRadius = box.radius
        detail.coverRadius = card.coverItem.radius
        detail.cardCoverDecode = Math.ceil(card.cardWidth)
        selected = g
        flyingId = card.gameId
        tintDwell.stop()
        tintTo(card.gameId)
        detailOpen = true
    }
    function closeDetail() {
        if (!detailOpen)
            return
        const row = selected ? backend.indexOf(selected.gameId) : -1
        const item = row >= 0 ? grid.itemAtIndex(row) : null
        let target = null
        if (item) {
            const r = item.mapToItem(detail, 0, 0, item.cardWidth, item.cardHeight)
            if (r.y + r.height > 0 && r.y < detail.height)
                target = r
        }
        if (target) {
            detail.cardRect = target
            detail.coverRect = item.coverItem.mapToItem(detail, 0, 0, item.cardWidth, item.coverHeight)
        } else {
            // The card scrolled away (or was filtered out): shrink towards the middle.
            const w = grid.cardW, h = grid.cardW * 1.5
            detail.cardRect = Qt.rect(detail.width / 2 - w / 2, detail.height / 2 - h / 2, w, h + 54)
            detail.coverRect = Qt.rect(detail.width / 2 - w / 2, detail.height / 2 - h / 2, w, h)
        }
        detail.cardRadius = Theme.cornerLarge
        detail.coverRadius = Theme.cornerLarge
        detailOpen = false
        grid.forceActiveFocus()
    }

    // ---- never launches anything (launching is the daemon's job, later)
    function play(game) {
        if (!game)
            return
        //% "This is the skeleton: “%1” does not launch"
        notify(qsTrId("shell.no_launch").arg(game.name), "rocket_launch")
    }
    function notify(text, icon) {
        snackbar.show(text, icon)
    }

    // ---- input mode: focus rings only while the keyboard drives
    onActiveFocusItemChanged: {
        const it = activeFocusItem
        if (it && (it.focusReason === Qt.TabFocusReason || it.focusReason === Qt.BacktabFocusReason))
            Theme.keyboard = true
    }
    HoverHandler {
        enabled: !app.offscreen
        onPointChanged: if (Theme.keyboard) Theme.keyboard = false
    }

    Shortcut {
        sequences: [StandardKey.Find]
        onActivated: {
            rail.current = 0
            libraryPage.search.focusSearch()
        }
    }
    Shortcut {
        sequence: "Esc"
        onActivated: app.detailOpen ? app.closeDetail() : libraryPage.search.clearSearch()
    }
    Shortcut {
        sequence: "Ctrl+T"
        onActivated: Theme.setDark(!Theme.dark, true)
    }

    // ================================================================ layout
    // The window colour as an item too: grabToImage (screenshots) renders items only.
    Rectangle {
        anchors.fill: parent
        color: Theme.surfaceContainer
    }

    NavRail {
        id: rail
        x: 0
        y: 0
        height: app.height
        expanded: app.width >= 1800
        destinations: [
            //% "Library"
            { icon: "stadia_controller", label: qsTrId("nav.library") },
            //% "Saves"
            { icon: "cloud_sync", label: qsTrId("nav.saves") },
            //% "Mods"
            { icon: "layers", label: qsTrId("nav.mods") },
            //% "Stores"
            { icon: "storefront", label: qsTrId("nav.stores") }
        ]
        //% "Continue"
        continueLabel: qsTrId("nav.continue")
        continueTip: backend.startName !== ""
                     //% "Continue: %1"
                     ? qsTrId("nav.continue_game").arg(backend.startName)
                     : qsTrId("nav.continue")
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
            if (app.detailOpen)
                app.closeDetail()
            rail.current = index
            if (index === 0)
                grid.forceActiveFocus()
        }
        onContinueRequested: {
            //% "the last game"
            app.play({ gameId: backend.startId, name: backend.startName || qsTrId("nav.last_game") })
        }
        onThemeToggled: Theme.setDark(!Theme.dark, true)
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

        readonly property real side: Math.round(Math.max(28, Math.min(56, width * 0.028)))

        // ------------------------------------------------ library page
        Library {
            id: libraryPage
            anchors.fill: parent
            shell: app
            backend: backend
            side: pane.side
            opacity: libFade.value
            visible: opacity > 0.001 && !detail.covering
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
                target: rail.current !== 0 ? 1 : 0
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
                {
                    shape: "clover4", icon: "layers",
                    //% "Mods in layers"
                    title: qsTrId("soon.mods.title"),
                    //% "A mod profile is put together at launch and taken apart after exit. The game folder stays clean."
                    body: qsTrId("soon.mods.body")
                },
                {
                    shape: "sunny", icon: "storefront",
                    //% "Every store in one library"
                    title: qsTrId("soon.stores.title"),
                    //% "Steam comes first. Epic, GOG, Game Pass and Prism will sit on the same shelves."
                    body: qsTrId("soon.stores.body")
                },
                {
                    shape: "flower", icon: "tune",
                    //% "Settings"
                    title: qsTrId("nav.settings"),
                    //% "Theme, grid density and the Feather mode for modest hardware."
                    body: qsTrId("soon.settings.body")
                }
            ]
            readonly property var page: pages[Math.max(1, rail.current)] || pages[1]
            shape: page.shape
            icon: page.icon
            title: page.title
            body: page.body
        }

        // ------------------------------------------------ game page
        Game {
            id: detail
            anchors.fill: parent
            game: app.selected
            open: app.detailOpen
            shell: app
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

    // ---------------------------------------------------------------- smoke test
    Loader {
        active: app.smoke
        sourceComponent: Smoke {
            shell: app
            backend: backend
        }
    }
}
