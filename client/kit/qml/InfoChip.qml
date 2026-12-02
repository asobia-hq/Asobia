import QtQuick

// M3 assist chip used as a fact about the game (time played, last launch, size, store):
// 32 px, small corners, outline-variant border, a leading icon in primary. Without an icon
// the label alone (a genre); given a width narrower than its words, the label elides.
Surface {
    id: chip

    property string icon: ""
    property string label: ""

    readonly property real textX: icon !== "" ? 8 + 18 + 8 : 16

    implicitHeight: 32
    implicitWidth: textX + text.implicitWidth + 16
    radius: Theme.cornerSmall
    // An outlined chip: no fill, only the outline-variant border.
    color: Theme.alpha(Theme.surface, 0)
    border.width: 1
    border.color: Theme.outlineVariant

    Icon {
        visible: chip.icon !== ""
        x: 8
        anchors.verticalCenter: parent.verticalCenter
        name: chip.icon
        size: Theme.iconExtraSmall
        color: Theme.primary
    }
    M3Text {
        id: text
        x: chip.textX
        width: Math.max(0, chip.width - x - 16)
        anchors.verticalCenter: parent.verticalCenter
        elide: Text.ElideRight
        role: "labelLarge"
        text: chip.label
        color: Theme.contentSurface
    }
}
