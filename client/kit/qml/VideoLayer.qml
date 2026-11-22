import QtQuick
import QtMultimedia

// The player of a VideoSurface: made by its Loader when the surface starts to play, destroyed
// when it stops (with it go the demuxer, the decoder and the frame textures). Not for use on
// its own. The only file of the kit that imports Qt Multimedia, so the module and its FFmpeg
// libraries load on the first trailer, not at start-up.
Item {
    id: videoLayer

    // The VideoSurface this plays for (set by its Loader).
    property Item surface: null
    // Frames seen so far (counted up to 2): the surface fades in after the first.
    property int frames: 0
    readonly property bool playing: frames > 0 && (player.playbackState === MediaPlayer.PlayingState || restarting)
    // Between the end of a stream and its start again (see onMediaStatusChanged): still
    // playing for the surface, so it does not fade out and back in.
    property bool restarting: false
    // No audio output is attached (checked by the smoke test).
    readonly property bool silent: player.audioOutput === null
    // When the player last started playing, and how many times in a row it ended at once.
    property real startedAt: 0
    property int quickEnds: 0

    // Starts an ended stream again (see onMediaStatusChanged).
    Timer {
        id: restart
        repeat: false
        onTriggered: {
            if (videoLayer.surface && videoLayer.surface.wanted)
                player.play()
            else
                videoLayer.restarting = false
        }
    }

    MediaPlayer {
        id: player
        source: videoLayer.surface ? videoLayer.surface.source : ""
        videoOutput: out
        loops: MediaPlayer.Infinite
        // No audioOutput on purpose: a player without one plays no sound at all, whatever the
        // file holds. Trailers stay silent in the launcher.
        onSourceChanged: {
            videoLayer.frames = 0
            if (source.toString() !== "")
                play()
        }
        // A trailer that was still downloading when it opened plays as a live stream: FFmpeg
        // waits for each piece and stops at the end the daemon writes last. Qt does not loop
        // such a stream (it was not seekable when it opened), so the layer starts it again,
        // now whole. A whole file loops by `loops` and never ends here. A stream that keeps
        // ending at once (FFmpeg gave up on a download that stalled) is started again later
        // each time, and after Theme.videoQuickEndsMost such ends the player gives up: the
        // surface reports "ended" and its owner shows the poster (red team M4).
        onMediaStatusChanged: {
            if (mediaStatus !== MediaPlayer.EndOfMedia || !videoLayer.surface || !videoLayer.surface.wanted)
                return
            videoLayer.surface.ends += 1
            const quick = Date.now() - videoLayer.startedAt < Theme.videoQuickEnd
            videoLayer.quickEnds = quick ? videoLayer.quickEnds + 1 : 0
            if (videoLayer.quickEnds >= Theme.videoQuickEndsMost) {
                videoLayer.restarting = false
                videoLayer.surface.error = "ended"
                return
            }
            videoLayer.restarting = true
            restart.interval = Theme.videoRestartDelay * (videoLayer.quickEnds + 1)
            restart.restart()
        }
        onPlaybackStateChanged: {
            if (playbackState === MediaPlayer.PlayingState) {
                videoLayer.restarting = false
                videoLayer.startedAt = Date.now()
            }
        }
        onErrorOccurred: (error, text) => {
            videoLayer.restarting = false
            restart.stop()
            if (!videoLayer.surface)
                return
            const kinds = {}
            kinds[MediaPlayer.FormatError] = "format"
            kinds[MediaPlayer.ResourceError] = "resource"
            kinds[MediaPlayer.NetworkError] = "network"
            kinds[MediaPlayer.AccessDeniedError] = "access"
            videoLayer.surface.error = kinds[error] || "other"
        }
    }

    // The first decoded frame: only then is there something to show.
    Connections {
        target: out.videoSink
        enabled: videoLayer.frames < 2
        function onVideoFrameChanged() {
            videoLayer.frames += 1
        }
    }

    VideoOutput {
        id: out
        anchors.fill: parent
        fillMode: videoLayer.surface && videoLayer.surface.fill === "fit" ? VideoOutput.PreserveAspectFit
                                                                 : VideoOutput.PreserveAspectCrop
        // Drawn only into a texture of its own size (a hidden layered item is still a texture
        // provider); `clip` below draws that texture.
        visible: false
        layer.enabled: true
        layer.smooth: true
    }

    // The clip: the video's texture through kit/shaders/roundclip.frag, on a quad `pad` units
    // larger than the video on every side, so the antialiased edge also gets the pixels whose
    // centres lie just outside it.
    ShaderEffect {
        id: clip
        readonly property real pad: 2
        readonly property Item source: out
        readonly property vector2d size: Qt.vector2d(videoLayer.width, videoLayer.height)
        readonly property vector4d radii: videoLayer.surface
            ? Qt.vector4d(videoLayer.surface.bottomRightRadius, videoLayer.surface.topRightRadius,
                          videoLayer.surface.bottomLeftRadius, videoLayer.surface.topLeftRadius)
            : Qt.vector4d(0, 0, 0, 0)
        x: -pad
        y: -pad
        width: videoLayer.width + 2 * pad
        height: videoLayer.height + 2 * pad
        fragmentShader: "qrc:/qt/qml/Asobia/Kit/shaders/roundclip.frag.qsb"
    }
}
