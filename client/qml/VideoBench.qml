pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Shapes
import QtQuick.Effects
import QtMultimedia
import Asobia.Kit

// Smoke test only: four card-sized videos clipped to rounded corners, rendered offscreen on
// the GPU by RenderBench (cpp/render_bench.h) to compare ways of clipping a playing video
// (ASOBIA_BENCH=video) and to look for video pixels outside the shape (ASOBIA_PROBE=video).
// See client/README.md, "Trailers".
//
// The tiles: at rest on whole pixels; lit (scaled by 1.02, at a fraction of a pixel); with a
// springing corner (from `phase`); and scaling (from `phase`). `variant` picks the clip:
//   plain   no clip (the cost of the video alone)
//   shader  the kit's VideoSurface: the video's layer drawn through a distance field shader
//   mask    MultiEffect with a mask: the video and a rounded rectangle each rendered to a
//           texture, the effect keeps what the mask covers
//   shape   a Shape (curve renderer) filled with the video, through a ShaderEffectSource
Item {
    id: bench

    property string variant: "shader"
    property url source
    // Animate the corner and the scale from `phase` (RenderBench sets it every frame).
    property bool animate: true
    property int phase: 0
    // Every tile shows decoded frames (and the kit's surface has faded in).
    readonly property bool ready: tiles.every(t => t && t.tileReady)
    property var tiles: []

    width: 980
    height: 380

    Rectangle {
        anchors.fill: parent
        color: Theme.surface
    }

    // The tiles' rounded rectangles in scene coordinates, for RenderBench.countNear.
    function shapes() {
        return tiles.map(t => {
            const p = t.mapToItem(bench, 0, 0)
            const q = t.mapToItem(bench, t.width, t.height)
            return { x: p.x, y: p.y, w: q.x - p.x, h: q.y - p.y, r: t.radius * t.scale }
        })
    }

    Repeater {
        id: repeater
        model: [
            { x: 20, y: 20, radius: 16, scale: 1, kind: "rest" },
            { x: 260.37, y: 20.61, radius: 24, scale: 1.02, kind: "lit" },
            { x: 500, y: 20, radius: 16, scale: 1, kind: "spring" },
            { x: 740.5, y: 20.25, radius: 24, scale: 1.01, kind: "scaling" }
        ]
        delegate: Item {
            id: tile
            required property var modelData
            readonly property real wave: 0.5 + 0.5 * Math.sin(bench.phase * 0.3)
            readonly property real radius: modelData.kind === "spring" && bench.animate
                                           ? 16 + 8 * wave : modelData.radius
            readonly property bool tileReady: clip.item !== null && clip.item.ready
            x: modelData.x
            y: modelData.y
            width: 220
            height: 330
            scale: modelData.kind === "scaling" && bench.animate ? 1 + 0.02 * wave : modelData.scale
            Component.onCompleted: bench.tiles = bench.tiles.concat([tile])

            Loader {
                id: clip
                anchors.fill: parent
                sourceComponent: ({ plain: plainClip, shader: shaderClip, mask: maskClip, shape: shapeClip })[bench.variant]
            }

            Component {
                id: shaderClip
                VideoSurface {
                    readonly property bool ready: playing && shown > 0.999
                    source: bench.source
                    active: true
                    radius: tile.radius
                }
            }
            Component {
                id: plainClip
                Item {
                    readonly property bool ready: plainFrames.seen
                    MediaPlayer {
                        source: bench.source
                        videoOutput: plainOut
                        loops: MediaPlayer.Infinite
                        Component.onCompleted: play()
                    }
                    VideoOutput {
                        id: plainOut
                        anchors.fill: parent
                        fillMode: VideoOutput.PreserveAspectCrop
                    }
                    Connections {
                        id: plainFrames
                        property bool seen: false
                        target: plainOut.videoSink
                        function onVideoFrameChanged() { plainFrames.seen = true }
                    }
                }
            }
            Component {
                id: maskClip
                Item {
                    readonly property bool ready: maskFrames.seen
                    MediaPlayer {
                        source: bench.source
                        videoOutput: maskOut
                        loops: MediaPlayer.Infinite
                        Component.onCompleted: play()
                    }
                    VideoOutput {
                        id: maskOut
                        anchors.fill: parent
                        fillMode: VideoOutput.PreserveAspectCrop
                        visible: false
                    }
                    Rectangle {
                        id: maskShape
                        anchors.fill: parent
                        radius: tile.radius
                        antialiasing: true
                        layer.enabled: true
                        visible: false
                    }
                    MultiEffect {
                        anchors.fill: parent
                        source: maskOut
                        maskEnabled: true
                        maskSource: maskShape
                        maskThresholdMin: 0.5
                        maskSpreadAtMin: 1.0
                    }
                    Connections {
                        id: maskFrames
                        property bool seen: false
                        target: maskOut.videoSink
                        function onVideoFrameChanged() { maskFrames.seen = true }
                    }
                }
            }
            Component {
                id: shapeClip
                Item {
                    id: shapeRoot
                    readonly property bool ready: shapeFrames.seen
                    MediaPlayer {
                        source: bench.source
                        videoOutput: shapeOut
                        loops: MediaPlayer.Infinite
                        Component.onCompleted: play()
                    }
                    // A layered item is a texture provider; hidden, it draws only through
                    // the shape.
                    VideoOutput {
                        id: shapeOut
                        anchors.fill: parent
                        fillMode: VideoOutput.PreserveAspectCrop
                        visible: false
                        layer.enabled: true
                        layer.smooth: true
                    }
                    Shape {
                        anchors.fill: parent
                        preferredRendererType: Shape.CurveRenderer
                        ShapePath {
                            strokeWidth: -1
                            strokeColor: "transparent"
                            fillColor: "transparent"
                            fillItem: shapeOut
                            PathRectangle {
                                width: shapeRoot.width
                                height: shapeRoot.height
                                radius: tile.radius
                            }
                        }
                    }
                    Connections {
                        id: shapeFrames
                        property bool seen: false
                        target: shapeOut.videoSink
                        function onVideoFrameChanged() { shapeFrames.seen = true }
                    }
                }
            }
        }
    }
}
