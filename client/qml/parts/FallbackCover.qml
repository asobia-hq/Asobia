import QtQuick
import Asobia.Kit
import Asobia.App

// Poster for games without cover art: a two-tone field in the game's own hue and the title set
// in heavy, slightly wide Roboto Flex. (From the prototype; the Steam logo layer comes back
// with the daemon's media cache.)
//
// While the card is lit (`lit`), a play button sits in the bottom right corner (`buttonBox`,
// the square it takes with its margin). A title whose lines beside the button would run under
// it shrinks on a spring, from its bottom left corner, until those lines end left of the
// button; at rest it is full size. The title is only scaled, never wrapped or laid out again,
// so it does not jitter. A title that would need to get smaller than `minTitleScale` to clear
// the button stays full size: the button then overlaps it (a tiny title is worse to read).
//
// Everything here is in the cover's own units (it is laid out at the widest card and scaled,
// see GameCard), while the button and its margins keep their size on screen. So the narrower
// the card, the larger the button is against the title, and the further a title must shrink.
// One-line titles need the most: "Moss and Iron", which fits on one line from 188 px cards on,
// needs 0.68 to 0.70 there, "Paper Comet" down to 0.61 on the narrowest cards (148 px). Hence
// the low minimum: a smaller title beats a covered one.
Rectangle {
    id: root

    property string name: ""
    property real hue: 0.6
    // The program's icon of a game added by hand (a `file:` URL, "" for none): it sits in the
    // upper part of the poster on a soft cookie shape, the title stays at the bottom.
    property string icon: ""
    property real titleSize: Math.max(Theme.fallbackTitleMinSize, width / 8)
    property real titleMargin: 14
    property bool lit: false
    property real buttonBox: 0
    // Room kept between the title and the button.
    property real buttonGap: 6
    property real minTitleScale: 0.6
    readonly property Item titleItem: title
    // The title's lines as laid out, in the title's coordinates: [{ top, bottom, right }].
    property var lines: []
    // The scale that clears the button (1 when nothing is in its way, or when clearing it
    // would take less than minTitleScale), and the scale shown now.
    readonly property real fitScale: fitFor(lines, title.height, buttonBox)
    readonly property real titleScale: shrink.value
    // True when the full-size title runs under the button.
    readonly property bool titleMeetsButton: !clearsAt(1, lines, title.height, buttonBox)

    // Do the lines beside the button end left of it at scale `s` (around the bottom left)?
    function clearsAt(s, all, h, box) {
        if (box <= 0)
            return true
        // The button's square in the title's coordinates, measured from the title's bottom
        // (above) and from its left (across).
        const boxTop = box + buttonGap - titleMargin
        const boxLeft = width - box - buttonGap - titleMargin
        for (const line of all) {
            const lowEdge = (h - line.bottom) * s
            if (lowEdge < boxTop && line.right * s > boxLeft)
                return false
        }
        return true
    }
    function fitFor(all, h, box) {
        if (all.length === 0 || clearsAt(1, all, h, box))
            return 1
        for (let s = 0.99; s >= minTitleScale - 1e-9; s -= 0.01)
            if (clearsAt(s, all, h, box))
                return s
        return 1
    }

    Spring {
        id: shrink
        motion: "spatialDefault"
        epsilon: 0.001
        target: root.lit ? root.fitScale : 1
    }

    radius: Theme.cornerLarge
    antialiasing: true
    gradient: Gradient {
        GradientStop { position: 0.0; color: Theme.fallbackTop(root.hue) }
        GradientStop { position: 1.0; color: Theme.fallbackBottom(root.hue) }
    }

    // Only a game with an icon of its own has a badge: made for it alone, not for every
    // card of a grid (a morph shape and an image, a good part of what a poster costs).
    Loader {
        active: root.icon !== ""
        width: Math.round(root.width * 0.62)
        height: width
        anchors.horizontalCenter: parent.horizontalCenter
        y: Math.round(root.height * 0.14)
        sourceComponent: Item {
            MorphShape {
                anchors.fill: parent
                from: "cookie9"
                to: "cookie9"
                color: Theme.alpha(Theme.fallbackText, Theme.dark ? 0.10 : 0.22)
            }
            Image {
                anchors.centerIn: parent
                width: Math.round(parent.width * 0.66)
                height: width
                source: root.icon
                sourceSize: Qt.size(256, 256)
                fillMode: Image.PreserveAspectFit
                asynchronous: true
                smooth: true
                mipmap: true
            }
        }
    }

    M3Text {
        id: title
        property var _laying: []
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: root.titleMargin
        scale: root.titleScale
        transformOrigin: Item.BottomLeft
        onLineLaidOut: line => {
            if (line.number === 0)
                _laying = []
            _laying.push({ top: line.y, bottom: line.y + line.height, right: line.x + Math.min(line.implicitWidth, line.width) })
            if (line.isLast)
                root.lines = _laying
        }
        role: "headlineSmall"
        sizeOverride: root.titleSize
        weight: Theme.weightFallbackTitle
        widthAxis: 110
        text: root.name
        color: Theme.fallbackText
        wrapMode: Text.WordWrap
        // Under an icon there is room for fewer lines.
        maximumLineCount: root.icon !== "" ? 3 : 4
        elide: Text.ElideRight
        lineHeightMode: Text.ProportionalHeight
        lineHeight: 0.95
        verticalAlignment: Text.AlignBottom
    }
}
