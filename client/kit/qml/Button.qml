import QtQuick
import QtQuick.Shapes

// M3 common button (40 px): `variant` "filled", "tonal" or "text". Full-round at rest; the
// corners spring towards a rounded square while pressed (the Expressive shape morph). `badge`
// puts an M3 badge on the top right corner (a count, say); empty hides it. Disabled
// (`enabled: false`) it greys out in the M3 disabled colours and takes no input.
Item {
    id: btn

    property string label: ""
    property string icon: ""
    property string variant: "tonal"
    property string badge: ""
    readonly property bool hovered: hover.hovered
    readonly property bool pressed: tap.pressed
    readonly property alias badgeItem: badgeItem
    signal clicked()

    // M3 paddings: 24 at the sides (16 before an icon); a text button 12 (16 after an icon).
    readonly property real leading: variant === "text" ? 12 : (icon !== "" ? 16 : 24)
    readonly property real trailing: variant === "text" ? (icon !== "" ? 16 : 12) : 24
    readonly property real iconRoom: icon !== "" ? Theme.iconExtraSmall + 8 : 0

    implicitHeight: 40
    implicitWidth: leading + iconRoom + text.implicitWidth + trailing
    activeFocusOnTab: enabled
    Accessible.role: Accessible.Button
    Accessible.name: label
    Accessible.onPressAction: if (btn.enabled) btn.clicked()

    readonly property color containerColor: {
        if (!enabled)
            return variant === "text" ? "transparent" : Theme.alpha(Theme.contentSurface, 0.10)
        if (variant === "filled")
            return Theme.primary
        if (variant === "tonal")
            return Theme.secondaryContainer
        return "transparent"
    }
    readonly property color contentColor: {
        if (!enabled)
            return Theme.alpha(Theme.contentSurface, 0.38)
        if (variant === "filled")
            return Theme.contentPrimary
        if (variant === "tonal")
            return Theme.contentSecondaryContainer
        return Theme.primary
    }

    Spring {
        id: corner
        motion: "spatialFast"
        epsilon: 0.05
        target: tap.pressed ? Theme.cornerSmall : btn.height / 2
    }
    Shape {
        anchors.fill: parent
        preferredRendererType: Shape.CurveRenderer
        visible: btn.containerColor.a > 0
        ShapePath {
            strokeWidth: -1
            strokeColor: "transparent"
            fillColor: btn.containerColor
            PathRectangle {
                width: btn.width
                height: btn.height
                radius: corner.value
            }
        }
    }
    StateLayer {
        radius: corner.value
        color: btn.contentColor
        hovered: hover.hovered && btn.enabled
        pressed: tap.pressed
        focused: btn.activeFocus && Theme.keyboard
        pressX: tap.point.pressPosition.x
        pressY: tap.point.pressPosition.y
    }
    Icon {
        x: btn.leading
        anchors.verticalCenter: parent.verticalCenter
        visible: btn.icon !== ""
        name: btn.icon
        size: Theme.iconExtraSmall
        color: btn.contentColor
    }
    M3Text {
        id: text
        x: btn.leading + btn.iconRoom
        anchors.verticalCenter: parent.verticalCenter
        role: "labelLarge"
        text: btn.label
        color: btn.contentColor
    }
    Badge {
        id: badgeItem
        // Over the corner: its middle on the button's top right curve, above the focus ring.
        x: btn.width - width + 4
        y: -4
        z: 110
        text: btn.badge
    }
    FocusRing {
        targetRadius: corner.value
        shown: btn.activeFocus && Theme.keyboard
    }
    HoverHandler {
        id: hover
        enabled: btn.enabled
        cursorShape: Qt.PointingHandCursor
    }
    TapHandler {
        id: tap
        enabled: btn.enabled
        // Takes the press for itself (the default policy only watches it, and a watched press
        // also reaches the handlers of whatever lies under the control: a card behind a sheet).
        gesturePolicy: TapHandler.ReleaseWithinBounds
        onTapped: btn.clicked()
    }
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
            if (btn.enabled)
                btn.clicked()
            event.accepted = true
        }
    }
}
