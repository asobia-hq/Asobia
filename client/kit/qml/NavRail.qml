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
    // True while the rail grows or shrinks. Content beside it should not re-lay out every
    // frame meanwhile (see the library grid).
    readonly property bool moving: morph.moving
    readonly property real collapsedWidth: 96
    readonly property real expandedWidth: 232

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

    Column {
        id: items
        y: 228
        width: rail.width
        spacing: 4 + 0 * rail.e
        Repeater {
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

    Column {
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 20
        x: 24 + (16 - 24) * rail.e
        spacing: 8
        IconButton {
            size: 48
            icon: Theme.dark ? "light_mode" : "dark_mode"
            tip: Theme.dark ? rail.lightThemeTip : rail.darkThemeTip
            onClicked: rail.themeToggled()
        }
        IconButton {
            size: 48
            icon: "settings"
            tip: rail.settingsTip
            onClicked: rail.navigate(rail.settingsIndex)
        }
    }
}
