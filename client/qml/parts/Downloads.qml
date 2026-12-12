pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The downloads pane (protocol 1.15, docs/spec/install.md, "The window"; the install UI plan,
// 3.6): a side pane at the window's trailing edge (kit SidePane). It pushes the page aside
// when the page keeps its primary minimum beside it, and comes over the content with a scrim
// on a narrower window (modal then: Tab stays inside, a press beside it closes it). The rail's
// Downloads and Ctrl+J open it from anywhere; Esc, the close button and the scrim close it,
// and the focus goes back to whoever had it.
//
// - The head: "Downloads", a close button, and under it how far all of it is ("2 games ·
//   34 %") with "Pause all" (or "Resume all").
// - A row per job on its way: a small cover, the game, what happens ("Downloading · 34 %"),
//   its line (kit ProgressLine, moving only on the daemon's ticks), the sizes and speed;
//   pause (or resume) and a menu ("Stop", "Open the game's page"). A press on the row opens
//   the game's page. The keyboard: Up and Down between the rows, Space pauses or resumes,
//   Enter opens the game, the menu key (or Shift+F10) opens the row's menu.
// - "Done": the jobs that ended, newest first (the daemon keeps the last few). Done: what it
//   is now and Play. Didn't work: why, in the error colour, the one action that helps (Try
//   again, Sign in again, Turn on) and Dismiss. Stopped: a quiet line. "Clear finished" at
//   the end takes away the done and stopped ones (a failure waits for an answer).
// - Nothing at all: "Nothing downloading" and where to look.
//
// Rows belong to jobs, not places: when a job comes, goes or moves, the focus stays on the
// job it was on (or the row now in its place). An uninstall whose files already go has no
// pause and its Stop is off: it ends by itself. The window decides what a press does
// (`shell`): the pane only shows the jobs and asks.
SidePane {
    id: downloads

    required property var shell
    required property var backend
    // The jobs on their way (the shell's activeJobs), in the order they came.
    property var jobs: []
    // The jobs that ended and were not cleared, newest first.
    property var ended: []
    // Bumped at every piece of news of the queue: an unknown size's segment moves on it.
    property int tick: 0
    // The window's own buttons stand over the pane's top trailing corner: the head keeps
    // clear of them.
    property real trailingInset: 0
    // The rows: ids only, changed when a job comes, goes or moves, not at every piece of news
    // (a few times a second), so the rows (and the focus) stay.
    property var jobIds: []
    property var endedIds: []
    readonly property alias activeRows: activeRepeater
    readonly property alias endedRows: endedRepeater
    readonly property alias rowMenu: menu
    readonly property alias list: flick
    readonly property alias pauseAllButton: pauseAll
    readonly property alias closeButton: closer
    readonly property alias clearButton: clearFinished
    readonly property alias emptyState: emptyNote
    readonly property bool empty: jobIds.length === 0 && endedIds.length === 0
    readonly property bool anyPausable: jobs.some(j => downloads.canPause(j) && j.going !== true)
    readonly property bool anyPaused: jobs.some(j => j.state === "paused")

    //% "Downloads"
    title: qsTrId("downloads.title")

    function canPause(job) {
        return job && (job.state === "queued" || job.state === "running" || job.state === "held")
    }
    function jobById(list, id) {
        for (let i = 0; i < list.length; i++) {
            if (list[i].job === id)
                return list[i]
        }
        return null
    }
    function sameIds(a, b) {
        return a.length === b.length && a.every((id, i) => id === b[i])
    }
    onJobsChanged: {
        const ids = jobs.map(j => j.job)
        if (sameIds(ids, jobIds))
            return
        const focus = focusedRow()
        jobIds = ids
        if (focus)
            Qt.callLater(() => restoreFocus(focus))
    }
    onEndedChanged: {
        const ids = ended.map(j => j.job)
        if (sameIds(ids, endedIds))
            return
        const focus = focusedRow()
        endedIds = ids
        if (focus)
            Qt.callLater(() => restoreFocus(focus))
    }

    // Every row, the active ones first, in the order they stand.
    function allRows() {
        const rows = []
        for (let i = 0; i < activeRepeater.count; i++)
            rows.push(activeRepeater.itemAt(i))
        for (let i = 0; i < endedRepeater.count; i++)
            rows.push(endedRepeater.itemAt(i))
        return rows.filter(r => r !== null)
    }
    // Which row has the keyboard, and on what: { id, index, part }, or null.
    function focusedRow() {
        const rows = allRows()
        for (let i = 0; i < rows.length; i++) {
            const part = rows[i].focusedPart()
            if (part !== "")
                return { id: rows[i].jobId, index: i, part: part }
        }
        return null
    }
    // After the rows changed: the same job's part, else the row now in that place, else the
    // first control of the pane.
    function restoreFocus(focus) {
        if (!open)
            return
        const rows = allRows()
        let row = rows.find(r => r.jobId === focus.id) || null
        if (!row && rows.length > 0)
            row = rows[Math.min(focus.index, rows.length - 1)]
        if (row)
            row.takeFocus(row.jobId === focus.id ? focus.part : "row")
        else
            focusFirst()
    }
    // The first row has the keyboard when the pane opens (the close button when there is none).
    function focusStart() {
        const rows = allRows()
        if (rows.length > 0)
            rows[0].takeFocus("row")
        else if (pauseAll.visible)
            pauseAll.forceActiveFocus(Qt.TabFocusReason)
        else
            closer.forceActiveFocus(Qt.TabFocusReason)
    }
    // Up and Down between the rows.
    function stepFocus(from, forward) {
        const rows = allRows()
        const at = rows.indexOf(from)
        const to = at + (forward ? 1 : -1)
        if (at >= 0 && to >= 0 && to < rows.length) {
            Theme.keyboard = true
            rows[to].takeFocus("row")
        }
    }
    // The pane's own first focus (kit SidePane focuses its first control on opening) is put
    // on the first row once it has done so.
    onOpenChanged: {
        if (open)
            Qt.callLater(() => Qt.callLater(() => { if (downloads.open) downloads.focusStart() }))
        else
            menu.close()
    }
    // The row's menu: what it is about, and what each item does.
    property var menuJob: null
    function openMenu(row, byKeys) {
        menuJob = row.job
        const items = []
        //% "Stop"
        items.push({ label: qsTrId("downloads.stop"), icon: "close", key: "stop", enabled: row.stoppable,
                     note: row.stoppable ? "" : Format.installError("install.files_going", row.name) })
        //% "Open the game's page"
        items.push({ label: qsTrId("downloads.open_game"), icon: "stadia_controller", key: "open", group: "game" })
        menu.items = items
        menu.name = row.name
        menu.returnFocus = row.moreButton
        const p = row.moreButton.mapToItem(menu, byKeys ? 0 : row.moreButton.width / 2, row.moreButton.height)
        menu.show(p.x, p.y)
    }

    // ---- the head: close and the title on the window buttons' line; where they leave the
    // title too little room (a narrow window's pane), the title goes on its own line under it.
    Item {
        id: head
        width: downloads.paneWidth
        // On the window buttons' line (they stand that far from the content pane's top).
        y: Theme.space300 + downloads.inset - downloads.frame
        height: Theme.space600 + (titleBeside ? 0 : titleText.height + Theme.space100)
        readonly property real besideX: closer.x + closer.width + Theme.space100
        readonly property real roomBeside: width - besideX - downloads.trailingInset - Theme.space300
        readonly property bool titleBeside: titleText.implicitWidth <= roomBeside
        // A chevron toward the pane's own edge, never the window's close glyph: the window's
        // close stands on the same line at the trailing end.
        IconButton {
            id: closer
            x: Theme.space150
            y: (Theme.space600 - height) / 2
            icon: "chevron_right"
            //% "Close"
            tip: qsTrId("launch.close")
            onClicked: downloads.dismissed()
        }
        M3Text {
            id: titleText
            x: head.titleBeside ? head.besideX : Theme.space300
            y: head.titleBeside ? (Theme.space600 - height) / 2 : Theme.space600 + Theme.space100
            width: Math.max(0, head.titleBeside ? head.roomBeside : head.width - 2 * Theme.space300)
            role: "titleLarge"
            text: downloads.title
            elide: Text.ElideRight
            color: Theme.contentSurface
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }
    }
    // How far all of it is, and pause or resume all.
    Item {
        id: summary
        x: Theme.space300
        y: head.y + head.height + Theme.space100
        width: downloads.paneWidth - 2 * Theme.space300
        // Not for jobs that only wait for the player's fix: nothing to sum up or pause.
        readonly property bool wanted: downloads.jobIds.length > 0 && (downloads.shell.jobsSummary !== "" || pauseAll.visible)
        height: wanted ? Math.max(pauseAll.height, summaryText.implicitHeight) : 0
        visible: wanted
        M3Text {
            id: summaryText
            anchors.verticalCenter: parent.verticalCenter
            width: Math.max(0, parent.width - (pauseAll.visible ? pauseAll.width + Theme.space100 : 0))
            role: "bodyMedium"
            text: downloads.shell.jobsSummary
            color: Theme.contentSurfaceVariant
            elide: Text.ElideRight
            font.features: ({ "tnum": 1 })
        }
        Button {
            id: pauseAll
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            visible: downloads.anyPausable || downloads.anyPaused
            variant: "text"
            label: downloads.anyPausable
                   //% "Pause all"
                   ? qsTrId("downloads.pause_all")
                   //% "Resume all"
                   : qsTrId("downloads.resume_all")
            onClicked: downloads.anyPausable ? downloads.shell.pauseAll() : downloads.shell.resumeAll()
        }
    }

    // ---- the rows
    Flickable {
        id: flick
        x: 0
        y: summary.y + summary.height + Theme.space100
        width: downloads.paneWidth
        height: Math.max(0, downloads.panel.height - y)
        contentWidth: width
        contentHeight: column.implicitHeight + Theme.space300
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        visible: !downloads.empty
        // A row that takes the keyboard comes into view.
        function show(item) {
            const p = item.mapToItem(column, 0, 0)
            if (p.y < contentY)
                contentY = Math.max(0, p.y - Theme.space100)
            else if (p.y + item.height > contentY + height)
                contentY = Math.min(contentHeight - height, p.y + item.height - height + Theme.space100)
        }
        Column {
            id: column
            x: Theme.space150
            width: flick.width - 2 * Theme.space150
            spacing: Theme.space50
            Accessible.role: Accessible.List
            Accessible.name: downloads.title

            Repeater {
                id: activeRepeater
                // By the jobs' ids, not the array itself: the array is new at every piece of
                // news, and rows made anew each time would lose the focus. Each row looks its
                // job up by id, so it never shows another job.
                model: downloads.jobIds
                delegate: jobRow
            }
            // "Done": the jobs that ended, under a line with "Clear finished" at its end.
            Item {
                width: column.width
                height: Math.max(doneTitle.implicitHeight, clearFinished.height) + Theme.space150
                visible: downloads.endedIds.length > 0
                M3Text {
                    id: doneTitle
                    x: Theme.space150
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: (clearFinished.height - height) / 2
                    width: Math.max(0, parent.width - x - (clearFinished.visible ? clearFinished.width + Theme.space100 : 0))
                    role: "titleSmall"
                    //% "Done"
                    text: qsTrId("downloads.finished")
                    color: Theme.primary
                    elide: Text.ElideRight
                    Accessible.role: Accessible.Heading
                    Accessible.name: text
                }
                Button {
                    id: clearFinished
                    anchors.right: parent.right
                    anchors.bottom: parent.bottom
                    visible: downloads.ended.some(j => j.state !== "failed")
                    variant: "text"
                    //% "Clear finished"
                    label: qsTrId("downloads.clear_finished")
                    onClicked: downloads.shell.clearFinished()
                }
            }
            Repeater {
                id: endedRepeater
                model: downloads.endedIds
                delegate: jobRow
            }
        }
    }

    // ---- nothing at all
    EmptyState {
        id: emptyNote
        x: 0
        y: flick.y
        width: downloads.paneWidth
        height: Math.max(0, downloads.panel.height - y - Theme.space600)
        visible: downloads.empty
        shape: "cookie12"
        icon: "download_done"
        //% "Nothing downloading"
        title: qsTrId("downloads.empty_title")
        //% "Peek at the library: some of your games aren't on disk yet."
        body: qsTrId("downloads.empty_body")
    }

    // ---- a row: one job, on its way or ended
    Component {
        id: jobRow
        Item {
            id: row
            required property string modelData
            readonly property string jobId: modelData
            readonly property var job: downloads.jobById(downloads.jobs, jobId)
                                       || downloads.jobById(downloads.ended, jobId)
                                       || ({ job: jobId, game: "", state: "", verb: "" })
            readonly property bool active: downloads.shell.jobActive(job)
            readonly property bool failed: job.state === "failed"
            // Failed for a reason the player fixes (the switch off, the disk full midway): it
            // stands with the jobs on their way, its line in the waiting colour.
            readonly property bool waitsForFix: failed && Format.jobWaitsForFix(job)
            readonly property bool done: job.state === "done"
            readonly property string name: downloads.shell.gameName(job.game)
            readonly property string cover: downloads.backend.gameCover(job.game)
            // An uninstall whose files already go ends by itself.
            readonly property bool stoppable: active && job.going !== true
            readonly property bool pausable: downloads.canPause(job)
            // Pressed, and its state did not move yet.
            readonly property bool waits: downloads.shell.jobWaits(job)
            // What it is now, in a few words.
            readonly property string stateText: {
                if (active)
                    return Format.jobState(job)
                // A failure that only waits for the player says so in the words of waiting
                // ("Waiting: game downloads are off"), as the card and the game page do.
                if (waitsForFix)
                    return Format.jobState(job)
                if (failed)
                    return Format.installError(job.error || "", name)
                if (job.state === "cancelled")
                    //% "Stopped"
                    return qsTrId("downloads.row.stopped")
                switch (job.verb) {
                //% "Updated"
                case "update": return qsTrId("downloads.row.updated")
                //% "Files in order"
                case "repair": return qsTrId("downloads.row.checked")
                //% "Off the disk"
                case "uninstall": return qsTrId("downloads.row.removed")
                }
                //% "On disk"
                return qsTrId("downloads.row.installed")
            }
            // Done and on the disk: Play.
            readonly property bool playable: done && job.verb !== "uninstall"
            readonly property alias pauseButton: pauseButton
            readonly property alias moreButton: moreButton
            readonly property alias playButton: playButton
            readonly property alias actionButton: actionButton
            readonly property alias dismissButton: dismissButton
            readonly property alias line: line
            readonly property real pad: Theme.space150

            width: column.width
            height: Math.max(cover.height, texts.height) + 2 * pad
            activeFocusOnTab: true
            Accessible.role: Accessible.ListItem
            Accessible.name: name + ", " + stateText
            Accessible.focusable: true
            Accessible.onPressAction: row.openGame()
            onActiveFocusChanged: if (activeFocus) flick.show(row)

            function openGame() {
                downloads.shell.openGameById(job.game)
            }
            function togglePause() {
                if (!stoppable || waits)
                    return
                if (pausable)
                    downloads.shell.controlJob("pause", job)
                else if (job.state === "paused")
                    downloads.shell.controlJob("resume", job)
            }
            function stop() {
                if (stoppable && !waits)
                    downloads.shell.controlJob("cancel", job)
            }
            // "row", "pause", "more", "play", "action", "dismiss" or "" (none of it).
            function focusedPart() {
                if (pauseButton.activeFocus)
                    return "pause"
                if (moreButton.activeFocus)
                    return "more"
                if (playButton.activeFocus)
                    return "play"
                if (actionButton.activeFocus)
                    return "action"
                if (dismissButton.activeFocus)
                    return "dismiss"
                return row.activeFocus ? "row" : ""
            }
            function takeFocus(part) {
                const parts = { pause: pauseButton, more: moreButton, play: playButton,
                                action: actionButton, dismiss: dismissButton }
                const wanted = parts[part]
                if (wanted && wanted.visible && wanted.enabled)
                    wanted.forceActiveFocus(Qt.TabFocusReason)
                else
                    row.forceActiveFocus(Qt.TabFocusReason)
            }

            Keys.onUpPressed: event => { downloads.stepFocus(row, false); event.accepted = true }
            Keys.onDownPressed: event => { downloads.stepFocus(row, true); event.accepted = true }
            Keys.onPressed: event => {
                if (!row.activeFocus)
                    return
                if (event.key === Qt.Key_Space) {
                    row.togglePause()
                    event.accepted = true
                } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                    row.openGame()
                    event.accepted = true
                } else if ((event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier)))
                           && row.active) {
                    downloads.openMenu(row, true)
                    event.accepted = true
                }
            }

            StateLayer {
                anchors.fill: parent
                radius: Theme.cornerMedium
                color: Theme.contentSurface
                hovered: rowHover.hovered
                pressed: rowTap.pressed
                pressX: rowTap.point.pressPosition.x
                pressY: rowTap.point.pressPosition.y
            }
            HoverHandler {
                id: rowHover
            }
            TapHandler {
                id: rowTap
                gesturePolicy: TapHandler.WithinBounds
                onTapped: row.openGame()
            }
            FocusRing {
                shown: row.activeFocus && Theme.keyboard
                targetRadius: Theme.cornerMedium
            }

            // The small cover (2:3), or a plain tile with the game's sign.
            Item {
                id: cover
                x: row.pad
                y: row.pad
                width: Theme.jobCoverWidth
                height: Theme.jobCoverHeight
                Surface {
                    anchors.fill: parent
                    role: "surfaceContainerHighest"
                    radius: Theme.cornerSmall
                    visible: coverImage.status !== Image.Ready
                    Icon {
                        anchors.centerIn: parent
                        name: "stadia_controller"
                        size: Theme.iconMedium
                        color: Theme.contentSurfaceVariant
                    }
                }
                RoundedImage {
                    id: coverImage
                    anchors.fill: parent
                    radius: Theme.cornerSmall
                    source: row.cover
                    decodeWidth: Theme.jobCoverWidth * 2
                    visible: row.cover !== ""
                }
            }

            // On its way: pause (or resume) and the menu, at the trailing end.
            Row {
                id: buttons
                anchors.right: parent.right
                // Icon buttons carry their own air; Play stands on the row's padding.
                anchors.rightMargin: row.playable ? row.pad : Theme.space50
                anchors.verticalCenter: parent.verticalCenter
                spacing: 0
                visible: row.active || row.playable
                IconButton {
                    id: pauseButton
                    anchors.verticalCenter: parent.verticalCenter
                    visible: row.stoppable
                    enabled: !row.waits
                    // Never play_arrow: resuming downloads, it does not play.
                    icon: row.pausable ? "pause" : "download"
                    tip: row.pausable ? qsTrId("card.pause_named").arg(row.name) : qsTrId("card.resume_named").arg(row.name)
                    onClicked: row.togglePause()
                }
                IconButton {
                    id: moreButton
                    anchors.verticalCenter: parent.verticalCenter
                    visible: row.active
                    icon: "more_vert"
                    //% "More: “%1”"
                    tip: qsTrId("downloads.more").arg(row.name)
                    onClicked: downloads.openMenu(row, Theme.keyboard)
                }
                Button {
                    id: playButton
                    anchors.verticalCenter: parent.verticalCenter
                    visible: row.playable
                    variant: "tonal"
                    icon: "play_arrow"
                    //% "Play"
                    label: qsTrId("game.play")
                    Accessible.name: qsTrId("card.play_named").arg(row.name)
                    onClicked: downloads.shell.play({ gameId: row.job.game, name: row.name })
                }
            }

            Column {
                id: texts
                x: cover.x + cover.width + Theme.space150
                y: row.pad
                width: Math.max(0, parent.width - x - (buttons.visible ? buttons.width + Theme.space100 : row.pad))
                spacing: Theme.space50
                M3Text {
                    width: parent.width
                    role: "titleSmall"
                    text: row.name
                    elide: Text.ElideRight
                    color: row.job.state === "cancelled" ? Theme.contentSurfaceVariant : Theme.contentSurface
                }
                M3Text {
                    width: parent.width
                    role: "bodySmall"
                    text: row.stateText
                    wrapMode: row.failed ? Text.Wrap : Text.NoWrap
                    maximumLineCount: row.failed ? 3 : 1
                    elide: Text.ElideRight
                    color: row.failed && !row.waitsForFix ? Theme.error : Theme.contentSurfaceVariant
                    font.features: ({ "tnum": 1 })
                }
                Item {
                    width: parent.width
                    height: line.height + Theme.space100
                    visible: row.active || row.waitsForFix
                    ProgressLine {
                        id: line
                        y: Theme.space50
                        width: parent.width
                        progress: Format.jobProgress(row.job)
                        tick: downloads.tick
                        waiting: row.job.state !== "running"
                        frozen: !downloads.visible
                        label: row.name
                    }
                }
                // The sizes, the speed and the time left: two lines rather than losing the time
                // in a narrow pane.
                M3Text {
                    width: parent.width
                    visible: text !== ""
                    role: "bodySmall"
                    text: row.active || row.waitsForFix ? Format.jobDetail(row.job) : ""
                    wrapMode: Text.Wrap
                    maximumLineCount: 2
                    elide: Text.ElideRight
                    color: Theme.contentSurfaceVariant
                    font.features: ({ "tnum": 1 })
                }
                // Didn't work: the action that helps, and Dismiss.
                Flow {
                    width: parent.width
                    visible: row.failed
                    spacing: Theme.space50
                    Button {
                        id: actionButton
                        visible: row.failed && label !== ""
                        variant: "text"
                        label: downloads.shell.failActionLabel(row.job)
                        //% "%1: “%2”"
                        Accessible.name: qsTrId("downloads.action_named").arg(label).arg(row.name)
                        onClicked: downloads.shell.retryJob(row.job)
                    }
                    Button {
                        id: dismissButton
                        visible: row.failed
                        variant: "text"
                        //% "Dismiss"
                        label: qsTrId("downloads.dismiss")
                        //% "Dismiss “%1”"
                        Accessible.name: qsTrId("downloads.dismiss_named").arg(row.name)
                        onClicked: downloads.shell.dismissJob(row.jobId)
                    }
                }
            }
        }
    }

    // The row's menu, inside the pane (a modal pane keeps the focus inside itself).
    Menu {
        id: menu
        x: 0
        y: 0
        width: downloads.paneWidth
        height: downloads.panel.height
        onTriggered: index => {
            const item = menu.items[index]
            const job = downloads.menuJob
            if (!item || !job)
                return
            if (item.key === "stop" && job.going !== true && !downloads.shell.jobWaits(job))
                downloads.shell.controlJob("cancel", job)
            else if (item.key === "open")
                downloads.shell.openGameById(job.game)
        }
    }
}
