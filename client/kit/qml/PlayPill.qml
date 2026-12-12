import QtQuick
import QtQuick.Shapes

// The game page's Play that becomes the download itself and then Play again: the kit
// Button's medium size (56 px, full round, the Expressive press morph) with five modes.
//
// | mode       | look                                              | the owner's `clicked` |
// | "download" | filled `primary`, `download` and the label        | the Download dialog   |
// | "connect"  | filled, `link` and the label (an Epic game before Epic is connected) | sign in |
// | "job"      | tonal, filled inside up to `progress`, the label  | the downloads panel   |
// | "failed"   | `errorContainer`, `refresh` and the label         | try again (or the fix)|
// | "play"     | filled `primary`, `play_arrow` and the label      | play                  |
//
// The kit knows no words: the owner gives `label` ("Downloading · 34 %", "Play") and the
// name screen readers hear (`accessibleName`, the action first). In "job" a progress bar
// inside tells the value. The label is drawn twice: once cut to the fill in the fill's
// content colour, once cut to the rest in the track's, so it reads across both.
//
// - As wide as its label, like the kit Button, never wider than Theme.playPillMaxWidth (a
//   longer label ends in an ellipsis). In "job" never narrower than `minWidth`, so the
//   percentages do not make it twitch; outside a job that floor left an empty stretch after a
//   short label ("Play", the author, 12.12.2026). Its width follows the label on a spatial
//   spring, its colours on effects springs, the fill on progressGlide (kit ProgressMotion:
//   only toward a new number). Digits are tabular, so a percentage does not shift.
// - After every change of mode it takes no press for Theme.pillTapGuard ms: a double click
//   on Download does not open the panel, a click at the very moment it is done does not start
//   the game.
// - From "job" to "play" it squeezes once (spatialFast); with less motion it does not.
//   Hidden, minimised or `frozen`: every change lands at once, colours too.
// - An unknown size: a third of the pill that moves to the other end on each `tick`; with
//   less motion it stands in the middle (neither empty nor done).
// - `tone` "art": on the game page in its banner's colour, the job's fill is `contentArt`
//   (waiting: the same at Theme.artWaitingOpacity) and its track the same at
//   Theme.artTrackOpacity; what stands on the fill is the art's own surface (worked out from
//   `contentArt`, Theme.artSurfaceFor). The track is solid there (the art's surface with the
//   content colour over it at Theme.artTrackOpacity), never see-through: the label on it must
//   read on the lightest hero (the design review, 12.12.2026: 3.6:1 on a see-through track).
//   The other modes keep their roles.
// - `actionIcon` replaces the icon of "download" and "failed" when the owner's action is not a
//   plain download or Try again (a drive to pick, a folder, a sign-in).
Item {
    id: pill

    property string mode: "download"
    property string label: ""
    property string accessibleName: label
    // "job": 0..1, below 0 the size is not known; `tick` bumped per daemon tick.
    property real progress: 0
    property int tick: 0
    // "job": queued, paused or waiting (the fill in `outline`).
    property bool waiting: false
    property string tone: "theme"
    property color contentArt: Theme.darkContentSurface
    // What stands on the job's fill in tone "art": the surface `contentArt` stands on (dark
    // under light ink, light under the light island's dark ink).
    property color artSurface: Theme.artSurfaceFor(contentArt)
    property bool frozen: false
    // The icon of "play": `play_arrow`, or what the game does now (the owner's: starting,
    // playing, saving a copy).
    property string playIcon: "play_arrow"
    property string actionIcon: ""
    // In "job" never narrower than this (a smaller copy, as the top bar's, sets 0).
    property real minWidth: Theme.playPillMinWidth
    readonly property bool hovered: hover.hovered
    readonly property bool pressed: tap.pressed
    readonly property bool guarded: guard.running
    readonly property bool job: mode === "job"
    readonly property bool art: tone === "art"
    readonly property alias motion: motion
    readonly property alias progressItem: progressItem
    // The colours on screen now (the smoke test reads them).
    readonly property color containerColour: container.value
    readonly property color fillColour: fillTone.value
    readonly property color contentColour: content.value
    readonly property color fillContentColour: fillContent.value
    signal clicked()

    readonly property string icon: mode === "download" ? (actionIcon !== "" ? actionIcon : "download")
                                 : mode === "connect" ? "link"
                                 : mode === "failed" ? (actionIcon !== "" ? actionIcon : "refresh")
                                 : mode === "play" ? playIcon : ""
    readonly property real leading: Theme.space300
    readonly property real trailing: Theme.space300
    readonly property real iconSize: Theme.iconMedium
    readonly property real iconRoom: icon !== "" ? iconSize + Theme.space100 : 0
    readonly property real needed: Math.min(Theme.playPillMaxWidth, Math.max(pill.job ? pill.minWidth : 0,
                                            Math.ceil(leading + iconRoom + measure.implicitWidth + trailing)))
    // The room the label has at the width the pill is heading to (the drawn copies elide to it).
    readonly property real labelRoom: Math.max(0, needed - leading - iconRoom - trailing)
    readonly property bool hidden: frozen || !visible || !Window.window || !Window.window.visible
                                   || Window.window.visibility === Window.Minimized
    readonly property bool still: Theme.reducedMotion || hidden

    implicitHeight: Theme.space700
    implicitWidth: grow.value
    width: implicitWidth
    height: implicitHeight
    scale: squeeze.value
    activeFocusOnTab: enabled
    Accessible.role: Accessible.Button
    Accessible.name: accessibleName
    Accessible.onPressAction: pill.press()

    function press() {
        if (!enabled || guard.running)
            return
        clicked()
    }

    property string _lastMode: mode
    onModeChanged: {
        if (_lastMode === "job" && mode === "play" && !still)
            squeeze.from(Theme.playPillSqueeze, 0)
        _lastMode = mode
        guard.restart()
    }
    Timer {
        id: guard
        interval: Theme.pillTapGuard
    }

    ProgressMotion {
        id: motion
        progress: pill.progress
        tick: pill.tick
        still: pill.still
        resting: !pill.job || pill.waiting
    }
    // The fill: from the start up to the progress, or for an unknown size a third of the
    // width that moves to the other end on each tick (with less motion it stands in the middle).
    readonly property bool unknown: progress < 0
    readonly property real fillWidth: !job ? 0 : unknown ? width / 3 : motion.fill * width
    readonly property real fillX: job && unknown ? (width - fillWidth) * (Theme.reducedMotion ? 0.5 : motion.sweep) : 0
    Spring {
        id: grow
        motion: "spatialDefault"
        epsilon: 0.5
        target: pill.needed
        still: pill.still
    }
    Spring {
        id: squeeze
        motion: "spatialFast"
        epsilon: 0.001
        target: 1
    }
    Spring {
        id: corner
        motion: "spatialFast"
        epsilon: 0.05
        target: tap.pressed ? Theme.cornerLarge : pill.height / 2
    }

    // ---- colours: the container (the track in "job"), the job's fill, and what stands on each
    readonly property string colourKey: !enabled ? "disabled" : job ? (waiting ? "waiting" : "job") : mode === "failed" ? "failed" : "filled"
    ColourSpring {
        id: container
        key: pill.colourKey + pill.tone
        still: pill.hidden
        colourOf: k => k.startsWith("disabled") ? Theme.alpha(Theme.contentSurface, Theme.disabledContainerOpacity)
                     : k.startsWith("failed") ? Theme.errorContainer
                     : k.startsWith("job") || k.startsWith("waiting")
                       ? (pill.art ? Theme.over(pill.artSurface, pill.contentArt, Theme.artTrackOpacity) : Theme.secondaryContainer)
                     : Theme.primary
    }
    ColourSpring {
        id: content
        key: pill.colourKey + pill.tone
        still: pill.hidden
        colourOf: k => k.startsWith("disabled") ? Theme.alpha(Theme.contentSurface, Theme.disabledOpacity)
                     : k.startsWith("failed") ? Theme.contentErrorContainer
                     : k.startsWith("job") || k.startsWith("waiting")
                       ? (pill.art ? pill.contentArt : Theme.contentSecondaryContainer)
                     : Theme.contentPrimary
    }
    ColourSpring {
        id: fillTone
        key: (pill.waiting ? "waiting" : "job") + pill.tone
        still: pill.hidden
        colourOf: k => k.startsWith("waiting") ? (pill.art ? Theme.over(pill.artSurface, pill.contentArt, Theme.artWaitingOpacity) : Theme.outline)
                     : (pill.art ? pill.contentArt : Theme.primary)
    }
    ColourSpring {
        id: fillContent
        key: (pill.waiting ? "waiting" : "job") + pill.tone
        still: pill.hidden
        colourOf: k => pill.art ? pill.artSurface : k.startsWith("waiting") ? Theme.surface : Theme.contentPrimary
    }

    Shape {
        anchors.fill: parent
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
            strokeWidth: -1
            strokeColor: "transparent"
            fillColor: pill.containerColour
            PathRectangle {
                width: pill.width
                height: pill.height
                radius: corner.value
            }
        }
    }
    // The job's fill: a pill of its own from the start (or an unknown size's segment), round at
    // both ends, so its edge is never a hard cut (the design review, 12.12.2026). Its label's
    // copy is cut to it.
    Item {
        id: fillClip
        x: pill.fillX
        width: pill.fillWidth
        height: pill.height
        clip: true
        visible: pill.job && width >= 0.5
        Rectangle {
            width: fillClip.width
            height: pill.height
            radius: Math.min(corner.value, width / 2)
            color: pill.fillColour
            antialiasing: true
        }
        // The label's copy on the fill.
        M3Text {
            x: pill.leading + pill.iconRoom - fillClip.x
            width: pill.labelRoom
            anchors.verticalCenter: parent.verticalCenter
            role: "titleMedium"
            emphasized: true
            text: pill.label
            elide: Text.ElideRight
            color: pill.fillContentColour
            font.features: ({ "tnum": 1 })
        }
    }
    StateLayer {
        radius: corner.value
        color: pill.contentColour
        hovered: hover.hovered && pill.enabled
        pressed: tap.pressed
        focused: pill.activeFocus && Theme.keyboard
        pressX: tap.point.pressPosition.x
        pressY: tap.point.pressPosition.y
    }
    Icon {
        x: pill.leading
        anchors.verticalCenter: parent.verticalCenter
        visible: pill.icon !== ""
        name: pill.icon
        size: pill.iconSize
        filled: true
        color: pill.contentColour
    }
    // The label on the container; in "job" on the track only, cut where the fill is (before
    // and after it: an unknown size's segment can stand in the middle).
    Repeater {
        model: pill.job ? 2 : 1
        delegate: Item {
            id: restClip
            required property int index
            readonly property bool afterFill: !pill.job || index === 1
            x: !pill.job ? 0 : afterFill ? pill.fillX + pill.fillWidth : 0
            width: !pill.job ? pill.width : afterFill ? Math.max(0, pill.width - x) : pill.fillX
            height: pill.height
            // Also outside "job": while the width catches up with a longer label, the label
            // stays inside the pill.
            clip: true
            visible: width >= 0.5
            M3Text {
                x: pill.leading + pill.iconRoom - restClip.x
                width: pill.labelRoom
                anchors.verticalCenter: parent.verticalCenter
                role: "titleMedium"
                emphasized: true
                text: pill.label
                elide: Text.ElideRight
                color: pill.contentColour
                font.features: ({ "tnum": 1 })
            }
        }
    }
    // Measures the label for the width (the drawn copies are cut).
    M3Text {
        id: measure
        visible: false
        role: "titleMedium"
        emphasized: true
        text: pill.label
        font.features: ({ "tnum": 1 })
    }
    // The value for screen readers while it is a download.
    Item {
        id: progressItem
        anchors.fill: parent
        visible: pill.job
        readonly property real value: pill.unknown ? 0 : Math.round(Math.max(0, Math.min(1, pill.progress)) * 100)
        readonly property real minimumValue: 0
        readonly property real maximumValue: 100
        Accessible.role: Accessible.ProgressBar
        Accessible.name: pill.label
    }
    FocusRing {
        targetRadius: corner.value
        shown: pill.activeFocus && Theme.keyboard
    }
    HoverHandler {
        id: hover
        enabled: pill.enabled
        cursorShape: Qt.PointingHandCursor
    }
    TapHandler {
        id: tap
        enabled: pill.enabled
        gesturePolicy: TapHandler.ReleaseWithinBounds
        onTapped: pill.press()
    }
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
            pill.press()
            event.accepted = true
        }
    }
}
