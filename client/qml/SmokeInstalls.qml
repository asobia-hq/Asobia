import QtQuick
import Asobia.Kit
import Asobia.App

// The smoke test's walk through Asobia's own downloads (protocol 1.15, docs/spec/install.md,
// "The window"), run by Smoke.qml after adding a game; `begin(done)` holds the walk and calls
// `done` at the end. Only against the fake daemon's ordinary library: its queue is the real
// one (asobia-install) with the fake engine, which downloads nothing (src/fake_install.rs).
// Zinnia Falls is the Epic game it downloads.
//
// It checks: Download of Zinnia Falls asks "Download “X”?" first (parts/InstallDialog.qml: the
// fake daemon's plan, two drives side by side, D chosen and focused, C without room and not
// to be chosen, the size, the folder, the saves, Windows' parts; Change picks a folder of
// Windows, which keeps Download off and says why, and back), then queues a job (the snackbar
// says so) and asks nothing of Zephyr Vale, which keeps no Download; the card says what happens and shows a bar; the
// downloads button comes, has a name and a keyboard path, opens its list with the focus on the
// row's first button, and Esc closes it again; pause and go on; the game page shows the job
// instead of Play; the download ends installed by Asobia, the snackbar says so and the button
// goes; "Check files" fails in words (the fake store does not answer); "Delete from disk" asks
// first, says it copies the saves, copies them; Play is refused while the deletion is on its
// way (and says why); once the files go its row has no pause and no cancel; then the game is
// not installed again; a cancelled download (Download by Enter on the chosen drive) says
// what's downloaded stays, and the game stays not installed; with the games' switch off
// (`installs.download`, D11) a download waits ("Waiting: game downloads are off", its fix
// "Turn on"), and the fix turns the switch on and the download goes on by itself.
Item {
    id: s

    required property var smoke
    readonly property var shell: smoke.shell
    readonly property var backend: smoke.backend
    readonly property string zinnia: "epic-zinniafalls-7a2c9e14b3d05f68"
    readonly property string zephyr: "epic-zephyrvale-0d4e2c1b9a8f7e65"
    property var steps: []
    property var done: null

    function job() {
        return shell.jobOf(zinnia)
    }
    // The game's newest job that waits for a fix (failed with the switch off), or null.
    function waiting() {
        const jobs = shell.installJobs.filter(j => j.game === zinnia)
        const last = jobs.length > 0 ? jobs[jobs.length - 1] : null
        return last && Format.jobWaitsForFix(last) ? last : null
    }
    function dialog() {
        return shell.installDialog
    }
    // The Download dialog's drive cards, in order.
    function driveCards() {
        const out = []
        const kids = dialog().drives.children
        for (let i = 0; i < kids.length; i++)
            if (kids[i].disk !== undefined && kids[i].chosen !== undefined)
                out.push(kids[i])
        return out
    }
    function click(item) {
        const p = item.mapToItem(null, item.width / 2, item.height / 2)
        backend.smokePointer(0, p.x, p.y)
        backend.smokePointer(1, p.x, p.y)
        backend.smokePointer(2, p.x, p.y)
    }
    function card() {
        const row = backend.indexOf(zinnia)
        if (row >= 0)
            shell.grid.positionViewAtIndex(row, GridView.Contain)
        return shell.cardOf(zinnia)
    }
    function game() {
        return { gameId: zinnia, name: backend.gameName(zinnia) }
    }
    function menuFor(c) {
        shell.gameMenu.showFor(c)
        return shell.gameMenu
    }

    function begin(done) {
        s.done = done
        if (!smoke.ordinary || !backend.canQueue) {
            smoke.check("downloads: the fake daemon has Asobia's queue (" + backend.canQueue + ")",
                        !smoke.ordinary || backend.canQueue)
            done()
            return
        }
        smoke.hangGuard.interval = smoke.hangGuard.interval + 90000
        smoke.hangGuard.restart()
        steps = [
            () => {
                smoke.check("downloads: Zinnia Falls is not installed and has Download",
                            backend.isInstalled(zinnia) === 0 && backend.installBlockOf(zinnia) === ""
                            && s.job() === null)
                smoke.check("downloads: Zephyr Vale still has no Download (no engine for it)",
                            backend.installBlockOf(zephyr) === "later")
                smoke.check("downloads: no downloads button while the queue is empty",
                            !shell.downloads.shown && !shell.downloads.visible)
                smoke.check("downloads: the fake daemon answers the Download dialog's questions", backend.canPlan)
                shell.install(s.game())
                return waitUntil(() => dialog().open && dialog().plan !== null && !dialog().planning, 5000)
            },
            300,
            () => {
                const d = dialog()
                const cards = driveCards()
                const onD = cards.find(c => c.disk.id === "D")
                const onC = cards.find(c => c.disk.id === "C")
                smoke.check("downloads: Download asks first, with the game's name (" + d.title + ")",
                            d.open && d.title === qsTrId("install.dialog.title").arg(backend.gameName(zinnia)))
                smoke.check("downloads: two drives side by side, D chosen, C without room and not to be chosen",
                            cards.length === 2 && !d.drives.column && onD !== undefined && onC !== undefined
                            && onD.selected && onD.available && !onC.available && onC.note !== ""
                            && Math.abs(onD.y - onC.y) < 1)
                smoke.check("downloads: the focus starts on the chosen drive", onD !== undefined && onD.activeFocus)
                smoke.check("downloads: the size, the folder, the saves and Windows' parts are said",
                            d.plan.download > 0 && d.plan.onDisk > 0 && d.plan.folder.indexOf("Zinnia Falls") >= 0
                            && d.plan.saves !== "" && d.plan.windowsParts === true)
                smoke.check("downloads: Download is on, as plain Download while nothing else downloads",
                            d.downloadButton.visible && d.downloadButton.enabled
                            && d.downloadButton.label === qsTrId("game.download"))
                smoke.shot("-install-dialog")
                if (onC)
                    click(onC)
            },
            200,
            () => {
                const d = dialog()
                smoke.check("downloads: a click on the drive without room changes nothing",
                            !d.planning && d.disk === "D")
                d.changeFolder()
                return waitUntil(() => !dialog().planning, 3000)
            },
            () => {
                const d = dialog()
                smoke.check("downloads: a folder of Windows is refused right under it, Download off, the reason said ("
                            + d.plan.refused + ")",
                            d.plan.refused === "system" && !d.downloadButton.enabled && !d.canStart)
                smoke.shot("-install-dialog-refused")
                d.changeFolder()
                return waitUntil(() => !dialog().planning, 3000)
            },
            () => {
                const d = dialog()
                smoke.check("downloads: another folder, and Download is on again",
                            d.plan.refused === "" && d.downloadButton.enabled)
                click(d.downloadButton)
                return waitUntil(() => s.job() !== null, 5000)
            },
            () => {
                smoke.check("downloads: Download queues a job (" + (s.job() ? s.job().state : "none") + ")",
                            s.job() !== null && s.job().verb === "install")
                return waitUntil(() => shell.snackbar.message === qsTrId("shell.queued").arg(backend.gameName(zinnia)), 3000)
            },
            () => {
                smoke.check("downloads: the snackbar says it is in the downloads (" + shell.snackbar.message + ")",
                            shell.snackbar.shown && shell.snackbar.message === qsTrId("shell.queued").arg(backend.gameName(zinnia)))
                const asked = backend.smokeInstallCalls().split(",")
                smoke.check("downloads: it went through the dialog's plan, and nothing was asked of Zephyr Vale",
                            !dialog().open && asked.indexOf(zinnia) < 0 && asked.indexOf(zephyr) < 0)
                return waitUntil(() => s.job() !== null && s.job().state === "running" && s.job().done > 0, 5000)
            },
            () => {
                const c = s.card()
                smoke.check("downloads: the card says it downloads and shows a bar (" + (c ? c.fact : "no card") + ")",
                            c !== null && c.job !== null && c.jobBar.visible
                            && c.fact.startsWith(qsTrId("install.state.downloading")))
                const d = shell.downloads
                smoke.check("downloads: the button shows, named, on the Tab path (" + d.button.label + ")",
                            d.shown && d.visible && d.button.Accessible.name !== "" && d.button.activeFocusOnTab)
                d.openList(true)
            },
            500,
            () => {
                const d = shell.downloads
                const row = d.rows.itemAt(0)
                smoke.check("downloads: the list opens with the game, its focus on the row's first button",
                            d.expanded && d.list.visible && d.rows.count === 1 && row !== null
                            && row.name === backend.gameName(zinnia) && row.pauseButton.activeFocus)
                backend.smokeKey(Qt.Key_Escape, 0)
            },
            500,
            () => {
                const d = shell.downloads
                smoke.check("downloads: Esc closes the list and gives the focus back to the button",
                            !d.expanded && d.button.activeFocus)
                const j = s.job()
                if (j)
                    shell.controlJob("pause", j)
                return waitUntil(() => s.job() !== null && s.job().state === "paused", 5000)
            },
            () => {
                const c = s.card()
                smoke.check("downloads: pause holds the job and the card says so",
                            s.job() !== null && s.job().state === "paused" && c !== null
                            && c.fact === qsTrId("install.state.paused"))
                // The game page shows the job where Play is.
                if (c)
                    shell.openDetail(c)
            },
            1600,
            () => {
                const detail = shell.gamePage
                smoke.check("downloads: the page shows the job instead of Play",
                            detail.jobBlock.visible && !detail.playButton.visible
                            && detail.jobBlock.stateText.text === qsTrId("install.state.paused")
                            && detail.jobBlock.pauseButton.Accessible.name === qsTrId("downloads.resume"))
                smoke.shot("-page-download")
                detail.jobBlock.pauseButton.clicked()
                return waitUntil(() => s.job() !== null && s.job().state === "running", 5000)
            },
            () => {
                smoke.check("downloads: go on from the page runs the job again",
                            s.job() !== null && s.job().state === "running"
                            && shell.gamePage.jobBlock.pauseButton.Accessible.name === qsTrId("downloads.pause"))
                return waitUntil(() => s.job() === null && backend.isInstalled(zinnia) === 1, 20000)
            },
            () => {
                smoke.check("downloads: the download ends installed by Asobia",
                            backend.isInstalled(zinnia) === 1 && shell.installedBy(zinnia) === "fake")
                smoke.check("downloads: the page shows Play again",
                            !shell.gamePage.jobBlock.visible && shell.gamePage.playButton.visible
                            && shell.gamePage.installed)
                return waitUntil(() => shell.snackbar.message === qsTrId("install.done.install").arg(backend.gameName(zinnia)), 3000)
            },
            () => {
                smoke.check("downloads: the snackbar says it is downloaded (" + shell.snackbar.message + ")",
                            shell.snackbar.message === qsTrId("install.done.install").arg(backend.gameName(zinnia)))
                shell.closeDetail()
            },
            1200,
            () => {
                smoke.check("downloads: the button goes with the queue", !shell.downloads.shown)
                // "Check files": the fake store does not answer.
                const c = s.card()
                const menu = c ? s.menuFor(c) : null
                smoke.check("downloads: the menu offers Check files and Delete from disk ("
                            + (menu ? menu.actions.join(",") : "") + ")",
                            menu !== null && menu.actions.indexOf("repair") >= 0 && menu.actions.indexOf("uninstall") >= 0)
                if (menu)
                    menu.trigger(menu.actions.indexOf("repair"))
                return waitUntil(() => shell.snackbar.message === qsTrId("install.error.unreachable"), 5000)
            },
            () => {
                smoke.check("downloads: a failed check of files says why in words (" + shell.snackbar.message + ")",
                            shell.snackbar.message === qsTrId("install.error.unreachable")
                            && backend.isInstalled(zinnia) === 1)
                const c = s.card()
                const menu = c ? s.menuFor(c) : null
                if (menu)
                    menu.trigger(menu.actions.indexOf("uninstall"))
            },
            600,
            () => {
                const menu = shell.gameMenu
                smoke.check("downloads: Delete from disk asks first and says it copies the saves",
                            menu.uninstallDialog.open && menu.uninstallDialog.title === qsTrId("game.uninstall_confirm.title").arg(backend.gameName(zinnia)))
                smoke.check("downloads: nothing is deleted before the yes", backend.isInstalled(zinnia) === 1 && s.job() === null)
                smoke.shot("-uninstall-question")
                menu.uninstallDelete.clicked()
                return waitUntil(() => s.job() !== null && s.job().stage === "saves", 5000)
            },
            () => {
                smoke.check("downloads: the saves are copied first (" + Format.jobState(s.job()) + ")",
                            s.job() !== null && s.job().verb === "uninstall"
                            && Format.jobState(s.job()) === qsTrId("install.state.saves"))
                // Play while it is on its way: refused in words, no launch asked for.
                shell.play(s.game())
                return waitUntil(() => shell.snackbar.message === qsTrId("shell.play_busy").arg(backend.gameName(zinnia)), 3000)
            },
            () => {
                smoke.check("downloads: Play waits for the deletion and says why (" + shell.snackbar.message + ")",
                            shell.snackbar.message === qsTrId("shell.play_busy").arg(backend.gameName(zinnia))
                            && !shell.launchSheet.open && shell.playStateOf(zinnia) === "idle")
                return waitUntil(() => s.job() === null || (s.job().stage === "work" && s.job().going === true), 5000)
            },
            () => {
                const row = shell.downloads.rows.itemAt(0)
                smoke.check("downloads: once the files go, no pause and no cancel ("
                            + (s.job() ? s.job().stage : "ended") + ")",
                            s.job() !== null && row !== null && row.jobId === s.job().job && !row.stoppable
                            && !row.pauseButton.visible && !row.cancelButton.visible)
                return waitUntil(() => s.job() === null && backend.isInstalled(zinnia) === 0, 15000)
            },
            () => {
                smoke.check("downloads: then the game is off the disk, and Download again",
                            backend.isInstalled(zinnia) === 0 && shell.installedBy(zinnia) === ""
                            && backend.installBlockOf(zinnia) === "")
                return waitUntil(() => shell.snackbar.message === qsTrId("install.done.uninstall").arg(backend.gameName(zinnia)), 3000)
            },
            () => {
                smoke.check("downloads: the snackbar says it is off the disk (" + shell.snackbar.message + ")",
                            shell.snackbar.message === qsTrId("install.done.uninstall").arg(backend.gameName(zinnia)))
                // A cancelled download, downloaded by Enter on the chosen drive.
                shell.install(s.game())
                return waitUntil(() => dialog().open && dialog().plan !== null && !dialog().planning, 5000)
            },
            300,
            () => {
                const onD = driveCards().find(c => c.selected)
                smoke.check("downloads: the dialog asks again, the focus on the chosen drive",
                            onD !== undefined && onD.activeFocus)
                Theme.keyboard = true
                backend.smokeKey(Qt.Key_Return, 0)
                return waitUntil(() => s.job() !== null && s.job().state === "running", 5000)
            },
            () => {
                const row = shell.downloads.rows.itemAt(0)
                if (row)
                    row.cancelButton.clicked()
                return waitUntil(() => s.job() === null, 5000)
            },
            () => {
                smoke.check("downloads: cancel ends the job, the game stays not installed",
                            s.job() === null && backend.isInstalled(zinnia) === 0)
                return waitUntil(() => shell.snackbar.message === qsTrId("install.cancelled").arg(backend.gameName(zinnia)), 3000)
            },
            () => {
                smoke.check("downloads: the snackbar says what's downloaded stays (" + shell.snackbar.message + ")",
                            shell.snackbar.message === qsTrId("install.cancelled").arg(backend.gameName(zinnia)))
                // The games' switch off (D11): the download waits. Not where the daemon keeps
                // no settings (`fail`): there the switch never reaches it.
                if (smoke.fake === "fail") {
                    steps = []
                    s.done()
                    return "wait"
                }
                shell.prefs.set("installs.download", false)
                shell.install(s.game())
                return waitUntil(() => dialog().open && dialog().plan !== null && !dialog().planning, 5000)
            },
            300,
            () => {
                click(dialog().downloadButton)
                return waitUntil(() => s.waiting() !== null, 5000)
            },
            () => {
                const w = s.waiting()
                const fix = Format.jobFix(w)
                smoke.check("downloads: with the switch off the download waits, in words, with Turn on ("
                            + (w ? Format.jobState(w) : "none") + ")",
                            w !== null && Format.jobState(w) === qsTrId("install.state.downloads_off")
                            && Format.jobWaitsForFix(w) && fix !== null && fix.action === "downloads_on"
                            && backend.isInstalled(zinnia) === 0)
                smoke.check("downloads: the snackbar says it waits for the switch (" + shell.snackbar.message + ")",
                            shell.snackbar.message === qsTrId("install.state.downloads_off"))
                if (w)
                    shell.fixJob(w, null)
                return waitUntil(() => s.job() !== null && s.job().state === "running", 5000)
            },
            () => {
                smoke.check("downloads: Turn on turns the switch on, and the download goes on by itself",
                            shell.prefs.values["installs.download"] === true && s.job() !== null
                            && s.job().state === "running")
                const j = s.job()
                if (j)
                    shell.controlJob("cancel", j)
                return waitUntil(() => s.job() === null, 5000)
            },
            () => {
                s.done()
            }
        ]
        next()
    }

    // Holds the walk until `condition` holds (checked every 50 ms), at most `ms`.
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
                s.next()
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
        onTriggered: s.next()
    }
}
