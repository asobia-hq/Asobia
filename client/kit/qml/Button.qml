import QtQuick
import QtQuick.Shapes

// M3 common button: `variant` "filled", "tonal" or "text", "danger" (filled in `error` /
// `contentError`: the one button that deletes, as "Delete" from the disk), or "window" (the
// window buttons' family, kit WindowButton: surfaceContainerHigh at rest, secondaryContainer
// when hot; for a button that stands in their row, as the viewer's "All at once"), or
// "inverseText" (a text button on an inverse surface: a snackbar's action); `size` "small" (40 px, the
// default) or "medium" (56 px, the Expressive medium button: the game page's Play). Full-round
// at rest; the corners spring towards a rounded square while pressed (the Expressive shape
// morph). `badge`
// puts an M3 badge on the top right corner (a count, say); empty hides it. Disabled
// (`enabled: false`) it greys out in the M3 disabled colours and takes no input; in a modal
// dialog or sheet that is fading out after an answer it keeps the colours it had (below).
Item {
    id: btn

    property string label: ""
    property string icon: ""
    property string variant: "tonal"
    property string size: "small"
    property string badge: ""
    readonly property bool hovered: hover.hovered
    readonly property bool pressed: tap.pressed
    readonly property alias badgeItem: badgeItem
    signal clicked()

    readonly property bool medium: size === "medium"

    // A modal dialog or sheet turns its controls off the moment it closes (`enabled: open`), so
    // a click on the way out does nothing; its buttons still look as they did while it was
    // open until it has faded out. Greyed out, the main button read as unavailable as the
    // dialog left (the design review, 06.12.2026). `_modal`: the dialog or sheet the button
    // stands in, if any; `_enabledOpen`: whether it was enabled while that stood open.
    property Item _modal: null
    property bool _enabledOpen: true
    readonly property bool looksEnabled: enabled || (_modal !== null && _modal.modalClosing && _enabledOpen)
    onEnabledChanged: if (_modal === null || _modal.open) _enabledOpen = enabled
    Component.onCompleted: {
        for (let p = parent; p; p = p.parent) {
            if (p.modalClosing !== undefined) {
                _modal = p
                break
            }
        }
        _enabledOpen = enabled
    }
    // M3 paddings: 24 at the sides (16 before an icon); a text button 12 (16 after an icon).
    // Medium: 24, and 28 after the label.
    readonly property bool textual: variant === "text" || variant === "inverseText"
    readonly property real leading: medium ? 24 : (textual ? 12 : (icon !== "" ? 16 : 24))
    readonly property real trailing: medium ? 28 : (textual ? (icon !== "" ? 16 : 12) : 24)
    readonly property real iconSize: medium ? Theme.iconMedium : Theme.iconExtraSmall
    readonly property real iconRoom: icon !== "" ? iconSize + 8 : 0

    implicitHeight: medium ? 56 : 40
    implicitWidth: leading + iconRoom + text.implicitWidth + trailing
    activeFocusOnTab: enabled
    Accessible.role: Accessible.Button
    Accessible.name: label
    Accessible.onPressAction: if (btn.enabled) btn.clicked()

    readonly property color containerColor: {
        if (!looksEnabled)
            return textual ? "transparent" : Theme.alpha(Theme.contentSurface, 0.10)
        if (variant === "filled")
            return Theme.primary
        if (variant === "danger")
            return Theme.error
        if (variant === "tonal")
            return Theme.secondaryContainer
        if (variant === "window")
            return Theme.over(Theme.surfaceContainerHigh, Theme.secondaryContainer, heat.value)
        return "transparent"
    }
    readonly property color contentColor: {
        if (!looksEnabled)
            return Theme.alpha(Theme.contentSurface, 0.38)
        if (variant === "filled")
            return Theme.contentPrimary
        if (variant === "danger")
            return Theme.contentError
        if (variant === "tonal")
            return Theme.contentSecondaryContainer
        if (variant === "window")
            return Theme.over(Theme.contentSurfaceVariant, Theme.contentSecondaryContainer, heat.value)
        if (variant === "inverseText")
            return Theme.inversePrimary
        return Theme.primary
    }
    // The window family's heat: hovered, pressed or focused from the keyboard, as WindowButton.
    Spring {
        id: heat
        motion: "effectsFast"
        target: btn.variant === "window" && btn.enabled
                && (hover.hovered || tap.pressed || (btn.activeFocus && Theme.keyboard)) ? 1 : 0
    }

    Spring {
        id: corner
        motion: "spatialFast"
        epsilon: 0.05
        target: tap.pressed ? (btn.medium ? Theme.cornerLarge : Theme.cornerSmall) : btn.height / 2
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
        size: btn.iconSize
        filled: btn.medium
        color: btn.contentColor
    }
    M3Text {
        id: text
        x: btn.leading + btn.iconRoom
        anchors.verticalCenter: parent.verticalCenter
        role: btn.medium ? "titleMedium" : "labelLarge"
        emphasized: btn.medium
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
