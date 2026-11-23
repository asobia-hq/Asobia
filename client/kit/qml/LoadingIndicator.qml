import QtQuick

// M3 Expressive loading indicator: a shape that morphs through seven Material shapes every
// Theme.loadingMorphInterval on a bouncy spring (stiffness 200, damping 0.6), turning a quarter per morph on top of a
// slow constant rotation (one turn per Theme.loadingSpinPeriod), as in Compose's LoadingIndicator.
// `contained` adds the circular primary-container behind it. Runs only while `running`.
// With a `progress` (0..1) it is determinate, as Compose's LoadingIndicator(progress): the
// shape morphs through the sequence and turns as the progress grows (on a spring), instead of
// on a timer.
Item {
    id: li

    property bool running: visible
    property bool contained: false
    property real size: 48
    // How far along, 0..1; below 0 (the default): unknown, the indicator keeps morphing.
    property real progress: -1
    readonly property bool determinate: progress >= 0
    // What is loading, for screen readers (from the app).
    property string label: ""
    Accessible.role: determinate ? Accessible.ProgressBar : Accessible.Animation
    Accessible.name: label
    readonly property var sequence: ["softBurst", "cookie9", "pentagon", "pill", "sunny", "cookie4", "oval"]
    property int index: 0
    property real baseAngle: 0
    property real spin: 0
    // The progress as drawn: it follows `progress` on a spring.
    readonly property real drawn: Math.max(0, Math.min(1, along.value))
    // Determinate: the morph the progress is in, and how far into it.
    readonly property real _step: drawn * (sequence.length - 1)
    readonly property int _from: Math.min(sequence.length - 2, Math.floor(_step))

    implicitWidth: size
    implicitHeight: size

    Rectangle {
        anchors.fill: parent
        visible: li.contained
        radius: width / 2
        color: Theme.primaryContainer
    }

    // The shape is 38/48 of the indicator, rounded so that the margin around it is a whole
    // pixel on every side: a fractional size and place drew it (through its layer, a texture of
    // whole pixels) up to a pixel off the circle's centre.
    MorphShape {
        readonly property int inset: Math.round((li.size - li.size * 38 / 48) / 2)
        x: inset
        y: inset
        width: li.size - 2 * inset
        height: width
        from: li.determinate ? li.sequence[li._from] : li.sequence[li.index % li.sequence.length]
        to: li.determinate ? li.sequence[li._from + 1] : li.sequence[(li.index + 1) % li.sequence.length]
        progress: li.determinate ? Math.max(0, Math.min(1, li._step - li._from))
                                 : Math.max(0, Math.min(1, morph.value))
        rotationDeg: li.determinate ? li.drawn * 360 : morph.value * 90 + li.baseAngle + li.spin
        color: li.contained ? Theme.contentPrimaryContainer : Theme.primary
    }

    Spring {
        id: morph
        motion: "loadingMorph"
        epsilon: 0.01
    }
    // Determinate: the drawn progress follows the given one.
    Spring {
        id: along
        motion: "effectsDefault"
        epsilon: 0.002
        target: Math.max(0, li.progress)
    }
    Timer {
        interval: Theme.loadingMorphInterval
        repeat: true
        running: li.running && !li.determinate
        triggeredOnStart: true
        onTriggered: {
            if (morph.target === 1) {
                // Previous morph is (nearly) done: make its end shape the new start.
                li.baseAngle = (li.baseAngle + 90) % 360
                li.index = (li.index + 1) % li.sequence.length
                morph.snap()
                morph.target = 0
                morph.snap()
            }
            morph.target = 1
        }
    }
    // The constant turn advances by the real frame time, like Spring (no NumberAnimation:
    // see the QML rules in AGENTS.md), and stops with the indicator.
    FrameAnimation {
        running: li.running && !li.determinate
        onTriggered: li.spin = (li.spin + 360 * frameTime * 1000 / Theme.loadingSpinPeriod) % 360
    }
    onRunningChanged: if (!running) morph.stop()
}
