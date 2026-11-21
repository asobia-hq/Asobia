pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Shapes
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
    property string continueLabel: ""
    property string continueTip: ""
    property string expandTip: ""
    property string collapseTip: ""
    property string lightThemeTip: ""
    property string darkThemeTip: ""
    property string settingsTip: ""
    // Index the settings button navigates to.
    property int settingsIndex: destinations.length
    readonly property real e: Math.max(0, Math.min(1.08, morph.value))
    // True while the rail grows or shrinks.
    readonly property bool moving: morph.moving
    readonly property real collapsedWidth: 96
    readonly property real expandedWidth: 232

    // Fitting the window's height: no two parts ever overlap. A short window first takes the
    // room from the gaps (above the destinations 36 down to 12 px, below the bottom buttons
    // 20 down to 12, between the destinations and those buttons at least 12); that is enough
    // down to the window's minimum height (600 px) with four destinations. Shorter still (a
    // screen smaller than the window, or more destinations), the destinations scroll between
    // the continue button and the bottom buttons. Only they do: the empty parts above and
    // below keep moving the window (WindowFrame's drag areas).
    readonly property real minGap: 12
    readonly property real fullTopGap: 36
    readonly property real fullBottomMargin: 20
    readonly property real headBottom: fab.y + fab.height
    // 1 with the full gaps, 0 with the smallest (minGap for each of the three).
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

    // Brand mark: the logo's "play" spiral on a nine-sided cookie (the logo's cloud has nine
    // bumps too), the one decorative shape of the shell. Drawn as paths, so it needs no font
    // and renders the same everywhere.
    Item {
        id: brand
        x: 28 + (20 - 28) * rail.e
        y: 20
        width: 40
        height: 40
        MorphShape {
            anchors.fill: parent
            from: "cookie9"
            to: "sunny"
            progress: Math.max(0, Math.min(1, brandHover.value))
            rotationDeg: brandHover.value * 20
            color: Theme.primary
        }
        // The spiral of assets/logo/asobia-mark.svg in its own units (centred on 0,0, stroke
        // 11), scaled to the 40 px mark the way the SVG scales it.
        Shape {
            x: 20.8
            y: 20.4
            scale: 0.304
            transformOrigin: Item.TopLeft
            preferredRendererType: Shape.CurveRenderer
            ShapePath {
                fillColor: "transparent"
                strokeColor: Theme.contentPrimary
                strokeWidth: 11
                capStyle: ShapePath.RoundCap
                joinStyle: ShapePath.RoundJoin
                PathSvg {
                    path: "M-26 32 L-26 -26 Q-26 -34 -17.2 -29.2 L27.2 -4.8 Q36 0 27.2 4.8 L-6 23.1 Q-13 26.9 -13 18.9 L-13 -3.9 Q-13 -11.9 -5.9 -8.1 L7 -1"
                }
            }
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
        x: 24 + (16 - 24) * rail.e
        y: 76
        size: 48
        icon: rail.expanded ? "menu_open" : "menu"
        tip: rail.expanded ? rail.collapseTip : rail.expandTip
        onClicked: rail.expanded = !rail.expanded
    }

    // FAB → extended FAB: continue the last played game.
    Item {
        id: fab
        x: 20 + (16 - 20) * rail.e
        y: 136
        height: 56
        width: 56 + (rail.width - 32 - 56) * Math.max(0, rail.e)
        readonly property bool pressed: fabTap.pressed
        activeFocusOnTab: true
        Accessible.role: Accessible.Button
        Accessible.name: rail.continueTip
        Accessible.onPressAction: rail.continueRequested()
        Spring {
            id: fabCorner
            motion: "spatialFast"
            epsilon: 0.05
            target: fab.pressed ? Theme.cornerMedium : Theme.cornerLarge
        }
        RectangularShadow {
            anchors.fill: parent
            radius: fabCorner.value
            offset.y: fabHover.hovered ? 4 : 2
            blur: fabHover.hovered ? 10 : 6
            color: Theme.alpha(Theme.shadow, 0.28)
        }
        Rectangle {
            anchors.fill: parent
            radius: fabCorner.value
            color: Theme.primaryContainer
        }
        StateLayer {
            radius: fabCorner.value
            color: Theme.contentPrimaryContainer
            hovered: fabHover.hovered
            pressed: fab.pressed
            focused: fab.activeFocus && Theme.keyboard
            pressX: fabTap.point.pressPosition.x
            pressY: fabTap.point.pressPosition.y
        }
        Icon {
            x: 16
            anchors.verticalCenter: parent.verticalCenter
            name: "play_arrow"
            filled: true
            color: Theme.contentPrimaryContainer
        }
        M3Text {
            x: 52
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width - x - 16
            role: "labelLarge"
            emphasized: true
            text: rail.continueLabel
            color: Theme.contentPrimaryContainer
            elide: Text.ElideRight
            opacity: Math.max(0, Math.min(1, rail.e * 2 - 1))
            visible: opacity > 0.01
        }
        FocusRing {
            targetRadius: fabCorner.value
            shown: fab.activeFocus && Theme.keyboard
        }
        Tooltip {
            text: rail.continueTip
            shown: fabHover.hovered && rail.e < 0.5
        }
        HoverHandler {
            id: fabHover
            cursorShape: Qt.PointingHandCursor
        }
        TapHandler {
            id: fabTap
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
                    M3Text {
                        anchors.horizontalCenter: slot.horizontalCenter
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

    Column {
        id: foot
        anchors.bottom: parent.bottom
        anchors.bottomMargin: rail.minGap + (rail.fullBottomMargin - rail.minGap) * rail.fit
        x: 24 + (16 - 24) * rail.e
        spacing: 8
        IconButton {
            id: themeButton
            size: 48
            icon: Theme.dark ? "light_mode" : "dark_mode"
            tip: Theme.dark ? rail.lightThemeTip : rail.darkThemeTip
            onClicked: rail.themeToggled()
        }
        IconButton {
            id: settingsButton
            size: 48
            icon: "settings"
            tip: rail.settingsTip
            onClicked: rail.navigate(rail.settingsIndex)
        }
    }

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
        parts.push({ name: "theme", item: themeButton }, { name: "settings", item: settingsButton })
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
