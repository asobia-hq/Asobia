import QtQuick
import QtQuick.Shapes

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
    // Icons the bundled subset of the font has no glyphs for yet (kit/assets/fonts/NOTICE.txt)
    // are drawn here instead. "add" (the plus): two bars of the glyph's own measures (14 by 2
    // of 24). "pause": two solid bars with round ends (4 by 14 of 24, 4 apart), as the symbol
    // has them in both styles; drawn as outlines they read as "00". The others are round
    // strokes on the glyph's 24 by 24 grid (DrawnGlyphs, made by kit/tools/drawn_icons.py),
    // always in the outline style: `filled` does not change them.
    readonly property string drawnPath: DrawnGlyphs.paths[name] ?? ""
    readonly property bool drawn: name === "add" || name === "pause" || drawnPath !== ""

    text: drawn ? "" : name
    Repeater {
        model: icon.name === "add" ? 2 : 0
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
    Repeater {
        model: icon.name === "pause" ? 2 : 0
        delegate: Rectangle {
            required property int index
            readonly property real long: Math.round(icon.size * 14 / 24)
            readonly property real thick: Math.max(2, Math.round(icon.size * 4 / 24))
            readonly property real apart: Math.max(2, Math.round(icon.size * 4 / 24))
            x: Math.round((icon.size - 2 * thick - apart) / 2) + index * (thick + apart)
            y: Math.round((icon.size - long) / 2)
            width: thick
            height: long
            radius: thick / 2
            color: icon.color
            antialiasing: true
        }
    }
    Repeater {
        model: icon.drawnPath !== "" ? 1 : 0
        delegate: Shape {
            // Laid out on the grid and scaled to the icon: the stroke scales with it.
            width: 24
            height: 24
            scale: icon.size / 24
            transformOrigin: Item.TopLeft
            preferredRendererType: Shape.CurveRenderer
            ShapePath {
                strokeColor: icon.color
                strokeWidth: DrawnGlyphs.stroke
                fillColor: "transparent"
                capStyle: ShapePath.RoundCap
                joinStyle: ShapePath.RoundJoin
                PathSvg {
                    path: icon.drawnPath
                }
            }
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
