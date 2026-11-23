pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Effects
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
    // The platform's spelling of the search shortcut (Ctrl+F, or Cmd+F on macOS).
    property string findHint: ""
    // Room kept free at the right end of the top bar (the window buttons sit there).
    property real trailingInset: 0

    // ---- the grid's layout, in steps
    //
    // The column count and the card width come from the page width, quantised: the card width
    // is a multiple of `cardWidthStep`, and what is left of a row stays on the right. The grid
    // takes a new layout as one step: the cards fly to their new places and change size on
    // springs (GameCard), the same motion as after a filter change. A step that comes alone
    // (maximise, snap, the rail growing) is taken at once. While the width keeps changing (a
    // live resize) the steps are taken at most once per Theme.layoutStep, each from the latest
    // width, so the grid follows the window without ever relaying out its cards per pixel.
    // Covers keep a constant size and only scale (GameCard): an image-filled Shape must never
    // change size every frame (it leaks in Qt 6.11 and 6.12, spike S1).
    readonly property real cardWidthStep: 4
    // The width the layout is chosen for: the page's own, or (from the shell) the width it has
    // once the rail is still.
    property real layoutWidth: width
    property var layout: ({ columns: 2, cardW: 148 })
    function layoutFor(w, side) {
        const gap = Theme.gridGap
        const target = Math.max(148, Math.min(220, w / 9.5))
        const room = w - 2 * side
        const columns = Math.max(2, Math.floor((room + gap) / (target + gap)))
        const exact = (room - (columns - 1) * gap) / columns
        return { columns: columns, cardW: Math.max(cardWidthStep, Math.floor(exact / cardWidthStep) * cardWidthStep) }
    }
    // Takes the layout for the current width now. True when it changed.
    function takeLayout() {
        const next = layoutFor(layoutWidth, side)
        if (next.columns === layout.columns && next.cardW === layout.cardW)
            return false
        if (cards.count > 0)
            shell.allowReflow()
        layout = next
        return true
    }
    function widthMoved() {
        if (layoutWidth <= 0)
            return
        if (layoutStep.running) {
            layoutStep.pending = true
            return
        }
        takeLayout()
        layoutStep.start()
    }
    onLayoutWidthChanged: widthMoved()
    onSideChanged: widthMoved()
    Component.onCompleted: layout = layoutFor(layoutWidth, side)
    Timer {
        id: layoutStep
        property bool pending: false
        interval: Theme.layoutStep
        onTriggered: {
            if (!pending)
                return
            pending = false
            page.takeLayout()
            restart()
        }
    }

    readonly property bool loadingShown: loading.visible
    readonly property bool failureShown: failure.visible
    readonly property bool noGamesShown: noGames.visible

    readonly property alias grid: cards
    readonly property alias search: search
    // The headline, the sort buttons and the Filters button above the cards, as laid out.
    readonly property real headerHeight: cards.headerItem ? cards.headerItem.height : 0
    readonly property Item headerControls: cards.headerItem ? cards.headerItem.controls : null
    readonly property Item filtersButton: cards.headerItem ? cards.headerItem.filtersButton : null
    // The item with the keyboard focus now and the one before it (see the grid's
    // onCurrentItemChanged).
    readonly property Item focused: Window.activeFocusItem
    property Item focusNow: null
    property Item focusBefore: null
    onFocusedChanged: {
        focusBefore = focusNow
        focusNow = focused
    }
    // The keyboard focus to the cards (the current one). The grid's forceActiveFocus() alone
    // would give it back to whatever in the grid had it last, the header's buttons included.
    function focusCards() {
        cards.forceActiveFocus()
        if (cards.currentItem)
            cards.currentItem.forceActiveFocus()
    }
    function inHeader(item) {
        for (let p = item; p; p = p.parent)
            if (p === cards.headerItem)
                return true
        return false
    }
    readonly property alias topBar: topBar
    readonly property alias barButtons: buttons
    readonly property bool scrolling: cards.moving || scrollSpring.running || gliding || scrollBar.dragging
    readonly property bool gliding: glide.running
    readonly property alias scrollBar: scrollBar
    // The grid's position when it is scrolled to the top (its content starts below the top bar).
    readonly property real scrollTop: cards.originY - cards.topMargin
    // ... and to the end: the header, the rows and both margins are the content (the header
    // sits above the first row, so originY is minus its height).
    readonly property real scrollEnd: Math.max(scrollTop, scrollTop + cards.topMargin + headerHeight
                                                          + cards.contentHeight + cards.bottomMargin - cards.height)
    function clampScroll(y) {
        return Math.max(scrollTop, Math.min(scrollEnd, y))
    }
    // To the top, without motion. (GridView's positionViewAtBeginning() leaves out the top
    // margin: the headline would stay under the top bar.)
    function scrollToTop() {
        stopGlides()
        cards.contentY = scrollTop
    }
    function stopGlides() {
        scrollSpring.stop()
        glide.stop()
        cards.cancelFlick()
    }
    // At once to `y` (a dragged thumb, a touchpad's pixels).
    function scrollTo(y) {
        stopGlides()
        cards.contentY = clampScroll(y)
    }

    // ---- the wheel
    //
    // Qt's Flickable turns a wheel notch into a flick: the first notch of a turn scrolls the
    // system's lines times 24 px (72 px, a quarter of a row of cards), every further notch a
    // flick whose speed is the notch over the time since the one before, so the distance per
    // notch swings with how fast the wheel turns (a few px to a screen), and a touchpad's or a
    // high-resolution wheel's small steps come out as jerks. The wheel is taken here instead:
    // a notch is `wheelStep` px, added to the target of one spring (`glide`), so quick notches
    // add up and the grid glides to the sum without a flick of its own; a precision touchpad's
    // pixels (pixelDelta) move the grid 1:1, the touchpad brings its own momentum. Ctrl and the
    // other modifiers are left alone (Qt's handling still gets them).
    readonly property int wheelLines: Qt.styleHints.wheelScrollLines
    // "One screen at a time" in the system settings comes as no lines or very many.
    readonly property real wheelStep: wheelLines > 0 && wheelLines <= 20
                                      ? wheelLines * Theme.wheelLine
                                      : Math.max(Theme.wheelLine, cards.height - cards.topMargin - Theme.wheelLine)
    readonly property real glideTarget: glide.running ? glide.target : cards.contentY
    // Glides to `y` on the scroll spring; a glide on its way takes the new target and keeps
    // its speed.
    function glideTo(y) {
        scrollSpring.stop()
        cards.cancelFlick()
        if (!glide.running) {
            glide.value = cards.contentY
            glide.velocity = 0
        }
        glide.target = clampScroll(y)
        glide.kick()
    }
    function wheelBy(angle, pixels) {
        if (pixels !== 0)
            scrollTo(cards.contentY - pixels)
        else if (angle !== 0)
            glideTo(glideTarget - angle / 120 * wheelStep)
    }
    // A page (the view below the top bar, less a line) towards `y`, never past it: a press on
    // the scrollbar's track.
    function pageTowards(y) {
        const from = glideTarget
        const step = Math.max(Theme.wheelLine, cards.height - cards.topMargin - Theme.wheelLine)
        glideTo(y > from ? Math.min(y, from + step) : Math.max(y, from - step))
    }
    Spring {
        id: glide
        motion: "scroll"
        epsilon: 0.5
        onValueChanged: if (running) cards.contentY = page.clampScroll(value)
        onSettled: cards.contentY = page.clampScroll(target)
    }
    // Something scrolled in under the top bar: the bar's pills then stand out with a shadow.
    readonly property bool underBar: cards.contentY > scrollTop + 1

    // The grid fills the page's height; the top bar floats over it, and the cards scroll on
    // under the search bar and the buttons (there is no band or clip below the bar).
    //
    // Its width comes from the layout, not from the page. GridView counts its columns itself,
    // as floor((width - leftMargin - rightMargin) / cellWidth), and only when its width or
    // its cellWidth changes, never when a margin does. A right margin bound to the live width
    // (as it was) was always one change behind: when the width changed, GridView counted with
    // the old margin, so a narrower frame counted a column less, and with nothing changing
    // afterwards the grid kept one column too few (two cards and an empty third in a 715 px
    // pane, 18.11.2026). Now the width holds the layout's columns and half a cell more: the
    // count is the layout's whatever order the bindings update in, with the side margin a
    // step behind and however the floating point rounds. It changes only with the layout, so
    // between two steps of a live resize the grid never counts again on its own. It is as wide
    // as the page or a little wider (the content pane clips), so flicks and the wheel reach it
    // up to the right edge.
    GridView {
        id: cards
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        width: page.side + (columns + 0.5) * cellWidth
        focus: true
        activeFocusOnTab: true
        clip: true
        //% "Games"
        Accessible.name: qsTrId("library.grid")
        Accessible.role: Accessible.List

        readonly property real gap: Theme.gridGap
        readonly property int columns: page.layout.columns
        readonly property real cardW: page.layout.cardW
        readonly property real cardH: Math.round(cardW * 1.5) + Theme.cardTextHeight
        leftMargin: page.side
        topMargin: Theme.topBarHeight
        bottomMargin: 40
        cellWidth: cardW + gap
        cellHeight: cardH + gap + 8
        model: page.backend
        reuseItems: true
        cacheBuffer: Math.round(cellHeight)
        boundsBehavior: Flickable.StopAtBounds
        // A drag or a flick of the grid takes over from a glide.
        onMovementStarted: page.stopGlides()
        // The wheel without modifiers (see wheelBy).
        WheelHandler {
            target: null
            orientation: Qt.Vertical
            acceptedModifiers: Qt.NoModifier
            onWheel: event => page.wheelBy(event.angleDelta.y, event.pixelDelta.y)
        }
        flickDeceleration: 2600
        maximumFlickVelocity: 5200
        pixelAligned: true
        keyNavigationWraps: false
        currentIndex: 0
        highlightFollowsCurrentItem: false

        // The header's height comes from its laid-out controls: when the sort buttons and
        // the Filters button wrap to a second line (a narrow window, a long translation), the
        // first row of cards moves down with them.
        header: Item {
            id: header
            readonly property alias controls: controls
            readonly property alias filtersButton: filtersButton
            width: page.width - 2 * page.side
            height: controls.y + controls.height + 36
            Row {
                id: headline
                y: 4
                spacing: 16
                M3Text {
                    id: title
                    role: "displaySmall"
                    sizeOverride: Theme.pageTitleSize
                    weight: Theme.weightPageTitle
                    widthAxis: 112
                    text: search.query !== ""
                          //% "Search"
                          ? qsTrId("library.search_title")
                          //% "Library"
                          : qsTrId("library.title")
                    font.letterSpacing: Theme.pageTitleTracking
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
                id: controls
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
                // The filters live in a sheet (parts/FilterSheet.qml); the badge counts the
                // ones in force.
                Button {
                    id: filtersButton
                    variant: "tonal"
                    icon: "tune"
                    //% "Filters"
                    label: qsTrId("library.filters")
                    badge: page.shell.filters.length > 0 ? String(page.shell.filters.length) : ""
                    Accessible.name: page.shell.filters.length > 0
                                     //% "Filters, %n on"
                                     ? qsTrId("library.filters_on", page.shell.filters.length)
                                     : label
                    onClicked: page.shell.openFilters()
                }
            }
        }

        delegate: GameCard {
            shell: page.shell
            cardWidth: cards.cardW
        }

        // Qt's item views give the focus to the current card whenever it changes, also when
        // a filter or sort change replaced it while the focus was on a control in the header
        // (the Filters button after the filter sheet, the sort buttons): it goes back there.
        // Only a card that has the focus itself (keyboard navigation) scrolls into view: rows
        // inserted or removed before the current card move its index but not the card, and
        // following that index scrolled a big library through thousands of cards.
        onCurrentItemChanged: {
            const before = page.focusBefore
            if (currentItem && page.focusNow === currentItem && before && page.inHeader(before))
                before.forceActiveFocus()
            if (Theme.keyboard && currentItem && currentItem.activeFocus)
                ensureVisible(currentIndex)
        }
        // Scrolls the card at `i` into view on a spring, or at once with `jump`.
        function ensureVisible(i, jump) {
            page.stopGlides()
            const before = contentY
            positionViewAtIndex(i, GridView.Contain)
            // Contain counts the strip under the top bar as visible: a card there goes lower,
            // out from under the bar.
            // The first row shows the headline above it too.
            const item = itemAtIndex(i)
            if (i < columns)
                contentY = page.scrollTop
            else if (item && item.y < contentY + topMargin)
                contentY = Math.max(page.scrollTop, item.y - topMargin)
            const after = contentY
            if (jump || Math.abs(after - before) < 1)
                return
            contentY = before
            scrollSpring.value = before
            scrollSpring.velocity = 0
            scrollSpring.target = after
            scrollSpring.kick()
        }
        // Keys: arrows move (GridView), Home/End/PageUp/PageDown jump, Enter opens the game
        // page, Ctrl+Enter plays, typing starts a search.
        Keys.onPressed: event => {
            const arrows = [Qt.Key_Left, Qt.Key_Right, Qt.Key_Up, Qt.Key_Down]
            if (arrows.indexOf(event.key) >= 0) {
                Theme.keyboard = true
                event.accepted = false
                return
            }
            const jumps = [Qt.Key_Home, Qt.Key_End, Qt.Key_PageUp, Qt.Key_PageDown]
            if (jumps.indexOf(event.key) >= 0) {
                Theme.keyboard = true
                currentIndex = page.jumpTarget(event.key)
                event.accepted = true
                return
            }
            const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
            if (enter && (event.modifiers & Qt.ControlModifier)) {
                Theme.keyboard = true
                if (currentItem)
                    page.shell.play({ gameId: currentItem.gameId, name: currentItem.name })
                event.accepted = true
                return
            }
            if (enter) {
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
    }

    // The scrollbar, in the part of the page below the top bar, at the page's right edge (the
    // grid may reach a little past it), inside the side margin: no card reaches into it.
    GridScrollBar {
        id: scrollBar
        grid: cards
        page: page
        z: 1
        width: Math.min(16, page.side)
        x: page.width - width
        y: cards.topMargin
        height: cards.height - cards.topMargin
    }
    // Where Home, End, PageUp and PageDown move the current card.
    function jumpTarget(key) {
        const n = cards.count
        if (n === 0)
            return 0
        const step = cards.columns * Math.max(1, Math.floor((cards.height - cards.topMargin) / cards.cellHeight))
        switch (key) {
        case Qt.Key_Home: return 0
        case Qt.Key_End: return n - 1
        case Qt.Key_PageUp: return Math.max(0, cards.currentIndex - step)
        default: return Math.min(n - 1, cards.currentIndex + step)
        }
    }

    // Keyboard-driven scrolling glides on a spring instead of jumping.
    Spring {
        id: scrollSpring
        motion: "spatialDefault"
        epsilon: 0.5
        onValueChanged: if (running) cards.contentY = value
    }

    // Nothing matched: say so and offer the way back.
    EmptyState {
        anchors.fill: parent
        anchors.topMargin: Theme.topBarHeight + page.headerHeight
        visible: page.backend.count === 0 && page.backend.total > 0 && page.backend.status !== "connecting"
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

    // The page below the top bar.
    Item {
        id: belowBar
        anchors.fill: parent
        anchors.topMargin: Theme.topBarHeight
    }

    // While the library is on its way.
    LoadingIndicator {
        id: loading
        anchors.centerIn: belowBar
        visible: page.backend.status === "connecting" && page.backend.total === 0
        contained: true
        size: 64
        //% "Loading the library"
        label: qsTrId("library.loading")
    }

    // The library could not be loaded: say why in words, and offer to try again.
    EmptyState {
        id: failure
        anchors.fill: parent
        anchors.topMargin: Theme.topBarHeight + page.headerHeight
        visible: page.backend.status === "failed" && page.backend.total === 0
        shape: "softBurst"
        icon: "info"
        //% "The library could not be loaded"
        title: qsTrId("library.failed.title")
        body: Format.errorKind(page.backend.errorKind)
        //% "Try again"
        action: qsTrId("library.failed.retry")
        onActionTriggered: page.backend.load()
    }

    // A library without games.
    EmptyState {
        id: noGames
        anchors.fill: parent
        anchors.topMargin: Theme.topBarHeight + page.headerHeight
        visible: page.backend.status === "ready" && page.backend.total === 0
        shape: "cookie12"
        icon: "stadia_controller"
        //% "No games yet"
        title: qsTrId("library.empty.none_title")
        //% "Games from Steam and the games you add yourself will show up here."
        body: qsTrId("library.empty.none_body")
    }

    // ---- the top bar: the search bar and the buttons float over the grid
    //
    // No band of its own: the cards scroll on under it and show around the pills. Once
    // something has scrolled in under the bar, the pills cast a soft shadow, and the buttons on
    // the right get a pill of their own (they have no container at rest), so both stay
    // readable over covers. The bar is the window's drag area too (Main.qml): its empty parts
    // move the window, the pills and buttons stay the app's. It takes the hover from what lies
    // under it, so a card half under the bar does not light up through it.
    Item {
        id: topBar
        width: page.width
        height: Theme.topBarHeight
        HoverHandler {
            blocking: true
        }
        Spring {
            id: barLift
            motion: "effectsDefault"
            target: page.underBar ? 1 : 0
        }
        RectangularShadow {
            x: search.x
            y: search.y
            width: search.width
            height: search.height
            radius: search.height / 2
            offset.y: 2
            blur: 10
            color: Theme.alpha(Theme.shadow, 0.3 * barLift.value)
            visible: barLift.value > 0.01
        }
        RectangularShadow {
            x: buttonsPill.x
            y: buttonsPill.y
            width: buttonsPill.width
            height: buttonsPill.height
            radius: buttonsPill.radius
            offset.y: 2
            blur: 10
            color: Theme.alpha(Theme.shadow, 0.3 * barLift.value)
            visible: barLift.value > 0.01
        }
        Surface {
            id: buttonsPill
            role: "surfaceContainerHigh"
            x: buttons.x - 4
            y: search.y
            width: buttons.width + 8
            height: search.height
            radius: height / 2
            opacity: barLift.value
            visible: opacity > 0.01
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
            shortcutHint: page.findHint
            //% "Esc"
            leaveHint: qsTrId("library.search.leave_hint")
            onQueryChanged: page.shell.searchChanged()
            onLeaveDown: page.focusCards()
        }
        Row {
            id: buttons
            anchors.right: parent.right
            anchors.rightMargin: page.side - 8 + page.trailingInset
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
                onClicked: page.shell.toggleTheme()
            }
        }
    }
}
