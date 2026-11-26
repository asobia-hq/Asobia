import QtQuick

// A Material Symbols Rounded glyph by ligature name ("play_arrow").
//
// Two static instances are bundled (outline FILL 0 and filled FILL 1, weight 400, optical size
// 24, overlaps removed) instead of the variable font: the variable glyphs have overlapping
// contours, which the distance-field renderer draws with holes; native (DirectWrite) text draws
// them correctly but is a poor fit for a window that re-tints and scales on springs.
Text {
    id: icon

    property string name: ""
    property real size: Theme.iconMedium
    property bool filled: false
    property int weight: 400    // kept for call sites; the static instances are weight 400
    // "add" (the plus) is drawn here: the bundled subset of the font has no glyph for it yet
    // (kit/assets/fonts/NOTICE.txt). Two bars of the glyph's own measures (14 by 2 of 24).
    readonly property bool drawn: name === "add"

    text: drawn ? "" : name
    Repeater {
        model: icon.drawn ? 2 : 0
        delegate: Rectangle {
            required property int index
            readonly property real long: Math.round(icon.size * 14 / 24)
            readonly property real thick: Math.max(2, Math.round(icon.size * 2 / 24))
            anchors.centerIn: parent
            width: index === 0 ? long : thick
            height: index === 0 ? thick : long
            radius: thick / 2
            color: icon.color
            antialiasing: true
        }
    }
    textFormat: Text.PlainText
    color: Theme.contentSurface
    width: size
    height: size
    horizontalAlignment: Text.AlignHCenter
    verticalAlignment: Text.AlignVCenter
    font.family: filled ? Theme.symbolsFilled : Theme.symbols
    font.pixelSize: size
}
