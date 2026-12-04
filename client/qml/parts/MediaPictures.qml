import QtQuick
import Asobia.App

// The pictures of one game's screenshots as the daemon gives them (protocol 1.8, `game.media`,
// asked through `backend.requestMedia`): for each id and size ("thumb" or "full") its local
// file as a URL, or why it could not be had. Nothing is asked until a part wants it (want()):
// a tile when it is laid out, the viewer for the picture it shows and its two neighbours. At
// most `most` asks are out at once and the rest wait in line, the urgent ones first (a page
// asks for a dozen thumbnails together; the daemon has its own limit and turns away the asks
// past it).
//
// An answer is taken only for an open ask of this game, id and size: another game's, one never
// asked for and one already answered are ignored. The window opens no connection and sees no
// URL: the daemon downloads the picture, checks it and answers with a local file.
QtObject {
    id: pictures

    required property var backend
    property string gameId: ""
    // The language `game.about` was asked in (it picks the daemon's stored answer).
    property string lang: "en"
    // At most this many asks out at once.
    readonly property int most: 6
    // Bumped on every change: bindings that read path(), error() or state() follow it.
    property int revision: 0
    // Every ask sent to the daemon (the smoke test counts them), and those that were the
    // user's own "try again".
    property int asks: 0
    property int retries: 0
    // How long the last answer of each key took, in ms (the smoke test reads it).
    property var took: ({})

    property var _paths: ({})
    property var _errors: ({})
    // Asked, no answer yet: key -> when it was sent (ms).
    property var _open: ({})
    // Waiting to be asked, in order.
    property var _line: []
    // Keys the user asked for again (sent with `retry`: the daemon forgets their failure).
    property var _retry: ({})
    property int _out: 0

    function key(id, size) {
        return id + "|" + size
    }
    // The picture's file URL, "" until it is known.
    function path(id, size) {
        revision
        return _paths[key(id, size)] || ""
    }
    // Why it could not be had (the daemon's machine key), "" when it did not fail.
    function error(id, size) {
        revision
        return _errors[key(id, size)] || ""
    }
    // "ready", "failed", "waiting" (asked or in line) or "" (not wanted yet).
    function state(id, size) {
        revision
        const k = key(id, size)
        if (_paths[k] !== undefined)
            return "ready"
        if (_errors[k] !== undefined)
            return "failed"
        return _open[k] !== undefined || _line.indexOf(k) >= 0 ? "waiting" : ""
    }
    // Asks for a picture unless it is known, failed or already asked; `urgent` puts it at the
    // front of the line (the viewer's current picture).
    function want(id, size, urgent) {
        if (gameId === "" || !id)
            return
        const k = key(id, size)
        if (_paths[k] !== undefined || _errors[k] !== undefined || _open[k] !== undefined)
            return
        const at = _line.indexOf(k)
        if (at >= 0) {
            if (!urgent)
                return
            _line.splice(at, 1)
        }
        if (urgent)
            _line.unshift(k)
        else
            _line.push(k)
        revision += 1
        Qt.callLater(pump)
    }
    // A failed picture, asked again.
    function retry(id, size) {
        const k = key(id, size)
        if (_errors[k] === undefined)
            return
        delete _errors[k]
        _retry[k] = true
        want(id, size, true)
    }
    // A picture known already, asked for again (the smoke test watches a slow one wait).
    function reload(id, size) {
        const k = key(id, size)
        delete _paths[k]
        delete _errors[k]
        want(id, size, true)
    }
    // What another set of pictures already has (the viewer starts from the mosaic's).
    function adopt(other) {
        if (!other || other.gameId !== gameId)
            return
        const from = other._paths
        for (const k in from)
            _paths[k] = from[k]
        revision += 1
    }
    // Another game: nothing of the last one is kept, its late answers are ignored.
    function reset() {
        _paths = {}
        _errors = {}
        _open = {}
        _line = []
        _retry = {}
        _out = 0
        took = {}
        revision += 1
    }
    onGameIdChanged: reset()

    function pump() {
        while (_out < most && _line.length > 0) {
            const k = _line.shift()
            const bar = k.indexOf("|")
            _open[k] = Date.now()
            _out += 1
            asks += 1
            const again = _retry[k] === true
            delete _retry[k]
            if (again)
                retries += 1
            backend.requestMedia(gameId, k.substring(0, bar), k.substring(bar + 1), lang, again)
        }
    }

    readonly property Connections _answers: Connections {
        target: pictures.backend
        function onMediaReady(id, mediaId, size, path, errorKind) {
            if (id !== pictures.gameId)
                return
            const k = pictures.key(mediaId, size)
            const sent = pictures._open[k]
            if (sent === undefined)
                return
            delete pictures._open[k]
            pictures._out = Math.max(0, pictures._out - 1)
            pictures.took[k] = Date.now() - sent
            if (path !== "" && errorKind === "")
                pictures._paths[k] = Format.fileUrl(path)
            else
                pictures._errors[k] = errorKind !== "" ? errorKind : "rpc.internal"
            pictures.revision += 1
            Qt.callLater(pictures.pump)
        }
    }
}
