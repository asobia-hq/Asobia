import QtQuick
import QtQuick.Shapes

// M3 filled tonal button (40 px): full-round at rest, corners spring towards a rounded square
// while pressed.
Item {
    id: btn

    property string label: ""
    property string icon: ""
    signal clicked()

    implicitHeight: 40
    implicitWidth: (icon !== "" ? 16 + 18 + 8 : 24) + text.implicitWidth + 24
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: label
    Accessible.onPressAction: btn.clicked()

    Spring {
        id: corner
        motion: "spatialFast"
        epsilon: 0.05
        target: tap.pressed ? Theme.cornerSmall : btn.height / 2
    }
    Shape {
        anchors.fill: parent
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
            strokeWidth: -1
            strokeColor: "transparent"
            fillColor: Theme.secondaryContainer
            PathRectangle {
                width: btn.width
                height: btn.height
                radius: corner.value
            }
        }
    }
    StateLayer {
        radius: corner.value
        color: Theme.contentSecondaryContainer
        hovered: hover.hovered
        pressed: tap.pressed
        pressX: tap.point.pressPosition.x
        pressY: tap.point.pressPosition.y
    }
    Icon {
        x: 16
        anchors.verticalCenter: parent.verticalCenter
        visible: btn.icon !== ""
        name: btn.icon
        size: Theme.iconExtraSmall
        color: Theme.contentSecondaryContainer
    }
    M3Text {
        id: text
        x: btn.icon !== "" ? 16 + 18 + 8 : 24
        anchors.verticalCenter: parent.verticalCenter
        role: "labelLarge"
        text: btn.label
        color: Theme.contentSecondaryContainer
    }
    FocusRing {
        targetRadius: corner.value
        shown: btn.activeFocus && Theme.keyboard
    }
    HoverHandler {
        id: hover
        cursorShape: Qt.PointingHandCursor
    }
    TapHandler {
        id: tap
        onTapped: btn.clicked()
    }
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
            btn.clicked()
            event.accepted = true
        }
    }
}
