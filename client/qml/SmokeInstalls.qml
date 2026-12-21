import QtQuick
import Asobia.Kit
import Asobia.App

// The smoke test's walk through Asobia's own downloads (protocol 1.16, docs/spec/install.md,
// "The window"), run by Smoke.qml after adding a game; `begin(done)` holds the walk and calls
// `done` at the end. Only against the fake daemon's ordinary library: its queue is the real
// one (asobia-install) with the fake engine, which downloads nothing (src/fake_install.rs).
// Zinnia Falls is the Epic game it downloads.
//
// It checks: Download of Zinnia Falls asks "Download “X”?" first (parts/InstallDialog.qml: the
// fake daemon's plan, two drives side by side, D chosen and focused, C without room and not
// to be chosen, the size, the folder, the saves, Windows' parts; Change picks a folder of
// Windows, which keeps Download off and says why, and back), then queues a job (the snackbar
// says so) and asks nothing of Zephyr Vale, which keeps no Download; the card says what
// happens and shows its line, its quick button turns pause and stands above the line; the
// rail's Downloads comes, has a name and a keyboard path; Ctrl+J opens the downloads pane with
// the focus on the game's row, Esc closes it and gives the focus back, the rail's Downloads
// opens and closes it too; pause and resume; the game page shows the job on Play itself (kit
// PlayPill) with resume and stop beside it; the download ends installed by Asobia, the page's
// pill is Play again, the snackbar and pane offer Play unless the job says startLater, and the rail's
// Downloads goes (the game's page was open: seen); "Check files" fails in words (the fake
// store does not answer), the card keeps "Didn't work" with Try again, its snackbar stays
// with Try again, the rail shows a failure, the pane lists it under "Done" with Try again and
// Dismiss, and Dismiss takes it away, from the card too; "Delete from disk" asks first, says
// it copies the saves and that the files go for good, on the danger button, copies them;
// meanwhile the menu's Check files and Delete are off and say why; Play is refused while the
// deletion is on its way (and says why); once the files go its row has no pause and its Stop
// is off; then the game is not installed again; Stop in a row's menu ends a download
// (Download by Enter on the chosen drive), the snackbar says what's downloaded stays, and the
// game stays not installed; with the games' switch off (`installs.download`, D11) a download
// waits ("Waiting: game downloads are off", its fix "Turn on"), and the fix turns the switch
// on and the download goes on by itself.
Item {
    id: s

    required property var smoke
    readonly property var shell: smoke.shell
    readonly property var backend: smoke.backend
    readonly property string zinnia: "epic-zinniafalls-7a2c9e14b3d05f68"
    readonly property string zephyr: "epic-zephyrvale-0d4e2c1b9a8f7e65"
    property var steps: []
    property var done: null
    // What had the focus before Ctrl+J opened the pane: it gets it back.
    property Item focusBefore: null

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
                smoke.check("downloads: no Downloads in the rail while the queue is empty",
                            !shell.navRail.jobsShown && !shell.downloads.open)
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
                smoke.check("downloads: the card says it downloads and shows its line (" + (c ? c.fact : "no card") + ")",
                            c !== null && c.job !== null && c.lineJob !== null && c.jobLine.progress >= 0
                            && c.fact.startsWith(qsTrId("install.state.downloading")))
                const q = c ? c.quickItem : null
                smoke.check("downloads: the card's quick button is the pause, above the line, its ring round it ("
                            + (c ? c.quickMode + ", " + c.quickHitItem.Accessible.name : "") + ")",
                            c !== null && c.quickMode === "pause"
                            && c.quickHitItem.Accessible.name === qsTrId("card.pause_named").arg(c.name)
                            && q.y + q.height <= c.coverItem.height - Theme.space150 - Theme.downloadBarHeight - Theme.space100 + 0.5
                            && !c.jobRing.standalone)
                const r = shell.navRail
                smoke.check("downloads: the rail's Downloads shows, named, on the Tab path (" + r.jobsTip + ")",
                            r.jobsShown && r.jobsItem.visible && r.jobsItem.Accessible.name !== ""
                            && r.jobsItem.activeFocusOnTab && r.jobsCount === 1)
                s.focusBefore = shell.activeFocusItem
                backend.smokeKey(Qt.Key_J, Qt.ControlModifier)
            },
            700,
            () => {
                const d = shell.downloads
                const row = d.activeRows.itemAt(0)
                smoke.check("downloads: Ctrl+J opens the pane with the game, its focus on the row ("
                            + (shell.activeFocusItem ? shell.activeFocusItem.toString() : "none") + ")",
                            d.open && d.visible && d.activeRows.count === 1 && row !== null
                            && row.name === backend.gameName(zinnia) && row.activeFocus
                            && row.Accessible.role === Accessible.ListItem)
                smoke.check("downloads: the pane pushes the content on a wide window (" + Math.round(d.pushWidth) + ")",
                            !d.pushes || Math.abs(d.pushWidth - (d.paneWidth + Theme.paneSpacer)) < 1)
                backend.smokeKey(Qt.Key_Escape, 0)
            },
            700,
            () => {
                const d = shell.downloads
                smoke.check("downloads: Esc closes the pane and gives the focus back",
                            !d.open && !d.visible && shell.activeFocusItem === s.focusBefore)
                shell.navRail.jobsClicked()
                const opened = d.open
                shell.navRail.jobsClicked()
                smoke.check("downloads: the rail's Downloads opens the pane and closes it again", opened && !d.open)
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
                const pill = detail.playButton
                smoke.check("downloads: the page's Play is the job itself, resume and stop beside it ("
                            + pill.mode + ", " + pill.label + ")",
                            pill.visible && pill.mode === "job" && pill.waiting
                            && pill.label === qsTrId("install.state.paused")
                            && pill.Accessible.name === qsTrId("game.pill.open_downloads").arg(backend.gameName(zinnia)).arg(pill.label)
                            && detail.pauseButton.visible && detail.pauseButton.icon === "download"
                            && detail.pauseButton.Accessible.name === qsTrId("downloads.resume")
                            && detail.stopButton.visible && detail.stopButton.Accessible.name === qsTrId("downloads.stop"))
                smoke.check("downloads: the page's Tab path: pill, pause, stop",
                            pill.nextItemInFocusChain(true) === detail.pauseButton
                            && detail.pauseButton.nextItemInFocusChain(true) === detail.stopButton)
                smoke.shot("-page-download")
                detail.pauseButton.clicked()
                return waitUntil(() => s.job() !== null && s.job().state === "running", 5000)
            },
            () => {
                smoke.check("downloads: resume from the page runs the job again",
                            s.job() !== null && s.job().state === "running"
                            && shell.gamePage.pauseButton.Accessible.name === qsTrId("downloads.pause")
                            && !shell.gamePage.playButton.waiting)
                return waitUntil(() => s.job() === null && backend.isInstalled(zinnia) === 1, 20000)
            },
            () => {
                smoke.check("downloads: the download ends installed by Asobia",
                            backend.isInstalled(zinnia) === 1 && shell.installedBy(zinnia) === "fake")
                smoke.check("downloads: the page's pill is Play again, no pause or stop (" + shell.gamePage.playButton.mode + ")",
                            shell.gamePage.playButton.mode === "play" && !shell.gamePage.pauseButton.visible
                            && !shell.gamePage.stopButton.visible && shell.gamePage.installed)
                return waitUntil(() => shell.snackbar.message === qsTrId("install.done.install").arg(backend.gameName(zinnia)), 3000)
            },
            () => {
                smoke.check("downloads: the snackbar says it is downloaded, with Play, and hides by itself ("
                            + shell.snackbar.message + ")",
                            shell.snackbar.message === qsTrId("install.done.install").arg(backend.gameName(zinnia))
                            && shell.snackbar.actionLabel === qsTrId("game.play") && !shell.snackbar.sticky)
                shell.closeDetail()
            },
            1200,
            () => {
                smoke.check("downloads: the rail's Downloads goes with the queue (the game's page was open: seen)",
                            !shell.navRail.jobsShown && shell.unseenDone === 0)
                shell.openDownloads()
            },
            700,
            () => {
                const row = shell.downloads.allRows().find(r => r.job.game === zinnia)
                smoke.check("downloads: the finished game has Play in the pane", !!row && row.playButton.visible)
                // Replay the same end as a store that can download but cannot launch yet.
                // Its id is already known, so ask for the notification explicitly.
                if (!row) {
                    shell.closeDownloads()
                    return
                }
                const later = Object.assign({}, row.job, { startLater: true })
                shell.jobsStandIn = JSON.stringify(shell.installJobs.map(j => j.job === later.job ? later : j))
                shell.tellEnded([later], false)
                smoke.check("downloads: startLater hides Play in the pane",
                            row.job.startLater && !row.playButton.visible)
                smoke.check("downloads: startLater explains the limitation without offering Play",
                            shell.snackbar.message === qsTrId("install.done.start_later").arg(backend.gameName(zinnia))
                            && shell.snackbar.actionLabel === "" && shell.snackAction === null && !shell.snackbar.sticky)
                shell.jobsStandIn = ""
                shell.closeDownloads()
            },
            700,
            () => {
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
                const f = s.card()
                // The fake store does not answer: "The store is quiet", and its fix is Try now.
                smoke.check("downloads: the card keeps the failure in words, the line in the error colour, Try again ("
                            + (f ? f.fact + ", " + f.quickMode : "no card") + ")",
                            f !== null && f.failed && f.fact === qsTrId("install.state.store_quiet")
                            && f.jobLine.failed && f.quickMode === "retry"
                            && f.quickHitItem.Accessible.name === qsTrId("card.retry_named").arg(f.name))
                smoke.check("downloads: the failure stays in the snackbar with Try now, and in the rail",
                            shell.snackbar.sticky && shell.snackbar.actionLabel === qsTrId("install.fix.try_now")
                            && shell.navRail.jobsShown && shell.navRail.jobsFailed === 1)
                shell.openDownloads()
            },
            700,
            () => {
                const d = shell.downloads
                const row = d.endedRows.count > 0 ? d.endedRows.itemAt(0) : null
                smoke.check("downloads: the pane lists it under Done with Try now and Dismiss",
                            d.open && row !== null && row.failed && row.actionButton.visible
                            && row.actionButton.label === qsTrId("install.fix.try_now") && row.dismissButton.visible)
                if (row)
                    row.dismissButton.clicked()
            },
            300,
            () => {
                const c = s.card()
                smoke.check("downloads: Dismiss takes the failure away (rail gone, the card back to its fact)",
                            shell.unseenFailed === 0 && !shell.navRail.jobsShown
                            && !shell.endedJobs.some(j => j.state === "failed")
                            && c !== null && !c.failed && c.quickMode !== "retry")
                shell.closeDownloads()
            },
            700,
            () => {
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
                smoke.check("downloads: the question says the files go for good, on the danger button",
                            menu.uninstallDialog.forGoodText.text === qsTrId("game.uninstall_confirm.for_good")
                            && menu.uninstallDelete.variant === "danger")
                smoke.shot("-uninstall-question")
                menu.uninstallDelete.clicked()
                return waitUntil(() => s.job() !== null && s.job().stage === "saves", 5000)
            },
            () => {
                smoke.check("downloads: the saves are copied first (" + Format.jobState(s.job()) + ")",
                            s.job() !== null && s.job().verb === "uninstall"
                            && Format.jobState(s.job()) === qsTrId("install.state.saves"))
                // Meanwhile the menu keeps Check files and Delete, off, and says why.
                const c = s.card()
                const menu = c ? s.menuFor(c) : null
                const repair = menu ? menu.items[menu.actions.indexOf("repair")] : null
                const remove = menu ? menu.items[menu.actions.indexOf("uninstall")] : null
                smoke.check("downloads: while Asobia works on the game, Check files and Delete are off and say why",
                            repair !== null && remove !== null && repair.enabled === false && remove.enabled === false
                            && repair.note === qsTrId("game.menu.wait_for_job") && remove.note === repair.note)
                if (menu) {
                    const row = menu.rowAt(menu.actions.indexOf("repair"))
                    smoke.check("downloads: the item that is off still takes the focus and reads its reason",
                                row !== null && row.focusable && row.Accessible.description === repair.note)
                    menu.close()
                }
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
                const row = shell.downloads.activeRows.itemAt(0)
                const menu = shell.downloads.rowMenu
                if (row)
                    shell.downloads.openMenu(row, false)
                smoke.check("downloads: once the files go, no pause and its Stop is off, with why ("
                            + (s.job() ? s.job().stage : "ended") + ")",
                            s.job() !== null && row !== null && row.jobId === s.job().job && !row.stoppable
                            && !row.pauseButton.visible && menu.items.length > 0 && menu.items[0].enabled === false
                            && menu.items[0].note !== "")
                menu.close()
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
                const row = shell.downloads.activeRows.itemAt(0)
                if (row) {
                    shell.downloads.openMenu(row, false)
                    shell.downloads.rowMenu.trigger(0)
                }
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
                    Theme.keyboard = false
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
            // A waiting download the player dismissed stays dismissed when the switch comes back
            // on for another reason: nothing starts by itself.
            () => {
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
                smoke.check("downloads: a waiting download stands with the jobs on their way, waiting, not failed ("
                            + shell.waitingJobs.length + ", " + shell.navRail.jobsFailed + ")",
                            w !== null && shell.waitingJobs.indexOf(w) >= 0 && shell.endedJobs.indexOf(w) < 0
                            && shell.navRail.jobsFailed === 0 && shell.navRail.jobsWaiting)
                if (w)
                    shell.dismissJob(w.job)
                shell.prefs.set("installs.download", true)
            },
            1500,
            () => {
                smoke.check("downloads: a dismissed waiting download does not start when the switch comes back on",
                            s.job() === null && backend.isInstalled(zinnia) === 0)
                // Signed in for a game (Connect Epic): its Download asks its question at once, never
                // the consent again (the listing no longer says "sign in" here).
                shell.afterSignIn(s.game())
                return waitUntil(() => dialog().open, 3000)
            },
            () => {
                smoke.check("downloads: after a sign-in for a game its Download asks its question, not Connect Epic again",
                            dialog().open && !shell.epicAccounts.open)
                dialog().open = false
            },
            300,
            () => {
                // The walk pressed keys (Ctrl+J, Enter on a drive): the rest of the smoke test
                // starts from the mouse, as before it, so a focus that comes back reveals nothing.
                Theme.keyboard = false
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
