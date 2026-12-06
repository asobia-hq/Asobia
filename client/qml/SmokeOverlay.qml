import QtQuick
import Asobia.Kit
import Asobia.App

// The smoke test's walk through the settings as a sheet over the screen and the rail's
// destinations around an open game page (Main.qml), run by Smoke.qml before the settings
// walk; `begin(done)` holds the walk and calls `done` at the end. The ordinary library only.
//
// Checks: the settings over the library leave the grid where it was scrolled and give the
// focus back to the card; over an open game page they leave the page open, on its tab and
// scroll, with no flight, and give the focus back to Play; Esc closes a dialog of the
// settings first, then the settings, and only then the page; Saves from an open game page
// keeps the page (no flight into its card, it takes no click and no Tab while hidden, and the
// window rests), Esc on Saves leaves it; the settings over Saves leave it as it was; Library
// brings the same page back (tab, scroll, no flight, the focus on it), and Library again goes
// back to the grid with the flight; with less motion the sheet does not slide; at 960x600
// the sheet takes the whole pane, at 2560x1440 it stands beside the page with a scrim, Tab
// stays on the sheet and the rail, and a click on the scrim closes it.
//
// ASOBIA_PROBE=overlay instead of the walk: pictures at the window's size (ASOBIA_WINDOW),
// settled (and one mid-slide), saved as ASOBIA_SMOKE_SHOT with "-overlay-settings-game",
// "-overlay-settings-mid", "-overlay-saves-from-game", "-overlay-settings-saves",
// "-overlay-library-back". With QT_QPA_PLATFORM=offscreen (software renderer, no window
// anywhere) as the layout probe.
Item {
    id: s

    required property var smoke
    readonly property var shell: smoke.shell
    readonly property var backend: smoke.backend
    readonly property var detail: shell.gamePage
    readonly property var sheetLayer: shell.settingsSheet
    readonly property var rail: shell.navRail
    property var steps: []
    property var done: null
    readonly property string gameId: "steam-900001"
    // What stood before a step, to compare after it.
    property real topBefore: 0
    property real scrollBefore: 0
    property real savesScrollBefore: 0
    property Item focusBefore: null
    property string flyingBefore: ""
    property int widthBefore: 0
    property int heightBefore: 0
    // The game page's lowest progress since `watching` turned on (a flight shows as < 1).
    property bool watching: false
    property real lowestP: 1
    property int frames: 0
    Connections {
        target: s.shell
        function onFrameSwapped() {
            s.frames += 1
            if (s.watching)
                s.lowestP = Math.min(s.lowestP, s.detail.p)
        }
    }
    function watch() {
        lowestP = detail.p
        watching = true
    }

    // ---- helpers
    function click(item, dx, dy) {
        const p = item.mapToItem(null, dx === undefined ? item.width / 2 : dx, dy === undefined ? item.height / 2 : dy)
        backend.smokePointer(0, p.x, p.y)
        backend.smokePointer(1, p.x, p.y)
        backend.smokePointer(2, p.x, p.y)
    }
    function railButton(name) {
        const part = rail.shownParts().find(p => p.name === name)
        return part ? part.item : null
    }
    function within(item, ancestor) {
        for (let p = item; p; p = p.parent)
            if (p === ancestor)
                return true
        return false
    }
    function open(id) {
        smoke.page.scrollToTop()
        const card = shell.cardOf(id)
        smoke.check("overlay: the card of " + id + " is on screen", card !== null)
        if (card)
            shell.openDetail(card)
        return waitUntil(() => detail.settledOpen && detail.stage >= 3 && detail.tabsLoader.status === Loader.Ready, 6000)
    }
    // The game page scrolled part of the way down (what it can), its tab and scroll kept.
    function scrollPage() {
        const end = Math.max(0, detail.scroller.contentHeight - detail.scroller.height)
        detail.scroller.contentY = Math.min(end, 260)
        scrollBefore = detail.scroller.contentY
    }
    // Where the sheet stands at rest: its right edge on the pane's.
    function sheetAtRest() {
        return Math.abs(sheetLayer.sheet.x + sheetLayer.sheet.width - sheetLayer.width) < 0.5
    }
    // The sheet is open and still (a busy machine draws the slide slower).
    function sheetRests() {
        return shell.settingsOpen && !sheetLayer.moving
    }
    // Tab `n` times; false when the focus ever lands where `bad` says.
    function tabsAvoid(n, bad) {
        for (let i = 0; i < n; i++) {
            backend.smokeKey(Qt.Key_Tab, 0)
            if (bad(shell.activeFocusItem)) {
                backend.log("overlay: Tab landed on " + shell.activeFocusItem + " after " + i)
                return false
            }
        }
        return true
    }

    function begin(done) {
        s.done = done
        if (!smoke.ordinary) {
            done()
            return
        }
        smoke.hangGuard.interval = smoke.hangGuard.interval + 60000
        smoke.hangGuard.restart()
        Theme.reducedMotion = false
        widthBefore = shell.width
        heightBefore = shell.height
        steps = [
            // ---- the settings over the library
            () => {
                shell.navRail.current = 0
                smoke.page.scrollToTop()
                const g = shell.grid
                g.contentY = Math.min(g.originY + g.contentHeight - g.height, smoke.page.scrollTop + 300)
                topBefore = g.contentY
                smoke.page.focusCards()
                focusBefore = shell.activeFocusItem
                click(railButton("settings"))
            },
            () => waitUntil(() => s.sheetRests(), 3000),
            () => {
                smoke.check("overlay: the settings come over the library, it stays the destination",
                            shell.settingsOpen && shell.destination === 0 && railButton("settings").selected
                            && rail.destinationItem(0).selected)
                smoke.check("overlay: at " + shell.width + " px the sheet takes the whole pane ("
                            + Math.round(sheetLayer.sheet.width) + " of " + Math.round(sheetLayer.width) + ")",
                            !sheetLayer.beside && Math.abs(sheetLayer.sheet.width - sheetLayer.width) < 0.5 && sheetAtRest())
                smoke.check("overlay: the library under it rests unchanged", shell.grid.contentY === topBefore)
                // The scrim keeps the pane's round corners: the window's colour past them is not
                // darkened (the pane's top left corner, outside its curve).
                const corner = sheetLayer.mapToItem(null, 1, 1)
                const px = backend.smokePixel(corner.x, corner.y)
                smoke.check("overlay: the scrim keeps the pane's round corners (" + smoke.hex(px) + ")",
                            smoke.near(px, Theme.surfaceContainer))
                backend.smokeKey(Qt.Key_Escape, 0)
            },
            600,
            () => {
                smoke.check("overlay: Esc closes the settings, the grid where it was and the focus back on its card",
                            !shell.settingsOpen && !sheetLayer.visible && shell.grid.contentY === topBefore
                            && focusBefore !== null && shell.activeFocusItem === focusBefore)
                smoke.page.scrollToTop()
            },
            300,
            // ---- the settings over an open game page
            () => open(s.gameId),
            () => { detail.tab = "history" },
            800,
            () => {
                scrollPage()
                detail.playButton.forceActiveFocus()
                focusBefore = shell.activeFocusItem
                flyingBefore = shell.flyingId
                watch()
                click(railButton("settings"))
            },
            () => waitUntil(() => s.sheetRests(), 3000),
            () => {
                smoke.check("overlay: the settings come over the game page, the page stays open",
                            shell.settingsOpen && shell.detailOpen && detail.open && shell.selected
                            && shell.selected.gameId === s.gameId && railButton("settings").selected)
                smoke.check("overlay: covered by the whole sheet, the page's trailer rests", detail.covered)
                smoke.check("overlay: the keyboard is on the sheet", within(shell.activeFocusItem, sheetLayer))
                backend.smokeKey(Qt.Key_Escape, 0)
            },
            600,
            () => {
                smoke.check("overlay: Esc closes the settings, the page is as it was (tab " + detail.shownTab + ", scroll "
                            + Math.round(detail.scroller.contentY) + " of " + Math.round(scrollBefore) + ")",
                            !shell.settingsOpen && shell.detailOpen && detail.shownTab === "history"
                            && Math.abs(detail.scroller.contentY - scrollBefore) < 1 && !detail.covered)
                smoke.check("overlay: no flight under the settings (lowest progress " + lowestP.toFixed(3) + ")",
                            lowestP > 0.999 && shell.flyingId === flyingBefore)
                smoke.check("overlay: the focus is back on Play", shell.activeFocusItem === detail.playButton)
                // ---- Esc order: a dialog of the settings, the settings, then the page
                click(railButton("settings"))
            },
            600,
            () => { shell.settingsPage.chooseLanguage() },
            600,
            () => {
                smoke.check("overlay: the language dialog over the settings", shell.languageSheet.open && shell.settingsOpen)
                backend.smokeKey(Qt.Key_Escape, 0)
            },
            500,
            () => {
                smoke.check("overlay: Esc closes the dialog first, the settings and the page stay",
                            !shell.languageSheet.open && shell.settingsOpen && shell.detailOpen)
                backend.smokeKey(Qt.Key_Escape, 0)
            },
            600,
            () => {
                smoke.check("overlay: the next Esc closes the settings, the page stays",
                            !shell.settingsOpen && shell.detailOpen && lowestP > 0.999)
                // ---- Saves from the open game page
                click(rail.destinationItem(1))
            },
            900,
            () => {
                smoke.check("overlay: Saves from a game page: Saves shows, the page stays open on the library",
                            shell.destination === 1 && shell.savesPage.visible && shell.detailOpen && detail.open)
                smoke.check("overlay: no flight into the card (lowest progress " + lowestP.toFixed(3) + ")",
                            lowestP > 0.999 && shell.flyingId === flyingBefore)
                smoke.check("overlay: the hidden page takes no input and draws nothing",
                            !detail.enabled && detail.opacity < 0.01 && detail.covered && !shell.libraryView.visible)
                smoke.check("overlay: the keyboard is not on the hidden page", !within(shell.activeFocusItem, detail))
                smoke.check("overlay: Tab never reaches the hidden page", tabsAvoid(40, item => within(item, detail)))
                // Where the page's back button stands: Saves is in front.
                click(detail.backButton)
            },
            500,
            () => {
                smoke.check("overlay: a click there does not reach the hidden page", shell.detailOpen && shell.destination === 1)
                backend.smokeKey(Qt.Key_Escape, 0)
            },
            400,
            () => {
                smoke.check("overlay: Esc on Saves leaves the hidden page open", shell.detailOpen && shell.destination === 1)
                s.frames = 0
            },
            1500,
            () => {
                smoke.check("overlay: Saves with a page kept renders nothing at rest (" + s.frames + " frames in 1.5 s)",
                            s.frames <= 3)
                // ---- the settings over Saves
                const v = shell.savesPage.view
                savesScrollBefore = v.contentY
                focusBefore = shell.activeFocusItem
                click(railButton("settings"))
            },
            700,
            () => {
                smoke.check("overlay: the settings come over Saves, Saves stays the destination",
                            shell.settingsOpen && shell.destination === 1 && shell.savesPage.active && shell.detailOpen)
                click(railButton("settings"))
            },
            600,
            () => {
                smoke.check("overlay: the settings button again closes them, Saves as it was",
                            !shell.settingsOpen && shell.destination === 1 && shell.savesPage.visible
                            && shell.savesPage.view.contentY === savesScrollBefore
                            && shell.activeFocusItem === focusBefore)
                // ---- back to the library: the same page
                click(rail.destinationItem(0))
            },
            900,
            () => {
                smoke.check("overlay: Library brings the same page back (tab " + detail.shownTab + ", scroll "
                            + Math.round(detail.scroller.contentY) + " of " + Math.round(scrollBefore) + ")",
                            shell.destination === 0 && shell.detailOpen && shell.selected.gameId === s.gameId
                            && detail.shownTab === "history" && Math.abs(detail.scroller.contentY - scrollBefore) < 1
                            && detail.enabled && detail.opacity > 0.99 && !detail.covered)
                smoke.check("overlay: no flight on the way back (lowest progress " + lowestP.toFixed(3) + ")",
                            lowestP > 0.999 && detail.covering)
                smoke.check("overlay: the keyboard is on the page again", within(shell.activeFocusItem, detail))
                // ---- Library again: back to the grid, the page lands in its card
                click(rail.destinationItem(0))
                return waitUntil(() => !shell.detailOpen && !detail.visible, 4000)
            },
            () => {
                smoke.check("overlay: Library again goes back to the grid with the flight (lowest progress "
                            + lowestP.toFixed(3) + ")", !shell.detailOpen && lowestP < 0.5)
                watching = false
                // ---- less motion: no slide
                Theme.reducedMotion = true
                shell.openSettings()
                smoke.check("overlay: with less motion the sheet stands in place from the start", sheetAtRest())
            },
            500,
            () => {
                smoke.check("overlay: with less motion it fades in", shell.settingsOpen && sheetLayer.fade > 0.99 && sheetAtRest())
                shell.closeSettings()
            },
            500,
            () => {
                smoke.check("overlay: with less motion it fades out", !sheetLayer.visible)
                Theme.reducedMotion = false
                // ---- narrow: the whole pane
                shell.width = 960
                shell.height = 600
            },
            500,
            () => open(s.gameId),
            () => { shell.openSettings() },
            () => waitUntil(() => s.sheetRests(), 3000),
            () => {
                smoke.check("overlay: at 960x600 the sheet takes the whole pane ("
                            + Math.round(sheetLayer.sheet.width) + " of " + Math.round(sheetLayer.width) + ")",
                            !sheetLayer.beside && Math.abs(sheetLayer.sheet.width - sheetLayer.width) < 0.5 && sheetAtRest() && sheetLayer.covers)
                smoke.shot("-overlay-narrow")
                shell.closeSettings()
            },
            500,
            () => {
                smoke.check("overlay: narrow, closed: the page still open", shell.detailOpen && detail.settledOpen)
                shell.closeDetail()
                return waitUntil(() => !detail.visible, 4000)
            },
            // ---- wide: a sheet beside the page
            () => {
                shell.width = 2560
                shell.height = 1440
            },
            600,
            () => open(s.gameId),
            () => {
                detail.playButton.forceActiveFocus()
                focusBefore = shell.activeFocusItem
                shell.openSettings()
            },
            () => waitUntil(() => s.sheetRests(), 3000),
            () => {
                smoke.check("overlay: at 2560x1440 the sheet stands beside the page (" + Math.round(sheetLayer.sheet.width)
                            + " of " + Math.round(sheetLayer.width) + ")",
                            sheetLayer.beside && Math.abs(sheetLayer.sheet.width - shell.settingsPage.fullWidth) < 0.5
                            && sheetAtRest() && !sheetLayer.covers && shell.settingsPage.wide)
                smoke.check("overlay: wide, the page under the scrim is still drawn and open",
                            detail.visible && detail.open && !detail.covered)
                smoke.check("overlay: wide, Tab stays on the sheet, the rail and the window buttons",
                            tabsAvoid(60, item => within(item, detail) || within(item, shell.libraryView)))
                smoke.shot("-overlay-wide")
                // A click on the scrim beside the sheet.
                click(sheetLayer, sheetLayer.sheet.x / 2, sheetLayer.height / 2)
            },
            600,
            () => {
                smoke.check("overlay: a click on the scrim closes the settings, the page stays",
                            !shell.settingsOpen && shell.detailOpen && detail.settledOpen)
                smoke.check("overlay: and the focus is back on Play", shell.activeFocusItem === focusBefore)
                shell.closeDetail()
                return waitUntil(() => !detail.visible, 4000)
            },
            () => {
                shell.width = widthBefore
                shell.height = heightBefore
            },
            600,
            () => {
                smoke.page.focusCards()
                s.done()
            }
        ]
        next()
    }

    // ---- ASOBIA_PROBE=overlay: the pictures
    readonly property bool soft: Qt.platform.pluginName === "offscreen"
    // A pause after a picture before the next step changes the screen: on the offscreen
    // platform grabToImage takes the picture at the next frame, after the step that follows it
    // in the same turn (06.12.2026: the settings came out already closing).
    readonly property int afterGrab: 300
    // The mid-slide picture: taken on the first frame the sheet is half in.
    property bool midWanted: false
    function grab(name) {
        const base = backend.env("ASOBIA_SMOKE_SHOT").replace(/\.png$/, "")
        const path = base + name + ".png"
        backend.log("overlay probe: " + name + " at " + shell.width + "x" + shell.height + ", sheet "
                    + Math.round(sheetLayer.sheet.x) + "+" + Math.round(sheetLayer.sheet.width) + " of " + Math.round(sheetLayer.width)
                    + (sheetLayer.beside ? " beside" : " whole pane") + (sheetLayer.covers ? ", covers" : "")
                    + ", game page opacity " + detail.opacity.toFixed(2))
        if (soft)
            shell.contentItem.grabToImage(r => smoke.check("overlay probe: " + name + " saved", r.saveToFile(path)))
        else
            smoke.check("overlay probe: " + name + " saved",
                        backend.smokeGrab(path, 0, 0, shell.width, shell.height, 1))
    }
    Connections {
        target: s.shell
        function onFrameSwapped() {
            if (s.midWanted && s.sheetLayer.shown >= 0.5) {
                s.midWanted = false
                s.grab("-overlay-settings-mid")
            }
        }
    }
    function pictures() {
        Theme.trailersOn = false
        Theme.reducedMotion = false
        steps = [
            800,
            () => open(s.gameId),
            () => { detail.tab = "about" },
            1200,
            () => { midWanted = true; shell.openSettings() },
            600,
            () => waitUntil(() => s.sheetRests(), 5000),
            300,
            () => grab("-overlay-settings-game"),
            s.afterGrab,
            () => shell.closeSettings(),
            900,
            () => shell.navRail.navigate(1),
            () => {
                const sp = shell.savesPage
                return waitUntil(() => sp.loadState === "ready", 5000)
            },
            () => {
                const sp = shell.savesPage
                if (sp.games.length > 0)
                    sp.toggle(sp.games[0].game)
            },
            1500,
            () => grab("-overlay-saves-from-game"),
            s.afterGrab,
            () => shell.openSettings(),
            600,
            () => waitUntil(() => s.sheetRests(), 5000),
            300,
            () => grab("-overlay-settings-saves"),
            s.afterGrab,
            () => shell.closeSettings(),
            900,
            () => shell.navRail.navigate(0),
            1500,
            () => grab("-overlay-library-back"),
            800,
            () => smoke.finish()
        ]
        next()
    }

    // Holds the walk until `condition` holds (checked every 50 ms), at most `ms`.
    function waitUntil(condition, ms) {
        poll.condition = condition
        poll.deadline = Date.now() + ms
        poll.start()
        return "wait"
    }
    Timer {
        id: poll
        property var condition: null
        property real deadline: 0
        interval: 50
        repeat: true
        onTriggered: {
            if (condition() || Date.now() > deadline) {
                stop()
                s.next()
            }
        }
    }
    function next() {
        while (steps.length > 0) {
            const step = steps.shift()
            if (typeof step === "number") {
                pause.interval = step
                pause.restart()
                return
            }
            if (step() === "wait")
                return
        }
    }
    Timer {
        id: pause
        onTriggered: s.next()
    }
}
