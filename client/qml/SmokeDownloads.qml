import QtQuick
import QtQuick.Window
import Asobia.Kit
import Asobia.App

// The downloads' pictures in the real window (ASOBIA_PROBE=downloads; the install UI plan, 7,
// steps 5 to 7): the snackbar at a job's end (done, didn't work, the summary after the window
// was away), the downloads pane (pushing on a wide window, over the content on a narrow one,
// its rows, "Done", nothing at all, a row's menu, the snackbar beside it, the grid reflowing as
// it comes in) and the rail's Downloads (collapsed and expanded, busy, a failure, all done, and
// gone) at several window sizes, on the dark and the light theme.
//
// The queue is made up (the shell's `jobsStandIn`: rows as the backend gives them), on the
// fake daemon's games, so every state can be shown at once; the walk through the real queue is
// SmokeInstalls.qml. The window is shown on the offscreen platform (never on a screen) and
// grabbed with grabToImage into ASOBIA_GALLERY_DIR, one PNG per picture (nothing is saved
// without it). With less motion on, so each part stands at its state, but for the picture of
// the grid while the pane comes in.
Item {
    id: d

    required property var smoke
    readonly property var shell: smoke.shell
    readonly property var backend: smoke.backend
    readonly property string galleryDir: backend.env("ASOBIA_GALLERY_DIR")
    property var shots: []
    property int saved: 0
    property int failedShots: 0

    readonly property real gb: 1024 * 1024 * 1024
    readonly property real mb: 1024 * 1024
    function job(id, game, state, done, total, extra) {
        return Object.assign({ job: id, game: game, verb: "install", state: state, stage: "work",
                               done: done, total: total, rate: state === "running" ? 18 * mb : 0,
                               eta: state === "running" && total > 0 ? Math.round((total - done) / (18 * mb)) : -1,
                               error: "" }, extra || {})
    }
    readonly property var running: job("j1", "epic-zinniafalls-7a2c9e14b3d05f68", "running", 12.9 * gb, 38.1 * gb)
    readonly property var queued: job("j2", "steam-900003", "queued", 0, 12 * gb)
    readonly property var paused: job("j3", "epic-willowpass-5c0f3a9d1e2b4c67", "paused", 2.1 * gb, 6.4 * gb)
    readonly property var unknown: job("j7", "steam-900001", "running", 312 * mb, 0)
    readonly property var done: job("j4", "steam-900002", "done", 9 * gb, 9 * gb)
    readonly property var failed: job("j5", "steam-900004", "failed", 4 * gb, 20 * gb, { error: "install.no_space" })
    readonly property var stopped: job("j6", "steam-900006", "cancelled", 1 * gb, 7 * gb)
    readonly property var signedOut: job("j8", "steam-900005", "failed", 0, 5 * gb, { error: "install.signed_out" })

    // A fresh queue: what the window knew of the last one forgotten, `unseen` as the ends not
    // seen yet ({ id: "done" | "failed" }), no snackbar.
    function queue(jobs, unseen) {
        shell.closeDownloads()
        shell.snackbar.hide()
        shell.jobsSeen = ({})
        shell.jobsCleared = ({})
        shell.jobsPressed = ({})
        shell.jobsStandIn = ""
        shell.jobsStandIn = JSON.stringify(jobs)
        shell.jobsAway = []
        shell.jobsUnseen = unseen || ({})
        shell.snackbar.hide()
    }
    // The queue moves on (news of jobs the window has seen): ends are told as they would be.
    function news(jobs) {
        shell.jobsStandIn = JSON.stringify(jobs)
    }

    function pictures() {
        if (galleryDir === "") {
            smoke.check("downloads pictures: ASOBIA_GALLERY_DIR names the folder for the pictures", false)
            smoke.finish()
            return
        }
        smoke.hangGuard.interval = 900000
        smoke.hangGuard.restart()
        Theme.reducedMotion = true
        const list = []
        const busy = [running, queued, paused, done, failed, stopped]
        for (const dark of [true, false]) {
            const t = dark ? "dark" : "light"
            // ---- step 5: the snackbar at a job's end
            list.push({ name: "snackbar/done-" + t, w: 1280, h: 800, dark: dark,
                        setup: () => { queue([running]); d.later(() => d.news([Object.assign({}, running, { state: "done", done: running.total })])) } })
            list.push({ name: "snackbar/failed-" + t, w: 1280, h: 800, dark: dark,
                        setup: () => { queue([running]); d.later(() => d.news([Object.assign({}, running, { state: "failed", error: "install.unreachable" })])) } })
            list.push({ name: "snackbar/away-summary-" + t, w: 1280, h: 800, dark: dark,
                        setup: () => {
                            queue([running, queued])
                            d.later(() => {
                                shell.visibility = Window.Minimized
                                d.news([Object.assign({}, running, { state: "done", done: running.total }),
                                        Object.assign({}, queued, { state: "failed", error: "install.unreachable" })])
                                d.later(() => { shell.visibility = Window.Windowed })
                            })
                        } })
            // ---- step 6: the pane
            for (const s of [[960, 600], [1280, 800], [1920, 1080]]) {
                if (!dark && s[0] === 1920)
                    continue
                const size = s[0] + "x" + s[1]
                list.push({ name: "pane/busy-" + size + "-" + t, w: s[0], h: s[1], dark: dark,
                            setup: () => { queue(busy, { j5: "failed" }); shell.openDownloads() } })
            }
            list.push({ name: "pane/empty-1280x800-" + t, w: 1280, h: 800, dark: dark,
                        setup: () => { queue([]); shell.openDownloads() } })
            list.push({ name: "pane/menu-1280x800-" + t, w: 1280, h: 800, dark: dark,
                        setup: () => {
                            queue(busy, { j5: "failed" })
                            shell.openDownloads()
                            d.later(() => { const r = shell.downloads.activeRows.itemAt(0); if (r) shell.downloads.openMenu(r, true) })
                        } })
            list.push({ name: "pane/snackbar-beside-1920x1080-" + t, w: 1920, h: 1080, dark: dark,
                        setup: () => {
                            queue([running, queued, failed], { j5: "failed" })
                            shell.openDownloads()
                            d.later(() => d.news([Object.assign({}, running, { state: "done", done: running.total }), queued, failed]))
                        } })
            list.push({ name: "pane/unknown-size-signed-out-1280x800-" + t, w: 1280, h: 800, dark: dark,
                        setup: () => { queue([unknown, signedOut], { j8: "failed" }); shell.openDownloads() } })
            // ---- step 7: the rail's Downloads
            for (const h of [600, 1080, 1440]) {
                if (!dark && h !== 1080)
                    continue
                const w = h === 600 ? 960 : h === 1080 ? 1920 : 2560
                for (const e of [false, true]) {
                    const tag = (e ? "expanded" : "collapsed") + "-" + w + "x" + h + "-" + t
                    list.push({ name: "rail/busy-" + tag, w: w, h: h, dark: dark, expanded: e,
                                setup: () => queue([running, queued, paused]) })
                    list.push({ name: "rail/failed-" + tag, w: w, h: h, dark: dark, expanded: e,
                                setup: () => queue([running, failed], { j5: "failed" }) })
                    list.push({ name: "rail/done-" + tag, w: w, h: h, dark: dark, expanded: e,
                                setup: () => queue([done], { j4: "done" }) })
                    list.push({ name: "rail/gone-" + tag, w: w, h: h, dark: dark, expanded: e,
                                setup: () => queue([done]) })
                }
            }
            list.push({ name: "rail/one-" + "collapsed-960x600-" + t, w: 960, h: 600, dark: dark,
                        setup: () => queue([running]) })
        }
        // The grid while the pane comes in, with motion (two moments of the slide).
        for (const at of [1, 2])
            list.push({ name: "pane/reflow-" + at + "-1920x1080-dark", w: 1920, h: 1080, dark: true, motion: true, grabAt: at * 90,
                        setup: () => { queue(busy, { j5: "failed" }); d.later(() => shell.openDownloads()) } })
        shots = list
        next()
    }

    // A step a moment later (the window takes the last change first).
    function later(f) {
        laterTimer.calls = laterTimer.calls.concat([f])
        laterTimer.restart()
    }
    Timer {
        id: laterTimer
        property var calls: []
        interval: 300
        onTriggered: {
            const f = calls.shift()
            if (calls.length > 0)
                restart()
            if (f)
                f()
        }
    }

    property var pending: null
    function next() {
        if (shots.length === 0) {
            queue([])
            smoke.check("downloads pictures: " + saved + " saved into ASOBIA_GALLERY_DIR", failedShots === 0 && saved > 0)
            smoke.finish()
            return
        }
        const sh = shots.shift()
        pending = sh
        Theme.reducedMotion = sh.motion !== true
        Theme.setDark(sh.dark, false)
        shell.width = sh.w
        shell.height = sh.h
        shell.navRail.expanded = sh.expanded === true
        shell.closeDownloads()
        settle.restart()
    }
    // The size and the theme first, then the scene, then its picture.
    Timer {
        id: settle
        interval: 500
        onTriggered: {
            d.pending.setup()
            grab.interval = d.pending.motion ? 300 + d.pending.grabAt : 1400
            grab.restart()
        }
    }
    Timer {
        id: grab
        onTriggered: {
            const sh = d.pending
            const path = d.galleryDir + "/" + sh.name + ".png"
            const ok = d.shell.contentItem.grabToImage(r => {
                const saved = r.saveToFile(path)
                d.smoke.check("downloads pictures: " + sh.name + " saved", saved)
                if (saved)
                    d.saved += 1
                else
                    d.failedShots += 1
                d.next()
            })
            if (!ok) {
                d.failedShots += 1
                d.next()
            }
        }
    }
}
