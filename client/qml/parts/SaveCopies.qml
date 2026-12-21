pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// One game's save copies, and what can be done with them (protocol 1.6, `backend.savesRequest`,
// `src/saves_link.rs`): where its saves are, its copies newest first, Pin, Put back (always
// asked first with the plan of what would change, `saves.restore.plan`), Undo the last put
// back, Make a copy now. Shared by the Saves page and the game page's Saves tab; each one has
// its own `tag`, so their answers never cross. CopyList.qml draws the copies.
//
// A job that ends (`savesJobEnded`) is told in the snackbar only by the one that started it;
// any one showing the same game just reads its copies again.
QtObject {
    id: ctl

    required property var backend
    required property var shell
    // What this one's requests are called ("saves-page", "game-page").
    required property string tag
    property string gameId: ""

    // Where the saves are ({ rules: [{ rule, sources }], steam_partial }), null until known.
    property var places: null
    // The copies, newest first; `listed` once the daemon answered, `listError` when it failed.
    property var copies: []
    property bool listed: false
    property string listError: ""
    // The copy whose Put back question is open, and its plan.
    property string askingId: ""
    property var plan: null
    // A restore or an undo runs (for `restoringId`); after one that found Steam running, the
    // copy whose cloud files wait and how many: { copy, files }, or null.
    property bool restoring: false
    property string restoringId: ""
    // Keep the accepted plan's limitations even when Esc closes the question
    // before an older daemon finishes the job.
    property bool restoringPartial: false
    property var steamWait: null
    // A copy on request runs.
    property bool copying: false

    readonly property bool hasUndo: copies.some(c => c.kind === "pre_restore")
    readonly property bool knowsWhere: places !== null && places.rules.length > 0

    // Something changed in the copies (a pin, a restore, a new copy): the Saves page reads
    // its list of games again.
    signal updated()

    onGameIdChanged: {
        places = null
        copies = []
        listed = false
        listError = ""
        askingId = ""
        plan = null
        steamWait = null
        restoring = false
        restoringPartial = false
        copying = false
    }

    function ask(what, method, params) {
        backend.savesRequest(tag + ":" + what, method, JSON.stringify(params))
    }
    function load() {
        if (gameId === "")
            return
        ask("list:" + gameId, "saves.list", { game: gameId })
        ask("places:" + gameId, "saves.locations", { game: gameId })
    }
    function pin(copy) {
        ask("pin", "saves.pin", { game: gameId, snapshot: copy.id, pinned: !copy.pinned })
    }
    // After Steam was closed: the same copy's question again (its plan now has the cloud files).
    function retrySteam() {
        if (!steamWait || restoring)
            return
        const copy = copies.find(c => c.id === steamWait.copy)
        steamWait = null
        if (copy)
            askPutBack(copy)
    }
    function askPutBack(copy) {
        askingId = copy.id
        plan = null
        ask("plan:" + copy.id, "saves.restore.plan", { game: gameId, snapshot: copy.id })
    }
    function putBack() {
        if (!canPutBack)
            return
        restoringPartial = incomplete || skipped > 0 || notice("saves.client_owned") > 0
        restoring = true
        restoringId = askingId
        ask("restore", "saves.restore", { game: gameId, snapshot: askingId, plan: plan.plan })
    }
    function undo() {
        if (restoring)
            return
        restoringPartial = false
        restoring = true
        ask("undo", "saves.undo", { game: gameId })
    }
    function copyNow() {
        if (copying || restoring || gameId === "")
            return
        copying = true
        ask("snapshot", "saves.snapshot", { game: gameId })
    }
    // Esc: closes the question. False when there was nothing to close.
    function dismiss() {
        if (askingId !== "") {
            askingId = ""
            plan = null
            return true
        }
        return false
    }
    readonly property bool canPutBack: plan !== null && plan.changes.length > 0 && !restoring
    readonly property int skipped: notice("saves.not_restored")
    // copy_incomplete uses a marker, not a count of the files missing from the copy.
    readonly property bool incomplete: notice("saves.copy_incomplete") > 0
    // How many files a warning of the open plan is about (0: no such warning).
    function notice(kind) {
        if (!plan)
            return 0
        const n = plan.warnings.find(w => w.kind === kind)
        return n ? (n.params.files || 0) : 0
    }

    property Connections answers: Connections {
        target: ctl.backend
        function onSavesAnswer(tag, json, kind) {
            const prefix = ctl.tag + ":"
            if (tag.indexOf(prefix) !== 0)
                return
            const what = tag.substring(prefix.length)
            const result = json !== "" ? JSON.parse(json) : null
            if (what === "list:" + ctl.gameId) {
                ctl.listError = kind
                ctl.copies = kind === "" ? ctl.newestFirst(result.snapshots) : []
                ctl.listed = true
            } else if (what === "places:" + ctl.gameId) {
                ctl.places = kind === "" ? result : null
            } else if (what === "plan:" + ctl.askingId) {
                if (kind !== "") {
                    ctl.askingId = ""
                    ctl.shell.notify(ctl.saveError(kind), "info")
                    return
                }
                ctl.plan = result
            } else if (what === "pin") {
                if (kind !== "")
                    ctl.shell.notify(ctl.saveError(kind), "info")
                ctl.load()
                ctl.updated()
            } else if (what === "snapshot") {
                // The job's end comes as savesJobEnded; a refusal at once comes here.
                if (kind !== "") {
                    ctl.copying = false
                    ctl.shell.notify(ctl.saveError(kind), "info")
                }
            } else if (what === "restore" || what === "undo") {
                // The job's end comes as savesJobEnded; a refusal at once comes here.
                if (kind !== "") {
                    ctl.restoring = false
                    ctl.shell.notify(ctl.saveError(kind), "info")
                }
            }
        }
        function onSavesJobEnded(game, operation, state, kind, outcome) {
            if (game !== ctl.gameId)
                return
            // waiting: files left while Steam runs, partial: other limitations,
            // unchanged: no copy needed.
            const result = JSON.parse(outcome)
            const waiting = result.waiting || 0
            const unchanged = result.unchanged === true
            if (operation === "saves.snapshot") {
                if (ctl.copying) {
                    if (state !== "done")
                        ctl.shell.notify(ctl.saveError(kind), "info")
                    else if (unchanged)
                        //% "Nothing changed since the last copy, so I didn't make another one."
                        ctl.shell.notify(qsTrId("saves.copy_unchanged"), "info")
                    else
                        //% "I made a copy of the saves."
                        ctl.shell.notify(qsTrId("saves.copied"), "history")
                }
                ctl.copying = false
                ctl.load()
                ctl.updated()
                return
            }
            if (ctl.restoring) {
                const partial = result.partial === true || ctl.restoringPartial
                ctl.restoring = false
                ctl.restoringPartial = false
                ctl.askingId = ""
                ctl.plan = null
                ctl.steamWait = state === "done" && operation === "saves.restore" && waiting > 0
                                ? { copy: ctl.restoringId, files: waiting, partial: partial } : null
                if (state === "done" && (partial || (operation === "saves.undo" && waiting > 0)))
                    //% "I put back the files I could. Some saves may be missing."
                    ctl.shell.notify(qsTrId("saves.restored_partial"), "info")
                else if (ctl.steamWait)
                    ctl.shell.notify(qsTrId("saves.close_steam"), "info")
                else if (state === "done")
                    ctl.shell.notify(operation === "saves.undo"
                                     //% "The saves are back as they were before."
                                     ? qsTrId("saves.undone")
                                     //% "The saves are back as in that copy. You can undo it."
                                     : qsTrId("saves.restored"), "history")
                else
                    ctl.shell.notify(ctl.saveError(kind), "info")
            }
            ctl.load()
            ctl.updated()
        }
    }

    // ---- words

    function newestFirst(list) {
        return list.slice().sort((a, b) => new Date(b.created_at).getTime() - new Date(a.created_at).getTime())
    }
    function saveError(kind) {
        switch (kind) {
        //% "The game is running. Close it first, then try again."
        case "saves.game_running": return qsTrId("saves.error.running")
        //% "Something else is busy with this game right now. Try again in a moment."
        case "saves.game_busy": return qsTrId("saves.error.busy")
        //% "The save files changed meanwhile. Look at the copy again."
        case "saves.plan_changed": return qsTrId("saves.error.plan_changed")
        //% "I could not look at all the current save files, so I changed nothing."
        case "saves.scan_incomplete": return qsTrId("saves.error.scan_incomplete")
        //% "Putting the copy back did not work. Your files are as they were."
        case "saves.restore_failed": return qsTrId("saves.error.restore_failed")
        //% "There is nothing to undo."
        case "saves.nothing_to_undo": return qsTrId("saves.error.nothing_to_undo")
        //% "I don't know where this game keeps its saves."
        case "saves.unknown_paths": return qsTrId("saves.error.unknown_paths")
        //% "I found no saves of this game, so there is nothing to copy."
        case "saves.no_saves_found": return qsTrId("saves.error.no_saves_found")
        //% "This copy is no longer there."
        case "saves.unknown_snapshot": return qsTrId("saves.error.unknown_snapshot")
        //% "The copies cannot be read right now. Try again in a moment."
        case "saves.vault_unavailable": return qsTrId("saves.error.vault")
        }
        return Format.errorKind(kind)
    }
    function kindTitle(kind) {
        switch (kind) {
        //% "Before playing"
        case "pre_launch": return qsTrId("saves.kind.pre_launch")
        //% "After playing"
        case "post_exit": return qsTrId("saves.kind.post_exit")
        //% "Before putting a copy back"
        case "pre_restore": return qsTrId("saves.kind.pre_restore")
        //% "Made by hand"
        case "manual": return qsTrId("saves.kind.manual")
        //% "Changed outside Asobia"
        case "external_change": return qsTrId("saves.kind.external_change")
        //% "First copy"
        case "baseline": return qsTrId("saves.kind.baseline")
        }
        //% "Copy"
        return qsTrId("saves.kind.other")
    }
    function when(time) {
        const d = new Date(time)
        return Format.dateTime(Format.lastPlayed(d.getTime() / 1000), d.toLocaleTimeString(Qt.locale(Format.localeName), Locale.ShortFormat))
    }
    function copyLine(copy) {
        return copyLineOf(copy, true, true)
    }
    // The same line, shorter, for a narrow row: without the number of files, then without the
    // size too (when it was made and a missing file always stay).
    function copyLineFits(copy) {
        return [copyLineOf(copy, false, true), copyLineOf(copy, false, false)]
    }
    function copyLineOf(copy, files, size) {
        let line = when(copy.created_at)
        if (files)
            //% "%n file(s)"
            line += " · " + qsTrId("saves.files", copy.files)
        if (size)
            line += " · " + Format.bytes(copy.bytes)
        if (!copy.complete)
            //% "some files are missing"
            line += " · " + qsTrId("saves.incomplete")
        return line
    }
}
