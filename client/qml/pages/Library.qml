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
    // Room the shell keeps free at the bottom for its snackbar (Main.qml).
    property real bottomInset: 0

    // ---- the grid's layout: fluid on screen, laid out in steps
    //
    // The column count and the card width come from the page width; at rest the cards fill
    // the row exactly. While the width keeps changing (a live resize), the cards on screen
    // follow it every frame, and the grid itself is laid out again only now and then:
    //
    // - On screen, every card is drawn at the width the row would give it now (`fluidW`):
    //   scaled from its laid-out width, moved sideways by its column's share and down by its
    //   row's share (GameCard's fluid transform), with the row at the top of the view (the
    //   anchor) held in place. One shared number per frame, no relayout, no springs.
    // - The grid is laid out again at most once per Theme.layoutStep, at a card width rounded
    //   down to `cardWidthStep` (a step), and once more at rest at the exact width. The fluid
    //   transform makes up the difference to the pixel, so a step does not show: the cards do
    //   not move when it comes (GameCard skips its glide for it).
    // - A new column count, or a jump of the width (maximise, snap, the rail growing), is a
    //   real change of the picture: the cards fly to their new places and sizes on springs
    //   (GameCard), the same motion as after a filter change. Except while a real drag of the
    //   window runs (shell.liveResize): the cards then jump, not fly, so a drag with several
    //   column changes never leaves them mid-flight (see the live-resize part below).
    //
    // Until 27.11.2026 the steps were all there was: the cards glided on springs into each
    // step, about eight a second, which on a 165 Hz screen looked like a grid moving at a far
    // lower frame rate (the resize bench: the shown card width up to 28 px off the window's,
    // 58 springs running per frame). Covers keep a constant size and only scale (GameCard).
    readonly property real cardWidthStep: 4
    // Pixels of room a column count keeps past its threshold before the grid changes.
    readonly property real columnHysteresis: 12
    // The width the layout is chosen for: the page's own, or (from the shell) the width it has
    // once the rail is still.
    property real layoutWidth: width
    property var layout: ({ columns: 2, cardW: 148 })
    // The layout for width `w`: the exact card width, or with `stepped` one rounded down to a
    // multiple of cardWidthStep (what is left of a row stays on the right).
    function layoutFor(w, side, stepped) {
        const gap = Theme.gridGap
        const target = Math.max(148, Math.min(220, w / 9.5))
        const room = w - 2 * side
        let columns = Math.max(2, Math.floor((room + gap) / (target + gap)))
        // Hysteresis: the count the grid has keeps a few pixels of room past its threshold, so
        // a window edge that jitters by a pixel does not flip every card back and forth.
        const current = layout.columns
        if (columns === current + 1 && room < (current + 1) * (target + gap) - gap + columnHysteresis)
            columns = current
        else if (columns === current - 1 && room > current * (target + gap) - gap - columnHysteresis)
            columns = current
        columns = Math.max(2, columns)
        const exact = (room - (columns - 1) * gap) / columns
        return { columns: columns,
                 cardW: stepped ? Math.max(cardWidthStep, Math.floor(exact / cardWidthStep) * cardWidthStep) : exact }
    }
    // The card width the row has room for now, with the layout's columns, and the row height
    // that goes with it. Set by widthMoved (not a binding: on a jump the cards must take the
    // width they were drawn at, before it changes).
    property real fluidW: 148
    readonly property real fluidCellH: fluidW * 1.5 + Theme.cardTextHeight + Theme.gridGap + 8
    // True while the cards are drawn at fluidW (a live resize); false at rest.
    property bool fluid: false
    // The row held in place while fluid: the one at the top of the view when it began.
    property int anchorRow: 0
    // True while a step lays the grid out (the cards keep their place on screen meanwhile).
    property bool stepping: false

    // Lays the grid out for `next` without a change on screen: the fluid transform makes up
    // for it, and the view keeps the anchor row where it was.
    function stepTo(next) {
        if (next.columns === layout.columns && next.cardW === layout.cardW)
            return
        const before = cards.cellHeight
        stepping = true
        layout = next
        cards.forceLayout()
        const shift = anchorRow * (cards.cellHeight - before)
        if (fluid && shift !== 0)
            cards.contentY += shift
        stepping = false
    }
    // A change the picture shows (new columns, a jump): the cards take what the fluid
    // transform added into their own springs, and fly to the exact layout.
    function jumpTo(next) {
        if (fluid) {
            for (const c of cards.contentItem.children)
                if (c.absorbFluid !== undefined)
                    c.absorbFluid()
            fluid = false
        }
        if (cards.count > 0)
            shell.allowReflow()
        layout = next
        fluidW = next.cardW
    }
    function widthMoved() {
        if (layoutWidth <= 0)
            return
        const stepped = layoutFor(layoutWidth, side, true)
        const exact = layoutFor(layoutWidth, side, false)
        const jump = stepped.columns !== layout.columns || Math.abs(exact.cardW - fluidW) > Theme.layoutJump
        layoutRest.restart()
        if (jump) {
            jumpTo(exact)
            layoutStep.pending = false
            layoutStep.restart()
            return
        }
        if (!fluid) {
            const top = cards.contentY + cards.topMargin
            anchorRow = Math.max(0, Math.floor(top / cards.cellHeight))
            fluid = true
        }
        fluidW = exact.cardW
        if (layoutStep.running) {
            layoutStep.pending = true
            return
        }
        stepTo(stepped)
        layoutStep.start()
    }
    onLayoutWidthChanged: widthMoved()
    onSideChanged: widthMoved()
    Component.onCompleted: {
        layout = layoutFor(layoutWidth, side, false)
        fluidW = layout.cardW
    }
    Timer {
        id: layoutStep
        property bool pending: false
        interval: Theme.layoutStep
        onTriggered: {
            if (!pending)
                return
            pending = false
            page.stepTo(page.layoutFor(page.layoutWidth, page.side, true))
            restart()
        }
    }
    // At rest: the exact layout, drawn as laid out.
    Timer {
        id: layoutRest
        interval: Theme.layoutStep
        onTriggered: {
            layoutStep.stop()
            layoutStep.pending = false
            page.stepTo(page.layoutFor(page.layoutWidth, page.side, false))
            page.fluid = false
        }
    }

    // ---- a real drag of the window (the system's modal move/size loop)
    //
    // While it runs (WindowFrame.liveResize) the cards glide on the fast spring (GameCard
    // reflowMotion): the default glide takes ~340 ms, so through a drag with several column
    // changes the cards were always in flight, and jumping instead looked jerky. The end: a
    // drag that changed the column count since it began lets the cards glide once to the
    // final layout; one that did not leaves them alone, and the usual rest above applies.
    readonly property bool liveResizing: shell.liveResize
    property int liveResizeColumns: -1
    onLiveResizingChanged: {
        if (liveResizing) {
            liveResizeColumns = layout.columns
        } else {
            const changed = liveResizeColumns >= 0 && layout.columns !== liveResizeColumns
            liveResizeColumns = -1
            if (changed) {
                // The glide to the final layout is the rest itself: no step may follow it
                // (a step would move the cards again, now without the fluid transform to
                // hide it), so the pending one is dropped.
                layoutStep.stop()
                layoutStep.pending = false
                jumpTo(layoutFor(layoutWidth, side, false))
            }
        }
    }

    readonly property bool loadingShown: loading.visible
    // The library could not be had, and there is nothing from before to show.
    readonly property bool loadFailed: backend.status === "failed" && backend.total === 0
    readonly property bool failureShown: failure.visible
    readonly property bool noGamesShown: noGames.visible

    readonly property alias grid: cards
    readonly property alias search: search
    // The headline, the sort buttons and the Filters button above the cards, as laid out.
    readonly property real headerHeight: cards.headerItem ? cards.headerItem.height : 0
    readonly property Item headerControls: cards.headerItem ? cards.headerItem.controls : null
    readonly property Item filtersButton: cards.headerItem ? cards.headerItem.filtersButton : null
    readonly property Item activeFilters: cards.headerItem ? cards.headerItem.activeFilters : null
    readonly property Item onDiskChip: cards.headerItem ? cards.headerItem.onDiskChip : null
    // Add a game (parts/AddGame.qml): the system's file dialog for a program or a shortcut.
    readonly property Item addButton: cards.headerItem ? cards.headerItem.addButton : null
    readonly property alias noGamesState: noGames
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
    // under the search bar and the window buttons (there is no band or clip below the bar).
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
        // With room for the snackbar while it shows (Main.qml), so the last row can be
        // scrolled clear of it.
        bottomMargin: 40 + page.bottomInset
        cellWidth: cardW + gap
        cellHeight: cardH + gap + 8
        model: page.backend
        reuseItems: true
        // A sort change is moving the current card and the view by itself (Main.qml, setSort).
        property bool jumping: false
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
            readonly property alias activeFilters: activeFilters
            readonly property alias onDiskChip: onDiskChip
            readonly property alias addButton: addButton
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
                // How many games: only once the library is known. While it loads, or when it
                // could not be had, "0 games" said something untrue (the design review).
                M3Text {
                    anchors.baseline: title.baseline
                    visible: page.backend.total > 0 || page.backend.status === "ready"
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
                // Sorting and filters have nothing to work on when the library could not be
                // had at all (its note below offers Try again).
                ButtonGroup {
                    visible: !page.loadFailed
                    maxWidth: controls.width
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
                    visible: !page.loadFailed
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
                // "On disk": the games that are installed, one press away (the install UI's
                // plan 3.3), off by default. It stands here always, on or off; the sheet has the
                // same filter.
                Item {
                    width: onDiskChip.width
                    height: filtersButton.height
                    visible: !page.loadFailed
                    FilterChip {
                        id: onDiskChip
                        anchors.verticalCenter: parent.verticalCenter
                        selected: page.shell.filters.indexOf("installed") >= 0
                        label: qsTrId("filters.installed")
                        // A drive, not a check: unselected it must not read as already on.
                        icon: "hard_drive"
                        onToggled: page.shell.applyFilters(selected ? page.shell.filters.filter(k => k !== "installed")
                                                                    : page.shell.filters.concat(["installed"]))
                    }
                }
                // The filters in force, each a chip beside the button: they are seen without
                // opening the sheet, and a click on one takes it off (a count on the button alone
                // said which filters were on to nobody, the design review 06.12.2026). "On disk"
                // has its own chip above.
                Repeater {
                    id: activeFilters
                    model: page.loadFailed ? [] : page.shell.filters.filter(key => key !== "installed")
                                                                    .map(key => page.shell.filterSheet.option(key))
                                                                    .filter(o => o !== null)
                    delegate: Item {
                        id: activeFilter
                        required property var modelData
                        readonly property alias chip: chip
                        // As tall as the buttons, the chip in its middle.
                        width: chip.width
                        height: 40
                        FilterChip {
                            id: chip
                            anchors.verticalCenter: parent.verticalCenter
                            selected: true
                            label: activeFilter.modelData.label
                            icon: activeFilter.modelData.icon
                            avatar: activeFilter.modelData.avatar || ""
                            monogram: activeFilter.modelData.monogram || ""
                            //% "Take this filter off"
                            Accessible.description: qsTrId("library.filter_off")
                            onToggled: {
                                const key = activeFilter.modelData.key
                                // The chip goes with its filter: the keyboard goes back to the button.
                                if (chip.activeFocus)
                                    filtersButton.forceActiveFocus()
                                page.shell.applyFilters(page.shell.filters.filter(k => k !== key))
                            }
                        }
                    }
                }
                // A game of your own: a program or its shortcut (it can be dragged onto the
                // window too, parts/AddGame.qml).
                Button {
                    id: addButton
                    visible: page.backend.canAddGames
                    variant: "tonal"
                    icon: "add"
                    //% "Add a game"
                    label: qsTrId("library.add_game")
                    //% "Add a game: pick its .exe or shortcut, or drag it onto the window"
                    Accessible.description: qsTrId("library.add_game_hint")
                    onClicked: page.shell.addGame.pick()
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
            if (Theme.keyboard && !jumping && currentItem && currentItem.activeFocus)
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
    // grid may reach a little past it), inside the side margin: no card reaches into it. It
    // ends where the pane's bottom corner begins to round, so its thumb never draws over the
    // corner (the pane clips as a rectangle); the top bar keeps it clear of the top corner.
    GridScrollBar {
        id: scrollBar
        grid: cards
        page: page
        z: 1
        width: Math.min(16, page.side)
        x: page.width - width
        y: cards.topMargin
        height: cards.height - cards.topMargin - Theme.cornerExtraLarge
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
        body: page.backend.canAddGames
              //% "Games from Steam and Epic Games show up here by themselves. Drag a game's .exe or its shortcut onto the window, and I'll add it too."
              ? qsTrId("library.empty.none_body_drag")
              //% "Games from Steam, Epic Games and the games you add yourself will show up here."
              : qsTrId("library.empty.none_body")
        action: page.backend.canAddGames ? qsTrId("library.add_game") : ""
        onActionTriggered: page.shell.addGame.pick()
    }

    // ---- the top bar: the search bar floats over the grid (the window buttons are the shell's)
    //
    // No band of its own: the cards scroll on under it and show around the pills (the author's
    // call, 04.12.2026: no surface on scroll, unlike other pages' top bars). Once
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
            onTargetChanged: if (Theme.reducedMotion) snap()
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
    }
}
