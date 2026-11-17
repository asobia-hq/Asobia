import QtQuick

// M3 snackbar: inverse surface, body medium, extra-small corners. Slides up on a spatial spring
// and fades on an effects spring; a new message while one is shown just swaps the text.
Item {
    id: bar

    property string message: ""
    property string icon: "info"
    property bool shown: false

    function show(text, glyph) {
        message = text
        icon = glyph || "info"
        shown = true
        hideTimer.restart()
    }

    width: Math.min(560, row.implicitWidth + 32)
    // Read out by screen readers when it appears.
    Accessible.role: Accessible.AlertMessage
    Accessible.name: message
    height: 48
    opacity: fade.value
    visible: opacity > 0.01
    transform: Translate { y: (1 - slide.value) * 24 }

    Spring {
        id: slide
        motion: "spatialDefault"
        target: bar.shown ? 1 : 0
    }
    Spring {
        id: fade
        motion: "effectsDefault"
        target: bar.shown ? 1 : 0
    }
    Timer {
        id: hideTimer
        interval: Theme.snackbarDuration
        onTriggered: bar.shown = false
    }

    Surface {
        anchors.fill: parent
        role: "inverseSurface"
        elevation: 3
        radius: Theme.cornerExtraSmall
    }
    Row {
        id: row
        anchors.verticalCenter: parent.verticalCenter
        x: 16
        spacing: 12
        Icon {
            anchors.verticalCenter: parent.verticalCenter
            name: bar.icon
            size: Theme.iconSmall
            color: Theme.inversePrimary
        }
        M3Text {
            anchors.verticalCenter: parent.verticalCenter
            role: "bodyMedium"
            text: bar.message
            color: Theme.inverseOnSurface
            elide: Text.ElideRight
            width: Math.min(implicitWidth, 560 - 76)
        }
    }
}
