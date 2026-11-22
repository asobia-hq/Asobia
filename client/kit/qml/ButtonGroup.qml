pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Shapes

// M3 Expressive connected button group, single selection.
// Neighbouring buttons share small inner corners; the selected one springs into a full pill
// and its colour moves to primary. Pressing squeezes the pressed button's corners.
Item {
    id: group

    // [{ icon, label }]; an option without an icon ("") shows its label only.
    property var options: []
    // The accessible name of the whole group (what it chooses); empty: the chosen label.
    property string name: ""
    property int current: 0
    readonly property real h: 40
    signal activated(int index)

    implicitHeight: h
    implicitWidth: row.implicitWidth
    activeFocusOnTab: true
    // One tab stop for the whole group; arrows move the selection.
    Accessible.role: Accessible.List
    Accessible.name: name !== "" ? name
                     : (options.length > 0 && current >= 0 && current < options.length ? options[current].label : "")

    // The item of one option (for tests).
    function segmentAt(index) {
        return segments.itemAt(index)
    }

    Keys.onLeftPressed: { Theme.keyboard = true; group.activated(Math.max(0, group.current - 1)) }
    Keys.onRightPressed: { Theme.keyboard = true; group.activated(Math.min(group.options.length - 1, group.current + 1)) }

    Row {
        id: row
        spacing: 2
        Repeater {
            id: segments
            model: group.options
            delegate: Item {
                id: seg
                required property var modelData
                required property int index
                readonly property bool first: index === 0
                readonly property bool last: index === group.options.length - 1
                readonly property bool selected: group.current === index
                readonly property bool pressed: tap.pressed
                readonly property real full: group.h / 2
                readonly property real inner: pressed ? Theme.cornerExtraSmall : Theme.cornerSmall

                width: segmentContent.implicitWidth + 32
                Accessible.role: Accessible.RadioButton
                Accessible.name: modelData.label
                Accessible.checkable: true
                Accessible.checked: selected
                Accessible.onPressAction: group.activated(index)
                height: group.h

                Spring {
                    id: leftCorner
                    motion: "spatialFast"
                    epsilon: 0.05
                    target: seg.first || seg.selected ? seg.full : seg.inner
                }
                Spring {
                    id: rightCorner
                    motion: "spatialFast"
                    epsilon: 0.05
                    target: seg.last || seg.selected ? seg.full : seg.inner
                }
                Spring {
                    id: sel
                    motion: "effectsDefault"
                    target: seg.selected ? 1 : 0
                }

                readonly property color container: Theme.over(Theme.surfaceContainerHigh, Theme.primary, sel.value)
                readonly property color content: Theme.over(Theme.contentSurfaceVariant, Theme.contentPrimary, sel.value)

                Shape {
                    anchors.fill: parent
                    preferredRendererType: Shape.CurveRenderer
                    ShapePath {
                        strokeWidth: -1
                        strokeColor: "transparent"
                        fillColor: seg.container
                        PathRectangle {
                            width: seg.width
                            height: seg.height
                            topLeftRadius: leftCorner.value
                            bottomLeftRadius: leftCorner.value
                            topRightRadius: rightCorner.value
                            bottomRightRadius: rightCorner.value
                        }
                    }
                }
                StateLayer {
                    topLeftRadius: leftCorner.value
                    bottomLeftRadius: leftCorner.value
                    topRightRadius: rightCorner.value
                    bottomRightRadius: rightCorner.value
                    color: seg.content
                    hovered: hover.hovered
                    pressed: tap.pressed
                    pressX: tap.point.pressPosition.x
                    pressY: tap.point.pressPosition.y
                }
                Row {
                    id: segmentContent
                    anchors.centerIn: parent
                    spacing: 8
                    Icon {
                        anchors.verticalCenter: parent.verticalCenter
                        visible: seg.modelData.icon !== ""
                        name: seg.modelData.icon
                        size: Theme.iconSmall
                        filled: seg.selected
                        color: seg.content
                    }
                    M3Text {
                        anchors.verticalCenter: parent.verticalCenter
                        role: "labelLarge"
                        emphasized: seg.selected
                        text: seg.modelData.label
                        color: seg.content
                    }
                }
                FocusRing {
                    targetRadius: Math.max(leftCorner.value, rightCorner.value)
                    shown: group.activeFocus && Theme.keyboard && seg.selected
                }
                HoverHandler {
                    id: hover
                    cursorShape: Qt.PointingHandCursor
                }
                TapHandler {
                    id: tap
                    // Takes the press for itself, like every kit control: nothing under it reacts.
                    gesturePolicy: TapHandler.ReleaseWithinBounds
                    onTapped: group.activated(seg.index)
                }
            }
        }
    }
}
