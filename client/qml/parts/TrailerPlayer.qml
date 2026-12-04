import QtQuick
import QtMultimedia
import Asobia.Kit

// The viewer's trailer player: a video with its sound, made by a Loader in TrailerView.qml
// only for the trailer shown, and destroyed when the viewer leaves it (with it go the
// demuxer, the decoders, the audio stream and the frame textures). Not for use on its own.
// It and kit/qml/VideoLayer.qml are the only files that import Qt Multimedia, so the module
// loads with the first video, not at start-up.
//
// Sound: only here, after the user opened the trailer. `forceMute` (the smoke test and the
// probes) mutes it whatever the user's choice, so a test never makes a sound.
//
// The corners: `radius` (Theme.viewerVideoCorner, 0: a plain rectangle, the author's call).
// Above 0 the video goes through kit/shaders/roundclip.frag, as the previews do.
Item {
    id: player

    property url source
    // Play or pause; the owner decides.
    property bool wanted: true
    property bool muted: false
    property bool forceMute: false
    property real volume: 1
    property real radius: 0

    readonly property real position: media.position
    readonly property real duration: media.duration
    readonly property bool seekable: media.seekable
    readonly property bool playing: media.playbackState === MediaPlayer.PlayingState
    // A frame is on screen (the poster can go).
    readonly property bool shown: frames > 0
    readonly property bool ended: media.mediaStatus === MediaPlayer.EndOfMedia
    // The output's real state, for the smoke test: never sound under `forceMute`.
    readonly property bool silent: audio.muted || audio.volume <= 0
    // The last failure ("format", "resource", "network", "access", "other"), "" if none.
    property string error: ""
    property int frames: 0

    function seek(ms) {
        if (media.seekable)
            media.position = Math.max(0, Math.min(media.duration, ms))
    }
    function apply() {
        if (wanted && source.toString() !== "")
            media.play()
        else
            media.pause()
    }
    onWantedChanged: apply()

    MediaPlayer {
        id: media
        source: player.source
        videoOutput: out
        audioOutput: AudioOutput {
            id: audio
            muted: player.forceMute || player.muted
            volume: player.forceMute ? 0 : player.volume
        }
        onSourceChanged: {
            player.frames = 0
            player.error = ""
            player.apply()
        }
        onErrorOccurred: (error, text) => {
            const kinds = {}
            kinds[MediaPlayer.FormatError] = "format"
            kinds[MediaPlayer.ResourceError] = "resource"
            kinds[MediaPlayer.NetworkError] = "network"
            kinds[MediaPlayer.AccessDeniedError] = "access"
            player.error = kinds[error] || "other"
        }
    }
    // The first decoded frame: only then is there something to show.
    Connections {
        target: out.videoSink
        enabled: player.frames < 2
        function onVideoFrameChanged() {
            player.frames += 1
        }
    }

    VideoOutput {
        id: out
        anchors.fill: parent
        fillMode: VideoOutput.PreserveAspectFit
        // With round corners it is drawn only into a texture, which the clip draws.
        visible: player.radius <= 0
        layer.enabled: player.radius > 0
        layer.smooth: true
    }
    Loader {
        active: player.radius > 0
        sourceComponent: ShaderEffect {
            readonly property real pad: 2
            readonly property Item source: out
            readonly property vector2d size: Qt.vector2d(player.width, player.height)
            readonly property vector4d radii: Qt.vector4d(player.radius, player.radius, player.radius, player.radius)
            x: -pad
            y: -pad
            width: player.width + 2 * pad
            height: player.height + 2 * pad
            fragmentShader: "qrc:/qt/qml/Asobia/Kit/shaders/roundclip.frag.qsb"
        }
    }
}
