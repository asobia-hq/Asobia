pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The screenshot and trailer viewer over the whole window (Main.qml; opened by the About tab's
// carousel, parts/GameShots.qml, its `mosaic` here): a dark scrim, the picture large in the middle (fitted inside, with
// room for the controls), arrows at the sides, "3 of 12" at the top, a strip of small pictures
// at the bottom with the one shown marked, and a close button. "All at once" turns it into a
// grid of every picture; a click on one shows it large, and Esc goes back to the grid. Esc
// otherwise closes, as does a click on the scrim (not on the picture). The keyboard goes back
// to the tile it opened from.
//
// Moving: the arrows (buttons and keys, Home and End), a mouse wheel notch, a sideways wheel or
// a tilted one, a touchpad swipe (sideways or up and down: one picture per swipe), a click in
// the strip, and dragging the picture sideways with the left button held: it follows the
// pointer, and a drag long or fast enough goes on to the next one, any other springs back.
// The pictures slide on a spring; with less motion they change at once. The mouse's side
// button "back" is Esc: from a picture of the grid back to the grid, else closed (the page
// under it never gets it).
//
// Trailers (protocol 1.9, parts/TrailerView.qml): one plays in its place with its sound, after
// the user opened it, with play and pause (also Space), a seek bar and the sound. It plays
// only while it is the one shown and the viewer is at rest; any other item, the grid or closing
// stops it and lets its player go. The page's own trailer stays paused meanwhile (Game.covered).
// A trailer takes the whole window but a thin margin (Theme.viewerVideoMargin): the controls,
// the arrows, the top row and the strip stand over it, and while it plays and the pointer
// rests (Theme.viewerChromeIdle) all of them fade out, the window's own buttons too
// (chromeValue, Main.qml), and the pointer hides over the video. Any move of the pointer, a
// wheel turn, a press or a key brings them back; paused, with the pointer on them, or with the
// keyboard in them they stay. Pictures keep their room beside and under the controls, and the
// chrome never hides over a picture (nothing moves there to watch).
//
// The top row (close and "All at once") is the window buttons' family (kit WindowButton, and
// Button's "window" variant): their size, their colours, their centre line (`chromeTop`), as
// far from the left edge as they stand from the right (`chromeInset`).
//
// Opening: the picture grows out of its tile into place on a spring while the scrim fades in,
// and on closing it flies back into the tile of the picture shown, when that tile is on screen
// (else it shrinks a little and fades). With less motion it appears and goes at once.
//
// Pictures: the thumbnail the mosaic already has shows at once, scaled; the full picture is
// asked for only for the picture shown and its two neighbours, and fades in over it when it
// arrives (no blank flash between). Only those three are made. Closed, nothing is kept: the
// whole stage is a Loader's, inactive.
//
// Keyboard: a dialog; Tab and Shift+Tab stay inside it (kit Modals, as ModalDialog). The grid is
// one tab stop with the arrows (Up and Down a row), Enter or Space shows the picture.
FocusScope {
    id: viewer

    required property var backend
    // What show() was given: { gameId, lang, shots: [{ kind, id, pic, w?, h?, name? }], index,
    // mosaic (the About tab's carousel, parts/GameShots.qml: its pictures, tileRect(i) and focusTile(i)) }.
    property var args: null
    // The setting `trailers.download` (Main.qml): a trailer not downloaded yet cannot come.
    property bool downloadsOn: true
    // The smoke test and the probes make no sound, ever.
    readonly property bool forceMute: backend.env("ASOBIA_SMOKE") !== ""
    // The trailers' sound, the same for every trailer (Main.qml keeps it in the settings,
    // `trailers.volume` and `trailers.muted`), and the trailer quality picked here ("" none
    // yet: the setting's).
    property bool muted: false
    property real volume: 1
    property string trailerQuality: ""
    // The user changed the sound in a trailer's controls: which of the two changed.
    signal soundPicked(bool mutedPicked, bool volumePicked)
    function pickSound(m, v) {
        const mutedPicked = m !== muted, volumePicked = v !== volume
        muted = m
        volume = v
        if (mutedPicked || volumePicked)
            soundPicked(mutedPicked, volumePicked)
    }
    // Where the window's own buttons stand (Main.qml): the top of their row, and their distance
    // from the window's right edge; the viewer's top row mirrors them on the left.
    property real chromeTop: 36
    property real chromeInset: 44
    // The chrome shown (1) or hidden (0) over a playing trailer; the window's buttons follow it.
    readonly property real chromeValue: stage ? stage.chromeValue : 1
    // The mosaic it was opened from (null once that is gone).
    readonly property Item mosaic: args && args.mosaic ? args.mosaic : null
    // Open, or opening; false while it closes and once closed.
    property bool open: false
    readonly property Item stage: loader.item
    readonly property alias loader: loader
    // At rest: fully open or fully gone.
    readonly property bool settled: !appear.running && !fade.running
    // Where the picture flies from on opening and to on closing (window coordinates), or null.
    property var landing: null
    readonly property real appearValue: appear.value
    readonly property real fadeValue: fade.value

    visible: loader.active
    enabled: open

    function show(a) {
        if (!a || !a.shots || a.shots.length === 0)
            return
        args = a
        landing = a.mosaic ? a.mosaic.tileRect(a.index) : null
        open = true
        Modals.opened(viewer)
        if (stage)
            stage.begin()
    }
    function close() {
        if (!open)
            return
        const at = stage ? stage.index : args.index
        landing = stage && stage.mode === "picture" && mosaic ? mosaic.tileRect(at) : null
        Modals.closed(viewer)
        // The keyboard goes back first: an item that turns disabled with the focus in it would
        // leave the window with none.
        if (mosaic)
            mosaic.focusTile(args.index)
        open = false
    }
    Component.onDestruction: Modals.closed(viewer)

    // The picture's flight (may swing a little past; lands on the tile without going past it).
    Spring {
        id: appear
        motion: "spatialDefault"
        epsilon: 0.002
        landOnTarget: !viewer.open
        target: viewer.open ? 1 : 0
        onTargetChanged: if (Theme.reducedMotion) snap()
    }
    // The scrim and the controls.
    Spring {
        id: fade
        motion: "effectsDefault"
        epsilon: 0.002
        target: viewer.open ? 1 : 0
        onTargetChanged: if (Theme.reducedMotion) snap()
    }

    Loader {
        id: loader
        anchors.fill: parent
        // Also while either spring is still away from 0: `open` turning false reaches this
        // binding before the springs start, and the stage (and where it flies back to) went
        // at once, so a closing picture never flew back into its item (the carousel's smoke
        // test, 04.12.2026).
        active: viewer.open || appear.running || fade.running || appear.value > 0.002 || fade.value > 0.002
        sourceComponent: stageComponent
        onLoaded: item.begin()
        // Closed: nothing of the last opening is kept.
        onActiveChanged: if (!active) {
            viewer.args = null
            viewer.landing = null
        }
    }

    // ---- the window's Tab shortcut asks these while the viewer is the topmost modal (kit Modals)
    function holds(item) {
        for (let p = item; p; p = p.parent)
            if (p === stage)
                return true
        return false
    }
    function nextFocus(from, forward) {
        // The keyboard brings the chrome back over a playing trailer (and so its controls
        // into the focus chain).
        if (viewer.stage)
            viewer.stage.wake()
        let item = from
        for (let i = 0; i < 1000 && item; i++) {
            item = item.nextItemInFocusChain(forward)
            if (item && item !== stage && holds(item) && item.activeFocusOnTab && item.visible)
                return item
            if (item === from)
                break
        }
        return null
    }

    // The stage: made while the viewer shows, nothing of it kept once it is closed.
    Component {
        id: stageComponent
        FocusScope {
            id: stage

            readonly property var shots: viewer.args ? viewer.args.shots : []
            readonly property int count: shots.length
            readonly property int movieCount: shots.filter(x => x.kind === "movie").length
            // The picture shown.
            property int index: 0
            // "picture" (one large) or "grid" (all at once).
            property string mode: "picture"
            // The picture was opened from the grid: Esc goes back there.
            property bool fromGrid: false
            // The grid was shown once (it is made then, not before).
            property bool gridMade: false
            // begin() has placed it on the item it opened on: until then no trailer starts.
            property bool begun: false
            readonly property alias pictures: pictures
            readonly property alias closeButton: closeButton
            readonly property alias allButton: allButton
            readonly property alias prevButton: prevButton
            readonly property alias nextButton: nextButton
            readonly property alias counter: counter
            readonly property alias gridSet: gridSet
            readonly property alias gridView: gridView
            readonly property alias strip: strip
            readonly property alias chrome: chrome
            readonly property real gridValue: gridShown.value

            anchors.fill: parent
            Accessible.role: Accessible.Dialog
            Accessible.name: movieCount > 0 ? qsTrId("game.media.shots_trailers") : qsTrId("game.media.shots")

            MediaPictures {
                id: pictures
                backend: viewer.backend
                gameId: viewer.args ? viewer.args.gameId : ""
                lang: viewer.args ? viewer.args.lang : "en"
            }

            // Each opening: the picture it was opened on, as large, the mosaic's thumbnails at once.
            function begin() {
                if (!viewer.args)
                    return
                index = Math.max(0, Math.min(count - 1, viewer.args.index))
                mode = "picture"
                fromGrid = false
                pos.snap()
                gridShown.snap()
                stripShift.snap()
                if (viewer.mosaic)
                    pictures.adopt(viewer.mosaic.pictures)
                forceActiveFocus(Qt.OtherFocusReason)
                begun = true
            }
            function nameOf(i) {
                const item = shots[i]
                if (item && item.kind === "movie")
                    return Format.trailerName(item.name)
                return qsTrId("game.media.shot").arg(i + 1 - movieCount).arg(count - movieCount)
            }
            // The picture of item `i`: a screenshot itself, a trailer's still ("" for none).
            function picOf(i) {
                const item = i >= 0 && i < count ? shots[i] : null
                return item ? String(item.pic !== undefined ? item.pic : item.id) : ""
            }
            // The trailer shown now (its TrailerView), or null.
            readonly property Item trailer: {
                const s = slotOf(index)
                return s && s.isMovie ? s.trailerItem : null
            }
            // The slot holding picture `i`, and the grid's tile of it (null when not made).
            function slotOf(i) {
                for (let k = 0; k < slots.count; ++k) {
                    const it = slots.itemAt(k)
                    if (it && it.at === i)
                        return it
                }
                return null
            }
            function gridTileAt(i) {
                return gridTiles.itemAt(i)
            }
            function go(i) {
                const to = Math.max(0, Math.min(count - 1, i))
                if (to === index)
                    return
                // A far jump (the strip) slides in from the next one, not across all between.
                if (Math.abs(to - index) > 1 && !Theme.reducedMotion)
                    pos.value = to - Math.sign(to - index)
                index = to
                // The arrow that leaves at an end hands the keyboard to the stage.
                if ((prevButton.activeFocus && to === 0) || (nextButton.activeFocus && to === count - 1))
                    stage.forceActiveFocus(Qt.OtherFocusReason)
            }
            function showGrid() {
                gridMade = true
                mode = "grid"
                fromGrid = false
                gridSet.focusIndex = index
                gridFocus.restart()
            }
            // The grid takes the keyboard once it is laid out (a tick after it is shown).
            Timer {
                id: gridFocus
                interval: 0
                onTriggered: {
                    if (stage.mode !== "grid")
                        return
                    gridSet.forceActiveFocus(Qt.OtherFocusReason)
                    gridSet.reveal(gridSet.focusIndex)
                }
            }
            // One picture large; `back` when it came from the grid (Esc returns there).
            function showPicture(i, back) {
                // The keyboard leaves the grid before it stops taking it.
                stage.forceActiveFocus(Qt.OtherFocusReason)
                index = Math.max(0, Math.min(count - 1, i))
                pos.snap()
                stripShift.snap()
                mode = "picture"
                fromGrid = back
                stage.forceActiveFocus(Qt.OtherFocusReason)
            }
            // Esc (and the mouse's back button): from a picture opened in the grid back to the
            // grid, otherwise closed.
            function back() {
                if (mode === "picture" && fromGrid) {
                    showGrid()
                    return
                }
                viewer.close()
            }
            // A point on the scrim, clear of the picture and the controls (the smoke test clicks it).
            function scrimPoint() {
                return Qt.point(width / 2, area.y + area.height + 10)
            }

            // ---- the chrome over a playing trailer: it hides while the pointer rests
            //
            // `awake` goes false once nothing moved for Theme.viewerChromeIdle; the chrome hides
            // then unless something keeps it (`chromeKept`). Moves are compared with the last
            // place: the scene changing under a resting pointer sends it hover events at the same
            // place, which must not count.
            property bool awake: true
            property point lastPointer: Qt.point(-1, -1)
            readonly property bool chromeHovered: closeButton.hovered || allButton.hovered || prevButton.hovered
                                                  || nextButton.hovered || stripHover.hovered
                                                  || (trailer !== null && trailer.controlsHovered)
            readonly property bool chromeFocused: closeButton.activeFocus || allButton.activeFocus || prevButton.activeFocus
                                                  || nextButton.activeFocus || (trailer !== null && trailer.controlsFocused)
            readonly property bool chromeKept: trailer === null || !trailer.playing || mode !== "picture" || dragging
                                               || !viewer.settled || chromeHovered || (Theme.keyboard && chromeFocused)
            readonly property bool chromeHidden: !awake && !chromeKept
            readonly property real chromeValue: chromeIn.value
            // How far the chrome has slid as it hides (px): the top row up, the strip and the
            // trailer's bar down. None with less motion (it only fades, and quickly).
            readonly property real chromeSlide: Theme.reducedMotion ? 0 : (1 - Math.max(0, Math.min(1, chromeIn.value))) * Theme.viewerChromeSlide
            // The pointer rests on the trailer shown (it hides there with the chrome).
            readonly property bool pointerOnVideo: {
                const b = fitOf(index), p = lastPointer
                return trailer !== null && p.x >= b.x && p.x < b.x + b.width && p.y >= b.y && p.y < b.y + b.height
            }
            function wake() {
                awake = true
                idle.restart()
            }
            function pointerMoved(x, y) {
                if (Math.abs(x - lastPointer.x) + Math.abs(y - lastPointer.y) < 2)
                    return
                lastPointer = Qt.point(x, y)
                wake()
            }
            // Something stops keeping the chrome (the trailer plays, the pointer left a control):
            // the rest is counted from then.
            onChromeKeptChanged: if (!chromeKept) wake()
            Timer {
                id: idle
                interval: Theme.viewerChromeIdle
                onTriggered: stage.awake = false
            }
            // It goes calmly (the page's content rise) and comes back quicker (the slow effects
            // spring: a move of the pointer is answered at once); with less motion a short fade.
            Spring {
                id: chromeIn
                motion: Theme.reducedMotion ? "effectsDefault" : (stage.chromeHidden ? "contentRise" : "effectsSlow")
                epsilon: 0.005
                target: stage.chromeHidden ? 0 : 1
            }

            // ---- moving between pictures
            Spring {
                id: pos
                motion: "spatialDefault"
                epsilon: 0.002
                target: stage.index
                onTargetChanged: if (Theme.reducedMotion) snap()
            }
            // Where the pictures stand, in items: the spring's place less a drag under way.
            readonly property real shownPos: pos.value - dragX / Math.max(1, width)
            // A drag of the picture with the left button: it follows the pointer (`dragX`, px),
            // and when it is let go, the spring takes over from there.
            property real dragX: 0
            property bool dragging: false
            // The last drags, for the smoke test: how far and whether it went on.
            property int drags: 0
            function dragMove(tx) {
                if (mode !== "picture")
                    return
                dragging = true
                const beyond = (index === 0 && tx > 0) || (index === count - 1 && tx < 0)
                dragX = beyond ? tx * Theme.viewerEdgeResist : tx
            }
            function dragEnd(tx, vx) {
                if (!dragging)
                    return
                const w = Math.max(1, width)
                // The spring goes on from where the picture is, as fast as the pointer went.
                pos.value = shownPos
                pos.velocity = -vx / w
                dragX = 0
                dragging = false
                drags += 1
                const far = Math.abs(tx) > w * Theme.viewerDragCommit
                const fast = Math.abs(vx) > Theme.viewerDragFling && Math.sign(vx) === Math.sign(tx) && Math.abs(tx) > 8
                let to = index
                if (far || fast)
                    to = Math.max(0, Math.min(count - 1, index + (tx < 0 ? 1 : -1)))
                if (to !== index)
                    go(to)
                if (Theme.reducedMotion)
                    pos.snap()
                else
                    pos.kick()
            }
            // A touchpad swipe: its travel adds up to one step, then it waits for the swipe to end.
            property real swipe: 0
            property bool swipeLocked: false
            Timer {
                id: swipeRest
                interval: Theme.viewerSwipeRest
                onTriggered: {
                    stage.swipe = 0
                    stage.swipeLocked = false
                }
            }
            function wheel(e) {
                wake()
                if (mode !== "picture")
                    return
                const pixels = e.pixelDelta.x !== 0 || e.pixelDelta.y !== 0
                // A mouse notch: one picture each, down for the next.
                if (!pixels && e.angleDelta.x === 0 && Math.abs(e.angleDelta.y) >= 120) {
                    go(index + (e.angleDelta.y < 0 ? 1 : -1))
                    return
                }
                swipeRest.restart()
                if (swipeLocked)
                    return
                const dx = pixels ? e.pixelDelta.x : e.angleDelta.x
                const dy = pixels ? e.pixelDelta.y : e.angleDelta.y
                swipe -= Math.abs(dx) >= Math.abs(dy) ? dx : dy
                if (Math.abs(swipe) >= (pixels ? 80 : 120)) {
                    go(index + (swipe > 0 ? 1 : -1))
                    swipe = 0
                    swipeLocked = true
                }
            }

            // Esc: the stage's own when it holds the keyboard; from a control or the grid it comes
            // as the window's shortcut, which asks back() too (Main.qml).
            Keys.onShortcutOverride: event => event.accepted = viewer.open && event.key === Qt.Key_Escape
            Keys.onEscapePressed: event => {
                stage.back()
                event.accepted = true
            }
            Keys.onPressed: event => {
                wake()
                if (mode !== "picture")
                    return
                switch (event.key) {
                case Qt.Key_Left: go(index - 1); break
                case Qt.Key_Right: go(index + 1); break
                case Qt.Key_Home: go(0); break
                case Qt.Key_End: go(count - 1); break
                // A trailer: play and pause.
                case Qt.Key_Space:
                    if (!trailer)
                        return
                    trailer.toggle()
                    break
                default: return
                }
                event.accepted = true
            }

            // ---- layout
            readonly property real side: width >= 1100 ? 96 : 80
            // Below the top row (its buttons are 40 high).
            readonly property real areaTop: viewer.chromeTop + 40 + Theme.space150
            readonly property real stripH: Math.round(Theme.viewerThumbWidth * 9 / 16)
            readonly property real areaBottom: stripH + 56
            // Where a picture may stand: clear of the arrows, the top row and the strip.
            readonly property rect area: Qt.rect(side, areaTop, Math.max(1, width - 2 * side), Math.max(1, height - areaTop - areaBottom))
            // Where a trailer may stand: the whole stage but a thin margin (its chrome hides).
            readonly property rect videoArea: Qt.rect(Theme.viewerVideoMargin, Theme.viewerVideoMargin,
                                                      Math.max(1, width - 2 * Theme.viewerVideoMargin),
                                                      Math.max(1, height - 2 * Theme.viewerVideoMargin))
            // The lowest a trailer's controls may come: over the strip (its place, also while it is
            // hidden), or the margin.
            // The strip's place at rest (it slides down a little as the chrome hides; the
            // trailer's bar slides with it, not twice).
            readonly property real stripRestY: height - 28 - stripH - 4
            readonly property real controlsBottom: mode === "picture" && count > 1 ? stripRestY - Theme.space150 : height - Theme.space300
            // Item `i` fitted inside its area, whole pixels.
            function fitOf(i) {
                const s = i >= 0 && i < count ? shots[i] : null
                const aspect = s && s.w > 0 && s.h > 0 ? s.w / s.h : 16 / 9
                const a = s && s.kind === "movie" ? videoArea : area
                let w = a.width, h = w / aspect
                if (h > a.height) {
                    h = a.height
                    w = h * aspect
                }
                const x = Math.round(a.x + (a.width - w) / 2), y = Math.round(a.y + (a.height - h) / 2)
                return Qt.rect(x, y, Math.round(w), Math.round(h))
            }

            // ---- the scrim: takes every press, wheel turn and hover from what lies under it
            // The mouse's back button is Esc, wherever it is pressed in the viewer (no control
            // takes that button, so it comes here).
            TapHandler {
                acceptedButtons: Qt.BackButton
                gesturePolicy: TapHandler.WithinBounds
                onTapped: stage.back()
            }
            MouseArea {
                anchors.fill: parent
                hoverEnabled: true
                acceptedButtons: Qt.NoButton
                // The pointer hides over a playing trailer while its chrome is hidden.
                cursorShape: stage.chromeHidden && stage.pointerOnVideo ? Qt.BlankCursor : Qt.ArrowCursor
                onPositionChanged: mouse => stage.pointerMoved(mouse.x, mouse.y)
                onWheel: wheel => {
                    wheel.accepted = true
                    stage.wheel(wheel)
                }
                Rectangle {
                    anchors.fill: parent
                    color: Theme.alpha(Theme.scrim, Theme.viewerScrim * Math.max(0, Math.min(1, fade.value)))
                }
            }
            // Under the pictures and the controls, over the scrim: a press on the picture or the
            // scrim lands here (the pictures take none themselves, the controls take theirs).
            // A drag with the left button pages; a click on the scrim closes, one on the picture
            // shown stays on it. A MouseArea and not a DragHandler: a DragHandler here took
            // the presses meant for the controls over it (the smoke test, 04.12.2026).
            MouseArea {
                id: dragLayer
                anchors.fill: parent
                acceptedButtons: Qt.LeftButton | Qt.RightButton | Qt.MiddleButton
                // Where the left press began, and the pointer's last two places in time (for
                // how fast it went when it is let go).
                property real startX: 0
                property real lastX: 0
                property real lastT: 0
                property real speed: 0
                property bool moved: false
                onPressed: mouse => {
                    stage.wake()
                    startX = mouse.x
                    lastX = mouse.x
                    lastT = Date.now()
                    speed = 0
                    moved = false
                }
                onPositionChanged: mouse => {
                    if (!(mouse.buttons & Qt.LeftButton) || stage.mode !== "picture")
                        return
                    const tx = mouse.x - startX
                    if (!moved && Math.abs(tx) < Qt.styleHints.startDragDistance)
                        return
                    moved = true
                    const now = Date.now()
                    if (now > lastT)
                        speed = (mouse.x - lastX) * 1000 / (now - lastT)
                    lastX = mouse.x
                    lastT = now
                    stage.dragMove(tx)
                }
                onReleased: mouse => {
                    if (moved) {
                        // A pointer that rested before it was let go has no speed left.
                        const still = Date.now() - lastT > 100
                        stage.dragEnd(mouse.x - startX, still ? 0 : speed)
                    }
                }
                onCanceled: {
                    if (moved)
                        stage.dragEnd(0, 0)
                }
                onClicked: mouse => {
                    if (moved)
                        return
                    const box = stage.fitOf(stage.index)
                    const onPicture = stage.mode === "picture" && mouse.x >= box.x && mouse.x < box.x + box.width
                                      && mouse.y >= box.y && mouse.y < box.y + box.height
                    if (!onPicture)
                        viewer.close()
                }
            }

            // ---- one picture large: three slots (the picture shown and its neighbours), each
            // holding the picture whose number leaves its slot number when divided by 3, so a
            // step keeps two of them as they are.
            Spring {
                id: gridShown
                motion: "effectsDefault"
                epsilon: 0.002
                target: stage.mode === "grid" ? 1 : 0
                onTargetChanged: if (Theme.reducedMotion) snap()
            }
            Item {
                id: pictureLayer
                anchors.fill: parent
                opacity: 1 - gridShown.value
                visible: opacity > 0.01

                Repeater {
                    id: slots
                    model: 3
                    delegate: Item {
                        id: slot
                        required property int index
                        readonly property int at: stage.index - 1 + ((index - stage.index + 1) % 3 + 3) % 3
                        readonly property var shot: at >= 0 && at < stage.count ? stage.shots[at] : null
                        readonly property bool isMovie: shot !== null && shot.kind === "movie"
                        // The picture it shows: a screenshot, or a trailer's still (its poster).
                        readonly property string shotId: shot ? stage.picOf(at) : ""
                        readonly property bool current: at === stage.index
                        readonly property Item trailerItem: trailerLoader.item
                        readonly property rect box: stage.fitOf(at)
                        readonly property string thumbPath: shot ? pictures.path(shotId, "thumb") : ""
                        readonly property string fullPath: shot && !isMovie ? pictures.path(shotId, "full") : ""
                        readonly property string fullState: shot && !isMovie ? pictures.state(shotId, "full") : ""
                        readonly property string thumbState: shot && shotId !== "" ? pictures.state(shotId, "thumb") : ""
                        readonly property bool fullShown: full.status === Image.Ready && fullIn.value > 0.99
                        readonly property bool thumbShown: thumb.status === Image.Ready
                        readonly property bool failed: !isMovie && fullState === "failed" && thumbState !== "ready"
                        readonly property alias frame: frame
                        // At rest: the trailer's corners are the token's, a picture's cornerLarge.
                        readonly property real restRadius: isMovie ? Theme.viewerVideoCorner : Theme.cornerLarge

                        width: stage.width
                        height: stage.height
                        x: Math.round((at - stage.shownPos) * stage.width)
                        visible: shot !== null && Math.abs(at - stage.shownPos) < 1

                        // Worked out afresh here: when the slot takes another item, its bindings
                        // (the kind, the picture) change one after another, in no set order.
                        function ask() {
                            const item = slot.at >= 0 && slot.at < stage.count ? stage.shots[slot.at] : null
                            const id = stage.picOf(slot.at)
                            if (!item || id === "")
                                return
                            pictures.want(id, "thumb", true)
                            if (item.kind !== "movie")
                                pictures.want(id, "full", slot.at === stage.index)
                        }
                        onShotIdChanged: ask()
                        onAtChanged: ask()
                        onCurrentChanged: ask()
                        Component.onCompleted: ask()

                        // Opening and closing: the picture shown flies between its tile and its place.
                        readonly property var from: {
                            const l = viewer.landing
                            if (!current || !l || !viewer.visible)
                                return null
                            const p = stage.mapFromItem(null, l.x, l.y)
                            return { x: p.x, y: p.y, w: l.w, h: l.h, radius: l.radius }
                        }
                        readonly property real k: current ? viewer.appearValue : 1
                        // The scale it starts from: covering the tile, or a little smaller than its place.
                        readonly property real s0: from ? Math.max(from.w / Math.max(1, box.width), from.h / Math.max(1, box.height))
                                                        : Theme.dialogEnterScale
                        readonly property real s: s0 + (1 - s0) * k

                        Item {
                            id: frame
                            x: slot.box.x
                            y: slot.box.y
                            width: slot.box.width
                            height: slot.box.height
                            scale: slot.s
                            opacity: slot.from || !slot.current ? 1 : Math.max(0, Math.min(1, viewer.fadeValue))
                            transform: Translate {
                                x: slot.from ? (slot.from.x + slot.from.w / 2 - (slot.box.x + slot.box.width / 2)) * (1 - slot.k) : 0
                                y: slot.from ? (slot.from.y + slot.from.h / 2 - (slot.box.y + slot.box.height / 2)) * (1 - slot.k) : 0
                            }
                            Accessible.role: Accessible.Graphic
                            Accessible.name: slot.current ? stage.nameOf(slot.at) : ""
                            // The corner on screen: the tile's while it flies, the viewer's at rest.
                            readonly property real radius: {
                                const r = slot.from ? slot.from.radius + (slot.restRadius - slot.from.radius) * Math.min(1, slot.k)
                                                    : slot.restRadius
                                return Math.max(0, r / Math.max(0.05, slot.s))
                            }

                            // Presses go through to the drag layer under it (a drag pages, a
                            // click on the picture stays on it); a trailer's controls take theirs.
                            Surface {
                                anchors.fill: parent
                                role: "surfaceContainerHigh"
                                radius: frame.radius
                                visible: !slot.isMovie && !slot.thumbShown && !slot.fullShown
                            }
                            RoundedImage {
                                id: thumb
                                anchors.fill: parent
                                radius: frame.radius
                                fade: false
                                source: slot.isMovie ? "" : slot.thumbPath
                                visible: !slot.fullShown && status === Image.Ready
                            }
                            // A trailer: its still, then the trailer with its sound and controls.
                            Loader {
                                id: trailerLoader
                                anchors.fill: parent
                                active: slot.isMovie
                                sourceComponent: TrailerView {
                                    backend: viewer.backend
                                    gameId: viewer.args ? viewer.args.gameId : ""
                                    lang: viewer.args ? viewer.args.lang : "en"
                                    item: slot.shot
                                    live: slot.current && stage.begun && viewer.open && viewer.settled && stage.mode === "picture"
                                    radius: frame.radius
                                    stillPath: slot.thumbPath
                                    downloadsOn: viewer.downloadsOn
                                    forceMute: viewer.forceMute
                                    muted: viewer.muted
                                    volume: viewer.volume
                                    chrome: slot.current ? stage.chromeValue : 1
                                    chromeSlide: slot.current ? stage.chromeSlide : 0
                                    chromeHidden: slot.current && stage.chromeHidden
                                    controlsInset: Math.max(12, slot.box.y + slot.box.height - stage.controlsBottom)
                                    onSoundPicked: (m, v) => viewer.pickSound(m, v)
                                    pickedQuality: viewer.trailerQuality
                                    onPick: quality => viewer.trailerQuality = quality
                                }
                            }
                            RoundedImage {
                                id: full
                                anchors.fill: parent
                                radius: frame.radius
                                fade: false
                                opacity: fullIn.value
                                visible: opacity > 0.001
                                source: slot.fullPath
                                // About its size on screen, in steps (a resize does not decode it on
                                // every frame), never more than the picture has.
                                decodeWidth: {
                                    const want = Math.ceil(slot.box.width * Screen.devicePixelRatio / 256) * 256
                                    return slot.shot && slot.shot.w > 0 ? Math.min(slot.shot.w, want) : want
                                }
                                Spring {
                                    id: fullIn
                                    motion: "effectsSlow"
                                    epsilon: 0.002
                                    target: full.status === Image.Ready ? 1 : 0
                                    onTargetChanged: if (Theme.reducedMotion || !slot.thumbShown) snap()
                                }
                            }
                            // Neither picture yet: a loading indicator once the wait is long enough to see.
                            LoadingIndicator {
                                anchors.centerIn: parent
                                size: 48
                                visible: slot.current && !slot.isMovie && !slot.thumbShown && !slot.fullShown && !slot.failed && loadingGrace.passed
                                running: visible
                                label: ""
                                Timer {
                                    id: loadingGrace
                                    property bool passed: false
                                    interval: Theme.loadingGrace
                                    running: slot.current && !slot.thumbShown && !slot.fullShown
                                    onRunningChanged: if (running) passed = false
                                    onTriggered: passed = true
                                }
                            }
                            // It could not be had: said in words, with Try again.
                            Column {
                                anchors.centerIn: parent
                                width: Math.min(parent.width - 32, 360)
                                spacing: 12
                                visible: slot.failed
                                Icon {
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    name: "hide_image"
                                    size: Theme.iconExtraLarge
                                    color: Theme.contentSurfaceVariant
                                }
                                M3Text {
                                    width: parent.width
                                    horizontalAlignment: Text.AlignHCenter
                                    role: "bodyLarge"
                                    wrapMode: Text.Wrap
                                    //% "I couldn't load this picture"
                                    text: qsTrId("game.viewer.failed")
                                    Accessible.role: Accessible.StaticText
                                    Accessible.name: text
                                }
                            }
                            // The full picture failed (with or without the thumbnail): ask again.
                            Button {
                                anchors.horizontalCenter: parent.horizontalCenter
                                anchors.bottom: parent.bottom
                                anchors.bottomMargin: 16
                                visible: slot.current && !slot.isMovie && slot.fullState === "failed"
                                variant: "tonal"
                                icon: "history"
                                label: qsTrId("game.tab.retry")
                                onClicked: {
                                    pictures.retry(slot.shotId, "thumb")
                                    pictures.retry(slot.shotId, "full")
                                }
                            }
                        }
                    }
                }
            }

            // ---- all at once: a grid of every picture, scrolling when it is taller than the room
            Flickable {
                id: gridView
                readonly property real gap: 12
                // The widest the grid may be, and the most columns that fit there.
                readonly property real span: Math.min(stage.width - 2 * 64, 1400)
                readonly property int most: Math.max(2, Math.min(6, Math.round(span / (Theme.viewerGridCell + gap))))
                // Rows as even as they go: 6 pictures are 3 + 3, not 5 + 1.
                readonly property int cols: stage.count > 0
                    ? Math.min(most, Math.ceil(stage.count / Math.ceil(stage.count / most))) : most
                readonly property real cellW: Math.floor((span - (most - 1) * gap) / most)
                readonly property real cellH: Math.round(cellW * 9 / 16)
                readonly property real room: cols * cellW + (cols - 1) * gap
                // The height there is for it; a grid shorter than that sits in its middle.
                readonly property real roomH: Math.max(1, stage.height - stage.areaTop - 24)
                x: Math.round((stage.width - room) / 2)
                y: stage.areaTop + Math.max(0, Math.round((roomH - contentHeight) / 2))
                width: room
                height: Math.min(roomH, contentHeight)
                contentWidth: width
                contentHeight: Math.ceil(stage.count / cols) * (cellH + gap) - gap + 16
                clip: true
                interactive: contentHeight > height + 0.5
                boundsBehavior: Flickable.StopAtBounds
                flickDeceleration: 2600
                opacity: gridShown.value * Math.max(0, Math.min(1, fade.value))
                visible: opacity > 0.01
                enabled: stage.mode === "grid"

                Item {
                    id: gridSet
                    y: 8
                    width: gridView.width
                    height: gridView.contentHeight - 16
                    activeFocusOnTab: stage.mode === "grid"
                    property int focusIndex: 0
                    Accessible.role: Accessible.List
                    Accessible.name: qsTrId("game.media.shots")
                                     + (activeFocus ? ": " + stage.nameOf(focusIndex) : "")
                    // Scrolls the grid the least that shows tile `i`.
                    function reveal(i) {
                        const row = Math.floor(i / gridView.cols)
                        const top = 8 + row * (gridView.cellH + gridView.gap)
                        const most = Math.max(0, gridView.contentHeight - gridView.height)
                        if (top - 8 < gridView.contentY)
                            gridView.contentY = Math.max(0, top - 8)
                        else if (top + gridView.cellH + 8 > gridView.contentY + gridView.height)
                            gridView.contentY = Math.min(most, top + gridView.cellH + 8 - gridView.height)
                    }
                    Keys.onPressed: event => {
                        let to = focusIndex
                        switch (event.key) {
                        case Qt.Key_Left: to -= 1; break
                        case Qt.Key_Right: to += 1; break
                        case Qt.Key_Up: to -= gridView.cols; break
                        case Qt.Key_Down: to += gridView.cols; break
                        case Qt.Key_Home: to = 0; break
                        case Qt.Key_End: to = stage.count - 1; break
                        case Qt.Key_Return:
                        case Qt.Key_Enter:
                        case Qt.Key_Space: {
                            const t = gridTiles.itemAt(focusIndex)
                            if (t)
                                t.act()
                            event.accepted = true
                            return
                        }
                        default:
                            return
                        }
                        Theme.keyboard = true
                        if (to >= 0 && to < stage.count) {
                            focusIndex = to
                            reveal(to)
                        }
                        event.accepted = true
                    }

                    Repeater {
                        id: gridTiles
                        model: stage.gridMade ? stage.count : 0
                        delegate: ShotTile {
                            id: cell
                            required property int index
                            x: (index % gridView.cols) * (gridView.cellW + gridView.gap)
                            y: Math.floor(index / gridView.cols) * (gridView.cellH + gridView.gap)
                            width: gridView.cellW
                            height: gridView.cellH
                            pictures: stage.pictures
                            shot: stage.shots[index] || null
                            backend: viewer.backend
                            gameId: viewer.args ? viewer.args.gameId : ""
                            lang: viewer.args ? viewer.args.lang : "en"
                            radius: Theme.cornerLarge
                            // Asked for once it is near the part of the grid in view.
                            wanted: stage.mode === "grid" && gridSet.y + y + height > gridView.contentY - height
                                    && gridSet.y + y < gridView.contentY + gridView.height + height
                            decodeWidth: Math.min(1920, Math.ceil(width * Screen.devicePixelRatio / 128) * 128)
                            focused: gridSet.activeFocus && gridSet.focusIndex === index
                            name: stage.nameOf(index)
                            onActivated: {
                                gridSet.focusIndex = index
                                stage.showPicture(index, true)
                            }
                        }
                    }
                }
            }

            // ---- the controls: back and "All at once" at the top left, the window's own buttons'
            // family and line (those stand at the top right), the count in the middle, the arrows
            // at the sides, the strip at the bottom. Over a playing trailer they fade out while
            // the pointer rests (see `chromeHidden`).
            Item {
                id: chrome
                anchors.fill: parent
                opacity: Math.max(0, Math.min(1, fade.value)) * stage.chromeValue
                // Shown again at once when woken (the keyboard can reach it on the first frame);
                // hiding, it takes no input.
                visible: fade.value > 0.01 && (stage.chromeValue > 0.01 || !stage.chromeHidden)
                enabled: !stage.chromeHidden

                WindowButton {
                    id: closeButton
                    x: viewer.chromeInset
                    y: viewer.chromeTop - stage.chromeSlide
                    // Back to the game page (the author, 05.12.2026): it leaves the viewer, not
                    // the window, so an arrow rather than the window's cross.
                    kind: "back"
                    //% "Back to the game"
                    tip: qsTrId("game.viewer.back")
                    onClicked: viewer.close()
                }
                Button {
                    id: allButton
                    // As the window's buttons stand apart (WindowControls).
                    x: closeButton.x + closeButton.width + Theme.space100
                    y: closeButton.y + (closeButton.height - height) / 2
                    variant: stage.mode === "grid" ? "filled" : "window"
                    icon: "grid_view"
                    //% "All at once"
                    label: qsTrId("game.viewer.all")
                    onClicked: stage.mode === "grid" ? stage.showPicture(stage.index, false) : stage.showGrid()
                }
                M3Text {
                    id: counter
                    anchors.horizontalCenter: parent.horizontalCenter
                    y: closeButton.y + (closeButton.height - height) / 2
                    role: "titleMedium"
                    // On the dark scrim in either theme.
                    color: Theme.darkContentSurface
                    text: stage.mode === "grid"
                          ? (stage.movieCount > 0
                             //% "%n trailer(s)"
                             ? qsTrId("game.viewer.count_trailers", stage.movieCount) + " · " : "")
                            //% "%n screenshot(s)"
                            + qsTrId("game.viewer.count", stage.count - stage.movieCount)
                          //% "%1 of %2"
                          : qsTrId("game.viewer.counter").arg(stage.index + 1).arg(stage.count)
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }

                IconButton {
                    id: prevButton
                    x: viewer.chromeInset
                    y: Math.round(stage.area.y + stage.area.height / 2 - height / 2)
                    size: 56
                    variant: "tonal"
                    icon: "chevron_left"
                    //% "Previous"
                    tip: qsTrId("game.viewer.previous")
                    visible: stage.mode === "picture" && stage.index > 0
                    onClicked: stage.go(stage.index - 1)
                }
                IconButton {
                    id: nextButton
                    x: stage.width - viewer.chromeInset - width
                    y: prevButton.y
                    size: 56
                    variant: "tonal"
                    icon: "chevron_right"
                    //% "Next"
                    tip: qsTrId("game.viewer.next")
                    visible: stage.mode === "picture" && stage.index < stage.count - 1
                    onClicked: stage.go(stage.index + 1)
                }

                // The strip of small pictures, the one shown marked; centred, and when it is wider
                // than the room, it keeps the one shown in the middle.
                Item {
                    id: strip
                    readonly property real thumbW: Theme.viewerThumbWidth
                    readonly property real pitch: thumbW + Theme.viewerThumbGap
                    readonly property real pad: 4
                    readonly property real fullW: stage.count * pitch - Theme.viewerThumbGap
                    readonly property real room: stage.width - 2 * stage.side
                    readonly property bool overflows: fullW > room
                    readonly property real shift: overflows ? Math.max(room - fullW, Math.min(0, room / 2 - (stage.index * pitch + thumbW / 2)))
                                                            : 0
                    width: Math.min(fullW, room) + 2 * pad
                    height: stage.stripH + 2 * pad
                    x: Math.round((stage.width - width) / 2)
                    y: stage.stripRestY + stage.chromeSlide
                    clip: overflows
                    visible: stage.mode === "picture" && stage.count > 1
                    function itemAt(i) {
                        return stripTiles.itemAt(i)
                    }
                    HoverHandler {
                        id: stripHover
                    }
                    Spring {
                        id: stripShift
                        motion: "spatialDefault"
                        dampingRatio: 1
                        epsilon: 0.5
                        target: strip.shift
                        onTargetChanged: if (Theme.reducedMotion) snap()
                    }
                    Repeater {
                        id: stripTiles
                        model: stage.count
                        delegate: Item {
                            id: small
                            required property int index
                            readonly property var shot: stage.shots[index] || null
                            readonly property string shotId: stage.picOf(index)
                            readonly property bool current: index === stage.index
                            readonly property bool inView: x + width > -strip.pitch && x < strip.width + strip.pitch
                            x: strip.pad + Math.round(index * strip.pitch + stripShift.value)
                            y: strip.pad
                            width: strip.thumbW
                            height: stage.stripH
                            opacity: dim.value
                            onInViewChanged: if (inView && shotId !== "") pictures.want(shotId, "thumb", false)
                            Component.onCompleted: if (inView && shotId !== "") pictures.want(shotId, "thumb", false)
                            Spring {
                                id: dim
                                motion: "effectsDefault"
                                epsilon: 0.005
                                target: small.current ? 1 : (smallHover.hovered ? 0.85 : Theme.viewerThumbDim)
                            }
                            Surface {
                                anchors.fill: parent
                                role: "surfaceContainerHigh"
                                radius: Theme.cornerSmall
                                visible: smallPicture.status !== Image.Ready
                            }
                            RoundedImage {
                                id: smallPicture
                                anchors.fill: parent
                                radius: Theme.cornerSmall
                                source: small.inView && small.shotId !== "" ? pictures.path(small.shotId, "thumb") : ""
                                decodeWidth: Math.ceil(strip.thumbW * Screen.devicePixelRatio / 64) * 64
                            }
                            // A trailer: a small play mark.
                            Icon {
                                anchors.centerIn: parent
                                visible: small.shot !== null && small.shot.kind === "movie"
                                name: "play_arrow"
                                filled: true
                                size: Theme.iconSmall
                                color: Theme.darkContentSurface
                            }
                            // The one shown: a ring in the light primary (the dark scheme's on the
                            // scrim in either theme).
                            Rectangle {
                                x: -3
                                y: -3
                                width: parent.width + 6
                                height: parent.height + 6
                                radius: Theme.cornerSmall + 3
                                color: "transparent"
                                border.width: 2
                                border.color: Theme.dark ? Theme.primary : Theme.inversePrimary
                                visible: small.current
                            }
                            HoverHandler {
                                id: smallHover
                                cursorShape: Qt.PointingHandCursor
                            }
                            TapHandler {
                                gesturePolicy: TapHandler.ReleaseWithinBounds
                                onTapped: stage.go(small.index)
                            }
                        }
                    }
                }
            }
        }
    }
}
