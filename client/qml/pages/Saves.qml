pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The Saves page (the rail's "Saves"): every game with copies of its saves, and for the game
// chosen in the list, where its saves are (and who said so) and its copies, each with Pin and
// Put back. Protocol 1.6 (`backend.savesRequest`, `src/saves_link.rs`).
//
// - Material 3's list-detail (kit PaneLayout, `fixedFirst`): the games are a fixed pane on the
//   leading side (360 or 412), the chosen game's places and copies the flexible pane beside
//   it, each scrolling on its own. The chosen game is marked in the list (no back button, no
//   opening in place) and its name heads the detail; a game is always chosen (the first one at
//   first), so the detail is never an empty pane. When the detail would be narrower than
//   Theme.panePrimaryMin (a window under about 1150 px, or the rail open on a large one), one
//   column instead: the games as an accordion, one open at a time, its rows under its own.
// - Each game shows its cover standing up (as the rail's Continue), its two tones with its
//   first letter when it has none (or is no longer in the library).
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
//
// Keyboard: in the list each game is a tab stop (Up and Down choose the one before or after,
// Enter or Space chooses it); Tab goes on into the detail's buttons.
Item {
    id: page

    required property var shell
    required property var backend
    required property real side
    property real trailingInset: 0
    // Room the shell keeps free at the bottom for its snackbar (Main.qml): each pane at its
    // end glides its last rows up above it.
    property real bottomInset: 0
    // The page is in view: it asks for fresh data each time this turns true.
    property bool active: false

    // The page's panes: list-detail, the list first.
    PaneLayout {
        id: panes
        windowWidth: page.shell ? page.shell.width : 0
        pageWidth: page.width
        supporting: true
        fixedFirst: true
    }
    readonly property alias panes: panes
    readonly property bool twoPane: panes.sideBySide
    readonly property bool ready: loadState === "ready" && games.length > 0

    // "idle", "loading", "ready", "failed" (errorKind says why) or "unsupported".
    property string loadState: "idle"
    property string errorKind: ""
    property var games: []
    property real totalBytes: 0
    // The open (accordion) or chosen (two panes) game, and its copies with what can be done
    // with them (parts/SaveCopies.qml).
    property string openId: ""
    readonly property alias copiesOf: copiesOf
    // What scrolls the open game's copies: the detail pane, or the one column.
    readonly property Flickable view: twoPane ? detailView : listView
    readonly property alias listView: listView
    readonly property alias detailView: detailView
    readonly property alias listColumn: column
    readonly property alias detailColumn: detailColumn
    readonly property alias rowsRepeater: listRows
    readonly property alias accordionRepeater: accordionRows
    readonly property var places: copiesOf.places
    readonly property var copies: copiesOf.copies
    readonly property string askingId: copiesOf.askingId
    readonly property var plan: copiesOf.plan
    readonly property bool restoring: copiesOf.restoring
    readonly property var steamWait: copiesOf.steamWait
    readonly property bool copying: copiesOf.copying
    readonly property var openGame: games.find(g => g.game === openId) || null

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
    onTwoPaneChanged: chooseFirst()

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
    // The accordion opens and closes a game in place; two panes choose one (never none).
    function toggle(id) {
        if (twoPane)
            choose(id)
        else
            openId = openId === id ? "" : id
        copiesOf.load()
    }
    function choose(id) {
        if (id === openId)
            return
        openId = id
        copiesOf.load()
        if (!Theme.reducedMotion)
            detailIn.from(0)
    }
    // Two panes always show a game: the chosen one while it is listed, else the first.
    function chooseFirst() {
        if (!twoPane || games.length === 0 || openGame !== null)
            return
        openId = games[0].game
        copiesOf.load()
    }
    // Up and Down in the list: the game before or after, chosen and focused.
    function step(by) {
        const i = games.findIndex(g => g.game === openId) + by
        if (i < 0 || i >= games.length)
            return
        choose(games[i].game)
        const row = listRows.itemAt(i)
        if (row)
            row.forceActiveFocus()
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
            page.chooseFirst()
        }
    }

    // ---- words

    function gameLine(game) {
        //% "%n copy(ies)"
        return qsTrId("saves.copies", game.copies) + " · " + Format.lastPlayed(new Date(game.last_at).getTime() / 1000)
               + " · " + Format.bytes(game.bytes)
    }
    // A rule and its source in words (Format.placeName, Format.sourceName).
    function placeName(rule) { return Format.placeName(rule) }
    function sourceName(source) { return Format.sourceName(source) }
    readonly property bool fromLudusavi: places !== null
                                         && places.rules.some(r => r.sources.indexOf("ludusavi") >= 0)

    // ---- the list: the page's title, then the games (two panes: the fixed pane; one column:
    // the accordion across the content)

    Flickable {
        id: listView
        y: Theme.topBarHeight
        // Two panes: up to half the spacer past the list, so its rows' focus rings are not cut.
        width: page.twoPane ? panes.contentX + panes.fixedWidth + panes.spacer / 2 : page.width
        height: page.height - y
        contentWidth: width
        readonly property real body: column.y + column.height + Theme.space800
        contentHeight: body + page.bottomInset
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        visible: page.ready

        Column {
            id: column
            x: panes.contentX
            y: Theme.space100
            width: page.twoPane ? panes.fixedWidth : panes.contentWidth
            spacing: Theme.space300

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

            // Two panes: the games, the chosen one marked; a click chooses.
            Column {
                id: rows
                width: parent.width
                spacing: 2
                visible: page.twoPane
                Repeater {
                    id: listRows
                    model: page.twoPane ? page.games : []
                    delegate: GameRow {
                        id: listRow
                        clickable: true
                        selected: page.openId === listRow.modelData.game
                        onClicked: page.choose(listRow.modelData.game)
                        Keys.onUpPressed: page.step(-1)
                        Keys.onDownPressed: page.step(1)
                    }
                }
            }

            // One column: the accordion, the open game's places and copies under its row.
            Column {
                width: parent.width
                spacing: 2
                visible: !page.twoPane
                Repeater {
                    id: accordionRows
                    model: page.twoPane ? [] : page.games
                    delegate: Column {
                        id: entry
                        required property var modelData
                        required property int index
                        readonly property bool open: page.openId === modelData.game
                        // The open game stands apart from its neighbours: its row ends round, its
                        // places and copies follow, the next game starts round again (it read as a
                        // broken card before, the design review 06.12.2026).
                        readonly property bool afterOpen: index > 0 && page.games[index - 1].game === page.openId
                        readonly property alias row: entryRow
                        width: parent.width
                        spacing: 2

                        GameRow {
                            id: entryRow
                            modelData: entry.modelData
                            index: entry.index
                            first: entry.index === 0 || entry.afterOpen
                            last: entry.index === page.games.length - 1 || entry.open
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
                        Loader {
                            width: parent.width
                            active: entry.open
                            visible: active
                            sourceComponent: Details {
                                topPadding: Theme.space200
                                bottomPadding: Theme.space300
                            }
                        }
                    }
                }
            }
        }
    }

    // ---- the detail (two panes): the chosen game's name, where its saves are, its copies.
    // Its first line stands level with the list's first game, so the eye goes across.
    Flickable {
        id: detailView
        x: panes.primaryX - panes.spacer / 2
        y: Theme.topBarHeight
        width: page.width - x
        height: page.height - y
        contentWidth: width
        readonly property real body: detailColumn.y + detailColumn.height + Theme.space800
        contentHeight: body + page.bottomInset
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        visible: page.ready && page.twoPane
        // A new game's detail fades in and rises a little (at once with less motion).
        opacity: Math.max(0, Math.min(1, detailIn.value))
        Spring {
            id: detailIn
            motion: "effectsDefault"
            epsilon: 0.005
            target: 1
        }

        Details {
            id: detailColumn
            x: panes.spacer / 2
            y: column.y + rows.y
            width: panes.primaryWidth
            heading: true
            transform: Translate { y: (1 - Math.max(0, Math.min(1, detailIn.value))) * Theme.space300 }
        }
    }

    ScrollEnd {
        view: listView
        body: listView.body
        room: page.bottomInset
    }
    ScrollEnd {
        view: detailView
        body: detailView.body
        room: page.bottomInset
    }

    // One game in the list: its cover, its name, how many copies, when and how big.
    component GameRow: SettingRow {
        id: gameRow
        required property var modelData
        required property int index
        width: parent ? parent.width : 0
        thumbnailShown: true
        thumbnail: page.backend.gameCover(modelData.game)
        thumbnailIcon: page.backend.gameIcon(modelData.game)
        thumbnailHue: Math.max(0, page.backend.gameHue(modelData.game))
        monogram: Format.firstLetter(modelData.title)
        title: modelData.title
        supporting: page.gameLine(modelData)
        first: index === 0
        last: index === page.games.length - 1
    }

    // The open game's places and copies: under its row (accordion), or as the detail pane
    // headed by the game's name. Their section heads are a step quieter than the name.
    component Details: Column {
        id: details
        property bool heading: false
        readonly property alias headingItem: headingText
        width: parent ? parent.width : 0
        spacing: heading ? Theme.space400 : Theme.space150

        Column {
            width: parent.width
            visible: details.heading
            spacing: Theme.space50
            M3Text {
                id: headingText
                width: parent.width
                role: "headlineMedium"
                weight: Theme.weightEmptyTitle
                widthAxis: 108
                wrapMode: Text.WordWrap
                maximumLineCount: 2
                elide: Text.ElideRight
                text: page.openGame ? page.openGame.title : ""
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }
            M3Text {
                width: parent.width
                role: "bodyMedium"
                color: Theme.contentSurfaceVariant
                elide: Text.ElideRight
                text: page.openGame ? page.gameLine(page.openGame) : ""
            }
        }

        SavePlaces {
            width: parent.width
            quiet: true
            places: page.places
        }

        Column {
            width: parent.width
            spacing: Theme.space150
            topPadding: details.heading ? 0 : Theme.space100
            SectionHeader {
                width: parent.width
                quiet: true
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
        visible: !page.ready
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
