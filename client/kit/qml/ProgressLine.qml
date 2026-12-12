import QtQuick

// M3 Expressive linear progress, flat (no wave): a download's line on a cover, in the
// downloads panel and under the game page's Play. The fill, a gap of Theme.progressGap, the
// rest of the track, and a stop dot (Theme.progressStopDot) at the track's end in the fill's
// colour. Theme.downloadBarHeight tall.
//
// - `progress` 0..1; below 0 the size is not known: a segment a third of the track long
//   that moves to the other end only when the owner bumps `tick` (once per daemon tick).
// - `tone` "theme" (fill `primary`, track `secondaryContainer`) or "art" (on a game's art:
//   fill `contentArt`, track the same at Theme.artTrackOpacity).
// - `waiting` (queued, paused, waiting for the network): the fill in `outline` (on art
//   `contentArt` at Theme.artWaitingOpacity). `failed`: the fill in `error` (on art the error
//   that reads on it, Theme.artErrorFor), stopped where it stood.
// - Motion only toward a new number (kit ProgressMotion): nothing runs while the numbers stand,
//   while the line is hidden or `frozen`, or with less motion. With less motion an unknown
//   size stands as a third of the track in its middle, without a stop dot: neither empty nor
//   done.
// - Screen readers hear a progress bar named `label` with its value in percent.
Item {
    id: line

    property real progress: 0
    property int tick: 0
    property string tone: "theme"
    property bool waiting: false
    property bool failed: false
    property string label: ""
    // Tone "art": what stands on the game's art (the app gives the page's colour; by default
    // the dark scheme's, which the art keeps in either theme).
    property color contentArt: Theme.darkContentSurface
    // The owner stops all motion (the window is unloaded while a game runs, say).
    property bool frozen: false

    // The share of the track an unknown-size segment takes.
    readonly property real unknownShare: 1 / 3
    readonly property bool unknown: progress < 0
    readonly property bool art: tone === "art"
    // Not on screen (or stopped by the owner): not a single frame of motion, colours too.
    readonly property bool hidden: frozen || !visible || !Window.window || !Window.window.visible
                                   || Window.window.visibility === Window.Minimized
    readonly property bool still: Theme.reducedMotion || hidden
    readonly property alias motion: motion
    // What the fill and track show now (the smoke test reads them).
    readonly property color fillColour: fillTone.value
    readonly property color trackColour: trackTone.value

    // Read by screen readers through the item's value interface (QAccessibleValueInterface).
    readonly property real value: unknown ? 0 : Math.round(Math.max(0, Math.min(1, progress)) * 100)
    readonly property real minimumValue: 0
    readonly property real maximumValue: 100

    implicitHeight: Theme.downloadBarHeight
    implicitWidth: Theme.paneFixedExpanded
    Accessible.role: Accessible.ProgressBar
    Accessible.name: label

    ProgressMotion {
        id: motion
        progress: line.progress
        tick: line.tick
        still: line.still
        resting: line.waiting || line.failed
    }
    ColourSpring {
        id: fillTone
        key: line.failed ? "failed" : line.waiting ? "waiting" : "active"
        still: line.hidden
        colourOf: k => k === "failed" ? (line.art ? Theme.artErrorFor(line.contentArt) : Theme.error)
                     : k === "waiting" ? (line.art ? Theme.alpha(line.contentArt, Theme.artWaitingOpacity) : Theme.outline)
                     : (line.art ? line.contentArt : Theme.primary)
    }
    ColourSpring {
        id: trackTone
        key: line.tone
        still: line.hidden
        colourOf: k => k === "art" ? Theme.alpha(line.contentArt, Theme.artTrackOpacity) : Theme.secondaryContainer
    }

    // ---- geometry: the fill (or the unknown segment), then the track on either side of it
    readonly property real h: height
    readonly property real gap: Theme.progressGap
    // Less motion: an unknown size stands still in the middle of the track.
    readonly property bool stillUnknown: unknown && Theme.reducedMotion
    readonly property real segmentWidth: unknown ? width * unknownShare : width * motion.fill
    readonly property real segmentX: !unknown ? 0 : (width - segmentWidth) * (stillUnknown ? 0.5 : motion.sweep)
    readonly property bool segmentShown: segmentWidth >= 0.5
    // The track before the segment (only for an unknown size) and after it.
    readonly property real beforeWidth: segmentShown ? segmentX - gap : 0
    readonly property real afterX: segmentShown ? segmentX + segmentWidth + gap : 0
    readonly property real afterWidth: width - afterX

    Rectangle {
        id: before
        width: Math.max(0, line.beforeWidth)
        height: line.h
        radius: line.h / 2
        color: line.trackColour
        visible: line.beforeWidth >= line.h / 2
    }
    Rectangle {
        id: fillBar
        x: line.segmentX
        width: line.segmentWidth
        height: line.h
        radius: line.h / 2
        color: line.fillColour
        visible: line.segmentShown
    }
    Rectangle {
        id: after
        x: line.afterX
        width: Math.max(0, line.afterWidth)
        height: line.h
        radius: line.h / 2
        color: line.trackColour
        visible: line.afterWidth >= line.h / 2
    }
    // The stop dot: where the track ends, in the fill's colour (none for an unknown size).
    readonly property bool stopDotShown: !unknown && afterWidth >= 2 * Theme.progressStopDot
    Rectangle {
        id: stopDot
        x: line.width - width
        anchors.verticalCenter: parent.verticalCenter
        width: Theme.progressStopDot
        height: width
        radius: width / 2
        color: line.fillColour
        visible: line.stopDotShown
    }
}
