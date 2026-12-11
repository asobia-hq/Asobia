import QtQuick

// An image with real rounded corners and no offscreen layer: the decoded picture itself is the
// texture of kit/shaders/windowclip.frag (as in ImageWindow.qml), which draws its rounded
// rectangle antialiased at any scale, so the corner radius can spring every frame for free.
// Decoding is asynchronous and sized to the slot.
//
// The shader places the picture by shares of it (0 to 1), never by its pixels. Until 11.12.2026
// this was a Shape filled with the image (`fillItem`): Qt lays such a fill out at the texture's
// size divided by the screen's scale, but an Image's implicit size is divided by it only for
// pictures Qt made for that scale (`image:` addresses, SVG). Covers from files then filled only
// the top left part of their frame at 125, 150 and 200 % (SmokeCovers.qml checks it).
//
// The software renderer (the headless smoke test) has no shaders and draws nothing here.
Item {
    id: root

    property alias source: img.source
    property real radius: Theme.cornerLarge
    // Width to decode at (0 = the file's own size). Smaller than the file saves texture memory.
    // For a file these are its pixels: a picture that must be sharp asks for its width times
    // Screen.devicePixelRatio. For an `image:` address Qt does that multiplication itself.
    property int decodeWidth: 0
    property int fillMode: Image.PreserveAspectCrop
    readonly property alias status: img.status
    readonly property alias image: img
    property bool fade: true

    // Only the picture's proportions count here, whatever its implicit size is measured in.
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

    ShaderEffect {
        readonly property real pad: 2
        readonly property Item source: img
        // The whole picture's size, and the part of it that shows: cropped to this item, or all
        // of it, in the middle.
        readonly property vector2d full: Qt.vector2d(root.texW * root.fit, root.texH * root.fit)
        readonly property real shownW: Math.min(root.width, full.x)
        readonly property real shownH: Math.min(root.height, full.y)
        readonly property vector4d box: Qt.vector4d((full.x - shownW) / 2, (full.y - shownH) / 2, shownW, shownH)
        readonly property real radius: root.radius
        x: (root.width - shownW) / 2 - pad
        y: (root.height - shownH) / 2 - pad
        width: shownW + 2 * pad
        height: shownH + 2 * pad
        opacity: root.fade ? appear.value : (img.status === Image.Ready ? 1 : 0)
        visible: opacity > 0.001 && shownW > 0 && shownH > 0 && GraphicsInfo.api !== GraphicsInfo.Software
        fragmentShader: "qrc:/qt/qml/Asobia/Kit/shaders/windowclip.frag.qsb"
        Spring {
            id: appear
            motion: "effectsSlow"
            target: img.status === Image.Ready ? 1 : 0
        }
    }
}
