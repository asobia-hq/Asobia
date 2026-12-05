pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The settings page's list of sections (wide windows): one pill per section, and the active
// indicator that slides to the section in view on the spatial spring, stretching on the way
// (its top and its bottom ride springs of their own, the leading edge a little quicker). One
// tab stop: Up and Down (Home, End) go to the previous or next section, as a click does.
FocusScope {
    id: nav

    // [{ icon, title }]
    property var sections: []
    property int current: 0
    readonly property real itemHeight: 56
    // Air between the pills, so a lit one never touches the chosen one (the author, 01.12.2026).
    readonly property real itemGap: 6
    readonly property real itemPitch: itemHeight + itemGap
    readonly property alias indicator: indicator
    signal activated(int index)

    implicitHeight: list.height
    activeFocusOnTab: true
    Accessible.role: Accessible.PageTabList
    //% "Sections"
    Accessible.name: qsTrId("settings.nav")

    function go(index) {
        if (sections.length === 0)
            return
        Theme.keyboard = true
        activated(Math.max(0, Math.min(sections.length - 1, index)))
    }
    Keys.onUpPressed: go(current - 1)
    Keys.onDownPressed: go(current + 1)
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Home) {
            go(0)
            event.accepted = true
        } else if (event.key === Qt.Key_End) {
            go(sections.length - 1)
            event.accepted = true
        }
    }

    // The indicator's edges: the edge in the direction of travel moves first.
    readonly property real targetTop: current * itemPitch
    property real lastTop: 0
    onTargetTopChanged: {
        const down = targetTop > lastTop
        topEdge.stiffness = Theme.springs[down ? "spatialDefault" : "spatialFast"][0]
        bottomEdge.stiffness = Theme.springs[down ? "spatialFast" : "spatialDefault"][0]
        lastTop = targetTop
    }
    Spring {
        id: topEdge
        motion: "spatialDefault"
        epsilon: 0.3
        target: nav.targetTop
    }
    Spring {
        id: bottomEdge
        motion: "spatialDefault"
        epsilon: 0.3
        target: nav.targetTop + nav.itemHeight
    }
    Surface {
        id: indicator
        role: "secondaryContainer"
        width: nav.width
        y: topEdge.value
        height: Math.max(nav.itemHeight * 0.6, bottomEdge.value - topEdge.value)
        radius: Math.min(height, nav.itemHeight) / 2
        visible: nav.sections.length > 0
    }

    Column {
        id: list
        width: nav.width
        spacing: nav.itemGap
        Repeater {
            model: nav.sections
            delegate: Item {
                id: item
                required property var modelData
                required property int index
                readonly property bool selected: nav.current === index
                width: nav.width
                height: nav.itemHeight
                Accessible.role: Accessible.PageTab
                Accessible.name: modelData.title
                Accessible.checkable: true
                Accessible.checked: selected
                Accessible.onPressAction: nav.activated(index)

                Spring {
                    id: tone
                    motion: "effectsDefault"
                    target: item.selected ? 1 : 0
                }
                readonly property color content: Theme.over(Theme.contentSurfaceVariant, Theme.contentSecondaryContainer, tone.value)

                StateLayer {
                    radius: height / 2
                    color: item.content
                    hovered: hover.hovered
                    pressed: tap.pressed
                    pressX: tap.point.pressPosition.x
                    pressY: tap.point.pressPosition.y
                }
                Icon {
                    x: 16
                    anchors.verticalCenter: parent.verticalCenter
                    name: item.modelData.icon
                    filled: item.selected
                    color: item.content
                }
                M3Text {
                    x: 16 + Theme.iconMedium + 12
                    width: parent.width - x - 16
                    anchors.verticalCenter: parent.verticalCenter
                    role: "titleSmall"
                    emphasized: item.selected
                    text: item.modelData.title
                    color: item.content
                    // A long title takes a second line (the item is two lines high).
                    wrapMode: Text.WordWrap
                    maximumLineCount: 2
                    elide: Text.ElideRight
                }
                FocusRing {
                    targetRadius: item.height / 2
                    shown: nav.activeFocus && Theme.keyboard && item.selected
                }
                HoverHandler {
                    id: hover
                    cursorShape: Qt.PointingHandCursor
                }
                TapHandler {
                    id: tap
                    // Takes the press for itself, like the kit's controls.
                    gesturePolicy: TapHandler.ReleaseWithinBounds
                    onTapped: nav.activated(item.index)
                }
            }
        }
    }
}
