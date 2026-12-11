import QtQuick
import Asobia.Kit
import Asobia.App

// ASOBIA_PROBE=covers: covers are whole and sharp at every screen scale, checked on the GPU
// instead of the smoke test's walk (the walk renders in software, which draws no covers).
// `smoke.ps1 normal` runs it after the walk, with QT_QUICK_BACKEND=rhi and QT_SCALE_FACTOR=1.5.
//
// The window stays hidden. RenderBench renders qml/CoverBench.qml at 100, 125, 150 and 200 %
// and counts the pixels of the cover's disc where it must be and around it: until 11.12.2026 a
// cover filled only its frame's top left part at any scale but 100 %, the rest was its edge
// pixels drawn out. Then the grid's cards: a cover file is decoded at the screen's pixels. With
// ASOBIA_SMOKE_SHOT each picture is saved with "-covers-<scale>".
Item {
    id: s

    required property var smoke
    readonly property var backend: smoke.backend
    property var scales: []
    property real current: 1
    // The disc's colour in garden.png (smoke.ps1).
    readonly property color disc: "#f2ead8"

    RenderBench {
        id: bench
        onFinished: stats => s.done(stats)
    }

    // Once the grid has made its cards.
    function begin() {
        settle.start()
    }
    Timer {
        id: settle
        interval: 800
        onTriggered: s.run()
    }
    function run() {
        const cover = backend.gameCover("local-0193a5e2-0002")
        smoke.check("covers: the fake library has a cover file (ASOBIA_FAKE_COVERS)", cover.startsWith("file:"))
        cards()
        scales = cover.startsWith("file:") ? [1, 1.25, 1.5, 2] : []
        next()
    }
    // A file is decoded at the pixels it is drawn with. A drawn card is asked for in the
    // window's units, and Qt asks its provider (cpp/card_painter.cpp) for the screen's pixels.
    function cards() {
        const ratio = Screen.devicePixelRatio
        const asked = []
        const grid = smoke.page.grid
        for (let k = 0; k < grid.count; k++) {
            const c = grid.itemAtIndex(k)
            if (c && c.coverArt)
                asked.push({ file: c.cover.startsWith("file:"), width: c.coverArt.decodeWidth, base: c.coverBaseWidth })
        }
        smoke.check("covers: cards ask for the screen's pixels at " + ratio + " ("
                    + asked.map(a => (a.file ? "file " : "drawn ") + a.width).join(", ") + ")",
                    asked.some(a => a.file) && asked.some(a => !a.file)
                    && asked.every(a => a.width === (a.file ? Math.ceil(a.base * ratio) : a.base)))
    }
    function next() {
        bench.stop()
        if (scales.length === 0) {
            smoke.finish()
            return
        }
        current = scales.shift()
        if (!bench.start("qrc:/qt/qml/Asobia/App/qml/CoverBench.qml",
                         { source: backend.gameCover("local-0193a5e2-0002"), scaleFactor: current },
                         1000, 460, current, 3, 16)) {
            smoke.check("covers: the offscreen GPU renderer starts", false)
            Qt.callLater(next)
        }
    }
    function done(stats) {
        const name = "covers at " + Math.round(current * 100) + " %"
        if (!stats.ready) {
            smoke.check(name + ": the pictures load", false)
            Qt.callLater(next)
            return
        }
        const shot = backend.env("ASOBIA_SMOKE_SHOT")
        if (shot !== "")
            bench.save(shot.replace(/\.png$/, "-covers-" + Math.round(current * 100) + ".png"))
        for (const d of bench.root.discs()) {
            const inside = bench.countNear(d.x, d.y, d.side, d.side, d.side / 2, disc, 24, true)
            const around = bench.countNear(d.x, d.y, d.side, d.side, d.side / 2, disc, 24, false)
            // The disc without its outermost two device pixels, where a scaled picture is soft.
            const least = Math.PI * Math.pow(d.side / 2 * current - 2, 2)
            smoke.check(name + ", " + d.kind + ": the disc is in its place (" + inside + " of "
                        + Math.round(least) + " pixels, " + around + " around it)",
                        inside >= least * 0.95 && around === 0)
        }
        Qt.callLater(next)
    }
}
