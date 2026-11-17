import QtQuick

// M3 assist chip used as a fact about the game (time played, last launch, size, store):
// 32 px, small corners, outline-variant border, a leading icon in primary.
Surface {
    id: chip

    property string icon: ""
    property string label: ""

    implicitHeight: 32
    implicitWidth: 8 + 18 + 8 + text.implicitWidth + 16
    radius: Theme.cornerSmall
    // An outlined chip: no fill, only the outline-variant border.
    color: Theme.alpha(Theme.surface, 0)
    border.width: 1
    border.color: Theme.outlineVariant

    Icon {
        x: 8
        anchors.verticalCenter: parent.verticalCenter
        name: chip.icon
        size: Theme.iconExtraSmall
        color: Theme.primary
    }
    M3Text {
        id: text
        x: 8 + 18 + 8
        anchors.verticalCenter: parent.verticalCenter
        role: "labelLarge"
        text: chip.label
        color: Theme.contentSurface
    }
}
