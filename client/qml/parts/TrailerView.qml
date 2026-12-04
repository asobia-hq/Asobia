pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// One of the About tab's trailers in the viewer (parts/MediaViewer.qml): its still as the
// poster, then the trailer itself with its sound once the daemon has enough of it (protocol
// 1.9, parts/MovieFollower.qml), and its controls: play and pause, a seek bar with the time,
// sound on or off and its volume.
//
// It asks for the trailer and makes a player only while `live` (the viewer is open, at rest
// on this trailer). Leaving it (another item, the grid, closing) stops asking and destroys the
// player: only one video ever plays, and a closed viewer holds none.
//
// Shown plainly: the frame's corners are Theme.viewerVideoCorner (0, the author's call), the
// video is fitted inside it on the scrim. The controls stand over the video, `controlsInset`
// above the frame's bottom (clear of the viewer's strip), and fade with the viewer's chrome
// (`chrome`: hidden while the trailer plays and the pointer rests, parts/MediaViewer.qml).
//
// A trailer still downloading plays from a growing file, which its player takes for a live
// stream: no length, no seeking. The length is the daemon's (protocol 1.9, `length_ms`, read
// from the trailer's playlists), so the time and the bar are right from the first frame; the
// part downloaded shows on the bar. Once the daemon has it all, the player moves over to the
// whole file where it is, without a gap (TrailerPlayer.carryOn), and it can be seeked. A trailer the user opened plays even when trailers
// do not play by themselves (`trailers.play`); with trailer downloads off (`trailers.download`)
// one that is not downloaded yet cannot come, and it says so.
//
// Quality (protocol 1.10, feature `trailer_quality`): a trailer starts in the quality of the
// setting `trailers.quality` (or the one picked in this viewer before), and a button beside the
// sound says the quality the file really has ("720p"; the daemon may give a lower one). Picking
// another (a menu of 1080p, 720p, 480p) asks the daemon for it (`game.trailer`'s `quality`)
// while the trailer goes on playing; once the new file is whole the player moves over to it
// where it was, as for a finished download. A pick that cannot be had says so and leaves the
// trailer as it was. The pick is kept by the viewer for the next trailers (`pickedQuality`).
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
    property bool muted: false
    property real volume: 1
    // The viewer's chrome: 1 shown, 0 hidden (the controls fade with it).
    property real chrome: 1
    // How far above the frame's bottom the controls stand.
    property real controlsInset: 12
    // The quality picked in this viewer ("" none: the setting's), kept by the viewer; `pick`
    // asks the viewer to keep another.
    property string pickedQuality: ""
    signal pick(string quality)

    readonly property alias follower: follower
    readonly property Item player: playerLoader.item
    readonly property alias controls: controls
    readonly property string timeText: time.text
    readonly property alias seekBar: seekBar
    readonly property alias playButton: playButton
    readonly property alias muteButton: muteButton
    readonly property alias qualityButton: qualityButton
    readonly property alias qualityMenu: qualityMenu
    readonly property alias pickFollower: pickFollower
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
    // A growing file plays: the whole one will replace it.
    readonly property bool growing: switchedUrl === "" && !useWhole && follower.url !== "" && follower.url !== follower.wholeUrl
    // Paused by the user (Space, the button); a new trailer starts playing.
    property bool userPaused: false
    // The player has moved over to the whole file (see moveToWhole).
    property bool useWhole: false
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
        if (!player)
            return
        userPaused = player.playing
        if (!player.playing && player.ended && player.seekable)
            player.seek(0)
    }
    function retry() {
        userPaused = false
        follower.start()
    }
    // The whole trailer is there while a growing file plays: the player moves over to it where
    // it is (from the start, paused, when the growing file had run out).
    function moveToWhole() {
        const whole = follower.wholeUrl
        if (useWhole || whole === "" || whole === follower.url || switchedUrl !== "")
            return
        const p = player
        if (p) {
            if (p.ended) {
                userPaused = true
                p.carryOn(0)
            } else {
                p.carryOn(p.position)
            }
        }
        useWhole = true
    }
    onItemChanged: {
        userPaused = false
        useWhole = false
        resetQuality()
    }
    onLiveChanged: {
        if (!live) {
            userPaused = false
            useWhole = false
        }
        resetQuality()
    }

    // ---- the quality
    readonly property bool qualityOn: backend.canTrailerQuality
    // What the trailer was first asked in ("" the setting's), and what the file playing was
    // asked in (that, then each pick it moved over to).
    property string startQuality: ""
    property string playingAsked: ""
    // The file of a pick the player moved over to, and the quality the daemon said it has.
    property string switchedUrl: ""
    property string switchedQuality: ""
    // The quality of what plays, as the daemon says it ("" unknown).
    readonly property string shownQuality: switchedUrl !== "" ? switchedQuality : follower.fileQuality
    // A pick is being fetched: the trailer plays on meanwhile.
    readonly property bool picking: live && qualityOn && pickedQuality !== "" && pickedQuality !== playingAsked
    readonly property bool switching: picking && !pickFollower.failed
    // A pick that could not be had, in words, for a moment ("" none).
    property string qualityProblem: ""
    function resetQuality() {
        startQuality = live && qualityOn ? pickedQuality : ""
        playingAsked = startQuality
        switchedUrl = ""
        switchedQuality = ""
        qualityProblem = ""
    }
    function chooseQuality(q) {
        qualityProblem = ""
        pick(q)
    }
    // The picked file is whole: the player moves over to it where it is.
    function moveToPick() {
        const whole = pickFollower.wholeUrl
        if (!picking || whole === "")
            return
        const p = player
        const now = p ? p.source.toString() : ""
        if (p && whole !== now) {
            if (p.ended) {
                userPaused = true
                p.carryOn(0)
            } else {
                p.carryOn(p.position)
            }
        }
        switchedUrl = whole
        switchedQuality = pickFollower.fileQuality !== "" ? pickFollower.fileQuality : pickedQuality
        playingAsked = pickedQuality
    }
    readonly property bool pickFailed: picking && pickFollower.failed
    onPickFailedChanged: {
        if (!pickFailed)
            return
        //% "I couldn't get the trailer in %1"
        qualityProblem = qsTrId("game.trailer.quality_failed").arg(pickedQuality + "p")
        problemClear.restart()
        pick(playingAsked)
    }
    Timer {
        id: problemClear
        interval: Theme.snackbarDuration
        onTriggered: view.qualityProblem = ""
    }

    Accessible.role: Accessible.Animation
    Accessible.name: item ? Format.trailerName(item.name) : ""

    MovieFollower {
        id: follower
        backend: view.backend
        gameId: view.gameId
        lang: view.lang
        movieId: view.item ? String(view.item.id) : ""
        quality: view.startQuality
        active: view.live
        onWholeUrlChanged: view.moveToWhole()
    }
    // The picked quality, fetched while the trailer plays on.
    MovieFollower {
        id: pickFollower
        backend: view.backend
        gameId: view.gameId
        lang: view.lang
        movieId: view.item ? String(view.item.id) : ""
        quality: view.picking ? view.pickedQuality : ""
        active: view.picking
        onWholeUrlChanged: view.moveToPick()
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

    Loader {
        id: playerLoader
        anchors.fill: parent
        // Only while it is the one shown and there is a file: Qt Multimedia loads with it.
        active: view.live && (view.follower.playable || view.switchedUrl !== "")
        asynchronous: true
        source: active ? Qt.resolvedUrl("TrailerPlayer.qml") : ""
        onLoaded: view.userPaused = false
        Binding {
            target: playerLoader.item
            when: playerLoader.item !== null
            property: "source"
            value: view.switchedUrl !== "" ? view.switchedUrl : (view.useWhole ? view.follower.wholeUrl : view.follower.url)
        }
        Binding {
            target: playerLoader.item
            when: playerLoader.item !== null
            property: "wanted"
            value: !view.userPaused
        }
        Binding {
            target: playerLoader.item
            when: playerLoader.item !== null
            property: "growing"
            value: view.growing
        }
        Binding {
            target: playerLoader.item
            when: playerLoader.item !== null
            property: "muted"
            value: view.muted
        }
        Binding {
            target: playerLoader.item
            when: playerLoader.item !== null
            property: "volume"
            value: view.volume
        }
        Binding {
            target: playerLoader.item
            when: playerLoader.item !== null
            property: "forceMute"
            value: view.forceMute
        }
        Binding {
            target: playerLoader.item
            when: playerLoader.item !== null
            property: "radius"
            value: view.radius
        }
    }

    // Waiting: once the wait is long enough to see.
    LoadingIndicator {
        anchors.centerIn: parent
        size: 48
        visible: view.live && view.problem === "" && !(view.player && view.player.shown) && waitGrace.passed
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

    // The controls: on a pill under the middle of the video, over it, fading with the chrome.
    Item {
        id: controls
        readonly property bool shown: view.player !== null && view.player.shown && view.problem === ""
        width: Math.min(view.width - 24, 640)
        height: 56
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: view.controlsInset
        opacity: view.chrome
        visible: shown && opacity > 0.01
        enabled: shown && opacity > 0.5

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
            onClicked: view.muted = !view.muted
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
                view.volume = Math.max(0, Math.min(1, px / width))
                view.muted = view.volume <= 0
            }
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Left || event.key === Qt.Key_Right) {
                    view.volume = Math.max(0, Math.min(1, Math.round((view.volume + (event.key === Qt.Key_Left ? -0.1 : 0.1)) * 10) / 10))
                    view.muted = view.volume <= 0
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
