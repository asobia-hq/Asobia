import QtQuick

// M3 large badge: a short count ("3", "99+") on a 16 px pill in the error colours. It pops in
// and out on a spatial spring; while it shrinks away it keeps showing the last text. Empty
// `text` hides it. Decoration only: the owner says the count in its accessible name.
Item {
    id: badge

    property string text: ""
    property string _shown: ""
    onTextChanged: if (text !== "") _shown = text
    Component.onCompleted: _shown = text

    implicitHeight: 16
    implicitWidth: Math.max(16, label.implicitWidth + 8)
    width: implicitWidth
    height: implicitHeight
    scale: Math.max(0, pop.value)
    visible: scale > 0.01
    Accessible.ignored: true

    Spring {
        id: pop
        motion: "spatialFast"
        epsilon: 0.003
        target: badge.text !== "" ? 1 : 0
    }
    Surface {
        anchors.fill: parent
        role: "error"
        radius: height / 2
    }
    M3Text {
        id: label
        anchors.centerIn: parent
        role: "labelSmall"
        emphasized: true
        text: badge._shown
        color: Theme.contentError
    }
}
