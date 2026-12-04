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
//
// Moving over to another file of the same trailer (the whole one, once a growing file is
// complete): carryOn(at) before the source changes. The new file opens at `at` and plays (or
// stays paused) as the old one did, and meanwhile the old file's last frame stays on screen
// (`growing`: a copy of the frames is kept under the video, and frozen then), so neither the
// still nor a black frame flashes between, and the start of the file is never heard.
Item {
    id: player

    property url source
    // Play or pause; the owner decides.
    property bool wanted: true
    property bool muted: false
    property bool forceMute: false
    property real volume: 1
    property real radius: 0
    // The source is a growing file that the whole one will replace (the owner says so): its
    // frames are copied as they come, for the hold below.
    property bool growing: false
    // A move to another file under way: where it opens (ms), -1 when none; and the old
    // file's last frame is held over the video until the new one has a frame there.
    property real resumeAt: -1
    property bool holding: false
    // Where the last move opened the new file (ms; the smoke test reads it), -1 before any.
    property real carriedFrom: -1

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
        // Moving to another file: nothing plays before it stands where the old one was.
        if (resumeAt >= 0)
            return
        if (wanted && source.toString() !== "")
            media.play()
        else
            media.pause()
    }
    onWantedChanged: apply()
    // Before the source changes: the new file opens at `at` (ms).
    function carryOn(at) {
        resumeAt = Math.max(0, at)
        carriedFrom = resumeAt
        holding = frames > 0 && radius <= 0
    }
    // The new file opened: to where the old one was, then as wanted.
    // The place is set before it plays (pausing first sent it back to 0, the smoke test
    // 04.12.2026).
    function resume() {
        if (resumeAt < 0 || !media.seekable)
            return
        const at = media.duration > 0 ? Math.min(resumeAt, media.duration) : resumeAt
        media.position = at
        holdUntil = at
        resumeAt = -1
        apply()
    }
    // Where the new file was sent (ms). The seek lands a little after the file starts
    // playing (its first frames are from 0, under the hold), on the key frame before this
    // place: the hold ends with the first frame past half of it.
    property real holdUntil: -1
    Timer {
        // The hold never outlasts a file that does not open.
        interval: Theme.trailerHoldMost
        running: player.holding
        onTriggered: {
            player.holding = false
            if (player.resumeAt >= 0) {
                player.resumeAt = -1
                player.apply()
            }
        }
    }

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
            // A move keeps the frame count: the held frame stands for it.
            if (player.resumeAt < 0)
                player.frames = 0
            player.error = ""
            player.apply()
        }
        onSeekableChanged: player.resume()
        onMediaStatusChanged: player.resume()
        onErrorOccurred: (error, text) => {
            const kinds = {}
            kinds[MediaPlayer.FormatError] = "format"
            kinds[MediaPlayer.ResourceError] = "resource"
            kinds[MediaPlayer.NetworkError] = "network"
            kinds[MediaPlayer.AccessDeniedError] = "access"
            player.error = kinds[error] || "other"
            player.holding = false
        }
    }
    // The first decoded frame: only then is there something to show. After a move, the first
    // frame of the new file at its place ends the hold.
    Connections {
        target: out.videoSink
        enabled: player.frames < 2 || player.holding
        function onVideoFrameChanged() {
            if (player.holding && player.resumeAt < 0 && media.position >= player.holdUntil / 2)
                player.holding = false
            if (player.frames < 2)
                player.frames += 1
        }
    }

    // A copy of the growing file's frames, under the video while it plays, frozen and over it
    // while the whole file opens (see carryOn). Only with square corners (the viewer's).
    ShaderEffectSource {
        anchors.fill: parent
        z: player.holding ? 1 : 0
        sourceItem: out
        live: player.growing && !player.holding
        visible: (player.growing || player.holding) && player.radius <= 0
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
