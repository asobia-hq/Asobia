pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// ASOBIA_PROBE=installdialog: pictures of the Download dialog (parts/InstallDialog.qml), the
// games' switch and the waiting states (the plan's 3.10), and the Epic card and consent
// (parts/EpicCard.qml, parts/EpicAccounts.qml), in the real window on the offscreen platform,
// saved with grabToImage into ASOBIA_GALLERY_DIR, one PNG per scene:
//
//   dialog-<drives>-<theme>-<w>   one, two, three, four and five drives (three and more in a column)
//   dialog-full, -refused, -next, -accounts, -checking   no drive with room; a folder of
//                                 Windows; "Download next"; two accounts and saves found later;
//                                 the loading indicator in Download's place
//   settings-network-<theme>      "Trailers and network" with "Download games"
//   states-<theme>                each waiting or failed state: its word, its line, its reason
//                                 and its fix, on a downloads-panel row and on Play
//   epic-cards-<theme>            the card in each state; epic-consent-<theme>, the consent
//
// The plans are made up here (the fake daemon's own plan is walked in SmokeInstalls.qml), so
// every case shows at once. Less motion: every part at its state.
Item {
    id: p

    required property var smoke
    readonly property var shell: smoke.shell
    readonly property var backend: smoke.backend
    readonly property string galleryDir: backend.env("ASOBIA_GALLERY_DIR").replace(/\\/g, "/")
    readonly property real gib: 1024 * 1024 * 1024
    readonly property var game: ({ gameId: "epic-zinniafalls-7a2c9e14b3d05f68", name: "Zinnia Falls" })
    property var shots: []
    property int saved: 0
    property int failedShots: 0
    property Item overlay: null

    function disk(id, name, free, total) {
        return { id: id, name: name, free: free * gib, total: total * gib }
    }
    function plan(disks, chosen, extra) {
        const base = {
            plan: "probe", download: 38.1 * gib, onDisk: 45.2 * gib, disks: disks, disk: chosen,
            folder: "Games\\Zinnia Falls", refused: "", canPick: true, saves: "known",
            windowsParts: true, accounts: []
        }
        return Object.assign(base, extra || {})
    }
    readonly property var system: disk("C", "System", 2.5, 237)
    readonly property var games: disk("D", "Games", 120, 931)
    readonly property var plans: ({
        "1": plan([disk("C", "", 412, 953)], "C", { windowsParts: false }),
        "2": plan([system, games], "D"),
        "3": plan([system, games, disk("E", "Media", 1800, 3726)], "D"),
        "4": plan([system, games, disk("E", "Media", 1800, 3726), disk("F", "Backup", 3, 465)], "D"),
        "5": plan([system, games, disk("E", "Media", 1800, 3726), disk("F", "Backup", 3, 465),
                   disk("G", "Archive", 600, 1863)], "D"),
        "full": plan([system, disk("D", "Games", 3, 931)], "D"),
        "refused": plan([system, games], "D", { folder: "Windows\\Zinnia Falls", refused: "system" }),
        "accounts": plan([system, games], "D", { accounts: ["Kitsune", "Mori"], saves: "later", windowsParts: false })
    })

    function pictures() {
        if (galleryDir === "") {
            smoke.check("install dialog pictures: ASOBIA_GALLERY_DIR names the folder", false)
            smoke.finish()
            return
        }
        smoke.hangGuard.interval = 600000
        smoke.hangGuard.restart()
        Theme.reducedMotion = true
        const list = []
        for (const dark of [true, false]) {
            const t = dark ? "dark" : "light"
            for (const n of ["1", "2", "3", "4", "5"])
                list.push({ name: "dialog-" + n + "-" + t + "-1280", kind: "dialog", plan: n, dark: dark, w: 1280, h: 800 })
            list.push({ name: "settings-network-" + t, kind: "settings", dark: dark, w: 1280, h: 800 })
            list.push({ name: "states-" + t, kind: "states", dark: dark, w: 1280, h: 900 })
            list.push({ name: "epic-cards-" + t, kind: "epic", dark: dark, w: 1280, h: 1000 })
            list.push({ name: "epic-consent-" + t, kind: "consent", dark: dark, w: 1280, h: 800 })
        }
        for (const n of ["2", "3"])
            list.push({ name: "dialog-" + n + "-dark-600", kind: "dialog", plan: n, dark: true, w: 600, h: 800 })
        list.push({ name: "dialog-2-dark-1920", kind: "dialog", plan: "2", dark: true, w: 1920, h: 1080 })
        list.push({ name: "dialog-full-dark", kind: "dialog", plan: "full", dark: true, w: 1280, h: 800 })
        list.push({ name: "dialog-refused-dark", kind: "dialog", plan: "refused", dark: true, w: 1280, h: 800 })
        list.push({ name: "dialog-refused-light", kind: "dialog", plan: "refused", dark: false, w: 1280, h: 800 })
        list.push({ name: "dialog-next-dark", kind: "dialog", plan: "2", busy: true, dark: true, w: 1280, h: 800 })
        list.push({ name: "dialog-accounts-dark", kind: "dialog", plan: "accounts", dark: true, w: 1280, h: 800 })
        list.push({ name: "dialog-checking-dark", kind: "dialog", plan: "2", planning: true, dark: true, w: 1280, h: 800 })
        list.push({ name: "states-dark-600", kind: "states", dark: true, w: 600, h: 1100 })
        shots = list
        next()
    }

    function clear() {
        shell.installDialog.open = false
        shell.epicAccounts.open = false
        shell.closeSettings()
        if (overlay) {
            overlay.destroy()
            overlay = null
        }
    }
    function next() {
        clear()
        if (shots.length === 0) {
            smoke.check("install dialog pictures: " + saved + " saved into ASOBIA_GALLERY_DIR", failedShots === 0 && saved > 0)
            smoke.finish()
            return
        }
        const sh = shots[0]
        Theme.setDark(sh.dark, false)
        shell.width = sh.w
        shell.height = sh.h
        setup.pending = sh
        setup.restart()
    }
    // A moment for the old dialog to fade and the window to take its size, then the scene.
    Timer {
        id: setup
        property var pending: null
        interval: 500
        onTriggered: {
            const sh = pending
            if (sh.kind === "dialog") {
                shell.installDialog.showPlan(p.game, p.plans[sh.plan], sh.busy === true)
                if (sh.planning)
                    shell.installDialog.planning = true
                Theme.keyboard = true
            } else if (sh.kind === "consent") {
                shell.epicAccounts.add(null, true, false)
            } else if (sh.kind === "settings") {
                shell.openSettings()
                const page = shell.settingsPage
                const index = page.sections.findIndex(s => s.id === "trailers")
                if (index >= 0)
                    Qt.callLater(() => page.goToSection(index))
            } else {
                p.overlay = (sh.kind === "states" ? statesScene : epicScene).createObject(shell.contentItem)
            }
            shoot.pending = sh
            shoot.restart()
        }
    }
    Timer {
        id: shoot
        property var pending: null
        interval: 900
        onTriggered: {
            const sh = pending
            const path = p.galleryDir + "/" + sh.name + ".png"
            const ok = shell.contentItem.grabToImage(r => {
                const done = r.saveToFile(path)
                smoke.check("install dialog pictures: " + sh.name + " saved", done)
                if (done)
                    p.saved += 1
                else
                    p.failedShots += 1
                after.restart()
            })
            if (!ok) {
                p.failedShots += 1
                after.restart()
            }
        }
    }
    Timer {
        id: after
        interval: 200
        onTriggered: {
            Theme.keyboard = false
            p.shots.shift()
            p.next()
        }
    }

    // ---- the waiting and failed states: a downloads-panel row and Play for each
    Component {
        id: statesScene
        Surface {
            anchors.fill: parent
            z: 1000
            role: "surface"
            readonly property var jobs: [
                { job: "a", game: p.game.gameId, verb: "install", state: "failed", error: "install.network_off", done: 13 * p.gib, total: 38 * p.gib },
                { job: "b", game: p.game.gameId, verb: "install", state: "failed", error: "install.no_space", done: 21 * p.gib, total: 38 * p.gib },
                { job: "c", game: p.game.gameId, verb: "install", state: "failed", error: "install.unreachable", done: 5 * p.gib, total: 38 * p.gib },
                { job: "d", game: p.game.gameId, verb: "install", state: "failed", error: "install.cannot_write", done: 0, total: 38 * p.gib },
                { job: "e", game: p.game.gameId, verb: "install", state: "failed", error: "install.signed_out", done: 2 * p.gib, total: 38 * p.gib },
                { job: "f", game: p.game.gameId, verb: "install", state: "held", error: "", done: 9 * p.gib, total: 38 * p.gib }
            ]
            Column {
                x: Theme.space300
                y: Theme.space300
                width: parent.width - 2 * Theme.space300
                spacing: Theme.space150
                Repeater {
                    model: parent.parent.jobs
                    delegate: Surface {
                        id: row
                        required property var modelData
                        readonly property var fix: Format.jobFix(modelData, true)
                        readonly property bool waits: modelData.state === "held" || Format.jobWaitsForFix(modelData)
                        // Narrow, Play stands under the words instead of beside them.
                        readonly property bool wide: width >= 900
                        width: parent.width
                        height: (wide ? Math.max(rowColumn.height, pill.height)
                                      : rowColumn.height + Theme.space150 + pill.height) + 2 * Theme.space150
                        role: "surfaceContainerLow"
                        radius: Theme.cornerMedium
                        Rectangle {
                            id: miniCover
                            x: Theme.space150
                            y: Theme.space150
                            width: Theme.jobCoverWidth
                            height: Theme.jobCoverHeight
                            radius: Theme.cornerSmall
                            color: Theme.tertiaryContainer
                        }
                        Column {
                            id: rowColumn
                            x: miniCover.x + miniCover.width + Theme.space150
                            y: Theme.space150
                            width: parent.width - x - (row.wide ? pill.width + Theme.space400 : Theme.space150)
                            spacing: Theme.space50
                            M3Text {
                                role: "titleSmall"
                                text: p.game.name
                            }
                            M3Text {
                                role: "bodySmall"
                                color: row.waits ? Theme.contentSurfaceVariant : Theme.error
                                text: Format.jobState(row.modelData)
                            }
                            ProgressLine {
                                width: parent.width
                                height: Theme.downloadBarHeight
                                progress: Format.jobProgress(row.modelData)
                                waiting: row.waits
                                failed: !row.waits
                                label: Format.jobState(row.modelData)
                            }
                            M3Text {
                                width: parent.width
                                role: "bodySmall"
                                color: Theme.contentSurfaceVariant
                                wrapMode: Text.Wrap
                                // The reason, when it says more than the state's word.
                                text: row.modelData.state === "failed"
                                      && Format.jobEnded(row.modelData, p.game.name) !== Format.jobState(row.modelData)
                                      ? Format.jobEnded(row.modelData, p.game.name) : ""
                            }
                            Button {
                                visible: row.fix !== null
                                variant: "tonal"
                                label: row.fix ? row.fix.label : ""
                            }
                        }
                        PlayPill {
                            id: pill
                            x: row.wide ? parent.width - width - Theme.space150 : rowColumn.x
                            y: row.wide ? (parent.height - height) / 2 : rowColumn.y + rowColumn.height + Theme.space150
                            mode: row.waits ? "job" : "failed"
                            waiting: row.waits
                            progress: Format.jobProgress(row.modelData)
                            actionIcon: row.fix ? row.fix.icon : ""
                            label: row.waits ? Format.jobState(row.modelData) : (row.fix ? row.fix.label : "")
                        }
                    }
                }
            }
        }
    }

    // ---- the Epic card in each state, beside each other
    Component {
        id: epicScene
        Surface {
            anchors.fill: parent
            z: 1000
            role: "surface"
            readonly property var tool: ({ state: "ready", version: "0.21.1", license: "GPL-3.0-or-later" })
            readonly property var looks: [
                { epicSigningIn: false, epic: { tool: tool, accounts: [] } },
                { epicSigningIn: true, epic: { tool: tool, accounts: [], signIn: { state: "waiting", done: 0, account: "", error: "" } } },
                { epicSigningIn: false, epic: { tool: tool, accounts: [{ account: "a1", name: "Fake Player", signedIn: true, games: 42, installed: 3 }] } },
                { epicSigningIn: false, epic: { tool: tool, accounts: [{ account: "a1", name: "Fake Player", signedIn: true, games: 42, installed: 3 },
                                                                       { account: "a2", name: "Mori", signedIn: false, games: 7, installed: 1 }] } },
                { epicSigningIn: false, epic: { tool: tool, accounts: [], signIn: { state: "failed", done: 0, account: "", error: "epic.sign_in_failed" } } },
                { epicSigningIn: false, epic: { tool: { state: "unsupported" }, accounts: [] } }
            ]
            Grid {
                x: Theme.space300
                y: Theme.space300
                columns: 2
                spacing: Theme.space300
                Repeater {
                    model: parent.parent.looks
                    delegate: EpicCard {
                        required property var modelData
                        width: 560
                        page: modelData
                        shell: p.shell
                        backend: p.backend
                    }
                }
            }
        }
    }
}
