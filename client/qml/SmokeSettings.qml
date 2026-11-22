import QtQuick
import Asobia.Kit
import Asobia.App

// The smoke test's walk through the settings page (pages/Settings.qml), run by Smoke.qml at
// the end of its walk; `begin` holds the walk and finishes the test at the end.
//
// It opens the page with a click on the rail's settings button and checks: the page, its
// sections and the rail's lit button; nothing under the page reacts to a click on it; the
// search filters the rows (data-driven), marks the match in the title and says when nothing
// matches; a switch toggles with a click, reaches the daemon and is still set after a reload
// (the backend loads again and reads the daemon's values); the theme applies (light, then back
// to the system's); the window's colour follows the colour source; the language switches live
// and back; the keyboard: the list of sections moves with the arrows and scrolls the page, Tab
// reaches a switch and Space toggles it; the trailer cache: its size, Clear asks first, Esc
// keeps it, Delete clears it; the narrow layout (one column); Esc and the rail leave the page;
// twenty openings leave memory flat and the open page renders nothing while it rests.
//
// Scenarios: `fail` has no settings in the daemon (the defaults, the calm note, a change that
// still applies but is not kept); `hostile` sends values of the wrong types (read as the
// defaults). Screenshots (ASOBIA_SMOKE_SHOT): "-settings", "-settings-search",
// "-settings-light", "-settings-confirm", "-settings-narrow".
Item {
    id: s

    required property var smoke
    readonly property var shell: smoke.shell
    readonly property var backend: smoke.backend
    readonly property var page: shell.settingsPage
    readonly property var prefs: shell.prefs
    readonly property bool daemonSettings: smoke.fake !== "fail"
    property var steps: []
    property real memBefore: 0
    property int frames: 0
    property int savedCount: 0
    property var lastSaved: null
    property bool reloaded: false
    property real startWidth: 0
    property string startLanguage: ""

    Connections {
        target: s.prefs
        function onSaved(key, value) {
            s.savedCount += 1
            s.lastSaved = { key: key, value: value }
        }
    }
    Connections {
        target: s.backend
        function onSettingsLoaded() {
            s.reloaded = true
        }
    }
    Connections {
        target: s.shell
        function onFrameSwapped() {
            s.frames += 1
        }
    }

    // ---- helpers
    function click(item, dx, dy) {
        const p = item.mapToItem(null, dx === undefined ? item.width / 2 : dx, dy === undefined ? item.height / 2 : dy)
        backend.smokePointer(0, p.x, p.y)
        backend.smokePointer(1, p.x, p.y)
        backend.smokePointer(2, p.x, p.y)
    }
    // Every SettingsEntry of the page now, in order.
    function entries() {
        const out = []
        const walk = item => {
            for (let i = 0; i < item.children.length; i++) {
                const c = item.children[i]
                if (c.entry !== undefined && c.row !== undefined && c.kind !== undefined)
                    out.push(c)
                walk(c)
            }
        }
        walk(page.view.contentItem)
        return out
    }
    function entryOf(key) {
        return entries().find(e => e.row.key === key) || null
    }
    function entryOfKind(kind) {
        return entries().find(e => e.kind === kind) || null
    }
    function railButton(name) {
        const part = shell.navRail.shownParts().find(p => p.name === name)
        return part ? part.item : null
    }

    function begin() {
        // A guard of its own: the walk before took what it took on a busy machine.
        smoke.hangGuard.interval = 90000
        smoke.hangGuard.restart()
        startWidth = shell.width
        startLanguage = prefs.language
        steps = [
            // ---- open it from the rail, with a real click
            () => {
                smoke.check("settings: closed at first", !shell.settingsOpen && !page.visible)
                click(railButton("settings"))
            },
            200,
            () => {
                smoke.check("settings: the rail's settings button opens the page and is lit",
                            shell.settingsOpen && page.visible && railButton("settings").selected)
                // A click on the page's empty part while it fades in: nothing under it reacts.
                const lit = shell.activeCard
                click(page, page.width - 24, page.height - 24)
                smoke.check("settings: a click on the page reaches nothing under it",
                            !shell.detailOpen && shell.activeCard === lit && shell.settingsOpen)
            },
            600,
            () => {
                smoke.check("settings: the library is gone under it", !shell.libraryView.visible)
                const sections = page.shown.length
                smoke.check("settings: five sections, " + page.rowCount + " rows, and the list of sections ("
                            + page.nav.sections.length + ")",
                            sections === 5 && page.rowCount >= 18 && (!page.wide || page.nav.sections.length === 5))
                smoke.check("settings: every row is a control with a name or words",
                            entries().every(e => e.title !== "" && (e.toggle ? e.activeFocusOnTab === e.enabled : true)))
                if (daemonSettings) {
                    smoke.check("settings: the daemon's values (" + backend.settingsState + ")",
                                prefs.available && !page.prefs.lastError)
                } else {
                    smoke.check("settings: no daemon values, the defaults and the calm note",
                                !prefs.available && prefs.values["ui.theme"] === "system")
                }
                if (smoke.fake === "hostile")
                    smoke.check("settings: values of the wrong type read as the defaults",
                                prefs.values["ui.theme"] === "system" && Array.isArray(prefs.values["library.hidden_accounts"])
                                && prefs.values["ui.language"] === "system")
                smoke.check("settings: the trailer cache's size is known (" + page.cacheBytes + ")",
                            page.cacheBytes > 0)
                smoke.shot("-settings")
            },
            400,
            // ---- the search
            () => { page.search.typeIntoSearch(qsTrId("settings.cache")) },
            300,
            () => {
                const cache = entryOfKind("cache")
                smoke.check("search: the cache row is found (" + page.rowCount + " rows shown)",
                            cache !== null && page.rowCount >= 1 && page.rowCount < 8)
                smoke.check("search: the match is marked in its title",
                            cache !== null && cache.match !== "" && cache.matchX <= 0)
                smoke.shot("-settings-search")
            },
            400,
            () => {
                page.search.clearSearch()
                page.search.typeIntoSearch("zzqxw")
            },
            300,
            () => {
                smoke.check("search: nothing matches, and it says so", page.nothingFound && page.rowCount === 0)
                page.search.clearSearch()
            },
            300,
            () => {
                smoke.check("search: cleared, every row is back (" + page.rowCount + ")", page.rowCount >= 18)
                // ---- a switch: a click, the daemon, a reload
                const row = entryOf("library.show_not_installed")
                s.savedCount = 0
                const total = backend.total
                smoke.check("switch: games that are not installed are shown at first",
                            row !== null && row.checked && backend.count === total)
                click(row)
            },
            400,
            () => {
                const row = entryOf("library.show_not_installed")
                smoke.check("switch: a click turns it off and the library hides those games ("
                            + backend.count + " of " + backend.total + ")",
                            row !== null && !row.checked && prefs.values["library.show_not_installed"] === false
                            && backend.count < backend.total && row.switchItem.checked === false)
                if (daemonSettings) {
                    smoke.check("switch: the daemon kept it", s.savedCount === 1 && s.lastSaved.key === "library.show_not_installed"
                                && s.lastSaved.value === false)
                    // Show the old value here without telling the daemon, then read the
                    // daemon's again: its value must come back.
                    const next = Object.assign({}, prefs.values)
                    next["library.show_not_installed"] = true
                    prefs.values = next
                    s.reloaded = false
                    backend.reloadSettings()
                    return s.waitUntil(() => s.reloaded, 5000)
                } else {
                    smoke.check("switch: without a daemon it applies but is not kept (" + prefs.lastError + ")",
                                s.savedCount === 0 && prefs.lastError !== "")
                }
            },
            300,
            () => {
                if (daemonSettings) {
                    const kept = JSON.parse(backend.settingsJson)["library.show_not_installed"]
                    smoke.check("switch: still off after a reload (the daemon's value)",
                                s.reloaded && kept === false && prefs.values["library.show_not_installed"] === false
                                && backend.count < backend.total)
                    // A change on its way wins over daemon values that arrive meanwhile (a
                    // Ctrl+T before the first load, say).
                    const before = Object.assign({}, prefs.values)
                    prefs.pending["ui.theme"] = 1
                    prefs.takeDaemonValues(Object.assign({}, before, { "ui.theme": "light" }), false)
                    smoke.check("settings: a late load does not undo a change on its way",
                                prefs.values["ui.theme"] === before["ui.theme"] && Theme.dark)
                    prefs.pending["ui.theme"] = 0
                    prefs.confirmed = JSON.parse(backend.settingsJson)
                }
                prefs.set("library.show_not_installed", true)
            },
            300,
            () => {
                smoke.check("switch: on again, every game back", backend.count === backend.total)
                // ---- the theme, by a click on its choice
                const theme = entryOf("ui.theme")
                smoke.check("theme: system at first, dark here", prefs.values["ui.theme"] === "system" && Theme.dark)
                const light = theme.choiceItem.segmentAt(1)
                click(light)
            },
            700,
            () => {
                smoke.check("theme: Light applies at once", prefs.values["ui.theme"] === "light" && !Theme.dark
                            && Qt.colorEqual(shell.windowFrame.background, Theme.surfaceContainer))
                smoke.shot("-settings-light")
            },
            400,
            () => { prefs.set("ui.theme", "system") },
            700,
            () => {
                smoke.check("theme: back to the system's (dark)", Theme.dark)
                // ---- the colour source
                prefs.set("ui.color_source", "brand")
            },
            500,
            () => {
                const brand = backend.brandScheme().split(",")[0]
                if (smoke.fake === "hostile") {
                    // This daemon refuses the change: it is taken back on screen.
                    smoke.check("colour: a change the daemon refuses is taken back ("
                                + prefs.values["ui.color_source"] + ", " + prefs.lastError + ")",
                                prefs.values["ui.color_source"] === "cover" && prefs.lastError === "settings.not_saved"
                                && Theme.sourceColor !== brand)
                } else {
                    smoke.check("colour: Asobia's own colours (" + Theme.sourceColor + ")", Theme.sourceColor === brand)
                }
                prefs.set("ui.color_source", "cover")
                // Monograms of names that start with more than one code unit.
                const flag = "\ud83c\uddef\ud83c\uddf5", family = "\ud83d\udc69\u200d\ud83d\udc67"
                const letters = [page.firstLetter("kitsune"), page.firstLetter(flag + " jp"),
                                 page.firstLetter(family + " fam"), page.firstLetter("e\u0301mile"),
                                 page.firstLetter("\ud83d\ude00x")]
                smoke.check("monogram: whole letters, flags and emoji (" + letters.map(l => l.length).join(" ") + ")",
                            letters[0] === "K" && letters[1] === flag && letters[2] === family
                            && letters[3] === "E\u0301" && letters[4] === "\ud83d\ude00")
            },
            500,
            () => {
                const brand = backend.brandScheme().split(",")[0]
                smoke.check("colour: the game's colours again", shell.tintId === "" || Theme.sourceColor !== brand)
                // ---- the language, live
                s.titleBefore = qsTrId("nav.settings")
                prefs.set("ui.language", startLanguage === "ru" ? "en" : "ru")
            },
            400,
            () => {
                const now = qsTrId("nav.settings")
                smoke.check("language: switched live (" + s.titleBefore + " to " + now + ")",
                            now !== s.titleBefore && page.nav.sections.length > 0 && now !== "nav.settings")
                prefs.set("ui.language", "system")
            },
            400,
            () => {
                smoke.check("language: back to the start language", qsTrId("nav.settings") === s.titleBefore)
                // ---- the keyboard
                page.view.contentY = 0
                if (page.wide) {
                    page.nav.forceActiveFocus()
                    backend.smokeKey(Qt.Key_Down, 0)
                }
            },
            700,
            () => {
                if (page.wide)
                    smoke.check("keyboard: Down in the list goes to the next section and scrolls there ("
                                + Math.round(page.view.contentY) + " px)",
                                page.current === 1 && page.view.contentY > 40 && Theme.keyboard)
                page.view.contentY = 0
                page.focusStart()
                let found = null
                for (let i = 0; i < 40 && !found; i++) {
                    backend.smokeKey(Qt.Key_Tab, 0)
                    const f = shell.activeFocusItem
                    if (f && f.toggle === true && f.row && f.row.key)
                        found = f
                }
                s.keyRow = found
                smoke.check("keyboard: Tab reaches a switch (" + (found ? found.row.key : "none") + ")", found !== null)
                if (found) {
                    s.keyBefore = found.checked
                    backend.smokeKey(Qt.Key_Space, 0)
                }
            },
            300,
            () => {
                const row = s.keyRow
                smoke.check("keyboard: Space toggles it", row !== null && row.checked !== s.keyBefore)
                if (row)
                    backend.smokeKey(Qt.Key_Space, 0)
            },
            300,
            () => {
                const row = s.keyRow
                smoke.check("keyboard: and back", row !== null && row.checked === s.keyBefore)
                // ---- the trailer cache: Clear asks first
                page.goToSection(2)
            },
            900,
            () => { click(entryOfKind("cache").clearButtonItem) },
            600,
            () => {
                const cache = entryOfKind("cache")
                smoke.check("cache: Clear asks first, inside the row", page.confirmClear && cache.belowShown
                            && cache.keepButtonItem.activeFocus && page.cacheBytes > 0)
                smoke.shot("-settings-confirm")
                backend.smokeKey(Qt.Key_Escape, 0)
            },
            500,
            () => {
                smoke.check("cache: Esc keeps it, the page stays", !page.confirmClear && shell.settingsOpen && page.cacheBytes > 0)
                click(entryOfKind("cache").clearButtonItem)
            },
            600,
            () => { click(entryOfKind("cache").deleteButtonItem) },
            700,
            () => {
                smoke.check("cache: Delete clears it (" + page.cacheBytes + " bytes left)",
                            page.cacheBytes === 0 && !page.confirmClear && !entryOfKind("cache").clearButtonItem.enabled)
                // ---- narrow: one column
                shell.width = 1000
            },
            600,
            () => {
                smoke.check("narrow: one column, no list of sections (pane " + Math.round(page.width) + " px)",
                            !page.wide && page.contentX === page.side && page.contentWidth <= page.width - 2 * page.side + 0.5)
                const choice = entryOf("ui.language")
                smoke.check("narrow: every row fits the column",
                            entries().every(e => e.width <= page.contentWidth + 0.5)
                            && choice !== null && choice.choiceItem.x + choice.choiceItem.width <= choice.width + 0.5)
                smoke.shot("-settings-narrow")
            },
            400,
            () => {
                shell.width = s.startWidth
                page.goToSection(4)
            },
            1000,
            () => { smoke.shot("-settings-about") },
            400,
            // ---- leaving: Esc, the rail
            () => { backend.smokeKey(Qt.Key_Escape, 0) },
            500,
            () => {
                smoke.check("leave: Esc goes back to the library", !shell.settingsOpen && shell.destination === 0)
                click(railButton("settings"))
            },
            400,
            () => {
                smoke.check("leave: open again", shell.settingsOpen)
                click(shell.navRail.destinationItem(0))
            },
            500,
            () => {
                smoke.check("leave: the rail's library button goes back", !shell.settingsOpen && shell.destination === 0
                            && shell.libraryView.visible)
                s.cycles = 0
                gc()
                s.memBefore = backend.smokeMemoryMb()
                cycler.start()
                return "wait"
            },
            () => {
                gc()
                const after = backend.smokeMemoryMb()
                smoke.check("memory: twenty openings of the page, " + s.memBefore.toFixed(1) + " to "
                            + after.toFixed(1) + " MB", after - s.memBefore < 12)
                shell.openSettings()
            },
            1500,
            () => { s.frames = 0 },
            1500,
            () => {
                smoke.check("idle: the open page renders nothing while it rests (" + s.frames + " frames in 1.5 s)",
                            s.frames <= 3)
                shell.closeSettings()
            },
            400,
            () => smoke.finish()
        ]
        next()
    }
    property string titleBefore: ""
    property var keyRow: null
    property bool keyBefore: false
    property int cycles: 0

    // Twenty openings and closings, one every few frames.
    Timer {
        id: cycler
        interval: 160
        repeat: true
        onTriggered: {
            if (s.shell.settingsOpen) {
                s.shell.closeSettings()
                s.cycles += 1
                if (s.cycles >= 20) {
                    stop()
                    Qt.callLater(s.next)
                }
            } else {
                s.shell.openSettings()
            }
        }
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
