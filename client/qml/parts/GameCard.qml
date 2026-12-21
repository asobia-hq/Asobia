pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Effects
import Asobia.Kit
import Asobia.App

// One game in the library grid: cover + title + one supporting fact. (From the prototype.)
//
// Hover (or keyboard focus) makes a tonal container grow out from behind the cover on a
// spatial spring, the cover's corners spring from large to Theme.cornerCardActive with a
// little wobble, and a quick-play button pops in as a circle that morphs into a nine-sided
// cookie under the pointer. The whole window re-tints to the game's dynamic scheme (the
// shell decides when). A card lit for a moment plays its trailer over the cover. The hit area
// never moves, so the growing card cannot run away from the cursor. When the grid reflows
// (search, chips) the card glides to its new cell on springs.
Item {
    id: card

    required property int index
    required property string gameId
    required property string name
    required property string cover
    required property bool installed
    required property string installBlock
    // True while the user keeps the game out of the library (the card's menu hid it; the
    // "Show hidden" filter brings it back).
    required property bool hidden
    // What the daemon does with the game: "idle", "launching", "running", "exiting".
    required property string playState
    required property real playtime
    required property real lastPlayed
    required property string protection
    required property string provider
    required property string providerName
    // The trailer's URL, "" for none (the backend keeps only locations the window may play).
    required property string trailer
    // The program's icon of a game added by hand (a `file:` URL, "" for none).
    required property string icon

    property var shell
    property real cardWidth: 180
    readonly property real coverHeight: Math.round(cardWidth * 1.5)
    readonly property real cardHeight: coverHeight + Theme.cardTextHeight
    // The cover image's own layout width (the widest card) and decode width: the screen's
    // pixels (a drawn card is asked for in the window's, Qt multiplies them: RoundedImage.qml).
    // The game page's flying cover asks for the same width, so it starts from the pixmap cache.
    readonly property real coverBaseWidth: 220
    readonly property int coverDecodeWidth: cover.startsWith("file:") ? Math.ceil(coverBaseWidth * Screen.devicePixelRatio)
                                                                      : coverBaseWidth
    readonly property alias coverItem: coverSlot
    readonly property alias body: body
    readonly property alias containerItem: container
    readonly property Item titleItem: titleMarquee.label
    readonly property alias titleMarquee: titleMarquee
    readonly property alias quickItem: quick
    readonly property alias factItem: factText
    // The quick button's tooltip for what it does now.
    readonly property string quickTip: quickMode === "none" ? ""
                                     : quickMode === "pause" ? qsTrId("downloads.pause")
                                     : quickMode === "resume" ? qsTrId("downloads.resume")
                                     : quickMode === "retry" ? shell.failActionLabel(lastJob)
                                     : Format.playLabel(playState, installed)
    // The size on screen over the laid-out size (1 at rest), and the cover art (the store's
    // picture, or the card drawn for a game without one: src/card_art/).
    readonly property real shownScale: resize.value * fluidScale
    readonly property Item coverArt: coverLoader.item
    readonly property alias previewItem: preview
    // Made only while the card has a job to show (a library of hundreds of cards carries no
    // shade, line or ring it does not show): null otherwise.
    readonly property Item jobLine: jobAreaParts.item ? jobAreaParts.item.line : null
    readonly property Item jobRing: jobRingLoader.item
    readonly property alias quickHitItem: quickHit

    // ---- trailer preview: once the card has been lit for Theme.trailerDelay (skimming the
    // grid starts nothing), until it goes dark. Off in the Feather mode and with reduced
    // motion (VideoSurface). Only lit cards play, so at most the card under the pointer and
    // the keyboard's current card do, never the grid.
    property bool previewing: false
    Timer {
        id: previewDelay
        interval: Theme.trailerDelay
        running: card.active && card.trailer !== "" && Theme.videoAllowed && !Theme.videoSuspended && !card.previewing
        onTriggered: card.previewing = true
    }

    // The card itself holds the focus (the grid passes it to its current card), not a control
    // in the grid's header: with the focus on the Filters or sort buttons no card lights up.
    readonly property bool keyboardCurrent: GridView.isCurrentItem && activeFocus && Theme.keyboard
    readonly property bool active: !shell.detailOpen
                                   && ((hit.hovered && !shell.scrolling && shell.hoverLive)
                                       || keyboardCurrent)
    // The card whose menu is open (parts/GameMenu.qml) stays lit and wears a mark, so the
    // menu plainly belongs to it; it plays no trailer and shows no play button meanwhile.
    readonly property bool menuOpen: shell.gameMenu.openId === gameId
    readonly property bool lit: active || menuOpen
    // ---- Asobia's own work on the game (protocol 1.16, the install UI's plan 3.3): the job on
    // its way, else null. The line under the title says what happens; a line along the cover's
    // bottom edge (over a soft shade) says how far, and the quick button above it becomes the
    // job's pause or resume, with a ring of the same progress around it.
    readonly property var job: shell ? shell.jobOf(gameId) : null
    // The game's newest job in the queue's list, ended ones too (the daemon keeps the last 8).
    readonly property var lastJob: newestJob()
    function newestJob() {
        const jobs = shell ? shell.installJobs : []
        let last = null
        for (let i = 0; i < jobs.length; i++) {
            if (jobs[i].game === gameId)
                last = jobs[i]
        }
        return last
    }
    // A download or a check of the files that did not work stays on the card ("Didn't work",
    // the line in the error colour where it stopped, Try again on the button) until the player
    // tries again or dismisses it (the downloads pane); a deletion that did not work leaves the game as it was (the snackbar said
    // why).
    readonly property bool failed: job === null && lastJob !== null && lastJob.state === "failed"
                                   && (lastJob.verb === "install" || lastJob.verb === "repair")
                                   && !(shell && shell.jobDismissed(lastJob))
    // A failure that only waits for the player (the games' switch off, the disk full midway):
    // its line stays in the waiting colour and its words are not red (Format.jobWaitsForFix).
    readonly property bool failedForGood: failed && !Format.jobWaitsForFix(lastJob)
    // A job that ended done: its line runs to the end, holds Theme.jobDoneHold, then fades
    // with its shade (a deletion's does not: the game left the disk).
    property string _jobGame: ""
    onJobChanged: {
        if (job !== null) {
            _jobGame = gameId
            doneHold.stop()
            return
        }
        const last = newestJob()
        if (_jobGame === gameId && last !== null && last.state === "done" && last.verb !== "uninstall") {
            lastDone = last
            doneHold.restart()
        }
        _jobGame = ""
    }
    property var lastDone: null
    Timer {
        id: doneHold
        interval: Theme.jobDoneHold
    }
    // The job the cover's line shows now, and the one it showed last (kept while it fades).
    readonly property var lineJob: job !== null ? job : failed ? lastJob : doneHold.running ? lastDone : null
    property var shownJob: null
    onLineJobChanged: if (lineJob !== null) shownJob = lineJob
    readonly property bool jobWaiting: shownJob !== null
                                       && (shownJob.state === "queued" || shownJob.state === "paused" || shownJob.state === "held"
                                           || Format.jobWaitsForFix(shownJob))
    readonly property real jobProgress: shownJob === null ? 0 : shownJob.state === "done" ? 1 : Format.jobProgress(shownJob)
    // Bumped when the job's bytes move: an unknown size's segment steps on it, never by itself.
    property int jobTick: 0
    property real _jobDone: -1
    onShownJobChanged: {
        const done = shownJob ? shownJob.done : -1
        if (done !== _jobDone)
            jobTick += 1
        _jobDone = done
    }
    // What the quick button does: play (or download), pause, resume, try again, or nothing
    // (a deletion already in progress, or an installed game we cannot start yet).
    // A completed download may reach the card before the updated library row.
    readonly property bool startLater: installBlock === "start_later"
                                       || (doneHold.running && lastDone !== null && lastDone.game === gameId
                                           && lastDone.startLater === true)
    readonly property string quickMode: failed && shell.failActionLabel(lastJob) !== "" ? "retry"
                                       : job === null && startLater ? "none"
                                       : job === null ? "play"
                                       : job.going === true ? "none"
                                       : job.state === "paused" ? "resume" : "pause"
    function quickPress() {
        switch (quickMode) {
        case "pause":
        case "resume":
            shell.controlJob(quickMode, job)
            break
        case "retry":
            shell.retryJob(lastJob)
            break
        case "play":
            shell.play({ gameId: gameId, name: name })
            break
        }
    }
    readonly property string fact: job !== null
                                   ? Format.cardJobState(job)
                                   : failed
                                   ? Format.cardJobState(lastJob)
                                   // Done a moment ago, before the library is listed again:
                                   // the job's word, not the old row's "Not on disk".
                                   : doneHold.running && lastDone !== null && lastDone.verb === "install"
                                   ? qsTrId("downloads.row.installed")
                                   : hidden
                                   //% "Hidden"
                                   ? qsTrId("card.hidden")
                                   : !installed
                                   // The daemon tells no size yet (installs.plan, the install
                                   // UI's plan 6): "Not on disk" alone until it does.
                                   ? Format.notOnDisk(0)
                                   : playtime > 0
                                   //% "%1 played"
                                   ? qsTrId("card.played").arg(Format.playtime(playtime))
                                   //% "Installed"
                                   : qsTrId("card.installed")

    width: cardWidth
    height: cardHeight
    z: lift.value > 0.01 ? 2 : 0

    // ---- springs
    Spring {
        id: lift
        motion: "spatialDefault"
        epsilon: 0.002
        target: card.lit ? 1 : 0
    }
    Spring {
        id: corner
        motion: "spatialFast"
        epsilon: 0.05
        target: card.lit ? Theme.cornerCardActive : Theme.cornerLarge
    }
    Spring {
        id: tone
        motion: "effectsDefault"
        target: card.lit ? 1 : 0
    }
    Spring {
        id: mark
        motion: "effectsFast"
        target: card.menuOpen ? 1 : 0
    }
    // Reflow (FLIP): the slot moves at once, the body springs over from where it was. While
    // the window is being dragged (shell.liveResize) on the fast spring: the cards still glide
    // to a new column count, but land before the next one comes (jumping looked jerky, the
    // author, 01.12.2026; the slow glide left them always in flight, 27.11.2026).
    readonly property string reflowMotion: shell.liveResize ? "spatialFast" : "spatialDefault"
    Spring { id: moveX; motion: card.reflowMotion; epsilon: 0.5 }
    Spring { id: moveY; motion: card.reflowMotion; epsilon: 0.5 }
    // Pressed to open its page: the cover sinks a little first (Main.qml waits
    // Theme.openPressDelay for it), then the page grows out of it ("Растущая 2.0").
    readonly property bool pressedDown: shell.pressingId === gameId
    Spring {
        id: sink
        motion: "spatialFast"
        epsilon: 0.001
        target: card.pressedDown && !Theme.reducedMotion ? Theme.openPressScale : 1
    }
    // Resize (FLIP too): a new card width is laid out at once, and the body springs over from
    // the size it had by scaling (the width on screen over the laid-out width). Nothing is
    // laid out again per frame, and the cover never changes size.
    Spring { id: resize; motion: card.reflowMotion; epsilon: 0.001; target: 1 }
    property real _lw: NaN
    onCardWidthChanged: {
        if (shell.animateReflow && !_page.stepping && _lastId === gameId && _lw > 0) {
            resize.value = resize.value * _lw / cardWidth
            resize.kick()
        }
        _lw = cardWidth
    }
    // Entrance (startup, sort change, inserted rows). Starts at 0 when the shell is running an
    // entrance wave, so the order of onCompleted handlers does not matter.
    property bool entered: !shell.entranceOpen
    Spring { id: enter; motion: "spatialDefault"; epsilon: 0.003; target: card.entered ? 1 : 0 }

    // ---- fluid (a live resize, Library.qml): drawn at the width the row has room for now,
    // scaled from the laid-out width, moved sideways by its column's share of the difference
    // and down by its row's share (counted from the row the page holds in place). A step of
    // the layout changes the laid-out width and place, not what is shown.
    readonly property Item _page: shell.libraryView
    readonly property GridView _view: GridView.view
    readonly property bool _fluid: _page.fluid && _view !== null
    readonly property int _column: _view ? Math.round(x / _view.cellWidth) : 0
    readonly property int _row: _view ? Math.round(y / _view.cellHeight) : 0
    readonly property real fluidScale: _fluid ? _page.fluidW / cardWidth : 1
    readonly property real fluidDx: _fluid ? _column * (_page.fluidW - cardWidth) : 0
    readonly property real fluidDy: _fluid ? (_row - _page.anchorRow) * (_page.fluidCellH - _view.cellHeight) : 0
    // A jump ends the fluid drawing: the card's own springs take over what it added, so the
    // card flies on from where it is shown (fast while the window is being dragged, see
    // reflowMotion).
    function absorbFluid() {
        if (!_fluid)
            return
        moveX.value += fluidDx
        moveY.value += fluidDy
        resize.value *= fluidScale
        moveX.kick()
        moveY.kick()
        resize.kick()
    }

    property real _lx: NaN
    property real _ly: NaN
    property string _lastId: ""
    function _moved() {
        if (shell.animateReflow && !_page.stepping && _lastId === gameId && !isNaN(_lx)) {
            moveX.value += _lx - x
            moveY.value += _ly - y
            moveX.kick()
            moveY.kick()
        }
        _lx = x
        _ly = y
        _lastId = gameId
    }
    onXChanged: _moved()
    onYChanged: _moved()

    function playEnter(delay) {
        entered = false
        enter.snap()
        enterDelay.interval = Math.max(1, delay)
        enterDelay.restart()
    }
    Timer {
        id: enterDelay
        onTriggered: card.entered = true
    }
    Component.onCompleted: {
        _lw = cardWidth
        // A card placed at 0, 0 gets no x or y change to note its place from (see onReused).
        // The card may be gone before this runs (a fast resize destroys it): then there is
        // nothing to note.
        Qt.callLater(() => { if (card) card._note() })
        if (!entered)
            playEnter(shell.entranceDelay(card))
        else if (shell.cardsArriving)
            playEnter(1)
    }

    onActiveChanged: {
        if (!active)
            previewing = false
        active ? shell.cardActivated(card) : shell.cardDeactivated(card)
    }
    onTrailerChanged: previewing = false

    GridView.onAdd: playEnter(1)
    // A card handed to another game forgets the job it showed.
    onGameIdChanged: {
        doneHold.stop()
        _jobGame = job !== null ? gameId : ""
        shownJob = lineJob
        lineIn.snap()
    }
    GridView.onPooled: {
        enterDelay.stop()
        entered = true
        previewing = false
        lift.snap(); corner.snap(); tone.snap(); mark.snap(); moveX.snap(); moveY.snap(); enter.snap(); resize.snap(); sink.snap()
        _lx = NaN
        _lw = NaN
        _lastId = ""
    }
    // The grid hands a reused card over before it places it: its x and y are still those of
    // the slot it left, and taking them as its last place made it fly over from there. The
    // first place it gets is taken as is (_moved), or, if it lands where it was, noted a
    // moment later.
    GridView.onReused: {
        _lx = NaN
        _ly = NaN
        _lw = cardWidth
        _lastId = ""
        // A closure of its own: callLater runs one function once, however many cards ask. The
        // card may be gone by then, as in onCompleted.
        Qt.callLater(() => { if (card) card._note() })
        if (shell.entranceOpen)
            playEnter(shell.entranceDelay(card))
        else if (shell.cardsArriving)
            playEnter(1)
    }
    function _note() {
        if (isNaN(_lx))
            _moved()
    }
    // How many of the card's springs move this frame (the smoke test's resize bench).
    function springsRunning() {
        return [lift, corner, tone, moveX, moveY, sink, resize, enter].filter(s => s.running).length
    }
    // Flying or scaling to a new place or size on its springs (a reflow), for the smoke test.
    readonly property bool gliding: moveX.running || moveY.running || resize.running

    // For screen readers: one list item per game, "Title, 61 h played, Saves protected".
    // The grid itself is the tab stop; arrows move between cards (see Library.qml).
    Accessible.role: Accessible.ListItem
    Accessible.name: name + ", " + fact + ", " + Format.protection(protection)
    Accessible.focusable: true
    // The current card is announced when the grid has focus.
    Accessible.focused: GridView.isCurrentItem && activeFocus
    Accessible.onPressAction: shell.openDetail(card)

    // The card's menu, by keyboard: the Menu key or Shift+F10 (a right click opens it too).
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Menu
                || (event.key === Qt.Key_F10 && event.modifiers & Qt.ShiftModifier)) {
            card.shell.openGameMenu(card)
            event.accepted = true
        }
    }

    // ---- hit area (static)
    // The hover handler sits on the card itself, the parent of everything in it: Qt Quick gives
    // hover only to the topmost item under the pointer and that item's parents, so a handler on
    // a sibling (as it was) lost the hover whenever the pointer was over the play button.
    HoverHandler {
        id: hover
        cursorShape: Qt.PointingHandCursor
    }
    Item {
        id: hit
        width: card.cardWidth
        height: card.cardHeight
        readonly property bool hovered: hover.hovered
        TapHandler {
            id: tap
            onTapped: card.shell.openDetail(card)
        }
        // A right click opens the card's menu (parts/GameMenu.qml), where the pointer is.
        TapHandler {
            id: menuTap
            acceptedButtons: Qt.RightButton
            onTapped: card.shell.openGameMenu(card, menuTap.point.position.x,
                                              menuTap.point.position.y)
        }
    }

    // ---- visible body
    Item {
        id: body
        x: moveX.value - moveX.target
        y: moveY.value - moveY.target + (1 - enter.value) * 28
        width: card.cardWidth
        height: card.cardHeight
        opacity: Math.max(0, Math.min(1, enter.value))
        scale: 0.94 + 0.06 * enter.value
        transform: [
            Scale { xScale: resize.value * card.fluidScale; yScale: resize.value * card.fluidScale },
            Translate { x: card.fluidDx; y: card.fluidDy }
        ]
        visible: opacity > 0.001

        // A lit card's cover grows by 2 %; its edges move out by growX and growY.
        readonly property real coverScaleLit: 1.02
        readonly property real coverScale: 1 + (coverScaleLit - 1) * lift.value
        readonly property real growX: card.cardWidth * (coverScale - 1) / 2
        readonly property real growY: card.coverHeight * (coverScale - 1) / 2
        // The container's padding around the cover (the same on all three sides), and around
        // the caption: the caption moves in by Theme.cardCaptionInset, so its text keeps as far
        // from the container's edge at the side as at the bottom, well inside the corner's curve.
        readonly property real pad: Theme.cardActivePad * lift.value
        readonly property real captionPad: (Theme.cardActivePad + Theme.cardCaptionInset) * lift.value

        // Tonal container that grows from behind the cover, in the secondary container colour of
        // the scheme the window is re-tinting to (the hovered game's own colours). Concentric
        // with the cover: its corner is the cover's corner plus the padding.
        // On whole pixels: a rounded rectangle at a fractional place draws its straight edge a
        // pixel off the end of its corner's curve, a step at each corner (the author,
        // 01.12.2026).
        Surface {
            id: container
            role: "secondaryContainer"
            x: Math.round(-body.pad - body.growX)
            y: Math.round(-body.pad - body.growY)
            width: Math.round(card.cardWidth + 2 * (body.pad + body.growX))
            height: Math.round(caption.y + caption.height + body.captionPad - y)
            radius: corner.value * body.coverScale + body.pad
            opacity: Math.max(0, Math.min(1, tone.value))
            visible: opacity > 0.005
        }
        // The ripple and the focus ring exist only while the card is lit, or fading out of it
        // (a grid of a few dozen cards is made again on every sort change: what only a lit card
        // shows is not made for the rest).
        Loader {
            active: card.lit || tone.value > 0.005 || tap.pressed
            sourceComponent: Item {
                StateLayer {
                    anchors.fill: undefined
                    x: container.x
                    y: container.y
                    width: container.width
                    height: container.height
                    radius: container.radius
                    color: Theme.contentSecondaryContainer
                    hovered: card.active && !card.keyboardCurrent
                    pressed: tap.pressed
                    pressX: tap.point.pressPosition.x - container.x
                    pressY: tap.point.pressPosition.y - container.y
                }
                FocusRing {
                    target: container
                    x: container.x - gap - thickness
                    y: container.y - gap - thickness
                    targetRadius: container.radius
                    shown: card.keyboardCurrent
                }
            }
        }
        // The mark of the card whose menu is open: the lit container outlined in the
        // primary colour.
        Rectangle {
            x: container.x
            y: container.y
            width: container.width
            height: container.height
            radius: container.radius
            color: "transparent"
            border.width: 2
            border.color: Theme.primary
            antialiasing: true
            opacity: Math.max(0, Math.min(1, mark.value))
            visible: opacity > 0.01
        }

        // The cover keeps its size and only scales. While its game's page is open (and while
        // the page grows out of it or shrinks back into it) the page's window stands in for
        // it: hidden here (Game.qml), the caption stays.
        Item {
            id: coverSlot
            width: card.cardWidth
            height: card.coverHeight
            readonly property real radius: corner.value
            scale: body.coverScale * sink.value
            opacity: card.shell.flyingId === card.gameId ? 0 : 1

            Surface {
                anchors.fill: parent
                role: "surfaceContainerHighest"
                radius: corner.value
            }
            Loader {
                id: coverLoader
                sourceComponent: coverComp
            }
            // The trailer over the cover, which stays underneath as its poster: the video
            // fades in on its first frame, clipped to the cover's springing corner, and scales
            // with the cover.
            VideoSurface {
                id: preview
                anchors.fill: parent
                source: card.trailer
                radius: corner.value
                active: card.previewing
            }
            // How far its job is (Asobia's own, protocol 1.16): a soft shade up from the
            // cover's bottom edge (from `scrim` to clear, so the line reads on any art; the
            // cover itself never dims: dimmed, it looked broken), the line on it. Fades in and
            // out together on effectsSlow.
            Spring {
                id: lineIn
                motion: "effectsSlow"
                epsilon: 0.005
                target: card.lineJob !== null ? 1 : 0
            }
            Item {
                id: jobArea
                z: 2
                anchors.fill: parent
                opacity: Math.max(0, Math.min(1, lineIn.value))
                visible: opacity > 0.005 && card.shownJob !== null
                Loader {
                    id: jobAreaParts
                    anchors.fill: parent
                    active: card.shownJob !== null
                    sourceComponent: Item {
                        readonly property alias line: jobLine
                        // The cover's own corner at the bottom; the top of the shade is clear.
                        Rectangle {
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.bottom: parent.bottom
                            height: Theme.jobScrimHeight + radius
                            radius: corner.value
                            gradient: Gradient {
                                GradientStop { position: 0; color: Theme.alpha(Theme.scrim, 0) }
                                GradientStop { position: 1; color: Theme.alpha(Theme.scrim, Theme.jobScrimOpacity) }
                            }
                        }
                        ProgressLine {
                            id: jobLine
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.bottom: parent.bottom
                            anchors.margins: Theme.space150
                            progress: card.jobProgress
                            tick: card.jobTick
                            waiting: card.jobWaiting
                            failed: card.shownJob !== null && card.shownJob.state === "failed" && !Format.jobWaitsForFix(card.shownJob)
                            label: card.fact
                            // The card's own name says it (", Downloading · 34%"): the line adds no
                            // second stop for screen readers.
                            Accessible.ignored: true
                        }
                    }
                }
            }

            // Quick play: a circle that pops in, then morphs into a cookie under the pointer.
            // This item only draws; the pointer hits `quickHit` below.
            Item {
                id: quick
                z: 3
                width: 48
                height: 48
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.rightMargin: Theme.space150
                // Above the job's line, never over it.
                anchors.bottomMargin: card.lineJob !== null || jobArea.visible
                                      ? Theme.space150 + Theme.downloadBarHeight + Theme.space100
                                      : Theme.space150
                scale: Math.max(0, pop.value)
                visible: scale > 0.01 && card.quickMode !== "none"
                readonly property bool hot: quickHover.hovered
                Spring {
                    id: pop
                    motion: "spatialFast"
                    epsilon: 0.003
                    target: card.active ? 1 : 0
                }
                Spring {
                    id: quickMorph
                    motion: "spatialFast"
                    epsilon: 0.003
                    target: quickTap.pressed ? 2 : (quick.hot ? 1 : 0)
                }
                // What the button draws is made when it first shows (a hovered card), and
                // dropped when it is gone again.
                Loader {
                    anchors.fill: parent
                    active: quick.visible
                    sourceComponent: Item {
                        // While a job is on (or failed), the ring of its progress goes round
                        // the button, which steps in to make room for it.
                        readonly property bool ringed: card.lineJob !== null
                        readonly property real inset: ringed ? Theme.downloadBarHeight + Theme.progressGap : 0
                        RectangularShadow {
                            anchors.fill: parent
                            anchors.margins: parent.inset
                            radius: width / 2
                            offset.y: 3
                            blur: 12
                            color: Theme.alpha(Theme.shadow, 0.35)
                        }
                        MorphShape {
                            anchors.fill: parent
                            anchors.margins: parent.inset
                            from: quickMorph.value <= 1 ? "circle" : "cookie9"
                            to: quickMorph.value <= 1 ? "cookie9" : "sunny"
                            progress: Math.max(0, quickMorph.value <= 1 ? quickMorph.value : quickMorph.value - 1)
                            rotationDeg: quickMorph.value * 24
                            color: Theme.primaryContainer
                        }
                        // Download instead of Play for a game that is not installed (the shell's play
                        // opens the store's download then); during a job pause, or download to
                        // resume (never Play: the game is not there yet); after a failure Try
                        // again.
                        Icon {
                            anchors.centerIn: parent
                            name: card.quickMode === "pause" ? "pause"
                                : card.quickMode === "resume" ? "download"
                                : card.quickMode === "retry" ? (card.shell.jobFixOf(card.lastJob) || { icon: "refresh" }).icon
                                : Format.playIcon(card.playState, card.installed)
                            filled: true
                            size: parent.ringed ? Theme.iconMedium : Theme.iconPlay
                            color: Theme.contentPrimaryContainer
                        }
                        Tooltip {
                            text: card.quickTip
                            shown: quick.hot
                        }
                    }
                }
            }
            // What the pointer hits: the button's resting circle, which neither pops nor
            // morphs. Were it the drawn button, the pop's overshoot would move its edge back and
            // forth under a pointer that stands still, and the hover with it.
            // The job's progress around the button (it only draws: the button says what it is).
            Loader {
                id: jobRingLoader
                z: 3
                x: quick.x
                y: quick.y
                width: quick.width
                height: quick.height
                active: card.lineJob !== null
                sourceComponent: CircularProgress {
                    size: quick.width
                    width: quick.width
                    height: quick.height
                    scale: quick.scale
                    visible: quick.visible && card.lineJob !== null
                    standalone: false
                    progress: card.jobProgress
                    tick: card.jobTick
                    waiting: card.jobWaiting
                    failed: card.failedForGood
                }
            }
            Item {
                id: quickHit
                z: 4
                x: quick.x
                y: quick.y
                width: quick.width
                height: quick.height
                visible: card.active && card.quickMode !== "none"
                enabled: !card.shell.jobWaits(card.job)
                containmentMask: QtObject {
                    function contains(point: point): bool {
                        return Math.hypot(point.x - quickHit.width / 2, point.y - quickHit.height / 2) <= quickHit.width / 2
                    }
                }
                // Reachable without a mouse: Ctrl+Enter on the card, or Play on its page.
                Accessible.role: Accessible.Button
                Accessible.name: {
                    switch (card.quickMode) {
                    case "none": return ""
                    //% "Pause: “%1”"
                    case "pause": return qsTrId("card.pause_named").arg(card.name)
                    //% "Resume: “%1”"
                    case "resume": return qsTrId("card.resume_named").arg(card.name)
                    case "retry":
                        // Try again, or the fix the failure asks for ("Turn on", "Sign in again").
                        return card.shell.jobFixOf(card.lastJob) !== null && card.shell.jobFixOf(card.lastJob).action !== "retry"
                               ? qsTrId("downloads.action_named").arg(card.quickTip).arg(card.name)
                               //% "Try again: “%1”"
                               : qsTrId("card.retry_named").arg(card.name)
                    }
                    return card.playState !== "idle"
                           //% "%1, “%2”"
                           ? qsTrId("card.state_named").arg(Format.playLabel(card.playState, true)).arg(card.name)
                           : card.installed
                             //% "Play %1"
                             ? qsTrId("card.play_named").arg(card.name)
                             //% "Download %1"
                             : qsTrId("card.download_named").arg(card.name)
                }
                Accessible.onPressAction: card.quickPress()
                HoverHandler {
                    id: quickHover
                    cursorShape: Qt.PointingHandCursor
                }
                TapHandler {
                    id: quickTap
                    // Takes the press for itself (the default policy only watches it), so a
                    // click on Play does not also reach the card's handler and open the page.
                    gesturePolicy: TapHandler.ReleaseWithinBounds
                    onTapped: card.quickPress()
                }
            }
        }

        // The caption follows the cover's bottom edge and the container's padding. Its width is
        // the one it has on a lit card, always: text that re-elided every frame would jitter.
        Column {
            id: caption
            x: container.x + body.captionPad
            y: card.coverHeight + body.growY + Theme.cardCaptionGap
            width: card.cardWidth * body.coverScaleLit - 2 * Theme.cardCaptionInset
            spacing: 2
            // A title too long for the line is elided, and runs like a ticker while the card is
            // lit (not with less motion).
            Marquee {
                id: titleMarquee
                width: parent.width
                role: "titleSmall"
                emphasized: card.lit
                active: card.active
                text: card.name
                color: Theme.over(Theme.contentSurface, Theme.contentSecondaryContainer, Math.max(0, Math.min(1, tone.value)))
            }
            M3Text {
                id: factText
                width: parent.width
                role: "bodySmall"
                text: card.fact
                elide: Text.ElideRight
                // Tabular digits: a percentage that moves does not shift the line.
                font.features: ({ "tnum": 1 })
                color: card.failedForGood ? Theme.error
                                   : Theme.over(Theme.contentSurfaceVariant, Theme.contentSecondaryContainer, Math.max(0, Math.min(1, tone.value)))
            }
        }
    }

    // The cover image is laid out once at the widest card size and scaled to the card, also when
    // the grid's layout steps (see `resize` above and Library.qml). Its corner is divided by the
    // scale, so it looks the same.
    Component {
        id: coverComp
        RoundedImage {
            width: card.coverBaseWidth
            height: Math.round(card.coverBaseWidth * 1.5)
            scale: card.cardWidth / card.coverBaseWidth
            transformOrigin: Item.TopLeft
            source: card.cover
            radius: corner.value / scale
            decodeWidth: card.coverDecodeWidth
        }
    }
}
