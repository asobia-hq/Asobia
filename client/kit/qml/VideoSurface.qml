import QtQuick

// A muted, looping video clipped to a rounded rectangle whose corners may spring, for trailer
// previews (a lit game card) and the game page's hero. Put it over the poster (the cover art
// or the hero colour): it stays invisible until its first frame is decoded, then fades in, so
// it never shows black, half-loaded or sharp-edged frames.
//
// - Nothing of Qt Multimedia loads until the first time a surface plays: the player lives in
//   VideoLayer.qml, created by a Loader. When `active` goes false the video fades out and the
//   player is destroyed, which stops it and frees its decoder and textures.
// - No sound, ever: the player has no audio output (a MediaPlayer without one plays no audio).
// - Off entirely in the Feather mode and with reduced motion (Theme.videoAllowed): then nothing
//   loads, and the poster stays.
// - The clip is a fragment shader on the video's layer (shaders/roundclip.frag): analytic
//   antialiasing from a distance field, one device pixel soft at any scale, so it stays clean
//   while a card scales by 2 % and while the corner radius springs. Why this and not a mask or
//   a Shape: client/README.md, "Trailers". Keep the surface's size steady while it plays (move
//   and scale it instead): a new size re-renders the layer at that size.
Item {
    id: root

    // What to play: a local file URL (file:///...). Empty: nothing. A playlist that is still
    // growing plays too: the player waits for each piece (see VideoLayer.qml).
    property url source
    // Play now. The owner decides when (after a hover delay, while a page is open).
    property bool active: false
    property real radius: Theme.cornerLarge
    property real topLeftRadius: radius
    property real topRightRadius: radius
    property real bottomLeftRadius: radius
    property real bottomRightRadius: radius
    // Fill like a cover (cropped to the shape) or fit whole: "crop" or "fit".
    property string fill: "crop"

    // Wants to play and may: the player exists (or is being made) only while this holds or
    // while the video fades out.
    readonly property bool wanted: active && Theme.videoAllowed && !Theme.videoSuspended && source.toString() !== ""
    // True from the first decoded frame on, while the player plays.
    readonly property bool playing: player.item ? player.item.playing : false
    // The player exists (for tests: it must be gone after the surface stops).
    readonly property bool loaded: player.status === Loader.Ready
    // The player has no audio output (for tests; true while there is no player).
    readonly property bool silent: player.item ? player.item.silent : true
    // How far it has faded in, 0..1.
    readonly property real shown: fade.value
    // Milliseconds from `active` to the first frame, -1 until then (for tests and logs).
    property real firstFrameMs: -1
    property real _activeAt: 0

    // The last failure of the player ("format", "resource", "network", "access"), "" if none.
    property string error: ""
    // How often the video reached its end and started again by itself (a stream that was
    // still growing when it opened; VideoLayer.qml), since `active` (for tests and logs).
    property int ends: 0

    onWantedChanged: {
        if (wanted) {
            _activeAt = Date.now()
            // Still there from before, fading out: it simply fades back in.
            firstFrameMs = playing ? 0 : -1
            error = ""
            ends = 0
        }
    }
    onPlayingChanged: if (playing && firstFrameMs < 0) firstFrameMs = Date.now() - _activeAt

    // Decoration: the card or the page around it carries the name and the actions.
    Accessible.ignored: true

    Spring {
        id: fade
        motion: "effectsSlow"
        epsilon: 0.002
        target: root.wanted && root.playing ? 1 : 0
    }

    Loader {
        id: player
        anchors.fill: parent
        // A minimised window may not animate the fade. Release the decoder right away.
        active: !Theme.videoSuspended && (root.wanted || root.shown > 0.002)
        asynchronous: true
        source: active ? Qt.resolvedUrl("VideoLayer.qml") : ""
        opacity: root.shown
        visible: opacity > 0.002
        onLoaded: item.surface = root
    }
}
