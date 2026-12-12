import QtQuick
import QtQuick.Shapes

// M3 Expressive circular progress for a long job: the rail's Downloads ring and the ring
// around a card's pause button. (LoadingIndicator is a morph for a short wait, not this.)
// The same rules as ProgressLine: from twelve o'clock the fill, a gap, the rest of the track
// and a stop dot at the track's end in the fill's colour; tones "theme" and "art"; `waiting`
// in `outline`, `failed` in `error`; an unknown size is a third of a turn that moves half a
// turn on each `tick`; motion only toward a new number, none while hidden, `frozen` or with
// less motion. The stroke is Theme.downloadBarHeight thick, as the line.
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
    property color contentArtQuiet: Theme.darkContentSurfaceVariant
    property bool frozen: false

    readonly property real unknownShare: 1 / 3
    readonly property bool unknown: progress < 0
    readonly property bool art: tone === "art"
    readonly property bool still: Theme.reducedMotion || frozen || !visible || !Window.window
                                  || !Window.window.visible || Window.window.visibility === Window.Minimized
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
    }
    ColourSpring {
        id: fillTone
        key: ring.failed ? "failed" : ring.waiting ? "waiting" : "active"
        colourOf: k => k === "failed" ? Theme.error
                     : k === "waiting" ? (ring.art ? ring.contentArtQuiet : Theme.outline)
                     : (ring.art ? ring.contentArt : Theme.primary)
    }
    ColourSpring {
        id: trackTone
        key: ring.tone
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
    readonly property bool fullUnknown: unknown && Theme.reducedMotion
    readonly property real sweepDeg: fullUnknown ? 360 : unknown ? 360 * unknownShare : 360 * motion.fill
    // Where the fill (or the unknown segment) starts: twelve o'clock, or turning with ticks.
    readonly property real startDeg: unknown && !fullUnknown ? -90 + 180 * motion.phase : -90
    readonly property bool fillShown: sweepDeg >= 0.5
    readonly property real trackStart: fillShown ? startDeg + sweepDeg + gapDeg : startDeg
    // The track's sweep: to the start again, a gap short of it (two gaps with a fill).
    readonly property real trackSweep: fillShown ? 360 - sweepDeg - 2 * gapDeg : 360 - gapDeg
    readonly property bool trackShown: !fullUnknown && trackSweep > 1
    // The stop dot sits on the track's end (no dot for an unknown size).
    readonly property real dotDeg: trackStart + trackSweep
    readonly property bool dotShown: !unknown && trackShown && trackSweep > 2 * gapDeg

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
    Rectangle {
        width: Theme.progressStopDot
        height: width
        radius: width / 2
        x: ring.cx + ring.r * Math.cos(ring.dotDeg * Math.PI / 180) - width / 2
        y: ring.cy + ring.r * Math.sin(ring.dotDeg * Math.PI / 180) - height / 2
        color: ring.fillColour
        visible: ring.dotShown
    }
}
