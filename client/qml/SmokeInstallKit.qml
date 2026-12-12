pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Window
import Asobia.Kit
import Asobia.App

// The kit's parts for installing and downloading games (wave 1 of the install UI, before the
// window's surfaces use them): ProgressLine, CircularProgress, PlayPill, ChoiceCard, SidePane,
// the rail's Downloads, Button "danger", the Snackbar's action and Menu's notes.
//
// `begin(done)`: the smoke test's walk. It builds the parts on a stage over the window (the
// stage goes again at the end), checks their states, their motion (nothing runs while the
// numbers stand; less motion, a hidden part or `frozen` lands at once) and their keyboard
// paths, then calls `done`. Run by Smoke.qml after the downloads' walk, or alone with
// ASOBIA_SMOKE_ONLY=installkit.
//
// `pictures()`: the gallery (ASOBIA_PROBE=installkit). Every part in every state in a window of
// its own, on the dark and the light theme, saved as PNG files into ASOBIA_GALLERY_DIR (nothing
// is saved without it): lines and rings at several widths in the theme and the art tones,
// Play in each mode, choice cards in groups of 1, 2, 3 and 5, the rail with Downloads collapsed
// and expanded at 600, 1080 and 1440 px, the side pane pushing or over the content at 960,
// 1280 and 1920 px, the danger button, the snackbar with an action and the menu with a note.
Item {
    id: k

    required property var smoke
    readonly property var shell: smoke.shell
    readonly property var backend: smoke.backend
    property var steps: []
    property var done: null

    // ------------------------------------------------------------------ shared
    function waitUntil(condition, ms) {
        poll.condition = condition
        poll.deadline = Date.now() + ms
        poll.start()
        return "wait"
    }
    Timer {
        id: poll
        property var condition: null
        property real deadline: 0
        interval: 50
        repeat: true
        onTriggered: {
            if (condition() || Date.now() > deadline) {
                stop()
                k.next()
            }
        }
    }
    function next() {
        while (steps.length > 0) {
            const step = steps.shift()
            if (typeof step === "number") {
                pause.interval = step
                pause.restart()
                return
            }
            if (step() === "wait")
                return
        }
    }
    Timer {
        id: pause
        onTriggered: k.next()
    }
    function close(a, b, slack) {
        return Math.abs(a - b) <= (slack === undefined ? 0.5 : slack)
    }
    function sameColour(a, b) {
        return close(a.r, b.r, 0.02) && close(a.g, b.g, 0.02) && close(a.b, b.b, 0.02) && close(a.a, b.a, 0.02)
    }
    function key(code) {
        backend.smokeKey(code, 0)
    }

    // The words the parts show, as the surfaces will say them (strings of the install UI).
    function percentText(p) {
        //% "Downloading · %1%"
        return qsTrId("install.downloading_percent").arg(Math.round(p * 100))
    }
    function summaryText(n, p) {
        //% "%n game(s) · %1%"
        return qsTrId("downloads.summary", n).arg(Math.round(p * 100))
    }
    function roomText(free, left) {
        //% "%1 free, %2 left after"
        return qsTrId("install.drive_room").arg(Format.bytes(free)).arg(Format.bytes(left))
    }
    function shortText(more) {
        //% "Not enough room: %1 more needed"
        return qsTrId("install.drive_short").arg(Format.bytes(more))
    }
    //% "Waiting my turn"
    readonly property string waitingText: qsTrId("install.waiting_turn")
    //% "Try again"
    readonly property string retryText: qsTrId("downloads.retry")
    //% "Stop"
    readonly property string stopText: qsTrId("downloads.stop")
    //% "Connect Epic"
    readonly property string connectText: qsTrId("epic.connect")
    //% "Where to install"
    readonly property string whereText: qsTrId("install.where")
    //% "Pick another drive"
    readonly property string pickDriveText: qsTrId("install.pick_drive")
    //% "Wait until I'm done with this game first"
    readonly property string waitJobText: qsTrId("game.menu.wait_for_job")
    readonly property real gb: 1024 * 1024 * 1024

    // ------------------------------------------------------------------ the walk
    Loader {
        id: stage
        parent: k.shell.contentItem
        // Over the window only while the walk runs: the window frame's hit test looks at what
        // stands under the pointer, and an idle stage must not be there.
        width: active && parent ? parent.width : 0
        height: active && parent ? parent.height : 0
        visible: active
        z: 5000
        active: false
        sourceComponent: stageComponent
    }
    Component {
        id: stageComponent
        Item {
            id: st
            readonly property alias line: line
            readonly property alias ring: ring
            readonly property alias pill: pill
            readonly property alias cards: cards
            readonly property alias pair: pair
            readonly property alias pane: pane
            readonly property alias opener: opener
            readonly property alias rail: rail
            readonly property alias danger: danger
            readonly property alias snackbar: snackbar
            readonly property alias menu: menu
            readonly property alias tnumWide: tnumWide
            readonly property alias tnumNarrow: tnumNarrow
            readonly property alias icons: icons
            property int pillClicks: 0
            property int chosenCount: 0
            property int chosenIndex: 0
            property int actions: 0
            property int dismissals: 0
            property int jobsClicks: 0
            property int menuTriggers: 0

            Surface {
                anchors.fill: parent
                role: "surface"
            }
            ProgressLine {
                id: line
                x: 140
                y: 20
                width: 300
                label: "line"
            }
            CircularProgress {
                id: ring
                x: 460
                y: 8
                label: "ring"
            }
            PlayPill {
                id: pill
                x: 140
                y: 60
                label: qsTrId("game.download")
                onClicked: st.pillClicks += 1
            }
            M3Text {
                id: tnumWide
                visible: false
                role: "titleMedium"
                font.features: ({ "tnum": 1 })
                text: "00000"
            }
            M3Text {
                id: tnumNarrow
                visible: false
                role: "titleMedium"
                font.features: ({ "tnum": 1 })
                text: "11111"
            }
            Row {
                id: icons
                visible: false
                Repeater {
                    model: ["download", "download_done", "link", "refresh", "play_arrow", "check", "close", "pause"]
                    delegate: Icon {
                        required property string modelData
                        name: modelData
                    }
                }
            }
            Column {
                id: cards
                x: 140
                y: 140
                width: 420
                spacing: Theme.space100
                Repeater {
                    model: 5
                    delegate: ChoiceCard {
                        required property int index
                        width: cards.width
                        title: "D" + index + ":"
                        available: index !== 2
                        note: index === 2 ? k.shortText(8 * k.gb) : ""
                        supporting: k.roomText(120 * k.gb, 75 * k.gb)
                        selected: st.chosenIndex === index
                        onChosen: {
                            st.chosenIndex = index
                            st.chosenCount += 1
                        }
                    }
                }
            }
            Row {
                id: pair
                x: 600
                y: 140
                spacing: Theme.space100
                Repeater {
                    model: 2
                    delegate: ChoiceCard {
                        required property int index
                        width: 200
                        title: "E" + index + ":"
                    }
                }
            }
            Button {
                id: opener
                x: 600
                y: 300
                label: "open"
            }
            Button {
                id: danger
                x: 700
                y: 300
                variant: "danger"
                label: qsTrId("game.uninstall_confirm.delete")
            }
            NavRail {
                id: rail
                x: 0
                y: 0
                height: st.height
                destinations: [{ icon: "stadia_controller", label: "A" }, { icon: "cloud_sync", label: "B" }]
                continueShown: true
                jobsTitle: qsTrId("downloads.title")
                jobsTip: qsTrId("downloads.title")
                onJobsClicked: st.jobsClicks += 1
            }
            SidePane {
                id: pane
                x: rail.width
                width: st.width - rail.width
                height: st.height
                windowWidth: st.width
                scrimLeading: rail.width
                title: qsTrId("downloads.title")
                onDismissed: open = false
                Column {
                    x: Theme.space300
                    y: Theme.space300
                    spacing: Theme.space100
                    Button {
                        objectName: "paneFirst"
                        label: k.stopText
                    }
                    Button {
                        objectName: "paneSecond"
                        label: k.retryText
                    }
                }
            }
            Snackbar {
                id: snackbar
                x: 140
                y: st.height - 80
                closeTip: qsTrId("launch.close")
                onActionTriggered: st.actions += 1
                onDismissed: st.dismissals += 1
            }
            Menu {
                id: menu
                anchors.fill: parent
                items: [{ label: "A" }, { label: qsTrId("game.menu.check_files"), enabled: false, note: k.waitJobText },
                        { label: "C", enabled: false }]
                onTriggered: st.menuTriggers += 1
            }
        }
    }
    readonly property var s: stage.item

    function begin(doneCallback) {
        done = doneCallback
        stage.active = true
        smoke.hangGuard.interval = smoke.hangGuard.interval + 120000
        smoke.hangGuard.restart()
        // What the walk changes on the way (the keyboard's arrows and Tab turn the keyboard
        // mode on), put back at its end: the walks after it expect the window as it was.
        const keptMotion = Theme.reducedMotion
        const keptKeyboard = Theme.keyboard
        Theme.reducedMotion = false
        steps = [
            () => {
                const missing = []
                for (let i = 0; i < s.icons.children.length; i++) {
                    const icon = s.icons.children[i]
                    if (icon.name !== undefined && !icon.drawn && icon.implicitWidth > icon.size * 1.4)
                        missing.push(icon.name)
                }
                smoke.check("install kit: every icon the parts use is in the font or drawn (missing: "
                            + missing.join(", ") + ")", missing.length === 0)
                smoke.check("install kit: digits are tabular in Play's label (" + s.tnumWide.implicitWidth.toFixed(1)
                            + " and " + s.tnumNarrow.implicitWidth.toFixed(1) + " px)",
                            close(s.tnumWide.implicitWidth, s.tnumNarrow.implicitWidth, 0.6))
                // ---- ProgressLine
                s.line.progress = 0.3
                return waitUntil(() => !s.line.motion.fillSpring.running, 4000)
            },
            () => {
                const l = s.line
                smoke.check("line: the fill glides to the number and stops there (" + l.motion.fill.toFixed(3) + ")",
                            close(l.motion.fill, 0.3, 0.002) && !l.motion.fillSpring.running)
                smoke.check("line: a gap, the track and the stop dot after the fill",
                            l.segmentShown && close(l.afterX, l.segmentWidth + Theme.progressGap, 0.6)
                            && l.afterWidth > 0 && l.stopDotShown)
                smoke.check("line: a progress bar for screen readers at 30 %",
                            l.Accessible.role === Accessible.ProgressBar && l.value === 30 && l.Accessible.name === "line")
                smoke.check("line: tone theme, primary on secondaryContainer",
                            sameColour(l.fillColour, Theme.primary) && sameColour(l.trackColour, Theme.secondaryContainer))
                return "next"
            },
            300,
            () => {
                smoke.check("line: nothing moves while the number stands",
                            !s.line.motion.fillSpring.running && !s.line.motion.phaseSpring.running)
                s.line.progress = 0.8
                smoke.check("line: a new number starts the glide", s.line.motion.fillSpring.running)
                return "next"
            },
            120,
            () => {
                smoke.check("line: half way it is between the numbers (" + s.line.motion.fill.toFixed(3) + ")",
                            s.line.motion.fill > 0.3 && s.line.motion.fill < 0.8)
                s.line.waiting = true
                return waitUntil(() => !s.line.motion.fillSpring.running && sameColour(s.line.fillColour, Theme.outline), 4000)
            },
            () => {
                smoke.check("line: waiting is outline", sameColour(s.line.fillColour, Theme.outline))
                // Back and forth in the middle of a blend: it goes on from where it stood.
                s.line.waiting = false
                return "next"
            },
            40,
            () => {
                const l = s.line
                const before = l.fillColour
                smoke.check("line: half way between outline and primary (a blend runs)",
                            !sameColour(before, Theme.outline) && !sameColour(before, Theme.primary))
                l.waiting = true
                smoke.check("line: a state flip mid-blend goes on from the colour on screen, no jump",
                            sameColour(l.fillColour, before))
                return waitUntil(() => sameColour(l.fillColour, Theme.outline), 3000)
            },
            () => {
                // Hidden or frozen: a new state's colour lands at once, without a frame.
                const l = s.line
                l.frozen = true
                l.waiting = false
                smoke.check("line: frozen, a new state's colour lands at once",
                            sameColour(l.fillColour, Theme.primary))
                l.waiting = true
                l.frozen = false
                return waitUntil(() => sameColour(s.line.fillColour, Theme.outline), 3000)
            },
            () => {
                s.line.waiting = false
                s.line.failed = true
                return waitUntil(() => sameColour(s.line.fillColour, Theme.error), 3000)
            },
            () => {
                smoke.check("line: failed is error, stopped where it stood",
                            sameColour(s.line.fillColour, Theme.error) && close(s.line.motion.fill, 0.8, 0.002))
                s.line.failed = false
                s.line.tone = "art"
                return waitUntil(() => sameColour(s.line.trackColour, Theme.alpha(s.line.contentArt, Theme.artTrackOpacity)), 3000)
            },
            () => {
                const l = s.line
                smoke.check("line: tone art, the art's content colour on a faint track",
                            sameColour(l.fillColour, l.contentArt)
                            && close(l.trackColour.a, Theme.artTrackOpacity, 0.02))
                l.frozen = true
                l.failed = true
                smoke.check("line: on dark art a failure takes the error that reads there (the dark scheme's)",
                            sameColour(l.fillColour, Theme.darkError))
                // The light island (dark ink): the light scheme's error, in either theme.
                const keptInk = l.contentArt
                l.contentArt = Theme.darkSurface
                smoke.check("line: on the light island a failure takes the light scheme's error",
                            sameColour(l.fillColour, Theme.lightError)
                            && !sameColour(Theme.lightError, Theme.darkError))
                l.contentArt = keptInk
                l.waiting = true
                l.failed = false
                smoke.check("line: on art waiting is the art's colour at artWaitingOpacity",
                            sameColour(l.fillColour, Theme.alpha(l.contentArt, Theme.artWaitingOpacity)))
                l.waiting = false
                l.frozen = false
                s.line.tone = "theme"
                // Unknown size: the segment stands until a tick.
                s.line.progress = -1
                return "next"
            },
            400,
            () => {
                const l = s.line
                smoke.check("line: unknown size is a third of the track, standing without a tick",
                            close(l.segmentWidth, l.width / 3, 0.6) && !l.motion.phaseSpring.running && close(l.motion.sweep, 0, 0.002))
                l.tick += 1
                smoke.check("line: a tick sends the segment to the other end", l.motion.phaseSpring.running)
                return waitUntil(() => !l.motion.phaseSpring.running, 4000)
            },
            () => {
                const l = s.line
                smoke.check("line: the segment rests at the other end (" + l.motion.sweep.toFixed(3) + ")",
                            close(l.motion.sweep, 1, 0.003) && close(l.segmentX + l.segmentWidth, l.width, 1))
                l.tick += 1
                return waitUntil(() => !l.motion.phaseSpring.running, 4000)
            },
            () => {
                smoke.check("line: the next tick brings it back", close(s.line.motion.sweep, 0, 0.003))
                // Frozen, hidden, less motion: no frame of motion.
                s.line.progress = 0.2
                return waitUntil(() => !s.line.motion.fillSpring.running, 4000)
            },
            () => {
                s.line.frozen = true
                s.line.progress = 0.9
                smoke.check("line: frozen, a new number lands at once",
                            !s.line.motion.fillSpring.running && close(s.line.motion.fill, 0.9, 0.001))
                s.line.frozen = false
                s.line.visible = false
                s.line.progress = 0.5
                smoke.check("line: hidden, a new number lands at once",
                            !s.line.motion.fillSpring.running && close(s.line.motion.fill, 0.5, 0.001))
                s.line.visible = true
                Theme.reducedMotion = true
                s.line.progress = 0.1
                smoke.check("line: less motion, a new number lands at once",
                            !s.line.motion.fillSpring.running && close(s.line.motion.fill, 0.1, 0.001))
                s.line.progress = -1
                smoke.check("line: less motion, an unknown size stands as a third in the middle, without a stop dot",
                            close(s.line.segmentWidth, s.line.width / 3, 0.5)
                            && close(s.line.segmentX, s.line.width / 3, 0.5) && !s.line.stopDotShown)
                s.line.tick += 1
                smoke.check("line: less motion, a tick moves nothing", !s.line.motion.phaseSpring.running)
                Theme.reducedMotion = false
                // ---- CircularProgress
                s.ring.progress = 0.5
                return waitUntil(() => !s.ring.motion.fillSpring.running, 4000)
            },
            () => {
                const r = s.ring
                smoke.check("ring: half a turn of fill from twelve o'clock, then the gap and the track",
                            close(r.sweepDeg, 180, 0.5) && close(r.startDeg, -90, 0.01)
                            && close(r.trackStart, -90 + 180 + r.gapDeg, 0.01) && r.trackShown)
                smoke.check("ring: a progress bar for screen readers at 50 %",
                            r.Accessible.role === Accessible.ProgressBar && r.value === 50)
                r.progress = -1
                r.tick += 1
                return waitUntil(() => !r.motion.phaseSpring.running, 4000)
            },
            () => {
                smoke.check("ring: unknown size turns half a turn per tick, then stands",
                            close(s.ring.startDeg, 90, 0.5) && close(s.ring.sweepDeg, 120, 0.5) && !s.ring.motion.phaseSpring.running)
                s.ring.waiting = true
                return waitUntil(() => sameColour(s.ring.fillColour, Theme.outline), 3000)
            },
            () => {
                smoke.check("ring: waiting is outline", sameColour(s.ring.fillColour, Theme.outline))
                Theme.reducedMotion = true
                smoke.check("ring: less motion, an unknown size stands centred on twelve o'clock",
                            close(s.ring.startDeg + s.ring.sweepDeg / 2, -90, 0.5) && close(s.ring.sweepDeg, 120, 0.5))
                Theme.reducedMotion = false
                s.ring.standalone = false
                smoke.check("ring: inside a button it only draws", s.ring.Accessible.ignored)
                // ---- PlayPill
                const p = s.pill
                smoke.check("play: Download is as wide as its label, no empty stretch after it (" + Math.round(p.width) + ")",
                            close(p.width, Math.ceil(p.leading + p.iconRoom + p.labelRoom + p.trailing), 1)
                            && p.width < Theme.playPillMinWidth)
                smoke.check("play: Download is filled primary with its icon",
                            p.icon === "download" && sameColour(p.containerColour, Theme.primary))
                smoke.check("play: a button for screen readers named by its label",
                            p.Accessible.role === Accessible.Button && p.Accessible.name === qsTrId("game.download")
                            && !p.progressItem.visible)
                p.forceActiveFocus(Qt.TabFocusReason)
                key(Qt.Key_Space)
                smoke.check("play: Space presses it", s.pillClicks === 1)
                // Download pressed: it turns into the download, and a second click at once is lost.
                p.mode = "job"
                p.progress = 0.4
                p.label = k.percentText(0.4)
                p.accessibleName = qsTrId("downloads.title") + ". " + k.percentText(0.4)
                key(Qt.Key_Space)
                smoke.check("play: right after a change it takes no press (pillTapGuard)", s.pillClicks === 1 && p.guarded)
                return waitUntil(() => !p.guarded && !p.motion.fillSpring.running, 4000)
            },
            () => {
                const p = s.pill
                key(Qt.Key_Return)
                smoke.check("play: after the guard Enter presses it", s.pillClicks === 2)
                smoke.check("play: the job fills to its number (" + Math.round(p.fillWidth) + " of " + Math.round(p.width) + ")",
                            close(p.fillWidth, 0.4 * p.width, 1))
                smoke.check("play: the job is tonal with primary inside",
                            sameColour(p.containerColour, Theme.secondaryContainer) && sameColour(p.fillColour, Theme.primary)
                            && sameColour(p.fillContentColour, Theme.contentPrimary)
                            && sameColour(p.contentColour, Theme.contentSecondaryContainer))
                smoke.check("play: the job has a progress bar inside at 40 %",
                            p.progressItem.visible && p.progressItem.Accessible.role === Accessible.ProgressBar
                            && p.progressItem.value === 40 && p.Accessible.name.indexOf(qsTrId("downloads.title")) === 0)
                p.tone = "art"
                return waitUntil(() => sameColour(p.fillColour, p.contentArt) && sameColour(p.fillContentColour, p.artSurface)
                                       && p.width >= Theme.playPillMinWidth - 0.5, 3000)
            },
            () => {
                const p = s.pill
                smoke.check("play: the job is never narrower than playPillMinWidth (" + Math.round(p.width) + ")",
                            p.width >= Theme.playPillMinWidth - 0.5)
                smoke.check("play: tone art fills with the art's content colour, the label on it in the art's own",
                            sameColour(p.fillColour, p.contentArt) && sameColour(p.fillContentColour, p.artSurface)
                            && sameColour(p.artSurface, Theme.darkSurface))
                // The light island: dark ink on light art; what stands on its fill is light.
                const ink = p.contentArt
                p.contentArt = Theme.darkSurface
                smoke.check("play: on a light island the label on the fill is light, not dark on dark",
                            Theme.inkIsLight(p.artSurface))
                p.contentArt = ink
                p.tone = "theme"
                p.progress = 1
                return waitUntil(() => !p.motion.fillSpring.running, 4000)
            },
            () => {
                const p = s.pill
                p.mode = "play"
                p.label = qsTrId("game.play")
                smoke.check("play: done, it squeezes once into Play", p.scale < 0.999)
                return waitUntil(() => Math.abs(p.scale - 1) < 0.001 && !p.guarded, 3000)
            },
            () => {
                const p = s.pill
                smoke.check("play: Play is filled primary with play_arrow", p.icon === "play_arrow"
                            && sameColour(p.containerColour, Theme.primary) && !p.progressItem.visible)
                p.mode = "failed"
                p.label = k.retryText
                return waitUntil(() => sameColour(p.containerColour, Theme.errorContainer), 3000)
            },
            () => {
                const p = s.pill
                smoke.check("play: failed is errorContainer with refresh", p.icon === "refresh"
                            && sameColour(p.contentColour, Theme.contentErrorContainer))
                const label = p.label
                p.label = "Herunterladen wird vorbereitet, Speicherplatz wird geprüft und reserviert"
                smoke.check("play: a long label stops at playPillMaxWidth (" + Math.round(p.needed) + ")",
                            p.needed <= Theme.playPillMaxWidth && p.labelRoom < p.needed)
                p.label = label
                Theme.reducedMotion = true
                p.mode = "job"
                p.progress = 0.2
                p.mode = "play"
                smoke.check("play: less motion, no squeeze", Math.abs(p.scale - 1) < 0.001)
                Theme.reducedMotion = false
                // ---- ChoiceCard: five in a column, one without room
                const c = k.cardsIn(s.cards)
                c[0].forceActiveFocus(Qt.TabFocusReason)
                key(Qt.Key_Down)
                smoke.check("choice: Down moves the focus to the next card", c[1].activeFocus)
                key(Qt.Key_Down)
                smoke.check("choice: a card without room still takes the focus and says why",
                            c[2].activeFocus && c[2].Accessible.description === k.shortText(8 * k.gb))
                key(Qt.Key_Space)
                smoke.check("choice: Space does not choose it", s.chosenCount === 0 && s.chosenIndex === 0)
                key(Qt.Key_Down)
                key(Qt.Key_Space)
                smoke.check("choice: Space chooses the focused card", s.chosenCount === 1 && s.chosenIndex === 3
                            && c[3].selected && c[3].Accessible.checked && !c[0].selected)
                key(Qt.Key_Down)
                key(Qt.Key_Down)
                smoke.check("choice: Down wraps from the last to the first", c[0].activeFocus)
                key(Qt.Key_Up)
                smoke.check("choice: Up wraps from the first to the last", c[4].activeFocus)
                smoke.check("choice: radio buttons for screen readers",
                            c[4].Accessible.role === Accessible.RadioButton && c[4].Accessible.checkable)
                // One Tab stop for the group: the card with the focus, else the chosen one.
                smoke.check("choice: the group is one Tab stop (" + c.filter(x => x.activeFocusOnTab).length + ")",
                            c.filter(x => x.activeFocusOnTab).length === 1 && c[4].activeFocusOnTab)
                k.shell.tabFocus(true)
                smoke.check("choice: Tab leaves the group in one step", !c.some(x => x.activeFocus))
                smoke.check("choice: away from the group, its Tab stop is the chosen card",
                            c.filter(x => x.activeFocusOnTab).length === 1 && c[3].activeFocusOnTab)
                k.shell.tabFocus(false)
                smoke.check("choice: Shift+Tab comes back to the chosen card", c[3].activeFocus)
                const two = k.cardsIn(s.pair)
                smoke.check("choice: none chosen, the first card is the Tab stop",
                            two[0].activeFocusOnTab && !two[1].activeFocusOnTab)
                two[0].forceActiveFocus(Qt.TabFocusReason)
                key(Qt.Key_Right)
                smoke.check("choice: Right moves along a row of two", two[1].activeFocus)
                return "next"
            },
            700,
            () => {
                const c = k.cardsIn(s.cards)
                smoke.check("choice: the chosen card is secondaryContainer",
                            sameColour(c[3].containerColour, Theme.secondaryContainer)
                            && sameColour(c[0].containerColour, Theme.surfaceContainerLow))
                // ---- SidePane on the main window's width
                const pane = s.pane
                smoke.check("side pane: it pushes only from its threshold (" + Math.round(pane.width) + " px of room, "
                            + (pane.pushes ? "pushes" : "comes over") + ")",
                            pane.pushes === (pane.width >= Theme.panePrimaryMin + Theme.paneSpacer + pane.paneWidth + 2 * Theme.paneMargin))
                s.opener.forceActiveFocus(Qt.TabFocusReason)
                pane.returnFocus = s.opener
                pane.open = true
                return waitUntil(() => pane.settled && pane.shown > 0.999, 4000)
            },
            () => {
                const pane = s.pane
                const first = pane.body.children[0].children[0]
                smoke.check("side pane: open, the focus is on its first control", first.activeFocus)
                smoke.check("side pane: a pane for screen readers", pane.panel.Accessible.role === Accessible.Pane
                            && pane.panel.Accessible.name === qsTrId("downloads.title"))
                smoke.check("side pane: it stands at the trailing edge (" + Math.round(pane.panel.x) + ")",
                            close(pane.panel.x + pane.panel.width, pane.width, 1))
                if (pane.pushes)
                    smoke.check("side pane: pushing, the content gives up the pane and a spacer",
                                close(pane.pushWidth, pane.paneWidth + Theme.paneSpacer, 1))
                else
                    smoke.check("side pane: over the content it is modal", pane.modal && Modals.top === pane && pane.pushWidth === 0)
                key(Qt.Key_Escape)
                return waitUntil(() => !pane.visible, 4000)
            },
            () => {
                smoke.check("side pane: Esc closes it and gives the focus back", !s.pane.open && s.opener.activeFocus)
                // No returnFocus: it gives the focus back to what had it before (Ctrl+J from
                // anywhere).
                s.pane.returnFocus = null
                s.danger.forceActiveFocus(Qt.TabFocusReason)
                s.pane.open = true
                return waitUntil(() => s.pane.settled && s.pane.shown > 0.999, 4000)
            },
            () => {
                smoke.check("side pane: open without returnFocus, the focus is inside", s.pane.holds(k.shell.activeFocusItem))
                key(Qt.Key_Escape)
                return waitUntil(() => !s.pane.visible, 4000)
            },
            () => {
                smoke.check("side pane: without returnFocus the focus goes back to what had it", s.danger.activeFocus)
                // Open beside the content, then the window narrows: it turns modal and takes the
                // focus in.
                s.pane.returnFocus = s.opener
                s.opener.forceActiveFocus(Qt.TabFocusReason)
                s.pane.width = 1500
                s.pane.windowWidth = 1600
                s.pane.open = true
                return waitUntil(() => s.pane.settled && s.pane.shown > 0.999, 4000)
            },
            () => {
                const pane = s.pane
                smoke.check("side pane: wide, it pushes", pane.pushes && !pane.modal)
                s.opener.forceActiveFocus(Qt.MouseFocusReason)
                pane.width = 864
                pane.windowWidth = 960
                smoke.check("side pane: a resize across the threshold moves the content on a spring",
                            pane.pushWidth > 0 && !pane.settled)
                return waitUntil(() => pane.settled && pane.holds(k.shell.activeFocusItem), 4000)
            },
            () => {
                const pane = s.pane
                smoke.check("side pane: turned modal by a resize, the focus moves inside", pane.modal && pane.holds(k.shell.activeFocusItem))
                smoke.check("side pane: turned modal, the content gets its width back", pane.pushWidth === 0)
                const sc = pane.scrim.mapToItem(s, 0, 0)
                smoke.check("side pane: the scrim covers the rail too (" + Math.round(sc.x) + ")",
                            close(sc.x, 0, 0.5) && close(pane.scrim.width, pane.width + s.rail.width, 0.5))
                Theme.reducedMotion = true
                key(Qt.Key_Escape)
                Theme.reducedMotion = false
                // The same pane over a narrow page: modal, Tab stays inside.
                s.pane.width = 864
                s.pane.windowWidth = 960
                smoke.check("side pane: at 960 it comes over the content", !s.pane.pushes)
                s.pane.open = true
                return waitUntil(() => s.pane.settled && s.pane.shown > 0.999, 4000)
            },
            () => {
                const pane = s.pane
                const col = pane.body.children[0].children
                smoke.check("side pane: modal over a narrow page", pane.modal && Modals.top === pane)
                // Through the window's Tab shortcut, and a Tab or Shift+Tab that reaches a
                // control itself (the shortcut does not see a key typed into the window here).
                k.shell.tabFocus(true)
                smoke.check("side pane: Tab goes to its next control", col[1].activeFocus)
                k.shell.tabFocus(true)
                smoke.check("side pane: Tab stays inside (back to the first)", col[0].activeFocus)
                k.shell.tabFocus(false)
                smoke.check("side pane: Shift+Tab stays inside", col[1].activeFocus)
                let inside = true
                for (let i = 0; i < 4; i++) {
                    key(i % 2 === 0 ? Qt.Key_Tab : Qt.Key_Backtab)
                    inside = inside && pane.holds(k.shell.activeFocusItem)
                }
                smoke.check("side pane: a Tab key that reaches a control keeps the focus inside too", inside)
                Theme.reducedMotion = true
                key(Qt.Key_Escape)
                smoke.check("side pane: less motion, it is gone at once", !pane.visible && s.opener.activeFocus
                            && Modals.top !== pane)
                pane.open = true
                smoke.check("side pane: less motion, it is there at once", pane.shown === 1)
                pane.open = false
                Theme.reducedMotion = false
                // ---- NavRail: Downloads
                const rail = s.rail
                k.railBefore = rail.destinationItem(0).mapToItem(rail, 0, 0).y
                k.contBefore = rail.shownParts().filter(p => p.name === "continue")[0].rect.y
                rail.jobsCount = 1
                rail.jobsProgress = 0.34
                rail.jobsLabel = k.summaryText(1, 0.34)
                rail.jobsShown = true
                return waitUntil(() => !rail.jobsItem.visible || rail.jobsItem.opacity > 0.999, 4000)
            },
            () => {
                // Frozen (the window unloaded): Downloads comes and goes without a frame.
                const rail = s.rail
                rail.jobsFrozen = true
                rail.jobsShown = false
                smoke.check("rail: frozen, Downloads goes at once", !rail.jobsItem.visible)
                rail.jobsShown = true
                rail.jobsCount = 2
                smoke.check("rail: frozen, Downloads and its count come at once",
                            rail.jobsItem.opacity > 0.999 && k.badgeOf(rail).scale > 0.999)
                rail.jobsCount = 1
                rail.jobsFrozen = false
                return "next"
            },
            1200,
            () => {
                const rail = s.rail
                smoke.check("rail: Downloads comes when there is a download", rail.jobsItem.visible && rail.jobsItem.opacity > 0.99)
                smoke.check("rail: the destinations and Continue stay where they were",
                            close(rail.destinationItem(0).mapToItem(rail, 0, 0).y, k.railBefore, 0.5)
                            && close(rail.shownParts().filter(p => p.name === "continue")[0].rect.y, k.contBefore, 0.5))
                smoke.check("rail: one download, the ring and no count", rail.jobsRingItem.visible
                            && close(rail.jobsRingItem.progress, 0.34, 0.001))
                smoke.check("rail: no two parts overlap at " + Math.round(rail.height) + " px", k.noOverlap(rail))
                rail.jobsItem.forceActiveFocus(Qt.TabFocusReason)
                key(Qt.Key_Space)
                smoke.check("rail: Downloads is a button the keyboard presses",
                            s.jobsClicks === 1 && rail.jobsItem.Accessible.role === Accessible.Button
                            && rail.jobsItem.Accessible.name === qsTrId("downloads.title"))
                rail.jobsCount = 3
                const badge = k.badgeOf(rail)
                smoke.check("rail: a count from two downloads on (" + badge.text + ")", badge.text === "3" && badge.role === "primary")
                rail.jobsFailed = 1
                smoke.check("rail: a failure not seen yet shows \"!\" in error", badge.text === "!" && badge.role === "error")
                rail.jobsFailed = 0
                rail.jobsCount = 0
                rail.jobsDone = true
                smoke.check("rail: all done and not seen: download_done, no ring", !rail.jobsRingItem.visible)
                rail.expanded = true
                return waitUntil(() => !rail.moving, 4000)
            },
            () => {
                const rail = s.rail
                smoke.check("rail: expanded, Downloads is a pill as wide as the rail's pills",
                            close(rail.jobsItem.width, rail.expandedWidth - 24, 1) && k.noOverlap(rail))
                rail.jobsDone = false
                rail.jobsCount = 2
                const ring = rail.jobsRingItem
                const ringBox = ring.mapToItem(rail, 0, 0)
                const labelX = rail.jobsItem.mapToItem(rail, Theme.space700, 0).x
                const badge = k.badgeOf(rail)
                const badgeRight = badge.mapToItem(rail, badge.width, 0).x
                smoke.check("rail: expanded, a smaller ring on the icon column, 8 px clear of the label ("
                            + Math.round(ringBox.x) + ".." + Math.round(ringBox.x + ring.width) + ", label " + Math.round(labelX) + ")",
                            close(ring.width, Theme.railJobRingExpanded, 0.5)
                            && labelX - (ringBox.x + ring.width) >= Theme.space100 - 0.5)
                smoke.check("rail: expanded, the count badge stays off the label (" + Math.round(badgeRight) + ")",
                            badgeRight <= labelX - Theme.space50)
                rail.jobsCount = 0
                rail.jobsDone = true
                // Every window height, collapsed and expanded: nothing overlaps (each laid out
                // at rest, one after another).
                k.railCases = [[600, false], [600, true], [1080, false], [1080, true], [1440, false], [1440, true]]
                k.railBad = []
                k.railMoved = []
                steps.unshift(k.railCaseSet, k.railCaseShow, k.railCaseCheck)
                return "next"
            },
            () => {
                const rail = s.rail
                smoke.check("rail: with Downloads nothing overlaps at 600, 1080, 1440, collapsed or expanded ("
                            + k.railBad.join(", ") + ")", k.railBad.length === 0)
                smoke.check("rail: Downloads moves neither the destinations nor Continue at 600, 1080, 1440 ("
                            + k.railMoved.join(", ") + ")", k.railMoved.length === 0)
                rail.height = s.height
                rail.expanded = false
                rail.jobsShown = false
                // ---- Button "danger"
                smoke.check("button: danger is error with contentError",
                            sameColour(s.danger.containerColor, Theme.error) && sameColour(s.danger.contentColor, Theme.contentError))
                // ---- Snackbar with an action
                s.snackbar.show(qsTrId("install.done.install").arg("Zinnia Falls"), "download_done", qsTrId("game.play"))
                return waitUntil(() => s.snackbar.opacity > 0.99, 2000)
            },
            () => {
                smoke.check("snackbar: the action shows", s.snackbar.actionButton.visible && !s.snackbar.closeButton.visible)
                s.snackbar.actionButton.forceActiveFocus(Qt.TabFocusReason)
                smoke.hangGuard.restart()
                return "next"
            },
            Theme.snackbarDuration + 400,
            () => {
                smoke.check("snackbar: it stays while the keyboard's focus is on its action", s.snackbar.shown)
                s.snackbar.actionButton.clicked()
                smoke.check("snackbar: the action is told and the bar hides", s.actions === 1 && !s.snackbar.shown)
                s.snackbar.show(qsTrId("install.error.no_space").arg("Zinnia Falls"), "info", k.pickDriveText, true)
                return "next"
            },
            () => {
                smoke.hangGuard.restart()
                return "next"
            },
            Theme.snackbarDuration + 400,
            () => {
                smoke.check("snackbar: a sticky one stays past its time", s.snackbar.shown && s.snackbar.closeButton.visible)
                s.snackbar.closeButton.forceActiveFocus(Qt.TabFocusReason)
                key(Qt.Key_Space)
                smoke.check("snackbar: its close button takes the keyboard and dismisses it",
                            !s.snackbar.shown && s.dismissals === 1 && s.actions === 1)
                // ---- Menu: an item that is off says why
                s.menu.show(200, 200)
                return waitUntil(() => s.menu.rowAt(0) && s.menu.rowAt(0).activeFocus, 2000)
            },
            () => {
                const m = s.menu
                key(Qt.Key_Down)
                smoke.check("menu: an item that is off but says why takes the focus",
                            m.rowAt(1).activeFocus && m.rowAt(1).Accessible.description === k.waitJobText)
                key(Qt.Key_Return)
                smoke.check("menu: it cannot be triggered", s.menuTriggers === 0 && m.open)
                key(Qt.Key_Down)
                smoke.check("menu: an item that is off without a reason is skipped", m.rowAt(0).activeFocus)
                key(Qt.Key_Escape)
                return waitUntil(() => !m.visible, 2000)
            },
            () => {
                Theme.reducedMotion = keptMotion
                Theme.keyboard = keptKeyboard
                stage.active = false
                done()
            }
        ]
        // "next" (any value but "wait") goes straight on.
        next()
    }
    property real railBefore: 0
    property real contBefore: 0
    function badgeOf(rail) {
        // The badge sits in the ring's box (NavRail: jobsGlyph).
        const glyph = rail.jobsRingItem.parent
        for (let i = 0; i < glyph.children.length; i++)
            if (glyph.children[i].contentRole !== undefined)
                return glyph.children[i]
        return null
    }
    function noOverlap(rail) {
        const parts = rail.shownParts()
        for (let i = 0; i < parts.length; i++)
            for (let j = i + 1; j < parts.length; j++) {
                const a = parts[i].rect, b = parts[j].rect
                if (a.y < b.y + b.height - 0.5 && b.y < a.y + a.height - 0.5
                        && a.x < b.x + b.width - 0.5 && b.x < a.x + a.width - 0.5) {
                    backend.log("rail overlap: " + parts[i].name + " and " + parts[j].name)
                    return false
                }
            }
        return true
    }
    property var railCases: []
    property var railBad: []
    // Each case: laid out without Downloads, the places of the destinations and Continue
    // noted, then with Downloads: nothing overlaps and nothing moved.
    property var railPlaces: null
    function railPlacesNow() {
        return { dest: s.rail.destinationItem(0).mapToItem(s.rail, 0, 0).y,
                 cont: s.rail.shownParts().filter(p => p.name === "continue")[0].rect.y }
    }
    function railCaseSet() {
        const c = railCases[0]
        s.rail.jobsShown = false
        s.rail.height = c[0]
        s.rail.expanded = c[1]
        return waitUntil(() => !s.rail.moving && !s.rail.jobsItem.visible, 4000)
    }
    function railCaseShow() {
        railPlaces = railPlacesNow()
        s.rail.jobsShown = true
        return waitUntil(() => s.rail.jobsItem.opacity > 0.999 && !s.rail.moving, 4000)
    }
    function railCaseCheck() {
        const c = railCases.shift()
        const name = c[0] + (c[1] ? " expanded" : " collapsed")
        if (!noOverlap(s.rail))
            railBad.push(name)
        const now = railPlacesNow()
        if (!close(now.dest, railPlaces.dest, 0.5) || !close(now.cont, railPlaces.cont, 0.5))
            railMoved.push(name)
        if (railCases.length > 0)
            steps.unshift(railCaseSet, railCaseShow, railCaseCheck)
        return "next"
    }
    property var railMoved: []
    // The ChoiceCards of a row or column (its Repeater is among the children too).
    function cardsIn(box) {
        return Array.from(box.children).filter(c => c.chosen !== undefined)
    }

    // ------------------------------------------------------------------ the gallery
    // The window of the pictures: its own, so its size is the picture's, whatever the main
    // window is (and that one stays hidden while a probe runs). Made only for the gallery:
    // the smoke test types and points into the first window of the application, which must
    // stay the main one.
    readonly property string galleryDir: backend.env("ASOBIA_GALLERY_DIR").replace(/\\/g, "/")
    property var shots: []
    property int saved: 0
    property int failedShots: 0
    property Window gallery: null
    Component {
        id: galleryComponent
        Window {
            id: galleryWindow
            // A window of its own, not one that waits for the hidden main window.
            transientParent: null
            visible: false
            flags: Qt.Tool | Qt.FramelessWindowHint | Qt.WindowDoesNotAcceptFocus
            x: -30000
            y: 60
            width: 1400
            height: 900
            color: Theme.surface
            property string scene: ""
            Loader {
                anchors.fill: parent
                sourceComponent: galleryWindow.scene === "lines" ? linesScene
                               : galleryWindow.scene === "pills" ? pillsScene
                               : galleryWindow.scene === "choices" ? choicesScene
                               : galleryWindow.scene === "rail" ? railScene
                               : galleryWindow.scene === "pane" ? paneScene
                               : galleryWindow.scene === "misc" ? miscScene
                               : galleryWindow.scene === "jobs" ? jobsScene : null
            }
            // The jobs probe counts the frames this window draws.
            onFrameSwapped: if (k.jobsCounting) k.countJobFrame()
        }
    }
    property int choiceCount: 1
    property bool railExpanded: false

    function pictures() {
        if (galleryDir === "") {
            smoke.check("install kit gallery: ASOBIA_GALLERY_DIR names the folder for the pictures", false)
            smoke.finish()
            return
        }
        smoke.hangGuard.interval = 600000
        smoke.hangGuard.restart()
        Theme.reducedMotion = true // every part at its target: pictures of states, not of motion
        const list = []
        for (const dark of [true, false]) {
            const t = dark ? "dark" : "light"
            list.push({ name: "lines-" + t, scene: "lines", dark: dark, w: 1400, h: 1420 })
            list.push({ name: "pills-" + t, scene: "pills", dark: dark, w: 1640, h: 760 })
            for (const n of [1, 2, 3, 5])
                list.push({ name: "choices-" + n + "-" + t, scene: "choices", choices: n, dark: dark, w: 640, h: n >= 3 ? 860 : 420 })
            list.push({ name: "misc-" + t, scene: "misc", dark: dark, w: 1100, h: 620 })
        }
        for (const h of [600, 1080, 1440])
            for (const e of [false, true])
                list.push({ name: "rail-" + (e ? "expanded" : "collapsed") + "-" + h, scene: "rail", expanded: e, dark: true, w: 1000, h: h })
        for (const w of [960, 1280, 1920])
            list.push({ name: "pane-" + w, scene: "pane", dark: true, w: w, h: 800 })
        list.push({ name: "pane-1280-light", scene: "pane", dark: false, w: 1280, h: 800 })
        list.push({ name: "pane-960-light", scene: "pane", dark: false, w: 960, h: 800 })
        list.push({ name: "rail-expanded-1080-light", scene: "rail", expanded: true, dark: false, w: 1000, h: 1080 })
        shots = list
        gallery = galleryComponent.createObject(k)
        gallery.visible = true
        nextShot()
    }
    function nextShot() {
        if (shots.length === 0) {
            smoke.check("install kit gallery: " + saved + " pictures saved into ASOBIA_GALLERY_DIR", failedShots === 0 && saved > 0)
            gallery.visible = false
            smoke.finish()
            return
        }
        const sh = shots.shift()
        Theme.setDark(sh.dark, false)
        choiceCount = sh.choices || 1
        railExpanded = sh.expanded === true
        gallery.scene = ""
        gallery.width = sh.w
        gallery.height = sh.h
        gallery.scene = sh.scene
        shotTimer.pending = sh
        shotTimer.restart()
    }
    Timer {
        id: shotTimer
        property var pending: null
        interval: 700
        onTriggered: {
            const sh = pending
            const path = k.galleryDir + "/" + sh.name + ".png"
            const ok = gallery.contentItem.grabToImage(r => {
                const saved = r.saveToFile(path)
                smoke.check("install kit gallery: " + sh.name + " saved", saved)
                if (saved)
                    k.saved += 1
                else
                    k.failedShots += 1
                k.nextShot()
            }, Qt.size(sh.w, sh.h))
            if (!ok) {
                smoke.check("install kit gallery: " + sh.name + " grabbed", false)
                k.failedShots += 1
                k.nextShot()
            }
        }
    }

    // ------------------------------------------------------------------ the jobs probe
    // ASOBIA_PROBE=jobs (plan of the install UI, 2.1: motion only on the daemon's ticks). The
    // parts of a download (two lines, two rings, two Plays: a known size and an unknown one)
    // stand in the gallery's window with less motion off, and a fake daemon ticks every
    // `jobTickMs`. The frames that window draws are counted in each state:
    // - active: new numbers and a tick each time. Frames, but only around the ticks: none
    //   later than `jobLateMs` after a tick (the glides are over by then);
    // - standing: ticks with the same numbers and no tick bump. No frame;
    // - paused: the jobs waiting, ticks with the same numbers and a tick bump (an owner that
    //   bumps on every daemon tick). No frame;
    // - frozen (the window visible, the parts `frozen`): new numbers and a tick each time. No
    //   frame of motion (no spring runs); a new number lands at once, so one frame per tick
    //   (two on the software renderer, which draws a ring's new arc in two);
    // - hidden: the window hidden, new numbers and ticks. No frame, no spring runs;
    // - minimised: no spring runs. The offscreen platform still draws a minimised window, so
    //   there a new number costs a frame as when frozen (at most one per tick); a real screen
    //   draws none. Skipped (the log says so) where the platform does not minimise.
    // Each state logs "jobs probe <state>: frames N, ticks N, late N, moving N" (moving: 50 ms
    // samples with a part's spring running); the run fails when paused, standing, frozen or
    // hidden draws more than allowed. smoke.ps1 runs it on the GPU after the ordinary walk.
    readonly property int jobTickMs: 1500
    readonly property int jobLateMs: 1100
    property real jobP: 0.2
    property int jobTick: 0
    property bool jobWaiting: false
    property bool jobFrozen: false
    property var jobParts: []
    // The frames one still change (a number landing at once) may cost.
    property int jobFramesPerChange: 1
    property bool jobsCounting: false
    property int jobFrames: 0
    property int jobTicks: 0
    property int jobLate: 0
    property int jobMoving: 0
    property real jobLastTick: 0
    function countJobFrame() {
        jobFrames += 1
        if (jobLastTick > 0 && Date.now() - jobLastTick > jobLateMs)
            jobLate += 1
    }
    function anyJobSpringRunning() {
        return jobParts.some(p => p.motion.fillSpring.running || p.motion.phaseSpring.running)
    }
    Timer {
        id: jobDaemon
        interval: k.jobTickMs
        repeat: true
        // What the next ticks bring: new numbers, and a bump of `tick`.
        property bool newNumbers: true
        property bool bump: true
        onTriggered: {
            // Without new numbers the tick repeats the old ones: nothing changes.
            if (newNumbers)
                k.jobP = Math.min(0.95, k.jobP + 0.05)
            if (bump)
                k.jobTick += 1
            k.jobLastTick = Date.now()
            if (k.jobsCounting)
                k.jobTicks += 1
        }
    }
    Timer {
        id: jobSampler
        interval: 50
        repeat: true
        running: k.jobsCounting
        onTriggered: if (k.anyJobSpringRunning()) k.jobMoving += 1
    }
    // Between the counted states the ticks bring nothing, so a glide never runs into one.
    function jobQuiet() {
        jobDaemon.newNumbers = false
        jobDaemon.bump = false
        return "next"
    }
    function jobPhase(name, newNumbers, bump, ms, verdict) {
        return [
            () => {
                jobDaemon.newNumbers = newNumbers
                jobDaemon.bump = bump
                jobFrames = 0
                jobTicks = 0
                jobLate = 0
                jobMoving = 0
                jobsCounting = true
                return "next"
            },
            ms,
            () => {
                jobsCounting = false
                jobQuiet()
                backend.log("jobs probe " + name + ": frames " + jobFrames + ", ticks " + jobTicks
                            + ", late " + jobLate + ", moving " + jobMoving)
                verdict(jobFrames, jobTicks, jobLate, jobMoving)
                return "next"
            }]
    }
    function jobsProbe() {
        smoke.hangGuard.interval = 180000
        smoke.hangGuard.restart()
        Theme.reducedMotion = false
        Theme.setDark(true, false)
        gallery = galleryComponent.createObject(k)
        gallery.width = 900
        gallery.height = 420
        gallery.scene = "jobs"
        gallery.visible = true
        jobDaemon.start()
        const settle = 1600
        steps = [].concat(
            [settle],
            jobPhase("active", true, true, 6 * jobTickMs, (f, t, late, m) => {
                smoke.check("jobs probe: active, frames while the numbers move (" + f + " frames, " + t + " ticks)", f > 0 && t > 0)
                smoke.check("jobs probe: active, no frame later than " + jobLateMs + " ms after a tick (" + late + ")", late === 0)
            }),
            [jobQuiet, settle],
            jobPhase("standing", false, false, 3 * jobTickMs, (f, t, late, m) => {
                smoke.check("jobs probe: standing numbers, no frame (" + f + ")", f === 0 && m === 0)
            }),
            [() => { jobWaiting = true; return "next" }, settle],
            jobPhase("paused", false, true, 3 * jobTickMs, (f, t, late, m) => {
                smoke.check("jobs probe: paused, no frame though ticks come (" + f + ")", f === 0 && m === 0)
            }),
            [() => { jobFrozen = true; jobWaiting = false; return "next" }, settle],
            jobPhase("frozen", true, true, 3 * jobTickMs, (f, t, late, m) => {
                smoke.check("jobs probe: frozen, no spring runs (" + m + " samples)", m === 0)
                smoke.check("jobs probe: frozen, a new number lands in one still frame per tick, no motion ("
                            + f + " frames, " + t + " ticks)", f <= t * jobFramesPerChange)
            }),
            [() => { jobFrozen = false; return "next" }, settle,
             () => { gallery.visible = false; return "next" }, 300],
            jobPhase("hidden", true, true, 3 * jobTickMs, (f, t, late, m) => {
                smoke.check("jobs probe: window hidden, no frame and no spring (" + f + " frames, " + m + " samples)", f === 0 && m === 0)
            }),
            [() => { gallery.visible = true; gallery.showMinimized(); return "next" }, 300,
             () => {
                if (gallery.visibility === Window.Minimized)
                    return "next"
                backend.log("jobs probe minimised: skipped, the platform (" + Qt.platform.pluginName + ") does not minimise")
                steps.splice(0, 3)
                return "next"
            }],
            jobPhase("minimised", true, true, 3 * jobTickMs, (f, t, late, m) => {
                smoke.check("jobs probe: window minimised, no spring runs (" + m + " samples)", m === 0)
                smoke.check("jobs probe: window minimised, at most one still frame per tick ("
                            + f + " frames, " + t + " ticks)", f <= t * jobFramesPerChange)
            }),
            [() => {
                jobDaemon.stop()
                gallery.visible = false
                smoke.finish()
                return "next"
            }])
        next()
    }
    Component {
        id: jobsScene
        Item {
            id: jobsRoot
            Component.onCompleted: k.jobParts = [knownLine, unknownLine, knownRing, unknownRing, knownPill, unknownPill]
            Binding {
                target: k
                property: "jobFramesPerChange"
                // The software renderer draws a ring's new arc in two frames (measured
                // 12.12.2026: one per change with the rings hidden or on the GPU).
                value: jobsRoot.GraphicsInfo.api === GraphicsInfo.Software ? 2 : 1
            }
            Surface {
                anchors.fill: parent
                role: "surface"
            }
            Column {
                x: 24
                y: 24
                spacing: 24
                ProgressLine {
                    id: knownLine
                    width: Theme.paneFixedLarge
                    progress: k.jobP
                    tick: k.jobTick
                    waiting: k.jobWaiting
                    frozen: k.jobFrozen
                }
                ProgressLine {
                    id: unknownLine
                    width: Theme.paneFixedLarge
                    progress: -1
                    tick: k.jobTick
                    waiting: k.jobWaiting
                    frozen: k.jobFrozen
                }
                Row {
                    spacing: 24
                    CircularProgress {
                        id: knownRing
                        progress: k.jobP
                        tick: k.jobTick
                        waiting: k.jobWaiting
                        frozen: k.jobFrozen
                    }
                    CircularProgress {
                        id: unknownRing
                        progress: -1
                        tick: k.jobTick
                        waiting: k.jobWaiting
                        frozen: k.jobFrozen
                    }
                }
                PlayPill {
                    id: knownPill
                    mode: "job"
                    label: k.jobWaiting ? k.waitingText : k.percentText(k.jobP)
                    progress: k.jobP
                    tick: k.jobTick
                    waiting: k.jobWaiting
                    frozen: k.jobFrozen
                }
                PlayPill {
                    id: unknownPill
                    mode: "job"
                    label: qsTrId("install.state.saves")
                    progress: -1
                    tick: k.jobTick
                    waiting: k.jobWaiting
                    frozen: k.jobFrozen
                }
            }
        }
    }

    // A caption over a part in the gallery (the state's name: test data, not the window's text).
    component Caption: M3Text {
        role: "labelSmall"
        color: Theme.contentSurfaceVariant
    }

    // Lines and rings: every state, at three widths, in the theme tone and on a dark "art".
    Component {
        id: linesScene
        Item {
            id: linesRoot
            readonly property var states: [
                { name: "0", p: 0 }, { name: "34", p: 0.34 }, { name: "100", p: 1 },
                { name: "unknown", p: -1 }, { name: "waiting 50", p: 0.5, waiting: true },
                { name: "failed 60", p: 0.6, failed: true }]
            Surface {
                anchors.fill: parent
                role: "surface"
            }
            Column {
                x: 24
                y: 24
                spacing: 18
                Repeater {
                    // "island": the light island of the game page, dark ink on light art.
                    model: ["theme", "art", "island"]
                    delegate: Rectangle {
                        id: toneBox
                        required property string modelData
                        readonly property string tone: modelData === "theme" ? "theme" : "art"
                        readonly property color ink: modelData === "island" ? Theme.darkSurface : Theme.darkContentSurface
                        readonly property color quiet: modelData === "art" ? Theme.darkContentSurfaceVariant
                                                     : modelData === "island" ? Theme.darkSurface : Theme.contentSurfaceVariant
                        width: 1352
                        height: 440
                        radius: Theme.cornerLarge
                        color: modelData === "art" ? Theme.darkSurface
                             : modelData === "island" ? Theme.darkContentSurface : Theme.surfaceContainerLow
                        Caption {
                            x: 16
                            y: 8
                            text: "tone " + toneBox.modelData
                            color: toneBox.quiet
                        }
                        Grid {
                            x: 16
                            y: 36
                            columns: 6
                            columnSpacing: 24
                            rowSpacing: 14
                            Repeater {
                                model: 6 * 4
                                delegate: Column {
                                    id: cell
                                    required property int index
                                    readonly property var st: linesRoot.states[index % 6]
                                    readonly property int row: Math.floor(index / 6)
                                    spacing: 6
                                    width: 200
                                    Caption {
                                        text: cell.st.name + (cell.row < 3 ? "  w" + [80, 140, 200][cell.row] : "  ring")
                                        color: toneBox.quiet
                                    }
                                    ProgressLine {
                                        visible: cell.row < 3
                                        width: [80, 140, 200][Math.min(2, cell.row)]
                                        tone: toneBox.tone
                                        contentArt: toneBox.ink
                                        progress: cell.st.p
                                        waiting: cell.st.waiting === true
                                        failed: cell.st.failed === true
                                    }
                                    Row {
                                        visible: cell.row === 3
                                        spacing: 12
                                        CircularProgress {
                                            size: Theme.railJobRing
                                            tone: toneBox.tone
                                            contentArt: toneBox.ink
                                            progress: cell.st.p
                                            waiting: cell.st.waiting === true
                                            failed: cell.st.failed === true
                                        }
                                        CircularProgress {
                                            size: Theme.space500
                                            tone: toneBox.tone
                                            contentArt: toneBox.ink
                                            progress: cell.st.p
                                            waiting: cell.st.waiting === true
                                            failed: cell.st.failed === true
                                        }
                                    }
                                }
                            }
                        }
                        // The line as it stands at full widths: the downloads panel and under Play.
                        Column {
                            x: 16
                            y: 330
                            spacing: 14
                            ProgressLine {
                                width: Theme.paneFixedLarge - 2 * Theme.space150
                                tone: toneBox.tone
                                contentArt: toneBox.ink
                                progress: 0.34
                            }
                            ProgressLine {
                                width: 900
                                tone: toneBox.tone
                                contentArt: toneBox.ink
                                progress: 0.62
                            }
                            ProgressLine {
                                width: 900
                                tone: toneBox.tone
                                contentArt: toneBox.ink
                                progress: 0.62
                                waiting: true
                            }
                        }
                    }
                }
            }
        }
    }

    // Play in every mode, in the theme tone and on art.
    Component {
        id: pillsScene
        Item {
            id: pillsRoot
            readonly property var modes: [
                { mode: "download", label: qsTrId("game.download") },
                { mode: "connect", label: k.connectText },
                { mode: "job", p: 0.34, label: k.percentText(0.34) },
                { mode: "job", p: 0.82, label: k.percentText(0.82) },
                { mode: "job", p: 0.1, waiting: true, label: k.waitingText },
                { mode: "job", p: -1, label: qsTrId("install.state.saves") },
                { mode: "failed", label: k.retryText },
                { mode: "play", label: qsTrId("game.play") }]
            Surface {
                anchors.fill: parent
                role: "surface"
            }
            Row {
                x: 24
                y: 24
                spacing: 24
                Repeater {
                    // "island": the light island of the game page, dark ink on light art.
                    model: ["theme", "art", "island"]
                    delegate: Rectangle {
                        id: box
                        required property string modelData
                        readonly property string tone: modelData === "theme" ? "theme" : "art"
                        readonly property color ink: modelData === "island" ? Theme.darkSurface : Theme.darkContentSurface
                        width: 514
                        height: 712
                        radius: Theme.cornerLarge
                        color: modelData === "art" ? Theme.darkSurface
                             : modelData === "island" ? Theme.darkContentSurface : Theme.surfaceContainerLow
                        Column {
                            x: 16
                            y: 16
                            spacing: 12
                            Repeater {
                                model: pillsRoot.modes
                                delegate: Row {
                                    id: prow
                                    required property var modelData
                                    spacing: 12
                                    PlayPill {
                                        mode: prow.modelData.mode
                                        label: prow.modelData.label
                                        progress: prow.modelData.p === undefined ? 0 : prow.modelData.p
                                        waiting: prow.modelData.waiting === true
                                        tone: box.tone
                                        contentArt: box.ink
                                    }
                                    IconButton {
                                        visible: prow.modelData.mode === "job"
                                        size: Theme.space700
                                        variant: box.tone === "art" ? "art" : "tonal"
                                        contentArt: box.ink
                                        icon: prow.modelData.waiting ? "download" : "pause"
                                    }
                                    IconButton {
                                        visible: prow.modelData.mode === "job"
                                        size: Theme.space700
                                        variant: box.tone === "art" ? "art" : "tonal"
                                        contentArt: box.ink
                                        icon: "close"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // A group of drive cards in a dialog 560 wide: one or two in a row, three and more in a
    // column, one of them without room, the first chosen and focused.
    Component {
        id: choicesScene
        Item {
            Surface {
                anchors.fill: parent
                role: "surfaceContainer"
            }
            Surface {
                id: dialogBox
                x: 40
                y: 24
                width: 560
                height: parent.height - 48
                role: "surfaceContainerHigh"
                radius: Theme.cornerExtraLarge
                M3Text {
                    x: 24
                    y: 24
                    role: "titleSmall"
                    text: k.whereText
                }
                Flow {
                    id: group
                    x: 24
                    y: 60
                    width: 512
                    spacing: Theme.space100
                    readonly property bool column: k.choiceCount >= 3
                    readonly property real cardWidth: column ? width : (width - (k.choiceCount - 1) * spacing) / k.choiceCount
                    // Side by side, the cards share the tallest one's height.
                    readonly property real rowHeight: {
                        let h = 0
                        for (const c of k.cardsIn(group))
                            h = Math.max(h, c.implicitHeight)
                        return h
                    }
                    Repeater {
                        model: k.choiceCount
                        delegate: ChoiceCard {
                            id: drive
                            required property int index
                            readonly property bool full: index === 1 && k.choiceCount > 1
                            width: group.cardWidth
                            height: group.column ? implicitHeight : group.rowHeight
                            title: ["D:", "C:", "E:", "F:", "G:"][index]
                            selected: index === 0
                            available: !full
                            supporting: full ? "" : k.roomText((120 + 380 * index) * k.gb, (75 + 380 * index) * k.gb)
                            note: full ? k.shortText(8 * k.gb) : ""
                            Item {
                                width: parent.width
                                height: Theme.downloadBarHeight
                                // The drive's bar: taken, this game, free (outlineVariant: it
                                // must not vanish on a chosen card's secondaryContainer).
                                Rectangle {
                                    width: parent.width
                                    height: parent.height
                                    radius: height / 2
                                    color: Theme.outlineVariant
                                }
                                Rectangle {
                                    width: parent.width * (drive.full ? 0.96 : 0.45)
                                    height: parent.height
                                    radius: height / 2
                                    color: Theme.outline
                                }
                                Rectangle {
                                    x: parent.width * (drive.full ? 0.96 : 0.45) + Theme.progressGap
                                    width: Math.max(0, parent.width * (drive.full ? 0.04 : 0.15) - Theme.progressGap)
                                    height: parent.height
                                    radius: height / 2
                                    color: Theme.tertiary
                                }
                            }
                        }
                    }
                }
            }
            Component.onCompleted: {
                Theme.keyboard = true
                k.cardsIn(group)[0].forceActiveFocus()
            }
            Component.onDestruction: Theme.keyboard = false
        }
    }

    // Three rails side by side at the window's height, in the form asked for: Downloads with a
    // ring and a count, with a failure, all done.
    Component {
        id: railScene
        Item {
            Surface {
                anchors.fill: parent
                role: "surfaceContainer"
            }
            Row {
                height: parent.height
                spacing: Theme.space300
                Repeater {
                    model: [{ count: 2, p: 0.34, failed: 0, done: false }, { count: 1, p: 0.6, failed: 1, done: false },
                            { count: 0, p: 1, failed: 0, done: true }]
                    delegate: NavRail {
                        required property var modelData
                        height: parent.height
                        expanded: k.railExpanded
                        destinations: [{ icon: "stadia_controller", label: qsTrId("nav.library") },
                                       { icon: "cloud_sync", label: qsTrId("nav.saves") }]
                        continueShown: true
                        continueTitle: "Zinnia Falls"
                        jobsShown: true
                        jobsCount: modelData.count
                        jobsProgress: modelData.p
                        jobsFailed: modelData.failed
                        jobsDone: modelData.done
                        jobsTitle: qsTrId("downloads.title")
                        jobsLabel: modelData.failed > 0 ? qsTrId("install.state.failed") : k.summaryText(Math.max(1, modelData.count), modelData.p)
                        jobsTip: qsTrId("downloads.title")
                    }
                }
            }
        }
    }

    // The side pane at the window's width: beside the content when there is room, over it
    // otherwise. The content is a stand-in grid that lays out in what the pane leaves.
    Component {
        id: paneScene
        Item {
            id: ps
            Surface {
                anchors.fill: parent
                role: "surfaceContainer"
            }
            Surface {
                width: 96
                height: parent.height
                role: "surfaceContainer"
            }
            Item {
                id: content
                x: 96
                width: ps.width - 96 - sp.pushWidth
                height: ps.height
                Surface {
                    anchors.fill: parent
                    role: "surface"
                    radius: Theme.cornerLarge
                }
                Grid {
                    x: Theme.paneMargin
                    y: Theme.paneMargin
                    columns: Math.max(1, Math.floor((content.width - 2 * Theme.paneMargin + Theme.gridGap) / (180 + Theme.gridGap)))
                    spacing: Theme.gridGap
                    Repeater {
                        model: 12
                        delegate: Surface {
                            width: 180
                            height: 240
                            radius: Theme.cornerLarge
                            role: "surfaceContainerHigh"
                        }
                    }
                }
            }
            SidePane {
                id: sp
                x: 96
                width: ps.width - 96
                height: ps.height
                windowWidth: ps.width
                scrimLeading: 96
                title: qsTrId("downloads.title")
                open: true
                Column {
                    x: Theme.space300
                    y: Theme.space300
                    width: sp.paneWidth - 2 * Theme.space300
                    spacing: Theme.space200
                    M3Text {
                        role: "titleLarge"
                        text: qsTrId("downloads.title") + (sp.pushes ? "  (push)" : "  (over)")
                    }
                    Repeater {
                        model: [{ t: "Zinnia Falls", p: 0.34, s: k.percentText(0.34) },
                                { t: "Hollow Pier", p: 0, w: true, s: k.waitingText },
                                { t: "Old Tram", p: 0.6, f: true, s: qsTrId("install.state.failed") }]
                        delegate: Column {
                            required property var modelData
                            width: parent.width
                            spacing: Theme.space50
                            M3Text {
                                role: "titleSmall"
                                text: modelData.t
                            }
                            M3Text {
                                role: "bodySmall"
                                text: modelData.s
                                color: modelData.f ? Theme.error : Theme.contentSurfaceVariant
                            }
                            ProgressLine {
                                width: parent.width
                                progress: modelData.p
                                waiting: modelData.w === true
                                failed: modelData.f === true
                            }
                        }
                    }
                }
            }
            Snackbar {
                x: 96 + Theme.paneMargin
                y: ps.height - height - Theme.space300
                Component.onCompleted: show(qsTrId("install.done.install").arg("Zinnia Falls"), "download_done", qsTrId("game.play"))
            }
        }
    }

    // The danger button, the snackbar with an action and a sticky one, the menu with a note.
    Component {
        id: miscScene
        Item {
            Surface {
                anchors.fill: parent
                role: "surface"
            }
            Row {
                x: 24
                y: 24
                spacing: Theme.space100
                Button {
                    variant: "text"
                    label: qsTrId("launch.close")
                }
                Button {
                    variant: "danger"
                    label: qsTrId("game.uninstall_confirm.delete")
                }
                Button {
                    variant: "filled"
                    label: qsTrId("game.download")
                }
            }
            Snackbar {
                x: 24
                y: 100
                Component.onCompleted: show(qsTrId("install.done.install").arg("Zinnia Falls"), "download_done", qsTrId("game.play"))
            }
            Snackbar {
                x: 24
                y: 170
                closeTip: qsTrId("launch.close")
                Component.onCompleted: show(qsTrId("install.error.no_space").arg("Zinnia Falls"), "info", k.pickDriveText, true)
            }
            Menu {
                anchors.fill: parent
                items: [{ label: qsTrId("game.play"), icon: "play_arrow" },
                        { label: qsTrId("game.menu.check_files"), icon: "check", enabled: false, note: k.waitJobText, group: "disk" },
                        { label: qsTrId("game.menu.uninstall"), icon: "delete", danger: true, group: "disk" }]
                Component.onCompleted: show(24, 260)
            }
        }
    }
}
