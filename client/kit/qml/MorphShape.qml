import QtQuick
import QtQuick.Shapes

// One M3 Expressive shape, or a blend of two (`progress` 0 = `from`, 1 = `to`), rotated.
// Geometry is rebuilt only when an input changes, i.e. only while a spring is moving it.
Shape {
    id: root

    property string from: "circle"
    property string to: "circle"
    property real progress: 0
    property real rotationDeg: 0
    property color color: Theme.primary
    property alias fillItem: path.fillItem

    preferredRendererType: Shape.CurveRenderer

    ShapePath {
        id: path
        strokeWidth: -1
        strokeColor: "transparent"
        fillColor: root.color
        PathPolyline {
            path: Shapes.points(root.from, root.to, root.progress, root.rotationDeg, root.width, root.height)
        }
    }
}
