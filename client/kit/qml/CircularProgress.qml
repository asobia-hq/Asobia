import QtQuick
import QtQuick.Shapes

// M3 Expressive circular progress for a long job: the rail's Downloads ring and the ring
// around a card's pause button. (LoadingIndicator is a morph for a short wait, not this.)
// The same rules as ProgressLine: from twelve o'clock the fill, a gap and the rest of the
// track (no stop dot: M3 gives the circular indicator none); tones "theme" and "art";
// `waiting` in `outline`, `failed` in `error` (on art as the line); an unknown size is a third
// of a turn that moves half a turn on each `tick` (with less motion it stands centred on
// twelve o'clock); motion only toward a new number, none while hidden, `frozen` or with less
// motion. The stroke is Theme.downloadBarHeight thick, as the line.
//
// Standing alone it is a progress bar for screen readers (`label`, the value in percent);
// inside a button set `standalone: false`: it only draws, the button says what it is.
Item {
    id: ring

    property real size: Theme.railJobRing
    property real progress: 0
    property int tick: 0
    property string tone: "theme"
    property bool waiting: false
    property bool failed: false
    property string label: ""
    property bool standalone: true
    property color contentArt: Theme.darkContentSurface
    property bool frozen: false

    readonly property real unknownShare: 1 / 3
    readonly property bool unknown: progress < 0
    readonly property bool art: tone === "art"
    readonly property bool hidden: frozen || !visible || !Window.window || !Window.window.visible
                                   || Window.window.visibility === Window.Minimized
    readonly property bool still: Theme.reducedMotion || hidden
    readonly property alias motion: motion
    readonly property color fillColour: fillTone.value
    readonly property color trackColour: trackTone.value

    readonly property real value: unknown ? 0 : Math.round(Math.max(0, Math.min(1, progress)) * 100)
    readonly property real minimumValue: 0
    readonly property real maximumValue: 100

    implicitWidth: size
    implicitHeight: size
    Accessible.role: standalone ? Accessible.ProgressBar : Accessible.NoRole
    Accessible.name: label
    Accessible.ignored: !standalone

    ProgressMotion {
        id: motion
        progress: ring.progress
        tick: ring.tick
        still: ring.still
        resting: ring.waiting || ring.failed
    }
    ColourSpring {
        id: fillTone
        key: ring.failed ? "failed" : ring.waiting ? "waiting" : "active"
        still: ring.hidden
        colourOf: k => k === "failed" ? (ring.art ? Theme.artErrorFor(ring.contentArt) : Theme.error)
                     : k === "waiting" ? (ring.art ? Theme.alpha(ring.contentArt, Theme.artWaitingOpacity) : Theme.outline)
                     : (ring.art ? ring.contentArt : Theme.primary)
    }
    ColourSpring {
        id: trackTone
        key: ring.tone
        still: ring.hidden
        colourOf: k => k === "art" ? Theme.alpha(ring.contentArt, Theme.artTrackOpacity) : Theme.secondaryContainer
    }

    // ---- geometry, in degrees clockwise from three o'clock (PathAngleArc)
    readonly property real thickness: Theme.downloadBarHeight
    readonly property real r: Math.max(0, (Math.min(width, height) - thickness) / 2)
    readonly property real cx: width / 2
    readonly property real cy: height / 2
    // The round caps reach half the stroke past each end: the gap between two arcs is the
    // token plus one stroke, as an angle.
    readonly property real gapDeg: r > 0 ? (Theme.progressGap + thickness) / r * 180 / Math.PI : 0
    readonly property bool stillUnknown: unknown && Theme.reducedMotion
    readonly property real sweepDeg: unknown ? 360 * unknownShare : 360 * motion.fill
    // Where the fill (or the unknown segment) starts: twelve o'clock, or turning with ticks;
    // with less motion the segment stands centred on twelve o'clock (a known fill never does).
    readonly property real startDeg: stillUnknown ? -90 - sweepDeg / 2
                                   : unknown ? -90 + 180 * motion.phase : -90
    readonly property bool fillShown: sweepDeg >= 0.5
    readonly property real trackStart: fillShown ? startDeg + sweepDeg + gapDeg : startDeg
    // The track's sweep: to the start again, a gap short of it (two gaps with a fill).
    readonly property real trackSweep: fillShown ? 360 - sweepDeg - 2 * gapDeg : 360 - gapDeg
    readonly property bool trackShown: trackSweep > 1

    Shape {
        anchors.fill: parent
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
            strokeColor: ring.trackShown ? ring.trackColour : "transparent"
            strokeWidth: ring.thickness
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            PathAngleArc {
                centerX: ring.cx
                centerY: ring.cy
                radiusX: ring.r
                radiusY: ring.r
                startAngle: ring.trackStart
                sweepAngle: ring.trackShown ? ring.trackSweep : 0
            }
        }
        ShapePath {
            strokeColor: ring.fillShown ? ring.fillColour : "transparent"
            strokeWidth: ring.thickness
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            PathAngleArc {
                centerX: ring.cx
                centerY: ring.cy
                radiusX: ring.r
                radiusY: ring.r
                startAngle: ring.startDeg
                sweepAngle: ring.fillShown ? Math.min(359.9, ring.sweepDeg) : 0
            }
        }
    }
}
