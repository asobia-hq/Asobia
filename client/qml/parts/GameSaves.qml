pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The game page's Saves tab: this game's save copies, newest first, with Pin, Put back and
// Make a copy now: the Saves page's own pieces (SaveCopies.qml for the copies and what can be
// done with them, CopyList.qml for the rows), so Put back asks first here too, with what would
// change. Asked when the tab is first shown for a game.
//
// Said calmly instead: a game whose saves Asobia was told not to copy, an online game, a game
// whose saves are not known yet, a game without copies yet, and a daemon that cannot show
// copies.
Item {
    id: tab

    required property var backend
    required property var shell
    property string gameId: ""
    // The game's protection state as the listing has it (Format.protection).
    property string protection: ""
    signal asked()

    readonly property alias copies: copiesOf
    readonly property alias list: copyList
    // What the tab shows: "unsupported", "off", "online", "loading", "error", "unknown",
    // "none" (known, no copies yet) or "copies".
    readonly property string phase: {
        if (!backend.canSaves)
            return "unsupported"
        if (copiesOf.copies.length === 0 && protection === "off")
            return "off"
        if (copiesOf.copies.length === 0 && protection === "online")
            return "online"
        if (!copiesOf.listed)
            return "loading"
        if (copiesOf.listError !== "")
            return "error"
        if (copiesOf.copies.length > 0)
            return "copies"
        if (copiesOf.places === null)
            return "loading"
        return copiesOf.knowsWhere ? "none" : "unknown"
    }

    implicitHeight: phase === "copies" || phase === "none" ? content.height
                                                           : (phase === "loading" ? loading.height : note.height)

    SaveCopies {
        id: copiesOf
        backend: tab.backend
        shell: tab.shell
        tag: "game-page"
        gameId: tab.gameId
        onGameIdChanged: tab.load()
    }
    // Asks only once made in full, as History does (GameHistory.qml): an ask while the tab is
    // still being made could be answered before SaveCopies listens.
    property bool complete: false
    function load() {
        if (!complete || gameId === "" || !backend.canSaves)
            return
        asked()
        copiesOf.load()
    }
    Component.onCompleted: {
        complete = true
        load()
    }

    // ---- waiting: a small indicator, only once the wait is long enough to notice
    Row {
        id: loading
        visible: tab.phase === "loading" && grace.passed
        spacing: 16
        height: 56
        LoadingIndicator {
            anchors.verticalCenter: parent.verticalCenter
            size: 40
            running: loading.visible
            label: loadingText.text
        }
        M3Text {
            id: loadingText
            anchors.verticalCenter: parent.verticalCenter
            role: "bodyLarge"
            color: Theme.contentSurfaceVariant
            text: qsTrId("saves.empty.loading")
        }
        Timer {
            id: grace
            property bool passed: false
            interval: Theme.loadingGrace
            running: tab.phase === "loading"
            onRunningChanged: if (running) passed = false
            onTriggered: passed = true
        }
    }

    // ---- nothing to list
    TabNote {
        id: note
        width: Math.min(tab.width, 640)
        visible: tab.phase !== "copies" && tab.phase !== "none" && tab.phase !== "loading"
        icon: {
            switch (tab.phase) {
            case "off": return "save_off"
            case "online": return "cloud_sync"
            case "unknown": return "folder_open"
            }
            return "info"
        }
        shape: "pentagon"
        title: {
            switch (tab.phase) {
            //% "I don't copy this game's saves"
            case "off": return qsTrId("game.saves.off")
            //% "An online game"
            case "online": return qsTrId("game.saves.online")
            //% "I don't know where the saves are yet"
            case "unknown": return qsTrId("game.saves.unknown")
            }
            return qsTrId("saves.empty.failed_title")
        }
        body: {
            switch (tab.phase) {
            //% "You asked me not to. The game's menu in the library turns copies back on."
            case "off": return qsTrId("game.saves.off_body")
            //% "Its progress lives on the game's servers, so there is nothing for me to copy."
            case "online": return qsTrId("game.saves.online_body")
            case "unknown": return qsTrId("saves.where_unknown")
            case "unsupported": return qsTrId("saves.empty.unsupported")
            }
            return copiesOf.saveError(copiesOf.listError)
        }
        action: tab.phase === "error" ? qsTrId("game.tab.retry") : ""
        actionIcon: "history"
        onActionTriggered: tab.load()
    }

    // ---- the copies (or none yet, with Make a copy now)
    Column {
        id: content
        width: tab.width
        visible: tab.phase === "copies" || tab.phase === "none"
        spacing: 20

        TabNote {
            width: Math.min(parent.width, 640)
            visible: tab.phase === "none"
            icon: "inventory_2"
            shape: "pentagon"
            title: qsTrId("saves.empty.title")
            //% "I'll make one before you play. You can make one now too."
            body: qsTrId("game.saves.none_body")
        }
        CopyList {
            id: copyList
            width: Math.min(parent.width, 760)
            copies: copiesOf
        }
    }
}
