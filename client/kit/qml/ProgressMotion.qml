import QtQuick

// How a download's progress moves, shared by ProgressLine, CircularProgress and PlayPill.
// Nothing runs free: the fill glides to each new number the daemon sends on the
// progressGlide spring and stops there, and a download of unknown size moves its segment
// only when the owner bumps `tick` (once per daemon tick): the segment's target jumps to the
// other end and the segment glides there. No tick, no frame.
//
// `still` (less motion, a hidden or minimised window, an owner that is not shown, or the
// owner's `frozen`): every change lands at once, without a single frame of motion.
QtObject {
    id: m

    // 0..1; below 0 the size is not known.
    property real progress: 0
    property int tick: 0
    property bool still: false
    // The job stands (queued, paused, waiting, failed): a tick moves nothing, so an owner that
    // bumps `tick` on every daemon tick still draws no frame while it stands.
    property bool resting: false
    readonly property bool unknown: progress < 0
    // The fill, 0..1 (0 while the size is unknown).
    readonly property real fill: Math.max(0, Math.min(1, fillSpring.value))
    // The unknown-size segment: one more for each tick; a line goes from one end to the
    // other per step (`sweep`), a ring half a turn.
    readonly property real phase: phaseSpring.value
    // The segment's place along a line, 0 (start) to 1 (end), back and forth per step.
    readonly property real sweep: {
        const f = ((phase % 2) + 2) % 2
        return f <= 1 ? f : 2 - f
    }

    onTickChanged: {
        if (!unknown || resting)
            return
        phaseSpring.target = Math.round(phaseSpring.target) + 1
    }
    onStillChanged: {
        if (still) {
            fillSpring.snap()
            phaseSpring.snap()
        }
    }

    property Spring fillSpring: Spring {
        motion: "progressGlide"
        epsilon: 0.0005
        target: m.unknown ? 0 : Math.max(0, Math.min(1, m.progress))
        still: m.still
    }
    property Spring phaseSpring: Spring {
        motion: "progressGlide"
        epsilon: 0.002
        target: 0
        still: m.still
    }
}
