import QtQuick
import QtQuick.Shapes

// The brand mark: the logo's "play" spiral on a nine-sided cookie (the logo's cloud has nine
// bumps too). Drawn as paths, so it needs no font and renders the same everywhere. Designed at
// 40 px; any other size scales it. `lift` (0..1) blends the cookie into a sunny shape and turns
// it, for a hover.
Item {
    id: mark

    property real lift: 0

    implicitWidth: 40
    implicitHeight: 40

    MorphShape {
        anchors.fill: parent
        from: "cookie9"
        to: "sunny"
        progress: Math.max(0, Math.min(1, mark.lift))
        rotationDeg: mark.lift * 20
        color: Theme.primary
    }
    // The spiral of assets/logo/asobia-mark.svg in its own units (centred on 0,0, stroke
    // 11), scaled to the 40 px mark the way the SVG scales it.
    Shape {
        x: 20.8 * mark.width / 40
        y: 20.4 * mark.height / 40
        scale: 0.304 * mark.width / 40
        transformOrigin: Item.TopLeft
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
            fillColor: "transparent"
            strokeColor: Theme.contentPrimary
            strokeWidth: 11
            capStyle: ShapePath.RoundCap
            joinStyle: ShapePath.RoundJoin
            PathSvg {
                path: "M-26 32 L-26 -26 Q-26 -34 -17.2 -29.2 L27.2 -4.8 Q36 0 27.2 4.8 L-6 23.1 Q-13 26.9 -13 18.9 L-13 -3.9 Q-13 -11.9 -5.9 -8.1 L7 -1"
            }
        }
    }
}
