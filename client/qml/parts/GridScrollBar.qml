pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit

// The library grid's scrollbar, a strip at the page's right edge below the top bar
// (pages/Library.qml places it). The thumb shows while the grid scrolls and while the pointer
// is on the strip, and fades on a spring; on the strip it grows a little. Dragging the thumb
// moves the grid with the pointer, 1:1 for the thumb; a press on the track pages towards that
// point (never past it). Nothing shows, and nothing takes the pointer, when every card fits.
// The strip lies in the page's side margin, right of the last column of cards, so it takes
// no click from a card; the wheel goes through it to the grid.
Item {
    id: bar

    // The GridView and the page around it (scrollTop, scrollEnd, scrollTo, pageTowards).
    required property var grid
    required property var page

    // Layout sizes (px).
    readonly property real thumbRest: 4
    readonly property real thumbWide: 8
    readonly property real thumbMin: 40
    readonly property real edgeGap: 4

    // How far the grid scrolls, and the share of it that is in view below the top bar (the
    // bar's height is that view; the header and the grid's margins count as content).
    readonly property real range: Math.max(0, page.scrollEnd - page.scrollTop)
    readonly property bool needed: range > 0.5
    readonly property real ratio: height / Math.max(1, height + range)
    readonly property real thumbLength: Math.min(height, Math.max(thumbMin, height * ratio))
    // The thumb's way from the top of the track to its bottom.
    readonly property real travel: Math.max(0, height - thumbLength)
    readonly property real position: needed ? Math.max(0, Math.min(1, (grid.contentY - page.scrollTop) / range)) : 0
    readonly property real thumbY: position * travel
    readonly property bool hovered: area.containsMouse
    readonly property bool dragging: area.dragging
    readonly property alias thumb: thumb

    // The grid's position for the thumb's top at `y` on the track.
    function contentYFor(y) {
        return page.scrollTop + (travel > 0 ? Math.max(0, Math.min(1, y / travel)) * range : 0)
    }

    visible: needed
    //% "Library scroll bar"
    Accessible.name: qsTrId("library.scrollbar")
    Accessible.role: Accessible.ScrollBar
    // The value interface of a scroll bar reads these (pixels scrolled below the top).
    readonly property real value: Math.round(grid.contentY - page.scrollTop)
    readonly property real from: 0
    readonly property real to: Math.round(range)
    readonly property real stepSize: page.wheelStep

    Spring {
        id: fade
        motion: "effectsSlow"
        target: bar.needed && (bar.hovered || bar.dragging || bar.page.scrolling) ? 0.8 : 0
    }
    Spring {
        id: grow
        motion: "spatialFast"
        epsilon: 0.05
        target: bar.hovered || bar.dragging ? bar.thumbWide : bar.thumbRest
        Component.onCompleted: snap()
    }

    Rectangle {
        id: thumb
        x: bar.width - bar.edgeGap - width
        y: bar.thumbY
        width: grow.value
        height: bar.thumbLength
        radius: width / 2
        color: Theme.outline
        opacity: fade.value
        visible: opacity > 0.01
    }

    MouseArea {
        id: area
        anchors.fill: parent
        enabled: bar.needed
        hoverEnabled: true
        preventStealing: true
        property bool dragging: false
        // Where on the thumb the press took it.
        property real grab: 0
        onPressed: mouse => {
            if (mouse.y >= bar.thumbY && mouse.y <= bar.thumbY + bar.thumbLength) {
                bar.page.scrollTo(bar.grid.contentY)
                grab = mouse.y - bar.thumbY
                dragging = true
            } else {
                // Towards the point: the thumb's middle there at most.
                bar.page.pageTowards(bar.contentYFor(mouse.y - bar.thumbLength / 2))
            }
        }
        onPositionChanged: mouse => {
            if (dragging)
                bar.page.scrollTo(bar.contentYFor(mouse.y - grab))
        }
        onReleased: dragging = false
        onCanceled: dragging = false
    }
}
