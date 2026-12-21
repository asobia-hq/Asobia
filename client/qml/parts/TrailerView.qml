pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// One of the About tab's trailers in the viewer (parts/MediaViewer.qml): its still as the
// poster, then the trailer itself with its sound once the daemon has enough of it (protocol
// 1.9, parts/MovieFollower.qml), and its controls: play and pause, a seek bar with the time,
// the quality, sound on or off and its volume.
//
// It asks for the trailer and makes a player only while `live` (the viewer is open, at rest
// on this trailer). Leaving it (another item, the grid, closing) stops asking and destroys the
// player: a closed viewer holds none.
//
// Shown plainly: the frame's corners are Theme.viewerVideoCorner (0, the author's call), the
// video is fitted inside it on the scrim. The controls stand over the video, `controlsInset`
// above the frame's bottom (clear of the viewer's strip), and fade with the viewer's chrome
// (`chrome`, sliding down by `chromeSlide` as they go: hidden while the trailer plays and the
// pointer rests, parts/MediaViewer.qml).
//
// A trailer still downloading plays from a growing file, which its player takes for a live
// stream: no length, no seeking. The length is the daemon's (protocol 1.9, `length_ms`), so
// the time and the bar are right from the first frame; the part downloaded shows on the bar.
// A trailer the user opened plays even when trailers do not play by themselves
// (`trailers.play`); with trailer downloads off (`trailers.download`) one that is not
// downloaded yet cannot come, and it says so.
//
// **Moving over to another file** of the same trailer, as a video site does: the whole file
// once the growing one is complete, or another quality the user picked (protocol 1.10, the
// quality button and its menu; the pick is kept by the viewer for the next trailers,
// `pickedQuality`). The video that plays is left alone meanwhile. A second player opens the
// new file silently, out of sight, at a place a little ahead of where the trailer is, and
// stops there on that frame (`incoming`); when the trailer reaches that place, the new one
// takes over in the same frame and the old player goes (`handOver`). Two players live only
// for those moments, and only here. Where the new file comes from:
// - a whole file (the cache has the quality, or the download finished): opened at the place,
//   `Theme.trailerSwitchLead` ahead;
// - a quality still downloading (protocol 1.12, `canTrailerSwitch`): the daemon is asked to
//   play from `Theme.trailerSwitchAhead` ahead (`from_ms`); it fetches that part first and
//   hands out a growing file that starts at the piece holding that place (`startMs`), so the
//   new quality plays there after seconds, never after the whole download;
// - a daemon before 1.12 only gives growing files from the start: the switch waits for the
//   whole file.
// While it waits, a small hint over the video says "Switching to 1080p…". When the new file
// comes too late (the trailer is already past its place), it is asked again further ahead,
// each time twice as far, at most `maxChases` times; then a growing file is no longer used,
// and the switch waits for the whole file. The quality given up, the follower of the old one
// stops, which lets its download go (`release`): quick switches back and forth leave no
// download running but the last.
Item {
    id: view

    required property var backend
    property string gameId: ""
    property string lang: "en"
    // { kind: "movie", id: "m<n>", pic: "t<n>" or "", name }.
    property var item: null
    // The viewer is open and at rest on it.
    property bool live: false
    property real radius: Theme.viewerVideoCorner
    // Its still, as a file URL ("" while there is none).
    property string stillPath: ""
    // The setting `trailers.download`.
    property bool downloadsOn: true
    // The smoke test and the probes: never a sound.
    property bool forceMute: false
    // The user's sound, kept by the viewer between trailers.
    // The sound, as the viewer holds it: the controls never set these themselves, they say
    // what the user picked (soundPicked) and the viewer hands it back.
    property bool muted: false
    property real volume: 1
    signal soundPicked(bool muted, real volume)
    // The viewer's chrome: 1 shown, 0 hidden (the controls fade with it), and how far down the
    // controls have slid as it hides (px).
    property real chrome: 1
    property real chromeSlide: 0
    // The chrome is hidden or hiding: the controls take no input meanwhile.
    property bool chromeHidden: false
    // How far above the frame's bottom the controls stand.
    property real controlsInset: 12
    // The quality picked in this viewer ("" none: the setting's), kept by the viewer; `pick`
    // asks the viewer to keep another.
    property string pickedQuality: ""
    signal pick(string quality)

    // The follower of what plays (or will), and the one of a quality picked meanwhile; they
    // swap roles when the pick takes over.
    property int current: 0
    readonly property MovieFollower follower: current === 0 ? followerA : followerB
    readonly property MovieFollower pickFollower: current === 0 ? followerB : followerA
    // The player shown, and the one opening the next file (null when none).
    property int front: 0
    readonly property Item player: front === 0 ? slotA.item : slotB.item
    readonly property Item incoming: front === 0 ? slotB.item : slotA.item
    readonly property Loader frontSlot: front === 0 ? slotA : slotB
    readonly property Loader backSlot: front === 0 ? slotB : slotA
    readonly property alias controls: controls
    readonly property string timeText: time.text
    readonly property alias seekBar: seekBar
    readonly property alias playButton: playButton
    readonly property alias muteButton: muteButton
    readonly property alias qualityButton: qualityButton
    readonly property alias qualityMenu: qualityMenu
    readonly property alias switchHint: switchHint
    readonly property alias errorItem: errorColumn
    readonly property bool playing: player !== null && player.playing
    // The pointer is on the controls, or the keyboard is in them (the viewer keeps its chrome).
    readonly property bool controlsHovered: controlsHover.hovered
    readonly property bool controlsFocused: playButton.activeFocus || seekBar.activeFocus || muteButton.activeFocus
                                            || volumeBar.activeFocus || qualityButton.activeFocus || qualityMenu.open
    // The trailer's length (ms): the player's, else the daemon's while a growing file plays;
    // 0 when neither knows it.
    readonly property real duration: player !== null && player.duration > 0 ? player.duration
                                     : follower.lengthMs > 0 ? follower.lengthMs : 0
    // What the player shown plays: a growing file (the whole one will replace it), or the whole.
    readonly property bool growing: frontSlot.src !== "" && frontSlot.src !== follower.wholeUrl
    readonly property bool useWhole: frontSlot.src !== "" && frontSlot.src === follower.wholeUrl
    // Keep the frame and position on suspension. Like Space, this pause lasts
    // until the user asks to play, even if a different quality finishes loading.
    property bool userPaused: false
    readonly property bool suspended: Theme.videoSuspended
    onSuspendedChanged: {
        if (suspended)
            userPaused = true
        else
            Qt.callLater(view.update)
    }
    // Why it does not play, in words ("" while it does or may).
    readonly property string problem: {
        if (player !== null && player.error !== "")
            //% "I couldn't play this trailer"
            return qsTrId("game.trailer.unplayable")
        if (!follower.failed)
            return ""
        if (follower.errorKind === "net.unavailable" && !downloadsOn)
            //% "Trailer downloads are off in Settings"
            return qsTrId("game.trailer.downloads_off")
        //% "I couldn't load this trailer"
        return qsTrId("game.trailer.failed")
    }
    readonly property string problemBody: {
        if (problem === "" || (player !== null && player.error !== ""))
            return ""
        if (follower.errorKind === "net.unavailable" && !downloadsOn)
            //% "Turn on downloading trailers in Settings to watch it here."
            return qsTrId("game.trailer.downloads_off_body")
        if (follower.errorKind === "link.unsupported")
            //% "This Asobia service can't play trailers yet. Update Asobia."
            return qsTrId("game.trailer.unsupported")
        return follower.state === "none" ? "" : Format.errorKind(follower.errorKind)
    }
    readonly property bool canRetry: problem !== "" && follower.errorKind !== "link.unsupported"
                                     && !(follower.errorKind === "net.unavailable" && !downloadsOn)

    function toggle() {
        if (!player || suspended)
            return
        if (player.playing) {
            userPaused = true
            return
        }
        // One that ended (or stopped) plays again: from the start when it ended.
        if (player.ended && player.seekable)
            player.seek(0)
        userPaused = false
        player.apply()
    }
    function retry() {
        userPaused = suspended
        follower.start()
    }

    // ---- the quality
    readonly property bool qualityOn: backend.canTrailerQuality
    // The daemon plays a quality still downloading from a later place (protocol 1.12).
    readonly property bool canSwitch: backend.canTrailerSwitch === true
    // What the file playing (or coming) was asked in ("" the setting's).
    property string playingAsked: ""
    // The quality of what plays, as the daemon says it ("" unknown).
    readonly property string shownQuality: follower.fileQuality
    // A pick is being fetched: the trailer plays on meanwhile.
    readonly property bool picking: live && qualityOn && pickedQuality !== "" && pickedQuality !== playingAsked
    readonly property bool switching: picking && !pickFollower.failed
    // A pick that could not be had, in words, for a moment ("" none).
    property string qualityProblem: ""

    function chooseQuality(q) {
        qualityProblem = ""
        pick(q)
    }

    // ---- moving over to another file (see the top)
    // "": none; "whole": the growing file's whole one; "pick": the quality picked.
    property string handOverKind: ""
    // Times the new file came too late and was asked again further on.
    property int chases: 0
    readonly property int maxChases: 3
    // A growing file of the pick is not used any more: its whole file is waited for.
    property bool wholeOnly: false
    // Where the trailer is (ms), for asking where to open the next file.
    function at() {
        return player ? player.position : 0
    }
    // How far ahead of it a whole file opens: a little (the time to open it and find the
    // place), twice as far after each time it came too late; none while it is paused.
    function wholeAt() {
        if (!player || player.ended)
            return 0
        return at() + (player.playing ? Theme.trailerSwitchLead * Math.pow(2, chases) : 0)
    }

    // Starts afresh: a new trailer, or the viewer left it.
    function reset() {
        dropIncoming()
        slotA.load("", 0, -1)
        slotB.load("", 0, -1)
        front = 0
        current = 0
        userPaused = suspended
        qualityProblem = ""
        chases = 0
        wholeOnly = false
        playingAsked = live && qualityOn ? pickedQuality : ""
        followerB.active = false
        followerB.fromMs = 0
        followerA.fromMs = 0
        followerA.quality = playingAsked
        followerA.active = live
    }
    onItemChanged: reset()
    onLiveChanged: reset()
    Component.onCompleted: reset()

    // What should happen next, looked at again whenever something it depends on changes.
    function update() {
        if (!live || suspended)
            return
        const f = follower
        // Nothing plays yet: the first file.
        if (frontSlot.src === "") {
            if (f.playable)
                frontSlot.load(f.url, f.startMs, -1)
            return
        }
        if (picking) {
            const p = pickFollower
            if (!p.active)
                return
            // The pick's file: the whole one, else a growing one that starts ahead of here.
            let src = "", offset = 0, startAt = -1
            if (p.wholeUrl !== "") {
                src = p.wholeUrl
                startAt = wholeAt()
            } else if (p.playable && canSwitch && !wholeOnly && p.fromMs > 0) {
                src = p.url
                offset = p.startMs
            }
            if (src !== "")
                beginIncoming("pick", src, offset, startAt)
            return
        }
        // The whole file of the growing one that plays.
        if (handOverKind === "" && growing && f.wholeUrl !== "")
            beginIncoming("whole", f.wholeUrl, 0, wholeAt())
    }
    function beginIncoming(kind, src, offset, startAt) {
        if (handOverKind === kind && backSlot.src === src)
            return
        handOverKind = kind
        backSlot.load(src, offset, startAt)
    }
    function dropIncoming() {
        handOverKind = ""
        backSlot.load("", 0, -1)
    }
    // The next file stands on its frame: it takes over when the trailer gets there.
    function tryHandOver() {
        const next = incoming
        if (suspended || handOverKind === "" || !next || !next.ready)
            return
        if (next.error !== "") {
            if (handOverKind === "pick")
                failPick()
            dropIncoming()
            return
        }
        const p = player
        const a = p ? p.position : 0
        const b = next.position
        const stillOrDone = !p || p.ended || !p.playing
        if (!stillOrDone && a - b > Theme.trailerSwitchBehind) {
            // Behind the trailer: asked again further on, else it takes over all the same.
            if (!chase())
                handOver()
            return
        }
        // Ahead of the trailer: wait for it (positions are checked each frame meanwhile).
        if (stillOrDone || a >= b - Theme.trailerSwitchSlack)
            handOver()
    }
    // The new file came too late, or never showed its place: further ahead, twice as far
    // each time. False when it gives up and the file should take over as it is.
    function chase() {
        if (handOverKind === "")
            return true
        chases += 1
        const view_ = handOverKind === "pick" && pickFollower.wholeUrl === ""
        if (chases > maxChases) {
            if (!view_)
                return false
            // A growing file keeps coming too late: the whole file then (the old quality
            // plays on until it is there).
            wholeOnly = true
            dropIncoming()
            return true
        }
        if (view_) {
            dropIncoming()
            pickFollower.fromMs = at() + Theme.trailerSwitchAhead * Math.pow(2, chases)
        } else if (incoming) {
            incoming.goTo(wholeAt())
        }
        return true
    }
    // The last move to another file, for the smoke test: what it was, where the trailer was
    // and where the new file took over (ms), and how many moves there were.
    property var lastHandOver: null
    function handOver() {
        const kind = handOverKind
        const wasEnded = player !== null && player.ended
        lastHandOver = {
            kind: kind,
            from: player ? player.position : 0,
            to: incoming ? incoming.position : 0,
            count: (lastHandOver ? lastHandOver.count : 0) + 1
        }
        const old = frontSlot
        handOverKind = ""
        chases = 0
        front = front === 0 ? 1 : 0
        old.load("", 0, -1)
        if (wasEnded)
            userPaused = true
        if (kind === "pick") {
            // The pick plays: its follower is the one of what plays, the other lets go.
            const gone = follower
            current = current === 0 ? 1 : 0
            playingAsked = pickedQuality
            gone.active = false
            gone.fromMs = 0
            wholeOnly = false
        }
        update()
    }
    function failPick() {
        //% "I couldn't get the trailer in %1"
        qualityProblem = qsTrId("game.trailer.quality_failed").arg(pickedQuality + "p")
        problemClear.restart()
        pick(playingAsked)
    }
    // A pick changed (or was taken back): the follower of the pick asks for it, from ahead
    // of here when the daemon can play a quality still downloading from there.
    function startPick() {
        dropIncoming()
        chases = 0
        wholeOnly = false
        const p = pickFollower
        if (!picking) {
            p.active = false
            p.fromMs = 0
            update()
            return
        }
        // Nothing plays yet: the trailer simply starts in the quality picked.
        if (frontSlot.src === "") {
            playingAsked = pickedQuality
            follower.quality = pickedQuality
            follower.start()
            return
        }
        p.active = false
        p.quality = pickedQuality
        p.fromMs = canSwitch && player && !player.ended ? at() + Theme.trailerSwitchAhead : 0
        p.active = true
    }
    onPickingChanged: startPick()
    onPickedQualityChanged: if (picking) startPick()

    readonly property bool pickFailed: picking && pickFollower.failed
    onPickFailedChanged: if (pickFailed) failPick()
    Timer {
        id: problemClear
        interval: Theme.snackbarDuration
        onTriggered: view.qualityProblem = ""
    }
    // While a next file waits on its frame ahead of the trailer: checked every frame.
    FrameAnimation {
        running: !view.suspended && view.handOverKind !== "" && view.incoming !== null && view.incoming.ready
        onTriggered: view.tryHandOver()
    }
    // A next file that never shows its place gives way: asked again further on.
    Timer {
        interval: Theme.trailerSwitchMost
        running: !view.suspended && view.handOverKind !== "" && view.incoming !== null && !view.incoming.ready
        onTriggered: if (!view.chase()) view.dropIncoming()
    }

    Accessible.role: Accessible.Animation
    Accessible.name: item ? Format.trailerName(item.name) : ""

    MovieFollower {
        id: followerA
        backend: view.backend
        gameId: view.gameId
        lang: view.lang
        movieId: view.item ? String(view.item.id) : ""
        onStateChanged: Qt.callLater(view.update)
        onWholeUrlChanged: Qt.callLater(view.update)
        onUrlChanged: Qt.callLater(view.update)
    }
    MovieFollower {
        id: followerB
        backend: view.backend
        gameId: view.gameId
        lang: view.lang
        movieId: view.item ? String(view.item.id) : ""
        onStateChanged: Qt.callLater(view.update)
        onWholeUrlChanged: Qt.callLater(view.update)
        onUrlChanged: Qt.callLater(view.update)
    }

    // The trailer's still (the tile's picture) until a frame of the video is there.
    Surface {
        anchors.fill: parent
        role: "surfaceContainerHigh"
        radius: view.radius
        visible: !poster.ready && !(view.player && view.player.shown)
    }
    RoundedImage {
        id: poster
        readonly property bool ready: status === Image.Ready
        anchors.fill: parent
        radius: view.radius
        fade: false
        fillMode: Image.PreserveAspectFit
        source: view.stillPath
        visible: ready && !(view.player && view.player.shown)
    }

    // The two players: the one shown, and for a moment the one that takes its place.
    component Slot: Loader {
        id: slot
        // What it plays ("" none), where that file starts in the trailer, where to open it.
        property string src: ""
        property real offset: 0
        property real startAt: -1
        readonly property bool isFront: view.frontSlot === slot
        function load(url, offsetMs, startMs) {
            offset = offsetMs
            startAt = startMs
            src = url
            if (item && url !== "") {
                item.offset = offsetMs
                item.startAt = startMs
                item.source = url
            }
        }
        anchors.fill: parent
        z: isFront ? 1 : 0
        // The one waiting is not drawn (its frames still come); it takes over in one frame.
        opacity: isFront ? 1 : 0
        active: view.live && src !== ""
        asynchronous: true
        source: active ? Qt.resolvedUrl("TrailerPlayer.qml") : ""
        onLoaded: {
            item.offset = offset
            item.startAt = startAt
            item.source = src
        }
        Binding {
            target: slot.item
            when: slot.item !== null
            property: "wanted"
            value: slot.isFront && !view.suspended && !view.userPaused
        }
        Binding {
            target: slot.item
            when: slot.item !== null
            property: "muted"
            value: view.muted
        }
        Binding {
            target: slot.item
            when: slot.item !== null
            property: "volume"
            value: view.volume
        }
        Binding {
            target: slot.item
            when: slot.item !== null
            property: "forceMute"
            value: view.suspended || view.forceMute || !slot.isFront
        }
        Binding {
            target: slot.item
            when: slot.item !== null
            property: "radius"
            value: view.radius
        }
    }
    Slot {
        id: slotA
    }
    Slot {
        id: slotB
    }
    Connections {
        target: view.incoming
        function onReadyChanged() {
            view.tryHandOver()
        }
        function onErrorChanged() {
            if (view.incoming && view.incoming.error !== "")
                view.tryHandOver()
        }
    }

    // Waiting: once the wait is long enough to see.
    LoadingIndicator {
        anchors.centerIn: parent
        size: 48
        visible: view.live && !view.suspended && view.problem === "" && !(view.player && view.player.shown) && waitGrace.passed
        running: visible
        label: qsTrId("game.trailer_loading")
        Timer {
            id: waitGrace
            property bool passed: false
            interval: Theme.loadingGrace
            running: view.live && !(view.player && view.player.shown)
            onRunningChanged: if (running) passed = false
            onTriggered: passed = true
        }
    }

    // "Switching to 1080p…": a small pill over the video, just above the controls' place (clear
    // of the viewer's top row and its count), while a pick is fetched and the old quality plays
    // on. It stays with the chrome hidden (it is news, not a control), rising a little in.
    Surface {
        id: switchHint
        readonly property bool wanted: view.switching && view.player !== null && view.player.shown && view.problem === ""
        //% "Switching to %1…"
        readonly property string text: qsTrId("game.trailer.quality_switching").arg(view.pickedQuality + "p")
        anchors.horizontalCenter: parent.horizontalCenter
        y: view.height - view.controlsInset - controls.height - height - Theme.space200
           + (1 - hintIn.value) * (Theme.reducedMotion ? 0 : Theme.space100)
        z: 5
        width: hintRow.implicitWidth + 2 * Theme.space200
        height: 36
        radius: height / 2
        role: "surfaceContainerHigh"
        opacity: hintIn.value * Theme.viewerControlsOpacity
        visible: opacity > 0.01
        Accessible.role: Accessible.StaticText
        Accessible.name: text
        Spring {
            id: hintIn
            motion: Theme.reducedMotion ? "effectsDefault" : "effectsSlow"
            epsilon: 0.005
            target: switchHint.wanted ? 1 : 0
        }
        Row {
            id: hintRow
            anchors.centerIn: parent
            spacing: Theme.space100
            LoadingIndicator {
                anchors.verticalCenter: parent.verticalCenter
                size: 20
                running: switchHint.visible
                label: switchHint.text
            }
            M3Text {
                anchors.verticalCenter: parent.verticalCenter
                role: "labelLarge"
                text: switchHint.text
                color: Theme.contentSurface
                Accessible.ignored: true
            }
        }
    }

    // Why it does not play, in words, with Try again when trying again can help: over the
    // still, darkened so the words read on any picture.
    Rectangle {
        anchors.fill: parent
        radius: view.radius
        visible: errorColumn.visible
        color: Theme.alpha(Theme.scrim, Theme.viewerVideoDim)
    }
    Column {
        id: errorColumn
        anchors.centerIn: parent
        width: Math.min(parent.width - 32, 400)
        spacing: 12
        visible: view.live && view.problem !== ""
        Surface {
            anchors.horizontalCenter: parent.horizontalCenter
            width: 64
            height: 64
            radius: 32
            role: "surfaceContainerHighest"
            Icon {
                anchors.centerIn: parent
                name: "videocam_off"
                size: Theme.iconExtraLarge
                color: Theme.contentSurfaceVariant
            }
        }
        M3Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            role: "titleMedium"
            wrapMode: Text.Wrap
            color: Theme.darkContentSurface
            text: view.problem
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        M3Text {
            width: parent.width
            visible: text !== ""
            horizontalAlignment: Text.AlignHCenter
            role: "bodyMedium"
            wrapMode: Text.Wrap
            color: Theme.darkContentSurfaceVariant
            text: view.problemBody
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        Button {
            anchors.horizontalCenter: parent.horizontalCenter
            visible: view.canRetry
            variant: "tonal"
            icon: "history"
            label: qsTrId("game.tab.retry")
            Accessible.name: label
            onClicked: view.retry()
        }
    }

    // The controls: on a pill under the middle of the video, over it, fading with the chrome
    // and sliding down a little as they go.
    Item {
        id: controls
        readonly property bool shown: view.player !== null && view.player.shown && view.problem === ""
        width: Math.min(view.width - 24, 640)
        height: 56
        z: 4
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: view.controlsInset - view.chromeSlide
        opacity: view.chrome
        visible: shown && (opacity > 0.01 || !view.chromeHidden)
        enabled: shown && !view.suspended && !view.chromeHidden

        HoverHandler {
            id: controlsHover
        }

        Surface {
            anchors.fill: parent
            role: "surfaceContainerHigh"
            radius: height / 2
            opacity: Theme.viewerControlsOpacity
        }
        IconButton {
            id: playButton
            x: 8
            anchors.verticalCenter: parent.verticalCenter
            icon: view.playing ? "pause" : "play_arrow"
            //% "Pause"
            tip: view.playing ? qsTrId("game.trailer.pause")
                              //% "Play"
                              : qsTrId("game.trailer.play")
            onClicked: view.toggle()
        }
        M3Text {
            id: time
            x: playButton.x + playButton.width + 8
            anchors.verticalCenter: parent.verticalCenter
            role: "labelLarge"
            // Without a length (a daemon before 1.9 with a growing file) only the time played.
            text: !view.player ? ""
                  : Format.clock(seekBar.shownPosition) + (view.duration > 0 ? " / " + Format.clock(view.duration) : "")
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        // The seek bar: click or drag to a time; Left and Right step 5 s when it holds the
        // keyboard. A trailer still downloading cannot be moved in: it shows where it is, by
        // the daemon's length, and how much is downloaded.
        Item {
            id: seekBar
            readonly property real duration: view.duration
            readonly property bool usable: view.player !== null && view.player.seekable && view.player.duration > 0
            // Downloaded so far (0 to 1) while a growing file plays.
            readonly property real loaded: view.growing && view.follower.progress >= 0 ? Math.min(1, view.follower.progress / 100) : 0
            // Where the handle stands: under the pointer while dragged, else the player's.
            property real dragPosition: -1
            readonly property real shownPosition: dragPosition >= 0 ? dragPosition : (view.player ? view.player.position : 0)
            readonly property real fraction: duration > 0 ? Math.max(0, Math.min(1, shownPosition / duration)) : 0
            x: time.x + time.implicitWidth + 16
            width: Math.max(40, (qualityButton.visible ? qualityButton.x : muteButton.x) - 16 - x)
            height: 40
            anchors.verticalCenter: parent.verticalCenter
            activeFocusOnTab: usable
            Accessible.role: Accessible.Slider
            //% "Trailer position"
            Accessible.name: qsTrId("game.trailer.position")
            Accessible.description: time.text
            function at(px) {
                return Math.max(0, Math.min(1, px / width)) * duration
            }
            Keys.onPressed: event => {
                if (!usable)
                    return
                if (event.key === Qt.Key_Left || event.key === Qt.Key_Right) {
                    view.player.seek(view.player.position + (event.key === Qt.Key_Left ? -5000 : 5000))
                    event.accepted = true
                }
            }
            Rectangle {
                id: track
                width: parent.width
                height: 4
                radius: Theme.cornerHairline
                anchors.verticalCenter: parent.verticalCenter
                color: Theme.outlineVariant
                Rectangle {
                    width: parent.width * Math.max(seekBar.loaded, seekBar.fraction)
                    height: parent.height
                    radius: parent.radius
                    color: Theme.alpha(Theme.primary, Theme.trailerLoadedOpacity)
                    visible: seekBar.loaded > 0
                }
                Rectangle {
                    width: parent.width * seekBar.fraction
                    height: parent.height
                    radius: parent.radius
                    color: Theme.primary
                }
            }
            Rectangle {
                width: 4
                height: 20
                radius: Theme.cornerHairline
                anchors.verticalCenter: parent.verticalCenter
                x: Math.round(seekBar.fraction * (seekBar.width - width))
                color: Theme.primary
                visible: seekBar.usable
            }
            FocusRing {
                targetRadius: Theme.cornerSmall
                shown: seekBar.activeFocus && Theme.keyboard
            }
            TapHandler {
                enabled: seekBar.usable
                gesturePolicy: TapHandler.ReleaseWithinBounds
                onTapped: eventPoint => view.player.seek(seekBar.at(eventPoint.position.x))
            }
            DragHandler {
                enabled: seekBar.usable
                target: null
                yAxis.enabled: false
                onActiveChanged: {
                    if (active)
                        return
                    if (seekBar.dragPosition >= 0)
                        view.player.seek(seekBar.dragPosition)
                    seekBar.dragPosition = -1
                }
                onCentroidChanged: if (active) seekBar.dragPosition = seekBar.at(centroid.position.x)
            }
            HoverHandler {
                enabled: seekBar.usable
                cursorShape: Qt.PointingHandCursor
            }
        }
        // The quality: what the file has ("720p"), a menu of the others. While a pick is
        // fetched, a small indicator stands beside it.
        Item {
            id: qualityButton
            readonly property string label: view.shownQuality !== "" ? view.shownQuality + "p" : ""
            x: muteButton.x - width - 4
            width: qualityRow.implicitWidth + 24
            height: 40
            anchors.verticalCenter: parent.verticalCenter
            visible: view.qualityOn && (label !== "" || view.switching)
            activeFocusOnTab: visible
            Accessible.role: Accessible.Button
            //% "Trailer quality: %1"
            Accessible.name: qsTrId("game.trailer.quality").arg(label)
            //% "Getting %1…"
            Accessible.description: view.switching ? qsTrId("game.trailer.quality_getting").arg(view.pickedQuality + "p")
                                                   : view.qualityProblem
            Accessible.onPressAction: view.openQualityMenu()
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                    view.openQualityMenu()
                    event.accepted = true
                }
            }
            StateLayer {
                radius: height / 2
                color: Theme.contentSurface
                hovered: qualityHover.hovered
                pressed: qualityTap.pressed
                pressX: qualityTap.point.pressPosition.x
                pressY: qualityTap.point.pressPosition.y
            }
            Row {
                id: qualityRow
                anchors.centerIn: parent
                spacing: 6
                LoadingIndicator {
                    anchors.verticalCenter: parent.verticalCenter
                    size: 20
                    visible: view.switching
                    running: visible
                    label: qualityButton.Accessible.description
                }
                M3Text {
                    anchors.verticalCenter: parent.verticalCenter
                    role: "labelLarge"
                    text: view.switching ? view.pickedQuality + "p" : qualityButton.label
                    color: Theme.contentSurface
                    Accessible.ignored: true
                }
            }
            FocusRing {
                targetRadius: qualityButton.height / 2
                shown: qualityButton.activeFocus && Theme.keyboard
            }
            Tooltip {
                text: view.qualityProblem !== "" ? view.qualityProblem
                                                 : (view.switching ? qualityButton.Accessible.description : qualityButton.Accessible.name)
                shown: view.qualityProblem !== "" || qualityHover.hovered
            }
            HoverHandler {
                id: qualityHover
                cursorShape: Qt.PointingHandCursor
            }
            TapHandler {
                id: qualityTap
                gesturePolicy: TapHandler.ReleaseWithinBounds
                onTapped: view.openQualityMenu()
            }
        }
        IconButton {
            id: muteButton
            x: volumeBar.x - width - 4
            anchors.verticalCenter: parent.verticalCenter
            icon: view.muted || view.volume <= 0 ? "volume_off" : "volume_up"
            //% "Sound on"
            tip: view.muted ? qsTrId("game.trailer.unmute")
                            //% "Sound off"
                            : qsTrId("game.trailer.mute")
            onClicked: view.soundPicked(!view.muted, view.volume)
        }
        // The volume: click or drag; Left and Right in tenths.
        Item {
            id: volumeBar
            width: 88
            height: 40
            x: controls.width - width - 20
            anchors.verticalCenter: parent.verticalCenter
            activeFocusOnTab: true
            Accessible.role: Accessible.Slider
            //% "Volume"
            Accessible.name: qsTrId("game.trailer.volume")
            Accessible.description: Math.round(view.volume * 100) + " %"
            function set(px) {
                const v = Math.max(0, Math.min(1, px / width))
                view.soundPicked(v <= 0, v)
            }
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Left || event.key === Qt.Key_Right) {
                    const v = Math.max(0, Math.min(1, Math.round((view.volume + (event.key === Qt.Key_Left ? -0.1 : 0.1)) * 10) / 10))
                    view.soundPicked(v <= 0, v)
                    event.accepted = true
                }
            }
            Rectangle {
                width: parent.width
                height: 4
                radius: Theme.cornerHairline
                anchors.verticalCenter: parent.verticalCenter
                color: Theme.outlineVariant
                Rectangle {
                    width: parent.width * (view.muted ? 0 : view.volume)
                    height: parent.height
                    radius: parent.radius
                    color: Theme.primary
                }
            }
            FocusRing {
                targetRadius: Theme.cornerSmall
                shown: volumeBar.activeFocus && Theme.keyboard
            }
            TapHandler {
                gesturePolicy: TapHandler.ReleaseWithinBounds
                onTapped: eventPoint => volumeBar.set(eventPoint.position.x)
            }
            DragHandler {
                target: null
                yAxis.enabled: false
                onCentroidChanged: if (active) volumeBar.set(centroid.position.x)
            }
            HoverHandler {
                cursorShape: Qt.PointingHandCursor
            }
        }
    }

    // The quality menu: over the trailer, growing from the quality button.
    readonly property var qualities: ["1080", "720", "480"]
    function openQualityMenu() {
        if (!qualityButton.visible)
            return
        const at = qualityButton.mapToItem(qualityMenu, 0, 0)
        qualityMenu.show(at.x, at.y)
    }
    Menu {
        id: qualityMenu
        anchors.fill: parent
        z: 10
        minWidth: 140
        //% "Trailer quality"
        name: qsTrId("game.trailer.quality_menu")
        returnFocus: qualityButton
        items: view.qualities.map(q => ({ label: q + "p", checked: q === (view.switching ? view.pickedQuality : view.shownQuality) }))
        onTriggered: index => {
            const q = view.qualities[index]
            if (q !== view.shownQuality || view.switching)
                view.chooseQuality(q)
        }
    }
}
