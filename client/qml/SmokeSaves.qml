import QtQuick
import Asobia.Kit
import Asobia.App

// The smoke test's walk through the Saves page (pages/Saves.qml), run by Smoke.qml after adding
// a game and before the settings page; `begin(done)` holds the walk and calls `done` at the end.
// Only against the fake daemon's ordinary library (src/fake_saves.rs: made-up copies, places and
// restores; nothing is read or written on disk).
//
// It checks: the rail's Saves opens the page with the games that have copies; a game opens with
// where its saves are (both sources named, the ludusavi credit shown) and its copies; Pin pins;
// Put back asks first with what would change (and that Steam is open, so its cloud files wait),
// then puts back the rest and asks to close Steam; Try again asks again (Steam now "closed"),
// puts back and says so; undo is there and says so; Make a copy now makes one and says so, and
// a second one with nothing changed says so; Esc closes the question; the Library comes back.
//
// Screenshots: ASOBIA_SMOKE_SHOT adds "-saves-open", "-saves-ask" and "-saves-steam".
Item {
    id: s

    required property var smoke
    readonly property var shell: smoke.shell
    readonly property var backend: smoke.backend
    readonly property var page: shell.savesPage
    property var steps: []
    property var done: null
    property string steamGame: ""

    function begin(done) {
        s.done = done
        if (!smoke.ordinary || !backend.canSaves) {
            smoke.check("saves: the daemon shows copies (" + backend.canSaves + ")", !smoke.ordinary || backend.canSaves)
            done()
            return
        }
        smoke.hangGuard.interval = smoke.hangGuard.interval + 30000
        smoke.hangGuard.restart()
        steps = [
            () => {
                shell.navRail.current = 1
                return waitUntil(() => page.loadState === "ready", 5000)
            },
            () => {
                smoke.check("saves: the page is in view with games that have copies (" + page.games.length + ")",
                            page.active && page.visible && page.games.length > 0)
                smoke.check("saves: newest copy first",
                            page.games.every((g, i) => i === 0 || g.last_at <= page.games[i - 1].last_at))
                const steam = page.games.find(g => g.game.indexOf("steam-") === 0)
                s.steamGame = steam ? steam.game : page.games[0].game
                page.toggle(s.steamGame)
                return waitUntil(() => page.copies.length > 0 && page.places !== null, 5000)
            },
            () => {
                smoke.check("saves: the open game lists its copies (" + page.copies.length + ")", page.copies.length === 2)
                smoke.check("saves: where the saves are, with both sources",
                            page.places.rules.length === 2
                            && page.places.rules[1].sources.indexOf("ludusavi") >= 0
                            && page.fromLudusavi)
                smoke.check("saves: a rule is shown in words, not placeholders (" + page.placeName(page.places.rules[1].rule) + ")",
                            page.placeName(page.places.rules[1].rule).indexOf("<") < 0)
                smoke.shot("-saves-open")
                page.pin(page.copies[0])
                return waitUntil(() => page.copies.length > 0 && page.copies[0].pinned, 5000)
            },
            () => {
                smoke.check("saves: Pin pins the copy", page.copies[0].pinned)
                page.askPutBack(page.copies[1])
                return waitUntil(() => page.plan !== null, 5000)
            },
            () => {
                smoke.check("saves: Put back asks first, with what would change",
                            page.askingId === page.copies[1].id && page.plan.totals.replace === 2)
                smoke.check("saves: the question says Steam is open, so its cloud files wait",
                            page.notice("saves.waiting_for_steam") === 1)
                smoke.shot("-saves-ask")
                smoke.backend.smokeKey(Qt.Key_Escape, 0)
            },
            200,
            () => {
                smoke.check("saves: Esc closes the question and the page stays",
                            page.askingId === "" && page.visible)
                page.askPutBack(page.copies[1])
                return waitUntil(() => page.plan !== null, 5000)
            },
            () => {
                page.putBack()
                smoke.check("saves: a restore runs", page.restoring)
                return waitUntil(() => !page.restoring, 5000)
            },
            () => {
                smoke.check("saves: Steam was open: the rest is back and I ask to close Steam ("
                            + shell.snackbar.message + ")",
                            page.steamWait !== null && page.steamWait.files === 1
                            && shell.snackbar.message === qsTrId("saves.close_steam"))
                // The message stands at the bottom leading corner, clear of the rows' trailing
                // buttons (in the middle it lay on "Put back", the design review 06.12.2026).
                const bar = shell.snackbar
                smoke.check("saves: the message stands at the bottom leading corner, clear of the rows' buttons",
                            bar.shown && bar.mapToItem(null, 0, 0).x < shell.width / 2
                            && bar.mapToItem(null, bar.width, 0).x <= shell.width / 2 + 280)
                smoke.shot("-saves-steam")
                page.retrySteam()
                return waitUntil(() => page.plan !== null, 5000)
            },
            () => {
                smoke.check("saves: Try again asks about the same copy, Steam now closed",
                            page.askingId === page.copies[1].id && page.steamWait === null
                            && page.notice("saves.waiting_for_steam") === 0)
                page.putBack()
                return waitUntil(() => !page.restoring, 5000)
            },
            () => {
                smoke.check("saves: put back, and said so (" + shell.snackbar.message + ")",
                            shell.snackbar.message === qsTrId("saves.restored"))
                page.undo()
                return waitUntil(() => !page.restoring, 5000)
            },
            () => {
                smoke.check("saves: undo, and said so (" + shell.snackbar.message + ")",
                            shell.snackbar.message === qsTrId("saves.undone"))
                page.copyNow()
                smoke.check("saves: Make a copy now runs a copy", page.copying)
                return waitUntil(() => !page.copying, 5000)
            },
            () => {
                smoke.check("saves: a copy on request is made, and said so (" + shell.snackbar.message + ")",
                            shell.snackbar.message === qsTrId("saves.copied"))
                page.copyNow()
                return waitUntil(() => !page.copying, 5000)
            },
            () => {
                smoke.check("saves: nothing changed since, so no second copy, and said so (" + shell.snackbar.message + ")",
                            shell.snackbar.message === qsTrId("saves.copy_unchanged"))
                page.toggle(s.steamGame)
                smoke.check("saves: the game closes again", page.openId === "")
                shell.navRail.current = 0
            },
            400,
            () => {
                smoke.check("saves: back to the library", !page.visible && shell.libraryView.visible)
                s.done()
            }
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
