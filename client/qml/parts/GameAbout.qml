pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The game page's About tab: what the store says about the game (protocol 1.7, `game.about`,
// asked through `backend.requestAbout`): its description, genres as chips, who made and
// published it, when it came out, then its trailers and screenshots as a carousel (protocol
// 1.8 and 1.9; parts/GameShots.qml, which opens the viewer over the window), and the PC it
// needs (minimum and recommended, side by side when there is room). Everything is the
// daemon's plain text and is shown as plain text.
//
// One column on every width (the author, 04.12.2026: pictures beside the words read as
// blisters on the page); every block spans the tab, only the description stops at the reading
// width. The top of the carousel shows on the first screen (the author, 05.12.2026: a page whose
// words end at the window's edge looks finished): the description shows three lines until
// "Show more", the genres stand on one line with the makers and the release, the blocks are
// one smaller spacer apart, and the game page keeps room under its hero for them
// (Theme.heroBelowRoom, pages/Game.qml). The carousel is the one block that does not: it stands below the words and below the
// ledger beside them (`asideBottom`), across the whole content (`span`: the tab and the ledger's
// pane), and its ribbon runs on to the page's right edge (`bleed`), as media may (M3: media
// may take another margin than text).
//
// Asked when the tab is first shown for a game, and again when the window's language changes.
// Nothing known (a game the store does not know, or one not from a store): said calmly. A
// failure: said in words, with Try again. An answer for another game is not ours.
Item {
    id: about

    required property var backend
    // The window (Main.qml): its viewer shows the screenshots large.
    property var shell: null
    property string gameId: ""
    // The language the text is asked in (a tag such as "en", "ru", "pt-BR": the window's).
    property string lang: "en"
    // Each ask of the daemon (the smoke test counts them).
    signal asked()
    // An item of this tab to scroll into view (the page's scroller does it, Game.qml).
    signal reveal(Item item)
    readonly property real columnWidth: width
    readonly property real readingWidth: Math.min(columnWidth, Theme.readingWidth)
    readonly property real descriptionWidth: Math.min(columnWidth, Theme.descriptionWidth)
    // The carousel's room (GameTabs, from the page's panes): its width from the tab's left edge
    // (the content's, past the ledger's pane), how far its ribbon runs on past that (to the
    // page's edge), where the ledger beside the tab ends (in the tab's coordinates; 0 when it
    // stands below the tabs), and the page's height (the ribbon's height comes from it).
    property real span: width
    property real bleed: 0
    property real asideBottom: 0
    property real viewHeight: 800

    // "loading", "ready", "empty" or "error" (errorKind says why).
    property string phase: "loading"
    property string errorKind: ""
    property var info: null
    // The store's trailers (protocol 1.9, when the daemon plays them), then its screenshots:
    // [{ kind: "movie" | "shot", id, pic, w, h, name }] (w and h 0 when unknown); at most 10
    // trailers and 30 screenshots. A trailer's `pic` is its still ("" for none).
    property var shots: []
    readonly property int movieCount: shots.filter(x => x.kind === "movie").length
    // The description shows its first lines until "Show more".
    property bool expanded: false
    readonly property alias descriptionItem: description
    // Shown short (its first lines, then "Show more").
    readonly property bool descriptionCut: description.truncated || descriptionEnd.cut
    readonly property alias requirementsItem: requirements
    readonly property alias factsItem: factsFlow
    readonly property alias noteItem: note
    readonly property alias mediaItem: media

    implicitHeight: phase === "ready" ? content.height : (phase === "loading" ? loading.height : note.height)

    // The viewer, opened from the carousel, pages: the carousel follows it unseen, so the
    // picture flies back into its large slot on closing.
    Connections {
        target: about.shell && about.shell.mediaViewer.stage ? about.shell.mediaViewer.stage : null
        function onIndexChanged() {
            const v = about.shell.mediaViewer
            if (v.mosaic === media && v.open && v.stage)
                media.follow(v.stage.index)
        }
    }

    // The game and language last asked about: a change of either asks again, once.
    property string askedFor: ""
    // Asks only once made in full. The tab is made a little per frame (the page's Loader is
    // asynchronous), and the game can arrive while it is still being made: an ask then could
    // be answered before the Connections below listen, and the answer would be lost, the tab
    // loading for good (as History, GameHistory.qml).
    property bool complete: false
    function ensure() {
        if (complete && gameId + "|" + lang !== askedFor)
            request()
    }
    function request() {
        if (gameId === "")
            return
        askedFor = gameId + "|" + lang
        phase = "loading"
        info = null
        shots = []
        expanded = false
        asked()
        backend.requestAbout(gameId, lang)
    }
    Component.onCompleted: {
        complete = true
        ensure()
    }
    onGameIdChanged: ensure()
    onLangChanged: ensure()

    Connections {
        target: about.backend
        function onAboutReady(id, lang, json) {
            // Only the answer to the last ask: another game's, or one in a language the page
            // has left (a slow store answer after a fast cached one), is not this page's.
            if (id + "|" + lang !== about.askedFor)
                return
            let answer = null
            try {
                answer = JSON.parse(json)
            } catch (e) {
                answer = { error: "link.protocol" }
            }
            if (answer.error !== undefined) {
                about.errorKind = String(answer.error)
                about.phase = "error"
                return
            }
            const a = answer.about || {}
            const movies = about.backend.canMovies ? about.moviesOf(answer.movies) : []
            const pictures = movies.concat(about.shotsOf(answer.screenshots))
            const known = pictures.length > 0 || a.description || a.release || a.requirements_min || a.requirements_rec
                          || (a.developers || []).length > 0 || (a.publishers || []).length > 0
                          || (a.genres || []).length > 0
            about.info = known ? a : null
            about.shots = known ? pictures : []
            about.phase = known ? "ready" : "empty"
        }
    }

    // The longest id a daemon gives: a letter and a u64's 20 digits (Epic's screenshots are
    // numbered by a hash of their address, Steam's by the store's u32).
    readonly property int maxMediaId: 21
    // The daemon's list of screenshots, taken only as far as it is what the protocol says: an
    // id (a short string) with a size when it is a positive number.
    function shotsOf(list) {
        if (!Array.isArray(list))
            return []
        return list.filter(x => x && typeof x.id === "string" && x.id !== "" && x.id.length <= maxMediaId).slice(0, 30)
                   .map(x => ({ kind: "shot", id: x.id, pic: x.id, name: "",
                                w: Number(x.w) > 0 ? Number(x.w) : 0, h: Number(x.h) > 0 ? Number(x.h) : 0 }))
    }
    // The daemon's list of trailers, the same way: an id, its still's id when it has one, and
    // its name as plain text of at most 100 characters (shown as plain text).
    function moviesOf(list) {
        if (!Array.isArray(list))
            return []
        const plainId = v => typeof v === "string" && v !== "" && v.length <= maxMediaId
        return list.filter(x => x && plainId(x.id)).slice(0, 10)
                   .map(x => ({ kind: "movie", id: x.id, pic: plainId(x.thumb_id) ? x.thumb_id : "",
                                name: typeof x.name === "string" ? x.name.substring(0, 100) : "", w: 0, h: 0 }))
    }
    // A tile was clicked: the viewer over the window, from that tile.
    function openViewer(index) {
        if (!shell)
            return
        shell.openViewer({
            gameId: gameId,
            lang: lang,
            shots: shots,
            index: index,
            mosaic: media
        })
    }

    // ---- words

    function list(items) {
        return (items || []).join(", ")
    }
    // A requirements text ("OS: Windows 10\nMemory: 8 GB") as lines of { key, value }: a short
    // name before the first colon is the key; any other line is a value alone.
    function requirementLines(text) {
        if (!text)
            return []
        return text.split("\n").map(l => l.trim()).filter(l => l !== "").slice(0, 30).map(l => {
            const i = l.indexOf(":")
            if (i > 0 && i <= 40 && l.substring(i + 1).trim() !== "")
                return { key: l.substring(0, i).trim(), value: l.substring(i + 1).trim() }
            return { key: "", value: l }
        })
    }
    readonly property var minLines: info ? requirementLines(info.requirements_min) : []
    readonly property var recLines: info ? requirementLines(info.requirements_rec) : []
    readonly property var facts: {
        if (!info)
            return []
        const f = []
        const dev = info.developers || [], pub = info.publishers || []
        if (dev.length > 0)
            f.push({ label: dev.length > 1
                            //% "Developers"
                            ? qsTrId("game.about.developers")
                            //% "Developer"
                            : qsTrId("game.about.developer"), value: list(dev) })
        if (pub.length > 0)
            f.push({ label: pub.length > 1
                            //% "Publishers"
                            ? qsTrId("game.about.publishers")
                            //% "Publisher"
                            : qsTrId("game.about.publisher"), value: list(pub) })
        if (info.release)
            //% "Released"
            f.push({ label: qsTrId("game.about.release"), value: Format.storeDate(info.release) })
        return f
    }

    // ---- waiting: a small indicator, only once the wait is long enough to notice
    Row {
        id: loading
        visible: about.phase === "loading" && grace.passed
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
            //% "Asking the store about this game…"
            text: qsTrId("game.about.loading")
        }
        Timer {
            id: grace
            property bool passed: false
            interval: Theme.loadingGrace
            running: about.phase === "loading"
            onRunningChanged: if (running) passed = false
            onTriggered: passed = true
        }
    }

    // ---- nothing known, or it could not be had
    TabNote {
        id: note
        width: about.readingWidth
        visible: about.phase === "empty" || about.phase === "error"
        icon: about.phase === "error" ? "info" : "search"
        title: about.phase === "error"
               //% "I couldn't get the store's text"
               ? qsTrId("game.about.error")
               //% "I don't know anything about this game yet"
               : qsTrId("game.about.empty")
        body: about.phase === "error"
              ? (about.errorKind === "link.unsupported"
                 //% "This Asobia service can't tell about games yet. Update Asobia."
                 ? qsTrId("game.about.unsupported")
                 : Format.errorKind(about.errorKind))
              //% "The store has nothing to tell about it, or it isn't from a store."
              : qsTrId("game.about.empty_body")
        //% "Try again"
        action: about.phase === "error" && about.errorKind !== "link.unsupported" ? qsTrId("game.tab.retry") : ""
        actionIcon: "history"
        onActionTriggered: about.request()
    }

    // ---- what the store says
    Item {
        id: content
        width: about.width
        height: requirements.visible ? requirements.y + requirements.height
                                     : (media.visible ? media.y + media.height : words.height)
        visible: about.phase === "ready"

        Column {
            id: words
            width: about.columnWidth
            spacing: Theme.space300

            Column {
                width: parent.width
                spacing: 8
                visible: description.text !== ""
                M3Text {
                    id: description
                    readonly property string full: about.info && about.info.description ? about.info.description : ""
                    // Five lines, fewer on a lower page (the carousel's top shows below); a text
                    // that ends within a couple more lines is shown whole (Theme.descriptionSlack).
                    readonly property int base: about.viewHeight < 850 ? Theme.descriptionLinesShort
                                              : about.viewHeight < 1000 ? Theme.descriptionLinesMedium
                                              : Theme.descriptionLines
                    readonly property int slack: about.viewHeight < 850 ? 1 : Theme.descriptionSlack
                    readonly property int lines: about.expanded ? 1000 : (descriptionEnd.cut ? base : base + slack)
                    width: about.descriptionWidth
                    role: "bodyLarge"
                    text: descriptionEnd.cut ? descriptionEnd.shortText : full
                    wrapMode: Text.Wrap
                    maximumLineCount: lines
                    elide: Text.ElideRight
                    Accessible.role: Accessible.StaticText
                    Accessible.name: full
                }
                // Where the shown lines end, cut there by hand: Qt's own "…" came right after a
                // sentence's full stop when a line ended with one ("store.…" read as four dots,
                // the design review 06.12.2026). The same words laid out unseen (an editor's
                // layout can say which character ends a line), and the shown text ends with the
                // last whole word of the last line, without its punctuation, and an "…". Qt's
                // own elision stays as a net for the rare line our cut makes a little longer.
                TextEdit {
                    id: descriptionEnd
                    readonly property bool cut: !about.expanded && text !== ""
                                                && lineCount > description.base + description.slack
                    readonly property string shortText: {
                        if (!cut)
                            return text
                        const lineH = contentHeight / Math.max(1, lineCount)
                        const end = positionAt(width, (description.base - 0.5) * lineH)
                        const words = text.substring(0, end).replace(/[\s.,;:!?…。、，！？]+$/, "")
                        return words + "…"
                    }
                    visible: false
                    width: description.width
                    readOnly: true
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.Wrap
                    renderType: description.renderType
                    font: description.font
                    text: description.full
                    Accessible.ignored: true
                }
                Button {
                    id: moreButton
                    // Its label stands on the text's edge: the button's own side padding hangs
                    // out to the left (the design review 10.12.2026: 12 px off the text).
                    x: -leading
                    visible: about.descriptionCut || about.expanded
                    variant: "text"
                    label: about.expanded
                           //% "Show less"
                           ? qsTrId("game.about.less")
                           //% "Show more"
                           : qsTrId("game.about.more")
                    Accessible.name: label
                    onClicked: about.expanded = !about.expanded
                }
            }

            // Who made it, who published it, when it came out: each as wide as its own text (a long
            // one wraps at Theme.aboutFactMaxWidth), all the same gap apart (the author, 02.12.2026:
            // equal thirds left a hole after a short name and none after a long one); a fact that
            // does not fit beside the others goes to the next line.
            // The genres as chips come first on that line, centred on it (they go on their own
            // line when they do not fit beside the facts). Each item carries the gap after it
            // (`factPad`): the lines of a wrapped row stand only a small spacer apart.
            Flow {
                id: factsFlow
                readonly property real factPad: Theme.aboutFactGap - spacing
                width: parent.width
                spacing: Theme.space200
                visible: about.facts.length > 0 || genresBox.visible
                Item {
                    id: genresBox
                    readonly property var list: about.info ? (about.info.genres || []).slice(0, 20) : []
                    // The chips side by side, as wide as the line at most (worked out again as the
                    // chips are made: `made` counts them).
                    property int made: 0
                    readonly property real chipsWidth: {
                        let w = made * 0
                        for (let i = 0; i < chips.count; ++i) {
                            const c = chips.itemAt(i)
                            if (c)
                                w += c.implicitWidth + (i > 0 ? genres.spacing : 0)
                        }
                        return w
                    }
                    readonly property Item firstFact: factsRepeater.count > 0 ? factsRepeater.itemAt(0) : null
                    visible: list.length > 0
                    width: Math.min(factsFlow.width, Math.ceil(chipsWidth) + factsFlow.factPad)
                    height: Math.max(genres.height, firstFact ? firstFact.height : 0)
                    Flow {
                        id: genres
                        width: parent.width - factsFlow.factPad
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 8
                        Accessible.role: Accessible.List
                        //% "Genres"
                        Accessible.name: qsTrId("game.about.genres")
                        Repeater {
                            id: chips
                            model: genresBox.list
                            onItemAdded: genresBox.made += 1
                            delegate: InfoChip {
                                required property string modelData
                                label: Format.genre(modelData)
                                width: Math.min(implicitWidth, genres.width)
                                Accessible.role: Accessible.StaticText
                                Accessible.name: label
                            }
                        }
                    }
                }
                Repeater {
                    id: factsRepeater
                    model: about.facts
                    delegate: Column {
                        id: fact
                        required property var modelData
                        rightPadding: factsFlow.factPad
                        width: Math.ceil(Math.min(Math.max(factLabel.implicitWidth, factValue.implicitWidth),
                                                  Theme.aboutFactMaxWidth, factsFlow.width - rightPadding)) + rightPadding
                        spacing: 4
                        Accessible.role: Accessible.StaticText
                        Accessible.name: modelData.label + ": " + modelData.value
                        M3Text {
                            id: factLabel
                            width: fact.width - fact.rightPadding
                            role: "labelMedium"
                            color: Theme.contentSurfaceVariant
                            text: fact.modelData.label
                            elide: Text.ElideRight
                            Accessible.ignored: true
                        }
                        M3Text {
                            id: factValue
                            width: fact.width - fact.rightPadding
                            role: "bodyLarge"
                            text: fact.modelData.value
                            wrapMode: Text.Wrap
                            maximumLineCount: 4
                            elide: Text.ElideRight
                            Accessible.ignored: true
                        }
                    }
                }
            }
        }

        // The trailers and screenshots: a carousel under the words and the ledger, across the
        // content, its ribbon on to the page's edge.
        GameShots {
            id: media
            y: Math.max(words.height, about.asideBottom) + Theme.space300
            width: Math.max(about.width, about.span)
            bleed: about.bleed
            viewHeight: about.viewHeight
            visible: about.shots.length > 0
            backend: about.backend
            gameId: about.gameId
            lang: about.lang
            list: about.shots
            // A muted preview in the large slot: only while trailers play by themselves (the
            // setting, no less motion) and the viewer is closed (one video at a time).
            previews: Theme.videoAllowed && !Theme.videoSuspended && about.shell !== null && !about.shell.mediaViewer.open
            onOpenShot: index => about.openViewer(index)
            onReveal: item => about.reveal(item)
        }

        // The PC it needs: minimum and recommended, side by side when both fit.
        Column {
            id: requirements
            y: (media.visible ? media.y + media.height : words.height) + Theme.space500
            width: about.width
            spacing: 12
            visible: about.minLines.length > 0 || about.recLines.length > 0
            readonly property bool both: about.minLines.length > 0 && about.recLines.length > 0
            readonly property bool sideBySide: both && width >= 2 * 260 + 16
            readonly property real blockWidth: sideBySide ? Math.floor((width - 16) / 2) : width

            M3Text {
                role: "titleMedium"
                //% "System requirements"
                text: qsTrId("game.about.requirements")
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }
            Flow {
                width: parent.width
                spacing: 16
                RequirementBlock {
                    id: minBlock
                    visible: about.minLines.length > 0
                    width: requirements.blockWidth
                    lines: about.minLines
                    //% "Minimum"
                    title: qsTrId("game.about.minimum")
                    // Side by side, the two are as tall as the taller one.
                    height: requirements.sideBySide ? Math.max(implicitHeight, recBlock.implicitHeight) : implicitHeight
                }
                RequirementBlock {
                    id: recBlock
                    visible: about.recLines.length > 0
                    width: requirements.blockWidth
                    lines: about.recLines
                    //% "Recommended"
                    title: qsTrId("game.about.recommended")
                    height: requirements.sideBySide ? Math.max(implicitHeight, minBlock.implicitHeight) : implicitHeight
                }
            }
        }
    }

    // One set of requirements on a soft container: its title, then each line as a small name
    // over its value.
    component RequirementBlock: Item {
        id: block
        property string title: ""
        property var lines: []
        implicitHeight: blockColumn.height + 40
        Accessible.role: Accessible.Grouping
        Accessible.name: title

        Surface {
            anchors.fill: parent
            role: "surfaceContainerLow"
            radius: Theme.cornerLarge
        }
        Column {
            id: blockColumn
            x: 20
            y: 20
            width: block.width - 40
            spacing: 12
            M3Text {
                width: parent.width
                role: "labelLarge"
                color: Theme.primary
                text: block.title
                elide: Text.ElideRight
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }
            Repeater {
                model: block.lines
                delegate: Column {
                    id: line
                    required property var modelData
                    width: blockColumn.width
                    spacing: 2
                    Accessible.role: Accessible.StaticText
                    Accessible.name: modelData.key !== "" ? modelData.key + ": " + modelData.value : modelData.value
                    M3Text {
                        width: parent.width
                        visible: line.modelData.key !== ""
                        role: "labelMedium"
                        color: Theme.contentSurfaceVariant
                        text: line.modelData.key
                        elide: Text.ElideRight
                        Accessible.ignored: true
                    }
                    M3Text {
                        width: parent.width
                        role: "bodyMedium"
                        text: line.modelData.value
                        wrapMode: Text.Wrap
                        Accessible.ignored: true
                    }
                }
            }
        }
    }
}
