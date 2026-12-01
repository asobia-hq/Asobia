import QtQuick
import QtQuick.Effects

// One line of text that may not fit. At rest it is elided; while `active` (its card is lit:
// hovered or the keyboard's current one) a text that does not fit runs like a ticker: after
// Theme.marqueeDelay it moves left at Theme.marqueeSpeed, leaves on the left while its next
// copy comes in on the right, Theme.marqueeGap behind, and waits again at the start of every
// lap. Going dark brings the elided line back at once. With less motion it never runs.
//
// While it runs, the text dissolves at the line's edges instead of being cut (the author,
// 30.11.2026, like the cards' own fades): a mask fades it out over Theme.marqueeFade on the
// right, and on the left as soon as it has moved (a lap starts with its first letter crisp).
// The mask is a layer only while it runs; the software renderer, which draws no shaders,
// clips instead.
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

    // The edges dissolve (a GPU renderer) or cut (the software one).
    readonly property bool fades: running && GraphicsInfo.api !== GraphicsInfo.Software
    // How much the left edge fades now: none at a lap's start, all once the text has moved
    // as far as the fade is wide.
    readonly property real leftFade: Math.min(1, ticker.offset / Theme.marqueeFade)

    implicitHeight: still.implicitHeight
    height: implicitHeight
    clip: running && !fades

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
    // The running text and its next copy, one gap behind, in a frame of the line's size: its
    // layer (with the mask) holds exactly the line, so it also cuts what runs past it.
    Item {
        id: band
        width: root.width
        height: root.height
        visible: root.running
        layer.enabled: root.fades
        layer.effect: MultiEffect {
            maskEnabled: true
            maskSource: edgeMask
            // A soft mask: the effect smoothsteps the mask's alpha between
            // min * (1 + spread) - spread and min * (1 + spread), so 0.5 and 1 give 0..1. The
            // defaults (0, 0) count any alpha above zero as whole, which cuts, not fades.
            maskThresholdMin: 0.5
            maskSpreadAtMin: 1
        }
        Item {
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
    }
    // The mask: opaque in the middle, clear at the edges (only its alpha counts).
    Rectangle {
        id: edgeMask
        readonly property real edge: Math.min(0.45, Theme.marqueeFade / Math.max(1, root.width))
        width: root.width
        height: root.height
        visible: false
        layer.enabled: root.fades
        gradient: Gradient {
            orientation: Gradient.Horizontal
            GradientStop { position: 0; color: Theme.alpha(root.color, 1 - root.leftFade) }
            GradientStop { position: edgeMask.edge; color: Theme.alpha(root.color, 1) }
            GradientStop { position: 1 - edgeMask.edge; color: Theme.alpha(root.color, 1) }
            GradientStop { position: 1; color: Theme.alpha(root.color, 0) }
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
