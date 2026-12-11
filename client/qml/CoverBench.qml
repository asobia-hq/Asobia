pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit

// Smoke test only: the same cover in the kit's RoundedImage in several shapes and decode
// widths, rendered offscreen on the GPU by RenderBench (cpp/render_bench.h) at several screen
// scales (SmokeCovers.qml, ASOBIA_PROBE=covers). The cover is smoke.ps1's garden.png: 600 by
// 900, with a disc of one colour (centre 450, 160, radius 70) on another. `discs()` says where
// each tile must show that disc when the whole picture is in its place.
Item {
    id: bench

    property url source
    // The screen's scale, for the tile that is decoded at the screen's pixels.
    property real scaleFactor: 1
    readonly property bool ready: tiles.length === repeater.count && tiles.every(t => t.status === Image.Ready)
    property var tiles: []

    width: 1000
    height: 460

    Rectangle {
        anchors.fill: parent
        color: Theme.surface
    }

    // In scene coordinates, for RenderBench.countNear.
    function discs() {
        return tiles.map(t => {
            const k = t.fillMode === Image.PreserveAspectCrop ? Math.max(t.width / 600, t.height / 900)
                                                              : Math.min(t.width / 600, t.height / 900)
            const p = t.mapToItem(bench, (t.width - 600 * k) / 2 + 380 * k, (t.height - 900 * k) / 2 + 90 * k)
            const side = 140 * k * t.scale
            return { kind: t.kind, x: p.x, y: p.y, side: side }
        })
    }

    Repeater {
        id: repeater
        model: [
            // A card, decoded at the screen's pixels.
            { kind: "card", x: 20, y: 20, w: 220, h: 330, decode: Math.ceil(220 * bench.scaleFactor), scale: 1 },
            // A card scaled down by the grid, decoded for a screen at 100 %.
            { kind: "small card", x: 260, y: 20, w: 220, h: 330, decode: 220, scale: 0.75 },
            // The file's own size, cropped above and below.
            { kind: "cropped", x: 500, y: 20, w: 220, h: 280, decode: 0, scale: 1 },
            // Whole in a wider frame.
            { kind: "fitted", x: 740, y: 20, w: 240, h: 240, decode: 300, scale: 1, fit: true }
        ]
        delegate: RoundedImage {
            id: tile
            required property var modelData
            readonly property string kind: modelData.kind
            x: modelData.x
            y: modelData.y
            width: modelData.w
            height: modelData.h
            scale: modelData.scale
            transformOrigin: Item.TopLeft
            source: bench.source
            decodeWidth: modelData.decode
            fillMode: modelData.fit === true ? Image.PreserveAspectFit : Image.PreserveAspectCrop
            fade: false
            Component.onCompleted: bench.tiles = bench.tiles.concat([tile])
        }
    }
}
