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
    // The open game, and its copies with what can be done with them (parts/SaveCopies.qml).
    property string openId: ""
    readonly property alias copiesOf: copiesOf
    readonly property alias places: copiesOf.places
    readonly property alias copies: copiesOf.copies
    readonly property alias askingId: copiesOf.askingId
    readonly property alias plan: copiesOf.plan
    readonly property alias restoring: copiesOf.restoring
    readonly property alias steamWait: copiesOf.steamWait
    readonly property alias copying: copiesOf.copying

    SaveCopies {
        id: copiesOf
        backend: page.backend
        shell: page.shell
        tag: "saves-page"
        gameId: page.openId
        // A pin, a restore or a new copy changes the list of games too.
        onUpdated: page.refresh()
    }

    onActiveChanged: if (active) refresh()

    function refresh() {
        if (!backend.canSaves) {
            loadState = "unsupported"
            return
        }
        if (loadState !== "ready")
            loadState = "loading"
        backend.savesRequest("overview", "saves.overview", "{}")
        copiesOf.load()
    }
    function toggle(id) {
        openId = openId === id ? "" : id
        copiesOf.load()
    }
    function retrySteam() { copiesOf.retrySteam() }
    function askPutBack(copy) { copiesOf.askPutBack(copy) }
    function putBack() { copiesOf.putBack() }
    function undo() { copiesOf.undo() }
    function copyNow() { copiesOf.copyNow() }
    function pin(copy) { copiesOf.pin(copy) }
    function notice(kind) { return copiesOf.notice(kind) }
    // Esc on the page: closes the question. False when there was nothing to close.
    function dismiss() { return copiesOf.dismiss() }

    Connections {
        target: page.backend
        function onSavesAnswer(tag, json, kind) {
            if (tag !== "overview")
                return
            if (kind !== "") {
                page.loadState = "failed"
                page.errorKind = kind
                return
            }
            const result = JSON.parse(json)
            page.games = result.games
            page.totalBytes = result.bytes
            page.loadState = "ready"
        }
    }

    // ---- words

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
            CopyList {
                width: parent.width
                copies: copiesOf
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
            case "failed": return copiesOf.saveError(page.errorKind)
            //% "This Asobia service does not show copies yet. Update Asobia."
            case "unsupported": return qsTrId("saves.empty.unsupported")
            case "loading": case "idle": return ""
            }
            //% "I make a copy of a game's saves before every launch and after you quit, and you can put any of them back here."
            return qsTrId("saves.empty.body")
        }
    }
}
