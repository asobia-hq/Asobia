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

    text: name
    textFormat: Text.PlainText
    color: Theme.contentSurface
    width: size
    height: size
    horizontalAlignment: Text.AlignHCenter
    verticalAlignment: Text.AlignVCenter
    font.family: filled ? Theme.symbolsFilled : Theme.symbols
    font.pixelSize: size
}
