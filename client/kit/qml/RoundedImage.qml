import QtQuick
import QtQuick.Shapes

// An image with real rounded corners and no offscreen layer: the decoded texture is the fill
// of a rounded-rectangle Shape (curve renderer, analytic antialiasing), so the corner radius can
// spring every frame for free. Decoding is asynchronous and sized to the slot.
//
// Shape.fillItem lays the texture out at its own pixel size from the shape's origin (fillMode
// is ignored), so the crop/fit is done here with fillTransform.
//
// Keep its size constant while animating (move and scale it with transforms instead): resizing
// an image-filled Shape every frame, which also changes its fill transform, leaked several MB
// per container transform in Qt 6.11.3 (found with the leakdetail scenario).
Item {
    id: root

    property alias source: img.source
    property real radius: Theme.cornerLarge
    property real topLeftRadius: radius
    property real topRightRadius: radius
    property real bottomLeftRadius: radius
    property real bottomRightRadius: radius
    // Width to decode at (0 = the file's own size). Smaller than the file saves texture memory.
    property int decodeWidth: 0
    property int fillMode: Image.PreserveAspectCrop
    readonly property alias status: img.status
    readonly property alias image: img
    property bool fade: true

    readonly property real texW: img.implicitWidth > 0 ? img.implicitWidth : Math.max(1, width)
    readonly property real texH: img.implicitHeight > 0 ? img.implicitHeight : Math.max(1, height)
    readonly property real fit: fillMode === Image.PreserveAspectCrop
                                ? Math.max(width / texW, height / texH)
                                : Math.min(width / texW, height / texH)

    Image {
        id: img
        visible: false
        asynchronous: true
        cache: true
        smooth: true
        sourceSize.width: root.decodeWidth
    }

    Shape {
        anchors.fill: parent
        preferredRendererType: Shape.CurveRenderer
        opacity: root.fade ? appear.value : (img.status === Image.Ready ? 1 : 0)
        visible: opacity > 0.001
        Spring {
            id: appear
            motion: "effectsSlow"
            target: img.status === Image.Ready ? 1 : 0
        }
        ShapePath {
            strokeWidth: -1
            strokeColor: "transparent"
            fillColor: "transparent"
            fillItem: img
            fillTransform: PlanarTransform.fromAffineMatrix(root.fit, 0, 0, root.fit,
                                                            (root.width - root.texW * root.fit) / 2,
                                                            (root.height - root.texH * root.fit) / 2)
            PathRectangle {
                width: root.width
                height: root.height
                topLeftRadius: root.topLeftRadius
                topRightRadius: root.topRightRadius
                bottomLeftRadius: root.bottomLeftRadius
                bottomRightRadius: root.bottomRightRadius
            }
        }
    }
}
