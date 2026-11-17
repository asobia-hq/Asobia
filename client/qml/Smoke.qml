import QtQuick
import Asobia.Kit
import Asobia.App

// The headless smoke test (ASOBIA_SMOKE=1, run by scripts/smoke.ps1). Loaded by Main.qml only
// in that mode. It walks the window through one short session and exits with 0 when every
// check passed, 1 otherwise. Each check prints "PASS name" or "FAIL name" through the
// backend's log.
Item {
    id: smoke

    required property var shell
    required property var backend

    property int failures: 0
    property int passes: 0
    property int step: 0

    function check(name, ok) {
        backend.log((ok ? "PASS " : "FAIL ") + name)
        if (ok)
            passes += 1
        else
            failures += 1
    }

    // ASOBIA_SMOKE_SHOT=<file.png>: also save what the window shows (rendered offscreen),
    // with `suffix` added before ".png".
    function shot(suffix) {
        const path = backend.env("ASOBIA_SMOKE_SHOT")
        if (path !== "")
            shell.contentItem.grabToImage(r => r.saveToFile(path.replace(/\.png$/, suffix + ".png")))
    }

    function finish() {
        backend.log("smoke " + (failures === 0 ? "ok" : "failed") + ": " + passes + " passed, " + failures + " failed")
        Qt.exit(failures === 0 ? 0 : 1)
    }

    // Nothing may hang: the whole walk has a deadline.
    Timer {
        interval: 20000
        running: true
        onTriggered: {
            smoke.check("finished within 20 s (stuck at step " + smoke.step + ")", false)
            smoke.finish()
        }
    }

    // The library arrives from the fake daemon over the real protocol.
    Connections {
        target: smoke.backend
        function onLoaded() {
            smoke.check("backend answered: status " + smoke.backend.status, smoke.backend.status === "ready")
            smoke.check("server is the fake daemon", smoke.backend.serverName === "asobia-fake-daemon")
            smoke.check("library has games: " + smoke.backend.total, smoke.backend.total > 0)
            smoke.check("all games shown at start", smoke.backend.count === smoke.backend.total)
            smoke.check("start game known", smoke.backend.startId !== "")
            walk.start()
        }
    }

    // Then a few steps, one per tick, so the grid and the springs get frames in between.
    Timer {
        id: walk
        interval: 400
        repeat: true
        onTriggered: {
            const grid = smoke.shell.grid
            smoke.step += 1
            switch (smoke.step) {
            case 1:
                smoke.check("fonts loaded", Theme.fontsReady)
                //% "Library"
                smoke.check("translations loaded", qsTrId("library.title") !== "library.title")
                smoke.check("grid has a row per game: " + grid.count, grid.count === smoke.backend.count)
                smoke.check("first card created", grid.itemAtIndex(0) !== null && grid.itemAtIndex(0).gameId !== "")
                smoke.check("window wears the start game's colours", Theme.sourceColor !== "#1e50a2")
                smoke.shot("")
                break
            case 2:
                smoke.shell.chipInstalled = true
                smoke.shell.applyFilter()
                break
            case 3:
                smoke.check("installed filter hides games: " + smoke.backend.count,
                            smoke.backend.count > 0 && smoke.backend.count < smoke.backend.total)
                smoke.shell.resetFilters()
                break
            case 4:
                smoke.check("reset shows all games again", smoke.backend.count === smoke.backend.total)
                smoke.shell.openDetail(grid.itemAtIndex(0))
                break
            case 5:
                smoke.check("game page opened", smoke.shell.detailOpen && smoke.shell.selected !== null)
                break
            case 6:
                smoke.shot("-game")
                smoke.shell.closeDetail()
                break
            case 7:
                smoke.check("game page closed", !smoke.shell.detailOpen)
                walk.stop()
                smoke.finish()
                break
            }
        }
    }
}
