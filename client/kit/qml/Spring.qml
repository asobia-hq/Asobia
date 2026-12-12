import QtQuick

// A real damped spring (mass 1), solved in closed form every rendered frame.
//
// Why not SpringAnimation: Qt's SpringAnimation integrates in fixed 16 ms steps and skips
// frames shorter than that ("capped at 62fps"), so on a 165 Hz monitor it moves in visible
// stairs. This one advances by the real frame time, uses the M3 Expressive tokens directly
// (stiffness + damping ratio, see Theme.springs), keeps position and velocity when the target
// changes mid-flight (interruptible), and stops its FrameAnimation as soon as it settles, so an
// idle window renders nothing.
FrameAnimation {
    id: s

    property string motion: "spatialDefault"
    property real stiffness: Theme.springs[motion][0]
    property real dampingRatio: Theme.springs[motion][1]
    property real target: 0
    property real value: 0
    property real velocity: 0
    // Rest threshold in value units (use ~0.5 for pixels, ~0.002 for 0..1 progress).
    property real epsilon: 0.002
    // Stop (and emit `settled`) on the frame the value reaches the target, with no overshoot:
    // for a flight that must end exactly where something else takes over.
    property bool landOnTarget: false
    // Lands on a new target at once instead of moving (less motion, a hidden owner). Set here
    // rather than snapping in the owner's own onTargetChanged: that one runs after the spring
    // has started, and a start and stop in one go still costs the window a frame.
    property bool still: false
    readonly property bool moving: running
    property bool _ready: false

    signal settled()

    running: false

    // Starts moving towards `target` (no-op when already there).
    function kick() {
        if (Math.abs(value - target) > epsilon || Math.abs(velocity) > epsilon * 10) {
            if (!running)
                start()
        }
    }
    // Jump to the target without motion (pooled delegates, first frame).
    function snap() {
        stop()
        velocity = 0
        value = target
    }
    // Jump to `v` and spring from there (e.g. "grow from 0").
    function from(v, vel) {
        value = v
        velocity = vel === undefined ? 0 : vel
        kick()
    }

    Component.onCompleted: {
        value = target
        _ready = true
    }
    onTargetChanged: {
        if (!_ready)
            return
        if (still)
            snap()
        else
            kick()
    }

    onTriggered: {
        let dt = frameTime
        if (!(dt > 0))
            dt = 1 / 120
        if (dt > 0.064)
            dt = 0.064
        const w = Math.sqrt(stiffness)
        const z = dampingRatio
        const x = value - target
        const v = velocity
        let nx, nv
        if (z < 1) {
            const wd = w * Math.sqrt(1 - z * z)
            const e = Math.exp(-z * w * dt)
            const c = Math.cos(wd * dt), sn = Math.sin(wd * dt)
            const b = (v + z * w * x) / wd
            nx = e * (x * c + b * sn)
            nv = e * (v * c - (x * wd + z * w * b) * sn)
        } else {
            const e = Math.exp(-w * dt)
            const b = v + w * x
            nx = (x + b * dt) * e
            nv = (v - w * b * dt) * e
        }
        // Lands on the frame it reaches the target instead of swinging past it.
        const landed = landOnTarget && x !== 0 && (nx === 0 || (nx > 0) !== (x > 0))
        if (landed || (Math.abs(nx) < epsilon && Math.abs(nv) < epsilon * 10)) {
            stop()
            velocity = 0
            value = target
            settled()
            return
        }
        velocity = nv
        value = target + nx
    }
}
