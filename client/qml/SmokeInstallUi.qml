pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// ASOBIA_PROBE=installui: pictures of the window's own download surfaces (the install UI's
// plan, wave 2: the card, the game page's PlayPill, the menus and the deletion's question) in
// the real window against the fake daemon. The queue's jobs are put in place by the backend
// (`smokeSetJobs`, smoke test only), so every state stands at once on cards of the fake
// library: Moss and Iron downloading (34 %), The Ninth Lighthouse paused, Zinnia Falls checked
// and failing, Willow Pass updating while a game runs, Hollow Bell Station of an unknown size.
// Zinnia Falls is first downloaded for real by the fake engine, so it is Asobia's own and its
// menu has Check files and Delete from disk.
//
// One PNG per scene in ASOBIA_GALLERY_DIR (nothing is saved without it), at ASOBIA_WINDOW's
// size, with less motion so everything stands at its state. On the offscreen platform every
// picture is a grab of the scene in one run (the software renderer: no shaders, so no hero art
// on the game page). With ASOBIA_PROBE_HIDDEN=1 and QT_QUICK_BACKEND=rhi the window stays
// hidden and the graphics API draws it: one picture per run (ASOBIA_PROBE_ONLY=<name>), as for
// the `page` probe.
Item {
    id: p

    required property var smoke
    readonly property var shell: smoke.shell
    readonly property var backend: smoke.backend
    readonly property var detail: shell.gamePage
    readonly property string dir: backend.env("ASOBIA_GALLERY_DIR").replace(/\\/g, "/")
    readonly property string only: backend.env("ASOBIA_PROBE_ONLY")
    readonly property bool soft: Qt.platform.pluginName === "offscreen" && backend.env("ASOBIA_PROBE_HIDDEN") !== "1"
    readonly property string moss: "steam-900003"
    readonly property string lighthouse: "steam-900006"
    readonly property string zinnia: "epic-zinniafalls-7a2c9e14b3d05f68"
    readonly property string willow: "epic-willowpass-5c0f3a9d1e2b4c67"
    readonly property string hollow: "steam-900004"
    readonly property string lantern: "steam-900001"
    readonly property string saltwind: "steam-900005"
    readonly property real gb: 1024 * 1024 * 1024
    property var steps: []

    function job(game, verb, state, done, total, extra) {
        return Object.assign({ job: "probe-" + game + "-" + verb, game: game, verb: verb, state: state,
                               stage: "work", done: done, total: total, rate: state === "running" ? 18 * 1024 * 1024 : 0,
                               eta: state === "running" && total > 0 ? 24 * 60 : -1, error: "", going: false }, extra || {})
    }
    function setJobs(list) {
        // Known to the window already: a made-up end is not told in the snackbar (these
        // pictures are of the card and the page; SmokeDownloads.qml has the snackbar's).
        const seen = Object.assign({}, shell.jobsSeen)
        for (const j of list)
            seen[j.job] = j.state
        shell.jobsSeen = seen
        backend.smokeSetJobs(JSON.stringify(list))
    }
    // Every state at once, on cards of the fake library.
    function allStates() {
        return [
            job(moss, "install", "running", 12.9 * gb, 38.1 * gb),
            job(lighthouse, "install", "paused", 21.5 * gb, 35.8 * gb),
            job(zinnia, "repair", "failed", 1.4 * gb, 3.2 * gb, { error: "install.unreachable" }),
            job(willow, "update", "held", 0.3 * gb, 1.2 * gb),
            job(hollow, "repair", "running", 0.31 * gb, 0),
            // Waiting for the player: the games' switch is off (its line in the waiting colour).
            job(saltwind, "install", "failed", 4 * gb, 30 * gb, { error: "install.network_off" })
        ]
    }

    function grab(name) {
        if (only !== "" && only !== name)
            return
        const path = dir + "/" + name + ".png"
        smoke.backend.log("installui probe: " + name + " at " + shell.width + "x" + shell.height)
        if (soft)
            shell.contentItem.grabToImage(r => smoke.check("installui probe: " + name + " saved", r.saveToFile(path)))
        else
            smoke.check("installui probe: " + name + " saved", backend.smokeGrab(path, 0, 0, shell.width, shell.height, 1))
        if (only !== "")
            end.start()
    }
    Timer {
        id: end
        interval: 500
        onTriggered: p.smoke.finish()
    }
    // A card lit by the keyboard (its quick button shows), as the grid's current card.
    function light(id) {
        const row = backend.indexOf(id)
        if (row < 0)
            return
        shell.grid.positionViewAtIndex(row, GridView.Contain)
        shell.libraryView.focusCards()
        shell.grid.currentIndex = row
        Theme.keyboard = true
    }
    function open(id) {
        const row = backend.indexOf(id)
        if (row >= 0)
            shell.grid.positionViewAtIndex(row, GridView.Contain)
        const card = shell.cardOf(id)
        smoke.check("installui probe: " + id + " on screen", card !== null)
        if (card)
            shell.openDetail(card)
    }
    function library(theme) {
        return [
            () => { setJobs(allStates()); light(moss) },
            900, () => grab("library-" + theme), 400,
            () => light(zinnia),
            700, () => grab("library-failed-" + theme), 400,
            () => light(lighthouse),
            700, () => grab("library-paused-" + theme), 400
        ]
    }
    function gamePage(theme) {
        return [
            () => { setJobs([job(moss, "install", "running", 12.9 * gb, 38.1 * gb)]); Theme.keyboard = false; open(moss) },
            1800, () => grab("page-job-" + theme), 400,
            // The time left once the estimate settled (Theme.etaSettle).
            Theme.etaSettle,
            () => setJobs([job(moss, "install", "running", 13.2 * gb, 38.1 * gb)]),
            600, () => grab("page-job-time-" + theme), 400,
            () => setJobs([job(moss, "install", "paused", 13.2 * gb, 38.1 * gb)]),
            600, () => grab("page-paused-" + theme), 400,
            () => setJobs([job(moss, "install", "failed", 13.2 * gb, 38.1 * gb, { error: "install.failed" })]),
            600, () => grab("page-failed-" + theme), 400,
            // The disk filled up midway: a waiting with its fix (Pick another drive).
            () => setJobs([job(moss, "install", "failed", 13.5 * gb, 38.1 * gb, { job: "probe-full", error: "install.no_space" })]),
            600, () => grab("page-disk-full-" + theme), 400,
            () => setJobs([job(moss, "install", "running", -1, 0, { done: 0.4 * gb })]),
            600, () => grab("page-unknown-" + theme), 400,
            () => setJobs([]),
            600, () => grab("page-download-" + theme), 400,
            () => shell.closeDetail(),
            1200,
            // An update of an installed game (Lantern Tide has a long page): the folder stays
            // beside the job, and once the hero has gone the top bar's copy of the pill.
            () => { setJobs([job(lantern, "update", "running", 0.5 * gb, 1.2 * gb)]); open(lantern) },
            1800, () => grab("page-update-" + theme), 400,
            () => detail.scroller.contentY = Math.min(Math.max(0, detail.scroller.contentHeight - detail.scroller.height),
                                                      detail.barFrom + 40),
            900, () => grab("page-bar-job-" + theme), 400,
            () => { detail.scroller.contentY = 0; setJobs([]) },
            900, () => grab("page-play-" + theme), 400,
            () => shell.closeDetail(),
            1200
        ]
    }
    function menus(theme) {
        return [
            // Zinnia Falls is Asobia's own now: a check of its files on its way, and its menu.
            () => { setJobs([job(zinnia, "repair", "running", 1.9 * gb, 3.2 * gb)]); open(zinnia) },
            1800, () => detail.menuButton.clicked(),
            700, () => grab("page-menu-busy-" + theme), 400,
            () => { shell.gameMenu.close(); setJobs([]) },
            500, () => detail.menuButton.clicked(),
            700, () => grab("page-menu-" + theme), 400,
            () => shell.gameMenu.trigger(shell.gameMenu.actions.indexOf("uninstall")),
            900, () => grab("uninstall-" + theme), 400,
            () => shell.gameMenu.uninstallDialog.open = false,
            700, () => shell.closeDetail(),
            1200
        ]
    }

    function pictures() {
        smoke.check("installui probe: a folder to save into (ASOBIA_GALLERY_DIR)", dir !== "")
        smoke.hangGuard.interval = 300000
        smoke.hangGuard.restart()
        Theme.trailersOn = false
        Theme.feather = false
        Theme.reducedMotion = true
        Theme.setDark(true, false)
        steps = [
            400,
            // The fake engine downloads Zinnia Falls for real first (a few seconds).
            () => shell.install({ gameId: zinnia, name: backend.gameName(zinnia) }),
            // The fake daemon plans: "Download “X”?" asks first, and Download answers it.
            () => waitUntil(() => shell.installDialog.open && shell.installDialog.plan !== null && !shell.installDialog.planning, 10000),
            () => shell.installDialog.start(),
            () => waitUntil(() => shell.installedBy(zinnia) === "fake" && shell.jobOf(zinnia) === null, 30000),
            1500,
            () => shell.snackbar.hide()
        ].concat(library("dark"))
         .concat([
            // A download that ends: its line runs to the end and holds (Theme.jobDoneHold).
            () => { setJobs([job(moss, "install", "running", 30 * gb, 38.1 * gb)]); light(lighthouse) },
            600,
            () => setJobs([job(moss, "install", "done", 38.1 * gb, 38.1 * gb)]),
            300, () => grab("library-done-hold-dark"), 400,
            Theme.jobDoneHold + 600, () => grab("library-done-gone-dark"), 400,
            // The On disk chip, on.
            () => { setJobs(allStates()); shell.applyFilters(["installed"]) },
            900, () => grab("library-ondisk-dark"), 400,
            () => shell.resetFilters(),
            600
         ])
         .concat(gamePage("dark"))
         .concat(menus("dark"))
         .concat([() => Theme.setDark(false, false), 600])
         .concat(library("light"))
         .concat(gamePage("light"))
         .concat(menus("light"))
         .concat([() => { setJobs([]); smoke.finish() }])
        next()
    }

    function waitUntil(condition, ms) {
        poll.condition = condition
        poll.deadline = Date.now() + ms
        poll.start()
        return "wait"
    }
    Timer {
        id: poll
        property var condition: null
        property real deadline: 0
        interval: 50
        repeat: true
        onTriggered: {
            if (condition() || Date.now() > deadline) {
                stop()
                p.next()
            }
        }
    }
    function next() {
        while (steps.length > 0) {
            const step = steps.shift()
            if (typeof step === "number") {
                pause.interval = step
                pause.restart()
                return
            }
            if (step() === "wait")
                return
        }
    }
    Timer {
        id: pause
        onTriggered: p.next()
    }
}
