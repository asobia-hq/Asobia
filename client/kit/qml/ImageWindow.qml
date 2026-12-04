import QtQuick

// A picture laid out at a fixed size, `frameWidth` by `frameHeight` (cropped to fill it, as
// Image.PreserveAspectCrop), seen through a window with rounded corners: this item. The window
// stands `frameX` px into the frame (and `frameY` down). Its size, place and corners may change
// every frame for nothing: the decoded picture itself is the texture of
// kit/shaders/windowclip.frag, with no offscreen layer and no Shape, and only the quad and the
// shader's numbers change. For pictures that morph between sizes, as the About tab's carousel
// does (RoundedImage must not be resized every frame, and RoundClip makes a new texture for
// each new size).
//
// Two sources: `source` shows first, and `detailSource` (a sharper copy, the full picture)
// takes its place once it is decoded, with no blank frame between.
//
// The software renderer (the headless smoke test) has no shaders: there the window is a plain
// rectangle, without its rounded corners.
Item {
    id: root

    property url source
    property url detailSource
    property real frameWidth: width
    property real frameHeight: height
    property real frameX: 0
    property real frameY: 0
    property real radius: 0
    // The width to decode at (0: the file's own).
    property int decodeWidth: 0
    // Something is decoded and drawn.
    readonly property bool ready: shownImage.status === Image.Ready
    // The sharper copy is the one drawn.
    readonly property bool detailed: detail.status === Image.Ready
    readonly property bool shaders: GraphicsInfo.api !== GraphicsInfo.Software
    readonly property Image shownImage: detail.status === Image.Ready ? detail : base

    // The texture's place in the frame: the picture scaled to cover it, centred.
    readonly property real texW: shownImage.implicitWidth > 0 ? shownImage.implicitWidth : 1
    readonly property real texH: shownImage.implicitHeight > 0 ? shownImage.implicitHeight : 1
    readonly property real fit: Math.max(frameWidth / texW, frameHeight / texH)
    readonly property real paintedW: texW * fit
    readonly property real paintedH: texH * fit
    readonly property real offsetX: (frameWidth - paintedW) / 2
    readonly property real offsetY: (frameHeight - paintedH) / 2

    // Decoration: the owner carries the name.
    Accessible.ignored: true

    Image {
        id: base
        visible: false
        asynchronous: true
        cache: true
        smooth: true
        source: root.source
        sourceSize.width: root.decodeWidth
    }
    Image {
        id: detail
        visible: false
        asynchronous: true
        cache: true
        smooth: true
        source: root.detailSource
        sourceSize.width: root.decodeWidth
    }

    ShaderEffect {
        readonly property real pad: 2
        readonly property Item source: root.shownImage
        readonly property vector2d full: Qt.vector2d(Math.max(1, root.paintedW), Math.max(1, root.paintedH))
        readonly property vector4d box: Qt.vector4d(root.frameX - root.offsetX, root.frameY - root.offsetY,
                                                    root.width, root.height)
        readonly property real radius: root.radius
        visible: root.shaders && root.ready && root.width > 0 && root.height > 0
        x: -pad
        y: -pad
        width: root.width + 2 * pad
        height: root.height + 2 * pad
        fragmentShader: "qrc:/qt/qml/Asobia/Kit/shaders/windowclip.frag.qsb"
    }

    // Software only: the frame clipped to the window's rectangle.
    Loader {
        anchors.fill: parent
        active: !root.shaders
        sourceComponent: Item {
            clip: true
            Image {
                x: -root.frameX
                y: -root.frameY
                width: root.frameWidth
                height: root.frameHeight
                fillMode: Image.PreserveAspectCrop
                asynchronous: true
                cache: true
                source: root.shownImage.status === Image.Ready ? root.shownImage.source : ""
                sourceSize.width: root.decodeWidth
            }
        }
    }
}
