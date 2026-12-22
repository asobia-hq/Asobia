import QtQuick
import QtQuick.Shapes

// M3 Expressive icon button. Round at rest; on press the corners spring towards a rounded
// square (the Expressive "shape morph on press"), with the bouncy spatial-fast spring.
// Variants: standard, tonal, filled, outlined, inverse (a standard button on an inverse
// surface: a snackbar's close) and art (on a game's art, beside the PlayPill: `contentArt` on
// the same at Theme.artTrackOpacity, as the pill's track). `toggle` + `selected` for toggle
// buttons. "danger" is a standard button in the error colour, e.g. Sign out.
Item {
    id: btn

    property string icon: ""
    property string variant: "standard"
    property bool toggle: false
    property bool selected: false
    property string tip: ""
    // The tooltip beside the button, not below it (see Tooltip.beside).
    property bool tipBeside: false
    property real size: 40
    // Variant "art": what stands on the art (the page's colour, as the PlayPill's `contentArt`).
    property color contentArt: Theme.darkContentSurface
    property real iconSize: size >= 56 ? Theme.iconLarge : Theme.iconMedium
    readonly property bool hovered: hover.hovered
    readonly property bool pressed: tap.pressed
    readonly property real restRadius: size / 2
    readonly property real pressedRadius: size >= 56 ? Theme.cornerLarge : Theme.cornerMedium

    signal clicked()

    implicitWidth: size
    z: hovered ? 10 : 0
    implicitHeight: size
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: tip
    Accessible.onPressAction: btn.clicked()

    readonly property color containerColor: {
        if (variant === "filled")
            return toggle && !selected ? Theme.surfaceContainerHigh : Theme.primary
        if (variant === "tonal")
            return toggle && selected ? Theme.secondary : Theme.secondaryContainer
        if (variant === "outlined" && toggle && selected)
            return Theme.inverseSurface
        if (variant === "art")
            return Theme.alpha(contentArt, Theme.artTrackOpacity)
        return "transparent"
    }
    readonly property color contentColor: {
        if (variant === "danger")
            return Theme.error
        if (variant === "filled")
            return toggle && !selected ? Theme.contentSurfaceVariant : Theme.contentPrimary
        if (variant === "tonal")
            return toggle && selected ? Theme.contentSecondary : Theme.contentSecondaryContainer
        if (variant === "outlined" && toggle && selected)
            return Theme.inverseOnSurface
        if (variant === "inverse")
            return Theme.inverseOnSurface
        if (variant === "art")
            return contentArt
        return toggle && selected ? Theme.primary : Theme.contentSurfaceVariant
    }

    Spring {
        id: corner
        motion: "spatialFast"
        epsilon: 0.05
        target: btn.pressed || (btn.toggle && btn.selected && btn.variant !== "standard") ? btn.pressedRadius : btn.restRadius
    }

    Shape {
        anchors.fill: parent
        preferredRendererType: Shape.CurveRenderer
        visible: btn.containerColor.a > 0 || btn.variant === "outlined"
        ShapePath {
            strokeWidth: btn.variant === "outlined" && !(btn.toggle && btn.selected) ? 1 : -1
            strokeColor: Theme.outlineVariant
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
        hovered: btn.hovered
        pressed: btn.pressed
        focused: btn.activeFocus && Theme.keyboard
        pressX: tap.point.pressPosition.x
        pressY: tap.point.pressPosition.y
    }
    Icon {
        anchors.centerIn: parent
        name: btn.icon
        size: btn.iconSize
        filled: btn.toggle && btn.selected
        color: btn.contentColor
    }
    FocusRing {
        targetRadius: corner.value
        shown: btn.activeFocus && Theme.keyboard
    }
    Tooltip {
        text: btn.tip
        shown: btn.hovered && btn.tip !== ""
        beside: btn.tipBeside
    }

    HoverHandler {
        id: hover
        cursorShape: Qt.PointingHandCursor
    }
    TapHandler {
        id: tap
        // Takes the press for itself (the default policy only watches it, and a watched press
        // also reaches the handlers of whatever lies under the control: a card behind a sheet).
        gesturePolicy: TapHandler.ReleaseWithinBounds
        onTapped: btn.clicked()
    }
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
            btn.clicked()
            event.accepted = true
        }
    }
}
