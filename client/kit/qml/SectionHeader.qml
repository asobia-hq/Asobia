import QtQuick

// The head of a section of a list (a settings page): the section's icon on an M3 Expressive
// shape, a headline and an optional sentence under it. `active` (the section in view, say)
// turns the shape a little and blends it towards `activeShape` on the spatial spring.
Item {
    id: header

    property string icon: ""
    property string shape: "cookie9"
    property string activeShape: "sunny"
    property string title: ""
    property string supporting: ""
    property bool active: false
    readonly property alias titleItem: titleText

    implicitHeight: Math.max(mark.height, texts.height) + 16
    Accessible.role: Accessible.Heading
    Accessible.name: title

    Spring {
        id: turn
        motion: "spatialSlow"
        epsilon: 0.002
        target: header.active ? 1 : 0
    }

    Item {
        id: mark
        y: 4
        width: 48
        height: 48
        MorphShape {
            anchors.fill: parent
            from: header.shape
            to: header.activeShape
            progress: Math.max(0, Math.min(1, turn.value))
            rotationDeg: turn.value * 30
            color: Theme.primaryContainer
        }
        Icon {
            anchors.centerIn: parent
            name: header.icon
            filled: true
            color: Theme.contentPrimaryContainer
        }
    }
    Column {
        id: texts
        x: mark.width + 16
        y: header.supporting !== "" ? 0 : mark.y + (mark.height - titleText.height) / 2
        width: header.width - x
        spacing: 2
        M3Text {
            id: titleText
            width: parent.width
            role: "headlineSmall"
            weight: Theme.weightEmptyTitle
            widthAxis: 108
            text: header.title
            elide: Text.ElideRight
        }
        M3Text {
            width: parent.width
            visible: header.supporting !== ""
            role: "bodyMedium"
            text: header.supporting
            color: Theme.contentSurfaceVariant
            wrapMode: Text.WordWrap
        }
    }
}
