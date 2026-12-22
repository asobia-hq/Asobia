import QtQuick

// M3 Expressive switch: a 52 x 32 track with a thumb that carries an icon (a check when on, a
// cross when off). Off, the track is outlined and the thumb small; on, the track fills with
// primary and the thumb grows; pressed, the thumb grows further. The thumb slides on the
// bouncy spatial spring, the colours blend on the effects spring.
//
// Standalone it is a control of its own (a tab stop, Space or Enter toggles, a click toggles).
// Inside a row that toggles as a whole (SettingRow), set `standalone: false`: the row takes the
// focus and the clicks and lends the switch its hover, press and focus (`hot`, `held`,
// `ringShown`). Disabled (`enabled: false`) it shows the M3 disabled colours and takes nothing.
Item {
    id: sw

    property bool checked: false
    property bool standalone: true
    property bool showIcons: true
    // The accessible name (standalone only; a row names itself).
    property string name: ""
    // Lent by a row: the pointer is over it, it is pressed, its focus ring shows.
    property bool hot: false
    property bool held: false
    property bool ringShown: false
    readonly property bool hovered: hot || hover.hovered
    readonly property bool pressed: held || tap.pressed
    signal toggled()

    implicitWidth: 52
    implicitHeight: 32
    activeFocusOnTab: standalone && enabled
    Accessible.role: Accessible.CheckBox
    Accessible.name: name
    Accessible.checkable: true
    Accessible.checked: checked
    Accessible.ignored: !standalone
    Accessible.onToggleAction: if (sw.enabled) sw.toggled()
    Accessible.onPressAction: if (sw.enabled) sw.toggled()

    Spring {
        id: slide
        motion: "spatialFast"
        epsilon: 0.002
        target: sw.checked ? 1 : 0
    }
    Spring {
        id: tone
        motion: "effectsDefault"
        target: sw.checked ? 1 : 0
    }
    Spring {
        id: grow
        motion: "spatialFast"
        epsilon: 0.05
        // M3: 16 px off, 24 px on (or off with an icon), 28 px pressed.
        target: sw.pressed && sw.enabled ? 28 : (sw.checked || sw.showIcons ? 24 : 16)
    }

    readonly property real t: Math.max(0, Math.min(1, tone.value))
    readonly property color trackColor: {
        if (!enabled)
            return t > 0.5 ? Theme.alpha(Theme.contentSurface, 0.12) : Theme.alpha(Theme.surfaceContainerHighest, 0.12)
        return Theme.over(Theme.surfaceContainerHighest, Theme.primary, t)
    }
    readonly property color outlineColor: enabled ? Theme.alpha(Theme.outline, 1 - t) : Theme.alpha(Theme.contentSurface, 0.12 * (1 - t))
    readonly property color thumbColor: {
        if (!enabled)
            return t > 0.5 ? Theme.surface : Theme.alpha(Theme.contentSurface, 0.38)
        // Off: outline, brighter on hover (onSurfaceVariant); on: onPrimary, primaryContainer on hover.
        const off = hovered || pressed ? Theme.contentSurfaceVariant : Theme.outline
        const on = hovered || pressed ? Theme.primaryContainer : Theme.contentPrimary
        return Theme.over(off, on, t)
    }
    readonly property color iconColor: {
        if (!enabled)
            return t > 0.5 ? Theme.alpha(Theme.contentSurface, 0.38) : Theme.alpha(Theme.surfaceContainerHighest, 0.38)
        // Pair the check with the thumb it actually sits on. In some dark schemes
        // contentPrimaryContainer is almost the same colour as contentPrimary.
        const on = hovered || pressed ? Theme.contentPrimaryContainer : Theme.primary
        return Theme.over(Theme.surfaceContainerHighest, on, t)
    }

    // The track.
    Rectangle {
        id: track
        anchors.fill: parent
        radius: height / 2
        color: sw.trackColor
        border.width: 2
        border.color: sw.outlineColor
        antialiasing: true
    }

    // The thumb's centre travels between the two ends of the track.
    readonly property real thumbCentre: height / 2 + (width - height) * slide.value
    Item {
        id: thumbSlot
        x: sw.thumbCentre - width / 2
        y: (sw.height - height) / 2
        width: 40
        height: 40
        // Hover and press: a 40 px circle around the thumb in the thumb's role colour.
        Rectangle {
            anchors.fill: parent
            radius: width / 2
            color: sw.checked ? Theme.primary : Theme.contentSurface
            opacity: halo.value
            visible: opacity > 0.002
            antialiasing: true
        }
        Spring {
            id: halo
            motion: "effectsDefault"
            epsilon: 0.0005
            target: !sw.enabled ? 0 : (sw.pressed ? Theme.statePressed : (sw.hovered ? Theme.stateHover : 0))
        }
        Rectangle {
            id: thumb
            anchors.centerIn: parent
            width: Math.max(0, grow.value)
            height: width
            radius: width / 2
            color: sw.thumbColor
            antialiasing: true
        }
        // The icon fades between the cross and the check as the thumb crosses the middle.
        Icon {
            anchors.centerIn: parent
            visible: sw.showIcons && opacity > 0.01
            opacity: Math.max(0, 1 - sw.t * 2)
            name: "close"
            size: Theme.iconSwitch
            color: sw.iconColor
        }
        Icon {
            anchors.centerIn: parent
            visible: sw.showIcons && opacity > 0.01
            opacity: Math.max(0, sw.t * 2 - 1)
            name: "check"
            size: Theme.iconSwitch
            color: sw.iconColor
        }
    }

    FocusRing {
        targetRadius: sw.height / 2
        shown: (sw.activeFocus && Theme.keyboard) || sw.ringShown
    }
    HoverHandler {
        id: hover
        enabled: sw.standalone && sw.enabled
        cursorShape: Qt.PointingHandCursor
    }
    TapHandler {
        id: tap
        enabled: sw.standalone && sw.enabled
        // Takes the press for itself, like every kit control: nothing under it reacts.
        gesturePolicy: TapHandler.ReleaseWithinBounds
        onTapped: sw.toggled()
    }
    Keys.onPressed: event => {
        if (sw.standalone && (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter)) {
            if (sw.enabled)
                sw.toggled()
            event.accepted = true
        }
    }
}
