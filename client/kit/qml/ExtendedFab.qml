import QtQuick
import QtQuick.Effects

// M3 Expressive medium extended FAB (80 px, large-increased corners), primary-container colours
// (the default FAB colour role; plain primary turns white for very light covers in dark mode).
// Press squeezes it into a squarer shape on the bouncy spatial-fast spring and the play glyph
// swells; hover raises it one elevation level (a slightly larger, softer shadow).
Item {
    id: fab

    property string icon: "play_arrow"
    property string label: ""
    readonly property bool hovered: hover.hovered
    readonly property bool pressed: tap.pressed
    signal clicked()

    implicitHeight: 80
    implicitWidth: 30 + 32 + 14 + text.implicitWidth + 32
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: label
    Accessible.onPressAction: fab.clicked()

    Spring {
        id: corner
        motion: "spatialFast"
        epsilon: 0.05
        target: fab.pressed ? Theme.cornerMedium : Theme.cornerLargeIncreased
    }
    Spring {
        id: squeeze
        motion: "spatialFast"
        epsilon: 0.002
        target: fab.pressed ? 1 : 0
    }
    Spring {
        id: raise
        motion: "effectsDefault"
        target: fab.hovered || fab.activeFocus ? 1 : 0
    }

    Item {
        id: body
        anchors.fill: parent
        scale: 1 - 0.035 * squeeze.value

        RectangularShadow {
            anchors.fill: parent
            radius: corner.value
            offset.y: 3 + 3 * raise.value
            blur: 10 + 8 * raise.value
            spread: 0
            color: Theme.alpha(Theme.shadow, 0.30 + 0.06 * raise.value)
        }
        Rectangle {
            anchors.fill: parent
            radius: corner.value
            color: Theme.primaryContainer
        }
        StateLayer {
            radius: corner.value
            color: Theme.contentPrimaryContainer
            hovered: fab.hovered
            pressed: fab.pressed
            focused: fab.activeFocus && Theme.keyboard
            pressX: tap.point.pressPosition.x
            pressY: tap.point.pressPosition.y
        }
        Icon {
            x: 30
            anchors.verticalCenter: parent.verticalCenter
            name: fab.icon
            size: Theme.iconExtraLarge
            filled: true
            scale: 1 + 0.18 * squeeze.value
            color: Theme.contentPrimaryContainer
        }
        M3Text {
            id: text
            x: 30 + 32 + 14
            anchors.verticalCenter: parent.verticalCenter
            role: "titleLarge"
            sizeOverride: 24
            weight: 650
            widthAxis: 108
            text: fab.label
            color: Theme.contentPrimaryContainer
        }
        FocusRing {
            targetRadius: corner.value
            shown: fab.activeFocus && Theme.keyboard
        }
    }

    HoverHandler {
        id: hover
        cursorShape: Qt.PointingHandCursor
    }
    TapHandler {
        id: tap
        onTapped: fab.clicked()
    }
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
            fab.clicked()
            event.accepted = true
        }
    }
}
