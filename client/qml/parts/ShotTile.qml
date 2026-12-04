import QtQuick
import Asobia.Kit
import Asobia.App

// One screenshot or trailer as a tile: the about tab's mosaic and the viewer's grid of all. The
// picture (a screenshot's thumbnail, a trailer's still) fills it, cropped (PreserveAspectCrop: an
// ultrawide picture too), and fades in when it is decoded; until then a quiet tile of the
// surface's tone. Under the pointer it grows a little on a spring and sinks while pressed, with
// the M3 state layer.
//
// A trailer (protocol 1.9) carries a play badge in its middle. While the pointer rests on it
// (Theme.trailerDelay) and `previews` allows (trailers play by themselves, no less motion, the
// viewer closed), its trailer plays in the tile, muted (kit VideoSurface: no sound ever); the
// pointer leaving stops it and lets the player go.
//
// It asks for its picture only while `wanted` (the owner's tile is laid out). A picture that
// could not be had is a quiet tile with a crossed-out picture, and says so in words (its tooltip
// and its name for a screen reader); a click asks for it again (as the user's own try again). A
// trailer opens on a click even without its still. Any other click is `activated`.
// The keyboard belongs to the owner (one tab stop for all its tiles): it calls act() on Enter
// and sets `focused` on the tile it is on.
Item {
    id: tile

    required property var pictures
    // { kind: "shot" | "movie", id, pic (the picture's id), w?, h?, name? } (GameAbout.qml).
    property var shot: null
    property real radius: Theme.cornerLarge
    property bool wanted: true
    // The width to decode the picture at (0: the file's own).
    property int decodeWidth: 0
    // The keyboard is on this tile (its owner holds the focus).
    property bool focused: false
    // Its name for a screen reader ("Screenshot 3 of 12", "Trailer: Launch trailer").
    property string name: ""
    // Scaled on top of the pointer's grow (the mosaic's tiles unfold from smaller).
    property real extraScale: 1
    // A trailer may play its muted preview under the pointer (the owner's say).
    property bool previews: false
    // The daemon's link for the preview (a trailer's tile only).
    property var backend: null
    property string gameId: ""
    property string lang: "en"
    signal activated()

    readonly property bool isMovie: shot !== null && shot.kind === "movie"
    readonly property string shotId: shot ? String(shot.id) : ""
    // The picture it shows: the screenshot itself, a trailer's still ("" when it has none).
    readonly property string picId: shot ? String(shot.pic !== undefined ? shot.pic : shot.id) : ""
    // "", "waiting", "ready" or "failed": where its picture stands.
    readonly property string phase: pictures && picId !== "" ? pictures.state(picId, "thumb") : ""
    readonly property bool failed: phase === "failed"
    // The picture is on the tile (decoded and faded in).
    readonly property bool pictureShown: picture.status === Image.Ready && appear.value > 0.99
    readonly property bool placeholderShown: placeholder.visible
    readonly property alias hovered: hover.hovered
    readonly property alias tipItem: tip
    readonly property alias badge: badge
    readonly property alias preview: preview
    readonly property alias previewFollower: follower
    // The pointer has rested on the trailer long enough: its preview is wanted.
    property bool previewing: false
    //% "I couldn't load it. Press to try again"
    readonly property string failedText: qsTrId("game.media.failed")

    // A click, or Enter from the owner: a failed picture is asked for again (a trailer opens as
    // well), any other opens.
    function act() {
        const wasFailed = failed
        if (wasFailed)
            pictures.retry(picId, "thumb")
        if (!wasFailed || isMovie)
            activated()
    }
    function ask() {
        if (wanted && picId !== "" && pictures)
            pictures.want(picId, "thumb", false)
    }
    Component.onCompleted: ask()
    onWantedChanged: ask()
    onPicIdChanged: ask()

    scale: grow.value * extraScale
    // Grown under the pointer, or with the keyboard on it, it stands over its neighbours (its
    // focus ring and its tooltip too).
    z: hover.hovered || focused ? 1 : 0
    Accessible.role: Accessible.Button
    Accessible.name: failed && !isMovie ? name + ". " + failedText : name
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
        source: tile.wanted && tile.pictures && tile.picId !== "" ? tile.pictures.path(tile.picId, "thumb") : ""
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
        visible: tile.failed && !tile.isMovie
        name: "hide_image"
        size: Theme.iconMedium
        color: Theme.contentSurfaceVariant
    }

    // ---- a trailer: its muted preview under the pointer, and the play badge
    MovieFollower {
        id: follower
        backend: tile.backend
        gameId: tile.gameId
        lang: tile.lang
        movieId: tile.isMovie ? tile.shotId : ""
        active: tile.isMovie && tile.previewing && tile.backend !== null
    }
    Timer {
        id: dwell
        interval: Theme.trailerDelay
        running: tile.isMovie && tile.previews && hover.hovered
        onTriggered: tile.previewing = true
    }
    onPreviewsChanged: if (!previews) previewing = false
    Connections {
        target: hover
        function onHoveredChanged() {
            if (!hover.hovered)
                tile.previewing = false
        }
    }
    VideoSurface {
        id: preview
        anchors.fill: parent
        radius: tile.radius
        fill: "crop"
        source: follower.url
        active: tile.previewing && tile.previews && follower.playable
    }
    Item {
        id: badge
        readonly property real size: Math.round(Math.min(Theme.mediaPlayBadge, Math.max(Theme.mediaPlayBadgeSmall, tile.height * 0.3)))
        anchors.centerIn: parent
        width: size
        height: size
        visible: tile.isMovie
        opacity: 1 - preview.shown
        Surface {
            anchors.fill: parent
            role: "surfaceContainerHighest"
            radius: width / 2
            opacity: Theme.mediaPlayBadgeOpacity
        }
        Icon {
            anchors.centerIn: parent
            name: "play_arrow"
            filled: true
            size: badge.size >= Theme.mediaPlayBadge ? Theme.iconLarge : Theme.iconMedium
            color: Theme.contentSurface
        }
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
        text: tile.failed && !tile.isMovie ? tile.failedText : tile.name
        shown: (tile.failed || tile.isMovie) && (hover.hovered || (tile.focused && Theme.keyboard))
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
