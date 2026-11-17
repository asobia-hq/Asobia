pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Shapes
import Asobia.Kit
import Asobia.App

// The library page: headline, sort buttons and filter chips over a grid of game cards, with
// the search bar on top. (From the prototype's Main.qml; the shell keeps the state.)
Item {
    id: page

    // The window (Main.qml): state shared by cards, the game page and this page.
    required property var shell
    required property var backend
    // Side margin of the content pane.
    required property real side

    readonly property alias grid: grid
    readonly property alias search: search
    readonly property bool scrolling: grid.moving || scrollSpring.running

    GridView {
        id: grid
        anchors.fill: parent
        anchors.topMargin: 88
        focus: true
        activeFocusOnTab: true
        clip: true
        //% "Games"
        Accessible.name: qsTrId("library.grid")
        Accessible.role: Accessible.List

        readonly property real gap: 24
        readonly property real target: Math.max(148, Math.min(220, width / 9.5))
        readonly property int columns: Math.max(2, Math.floor((width - 2 * page.side + gap) / (target + gap)))
        readonly property real cardW: Math.floor((width - 2 * page.side - (columns - 1) * gap) / columns)
        readonly property real cardH: Math.round(cardW * 1.5) + 54
        leftMargin: page.side
        rightMargin: page.side - gap
        topMargin: 0
        bottomMargin: 40
        cellWidth: cardW + gap
        cellHeight: cardH + gap + 8
        model: page.backend
        reuseItems: true
        cacheBuffer: Math.round(cellHeight)
        boundsBehavior: Flickable.StopAtBounds
        flickDeceleration: 2600
        maximumFlickVelocity: 5200
        pixelAligned: true
        keyNavigationWraps: false
        currentIndex: 0
        highlightFollowsCurrentItem: false

        header: Item {
            width: grid.width - 2 * page.side
            height: 148
            Row {
                id: headline
                y: 4
                spacing: 16
                M3Text {
                    id: title
                    role: "displaySmall"
                    sizeOverride: Theme.pageTitleSize
                    weight: 760
                    widthAxis: 112
                    text: search.query !== ""
                          //% "Search"
                          ? qsTrId("library.search_title")
                          //% "Library"
                          : qsTrId("library.title")
                    font.letterSpacing: -0.4
                    Accessible.role: Accessible.Heading
                    Accessible.name: text
                }
                M3Text {
                    anchors.baseline: title.baseline
                    role: "titleLarge"
                    color: Theme.contentSurfaceVariant
                    text: Format.games(page.backend.count)
                }
            }
            Flow {
                y: 72
                width: parent.width
                spacing: 12
                ButtonGroup {
                    options: [
                        //% "By name"
                        { icon: "sort_by_alpha", label: qsTrId("library.sort.name") },
                        //% "Recent"
                        { icon: "history", label: qsTrId("library.sort.recent") },
                        //% "Most played"
                        { icon: "timer", label: qsTrId("library.sort.playtime") }
                    ]
                    current: page.shell.sort
                    onActivated: index => page.shell.setSort(index)
                }
                Item { width: 12; height: 40 }
                Row {
                    height: 40
                    spacing: 8
                    FilterChip {
                        anchors.verticalCenter: parent.verticalCenter
                        label: "Steam"
                        selected: page.shell.chipSteam
                        onToggled: { page.shell.chipSteam = !page.shell.chipSteam; page.shell.applyFilter() }
                    }
                    FilterChip {
                        anchors.verticalCenter: parent.verticalCenter
                        //% "Installed"
                        label: qsTrId("library.chip.installed")
                        icon: "download_done"
                        selected: page.shell.chipInstalled
                        onToggled: { page.shell.chipInstalled = !page.shell.chipInstalled; page.shell.applyFilter() }
                    }
                    FilterChip {
                        anchors.verticalCenter: parent.verticalCenter
                        //% "This month"
                        label: qsTrId("library.chip.month")
                        icon: "calendar_month"
                        selected: page.shell.chipRecent
                        onToggled: { page.shell.chipRecent = !page.shell.chipRecent; page.shell.applyFilter() }
                    }
                }
            }
        }

        delegate: GameCard {
            shell: page.shell
            cardWidth: grid.cardW
        }

        onCurrentIndexChanged: if (Theme.keyboard && activeFocus) ensureVisible(currentIndex)
        function ensureVisible(i) {
            const before = contentY
            positionViewAtIndex(i, GridView.Contain)
            const after = contentY
            if (Math.abs(after - before) < 1)
                return
            contentY = before
            scrollSpring.value = before
            scrollSpring.velocity = 0
            scrollSpring.target = after
            scrollSpring.kick()
        }
        Keys.onPressed: event => {
            const nav = [Qt.Key_Left, Qt.Key_Right, Qt.Key_Up, Qt.Key_Down, Qt.Key_PageUp, Qt.Key_PageDown,
                         Qt.Key_Home, Qt.Key_End]
            if (nav.indexOf(event.key) >= 0) {
                Theme.keyboard = true
                event.accepted = false
                return
            }
            if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                Theme.keyboard = true
                if (currentItem)
                    page.shell.openDetail(currentItem)
                event.accepted = true
                return
            }
            if (event.text.length === 1 && event.text.trim() !== "" && !(event.modifiers & Qt.ControlModifier)) {
                search.typeIntoSearch(event.text)
                event.accepted = true
            }
        }

        // Thin scroll indicator, only while moving.
        Rectangle {
            parent: grid
            x: grid.width - 8
            width: 4
            radius: Theme.cornerHairline
            color: Theme.outline
            readonly property real ratio: grid.height / Math.max(1, grid.contentHeight + grid.topMargin + grid.bottomMargin + 148)
            height: Math.max(40, grid.height * ratio)
            y: Math.max(0, (grid.contentY - grid.originY) * ratio)
            opacity: barFade.value
            visible: ratio < 1 && opacity > 0.01
            Spring {
                id: barFade
                motion: "effectsSlow"
                target: page.scrolling ? 0.8 : 0
            }
        }
    }
    // Keyboard-driven scrolling glides on a spring instead of jumping.
    Spring {
        id: scrollSpring
        motion: "spatialDefault"
        epsilon: 0.5
        onValueChanged: if (running) grid.contentY = value
    }

    // Nothing matched: say so and offer the way back.
    EmptyState {
        anchors.fill: grid
        anchors.topMargin: 148
        visible: page.backend.count === 0 && page.backend.total > 0
        shape: "softBurst"
        icon: "search"
        title: search.query !== ""
               //% "No games match “%1”"
               ? qsTrId("library.empty.query_title").arg(search.query)
               //% "Nothing matches these filters"
               : qsTrId("library.empty.filters_title")
        body: search.query !== ""
              //% "Check the spelling or clear the filters"
              ? qsTrId("library.empty.query_body")
              //% "Turn one of the filters off and the games come back"
              : qsTrId("library.empty.filters_body")
        //% "Reset filters"
        action: qsTrId("library.empty.reset")
        onActionTriggered: page.shell.resetFilters()
    }

    // Top bar: the search sits on the pane; once the grid scrolls under it, the bar takes the
    // surface-container tone (the M3 "scrolled app bar" cue).
    Shape {
        id: topBar
        width: page.width
        height: 88
        preferredRendererType: Shape.CurveRenderer
        readonly property bool lifted: grid.contentY - grid.originY > 4
        Spring {
            id: barTone
            motion: "effectsDefault"
            target: topBar.lifted ? 1 : 0
        }
        ShapePath {
            strokeWidth: -1
            strokeColor: "transparent"
            fillColor: Theme.over(Theme.surface, Theme.surfaceContainer, barTone.value)
            PathRectangle {
                width: topBar.width
                height: topBar.height
                topLeftRadius: Theme.cornerExtraLarge
                topRightRadius: Theme.cornerExtraLarge
            }
        }
    }
    SearchBar {
        id: search
        x: page.side - 8
        y: 16
        restWidth: Math.min(520, page.width * 0.42)
        focusWidth: Math.min(720, page.width * 0.6)
        //% "Search the library"
        placeholder: qsTrId("library.search.placeholder")
        //% "Clear"
        clearTip: qsTrId("library.search.clear")
        onQueryChanged: page.shell.searchChanged()
        onLeaveDown: grid.forceActiveFocus()
    }
    Row {
        anchors.right: parent.right
        anchors.rightMargin: page.side - 8
        y: 20
        spacing: 4
        IconButton {
            size: 48
            icon: "palette"
            //% "Dynamic scheme variant"
            tip: qsTrId("shell.palette")
            onClicked: page.shell.cycleVariant()
        }
        IconButton {
            size: 48
            icon: Theme.dark ? "light_mode" : "dark_mode"
            tip: Theme.dark
                 //% "Light theme (Ctrl+T)"
                 ? qsTrId("shell.theme_light_shortcut")
                 //% "Dark theme (Ctrl+T)"
                 : qsTrId("shell.theme_dark_shortcut")
            onClicked: Theme.setDark(!Theme.dark, true)
        }
    }
}
