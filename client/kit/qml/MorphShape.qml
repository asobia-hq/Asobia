import QtQuick
import QtQuick.Shapes

// One M3 Expressive shape, or a blend of two (`progress` 0 = `from`, 1 = `to`), rotated.
// Geometry is rebuilt only when an input changes, i.e. only while a spring is moving it.
//
// Drawn by the geometry renderer into a 4x multisampled layer, not by the curve renderer. The
// curve renderer (Qt 6.12) smooths every edge of the outline on its own, and next to the
// concave turns of these shapes that leaves single dark pixels and short hairline stripes
// inside the fill: the seam in the save badge and the play button (18.11.2026). Counted with
// the smoke test's shape probe (ASOBIA_PROBE=shapes, the GPU renderer, 64 morph states and the
// save badge at 100 to 175 %): 54 such pixels with the curve renderer, none with the layer;
// quadratic curves instead of the polyline still left a few. The layer reaches a tenth of the
// size beyond the item, so a morph that overshoots its box (EmptyState) is not cut off.
Item {
    id: root

    property string from: "circle"
    property string to: "circle"
    property real progress: 0
    property real rotationDeg: 0
    property color color: Theme.primary

    Shape {
        id: shape
        readonly property real margin: Math.ceil(Math.max(root.width, root.height) * 0.1)
        x: -margin
        y: -margin
        width: root.width + 2 * margin
        height: root.height + 2 * margin
        preferredRendererType: Shape.GeometryRenderer
        layer.enabled: root.visible
        layer.samples: 4
        layer.smooth: true

        ShapePath {
            strokeWidth: -1
            strokeColor: "transparent"
            fillColor: root.color
            PathPolyline {
                path: Shapes.points(root.from, root.to, root.progress, root.rotationDeg, root.width, root.height)
                          .map(p => Qt.point(p.x + shape.margin, p.y + shape.margin))
            }
        }
    }
}
