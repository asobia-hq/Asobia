import QtQuick
import QtMultimedia
import Asobia.Kit

// The viewer's trailer player: a video with its sound, made by a Loader in TrailerView.qml
// only for the trailer shown (and, for a moment, for the file that takes its place), and
// destroyed when the viewer leaves it (with it go the demuxer, the decoders, the audio stream
// and the frame textures). Not for use on its own. It and kit/qml/VideoLayer.qml are the only
// files that import Qt Multimedia, so the module loads with the first video, not at start-up.
//
// Sound: only here, after the user opened the trailer. `forceMute` (the smoke test, the
// probes, and a player that waits to take over) mutes it whatever the user's choice.
//
// The corners: `radius` (Theme.viewerVideoCorner, 0: a plain rectangle, the author's call).
// Above 0 the video goes through kit/shaders/roundclip.frag, as the previews do.
//
// Where it is in the trailer: `position` counts from the trailer's start. A file that starts
// later in it (the daemon's growing file asked to play from there, protocol 1.12) says so in
// `offset`: its player counts from its own start. `startAt` (before the source is set):
// open the file there and show that frame first (a whole file, which can be seeked); `ready`
// once a frame of that place is decoded. The place is set only once the file is loaded:
// set while it still loads, Qt 6.12's FFmpeg player forgets it and starts at 0 (measured
// 05.12.2026; that sent a quality switch back to the start).
Item {
    id: player

    property url source
    // Where the file starts in the trailer (ms).
    property real offset: 0
    // Where to open it (ms in the trailer), -1 for its start.
    property real startAt: -1
    // Play or pause; the owner decides.
    // The slot binds this after creation. Never play before that binding arrives.
    property bool wanted: false
    property bool muted: false
    property bool forceMute: false
    property real volume: 1
    property real radius: 0

    readonly property real position: media.position + offset
    readonly property real duration: media.duration
    readonly property bool seekable: media.seekable
    readonly property bool playing: media.playbackState === MediaPlayer.PlayingState
    // A frame is on screen (the poster can go).
    readonly property bool shown: frames > 0
    // A frame of the place asked for (`startAt`, else the file's start) is decoded.
    readonly property bool ready: frames > 0 && !_opening && _landed
    readonly property bool ended: media.mediaStatus === MediaPlayer.EndOfMedia
    // The output's real state, for the smoke test: never sound under `forceMute`.
    readonly property bool silent: audio.muted || audio.volume <= 0
    // The last failure ("format", "resource", "network", "access", "other"), "" if none.
    property string error: ""
    property int frames: 0
    // Opening at `startAt`: nothing plays before it stands there.
    property bool _opening: false
    property bool _landed: false

    function seek(ms) {
        if (media.seekable)
            media.position = Math.max(0, Math.min(media.duration, ms - offset))
    }
    // Opens the file at `ms` (in the trailer) again, paused or playing as wanted.
    function goTo(ms) {
        startAt = ms
        _opening = true
        _landed = false
        open()
    }
    function apply() {
        if (_opening)
            return
        if (wanted && source.toString() !== "")
            media.play()
        else
            media.pause()
    }
    onWantedChanged: apply()
    // Once the file is loaded: to `startAt`, then as wanted.
    function open() {
        if (!_opening)
            return
        const s = media.mediaStatus
        if (s === MediaPlayer.NoMedia || s === MediaPlayer.LoadingMedia)
            return
        _opening = false
        if (media.seekable && startAt >= 0)
            media.position = Math.max(0, Math.min(media.duration > 0 ? media.duration : startAt, startAt - offset))
        else
            _landed = true
        apply()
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
            player.frames = 0
            player.error = ""
            player._opening = player.startAt >= 0
            player._landed = player.startAt < 0
            player.apply()
        }
        onSeekableChanged: player.open()
        onMediaStatusChanged: player.open()
        onErrorOccurred: (error, text) => {
            const kinds = {}
            kinds[MediaPlayer.FormatError] = "format"
            kinds[MediaPlayer.ResourceError] = "resource"
            kinds[MediaPlayer.NetworkError] = "network"
            kinds[MediaPlayer.AccessDeniedError] = "access"
            player.error = kinds[error] || "other"
        }
    }
    // Decoded frames: the first one shows the video; the first after an opening at a place
    // says it stands there.
    Connections {
        target: out.videoSink
        enabled: player.frames < 2 || !player._landed
        function onVideoFrameChanged() {
            if (!player._opening && !player._landed)
                player._landed = true
            if (player.frames < 2)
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
