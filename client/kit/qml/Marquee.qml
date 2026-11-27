import QtQuick

// One line of text that may not fit. At rest it is elided; while `active` (its card is lit:
// hovered or the keyboard's current one) a text that does not fit runs like a ticker: after
// Theme.marqueeDelay it moves left at Theme.marqueeSpeed, leaves on the left while its next
// copy comes in on the right, Theme.marqueeGap behind, and waits again at the start of every
// lap (clipped, not elided, while it runs). Going dark brings the elided line back at once.
// With less motion it never runs.
//
// A ticker moves at an even speed, which no spring does: so it advances on a FrameAnimation of
// its own by the real frame time (smooth at any refresh rate, as Spring), and only while it
// moves; an idle, waiting or fitting line renders nothing.
Item {
    id: root

    property string text: ""
    property string role: "bodyMedium"
    property bool emphasized: false
    property color color: Theme.contentSurface
    property bool active: false
    // The elided line at rest (what the smoke test and screen readers read).
    readonly property alias label: still
    // The text's full width, and whether it is wider than the line.
    readonly property real textWidth: runner.implicitWidth
    readonly property bool overflows: textWidth > width + 0.5
    // Running now (moving, or waiting at a lap's start).
    readonly property bool running: active && overflows && !Theme.reducedMotion && width > 0
    // How far the text has moved left in this lap (0 at its start).
    readonly property real offset: ticker.offset

    implicitHeight: still.implicitHeight
    height: implicitHeight
    clip: running

    M3Text {
        id: still
        width: root.width
        role: root.role
        emphasized: root.emphasized
        color: root.color
        text: root.text
        elide: Text.ElideRight
        maximumLineCount: 1
        visible: !root.running
    }
    // The running text and its next copy, one gap behind.
    Item {
        visible: root.running
        x: -ticker.offset
        height: root.height
        M3Text {
            id: runner
            role: root.role
            emphasized: root.emphasized
            color: root.color
            text: root.text
        }
        M3Text {
            x: runner.implicitWidth + Theme.marqueeGap
            role: root.role
            emphasized: root.emphasized
            color: root.color
            text: root.text
        }
    }

    // The wait at a lap's start is a timer, not frames: a waiting line renders nothing.
    Timer {
        id: pause
        interval: Theme.marqueeDelay
        running: root.running && ticker.waiting
        onTriggered: ticker.waiting = false
    }
    FrameAnimation {
        id: ticker
        // How far the text has moved (px) this lap, and whether it waits at the lap's start.
        property real offset: 0
        property bool waiting: true
        readonly property real lap: runner.implicitWidth + Theme.marqueeGap
        readonly property bool on: root.running
        running: on && !waiting
        onOnChanged: {
            if (!on) {
                offset = 0
                waiting = true
            }
        }
        onTriggered: {
            let dt = frameTime
            if (!(dt > 0))
                dt = 1 / 120
            if (dt > 0.064)
                dt = 0.064
            const next = offset + Theme.marqueeSpeed * dt
            if (next >= lap) {
                // The copy has reached the start: it is the text now, and the lap begins again.
                offset = 0
                waiting = true
            } else {
                offset = next
            }
        }
    }
}
