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
// The layout (kit PaneLayout, list-detail): at 1600x900 the games are a fixed pane on the leading
// side and the chosen game's detail the flexible pane one spacer beside it, to the content's
// right edge; a game is chosen at once (the first), marked in the list, its name heading the
// detail level with the first game, the detail's section heads quieter than the name; every
// game shows a cover or its stand-in; Down and Up choose the next and the one before; at
// 960x600 one column (the accordion) across the content, the open game's row round at its end
// and the next one round at its start. The snackbar at the end of the list: its last row glides
// up clear of the message, and back when the message goes.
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
    property int stepFrom: 0
    property real endWas: 0
    property string steamGame: ""
    property var sizeWas: [1600, 900]

    function rectOf(item) {
        return item.mapToItem(page, 0, 0, item.width, item.height)
    }
    // Every item under `root` for which `test` holds.
    function findAll(root, test, out) {
        out = out || []
        if (!root)
            return out
        if (test(root))
            out.push(root)
        for (let i = 0; i < root.children.length; i++)
            findAll(root.children[i], test, out)
        return out
    }
    // What is wrong with the two panes: their edges, the detail's top, the marked game, the covers.
    function twoPaneBad() {
        const pn = page.panes, bad = []
        const list = rectOf(page.listColumn), det = rectOf(page.detailColumn)
        if (Math.abs(list.x - pn.contentX) > 0.5 || Math.abs(list.width - pn.fixedWidth) > 0.5)
            bad.push("list " + Math.round(list.x) + "+" + Math.round(list.width))
        if (Math.abs(det.x - (list.x + list.width + pn.spacer)) > 0.5 || Math.abs(det.x + det.width - pn.contentRight) > 0.5)
            bad.push("detail " + Math.round(det.x) + ".." + Math.round(det.x + det.width))
        const first = page.rowsRepeater.itemAt(0)
        if (!first || Math.abs(rectOf(first).y - det.y) > 0.5)
            bad.push("detail's top " + Math.round(det.y) + ", first game " + (first ? Math.round(rectOf(first).y) : "none"))
        for (let i = 0; i < page.rowsRepeater.count; i++) {
            const row = page.rowsRepeater.itemAt(i)
            if (row.selected !== (page.games[i].game === page.openId))
                bad.push("row " + i + " marked " + row.selected)
            if (!row.thumbnailShown || (row.thumbnail === "" && row.monogram === ""))
                bad.push("row " + i + " without a cover")
        }
        const heads = findAll(page.detailColumn, it => it.titleItem !== undefined && it.quiet !== undefined && it.visible)
        const name = page.detailColumn.headingItem
        if (heads.length < 2 || !name.visible || name.text !== (page.openGame ? page.openGame.title : "-"))
            bad.push(heads.length + " section heads, name " + name.text)
        for (const h of heads) {
            if (!h.quiet || h.titleItem.font.pixelSize >= name.font.pixelSize)
                bad.push("a head of " + h.titleItem.font.pixelSize + " px beside a name of " + name.font.pixelSize)
        }
        return bad
    }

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
                smoke.check("saves: at " + shell.width + "x" + shell.height + " two panes, a game chosen at once: the first ("
                            + page.openId + ")",
                            shell.width < 1600 || (page.twoPane && page.openId === page.games[0].game))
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
                if (page.twoPane) {
                    const bad = twoPaneBad()
                    smoke.check("saves: list-detail: the games a fixed pane, the detail one spacer beside it to the edge, "
                                + "level with the first game, the chosen one marked, covers, quiet heads"
                                + (bad.length ? " (" + bad.join(", ") + ")" : ""), bad.length === 0)
                }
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
                // A plan can have no changes because none of the files can be put back.
                page.copiesOf.plan = { changes: [], warnings: [
                    { kind: "saves.not_restored", params: { files: 3 } },
                    { kind: "saves.copy_incomplete", params: { files: 1 } }
                ] }
            },
            400,
            () => {
                const has = text => findAll(page, it => it.visible && it.text === text).length > 0
                page.putBack()
                smoke.check("saves: blocked files do not mean a match, and no restore runs",
                            !page.restoring && !page.copiesOf.canPutBack && has(qsTrId("saves.plan_no_changes"))
                            && !has(qsTrId("saves.plan_nothing")))
                smoke.check("saves: skipped count and incomplete copy are separate warnings",
                            has(qsTrId("saves.plan_skipped").arg(3)) && has(qsTrId("saves.plan_incomplete")))
                const view = page.view
                view.contentY = Math.max(0, view.contentHeight - view.height)
            },
            400,
            () => {
                smoke.shot("-saves-skipped")
            },
            200,
            () => {
                page.copiesOf.plan = { changes: [], warnings: [] }
                smoke.check("saves: a clean empty plan still means a match",
                            findAll(page, it => it.visible && it.text === qsTrId("saves.plan_nothing")).length > 0)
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
                page.askPutBack(page.copies[1])
                return waitUntil(() => page.plan !== null, 5000)
            },
            () => {
                // Simulate an older daemon that does not repeat the warning in the job result.
                page.copiesOf.plan = Object.assign({}, page.plan, {
                    warnings: [{ kind: "saves.not_restored", params: { files: 1 } }]
                })
                page.putBack()
                page.copiesOf.dismiss()
                return waitUntil(() => !page.restoring, 5000)
            },
            () => {
                smoke.check("saves: closing the question cannot hide a partial restore",
                            shell.snackbar.message === qsTrId("saves.restored_partial"))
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
                // ---- the keyboard in the list: Down and Up choose the next game and back
                if (!page.twoPane || page.games.length < 2)
                    return
                const i = page.games.findIndex(g => g.game === page.openId)
                s.stepFrom = i
                const row = page.rowsRepeater.itemAt(i)
                row.forceActiveFocus()
                smoke.backend.smokeKey(i + 1 < page.games.length ? Qt.Key_Down : Qt.Key_Up, 0)
            },
            300,
            () => {
                if (page.twoPane && page.games.length >= 2) {
                    const to = s.stepFrom + 1 < page.games.length ? s.stepFrom + 1 : s.stepFrom - 1
                    const row = page.rowsRepeater.itemAt(to)
                    smoke.check("saves: Down (or Up) in the list chooses the next game and takes the focus there ("
                                + page.openId + ")",
                                page.openId === page.games[to].game && row.activeFocus && row.selected
                                && page.detailColumn.headingItem.text === page.games[to].title)
                    smoke.backend.smokeKey(to > s.stepFrom ? Qt.Key_Up : Qt.Key_Down, 0)
                }
            },
            300,
            () => {
                if (page.twoPane && page.games.length >= 2)
                    smoke.check("saves: and back", page.openId === page.games[s.stepFrom].game)
                // A click on the chosen game keeps it chosen; the accordion closes it.
                const two = page.twoPane
                page.toggle(s.steamGame)
                if (two)
                    page.toggle(s.steamGame)
                smoke.check(two ? "saves: two panes always show a game: choosing it again keeps it" : "saves: the game closes again",
                            two ? page.openId === s.steamGame : page.openId === "")
                // ---- the narrow window: one column, the accordion
                s.sizeWas = [shell.width, shell.height]
                shell.width = 960
                shell.height = 600
                if (page.openId === "")
                    page.toggle(s.steamGame)
            },
            600,
            () => {
                const pn = page.panes, list = rectOf(page.listColumn)
                const at = page.games.findIndex(g => g.game === page.openId)
                const entry = page.accordionRepeater.itemAt(at)
                const next = page.accordionRepeater.itemAt(at + 1)
                smoke.check("saves: at 960x600 one column across the content, the open game round at its end and the next "
                            + "at its start (" + Math.round(list.x) + "+" + Math.round(list.width) + ")",
                            !page.twoPane && Math.abs(list.x - pn.contentX) < 0.5 && Math.abs(list.width - pn.contentWidth) < 0.5
                            && entry !== null && entry.open && entry.row.last && (next === null || next.row.first)
                            && entry.row.thumbnailShown)
                smoke.shot("-saves-narrow")
                // ---- the message at the end of a list: scrolled to its end, the list glides
                // its last rows up above the message, and back when it goes.
                shell.snackbar.shown = false
                const v = page.listView
                v.contentY = Math.max(0, v.contentHeight - v.height)
            },
            900,
            () => {
                const v = page.listView
                s.endWas = v.contentY
                shell.notify(qsTrId("saves.copied"), "check")
            },
            900,
            () => {
                const v = page.listView, bar = shell.snackbar
                const last = page.accordionRepeater.itemAt(page.accordionRepeater.count - 1).row
                const r = last.mapToItem(null, 0, 0, last.width, last.height)
                const b = bar.mapToItem(null, 0, 0, bar.width, bar.height)
                smoke.check("snackbar: at the end of a list its last row glides up clear of the message (row ends "
                            + Math.round(r.y + r.height) + ", message from " + Math.round(b.y) + ", room "
                            + Math.round(shell.snackbarRoom) + ")",
                            bar.shown && r.y + r.height <= b.y && Math.abs(v.contentY - (v.contentHeight - v.height)) < 1
                            && v.contentY > s.endWas)
                bar.shown = false
            },
            900,
            () => {
                const v = page.listView
                smoke.check("snackbar: gone, the list is back at its end with no room left (" + Math.round(v.contentY) + ")",
                            shell.snackbarRoom < 0.5 && Math.abs(v.contentY - Math.max(0, v.contentHeight - v.height)) < 1)
                shell.width = s.sizeWas[0]
                shell.height = s.sizeWas[1]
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
