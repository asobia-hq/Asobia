import QtQuick

// Its children, clipped to its own rounded rectangle (each corner a radius of its own) with an
// antialiased edge: for content that moves or scales inside a rounded frame, such as the game
// page's hero art easing in from a zoom under the page's top corners. The children are drawn into a
// texture of this item's size (a ShaderEffectSource) and kit/shaders/roundclip.frag draws it,
// as for trailers (VideoLayer.qml). The texture is drawn again only when the children change.
// Keep the size steady while things move inside: a new size makes a new texture.
//
// The software renderer (the headless smoke test) has no shaders: there the children are
// clipped to the plain rectangle.
Item {
    id: root

    property real radius: 0
    property real topLeftRadius: radius
    property real topRightRadius: radius
    property real bottomLeftRadius: radius
    property real bottomRightRadius: radius
    default property alias content: holder.data
    readonly property bool shaders: GraphicsInfo.api !== GraphicsInfo.Software

    clip: !shaders

    Item {
        id: holder
        width: root.width
        height: root.height
    }
    // The children as a texture; the source hides them from the normal drawing. (A layer on
    // an item made invisible draws no children: an invisible item's children are invisible.)
    ShaderEffectSource {
        id: texture
        width: root.width
        height: root.height
        sourceItem: root.shaders ? holder : null
        hideSource: root.shaders
        smooth: true
        visible: false
    }

    ShaderEffect {
        readonly property real pad: 2
        readonly property Item source: texture
        readonly property vector2d size: Qt.vector2d(root.width, root.height)
        readonly property vector4d radii: Qt.vector4d(root.bottomRightRadius, root.topRightRadius,
                                                      root.bottomLeftRadius, root.topLeftRadius)
        visible: root.shaders
        x: -pad
        y: -pad
        width: root.width + 2 * pad
        height: root.height + 2 * pad
        fragmentShader: "qrc:/qt/qml/Asobia/Kit/shaders/roundclip.frag.qsb"
    }
}
