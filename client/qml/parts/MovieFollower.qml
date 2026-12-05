import QtQuick
import Asobia.App

// One of the About tab's trailers as the daemon gives it (protocol 1.9, `game.trailer` with
// `movie`, asked through `backend.requestMovie`), followed while `active`: a muted preview on
// a tile under the pointer, or the viewer's trailer. The window gets a local file to play,
// never a URL of the network: the daemon downloads the trailer and hands it out while it
// grows.
//
// Active: one follower of the daemon's answers, by its ticket (two followers of one trailer
// never take each other's news). Not active: it stops asking, so a download nobody follows
// stops in the daemon; what it learnt stays until it is active again.
QtObject {
    id: follower

    required property var backend
    property string gameId: ""
    property string movieId: ""
    property string lang: "en"
    // A quality asked for ("480", "720", "1080"; protocol 1.10), "" for the setting's.
    property string quality: ""
    // Play from this time on (ms; the viewer switching quality where the trailer is, protocol
    // 1.12), 0 for the start: a growing file then starts at the piece that holds it.
    property real fromMs: 0
    property bool active: false

    // "" (not asked), "pending", "partial", "complete", "none", "stalled" or "error".
    property string state: ""
    // What to play ("" until there is something): a local file URL.
    property string url: ""
    // The whole trailer, once the daemon has it all ("" before): a trailer that began as a
    // growing file is seekable only from this one.
    property string wholeUrl: ""
    property int progress: -1
    // The whole trailer's play time in ms while a growing file plays (the daemon reads it from
    // the trailer's playlists; the player of a growing file cannot tell it), -1 when unknown.
    // Kept once known: the whole file says it itself.
    property real lengthMs: -1
    // The quality the daemon says the file has ("720", "360"; "" while it does not say).
    property string fileQuality: ""
    // Where `url` starts in the trailer (ms): 0, or where a growing file asked to play from
    // later starts (its player counts its position from there). The whole file starts at 0.
    property real startMs: 0
    // Why there is nothing ("" unless `state` is "error"): the daemon's machine key.
    property string errorKind: ""
    // The ticket of the ask under way (0: none), and the backend it was asked of: kept here,
    // because while the follower is destroyed its `backend` binding may already be gone, and
    // the ask must still be stopped.
    property int ticket: 0
    property var _asked: null
    // Something can play.
    readonly property bool playable: url !== "" && (state === "partial" || state === "complete" || state === "stalled")
    // Nothing will play: said in words by the owner.
    readonly property bool failed: state === "error" || state === "none"

    function start() {
        stop()
        if (!active || gameId === "" || movieId === "")
            return
        state = "pending"
        url = ""
        wholeUrl = ""
        progress = -1
        lengthMs = -1
        fileQuality = ""
        startMs = 0
        errorKind = ""
        _asked = backend
        ticket = backend.requestMovie(gameId, movieId, lang, quality, Math.max(0, Math.round(fromMs)))
    }
    function stop() {
        if (ticket > 0 && _asked)
            _asked.stopMovie(ticket)
        ticket = 0
    }
    onActiveChanged: active ? start() : stop()
    onGameIdChanged: if (active) start()
    onMovieIdChanged: if (active) start()
    onQualityChanged: if (active) start()
    onFromMsChanged: if (active) start()
    Component.onCompleted: if (active) start()
    Component.onDestruction: stop()

    readonly property Connections _news: Connections {
        target: follower.backend
        function onMovieQuality(ticket, quality) {
            if (ticket === follower.ticket && ticket > 0)
                follower.fileQuality = quality
        }
        function onMovieStart(ticket, startMs) {
            if (ticket === follower.ticket && ticket > 0 && follower.url === "")
                follower.startMs = startMs
        }
        function onMovieLength(ticket, lengthMs) {
            if (ticket === follower.ticket && ticket > 0 && lengthMs > 0)
                follower.lengthMs = lengthMs
        }
        function onMovieState(ticket, url, state, progress, errorKind) {
            if (ticket !== follower.ticket || ticket <= 0)
                return
            // A file once given is kept: a later partial answer names the daemon's newest
            // view, and the player keeps the one it opened (as the hero's trailer).
            if (url !== "" && follower.url === "")
                follower.url = url
            if (url !== "" && state === "complete")
                follower.wholeUrl = url
            follower.progress = progress
            follower.errorKind = errorKind
            // "stalled" with a file keeps it playing; without one there is nothing.
            follower.state = state === "stalled" && follower.url === "" ? "none" : state
            if (state === "complete" || state === "none" || state === "error" || state === "stalled")
                follower.ticket = 0
        }
    }
}
