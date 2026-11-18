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
                () => { shell.pointerTest = false; smoke.finish() }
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
}
