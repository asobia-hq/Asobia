import QtQuick
import Asobia.Kit
import Asobia.App

// One screenshot as a tile: the about tab's mosaic and the viewer's grid of all pictures. The
// thumbnail fills it, cropped (PreserveAspectCrop: an ultrawide picture too), and fades in when
// it is decoded; until then a quiet tile of the surface's tone. Under the pointer it grows a
// little on a spring and sinks while pressed, with the M3 state layer.
//
// It asks for its thumbnail only while `wanted` (the owner's tile is laid out). A picture that
// could not be had is a quiet tile with a crossed-out picture, and says so in words (its tooltip
// and its name for a screen reader); a click asks for it again. Any other click is `activated`.
// The keyboard belongs to the owner (one tab stop for all its tiles): it calls act() on Enter
// and sets `focused` on the tile it is on.
Item {
    id: tile

    required property var pictures
    // { id, w?, h? } from `game.about`.
    property var shot: null
    property real radius: Theme.cornerLarge
    property bool wanted: true
    // The width to decode the thumbnail at (0: the file's own).
    property int decodeWidth: 0
    // The keyboard is on this tile (its owner holds the focus).
    property bool focused: false
    // Its name for a screen reader ("Screenshot 3 of 12").
    property string name: ""
    // Scaled on top of the pointer's grow (the mosaic's tiles unfold from smaller).
    property real extraScale: 1
    signal activated()

    readonly property string shotId: shot ? String(shot.id) : ""
    // "", "waiting", "ready" or "failed": where its thumbnail stands.
    readonly property string phase: pictures ? pictures.state(shotId, "thumb") : ""
    readonly property bool failed: phase === "failed"
    // The picture is on the tile (decoded and faded in).
    readonly property bool pictureShown: picture.status === Image.Ready && appear.value > 0.99
    readonly property bool placeholderShown: placeholder.visible
    readonly property alias hovered: hover.hovered
    readonly property alias tipItem: tip
    //% "I couldn't load it. Press to try again"
    readonly property string failedText: qsTrId("game.media.failed")

    // A click, or Enter from the owner: a failed picture is asked for again, any other opens.
    function act() {
        if (failed)
            pictures.retry(shotId, "thumb")
        else
            activated()
    }
    function ask() {
        if (wanted && shotId !== "" && pictures)
            pictures.want(shotId, "thumb", false)
    }
    Component.onCompleted: ask()
    onWantedChanged: ask()
    onShotIdChanged: ask()

    scale: grow.value * extraScale
    // Grown under the pointer, or with the keyboard on it, it stands over its neighbours (its
    // focus ring and its tooltip too).
    z: hover.hovered || focused ? 1 : 0
    Accessible.role: Accessible.Button
    Accessible.name: failed ? name + ". " + failedText : name
    Accessible.focusable: true
    Accessible.focused: focused
    Accessible.onPressAction: act()

    Spring {
        id: grow
        motion: "spatialFast"
        epsilon: 0.0005
        target: tap.pressed ? Theme.mediaPressScale : (hover.hovered ? Theme.mediaHoverScale : 1)
        onTargetChanged: if (Theme.reducedMotion) snap()
    }

    // Until the picture is in: the surface's tone (also under a failed one).
    Surface {
        id: placeholder
        anchors.fill: parent
        role: "surfaceContainerHigh"
        radius: tile.radius
        visible: appear.value < 0.999
    }
    RoundedImage {
        id: picture
        anchors.fill: parent
        radius: tile.radius
        fade: false
        opacity: appear.value
        visible: opacity > 0.001
        source: tile.wanted && tile.pictures ? tile.pictures.path(tile.shotId, "thumb") : ""
        decodeWidth: tile.decodeWidth
        Spring {
            id: appear
            motion: "effectsSlow"
            epsilon: 0.002
            target: picture.status === Image.Ready ? 1 : 0
            onTargetChanged: if (Theme.reducedMotion) snap()
        }
    }
    Icon {
        anchors.centerIn: parent
        visible: tile.failed
        name: "hide_image"
        size: Theme.iconMedium
        color: Theme.contentSurfaceVariant
    }
    StateLayer {
        radius: tile.radius
        color: Theme.contentSurface
        hovered: hover.hovered
        pressed: tap.pressed
        pressX: tap.point.pressPosition.x
        pressY: tap.point.pressPosition.y
    }
    FocusRing {
        targetRadius: tile.radius
        shown: tile.focused && Theme.keyboard
    }
    Tooltip {
        id: tip
        text: tile.failedText
        shown: tile.failed && (hover.hovered || (tile.focused && Theme.keyboard))
    }
    HoverHandler {
        id: hover
        cursorShape: Qt.PointingHandCursor
    }
    TapHandler {
        id: tap
        gesturePolicy: TapHandler.ReleaseWithinBounds
        onTapped: tile.act()
    }
}
