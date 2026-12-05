import QtQuick
import QtQuick.Shapes

// A window button drawn in place of the system title bar: minimise, maximise, restore or
// close; "back" is the same family for leaving something smaller than the window (the viewer). A tonal circle at rest; on hover it springs into a nine-sided cookie (like the quick
// play button of a game card) and into a "sunny" shape while pressed. Close takes the error
// colour when hot (`danger`), unless it closes something smaller than the window (the viewer's
// close, which wears the same family). With Theme.reducedMotion the shape stays round and only
// the colours change.
// The glyphs are drawn as lines, not font icons, so they stay crisp at this small size.
Item {
    id: btn

    property string kind: "minimize"    // minimize, maximize, restore, close, back
    property string tip: ""
    property real size: 40
    // Hover and press reported by the system instead of the pointer handlers: over the
    // maximise button Windows owns the pointer (Snap Layouts), so the handlers see nothing.
    property bool systemHovered: false
    property bool systemPressed: false
    readonly property bool hovered: hover.hovered || systemHovered
    readonly property bool pressed: tap.pressed || systemPressed
    // Shape: 0 circle (rest), 1 cookie (hover), 2 sunny (pressed).
    readonly property real morphTarget: Theme.reducedMotion ? 0 : (pressed ? 2 : (hovered ? 1 : 0))
    property bool danger: kind === "close"

    signal clicked()

    implicitWidth: size
    implicitHeight: size
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: tip
    Accessible.onPressAction: btn.clicked()

    readonly property color restContainer: Theme.surfaceContainerHigh
    readonly property color hotContainer: danger ? Theme.error : Theme.secondaryContainer
    readonly property color restContent: Theme.contentSurfaceVariant
    readonly property color hotContent: danger ? Theme.contentError : Theme.contentSecondaryContainer
    readonly property color containerColor: Theme.over(Theme.over(restContainer, hotContainer, heat.value),
                                                       hotContent, press.value * Theme.statePressed)
    readonly property color contentColor: Theme.over(restContent, hotContent, heat.value)

    Spring {
        id: morph
        motion: "spatialFast"
        epsilon: 0.003
        target: btn.morphTarget
    }
    // Hot: hovered, pressed or focused from the keyboard.
    Spring {
        id: heat
        motion: "effectsFast"
        target: btn.hovered || btn.pressed || (btn.activeFocus && Theme.keyboard) ? 1 : 0
    }
    Spring {
        id: press
        motion: "effectsFast"
        target: btn.pressed ? 1 : 0
    }

    MorphShape {
        anchors.fill: parent
        from: morph.value <= 1 ? "circle" : "cookie9"
        to: morph.value <= 1 ? "cookie9" : "sunny"
        progress: Math.max(0, Math.min(1, morph.value <= 1 ? morph.value : morph.value - 1))
        rotationDeg: morph.value * 20
        color: btn.containerColor
    }

    // ---- glyphs, in a square of Theme.windowGlyph px
    Item {
        id: glyph
        anchors.centerIn: parent
        width: Theme.windowGlyph
        height: Theme.windowGlyph
        readonly property real g: Theme.windowGlyph
        readonly property real inset: Math.round(g / 4)   // the back square of "restore"

        Shape {
            anchors.fill: parent
            visible: btn.kind === "minimize"
            preferredRendererType: Shape.CurveRenderer
            ShapePath {
                strokeColor: btn.contentColor
                strokeWidth: Theme.windowGlyphStroke
                fillColor: "transparent"
                capStyle: ShapePath.RoundCap
                startX: 0
                startY: glyph.g / 2
                PathLine { x: glyph.g; y: glyph.g / 2 }
            }
        }
        Shape {
            anchors.fill: parent
            visible: btn.kind === "maximize"
            preferredRendererType: Shape.CurveRenderer
            ShapePath {
                strokeColor: btn.contentColor
                strokeWidth: Theme.windowGlyphStroke
                fillColor: "transparent"
                PathRectangle {
                    width: glyph.g
                    height: glyph.g
                    radius: Theme.windowGlyphCorner
                }
            }
        }
        Shape {
            anchors.fill: parent
            visible: btn.kind === "restore"
            preferredRendererType: Shape.CurveRenderer
            // The front square, lower left...
            ShapePath {
                strokeColor: btn.contentColor
                strokeWidth: Theme.windowGlyphStroke
                fillColor: "transparent"
                PathRectangle {
                    y: glyph.inset
                    width: glyph.g - glyph.inset
                    height: glyph.g - glyph.inset
                    radius: Theme.windowGlyphCorner
                }
            }
            // ... and the visible edges of the one behind it.
            ShapePath {
                strokeColor: btn.contentColor
                strokeWidth: Theme.windowGlyphStroke
                fillColor: "transparent"
                capStyle: ShapePath.RoundCap
                joinStyle: ShapePath.RoundJoin
                startX: glyph.inset
                startY: 0
                PathLine { x: glyph.g; y: 0 }
                PathLine { x: glyph.g; y: glyph.g - glyph.inset }
            }
        }
        Shape {
            anchors.fill: parent
            visible: btn.kind === "close"
            preferredRendererType: Shape.CurveRenderer
            ShapePath {
                strokeColor: btn.contentColor
                strokeWidth: Theme.windowGlyphStroke
                fillColor: "transparent"
                capStyle: ShapePath.RoundCap
                startX: 0
                startY: 0
                PathLine { x: glyph.g; y: glyph.g }
                PathMove { x: glyph.g; y: 0 }
                PathLine { x: 0; y: glyph.g }
            }
        }
        // An arrow to the left: the shaft, and the head drawn as one stroke.
        Shape {
            anchors.fill: parent
            visible: btn.kind === "back"
            preferredRendererType: Shape.CurveRenderer
            ShapePath {
                strokeColor: btn.contentColor
                strokeWidth: Theme.windowGlyphStroke
                fillColor: "transparent"
                capStyle: ShapePath.RoundCap
                joinStyle: ShapePath.RoundJoin
                startX: glyph.g
                startY: glyph.g / 2
                PathLine { x: 0; y: glyph.g / 2 }
                PathMove { x: glyph.g / 2; y: 0 }
                PathLine { x: 0; y: glyph.g / 2 }
                PathLine { x: glyph.g / 2; y: glyph.g }
            }
        }
    }

    FocusRing {
        targetRadius: btn.width / 2
        shown: btn.activeFocus && Theme.keyboard
    }
    // Only for the pointer handlers' own hover: over maximise Windows shows Snap Layouts there.
    Tooltip {
        text: btn.tip
        shown: hover.hovered && btn.tip !== ""
    }

    HoverHandler {
        id: hover
    }
    TapHandler {
        id: tap
        onTapped: btn.clicked()
    }
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
            btn.clicked()
            event.accepted = true
        }
    }
}
