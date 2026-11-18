import QtQuick
import QtQuick.Window
import Asobia.Kit
import Asobia.App

// The headless smoke test (ASOBIA_SMOKE=1, run by scripts/smoke.ps1). Loaded by Main.qml only
// in that mode. It walks the window through one short session and exits with 0 when every
// check passed, 1 otherwise. Each check prints "PASS name" or "FAIL name" through the
// backend's log.
//
// ASOBIA_FAKE picks the fake daemon's behaviour (see src/fake_daemon.rs); some scenarios add
// their own checks before the common walk:
//   slow     filters chosen while loading are kept, a loading indicator shows meanwhile
//   fail     the failure is shown in words with Try again, and trying again works
//   hostile  titles with markup stay plain text; duplicates and junk do not break the grid
//   big      ASOBIA_FAKE_GAMES games (default 30000) arrive over many pages
Item {
    id: smoke

    required property var shell
    required property var backend

    readonly property string fake: backend.env("ASOBIA_FAKE")
    readonly property var page: shell.libraryView
    property int failures: 0
    property int passes: 0
    property int step: 0
    property bool retried: false

    function check(name, ok) {
        backend.log((ok ? "PASS " : "FAIL ") + name)
        if (ok)
            passes += 1
        else
            failures += 1
    }

    // Moves the pointer to the middle of an item, so its hover handlers see it.
    function pointAt(item) {
        const p = item.mapToItem(null, item.width / 2, item.height / 2)
        backend.smokePointer(0, p.x, p.y)
    }
    // What the window frame's hit test says at the middle of an item.
    function hitOver(item) {
        const p = item.mapToItem(null, item.width / 2, item.height / 2)
        return shell.windowFrame.hitAt(p.x, p.y)
    }

    // Pixels from Backend.smokePixel (0xRRGGBB) against theme colours.
    function rgbOf(c) {
        return (Math.round(c.r * 255) << 16) | (Math.round(c.g * 255) << 8) | Math.round(c.b * 255)
    }
    function near(px, c) {
        const q = rgbOf(c)
        return px >= 0 && [16, 8, 0].every(s => Math.abs(((px >> s) & 255) - ((q >> s) & 255)) <= 3)
    }
    function hex(px) {
        return px < 0 ? "none" : "#" + px.toString(16).padStart(6, "0")
    }

    // ASOBIA_SMOKE_SHOT=<file.png>: also save what the window shows (rendered offscreen),
    // with `suffix` added before ".png".
    function shot(suffix) {
        const path = backend.env("ASOBIA_SMOKE_SHOT")
        if (path !== "")
            shell.contentItem.grabToImage(r => r.saveToFile(path.replace(/\.png$/, suffix + ".png")))
    }

    function finish() {
        backend.log("smoke " + (failures === 0 ? "ok" : "failed") + " (" + (fake || "normal") + "): "
                    + passes + " passed, " + failures + " failed")
        Qt.exit(failures === 0 ? 0 : 1)
    }

    // Nothing may hang: the whole walk has a deadline.
    Timer {
        interval: 60000
        running: true
        onTriggered: {
            smoke.check("finished within 60 s (stuck at step " + smoke.step + ")", false)
            smoke.finish()
        }
    }

    Component.onCompleted: {
        if (fake === "slow") {
            // Chosen before the library arrives: must still apply when it does.
            shell.chipInstalled = true
            shell.applyFilter()
            loadingCheck.start()
        }
    }
    Timer {
        id: loadingCheck
        interval: 500
        onTriggered: smoke.check("loading indicator while the library is on its way",
                                 smoke.backend.status === "connecting" && smoke.page.loadingShown)
    }

    Connections {
        target: smoke.backend
        function onLoaded() {
            const b = smoke.backend
            if (smoke.fake === "fail" && !smoke.retried) {
                smoke.check("failure reported: status " + b.status, b.status === "failed")
                smoke.check("failure shown on the page with Try again", smoke.page.failureShown)
                smoke.check("failure told in words, not as a key",
                            Format.errorKind(b.errorKind) !== b.errorKind && Format.errorKind(b.errorKind) !== "")
                smoke.shot("-failed")
                smoke.retried = true
                retry.start() // then what Try again does
                return
            }
            smoke.check("backend answered: status " + b.status, b.status === "ready")
            smoke.check("server is the fake daemon", b.serverName === "asobia-fake-daemon")
            smoke.check("library has games: " + b.total, b.total > 0)
            smoke.check("start game known", b.startId !== "")
            if (smoke.fake === "slow") {
                smoke.check("filter chosen while loading applies: " + b.count + " of " + b.total,
                            smoke.shell.chipInstalled && b.count > 0 && b.count < b.total)
                smoke.shell.resetFilters()
            }
            smoke.check("all games shown", b.count === b.total)
            if (smoke.fake === "hostile")
                smoke.check("duplicate id dropped: " + b.total, b.total === 12)
            if (smoke.fake === "big") {
                const want = parseInt(b.env("ASOBIA_FAKE_GAMES") || "30000")
                smoke.check("big library complete: " + b.total, b.total === want)
            }
            if (b.env("ASOBIA_BENCH") === "resize")
                resizeBench.begin()
            else
                walk.start()
        }
    }

    // The fail scenario tries again a tick later, so the failure page gets drawn first.
    Timer {
        id: retry
        interval: 400
        onTriggered: smoke.backend.load()
    }

    // Then a few steps, one per tick, so the grid and the springs get frames in between.
    Timer {
        id: walk
        interval: 400
        repeat: true
        onTriggered: {
            const grid = smoke.shell.grid
            const b = smoke.backend
            smoke.step += 1
            switch (smoke.step) {
            case 1: {
                smoke.check("fonts loaded", Theme.fontsReady)
                //% "Library"
                smoke.check("translations loaded", qsTrId("library.title") !== "library.title")
                smoke.check("grid has a row per game: " + grid.count, grid.count === b.count)
                const first = grid.itemAtIndex(0)
                smoke.check("first card created", first !== null && first.gameId !== "")
                smoke.check("titles are plain text", first !== null && first.titleItem.textFormat === Text.PlainText)
                smoke.check("window wears the start game's colours", Theme.sourceColor !== "#1e50a2")
                // What the system paints into strips a live resize uncovers (WindowFrame).
                const frame = smoke.shell.windowFrame
                const before = frame.background.toString() // a copy: a colour read is a live reference
                smoke.check("resize background is the window colour", Qt.colorEqual(before, smoke.shell.color))
                Theme.setDark(!Theme.dark, false)
                smoke.check("resize background follows a theme change: " + before + " to " + frame.background,
                            !Qt.colorEqual(frame.background, before) && Qt.colorEqual(frame.background, Theme.surfaceContainer))
                Theme.setDark(!Theme.dark, false)
                const covers = []
                for (let k = 0; k < grid.count; k++) {
                    const c = grid.itemAtIndex(k)
                    if (c && c.cover === "" && c.coverArt)
                        covers.push(c.coverArt)
                }
                smoke.check("generated covers know the width of their title's last line",
                            covers.length > 0 && covers.every(a => a.lastLineWidth > 0))
                if (smoke.fake === "hostile") {
                    const row = b.indexOf("local-hostile-markup")
                    const card = row >= 0 ? grid.itemAtIndex(row) : null
                    smoke.check("markup in a title is shown as text",
                                card !== null && card.titleItem.text.indexOf("<img") === 0
                                && card.titleItem.textFormat === Text.PlainText)
                }
                smoke.shot("")
                // Keyboard: an arrow moves the current card and turns on keyboard mode.
                grid.forceActiveFocus()
                Theme.keyboard = false
                b.smokeKey(Qt.Key_Right, 0)
                break
            }
            case 2:
                smoke.check("arrow key: keyboard mode and next card", Theme.keyboard && grid.currentIndex === 1
                            && grid.currentItem !== null && grid.currentItem.keyboardCurrent)
                b.smokeKey(Qt.Key_End, 0)
                break
            case 3:
                smoke.check("End goes to the last card", grid.currentIndex === grid.count - 1)
                b.smokeKey(Qt.Key_Home, 0)
                break
            case 4:
                smoke.check("Home goes to the first card", grid.currentIndex === 0)
                Theme.keyboard = false
                b.smokeKey(Qt.Key_Tab, 0)
                break
            case 5:
                smoke.check("Tab turns on keyboard mode (focus rings)", Theme.keyboard)
                grid.forceActiveFocus()
                smoke.shell.chipInstalled = true
                smoke.shell.applyFilter()
                break
            case 6:
                smoke.check("installed filter hides games: " + b.count, b.count > 0 && b.count < b.total)
                smoke.shell.resetFilters()
                break
            case 7:
                smoke.check("reset shows all games again", b.count === b.total)
                smoke.shell.openDetail(grid.itemAtIndex(0))
                break
            case 8:
                smoke.check("game page opened", smoke.shell.detailOpen && smoke.shell.selected !== null)
                break
            case 9:
                if (smoke.shell.windowFrame.custom) {
                    // The game page's header drags the window too, except its back button.
                    const top = smoke.page.mapToItem(null, 0, 0)
                    smoke.check("hit test: game page header drags the window",
                                smoke.shell.windowFrame.hitAt(top.x + smoke.page.width / 2, top.y + 40) === "caption")
                    smoke.check("hit test: game page back button is the app's",
                                smoke.shell.windowFrame.hitAt(top.x + 44, top.y + 44) === "client")
                }
                smoke.shot("-game")
                smoke.shell.closeDetail()
                break
            case 10: {
                smoke.check("game page closed", !smoke.shell.detailOpen)
                // The window's own title bar buttons (WindowFrame, parts/WindowControls.qml).
                const frame = smoke.shell.windowFrame
                const controls = smoke.shell.windowControls
                if (!frame.custom) {
                    // The system frame stays on this platform: nothing of ours to check.
                    walk.stop()
                    pointer.start()
                    break
                }
                const buttons = [controls.minimizeButton, controls.maximizeButton, controls.closeButton]
                smoke.check("window buttons shown", controls.visible && buttons.every(btn => btn.visible && btn.width > 0))
                const names = buttons.map(btn => btn.Accessible.name)
                smoke.check("window buttons have names: " + names.join(" | "),
                            names.every(n => n !== "" && n.indexOf("window.") !== 0)
                            && new Set(names).size === 3)
                smoke.check("window buttons take the keyboard focus", buttons.every(btn => btn.activeFocusOnTab))
                smoke.check("hit test: maximise button", smoke.hitOver(controls.maximizeButton) === "maximize")
                smoke.check("hit test: close button is the app's", smoke.hitOver(controls.closeButton) === "client")
                smoke.check("hit test: search bar is the app's", smoke.hitOver(smoke.page.search) === "client")
                const searchStart = smoke.page.search.mapToItem(null, 6, smoke.page.search.height / 2)
                smoke.check("hit test: search bar edge is the app's",
                            frame.hitAt(searchStart.x, searchStart.y) === "client")
                const pane = smoke.page.mapToItem(null, 0, 0)
                smoke.check("hit test: strip above the pane drags the window",
                            frame.hitAt(pane.x + smoke.page.width / 2, pane.y / 2) === "caption")
                const searchEnd = smoke.page.search.mapToItem(null, smoke.page.search.width, 0).x
                const gapX = (searchEnd + smoke.page.mapToItem(null, smoke.page.width / 2, 0).x) / 2
                smoke.check("hit test: empty top bar drags the window",
                            frame.hitAt(gapX, pane.y + Theme.topBarHeight / 2) === "caption")
                smoke.check("hit test: the grid is the app's", smoke.hitOver(smoke.shell.grid) === "client")
                // The navigation rail drags the window by its empty parts; its buttons stay ours.
                const rail = smoke.shell.navRail
                const onRail = (x, y) => { const p = rail.mapToItem(null, x, y); return frame.hitAt(p.x, p.y) }
                const railMiddle = rail.width / 2
                smoke.check("hit test: the rail's empty space drags the window",
                            onRail(railMiddle, 210) === "caption" && onRail(railMiddle, (500 + rail.height - 124) / 2) === "caption"
                            && onRail(railMiddle, 6) === "caption")
                smoke.check("hit test: the rail's brand mark drags the window", onRail(48, 40) === "caption")
                // [name, y of its middle] in the collapsed rail (kit/qml/NavRail.qml).
                const railButtons = [["menu", 100], ["continue", 164], ["first destination", 260],
                                     ["second destination", 328], ["theme", rail.height - 100],
                                     ["settings", rail.height - 44]]
                const lost = railButtons.filter(b => onRail(48, b[1]) !== "client").map(b => b[0])
                smoke.check("hit test: the rail's buttons stay the app's" + (lost.length ? " (not: " + lost.join(", ") + ")" : ""),
                            lost.length === 0)
                smoke.shot("-chrome")
                smoke.pointAt(controls.minimizeButton)
                break
            }
            case 11: {
                const controls = smoke.shell.windowControls
                const btn = controls.minimizeButton
                smoke.check("minimise: hover morphs the circle",
                            btn.hovered && btn.morphTarget === (Theme.reducedMotion ? 0 : 1))
                smoke.shot("-hover-minimize")
                smoke.pointAt(controls.maximizeButton)
                break
            }
            case 12: {
                const controls = smoke.shell.windowControls
                const btn = controls.maximizeButton
                smoke.check("maximise: hover morphs the circle",
                            btn.hovered && btn.morphTarget === (Theme.reducedMotion ? 0 : 1)
                            && !controls.minimizeButton.hovered)
                smoke.shot("-hover-maximize")
                smoke.pointAt(controls.closeButton)
                break
            }
            case 13: {
                const controls = smoke.shell.windowControls
                const btn = controls.closeButton
                smoke.check("close: hover morphs and turns to the error colour",
                            btn.hovered && btn.morphTarget === (Theme.reducedMotion ? 0 : 1)
                            && Qt.colorEqual(btn.hotContainer, Theme.error))
                // The screenshot is taken at the next frame: maximise only on the next step.
                smoke.shot("-hover-close")
                break
            }
            case 14: {
                const controls = smoke.shell.windowControls
                const btn = controls.closeButton
                smoke.pointAt(smoke.shell.grid)
                smoke.check("pointer away: no window button hot", !btn.hovered && btn.morphTarget === 0)
                controls.toggleMaximized()
                break
            }
            case 15: {
                const controls = smoke.shell.windowControls
                smoke.check("maximise: window maximised, the button shows restore",
                            smoke.shell.visibility === Window.Maximized && controls.maximizeButton.kind === "restore")
                controls.toggleMaximized()
                break
            }
            case 16: {
                const controls = smoke.shell.windowControls
                smoke.check("restore: window back to normal",
                            smoke.shell.visibility !== Window.Maximized && controls.maximizeButton.kind === "maximize")
                walk.stop()
                pointer.start()
                break
            }
            }
        }
    }

    // ---- ASOBIA_BENCH=resize: a scripted window drag instead of the walk
    //
    // The window width follows a drag, 6 px per frame (about 360 px a second at 60 Hz): 1600
    // to 1100, to 1900, to 1500, then a second at rest. Every frame logs "bench frame" with
    // the time since the last frame, the width, the card width and the column count, so runs
    // of different builds can be compared frame by frame. Run with
    // QT_LOGGING_RULES=qt.scenegraph.time.renderloop=true to get Qt's polish, sync and render
    // times of the same frames.
    FrameAnimation {
        id: resizeBench
        property var legs: [[1600, 1100], [1100, 1900], [1900, 1500]]
        property int leg: 0
        property real w: 0
        property int frames: 0
        property real last: 0
        property int rest: 0
        running: false

        function begin() {
            smoke.shell.width = legs[0][0]
            w = legs[0][0]
            last = Date.now()
            smoke.backend.log("bench start")
            start()
        }
        onTriggered: {
            const now = Date.now()
            const grid = smoke.shell.grid
            const c = grid.itemAtIndex(0)
            smoke.backend.log("bench frame " + frames + " dt " + (now - last) + " w " + Math.round(smoke.shell.width)
                              + " card " + (c ? c.cardWidth.toFixed(1) : "-") + " cols " + grid.columns)
            last = now
            frames += 1
            if (leg >= legs.length) {
                rest += 1
                if (rest > 60) {
                    stop()
                    smoke.backend.log("bench end")
                    Qt.exit(0)
                }
                return
            }
            const to = legs[leg][1]
            const dir = to > w ? 1 : -1
            w = dir > 0 ? Math.min(to, w + 6) : Math.max(to, w - 6)
            smoke.shell.width = w
            if (w === to)
                leg += 1
        }
    }

    // ---- the mouse over a card and its play button
    //
    // A synthetic mouse (Backend.smokePointer) walks over the third card. Every frame the
    // check notes whether the card is lit (`active`) and its play button hovered (`hot`); a
    // phase passes when it ends in the expected state and neither flipped more often than the
    // phase allows. This is what caught the blinking play button: the button under the pointer
    // took the hover away from the card, the card went dark, the button shrank away from under
    // the pointer, the card lit up again, and round again every quarter of a second.
    Item {
        id: pointer

        property var card: null
        property var steps: []
        property string phase: ""
        property int flipsActive: 0
        property int flipsHot: 0
        property var last: null
        // A glide moves the pointer once per frame from `from` to `to`.
        property point from
        property point to
        property int glideFrames: 0
        property int glideAt: 0

        function at(item, x, y) { return item.mapToItem(null, x, y) }
        // A point of the play button's resting 48 x 48 box, `dx`, `dy` from its top left.
        function button(dx, dy) { const q = card.quickItem; return at(q.parent, q.x + dx, q.y + dy) }
        function cover() { const c = card.coverItem; return at(c, c.width / 2, c.height / 3) }
        function away() { return at(card, card.width / 2, -12) }
        function send(kind, p) { smoke.backend.smokePointer(kind, p.x, p.y) }
        function moveTo(p) { send(0, p) }
        function click(p) { send(1, p); send(2, p) }
        function glide(a, b, frames) { from = a; to = b; glideFrames = frames; glideAt = 0 }
        function watch(name) { phase = name; flipsActive = 0; flipsHot = 0; last = null }
        // Ends the phase: the card must be `lit` and the button `hot` (or not), after at most
        // `maxActive` and `maxHot` flips on the way.
        function expect(lit, hot, maxActive, maxHot) {
            smoke.check("mouse " + phase + ": card " + (lit ? "lit" : "dark") + ", play button "
                        + (hot ? "hovered" : "not hovered") + " (flips: card " + flipsActive + ", button " + flipsHot + ")",
                        card.active === lit && card.quickItem.hot === hot && flipsActive <= maxActive && flipsHot <= maxHot)
            phase = ""
        }

        function start() {
            const shell = smoke.shell
            Theme.keyboard = false // as a real mouse move does
            // In the normal fake library the third card shows a played time ("61 h played").
            card = shell.grid.itemAtIndex(2)
            shell.pointerTest = true
            steps = [
                () => watch("away from the card"), () => moveTo(away()), 700, () => expect(false, false, 1, 0),
                () => watch("on the cover"), () => moveTo(cover()), 800, () => expect(true, false, 1, 0),
                () => smoke.shot("-hover"),
                () => watch("gliding from the cover onto the play button"), () => glide(cover(), button(24, 24), 30), 1300,
                () => expect(true, true, 0, 1),
                () => smoke.shot("-hover-play"),
                () => watch("at the play button's right edge"), () => moveTo(button(46, 24)), 500, () => expect(true, true, 0, 0),
                () => watch("at the play button's top edge"), () => moveTo(button(24, 2)), 500, () => expect(true, true, 0, 0),
                () => watch("just right of the play button"), () => moveTo(button(50, 24)), 500, () => expect(true, false, 0, 1),
                () => watch("in the corner of the play button's box, off its circle"), () => moveTo(button(3, 3)), 500,
                () => expect(true, false, 0, 0),
                () => watch("away from the card again"), () => moveTo(away()), 900, () => expect(false, false, 1, 1),
                () => watch("from outside straight onto the play button"), () => moveTo(button(24, 24)), 1000,
                () => expect(true, true, 1, 1),
                () => watch("away from the card once more"), () => moveTo(away()), 900, () => expect(false, false, 1, 1),
                () => watch("from outside straight onto the play button's edge"), () => moveTo(button(45, 24)), 1000,
                () => expect(true, true, 1, 1),
                () => click(button(24, 24)), 400,
                () => smoke.check("a click on the play button plays, and does not open the page",
                                  !shell.detailOpen && shell.snackbar.shown && shell.snackbar.message.indexOf(card.name) >= 0),
                () => click(cover()), 500,
                () => smoke.check("a click on the cover opens the game page", shell.detailOpen),
                () => shell.closeDetail(), 500,
                () => { shell.pointerTest = false; extra.start() }
            ]
            next()
        }
        function next() {
            while (steps.length > 0) {
                const s = steps.shift()
                if (typeof s === "number") {
                    pause.interval = s
                    pause.restart()
                    return
                }
                s()
            }
        }
        Timer {
            id: pause
            onTriggered: pointer.next()
        }
        FrameAnimation {
            running: pointer.card !== null
            onTriggered: {
                const p = pointer
                if (p.glideAt < p.glideFrames) {
                    p.glideAt += 1
                    const t = p.glideAt / p.glideFrames
                    p.moveTo(Qt.point(p.from.x + (p.to.x - p.from.x) * t, p.from.y + (p.to.y - p.from.y) * t))
                }
                if (p.phase === "")
                    return
                const now = { active: p.card.active, hot: p.card.quickItem.hot }
                if (p.last !== null) {
                    p.flipsActive += now.active !== p.last.active ? 1 : 0
                    p.flipsHot += now.hot !== p.last.hot ? 1 : 0
                }
                p.last = now
            }
        }
    }

    // ---- scrolling, the game page's flight there and back, a live resize
    //
    // Runs after the mouse walk. Steps are functions and pauses (ms), as in `pointer`; a
    // function that returns "wait" holds the walk until a frame watcher below calls next().
    Item {
        id: extra

        property var steps: []
        property var card: null
        property var under: null
        property int titled: -1
        property real h0: 0

        function start() {
            const shell = smoke.shell
            const page = smoke.page
            const grid = shell.grid
            const detail = shell.gamePage
            // The pointer leaves the grid, so no card is lit meanwhile.
            smoke.backend.smokePointer(0, 40, shell.height - 140)
            steps = [
                () => {
                    page.scrollToTop()
                    const header = grid.headerItem.mapToItem(page, 0, 0).y
                    smoke.check("the grid fills the page, its top starts below the top bar (header at "
                                + Math.round(header) + " px)",
                                grid.y === 0 && grid.topMargin === Theme.topBarHeight
                                && Math.abs(header - Theme.topBarHeight) < 0.5)
                },
                // Scrolled: the cards go on under the top bar, which floats over them. A short
                // window, so even the small library scrolls far enough.
                () => { h0 = shell.height; shell.height = shell.minimumHeight }, 400,
                () => {
                    // A card of the first row between the search bar and the buttons, with the
                    // middle of its cover scrolled up to the middle of the top bar.
                    const from = page.search.mapToItem(page, page.search.width, 0).x + 30
                    const to = page.barButtons.mapToItem(page, 0, 0).x - 30
                    under = null
                    for (let i = 0; i < grid.columns && under === null; i++) {
                        const c = grid.itemAtIndex(i)
                        const x = c ? c.mapToItem(page, c.width / 2, 0).x : -1
                        if (x > from && x < to)
                            under = c
                    }
                    if (under !== null)
                        grid.contentY += under.coverItem.mapToItem(page, 0, under.coverHeight / 2).y - Theme.topBarHeight / 2
                },
                600,
                () => {
                    const frame = shell.windowFrame
                    smoke.check("scrolled: a card found between the search bar and the buttons", under !== null)
                    if (under === null)
                        return
                    const p = under.coverItem.mapToItem(null, under.cardWidth / 2, under.coverHeight / 2)
                    const top = page.mapToItem(null, 0, 0).y
                    smoke.check("scrolled: the card's cover is under the top bar ("
                                + Math.round(p.y - top) + " px from the pane's top)", Math.abs(p.y - top - Theme.topBarHeight / 2) < 2)
                    const px = smoke.backend.smokePixel(p.x, p.y)
                    smoke.check("scrolled: the cover shows under the top bar, no band or clip (pixel " + smoke.hex(px)
                                + ", pane " + Theme.surface + ")", px >= 0 && !smoke.near(px, Theme.surface))
                    const s = page.search.mapToItem(null, page.search.width * 0.6, page.search.height / 2)
                    const spx = smoke.backend.smokePixel(s.x, s.y)
                    smoke.check("scrolled: the search bar stays opaque over the cards (pixel " + smoke.hex(spx) + ")",
                                smoke.near(spx, Theme.surfaceContainerHigh))
                    smoke.check("scrolled: the top bar's pills stand out (shadow, the buttons' pill)", page.underBar)
                    if (frame.custom)
                        smoke.check("hit test: the top bar over a card still drags the window", frame.hitAt(p.x, p.y) === "caption")
                    smoke.shot("-scrolled")
                    // The pointer on the part of the card under the bar: the card stays dark.
                    shell.pointerTest = true
                    smoke.backend.smokePointer(0, p.x, p.y)
                },
                500,
                () => {
                    if (under !== null)
                        smoke.check("a card under the top bar does not light up through it", !under.active)
                    smoke.backend.smokePointer(0, 40, shell.height - 140)
                    shell.pointerTest = false
                    grid.contentY = page.scrollTop
                    shell.height = h0
                },
                400,
                // A generated cover whose title runs into the play button's corner: lit, the
                // title moves up out of the button's way.
                () => {
                    titled = -1
                    for (let k = 0; k < grid.count && titled < 0; k++) {
                        const c = grid.itemAtIndex(k)
                        if (c && c.cover === "" && c.coverArt && c.coverArt.titleUnderButton)
                            titled = k
                    }
                    if (titled < 0)
                        return
                    Theme.keyboard = true
                    grid.forceActiveFocus()
                    grid.currentIndex = titled
                },
                900,
                () => {
                    if (titled < 0) {
                        smoke.backend.log("no generated cover's title reaches the play button at this card width")
                        return
                    }
                    const c = grid.itemAtIndex(titled)
                    const t = c.coverArt.titleItem
                    const gap = c.quickItem.y - t.mapToItem(c.coverItem, 0, t.height).y
                    smoke.check("a lit card's generated title keeps clear of the play button (" + gap.toFixed(1)
                                + " px above it)", c.active && gap >= -0.5)
                    smoke.shot("-lit-title")
                    Theme.keyboard = false
                    grid.currentIndex = 0
                },
                400,
                // The flight to the game page and back: at every frame either the flying cover or
                // the card is on screen, and the card is back on the frame the cover lands.
                () => {
                    card = grid.itemAtIndex(1)
                    flight.watch(card, "opening")
                    shell.openDetail(card)
                },
                80, () => smoke.shot("-opening-1"),
                80,
                () => {
                    smoke.shot("-opening-2")
                    smoke.check("opening: the scrim ends in the colour under it (no edge at the hero's bottom)",
                                Qt.colorEqual(detail.scrimEnd, detail.containerColor))
                },
                80, () => smoke.shot("-opening-3"),
                120, () => smoke.shot("-opening-4"),
                160, () => smoke.shot("-opening-5"),
                1300,
                () => {
                    flight.stop()
                    smoke.check("opening: the card or its flying cover on screen at every frame (gaps: "
                                + flight.gaps + " of " + flight.frames + ")", flight.gaps === 0)
                    flight.watch(card, "closing")
                    shell.closeDetail()
                    flight.target = detail.coverRect
                    return "wait" // flight calls next() once the page has closed
                },
                () => {
                    smoke.check("closing: the card or its flying cover on screen at every frame (gaps: "
                                + flight.gaps + " of " + flight.frames + ")", flight.gaps === 0)
                    smoke.check("closing: the card is back on the frame the cover lands ("
                                + flight.lateFrames + " frames late)", flight.lateFrames === 0)
                    smoke.backend.log("closing: card back " + flight.backMs + " ms after Back")
                    const now = card.coverItem.mapToItem(detail, 0, 0)
                    smoke.check("closing: the cover lands on the card's slot (off by "
                                + Math.round(Math.hypot(now.x - flight.target.x, now.y - flight.target.y)) + " px)",
                                Math.hypot(now.x - flight.target.x, now.y - flight.target.y) < 1)
                },
                300,
                // A card scrolled away while the page was open: the cover shrinks to the middle
                // and fades instead of landing on nothing.
                () => {
                    if (grid.count < 60)
                        return
                    card = grid.itemAtIndex(0)
                    shell.openDetail(card)
                },
                1300,
                () => {
                    if (grid.count < 60)
                        return
                    grid.contentY = page.scrollTop + 3 * grid.height
                    flight.watch(null, "closing off-screen")
                    shell.closeDetail()
                    return "wait"
                },
                () => {
                    if (grid.count < 60)
                        return
                    smoke.check("closing to a card scrolled away: the cover fades out (last opacity "
                                + flight.lastOpacity.toFixed(2) + ")", flight.lastOpacity < 0.2)
                    grid.contentY = page.scrollTop
                },
                400,
                // A live resize, one step per frame: the grid follows in layout steps, at most
                // one per Theme.layoutStep, the cards glide and scale into each on springs, and
                // at rest the layout fits the width.
                () => { resize.begin(); return "wait" },
                600,
                () => {
                    const c = grid.itemAtIndex(0)
                    const want = page.layoutFor(page.width, page.side)
                    const allowed = Math.ceil(resize.elapsed / Theme.layoutStep) + 1
                    smoke.backend.log("resize: " + resize.frames + " frames in " + resize.elapsed + " ms, frame time mean "
                                      + resize.mean().toFixed(1) + " ms, max " + resize.max() + " ms")
                    smoke.check("live resize: the grid follows in steps (" + resize.steps + " in "
                                + resize.elapsed + " ms, at most " + allowed + ")", resize.steps >= 2 && resize.steps <= allowed)
                    smoke.check("live resize: card widths are whole steps of " + page.cardWidthStep + " px", !resize.offStep)
                    smoke.check("live resize: cards glide and scale on springs (largest scale "
                                + resize.maxScaleOff.toFixed(3) + " off, largest offset " + Math.round(resize.maxShift) + " px)",
                                resize.maxScaleOff > 0.005 && resize.maxShift > 1)
                    smoke.check("live resize: at rest the layout fits the width (" + grid.columns + " x " + grid.cardW + " px)",
                                c !== null && grid.columns === want.columns && grid.cardW === want.cardW
                                && c.cardWidth === grid.cardW && Math.abs(c.shownScale - 1) < 0.002 && Math.abs(c.body.x) < 0.5)
                    smoke.check("live resize: the row fits between the side margins",
                                grid.columns * grid.cardW + (grid.columns - 1) * Theme.gridGap <= page.width - 2 * page.side + 0.5)
                    shell.width = resize.w0
                },
                600,
                () => smoke.finish()
            ]
            next()
        }
        function next() {
            while (steps.length > 0) {
                const s = steps.shift()
                if (typeof s === "number") {
                    extraPause.interval = s
                    extraPause.restart()
                    return
                }
                if (s() === "wait")
                    return
            }
        }
        Timer {
            id: extraPause
            onTriggered: extra.next()
        }

        // Frame by frame during a flight of the game page: is the card or the flying cover on
        // screen? When closing, it continues the walk once the page has closed.
        FrameAnimation {
            id: flight
            property var card: null
            property string phase: ""
            property int frames: 0
            property int gaps: 0
            property int lateFrames: 0
            property real lastOpacity: 1
            property real started: 0
            property real backMs: -1
            property rect target
            property bool flyerWasShown: false
            running: false

            function watch(c, name) {
                card = c
                phase = name
                frames = 0
                gaps = 0
                lateFrames = 0
                lastOpacity = 1
                backMs = -1
                flyerWasShown = false
                started = Date.now()
                start()
            }
            onTriggered: {
                const detail = smoke.shell.gamePage
                frames += 1
                const flyer = detail.flyerShown
                if (flyer)
                    lastOpacity = detail.flyerOpacity
                const cardShown = card !== null && card.body.visible && card.body.opacity > 0.99
                if (card !== null && !flyer && !cardShown)
                    gaps += 1
                if (flyer)
                    flyerWasShown = true
                if (phase.indexOf("closing") === 0 && !smoke.shell.detailOpen && smoke.shell.flyingId === "") {
                    // Closed. If the flyer went away on an earlier frame than the card came
                    // back, those frames were counted as gaps; count the delay too.
                    if (card !== null && !cardShown)
                        lateFrames += 1
                    backMs = Date.now() - started
                    stop()
                    extra.next()
                    return
                }
                if (frames > 600) {
                    smoke.check(phase + ": finished within 600 frames", false)
                    stop()
                    extra.next()
                }
            }
        }

        // The live resize: 80 frames, 8 px narrower each. Counts the grid's layout steps and
        // notes, over the first 30 cards, whether a card width was off the step and how far the
        // cards were scaled and moved by their springs.
        FrameAnimation {
            id: resize
            property real w0: 0
            property int frames: 0
            property var times: []
            property real last: 0
            property real began: 0
            property real elapsed: 0
            property int steps: 0
            property var lastLayout: null
            property bool offStep: false
            property real maxScaleOff: 0
            property real maxShift: 0
            running: false

            function begin() {
                w0 = smoke.shell.width
                frames = 0
                times = []
                steps = 0
                lastLayout = smoke.page.layout
                offStep = false
                maxScaleOff = 0
                maxShift = 0
                last = Date.now()
                began = last
                start()
            }
            function mean() { return times.length ? times.reduce((a, b) => a + b, 0) / times.length : 0 }
            function max() { return times.length ? Math.max.apply(null, times) : 0 }
            onTriggered: {
                const now = Date.now()
                if (frames > 0)
                    times.push(now - last)
                last = now
                if (smoke.page.layout !== lastLayout) {
                    steps += 1
                    lastLayout = smoke.page.layout
                }
                const grid = smoke.shell.grid
                for (let i = 0; i < Math.min(30, grid.count); i++) {
                    const c = grid.itemAtIndex(i)
                    if (!c)
                        continue
                    if (c.cardWidth % smoke.page.cardWidthStep !== 0)
                        offStep = true
                    maxScaleOff = Math.max(maxScaleOff, Math.abs(c.shownScale - 1))
                    maxShift = Math.max(maxShift, Math.hypot(c.body.x, c.body.y))
                }
                if (frames % 8 === 0)
                    smoke.shot("-resize-" + String(frames).padStart(2, "0"))
                if (frames >= 80) {
                    elapsed = now - began
                    stop()
                    extra.next()
                    return
                }
                frames += 1
                smoke.shell.width = w0 - 8 * frames
            }
        }
    }
}
