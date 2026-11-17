import QtQuick
import Asobia.Kit
import Asobia.App

// Poster for games without cover art: a two-tone field in the game's own hue and the title set
// in heavy, slightly wide Roboto Flex. (From the prototype; the Steam logo layer comes back
// with the daemon's media cache.)
Rectangle {
    id: root

    property string name: ""
    property real hue: 0.6
    property real titleSize: Math.max(Theme.fallbackTitleMinSize, width / 8)

    radius: Theme.cornerLarge
    antialiasing: true
    gradient: Gradient {
        GradientStop { position: 0.0; color: Theme.fallbackTop(root.hue) }
        GradientStop { position: 1.0; color: Theme.fallbackBottom(root.hue) }
    }

    M3Text {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: 14
        role: "headlineSmall"
        sizeOverride: root.titleSize
        weight: Theme.weightFallbackTitle
        widthAxis: 110
        text: root.name
        color: Theme.fallbackText
        wrapMode: Text.WordWrap
        maximumLineCount: 4
        elide: Text.ElideRight
        lineHeightMode: Text.ProportionalHeight
        lineHeight: 0.95
        verticalAlignment: Text.AlignBottom
    }
}
