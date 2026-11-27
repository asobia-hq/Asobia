pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The Saves page (the rail's "Saves"): every game with copies of its saves, and for the game
// opened in the list, where its saves are (and who said so) and its copies, each with Pin and
// Put back. Protocol 1.6 (`backend.savesRequest`, `src/saves_link.rs`).
//
// - The list is an accordion: one game open at a time, its rows under its own.
// - Put back asks inside the copy's row first, with what would change (`saves.restore.plan`);
//   yes runs the restore as a job (`savesJobEnded`). Every restore takes a copy of the files
//   as they are first, so "Undo the last put back" is always there after one.
// - Files in Steam's own folder are never put back (the plan says how many); the page says so.
//   The game's Steam Cloud folder is the exception (D27): put back only while Steam is closed.
//   A restore while Steam runs puts back the rest, and the page asks to close Steam, with a
//   "Try again" that asks about the same copy again.
// - "Make a copy now" (`saves.snapshot`) copies the saves as they are; the daemon refuses it
//   while the game runs, and makes none when nothing changed since the newest copy.
// - Games no longer in the library are listed too (their copies stay); putting one back works
//   when their rules are known, otherwise the plan's refusal says why.
// - Rules from the ludusavi manifest name their source: PCGamingWiki, CC BY-NC-SA.
// - Without the 1.6 daemon the page says calmly that it cannot show the copies.
Item {
    id: page

    required property var shell
    required property var backend
    required property real side
    property real trailingInset: 0
    // The page is in view: it asks for fresh data each time this turns true.
    property bool active: false

    readonly property real contentWidth: Math.min(880, width - 2 * side)
    // "idle", "loading", "ready", "failed" (errorKind says why) or "unsupported".
    property string loadState: "idle"
    property string errorKind: ""
    property var games: []
    property real totalBytes: 0
    // The open game, its places and copies.
    property string openId: ""
    property var places: null
    property var copies: []
    // The copy whose Put back question is open, its plan, and whether a restore runs.
    property string askingId: ""
    property var plan: null
    property bool restoring: false
    // The copy a restore runs for, and, after one that found Steam running, the copy whose
    // cloud files wait and how many: {copy, files}, or null.
    property string restoringId: ""
    property var steamWait: null
    // A copy on request runs.
    property bool copying: false

    onActiveChanged: if (active) refresh()

    function ask(tag, method, params) {
        backend.savesRequest(tag, method, JSON.stringify(params))
    }
    function refresh() {
        if (!backend.canSaves) {
            loadState = "unsupported"
            return
        }
        if (loadState !== "ready")
            loadState = "loading"
        ask("overview", "saves.overview", {})
        if (openId !== "")
            loadGame(openId)
    }
    function loadGame(id) {
        ask("list:" + id, "saves.list", { game: id })
        ask("places:" + id, "saves.locations", { game: id })
    }
    function toggle(id) {
        askingId = ""
        plan = null
        steamWait = null
        if (openId === id) {
            openId = ""
            return
        }
        openId = id
        places = null
        copies = []
        loadGame(id)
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
        ask("plan:" + copy.id, "saves.restore.plan", { game: openId, snapshot: copy.id })
    }
    function putBack() {
        if (!plan || restoring)
            return
        restoring = true
        restoringId = askingId
        ask("restore", "saves.restore", { game: openId, snapshot: askingId, plan: plan.plan })
    }
    function undo() {
        if (restoring)
            return
        restoring = true
        ask("undo", "saves.undo", { game: openId })
    }
    function copyNow() {
        if (copying || restoring)
            return
        copying = true
        ask("snapshot", "saves.snapshot", { game: openId })
    }
    // Esc on the page: closes the question. False when there was nothing to close.
    function dismiss() {
        if (askingId !== "") {
            askingId = ""
            plan = null
            return true
        }
        return false
    }

    Connections {
        target: page.backend
        function onSavesAnswer(tag, json, kind) {
            const result = json !== "" ? JSON.parse(json) : null
            if (tag === "overview") {
                if (kind !== "") {
                    page.loadState = "failed"
                    page.errorKind = kind
                    return
                }
                page.games = result.games
                page.totalBytes = result.bytes
                page.loadState = "ready"
            } else if (tag === "list:" + page.openId) {
                page.copies = kind === "" ? result.snapshots : []
            } else if (tag === "places:" + page.openId) {
                page.places = kind === "" ? result : null
            } else if (tag === "plan:" + page.askingId) {
                if (kind !== "") {
                    page.askingId = ""
                    page.shell.notify(page.saveError(kind), "info")
                    return
                }
                page.plan = result
            } else if (tag === "pin") {
                if (kind !== "")
                    page.shell.notify(page.saveError(kind), "info")
                page.refresh()
            } else if (tag === "snapshot") {
                // The job's end comes as savesJobEnded; a refusal at once comes here.
                if (kind !== "") {
                    page.copying = false
                    page.shell.notify(page.saveError(kind), "info")
                }
            } else if (tag === "restore" || tag === "undo") {
                // The job's end comes as savesJobEnded; a refusal at once comes here.
                if (kind !== "") {
                    page.restoring = false
                    page.shell.notify(page.saveError(kind), "info")
                }
            }
        }
        function onSavesJobEnded(game, operation, state, kind, outcome) {
            if (game !== page.openId)
                return
            // { waiting: files of Steam Cloud left while Steam runs, unchanged: no copy needed }
            const result = JSON.parse(outcome)
            const waiting = result.waiting || 0
            const unchanged = result.unchanged === true
            if (operation === "saves.snapshot") {
                page.copying = false
                if (state !== "done")
                    page.shell.notify(page.saveError(kind), "info")
                else if (unchanged)
                    //% "Nothing changed since the last copy, so I didn't make another one."
                    page.shell.notify(qsTrId("saves.copy_unchanged"), "info")
                else
                    //% "I made a copy of the saves."
                    page.shell.notify(qsTrId("saves.copied"), "history")
                page.refresh()
                return
            }
            page.restoring = false
            page.askingId = ""
            page.plan = null
            page.steamWait = state === "done" && operation === "saves.restore" && waiting > 0
                             ? { copy: page.restoringId, files: waiting } : null
            if (page.steamWait)
                page.shell.notify(qsTrId("saves.close_steam"), "info")
            else if (state === "done")
                page.shell.notify(operation === "saves.undo"
                                  //% "The saves are back as they were before."
                                  ? qsTrId("saves.undone")
                                  //% "The saves are back as in that copy. You can undo it."
                                  : qsTrId("saves.restored"), "history")
            else
                page.shell.notify(page.saveError(kind), "info")
            page.refresh()
        }
    }

    // ---- words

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
        return Format.lastPlayed(d.getTime() / 1000) + ", " + d.toLocaleTimeString(Qt.locale(), Locale.ShortFormat)
    }
    function copyLine(copy) {
        //% "%n file(s)"
        let line = when(copy.created_at) + " · " + qsTrId("saves.files", copy.files) + " · " + Format.bytes(copy.bytes)
        if (!copy.complete)
            //% "some files are missing"
            line += " · " + qsTrId("saves.incomplete")
        return line
    }
    function gameLine(game) {
        //% "%n copy(ies)"
        return qsTrId("saves.copies", game.copies) + " · " + Format.lastPlayed(new Date(game.last_at).getTime() / 1000)
               + " · " + Format.bytes(game.bytes)
    }
    // A rule as people read it: the folder's name for the placeholder, then the rest.
    function placeName(rule) {
        const parts = rule.split("/")
        const names = {
            //% "Documents"
            "<winDocuments>": qsTrId("saves.place.documents"),
            //% "AppData › Roaming"
            "<winAppData>": qsTrId("saves.place.appdata_roaming"),
            //% "AppData › Local"
            "<winLocalAppData>": qsTrId("saves.place.appdata_local"),
            //% "AppData › LocalLow"
            "<winLocalAppDataLow>": qsTrId("saves.place.appdata_locallow"),
            //% "Your user folder"
            "<home>": qsTrId("saves.place.home"),
            //% "The game's folder"
            "<base>": qsTrId("saves.place.base"),
            //% "Steam's folder"
            "<root>": qsTrId("saves.place.root"),
            //% "Public folder"
            "<winPublic>": qsTrId("saves.place.public"),
            //% "ProgramData"
            "<winProgramData>": qsTrId("saves.place.programdata")
        }
        //% "your account"
        const account = "‹" + qsTrId("saves.place.account") + "›"
        const shown = parts.map((p, i) => i === 0 ? (names[p] || p)
                                         : p.replace(/<storeUserId>/g, account)
                                            //% "game id"
                                            .replace(/<storeGameId>/g, "‹" + qsTrId("saves.place.game_id") + "›")
                                            //% "game"
                                            .replace(/<game>/g, "‹" + qsTrId("saves.place.game") + "›"))
        return shown.join(" › ")
    }
    function sourceName(source) {
        switch (source) {
        //% "from Steam Cloud"
        case "steam_cloud": return qsTrId("saves.source.steam_cloud")
        //% "from the ludusavi list"
        case "ludusavi": return qsTrId("saves.source.ludusavi")
        //% "set by you"
        case "user": return qsTrId("saves.source.user")
        }
        return ""
    }
    readonly property bool fromLudusavi: places !== null
                                         && places.rules.some(r => r.sources.indexOf("ludusavi") >= 0)
    readonly property bool hasUndo: copies.some(c => c.kind === "pre_restore")
    function notice(kind) {
        if (!plan)
            return 0
        const n = plan.warnings.find(w => w.kind === kind)
        return n ? (n.params.files || 0) : 0
    }

    // ---- the page

    Flickable {
        id: view
        anchors.fill: parent
        anchors.topMargin: Theme.topBarHeight
        contentWidth: width
        contentHeight: column.y + column.height + 64
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        visible: page.loadState === "ready" && page.games.length > 0

        Column {
            id: column
            x: page.side
            y: 8
            width: page.contentWidth
            spacing: 24

            M3Text {
                role: "displaySmall"
                sizeOverride: Theme.pageTitleSize
                weight: Theme.weightPageTitle
                widthAxis: 112
                font.letterSpacing: Theme.pageTitleTracking
                text: qsTrId("nav.saves")
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }
            M3Text {
                width: parent.width
                role: "bodyLarge"
                color: Theme.contentSurfaceVariant
                wrapMode: Text.WordWrap
                //% "%n game(s) with copies · %1 in the newest copies"
                text: qsTrId("saves.summary", page.games.length).arg(Format.bytes(page.totalBytes))
            }

            Column {
                width: parent.width
                spacing: 2
                Repeater {
                    model: page.games
                    delegate: Column {
                        id: entry
                        required property var modelData
                        required property int index
                        readonly property bool open: page.openId === modelData.game
                        width: parent.width
                        spacing: 2

                        SettingRow {
                            width: parent.width
                            monogram: entry.modelData.title.charAt(0).toUpperCase()
                            tone: entry.open ? "primary" : "secondary"
                            title: entry.modelData.title
                            supporting: page.gameLine(entry.modelData)
                            first: entry.index === 0
                            last: entry.index === page.games.length - 1 && !entry.open
                            IconButton {
                                icon: "expand_more"
                                rotation: entry.open ? 180 : 0
                                tip: entry.open
                                     //% "Hide the copies"
                                     ? qsTrId("saves.hide")
                                     //% "Show the copies"
                                     : qsTrId("saves.show")
                                Accessible.name: tip
                                onClicked: page.toggle(entry.modelData.game)
                            }
                        }

                        // ---- the open game: where its saves are, and its copies
                        Loader {
                            width: parent.width
                            active: entry.open
                            visible: active
                            sourceComponent: gameDetails
                        }
                    }
                }
            }
        }
    }

    Component {
        id: gameDetails
        Column {
            width: parent ? parent.width : 0
            spacing: 12
            topPadding: 16
            bottomPadding: 24

            SectionHeader {
                width: parent.width
                icon: "folder_open"
                //% "Where the saves are"
                title: qsTrId("saves.where")
            }
            M3Text {
                width: parent.width
                visible: page.places !== null && page.places.rules.length === 0
                role: "bodyLarge"
                wrapMode: Text.WordWrap
                //% "I don't know where this game keeps its saves yet, so I cannot make copies of them."
                text: qsTrId("saves.where_unknown")
            }
            Repeater {
                model: page.places ? page.places.rules : []
                delegate: Column {
                    id: place
                    required property var modelData
                    width: parent.width
                    spacing: 6
                    M3Text {
                        width: parent.width
                        role: "bodyLarge"
                        wrapMode: Text.WrapAnywhere
                        text: page.placeName(place.modelData.rule)
                        Accessible.role: Accessible.StaticText
                        Accessible.name: text
                    }
                    Row {
                        spacing: 8
                        Repeater {
                            model: place.modelData.sources
                            delegate: InfoChip {
                                required property string modelData
                                icon: modelData === "user" ? "tune" : (modelData === "steam_cloud" ? "cloud_sync" : "extension")
                                label: page.sourceName(modelData)
                                visible: label !== ""
                            }
                        }
                    }
                }
            }
            M3Text {
                width: parent.width
                visible: page.places !== null && page.places.steam_partial
                role: "bodyMedium"
                color: Theme.contentSurfaceVariant
                wrapMode: Text.WordWrap
                //% "Steam Cloud names a few more places I cannot read, so a copy may miss some files."
                text: qsTrId("saves.steam_partial")
            }
            M3Text {
                width: parent.width
                visible: page.fromLudusavi
                role: "bodySmall"
                color: Theme.contentSurfaceVariant
                wrapMode: Text.WordWrap
                //% "The ludusavi list is made from PCGamingWiki data (CC BY-NC-SA)."
                text: qsTrId("saves.ludusavi_credit")
            }

            Item { width: 1; height: 8 }
            SectionHeader {
                width: parent.width
                icon: "history"
                //% "Copies of the saves"
                title: qsTrId("saves.copies_title")
            }
            // A restore found Steam running: the rest is back, its cloud files wait.
            SettingRow {
                width: parent.width
                visible: page.steamWait !== null
                icon: "cloud_sync"
                //% "Close Steam so I can put back the saves from its cloud."
                title: qsTrId("saves.close_steam")
                //% "%n file(s) in Steam Cloud are still as they were. The rest of the copy is back."
                supporting: qsTrId("saves.close_steam_files", page.steamWait ? page.steamWait.files : 0)
                first: true
                last: true
                Button {
                    variant: "tonal"
                    icon: "history"
                    enabled: !page.restoring
                    //% "Try again"
                    label: qsTrId("saves.retry")
                    Accessible.name: label
                    onClicked: page.retrySteam()
                }
            }
            Row {
                spacing: 8
                Button {
                    visible: page.places !== null && page.places.rules.length > 0
                    enabled: !page.copying && !page.restoring
                    variant: "tonal"
                    icon: "inventory_2"
                    //% "Make a copy now"
                    label: qsTrId("saves.copy_now")
                    Accessible.name: label
                    onClicked: page.copyNow()
                }
                Button {
                    visible: page.hasUndo
                    enabled: !page.restoring
                    variant: "text"
                    icon: "history"
                    //% "Undo the last put back"
                    label: qsTrId("saves.undo")
                    Accessible.name: label
                    onClicked: page.undo()
                }
            }
            Column {
                width: parent.width
                spacing: 2
                Repeater {
                    model: page.copies
                    delegate: SettingRow {
                        id: copyRow
                        required property var modelData
                        required property int index
                        readonly property bool asking: page.askingId === modelData.id
                        width: parent.width
                        icon: modelData.pinned ? "inventory_2" : (modelData.kind === "pre_launch" ? "play_arrow" : "history")
                        title: page.kindTitle(modelData.kind) + (modelData.label ? " · " + modelData.label : "")
                        supporting: page.copyLine(modelData)
                        first: index === 0
                        last: index === page.copies.length - 1
                        belowShown: asking
                        Row {
                            spacing: 8
                            IconButton {
                                icon: "inventory_2"
                                toggle: true
                                selected: copyRow.modelData.pinned
                                tip: copyRow.modelData.pinned
                                     //% "Unpin: old copies may go"
                                     ? qsTrId("saves.unpin")
                                     //% "Pin: this copy always stays"
                                     : qsTrId("saves.pin")
                                Accessible.name: tip
                                onClicked: page.ask("pin", "saves.pin", { game: page.openId, snapshot: copyRow.modelData.id, pinned: !copyRow.modelData.pinned })
                            }
                            Button {
                                variant: "tonal"
                                icon: "history"
                                enabled: !page.restoring
                                //% "Put back"
                                label: qsTrId("saves.put_back")
                                Accessible.name: label
                                onClicked: page.askPutBack(copyRow.modelData)
                            }
                        }
                        below: Column {
                            width: parent ? parent.width : 0
                            bottomPadding: 8
                            spacing: 12
                            M3Text {
                                width: parent.width
                                role: "bodyMedium"
                                wrapMode: Text.WordWrap
                                text: !page.plan
                                      //% "Looking at the current files…"
                                      ? qsTrId("saves.plan_loading")
                                      : (page.plan.changes.length === 0
                                         //% "Your files already match this copy."
                                         ? qsTrId("saves.plan_nothing")
                                         //% "I'll replace %1, add %2 and remove %3 file(s). First I'll make a copy of the saves as they are now, so you can always undo it."
                                         : qsTrId("saves.plan_text").arg(page.plan.totals.replace).arg(page.plan.totals.add).arg(page.plan.totals.remove))
                            }
                            M3Text {
                                width: parent.width
                                visible: page.notice("saves.client_owned") > 0
                                role: "bodySmall"
                                color: Theme.contentSurfaceVariant
                                wrapMode: Text.WordWrap
                                //% "I don't touch %n file(s) in Steam's own folder: Steam Cloud brings those back."
                                text: qsTrId("saves.plan_client_owned", page.notice("saves.client_owned"))
                            }
                            M3Text {
                                width: parent.width
                                visible: page.notice("saves.waiting_for_steam") > 0
                                role: "bodySmall"
                                color: Theme.contentSurfaceVariant
                                wrapMode: Text.WordWrap
                                //% "Steam is open, so I'll leave %n file(s) in its cloud as they are for now. Close Steam to put those back too."
                                text: qsTrId("saves.plan_waiting_for_steam", page.notice("saves.waiting_for_steam"))
                            }
                            Row {
                                spacing: 8
                                Button {
                                    variant: "filled"
                                    enabled: page.plan !== null && page.plan.changes.length > 0 && !page.restoring
                                    label: qsTrId("saves.put_back")
                                    Accessible.name: label
                                    onClicked: page.putBack()
                                }
                                Button {
                                    variant: "text"
                                    //% "Cancel"
                                    label: qsTrId("saves.cancel")
                                    Accessible.name: label
                                    onClicked: page.dismiss()
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // ---- nothing to show
    EmptyState {
        anchors.fill: parent
        visible: !view.visible
        shape: "cookie12"
        icon: page.loadState === "failed" || page.loadState === "unsupported" ? "info" : "cloud_sync"
        title: {
            switch (page.loadState) {
            //% "Copies cannot be shown"
            case "failed": return qsTrId("saves.empty.failed_title")
            case "unsupported": return qsTrId("saves.empty.failed_title")
            //% "Looking at the copies…"
            case "loading": case "idle": return qsTrId("saves.empty.loading")
            }
            //% "No copies yet"
            return qsTrId("saves.empty.title")
        }
        body: {
            switch (page.loadState) {
            case "failed": return page.saveError(page.errorKind)
            //% "This Asobia service does not show copies yet. Update Asobia."
            case "unsupported": return qsTrId("saves.empty.unsupported")
            case "loading": case "idle": return ""
            }
            //% "I make a copy of a game's saves before every launch and after you quit, and you can put any of them back here."
            return qsTrId("saves.empty.body")
        }
    }
}
