pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// "Download “X”?": the question before Asobia downloads a game itself (docs/spec/install.md;
// the plan's draft methods `installs.plan` and `installs.start`, feature `install_plan`). A
// dialog in the middle of the window (kit ModalDialog), opened by the shell's Download
// (Main.qml `install`) when the daemon can plan; a daemon that cannot leaves Download as it
// was (a job in the engine's own folder, no question).
//
//   ask(game) -> installPlan -> the plan: sizes, the drives, the folder, the saves,
//                Windows' parts           -> Download (or "Download next" while another
//                                            game downloads) -> installStart -> the shell
//                                            says "in the downloads" or why not
//   a drive chosen -> installPlan(drive)  (meanwhile a loading indicator in Download's place)
//   Change         -> installPlan(pick)   (the daemon asks for the folder in its own dialog)
//   "Already on your disk?" -> the window's Add a game (the system's file dialog)
//
// Every number and word of the plan is the daemon's: the dialog adds and compares nothing but
// what the drives' cards show (room left after the game). Drives: one or two side by side,
// three and more one under another, full width (any number). A drive without room is listed,
// greyed out, says how much more it needs and cannot be chosen; a folder the daemon refuses
// says why right under it; either keeps Download off with the reason above the buttons.
//
// Keyboard: the focus starts on the chosen drive; the arrows move between drives, Space
// chooses, Enter on the chosen drive downloads; Tab goes on to Change, the text button and
// the two actions. Esc or the scrim cancel.
ModalDialog {
    id: dialog

    required property var shell
    required property var backend

    // The game asked about: { gameId, name } at least.
    property var game: null
    readonly property string gameId: game ? game.gameId : ""
    readonly property string gameName: game ? (game.name || backend.gameName(game.gameId)) : ""
    // The daemon's plan, as JSON parsed (install_link::plan_json), or null while asked.
    property var plan: null
    // A plan is being asked for (the first one, or after a drive or a folder was chosen).
    property bool planning: false
    // The drive the user picked, shown chosen at once while its plan comes.
    property string chosenDisk: ""
    // Another game is on its way: Download becomes "Download next".
    property bool queueBusy: false

    readonly property var disks: plan && plan.disks ? plan.disks : []
    readonly property string disk: chosenDisk !== "" ? chosenDisk : (plan ? plan.disk : "")
    readonly property real needBytes: !plan ? 0 : plan.onDisk >= 0 ? plan.onDisk : Math.max(0, plan.download)
    readonly property var chosen: disks.find(d => d.id === dialog.disk) || null
    readonly property bool roomOk: chosen !== null && chosen.free >= needBytes
    readonly property bool folderOk: plan !== null && plan.refused === ""
    readonly property bool canStart: plan !== null && !planning && roomOk && folderOk && plan.plan !== ""
    // Why Download is off, above the buttons ("" when it is on, or while a plan comes).
    readonly property string blocker: {
        if (!plan || planning)
            return ""
        if (disks.length > 0 && !disks.some(d => d.free >= needBytes))
            //% "None of the drives has room for this game. Free some space and try again."
            return qsTrId("install.dialog.no_drive")
        if (chosen === null)
            //% "Pick a drive for the game."
            return qsTrId("install.dialog.pick_drive")
        if (!roomOk)
            return qsTrId("install.drive_short").arg(Format.bytes(needBytes - chosen.free))
        return ""
    }
    readonly property alias downloadButton: downloadButton
    readonly property alias cancelButton: cancelButton
    readonly property alias foundButton: foundButton
    readonly property alias changeButton: changeButton
    readonly property alias drives: drives

    // ---- what the shell calls
    function ask(g, from, busy) {
        game = g
        plan = null
        chosenDisk = ""
        queueBusy = busy === true
        returnFocus = from || null
        planning = true
        open = true
        backend.installPlan(g.gameId, "", false)
    }
    // The gallery and the smoke test show a plan of their own (no daemon asked).
    function showPlan(g, p, busy) {
        game = g
        chosenDisk = ""
        planning = false
        queueBusy = busy === true
        plan = p
        open = true
    }
    function chooseDisk(id) {
        if (!plan || id === disk || planning)
            return
        chosenDisk = id
        planning = true
        backend.installPlan(gameId, id, false)
    }
    function changeFolder() {
        if (!plan || planning)
            return
        planning = true
        backend.installPlan(gameId, disk, true)
    }
    function start() {
        if (!canStart)
            return
        const id = gameId
        const token = plan.plan
        open = false
        backend.installStart(id, token)
    }
    // "Already on your disk? Find the game's folder": the window's own Add a game.
    function findOnDisk() {
        open = false
        shell.addGame.pick()
    }
    onDismissed: open = false
    onOpenChanged: if (!open) planning = false

    Connections {
        target: dialog.backend
        function onInstallPlanned(id, json, kind) {
            if (!dialog.open || id !== dialog.gameId || !dialog.planning)
                return
            dialog.planning = false
            if (kind !== "") {
                // On its way already (another window started it): the downloads show it.
                dialog.open = false
                dialog.shell.notify(Format.installError(kind, dialog.gameName), "download")
                return
            }
            let parsed = null
            try {
                parsed = JSON.parse(json)
            } catch (e) {
                parsed = null
            }
            if (!parsed) {
                dialog.open = false
                dialog.shell.notify(Format.installError("rpc.internal", dialog.gameName), "download")
                return
            }
            const firstPlan = dialog.plan === null
            dialog.plan = parsed
            dialog.chosenDisk = ""
            if (firstPlan)
                Qt.callLater(dialog.focusFirst)
        }
    }

    //% "Download “%1”?"
    title: qsTrId("install.dialog.title").arg(gameName)

    // ---- the size, beside the game's small cover
    Item {
        width: parent ? parent.width : 0
        height: Theme.jobCoverHeight
        // Under the cover: its place while the picture loads, or when the game has none.
        Surface {
            width: Theme.jobCoverWidth
            height: Theme.jobCoverHeight
            role: "surfaceContainerHighest"
            radius: Theme.cornerSmall
        }
        RoundedImage {
            id: cover
            width: Theme.jobCoverWidth
            height: Theme.jobCoverHeight
            radius: Theme.cornerSmall
            source: dialog.gameId !== "" ? dialog.backend.gameCover(dialog.gameId) : ""
            decodeWidth: Theme.jobCoverWidth * 2
            Accessible.ignored: true
        }
        M3Text {
            id: sizeText
            x: cover.width + Theme.space200
            width: parent.width - x
            anchors.verticalCenter: parent.verticalCenter
            role: "titleMedium"
            wrapMode: Text.Wrap
            text: dialog.plan ? Format.installSize(dialog.plan.download, dialog.plan.onDisk) : ""
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        LoadingIndicator {
            visible: dialog.plan === null
            x: cover.width + Theme.space200
            anchors.verticalCenter: parent.verticalCenter
            size: Theme.space600
            running: visible && dialog.open
            label: qsTrId("install.dialog.title").arg(dialog.gameName)
        }
    }

    Item {
        width: 1
        height: Theme.space150
    }

    // ---- where to install: the drives
    M3Text {
        width: parent ? parent.width : 0
        visible: dialog.plan !== null
        role: "titleSmall"
        color: Theme.contentSurfaceVariant
        text: qsTrId("install.where")
        Accessible.role: Accessible.Heading
        Accessible.name: text
    }
    Item {
        width: 1
        height: Theme.space100
        visible: dialog.plan !== null
    }
    Flow {
        id: drives
        width: parent ? parent.width : 0
        visible: dialog.plan !== null
        spacing: Theme.space100
        readonly property bool column: dialog.disks.length >= 3
        readonly property real cardWidth: column || dialog.disks.length < 2 ? width
                                          : (width - spacing) / 2
        // Side by side, the cards share the tallest one's height.
        readonly property real rowHeight: {
            let h = 0
            for (let i = 0; i < children.length; i++) {
                const c = children[i]
                if (c.chosen !== undefined && c.implicitHeight !== undefined)
                    h = Math.max(h, c.implicitHeight)
            }
            return h
        }
        Accessible.role: Accessible.Grouping
        Accessible.name: qsTrId("install.where")
        Repeater {
            model: dialog.disks
            delegate: DriveCard {
                id: driveCard
                required property var modelData
                disk: modelData
                need: dialog.needBytes
                width: drives.cardWidth
                height: drives.column ? implicitHeight : drives.rowHeight
                // A drive without room is never shown chosen, not even the daemon's own
                // choice: it reads as off, and nothing else at once.
                selected: modelData.id === dialog.disk && modelData.free >= dialog.needBytes
                onChosen: dialog.chooseDisk(modelData.id)
                onConfirmed: dialog.start()
            }
        }
    }

    Item {
        width: 1
        height: Theme.space200
        visible: dialog.plan !== null
    }

    // ---- the folder, and why it cannot be used
    Item {
        width: parent ? parent.width : 0
        visible: dialog.plan !== null
        height: Math.max(changeButton.visible ? changeButton.height : 0, folderText.height)
        Icon {
            id: folderIcon
            anchors.verticalCenter: parent.verticalCenter
            name: "folder_open"
            size: Theme.iconMedium
            color: Theme.contentSurfaceVariant
        }
        M3Text {
            id: folderText
            x: folderIcon.width + Theme.space150
            width: parent.width - x - (changeButton.visible ? changeButton.width + Theme.space100 : 0)
            anchors.verticalCenter: parent.verticalCenter
            role: "bodyLarge"
            // A long path is cut in its middle: its start (the disk's folder) and its end
            // (the game's) stay.
            elide: Text.ElideMiddle
            //% "Folder: %1"
            text: qsTrId("install.dialog.folder").arg(dialog.plan ? dialog.plan.folder : "")
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        Button {
            id: changeButton
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            visible: dialog.plan !== null && dialog.plan.canPick === true
            enabled: !dialog.planning
            variant: "text"
            //% "Change"
            label: qsTrId("install.dialog.change")
            onClicked: dialog.changeFolder()
        }
    }
    M3Text {
        width: parent ? parent.width : 0
        visible: dialog.plan !== null && dialog.plan.refused !== ""
        leftPadding: Theme.iconMedium + Theme.space150
        role: "bodyMedium"
        color: Theme.error
        wrapMode: Text.Wrap
        text: dialog.plan ? Format.folderRefused(dialog.plan.refused) : ""
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    // ---- the account, the saves, Windows' parts: a line each, with its icon
    Item {
        width: 1
        height: Theme.space100
        visible: dialog.plan !== null
    }
    Repeater {
        model: {
            const p = dialog.plan
            if (!p)
                return []
            const lines = []
            if (p.accounts && p.accounts.length >= 2)
                //% "From account: %1"
                lines.push({ icon: "storefront", text: qsTrId("install.dialog.account").arg(p.accounts[0]) })
            lines.push({
                icon: "cloud_sync",
                text: p.saves === "known"
                      //% "I'll copy your saves before every launch"
                      ? qsTrId("install.dialog.saves_known")
                      //% "I'll find where the saves live after installing"
                      : qsTrId("install.dialog.saves_later")
            })
            if (p.windowsParts)
                lines.push({
                    icon: "extension",
                    //% "I'll also add the Windows parts it needs. Windows may ask for permission, that's fine."
                    text: qsTrId("install.dialog.windows_parts")
                })
            return lines
        }
        delegate: Item {
            id: line
            required property var modelData
            width: parent ? parent.width : 0
            height: Math.max(Theme.iconMedium, lineText.height) + Theme.space100
            Icon {
                id: lineIcon
                y: Math.max(0, (lineText.lineCount > 1 ? 0 : (lineText.height - height) / 2))
                name: line.modelData.icon
                size: Theme.iconMedium
                color: Theme.contentSurfaceVariant
            }
            M3Text {
                id: lineText
                x: lineIcon.width + Theme.space150
                width: parent.width - x
                role: "bodyLarge"
                wrapMode: Text.Wrap
                text: line.modelData.text
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
        }
    }

    // ---- why Download is off
    M3Text {
        width: parent ? parent.width : 0
        visible: text !== ""
        topPadding: Theme.space100
        role: "bodyMedium"
        color: Theme.error
        wrapMode: Text.Wrap
        text: dialog.blocker
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    // ---- the actions: "Already on your disk?" leading, Cancel and Download trailing. When
    // the three do not fit in one line, the text button takes a line of its own above.
    footer: Item {
        id: actions
        width: parent ? parent.width : 0
        readonly property bool stacked: foundButton.implicitWidth + Theme.space200 + trailing.width > width
        height: stacked ? Theme.space500 * 2 + Theme.space100 : Theme.space500
        Button {
            id: foundButton
            anchors.left: parent.left
            y: 0
            height: Theme.space500
            variant: "text"
            //% "Already on your disk? Find the game's folder"
            label: qsTrId("install.dialog.found")
            onClicked: dialog.findOnDisk()
        }
        Row {
            id: trailing
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            height: Theme.space500
            spacing: Theme.space100
            Button {
                id: cancelButton
                anchors.verticalCenter: parent.verticalCenter
                variant: "text"
                label: qsTrId("epic.cancel")
                onClicked: dialog.open = false
            }
            Item {
                width: Math.max(downloadButton.implicitWidth, Theme.space500)
                height: parent.height
                Button {
                    id: downloadButton
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    visible: !dialog.planning && dialog.plan !== null
                    enabled: dialog.canStart
                    variant: "filled"
                    icon: "download"
                    label: dialog.queueBusy
                           //% "Download next"
                           ? qsTrId("install.dialog.next")
                           : qsTrId("game.download")
                    onClicked: dialog.start()
                }
                // While the room is checked: a loading indicator where Download stands.
                LoadingIndicator {
                    anchors.centerIn: parent
                    visible: dialog.planning && dialog.plan !== null
                    size: Theme.space500
                    running: visible && dialog.open
                    //% "Checking the room on the drive"
                    label: qsTrId("install.dialog.checking")
                }
            }
        }
    }
}
