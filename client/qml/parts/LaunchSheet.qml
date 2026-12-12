pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// Play through the daemon (protocol 1.4), and the questions it can raise, in a modal dialog
// (kit ModalDialog). The shell's play() calls start(); the backend's launchFailed comes to failed().
//
//   start(game)        -> Backend.play(id, "required")
//   unknown save paths -> "Launch without a copy?"            Launch: play(id, "skip")
//   incomplete copy    -> "Launch with an incomplete copy?"   Launch: play(id, "allow_incomplete")
//   any other failure  -> what went wrong in words, with Try again when trying again can help
//
// One sheet for every game: while it asks about or tells of one game, a failure of another
// launch (one that ran in the background and ended now) waits in `waiting` and comes when
// the sheet closes. It never takes the place of what the user is looking at (it once
// turned the question about the game just pressed into the failure of an earlier one).
//
// The button on the card and on the page shows the rest (Format.playLabel): starting, playing,
// saving a copy, then Play again with the new play time. Nothing here ever ends a game.
ModalDialog {
    id: sheet

    required property var shell
    required property var backend

    // The game asked about: { gameId, name }.
    property var game: null
    // "no_saves", "incomplete" or "error".
    property string mode: "error"
    property string kind: ""
    property int missing: -1
    // The demand the failed launch was made with, for Try again.
    property string policy: "required"
    // Failures of other games that came while the sheet was open: [{ id, kind, missing }],
    // one per game, oldest first.
    property var waiting: []

    readonly property string gameName: game ? game.name : ""
    readonly property bool canRetry: mode !== "error" || sheet.retryable(kind)

    //% "Close"
    closeTip: qsTrId("launch.close")
    title: {
        if (mode === "no_saves")
            //% "Launch without a copy?"
            return qsTrId("launch.no_saves.title")
        if (mode === "incomplete")
            //% "Launch with an incomplete copy?"
            return qsTrId("launch.incomplete.title")
        if (kind === "launch.tracking_lost" || kind === "launch.tracking_lost.no_copy"
                || kind === "launch.post_snapshot_failed")
            //% "Something's off with “%1”"
            return qsTrId("launch.trouble.title").arg(gameName)
        //% "“%1” didn't start"
        return qsTrId("launch.failed.title").arg(gameName)
    }

    // Play: asks the daemon, unless the game is busy already or the daemon cannot launch.
    function start(g) {
        if (!g)
            return
        if (!backend.canLaunch) {
            //% "Asobia can't launch “%1” from here yet"
            shell.notify(qsTrId("shell.no_launch").arg(g.name), "info")
            return
        }
        const state = backend.playStateOf(g.gameId)
        if (state !== "idle") {
            //% "“%1” is already running"
            shell.notify(qsTrId("launch.already").arg(g.name), "stadia_controller")
            return
        }
        launch(g, "required")
    }
    function launch(g, demand) {
        game = { gameId: g.gameId, name: g.name }
        policy = demand
        backend.play(g.gameId, demand)
    }

    // A launch of `id` did not go: ask, or say what went wrong; later, when the sheet is busy
    // with another game.
    function failed(id, errorKind, missingItems) {
        const name = backend.gameName(id)
        if (errorKind === "launch.already_running") {
            shell.notify(qsTrId("launch.already").arg(name), "stadia_controller")
            return
        }
        if (errorKind === "link.no_launch") {
            shell.notify(qsTrId("shell.no_launch").arg(name), "info")
            return
        }
        if (open && game && game.gameId !== id) {
            waiting = waiting.filter(w => w.id !== id)
                             .concat([{ id: id, kind: errorKind, missing: missingItems }])
            return
        }
        show(id, name, errorKind, missingItems)
    }
    function show(id, name, errorKind, missingItems) {
        game = { gameId: id, name: name }
        kind = errorKind
        missing = missingItems
        mode = errorKind === "launch.unknown_save_paths" ? "no_saves"
             : errorKind === "launch.pre_snapshot_incomplete" ? "incomplete" : "error"
        open = true
    }

    // The next failure that waited, once the sheet is closed.
    function next() {
        if (open || waiting.length === 0)
            return
        const w = waiting[0]
        waiting = waiting.slice(1)
        show(w.id, backend.gameName(w.id), w.kind, w.missing)
    }
    onOpenChanged: if (!open) Qt.callLater(next)

    function retryable(k) {
        return ["launch.busy", "launch.game_not_seen", "launch.game_not_seen.client_started",
                "launch.store_refused.not_owned", "launch.store_refused.other", "launch.plan_changed",
                "launch.pre_snapshot_failed", "launch.session_store_failed",
                "launch.preflight_failed", "link.timeout", "link.disconnected",
                "protocol.busy"].indexOf(k) >= 0
    }

    // What the sheet says, for its mode and kind.
    function body() {
        const n = gameName
        if (mode === "no_saves")
            //% "I don't know where “%1” keeps its saves, so I can't make a copy of them before the game starts."
            return qsTrId("launch.no_saves.body").arg(n)
        if (mode === "incomplete")
            return missing > 0
                   //% "I can't copy %n item(s) of the saves of “%1” right now, so the copy would be incomplete."
                   ? qsTrId("launch.incomplete.body_n", missing).arg(n)
                   //% "I can't read every save file of “%1” right now, so the copy would be incomplete."
                   : qsTrId("launch.incomplete.body").arg(n)
        switch (kind) {
        //% "“%1” isn't installed, or I can't start games of its store yet."
        case "launch.not_launchable": return qsTrId("launch.error.not_launchable").arg(n)
        //% "I can't find the app of this game's store on the computer. Install or repair it, then press Play again."
        case "launch.store_not_found": return qsTrId("launch.error.store_not_found")
        //% "I'm working on the saves of “%1” right now (bringing a copy back, say). Try again in a moment."
        case "launch.busy": return qsTrId("launch.error.busy").arg(n)
        //% "The game didn't show up. If its store shows a window, finish there and press Play again."
        case "launch.game_not_seen": return qsTrId("launch.error.game_not_seen")
        //% "The store says it started the game, but I don't see it running from the game's folder. Maybe it closed at once, or it runs from somewhere else, and then I can't follow it."
        case "launch.game_not_seen.client_started": return qsTrId("launch.error.game_not_seen_started")
        //% "The store won't start “%1”: the account you're signed in to there doesn't have it. Sign in to the account that has the game, then press Play again."
        case "launch.store_refused.not_owned": return qsTrId("launch.error.store_refused_not_owned").arg(n)
        //% "The store says “%1” isn't installed. Have a look at the game there."
        case "launch.store_refused.not_installed": return qsTrId("launch.error.store_refused_not_installed").arg(n)
        //% "The store wouldn't start “%1”. Its window may say why."
        case "launch.store_refused.other": return qsTrId("launch.error.store_refused_other").arg(n)
        //% "“%1” changed in its store while I was getting it ready (an update or a move, say). Press Play again."
        case "launch.plan_changed": return qsTrId("launch.error.plan_changed").arg(n)
        //% "The game asks for administrator rights, and then I can't follow it. Start it from its store for now."
        case "launch.needs_elevation": return qsTrId("launch.error.needs_elevation")
        //% "The copy of the saves didn't work, so the game didn't start. Your saves are as they were."
        case "launch.pre_snapshot_failed": return qsTrId("launch.error.pre_snapshot_failed")
        //% "I can't follow the game any more. It may still be running; I'll make the copy of its saves next time."
        case "launch.tracking_lost": return qsTrId("launch.error.tracking_lost")
        //% "I can't follow the game any more. It may still be running."
        case "launch.tracking_lost.no_copy": return qsTrId("launch.error.tracking_lost_no_copy")
        //% "The game closed, but the copy of its saves after it didn't work. Your saves are as the game left them."
        case "launch.post_snapshot_failed": return qsTrId("launch.error.post_snapshot_failed")
        case "install.files_unfinished": return qsTrId("install.error.files_unfinished")
        case "install.game_busy": return qsTrId("install.error.game_busy")
        //% "The game's store gave me no way to start it."
        case "launch.no_plan":
        case "launch.unsupported_plan":
        case "launch.plan_invalid": return qsTrId("launch.error.no_plan")
        default: return Format.errorKind(kind)
        }
    }

    function confirm() {
        open = false
        if (!game)
            return
        const demand = mode === "no_saves" ? "skip" : mode === "incomplete" ? "allow_incomplete" : policy
        launch(game, demand)
    }

    onDismissed: open = false

    M3Text {
        width: parent ? parent.width : 0
        role: "bodyLarge"
        wrapMode: Text.Wrap
        text: sheet.body()
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }
    // Asobia's own downloads pause while a game runs (the daemon holds them): said here, where
    // the launch is asked about, rather than in a dialog of its own.
    readonly property bool downloading: shell.activeJobs.some(j => j.state === "running" || j.state === "queued")
    M3Text {
        id: pauseNote
        width: parent ? parent.width : 0
        visible: sheet.mode !== "error" && sheet.downloading
        topPadding: Theme.space150
        role: "bodyMedium"
        color: Theme.contentSurfaceVariant
        wrapMode: Text.Wrap
        //% "I'll pause downloads while you play"
        text: qsTrId("launch.downloads_pause")
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }
    Item {
        width: 1
        height: Theme.space100
    }

    footer: Item {
        width: parent ? parent.width : 0
        height: goButton.implicitHeight
        // The way to say the game has no saves: the flag goes to the daemon, and this and
        // every later launch starts without the question and without the copy (the card's
        // menu can take the words back). Only where the daemon hears it (protocol 1.6).
        Button {
            id: noSavesButton
            visible: sheet.mode === "no_saves" && sheet.backend.canGameActions
            anchors.left: parent.left
            anchors.verticalCenter: parent.verticalCenter
            variant: "text"
            //% "This game has no saves"
            label: qsTrId("game.no_saves")
            onClicked: {
                sheet.open = false
                if (sheet.game)
                    sheet.backend.setNoSaves(sheet.game.gameId, true)
                sheet.launch(sheet.game, "skip")
            }
        }
        Row {
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: Theme.space100
            Button {
                id: cancelButton
                variant: "text"
                visible: sheet.canRetry
                label: sheet.mode === "error"
                       //% "Close"
                       ? qsTrId("launch.close")
                       //% "Cancel"
                       : qsTrId("launch.cancel")
                onClicked: sheet.open = false
            }
            Button {
                id: goButton
                variant: "filled"
                label: {
                    if (sheet.mode !== "error")
                        //% "Launch"
                        return qsTrId("launch.go")
                    return sheet.canRetry
                           //% "Try again"
                           ? qsTrId("launch.retry")
                           //% "OK"
                           : qsTrId("launch.ok")
                }
                onClicked: sheet.canRetry ? sheet.confirm() : (sheet.open = false)
            }
        }
    }

    readonly property alias goButton: goButton
    readonly property alias cancelButton: cancelButton
    readonly property alias noSavesButton: noSavesButton
    readonly property alias pauseNote: pauseNote
}
