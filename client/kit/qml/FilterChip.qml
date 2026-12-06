import QtQuick
import QtQuick.Shapes

// M3 filter chip: 32 px, small corners, outline when off; when on it fills with secondary
// container and a check mark springs in from the leading edge (the chip widens to make
// room). A leading round picture (an account's avatar) takes the icon's place, over the first
// letter of its name (`monogram`) until it is decoded, or for good when there is none.
Item {
    id: chip

    property string label: ""
    property string icon: ""        // leading icon while unselected (optional)
    property string avatar: ""     // leading round picture while unselected (optional, a file: URL)
    property string monogram: ""   // the letter in its place while there is no picture (an account)
    readonly property bool hasFace: avatar !== "" || monogram !== ""
    property bool selected: false
    signal toggled()

    implicitHeight: 32
    implicitWidth: text.x + text.implicitWidth + 16
    activeFocusOnTab: true
    Accessible.role: Accessible.CheckBox
    Accessible.name: label
    Accessible.checkable: true
    Accessible.checked: selected
    Accessible.onToggleAction: chip.toggled()
    Accessible.onPressAction: chip.toggled()

    Spring {
        id: sel
        motion: "spatialFast"
        epsilon: 0.003
        target: chip.selected ? 1 : 0
    }
    Spring {
        id: tone
        motion: "effectsDefault"
        target: chip.selected ? 1 : 0
    }

    Shape {
        anchors.fill: parent
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
            strokeWidth: 1
            strokeColor: Theme.alpha(Theme.outlineVariant, 1 - tone.value)
            fillColor: Theme.alpha(Theme.secondaryContainer, tone.value)
            PathRectangle {
                x: 0.5
                y: 0.5
                width: chip.width - 1
                height: chip.height - 1
                radius: Theme.cornerSmall
            }
        }
    }
    StateLayer {
        radius: Theme.cornerSmall
        color: chip.selected ? Theme.contentSecondaryContainer : Theme.contentSurfaceVariant
        hovered: hover.hovered
        pressed: tap.pressed
        pressX: tap.point.pressPosition.x
        pressY: tap.point.pressPosition.y
    }

    // Leading slot: the check grows in when selected, the optional icon or
    // avatar otherwise.
    Item {
        id: lead
        x: 8
        anchors.verticalCenter: parent.verticalCenter
        height: 18
        width: chip.icon !== "" || chip.hasFace ? 18 : 18 * Math.max(0, sel.value)
        clip: chip.icon === "" && !chip.hasFace
        Icon {
            anchors.centerIn: parent
            name: "check"
            size: Theme.iconExtraSmall
            weight: 600
            scale: Math.max(0, sel.value)
            color: Theme.contentSecondaryContainer
            visible: sel.value > 0.01
        }
        Icon {
            anchors.centerIn: parent
            visible: chip.icon !== "" && sel.value < 0.99
            name: chip.icon
            size: Theme.iconExtraSmall
            scale: 1 - Math.max(0, Math.min(1, sel.value))
            color: Theme.contentSurfaceVariant
        }
        // An account's face, fading out the way the icon does: its picture, or the first
        // letter of its name on a round tile (every account chip then starts alike).
        Rectangle {
            anchors.centerIn: parent
            visible: chip.hasFace && sel.value < 0.99
            width: Theme.iconExtraSmall
            height: Theme.iconExtraSmall
            radius: width / 2
            antialiasing: true
            color: Theme.secondaryContainer
            scale: 1 - Math.max(0, Math.min(1, sel.value))
            M3Text {
                anchors.centerIn: parent
                visible: !face.shown
                role: "labelSmall"
                emphasized: true
                text: chip.monogram
                color: Theme.contentSecondaryContainer
                Accessible.ignored: true
            }
            RoundedImage {
                id: face
                readonly property bool shown: status === Image.Ready
                anchors.fill: parent
                visible: chip.avatar !== ""
                source: chip.avatar
                radius: width / 2
                decodeWidth: Math.ceil(Theme.iconExtraSmall)
                Accessible.ignored: true
            }
        }
    }
    M3Text {
        id: text
        x: lead.width > 0 ? lead.x + lead.width + 8 : 16
        anchors.verticalCenter: parent.verticalCenter
        role: "labelLarge"
        text: chip.label
        color: Theme.over(Theme.contentSurfaceVariant, Theme.contentSecondaryContainer, tone.value)
    }

    FocusRing {
        targetRadius: Theme.cornerSmall
        shown: chip.activeFocus && Theme.keyboard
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
        onTapped: chip.toggled()
    }
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
            chip.toggled()
            event.accepted = true
        }
    }
}
