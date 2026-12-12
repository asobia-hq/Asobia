pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Effects

// M3 Expressive navigation rail with both forms: collapsed (96 px, label under the icon) and
// expanded (labels beside icons; replaces the navigation drawer in M3 Expressive). The menu
// button morphs one into the other on a spatial spring. The active indicator of a newly
// selected destination grows out of its centre (spatial-fast, a little bounce).
Item {
    id: rail

    property int current: 0
    property bool expanded: false
    // The app's destinations, [{ icon, label }], and every text the rail shows: the kit
    // knows no words of its own (strings are translated by the app with qsTrId).
    property var destinations: []
    // Continue: the last played game. Not shown without one.
    property bool continueShown: false
    property string continueTitle: ""
    // Its cover (a URL).
    property string continueCover: ""
    property string continueLabel: ""
    // What the tooltip and screen readers say: the game and its time played.
    property string continueTip: ""
    property string expandTip: ""
    property string collapseTip: ""
    property string lightThemeTip: ""
    property string darkThemeTip: ""
    property string settingsTip: ""
    // Index the settings button navigates to (the app decides what it opens).
    property int settingsIndex: destinations.length
    // The settings are open: the settings button is lit. They are no destination of the list
    // (they come over whichever one is current), so `current` stays where it is.
    property bool settingsOpen: false
    // Downloads, at the top of the bottom group while there is a download or news of one
    // nobody has seen yet. Collapsed: a round button, `download` in a ring of the progress of
    // all downloads by bytes; a count badge from two downloads on, an error badge ("!") for a
    // failure not seen yet; all done and not seen: `download_done` without a ring. Expanded:
    // a pill as the settings', `jobsTitle` over `jobsLabel` ("2 games · 34 %"). The group
    // grows upward, so the destinations and Continue stay where they are; only the gap
    // between the groups gives way (`fit`).
    property bool jobsShown: false
    // 0..1 (below 0: not known yet), bumped `jobsTick` per daemon tick (kit ProgressMotion).
    property real jobsProgress: 0
    property int jobsTick: 0
    property int jobsCount: 0
    property int jobsFailed: 0
    property bool jobsDone: false
    // Every download waits (queued, paused, waiting for the network): the ring in `outline`.
    property bool jobsWaiting: false
    property string jobsTitle: ""
    property string jobsLabel: ""
    // What the tooltip and screen readers say: "Downloads, 2 games, 34 percent".
    property string jobsTip: ""
    // The window is unloaded or hidden: the ring does not move.
    property bool jobsFrozen: false
    // Frozen, or the window hidden or minimised: Downloads comes, goes and changes without a
    // frame (its ring, colours and badge land at once).
    readonly property bool jobsStill: jobsFrozen || !Window.window || !Window.window.visible
                                      || Window.window.visibility === Window.Minimized
    signal jobsClicked()
    readonly property real e: Math.max(0, Math.min(1.08, morph.value))
    // True while the rail grows or shrinks.
    readonly property bool moving: morph.moving
    // The collapsed rail is M3's 96 px, or wider when a destination's label would not fit
    // under its icon (its bold form, with `labelMargin` on each side): the labels are never
    // cut (Russian "Библиотека" and "Сохранения" were, 27.11.2026). Measured from the texts
    // as they are set, so a language or a font with wider letters widens the rail.
    readonly property real labelMargin: 6
    readonly property real collapsedWidth: Math.max(96, Math.ceil(labelMeasure.widest + 2 * labelMargin))
    Column {
        id: labelMeasure
        visible: false
        readonly property real widest: {
            let w = 0
            for (let i = 0; i < labelRepeater.count; i++) {
                const t = labelRepeater.itemAt(i)
                if (t)
                    w = Math.max(w, t.implicitWidth)
            }
            return w
        }
        Repeater {
            id: labelRepeater
            model: rail.destinations
            delegate: M3Text {
                required property var modelData
                role: "labelMedium"
                emphasized: true
                text: modelData.label
            }
        }
    }
    readonly property real expandedWidth: 232

    // Fitting the window's height: no two parts ever overlap. A short window first takes the
    // room from the gaps (above the destinations 36 down to 12 px, below the bottom buttons
    // 20 down to 12, between the destinations and those buttons at least 12); that is enough
    // down to the window's minimum height (600 px) with the Continue cover and four
    // destinations. Shorter still (a screen smaller than the window, or more destinations),
    // the destinations scroll between the continue button and the bottom buttons. Only they do: the empty parts above and
    // below keep moving the window (WindowFrame's drag areas).
    readonly property real minGap: 12
    readonly property real fullTopGap: 36
    readonly property real fullBottomMargin: 20
    readonly property real headBottom: fab.visible ? fab.y + fab.height : menu.y + menu.height
    // 1 with the full gaps, 0 with the smallest (minGap for each of the three). The bottom
    // group's height counts Downloads too, so it takes its room from the gaps first.
    readonly property real fit: Math.max(0, Math.min(1,
        (height - headBottom - items.height - foot.height - 3 * minGap)
        / (fullTopGap + fullBottomMargin + minGap - 3 * minGap)))
    // True when the destinations do not fit and scroll.
    readonly property bool destinationsScroll: destinationsView.interactive

    signal navigate(int index)
    signal continueRequested()
    signal themeToggled()

    width: collapsedWidth + (expandedWidth - collapsedWidth) * e
    activeFocusOnTab: false

    Spring {
        id: morph
        motion: "spatialDefault"
        epsilon: 0.002
        target: rail.expanded ? 1 : 0
    }

    // Brand mark (BrandMark.qml), the one decorative shape of the shell.
    Item {
        id: brand
        x: (rail.collapsedWidth - width) / 2 + (20 - (rail.collapsedWidth - width) / 2) * rail.e
        y: 20
        width: 40
        height: 40
        BrandMark {
            anchors.fill: parent
            lift: brandHover.value
        }
        Spring {
            id: brandHover
            motion: "spatialFast"
            target: brandHoverHandler.hovered ? 1 : 0
        }
        HoverHandler {
            id: brandHoverHandler
        }
    }
    M3Text {
        x: brand.x + brand.width + 12
        anchors.verticalCenter: brand.verticalCenter
        role: "titleLarge"
        weight: Theme.weightBrand
        widthAxis: 112
        text: "Asobia"
        opacity: Math.max(0, Math.min(1, rail.e * 2 - 1))
        visible: opacity > 0.01
    }

    IconButton {
        id: menu
        tipBeside: true
        x: (rail.collapsedWidth - size) / 2 + (16 - (rail.collapsedWidth - size) / 2) * rail.e
        y: 76
        size: 48
        icon: rail.expanded ? "menu_open" : "menu"
        tip: rail.expanded ? rail.collapseTip : rail.expandTip
        onClicked: rail.expanded = !rail.expanded
    }

    // Continue: the last played game, as a small cover with a play badge in its corner. Under
    // the pointer (or the keyboard's focus) the cover grows a little on a spring and a play
    // button shows in its middle; the tooltip names the game and its time played. In the
    // expanded rail it is a row: the cover, the game's name and "Continue". Without a last
    // game it is not there at all (and the destinations move up).
    Item {
        id: fab
        readonly property real coverW: Theme.railCoverWidth
        readonly property real coverH: Math.round(coverW * 1.5)
        readonly property bool hot: fabHover.hovered || (activeFocus && Theme.keyboard)
        readonly property bool pressed: fabTap.pressed
        readonly property alias cover: coverBox
        x: (rail.collapsedWidth - coverW) / 2 + (16 - (rail.collapsedWidth - coverW) / 2) * rail.e
        y: 136
        height: coverH
        width: coverW + (rail.width - 32 - coverW) * Math.max(0, Math.min(1, rail.e))
        visible: rail.continueShown
        activeFocusOnTab: visible
        Accessible.role: Accessible.Button
        Accessible.name: rail.continueTip
        Accessible.onPressAction: rail.continueRequested()

        Spring {
            id: fabGrow
            motion: "spatialFast"
            epsilon: 0.001
            target: fab.pressed ? 0.98 : (fab.hot && !Theme.reducedMotion ? Theme.railCoverGrow : 1)
        }
        Spring {
            id: fabHot
            motion: "effectsDefault"
            target: fab.hot ? 1 : 0
        }

        // The row's container in the expanded rail (none in the collapsed one).
        Surface {
            id: fabRow
            anchors.fill: parent
            anchors.margins: -4
            role: "surfaceContainerHigh"
            radius: Theme.cornerLarge
            opacity: Math.max(0, Math.min(1, rail.e * 2 - 1))
            visible: opacity > 0.01
        }
        StateLayer {
            anchors.fill: fabRow
            radius: Theme.cornerLarge
            color: Theme.contentSurface
            hovered: fabHover.hovered && rail.e > 0.5
            pressed: fab.pressed && rail.e > 0.5
            pressX: fabTap.point.pressPosition.x + 4
            pressY: fabTap.point.pressPosition.y + 4
        }

        Item {
            id: coverBox
            width: fab.coverW
            height: fab.coverH
            scale: fabGrow.value
            RectangularShadow {
                anchors.fill: parent
                radius: Theme.cornerSmall
                offset.y: 1 + 2 * fabHot.value
                blur: 4 + 6 * fabHot.value
                color: Theme.alpha(Theme.shadow, 0.3)
            }
            RoundedImage {
                anchors.fill: parent
                visible: rail.continueCover !== ""
                source: rail.continueCover
                radius: Theme.cornerSmall
                decodeWidth: Math.round(fab.coverW * 2)
            }
            // The badge in the corner, at rest; under the pointer the play button in the
            // middle takes over.
            Rectangle {
                width: 20
                height: 20
                radius: width / 2
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.margins: 3
                color: Theme.primaryContainer
                opacity: 1 - fabHot.value
                visible: opacity > 0.01
                Icon {
                    anchors.centerIn: parent
                    name: "play_arrow"
                    filled: true
                    size: Theme.iconBadge
                    color: Theme.contentPrimaryContainer
                }
            }
            Rectangle {
                width: 32
                height: 32
                radius: width / 2
                anchors.centerIn: parent
                color: Theme.primaryContainer
                opacity: fabHot.value
                scale: Theme.reducedMotion ? 1 : 0.6 + 0.4 * fabHot.value
                visible: opacity > 0.01
                Icon {
                    anchors.centerIn: parent
                    name: "play_arrow"
                    filled: true
                    color: Theme.contentPrimaryContainer
                }
            }
            FocusRing {
                targetRadius: Theme.cornerSmall
                shown: fab.activeFocus && Theme.keyboard && rail.e < 0.5
            }
        }
        // The row's words: the game, and what pressing does.
        Column {
            x: fab.coverW + 12
            anchors.verticalCenter: parent.verticalCenter
            width: Math.max(0, fab.width - x - 4)
            spacing: 2
            opacity: Math.max(0, Math.min(1, rail.e * 2 - 1))
            visible: opacity > 0.01
            M3Text {
                width: parent.width
                role: "titleSmall"
                text: rail.continueTitle
                wrapMode: Text.Wrap
                maximumLineCount: 2
                elide: Text.ElideRight
            }
            M3Text {
                width: parent.width
                role: "labelMedium"
                emphasized: true
                text: rail.continueLabel
                color: Theme.primary
                elide: Text.ElideRight
            }
        }
        FocusRing {
            target: fabRow
            x: fabRow.x - gap - thickness
            y: fabRow.y - gap - thickness
            targetRadius: Theme.cornerLarge
            shown: fab.activeFocus && Theme.keyboard && rail.e >= 0.5
        }
        Tooltip {
            text: rail.continueTip
            shown: fabHover.hovered
            beside: true
        }
        HoverHandler {
            id: fabHover
            cursorShape: Qt.PointingHandCursor
        }
        TapHandler {
            id: fabTap
            // Takes the press for itself (the rail's empty parts move the window).
            gesturePolicy: TapHandler.ReleaseWithinBounds
            onTapped: rail.continueRequested()
        }
        Keys.onReturnPressed: rail.continueRequested()
        Keys.onSpacePressed: rail.continueRequested()
    }

    // The destinations. They scroll only when they do not fit (see `fit` above); then they are
    // clipped, the wheel and a drag scroll them, and the keyboard's focus brings its
    // destination into view. Otherwise this is a plain column.
    Flickable {
        id: destinationsView
        y: rail.headBottom + rail.minGap + (rail.fullTopGap - rail.minGap) * rail.fit
        width: rail.width
        height: Math.max(0, Math.min(items.height, foot.y - rail.minGap - y))
        contentWidth: width
        contentHeight: items.height
        interactive: contentHeight > height + 0.5
        clip: interactive
        boundsBehavior: Flickable.StopAtBounds
        onHeightChanged: keepInBounds()
        onContentHeightChanged: keepInBounds()
        function keepInBounds() {
            contentY = Math.max(0, Math.min(contentY, contentHeight - height))
        }
        function reveal(item) {
            if (item.y < contentY)
                contentY = item.y
            else if (item.y + item.height > contentY + height)
                contentY = item.y + item.height - height
        }

        Column {
            id: items
            width: rail.width
            spacing: 4 + 0 * rail.e
            Repeater {
                id: destinationRepeater
                model: rail.destinations
                delegate: Item {
                    id: item
                    required property var modelData
                    required property int index
                    readonly property bool selected: rail.current === index
                    readonly property real h: 64 + (56 - 64) * Math.min(1, rail.e)
                    readonly property Item label: underLabel
                    width: rail.width
                    height: h
                    activeFocusOnTab: true
                    Accessible.role: Accessible.PageTab
                    Accessible.name: modelData.label
                    Accessible.checkable: true
                    Accessible.checked: selected
                    Accessible.onPressAction: rail.navigate(index)
                    onActiveFocusChanged: if (activeFocus) destinationsView.reveal(item)

                    Spring {
                        id: sel
                        motion: "spatialFast"
                        epsilon: 0.003
                        target: item.selected ? 1 : 0
                    }

                    readonly property real ex: Math.min(1, rail.e)
                    readonly property real indW: 56 + (rail.width - 24 - 56) * ex
                    readonly property real indH: 32 + (56 - 32) * ex
                    readonly property real indX: (rail.collapsedWidth - 56) / 2 + (12 - (rail.collapsedWidth - 56) / 2) * ex

                    // Hover / press layer covers the whole indicator slot.
                    Item {
                        id: slot
                        x: item.indX
                        width: item.indW
                        height: item.indH
                        Rectangle {
                            // Active indicator: grows out of its centre when selected.
                            anchors.centerIn: parent
                            width: parent.width * Math.max(0, sel.value)
                            height: parent.height
                            radius: height / 2
                            color: Theme.secondaryContainer
                            visible: sel.value > 0.01
                        }
                        StateLayer {
                            radius: height / 2
                            color: item.selected ? Theme.contentSecondaryContainer : Theme.contentSurfaceVariant
                            hovered: itemHover.hovered
                            pressed: itemTap.pressed
                            pressX: itemTap.point.pressPosition.x - slot.x
                            pressY: itemTap.point.pressPosition.y
                        }
                        Icon {
                            x: 16 + (16 - 16) * item.ex
                            anchors.verticalCenter: parent.verticalCenter
                            name: item.modelData.icon
                            filled: item.selected
                            color: item.selected ? Theme.contentSecondaryContainer : Theme.contentSurfaceVariant
                        }
                        M3Text {
                            x: 56
                            anchors.verticalCenter: parent.verticalCenter
                            role: "labelLarge"
                            emphasized: item.selected
                            text: item.modelData.label
                            color: item.selected ? Theme.contentSecondaryContainer : Theme.contentSurfaceVariant
                            opacity: Math.max(0, Math.min(1, rail.e * 2 - 1))
                            visible: opacity > 0.01
                        }
                        FocusRing {
                            targetRadius: slot.height / 2
                            shown: item.activeFocus && Theme.keyboard
                        }
                    }
                    // Under the icon in the collapsed rail: centred in the rail's whole width,
                    // which is made wide enough for the longest label (`collapsedWidth`).
                    M3Text {
                        id: underLabel
                        x: rail.labelMargin
                        width: rail.collapsedWidth - 2 * rail.labelMargin
                        horizontalAlignment: Text.AlignHCenter
                        y: 36
                        role: "labelMedium"
                        emphasized: item.selected
                        text: item.modelData.label
                        color: item.selected ? Theme.contentSurface : Theme.contentSurfaceVariant
                        opacity: Math.max(0, 1 - rail.e * 2)
                        visible: opacity > 0.01
                    }

                    HoverHandler {
                        id: itemHover
                        cursorShape: Qt.PointingHandCursor
                    }
                    TapHandler {
                        id: itemTap
                        onTapped: rail.navigate(item.index)
                    }
                    Keys.onPressed: event => {
                        if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                            rail.navigate(item.index)
                            event.accepted = true
                        }
                    }
                }
            }
        }
    }

    // The bottom buttons. Collapsed: the theme above the settings, two round buttons. Expanded:
    // one row, the settings as a pill with its name (like the destinations) and the theme as a
    // small round button beside it, with no name of its own (the author, 01.12.2026). Both move
    // between the two forms with the rail (`e`).
    Item {
        id: foot
        readonly property real collapsedX: (rail.collapsedWidth - 48) / 2
        readonly property real pillWidth: rail.expandedWidth - 24 - 48 - 8
        // The room Downloads takes above the theme and the settings: its button (48 round,
        // a 56 pill expanded) and a gap, as it comes in.
        readonly property real jobsRoom: (Theme.space600 + Theme.space100 * rail.e + Theme.space100)
                                         * Math.max(0, Math.min(1, jobsIn.value))
        anchors.bottom: parent.bottom
        anchors.bottomMargin: rail.minGap + (rail.fullBottomMargin - rail.minGap) * rail.fit
        width: rail.width
        height: jobsRoom + 48 + 8 + 48 + (56 - 104) * rail.e

        Spring {
            id: jobsIn
            motion: "spatialDefault"
            epsilon: 0.002
            target: rail.jobsShown ? 1 : 0
            onTargetChanged: if (Theme.reducedMotion || rail.jobsStill) snap()
        }
        Connections {
            target: rail
            function onJobsStillChanged() {
                if (rail.jobsStill)
                    jobsIn.snap()
            }
        }

        // Downloads: a round button collapsed, a pill expanded (as the settings below).
        Item {
            id: jobsButton
            readonly property real appear: Math.max(0, Math.min(1, jobsIn.value))
            readonly property bool ringShown: !(rail.jobsDone && rail.jobsCount === 0)
            readonly property color content: Theme.contentSurfaceVariant
            x: foot.collapsedX + (Theme.space150 - foot.collapsedX) * rail.e
            y: 0
            width: Theme.space600 + (rail.expandedWidth - 2 * Theme.space150 - Theme.space600) * rail.e
            height: Theme.space600 + Theme.space100 * rail.e
            scale: Theme.reducedMotion ? 1 : 0.8 + 0.2 * appear
            opacity: appear
            visible: appear > 0.01
            enabled: rail.jobsShown
            activeFocusOnTab: rail.jobsShown
            Accessible.role: Accessible.Button
            Accessible.name: rail.jobsTip
            Accessible.onPressAction: rail.jobsClicked()
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                    rail.jobsClicked()
                    event.accepted = true
                }
            }
            StateLayer {
                radius: height / 2
                color: jobsButton.content
                hovered: jobsHover.hovered
                pressed: jobsTap.pressed
                focused: jobsButton.activeFocus && Theme.keyboard
                pressX: jobsTap.point.pressPosition.x
                pressY: jobsTap.point.pressPosition.y
            }
            // The ring and the icon in it: the whole button collapsed; expanded, a smaller ring
            // centred on the icon column, so the label beside it keeps its air.
            Item {
                id: jobsGlyph
                readonly property real ring: Theme.railJobRing + (Theme.railJobRingExpanded - Theme.railJobRing) * rail.e
                x: Theme.space100 * rail.e
                anchors.verticalCenter: parent.verticalCenter
                width: ring
                height: ring
                CircularProgress {
                    id: jobsRing
                    anchors.fill: parent
                    size: jobsGlyph.ring
                    standalone: false
                    visible: jobsButton.ringShown
                    progress: rail.jobsProgress
                    tick: rail.jobsTick
                    waiting: rail.jobsWaiting
                    failed: rail.jobsFailed > 0 && rail.jobsCount === 0
                    frozen: rail.jobsFrozen
                }
                Icon {
                    id: jobsIcon
                    anchors.centerIn: parent
                    name: jobsButton.ringShown ? "download" : "download_done"
                    size: jobsButton.ringShown ? Theme.iconSmall : Theme.iconMedium
                    color: jobsButton.content
                }
                // A count from two downloads on, or "!" for a failure not seen yet: on the icon's
                // top trailing corner (M3), not on the ring's edge.
                Badge {
                    x: jobsIcon.x + jobsIcon.width - Theme.space100
                    y: jobsIcon.y - height + Theme.space100
                    z: 110
                    still: rail.jobsStill
                    text: rail.jobsFailed > 0 ? "!" : rail.jobsCount >= 2 ? String(rail.jobsCount) : ""
                    role: rail.jobsFailed > 0 ? "error" : "primary"
                    contentRole: rail.jobsFailed > 0 ? "contentError" : "contentPrimary"
                }
            }
            Column {
                x: Theme.space700
                width: Math.max(0, parent.width - x - Theme.space150)
                anchors.verticalCenter: parent.verticalCenter
                opacity: Math.max(0, Math.min(1, rail.e * 2 - 1))
                visible: opacity > 0.01
                M3Text {
                    width: parent.width
                    role: "labelLarge"
                    text: rail.jobsTitle
                    color: Theme.contentSurface
                    elide: Text.ElideRight
                }
                M3Text {
                    width: parent.width
                    role: "labelMedium"
                    text: rail.jobsLabel
                    color: rail.jobsFailed > 0 ? Theme.error : jobsButton.content
                    elide: Text.ElideRight
                    font.features: ({ "tnum": 1 })
                }
            }
            FocusRing {
                targetRadius: jobsButton.height / 2
                shown: jobsButton.activeFocus && Theme.keyboard
            }
            Tooltip {
                text: rail.jobsTip
                shown: jobsHover.hovered && rail.e < 0.5
                beside: true
            }
            HoverHandler {
                id: jobsHover
                cursorShape: Qt.PointingHandCursor
            }
            TapHandler {
                id: jobsTap
                // Takes the press for itself (the rail's empty parts move the window).
                gesturePolicy: TapHandler.ReleaseWithinBounds
                onTapped: rail.jobsClicked()
            }
        }

        IconButton {
            id: themeButton
            tipBeside: true
            size: 48
            x: foot.collapsedX + (rail.width - 12 - 48 - foot.collapsedX) * rail.e
            y: foot.jobsRoom + 4 * rail.e
            icon: Theme.dark ? "light_mode" : "dark_mode"
            tip: Theme.dark ? rail.lightThemeTip : rail.darkThemeTip
            onClicked: rail.themeToggled()
        }
        // The settings: a round button that grows into a named pill. Lit while the settings
        // are open (`settingsOpen`; they are no destination of the list above).
        Item {
            id: settingsButton
            readonly property bool selected: rail.settingsOpen
            x: foot.collapsedX + (12 - foot.collapsedX) * rail.e
            y: foot.jobsRoom + 56 * (1 - rail.e)
            width: 48 + (foot.pillWidth - 48) * rail.e
            height: 48 + 8 * rail.e
            activeFocusOnTab: true
            Accessible.role: Accessible.Button
            Accessible.name: rail.settingsTip
            Accessible.checkable: true
            Accessible.checked: selected
            Accessible.onPressAction: rail.navigate(rail.settingsIndex)
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                    rail.navigate(rail.settingsIndex)
                    event.accepted = true
                }
            }
            Spring {
                id: settingsSel
                motion: "spatialFast"
                epsilon: 0.003
                target: settingsButton.selected ? 1 : 0
            }
            readonly property color content: selected ? Theme.contentSecondaryContainer : Theme.contentSurfaceVariant
            // The lit indicator grows out of its centre, as the destinations' does.
            Rectangle {
                anchors.centerIn: parent
                width: parent.width * Math.max(0, settingsSel.value)
                height: parent.height
                radius: height / 2
                color: Theme.secondaryContainer
                visible: settingsSel.value > 0.01
            }
            StateLayer {
                radius: height / 2
                color: settingsButton.content
                hovered: settingsHover.hovered
                pressed: settingsTap.pressed
                pressX: settingsTap.point.pressPosition.x
                pressY: settingsTap.point.pressPosition.y
            }
            Icon {
                x: 12 + 4 * rail.e
                anchors.verticalCenter: parent.verticalCenter
                name: "settings"
                filled: settingsButton.selected
                color: settingsButton.content
            }
            M3Text {
                x: 56
                width: Math.max(0, parent.width - x - 12)
                anchors.verticalCenter: parent.verticalCenter
                role: "labelLarge"
                emphasized: settingsButton.selected
                text: rail.settingsTip
                color: settingsButton.content
                // A long word ("Einstellungen") gets smaller type before it is cut.
                fontSizeMode: Text.HorizontalFit
                minimumPixelSize: 10
                elide: Text.ElideRight
                opacity: Math.max(0, Math.min(1, rail.e * 2 - 1))
                visible: opacity > 0.01
            }
            FocusRing {
                targetRadius: settingsButton.height / 2
                shown: settingsButton.activeFocus && Theme.keyboard
            }
            // The name beside it only while the rail is collapsed: expanded, the pill says it.
            Tooltip {
                text: rail.settingsTip
                shown: settingsHover.hovered && rail.e < 0.5
                beside: true
            }
            HoverHandler {
                id: settingsHover
                cursorShape: Qt.PointingHandCursor
            }
            TapHandler {
                id: settingsTap
                // Takes the press for itself (the rail's empty parts move the window).
                gesturePolicy: TapHandler.ReleaseWithinBounds
                onTapped: rail.navigate(rail.settingsIndex)
            }
        }
    }

    // Downloads' button and its ring (for the smoke test).
    readonly property alias jobsItem: jobsButton
    readonly property alias jobsRingItem: jobsRing

    // A destination's item (for the smoke test), or null.
    function destinationItem(index) {
        return destinationRepeater.itemAt(index)
    }

    // Every part of the rail that is shown, top to bottom, as { name, item, rect }: the rect
    // in the rail's coordinates, a scrolling destination's cut to what shows of it. For checks
    // (the smoke test makes sure no two of them overlap at any window height).
    function shownParts() {
        const parts = [{ name: "brand", item: brand }, { name: "menu", item: menu }, { name: "continue", item: fab }]
        for (let i = 0; i < destinationRepeater.count; i++)
            parts.push({ name: "destination " + (i + 1), item: destinationRepeater.itemAt(i), scrolls: true })
        parts.push({ name: "downloads", item: jobsButton }, { name: "theme", item: themeButton },
                   { name: "settings", item: settingsButton })
        const shown = []
        for (const p of parts) {
            if (p.item === null || !p.item.visible)
                continue
            const r = p.item.mapToItem(rail, 0, 0, p.item.width, p.item.height)
            let top = r.y
            let bottom = r.y + r.height
            if (p.scrolls && destinationsView.clip) {
                top = Math.max(top, destinationsView.y)
                bottom = Math.min(bottom, destinationsView.y + destinationsView.height)
            }
            if (bottom - top > 0.5)
                shown.push({ name: p.name, item: p.item, rect: Qt.rect(r.x, top, r.width, bottom - top) })
        }
        return shown
    }
}
