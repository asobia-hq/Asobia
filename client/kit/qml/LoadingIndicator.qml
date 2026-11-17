import QtQuick

// M3 Expressive loading indicator: a shape that morphs through seven Material shapes every
// Theme.loadingMorphInterval on a bouncy spring (stiffness 200, damping 0.6), turning a quarter per morph on top of a
// slow constant rotation (one turn per Theme.loadingSpinPeriod), as in Compose's LoadingIndicator.
// `contained` adds the circular primary-container behind it. Runs only while `running`.
Item {
    id: li

    property bool running: visible
    property bool contained: false
    property real size: 48
    // What is loading, for screen readers (from the app).
    property string label: ""
    Accessible.role: Accessible.Animation
    Accessible.name: label
    readonly property var sequence: ["softBurst", "cookie9", "pentagon", "pill", "sunny", "cookie4", "oval"]
    property int index: 0
    property real baseAngle: 0
    property real spin: 0

    implicitWidth: size
    implicitHeight: size

    Rectangle {
        anchors.fill: parent
        visible: li.contained
        radius: width / 2
        color: Theme.primaryContainer
    }

    MorphShape {
        anchors.centerIn: parent
        width: li.size * 38 / 48
        height: width
        from: li.sequence[li.index % li.sequence.length]
        to: li.sequence[(li.index + 1) % li.sequence.length]
        progress: Math.max(0, Math.min(1, morph.value))
        rotationDeg: morph.value * 90 + li.baseAngle + li.spin
        color: li.contained ? Theme.contentPrimaryContainer : Theme.primary
    }

    Spring {
        id: morph
        motion: "loadingMorph"
        epsilon: 0.01
    }
    Timer {
        interval: Theme.loadingMorphInterval
        repeat: true
        running: li.running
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
        running: li.running
        onTriggered: li.spin = (li.spin + 360 * frameTime * 1000 / Theme.loadingSpinPeriod) % 360
    }
    onRunningChanged: if (!running) morph.stop()
}
