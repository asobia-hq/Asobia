pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The game page's tabs, under the hero: About (what the store says), History (the sessions
// Asobia saw) and Saves (the game's save copies). M3 Expressive primary tabs: the labels, and
// an indicator under the chosen one (no rule under the row) that slides to the next on the spatial spring, stretching
// on the way (its leading edge a little quicker, as the settings' list does); hover and press
// layers, and the focus ring. The chosen tab's content fades and slides in on a spring (at once
// with less motion).
//
// Each tab's content is made, and asks the daemon, only when it is first shown for this game;
// an answer for another game is ignored. The page keeps this whole part only while it shows
// (Game.qml), so a closed page costs nothing and asks nothing.
//
// Keyboard: the row is one tab stop; Left and Right (Home, End) choose the tab, as a click
// does; Tab then goes into the content.
FocusScope {
    id: tabs

    required property var backend
    required property var shell
    property var game: null
    // The daemon's play state of the game (History asks again when a session ends).
    property string playState: "idle"
    // The chosen tab: "about", "history" or "saves".
    property string current: "about"
    // The language of the store's text: the window's (a tag such as "en", "ru", "pt-BR").
    property string lang: "en"
    // A click or a key chose a tab (the page remembers it).
    signal chosen(string key)
    // History's calendar period as the page remembers it ("" until one is chosen), and a
    // chip choosing another.
    property string historyPeriod: ""
    signal historyPeriodChosen(string key)
    // An item of a tab to scroll into view (the page's scroller does it).
    signal reveal(Item item)
    // Where the page's top bar ends as the page scrolls (one spacer below it), in the tabs'
    // coordinates: History's divided columns stick to it (GameHistory's `stickAt`).
    property real stickAt: -1e9
    // The page divides each tab into two columns `gap` apart (extra-large, the page's
    // PaneLayout); otherwise every block spans the tabs' width.
    property bool divided: false
    property real gap: Theme.paneSpacer
    // About's carousel (GameAbout): its width from the tabs' left edge, how far its ribbon runs
    // on past that, where the ledger beside the tabs ends (in the tabs' coordinates; 0 when it
    // stands below them), and the page's height.
    property real mediaSpan: width
    property real mediaBleed: 0
    property real asideBottom: 0
    property real viewHeight: 800
    // Each ask of the daemon (the smoke test counts them).
    property int asks: 0

    readonly property string gameId: game ? game.gameId : ""
    readonly property var keys: ["about", "history", "saves"]
    readonly property int currentIndex: Math.max(0, keys.indexOf(current))
    readonly property alias bar: bar
    readonly property alias indicator: indicator
    readonly property alias aboutPane: aboutPane
    readonly property alias historyPane: historyPane
    readonly property alias savesPane: savesPane
    readonly property Item currentPane: [aboutPane, historyPane, savesPane][currentIndex]

    implicitHeight: body.y + body.height

    function title(key) {
        switch (key) {
        //% "About"
        case "about": return qsTrId("game.tab.about")
        //% "History"
        case "history": return qsTrId("game.tab.history")
        }
        //% "Saves"
        return qsTrId("game.tab.saves")
    }
    // The tab item at `index` (the smoke test clicks it).
    function tabAt(index) {
        return tabItems.itemAt(index)
    }
    // Esc: closes an open question in a tab (Put back in Saves). False when there was none.
    function dismiss() {
        const saves = savesPane.item
        return saves !== null && saves.copies.dismiss()
    }
    function go(index) {
        const i = Math.max(0, Math.min(keys.length - 1, index))
        if (keys[i] !== current)
            chosen(keys[i])
    }

    // ---- the row of tabs
    Item {
        id: bar
        width: tabs.width
        height: 48
        activeFocusOnTab: true
        focus: true
        Accessible.role: Accessible.PageTabList
        //% "Game sections"
        Accessible.name: qsTrId("game.tabs")

        Keys.onLeftPressed: {
            Theme.keyboard = true
            tabs.go(tabs.currentIndex - 1)
        }
        Keys.onRightPressed: {
            Theme.keyboard = true
            tabs.go(tabs.currentIndex + 1)
        }
        Keys.onPressed: event => {
            if (event.key === Qt.Key_Home) {
                tabs.go(0)
                event.accepted = true
            } else if (event.key === Qt.Key_End) {
                tabs.go(tabs.keys.length - 1)
                event.accepted = true
            }
        }

        // No rule under the row (the author, 03.12.2026): a rule the width of the content met the
        // hover layer, which reaches past the first label, mid-tile, and a long line sat badly
        // beside the column on the right, whose rules stand only between its rows. The
        // indicator alone marks the chosen tab.
        Row {
            id: labels
            // The first label lines up with the content's left edge; its hover layer reaches
            // a little past it.
            x: -tabs.pad
            height: parent.height
            Repeater {
                id: tabItems
                model: tabs.keys
                onItemAdded: bar.made += 1
                onItemRemoved: bar.made -= 1
                delegate: Item {
                    id: tabItem
                    required property string modelData
                    required property int index
                    readonly property bool selected: tabs.currentIndex === index
                    readonly property alias labelItem: label
                    width: label.implicitWidth + 2 * tabs.pad
                    height: labels.height
                    Accessible.role: Accessible.PageTab
                    Accessible.name: label.text
                    Accessible.checkable: true
                    Accessible.checked: selected
                    Accessible.onPressAction: tabs.go(index)

                    Spring {
                        id: tone
                        motion: "effectsDefault"
                        target: tabItem.selected ? 1 : 0
                    }
                    StateLayer {
                        radius: Theme.cornerMedium
                        color: tabItem.selected ? Theme.primary : Theme.contentSurface
                        hovered: hover.hovered
                        pressed: tap.pressed
                        pressX: tap.point.pressPosition.x
                        pressY: tap.point.pressPosition.y
                    }
                    M3Text {
                        id: label
                        anchors.centerIn: parent
                        role: "titleMedium"
                        text: tabs.title(tabItem.modelData)
                        color: Theme.over(Theme.contentSurfaceVariant, Theme.primary, tone.value)
                        Accessible.ignored: true
                    }
                    FocusRing {
                        targetRadius: Theme.cornerMedium
                        shown: bar.activeFocus && Theme.keyboard && tabItem.selected
                    }
                    HoverHandler {
                        id: hover
                        cursorShape: Qt.PointingHandCursor
                    }
                    TapHandler {
                        id: tap
                        gesturePolicy: TapHandler.ReleaseWithinBounds
                        onTapped: tabs.go(tabItem.index)
                    }
                }
            }
        }

        // The indicator under the chosen label: 3 px, its top corners round. Its edges ride
        // springs of their own; the edge in the direction of travel moves first, so it
        // stretches on the way and gathers again.
        // The tabs made so far: the row is made asynchronously (the page's Loader), and the
        // Repeater's count comes before its items.
        property int made: 0
        readonly property Item chosenItem: made > tabs.currentIndex ? tabItems.itemAt(tabs.currentIndex) : null
        readonly property real targetLeft: chosenItem ? labels.x + chosenItem.x + tabs.pad : 0
        readonly property real targetRight: chosenItem ? labels.x + chosenItem.x + chosenItem.width - tabs.pad : 0
        // Placed once the row is laid out: a new tab slides there, anything else (the first
        // layout, other words after a language switch) puts it there at once. Both edges change
        // together, so the placing waits for the end of the event (Qt.callLater).
        property int placedIndex: -1
        onTargetLeftChanged: Qt.callLater(place)
        onTargetRightChanged: Qt.callLater(place)
        function place() {
            if (!chosenItem)
                return
            const slide = placedIndex >= 0 && placedIndex !== tabs.currentIndex && tabs.visible && !Theme.reducedMotion
            const right = tabs.currentIndex > placedIndex
            leftEdge.stiffness = Theme.springs[right ? "spatialDefault" : "spatialFast"][0]
            rightEdge.stiffness = Theme.springs[right ? "spatialFast" : "spatialDefault"][0]
            placedIndex = tabs.currentIndex
            leftEdge.target = targetLeft
            rightEdge.target = targetRight
            if (!slide) {
                leftEdge.snap()
                rightEdge.snap()
            }
        }
        Spring {
            id: leftEdge
            motion: "spatialDefault"
            epsilon: 0.3
        }
        Spring {
            id: rightEdge
            motion: "spatialDefault"
            epsilon: 0.3
        }
        Rectangle {
            id: indicator
            x: leftEdge.value
            width: Math.max(Theme.cornerExtraSmall * 2, rightEdge.value - leftEdge.value)
            height: 3
            anchors.bottom: parent.bottom
            topLeftRadius: Math.min(Theme.cornerExtraSmall, height)
            topRightRadius: Math.min(Theme.cornerExtraSmall, height)
            color: Theme.primary
            visible: bar.chosenItem !== null
        }
        Component.onCompleted: Qt.callLater(place)
    }
    readonly property real pad: 16

    // ---- the chosen tab's content
    Item {
        id: body
        y: bar.height + Theme.space400
        width: tabs.width
        height: tabs.currentPane.implicitHeight

        TabPane {
            id: aboutPane
            shown: tabs.current === "about"
            wanted: tabs.gameId
            content: Component {
                GameAbout {
                    backend: tabs.backend
                    span: tabs.mediaSpan
                    bleed: tabs.mediaBleed
                    asideBottom: Math.max(0, tabs.asideBottom - body.y)
                    viewHeight: tabs.viewHeight
                    shell: tabs.shell
                    gameId: aboutPane.forGame
                    lang: tabs.lang
                    onAsked: tabs.asks += 1
                    onReveal: item => tabs.reveal(item)
                }
            }
        }
        TabPane {
            id: historyPane
            shown: tabs.current === "history"
            wanted: tabs.gameId
            content: Component {
                GameHistory {
                    backend: tabs.backend
                    divided: tabs.divided
                    gap: tabs.gap
                    gameId: historyPane.forGame
                    playState: tabs.playState
                    period: tabs.historyPeriod
                    stickAt: tabs.stickAt - body.y
                    onAsked: tabs.asks += 1
                    onPeriodChosen: key => tabs.historyPeriodChosen(key)
                    onReveal: item => tabs.reveal(item)
                }
            }
        }
        TabPane {
            id: savesPane
            shown: tabs.current === "saves"
            wanted: tabs.gameId
            content: Component {
                GameSaves {
                    backend: tabs.backend
                    divided: tabs.divided
                    gap: tabs.gap
                    shell: tabs.shell
                    gameId: savesPane.forGame
                    protection: tabs.game ? tabs.game.protection || "" : ""
                    onAsked: tabs.asks += 1
                }
            }
        }
    }

    // Where the last change came from, so the new content slides in from that side.
    property int lastIndex: currentIndex
    onCurrentIndexChanged: {
        const from = lastIndex
        lastIndex = currentIndex
        currentPane.enter(currentIndex > from ? 1 : -1)
    }

    // One tab's content: made the first time it is shown for a game, then kept while the page
    // shows that game (another game while it is hidden drops it: made again, for that game, when
    // shown). Shown, it fades in and slides from the side it comes from; hidden, it fades out
    // fast.
    component TabPane: Item {
        id: pane
        property bool shown: false
        // The page's game, and the game the content is for (follows it while shown).
        property string wanted: ""
        property string forGame: ""
        property Component content: null
        property bool made: false
        readonly property Item item: loader.item
        width: parent ? parent.width : 0
        implicitHeight: loader.item ? loader.item.implicitHeight : 0
        height: implicitHeight
        opacity: fade.value
        visible: opacity > 0.01
        enabled: shown
        transform: Translate { x: slide.value }

        function show() {
            forGame = wanted
            made = true
        }
        Component.onCompleted: if (shown) show()
        onShownChanged: if (shown) show()
        onWantedChanged: {
            if (shown)
                forGame = wanted
            else
                made = false
        }

        function enter(direction) {
            if (Theme.reducedMotion) {
                fade.snap()
                slide.snap()
                return
            }
            slide.from(direction * 40, 0)
        }
        Spring {
            id: fade
            motion: pane.shown ? "effectsDefault" : "effectsFast"
            epsilon: 0.005
            target: pane.shown ? 1 : 0
            onTargetChanged: if (Theme.reducedMotion) snap()
        }
        Spring {
            id: slide
            motion: "spatialDefault"
            epsilon: 0.3
            target: 0
        }
        Loader {
            id: loader
            width: pane.width
            active: pane.shown || pane.made
            sourceComponent: pane.content
        }
    }
}
