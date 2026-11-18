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
    // The square in the bottom right corner where a button may sit (a lit card's play button,
    // with its margin), and how far the button is there (0..1). Meanwhile a title that would
    // run under it moves up above it. The title is not wrapped again, so it never jitters.
    property real buttonBox: 0
    property real keepClear: 0
    property real titleMargin: 14
    readonly property bool titleUnderButton: buttonBox > 0
                                             && title.x + lastLineWidth > width - buttonBox - 4
    // The title is set from the bottom, so only its last line can meet the button.
    property real lastLineWidth: 0
    readonly property Item titleItem: title
    readonly property real titleLift: titleUnderButton ? keepClear * Math.max(0, buttonBox + 4 - titleMargin) : 0

    radius: Theme.cornerLarge
    antialiasing: true
    gradient: Gradient {
        GradientStop { position: 0.0; color: Theme.fallbackTop(root.hue) }
        GradientStop { position: 1.0; color: Theme.fallbackBottom(root.hue) }
    }

    M3Text {
        id: title
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: root.titleMargin
        anchors.bottomMargin: root.titleMargin + root.titleLift
        onLineLaidOut: line => {
            if (line.isLast)
                root.lastLineWidth = line.implicitWidth
        }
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
