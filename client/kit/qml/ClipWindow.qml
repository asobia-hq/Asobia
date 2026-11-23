import QtQuick

// A window onto its content: the content is laid out at the item's full size and only the part
// inside `box` (a rounded rectangle of radius `radius`, in this item's coordinates) shows, with
// an antialiased edge. The box may move and grow every frame; the content never changes size
// for it. For a page that opens from a card: the page stands at its final place from the first
// frame and the window grows over it (the game page, "Растущая 2.0").
//
// The clip costs only while `clipping`: the content is drawn into a texture of the item's size
// (a ShaderEffectSource) and kit/shaders/windowclip.frag draws the part inside the box. Not
// clipping, the content is drawn as it is, with nothing in between: set it when the box covers
// the whole item (the page at rest) and the content's own corners are right.
//
// The software renderer (the headless smoke test) has no shaders: there the window is a plain
// rectangle, without its rounded corners.
Item {
    id: root

    property rect box: Qt.rect(0, 0, width, height)
    property real radius: Theme.cornerExtraLarge
    property bool clipping: false
    default property alias content: holder.data
    readonly property bool shaders: GraphicsInfo.api !== GraphicsInfo.Software
    // For tests: whether the content goes through a texture or a clip now.
    readonly property bool layered: texture.sourceItem !== null || plainClip.on

    // Software only: a rectangular window, with the content moved back to its place in it.
    Item {
        id: plainClip
        readonly property bool on: root.clipping && !root.shaders
        x: on ? root.box.x : 0
        y: on ? root.box.y : 0
        width: on ? root.box.width : root.width
        height: on ? root.box.height : root.height
        clip: on

        Item {
            id: holder
            x: -plainClip.x
            y: -plainClip.y
            width: root.width
            height: root.height
        }
    }
    // The content as a texture, only while clipping; the source then hides it from the normal
    // drawing. (A layer on an item made invisible draws no children.)
    ShaderEffectSource {
        id: texture
        width: root.width
        height: root.height
        sourceItem: root.clipping && root.shaders ? holder : null
        hideSource: root.clipping && root.shaders
        smooth: true
        visible: false
    }

    ShaderEffect {
        id: clip
        readonly property real pad: 2
        readonly property Item source: texture
        readonly property vector2d full: Qt.vector2d(root.width, root.height)
        readonly property vector4d box: Qt.vector4d(root.box.x, root.box.y, root.box.width, root.box.height)
        readonly property real radius: root.radius
        visible: root.clipping && root.shaders && root.box.width > 0 && root.box.height > 0
        x: root.box.x - pad
        y: root.box.y - pad
        width: root.box.width + 2 * pad
        height: root.box.height + 2 * pad
        fragmentShader: "qrc:/qt/qml/Asobia/Kit/shaders/windowclip.frag.qsb"
    }
}
