pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Effects
import Asobia.Kit
import Asobia.App

// The downloads of Asobia itself (protocol 1.15, docs/spec/install.md, "The window"): a small
// button at the bottom trailing corner of the pane while any job is on its way, and the list
// it opens above itself. Each row is a game: what happens to it, how far, and a pause (or go
// on) and a cancel. A job that waits while a game runs says so; the queue goes on by itself
// once the game ends. Gone when the queue is empty. Esc closes the list and gives the focus
// back to the button. Rows belong to jobs, not places: when an earlier job ends, the focus
// stays on the job it was on (or the next row), never on another game's button in that
// place. An uninstall whose files already go has no pause and no cancel: it ends by itself.
Item {
    id: downloads

    required property var shell
    // The jobs that are on their way (the shell's activeJobs), in the order they came.
    property var jobs: []
    // The jobs' ids in order: the rows. Changed only when a job comes, goes or moves, not
    // at every piece of news (a few times a second), so the rows (and the focus) stay.
    property var jobIds: []
    property bool expanded: false
    readonly property bool shown: jobs.length > 0
    readonly property alias button: pill
    readonly property alias list: panel
    readonly property alias rows: rowsRepeater

    implicitWidth: Math.max(pill.implicitWidth, expanded ? panel.width : 0)
    implicitHeight: pill.implicitHeight
    opacity: fade.value
    visible: opacity > 0.01
    enabled: shown

    onShownChanged: {
        if (shown)
            return
        // The last job ended with the keyboard in the list: the focus goes back to the page.
        const hadFocus = panelHasFocus() || pill.activeFocus
        expanded = false
        if (hadFocus)
            shell.focusDestination()
    }
    onJobsChanged: {
        const ids = jobs.map(j => j.job)
        if (ids.length === jobIds.length && ids.every((id, i) => id === jobIds[i]))
            return
        const focus = focusedRow()
        jobIds = ids
        if (focus)
            Qt.callLater(() => restoreFocus(focus))
    }

    // The job of a row, by its id (the newest news of it).
    function jobById(id) {
        for (let i = 0; i < jobs.length; i++) {
            if (jobs[i].job === id)
                return jobs[i]
        }
        return null
    }
    // Which row and button has the keyboard: { id, index, cancel }, or null.
    function focusedRow() {
        for (let i = 0; i < rowsRepeater.count; i++) {
            const row = rowsRepeater.itemAt(i)
            if (row && (row.pauseButton.activeFocus || row.cancelButton.activeFocus))
                return { id: row.jobId, index: i, cancel: row.cancelButton.activeFocus }
        }
        return null
    }
    // After the rows changed: the same job's button, else the row now in that place, else
    // the button at the corner (the page, when the list is gone).
    function restoreFocus(focus) {
        if (!shown || !expanded)
            return
        let row = null
        for (let i = 0; i < rowsRepeater.count; i++) {
            const r = rowsRepeater.itemAt(i)
            if (r && r.jobId === focus.id)
                row = r
        }
        if (!row && rowsRepeater.count > 0)
            row = rowsRepeater.itemAt(Math.min(focus.index, rowsRepeater.count - 1))
        if (!row) {
            pill.forceActiveFocus()
            return
        }
        const wanted = focus.cancel ? row.cancelButton : row.pauseButton
        if (wanted.visible && wanted.enabled)
            wanted.forceActiveFocus()
        else
            row.forceActiveFocus()
    }

    // Opens the list; from the keyboard the focus goes to its first row's first button.
    function openList(byKeys) {
        if (!shown)
            return
        expanded = true
        if (byKeys)
            Qt.callLater(() => {
                const first = rowsRepeater.itemAt(0)
                if (first)
                    (first.stoppable ? first.pauseButton : first).forceActiveFocus()
            })
    }
    function closeList() {
        const hadFocus = panel.activeFocus || panelHasFocus()
        expanded = false
        if (hadFocus)
            pill.forceActiveFocus()
    }
    function panelHasFocus() {
        for (let i = 0; i < rowsRepeater.count; i++) {
            const row = rowsRepeater.itemAt(i)
            if (row && (row.pauseButton.activeFocus || row.cancelButton.activeFocus))
                return true
        }
        return false
    }

    Spring {
        id: fade
        motion: "effectsDefault"
        target: downloads.shown ? 1 : 0
    }
    Spring {
        id: unfold
        motion: "spatialDefault"
        target: downloads.expanded ? 1 : 0
        onTargetChanged: if (Theme.reducedMotion) snap()
    }

    // "Downloading · 34%" for one job, "Downloads · 3" for more.
    Button {
        id: pill
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        variant: "tonal"
        icon: "download"
        label: downloads.jobs.length === 1
               ? Format.jobState(downloads.jobs[0])
               //% "Downloads · %1"
               : qsTrId("downloads.count").arg(downloads.jobs.length)
        //% "Downloads"
        Accessible.description: qsTrId("downloads.title")
        onClicked: downloads.expanded ? downloads.closeList() : downloads.openList(Theme.keyboard)
    }

    // The list, above the button.
    Item {
        id: panel
        anchors.right: parent.right
        anchors.bottom: pill.top
        anchors.bottomMargin: Theme.space100
        width: Math.min(Theme.downloadsWidth, downloads.shell.width - 2 * Theme.space300)
        height: column.implicitHeight + 2 * Theme.space150
        opacity: unfold.value
        // Visible from the moment it opens, so its buttons can take the focus at once.
        visible: downloads.expanded || opacity > 0.01
        enabled: downloads.expanded
        transform: Translate { y: (1 - unfold.value) * Theme.space300 }
        Accessible.role: Accessible.List
        //% "Downloads"
        Accessible.name: qsTrId("downloads.title")
        Keys.onEscapePressed: downloads.closeList()

        RectangularShadow {
            anchors.fill: parent
            radius: Theme.cornerLarge
            blur: Theme.sheetShadowBlur
            color: Theme.alpha(Theme.shadow, Theme.sheetShadowAlpha)
        }
        Surface {
            anchors.fill: parent
            role: "surfaceContainerHigh"
            elevation: 3
            radius: Theme.cornerLarge
        }
        Column {
            id: column
            x: Theme.space200
            y: Theme.space150
            width: parent.width - 2 * Theme.space200
            spacing: Theme.space150

            Repeater {
                id: rowsRepeater
                // By the jobs' ids, not the array itself: the array is new at every piece of
                // news (a few times a second), and rows made anew each time would lose the
                // focus. Each row looks its job up by id, so it never shows another job.
                model: downloads.jobIds
                delegate: Item {
                    id: row
                    required property string modelData
                    readonly property string jobId: modelData
                    readonly property var job: downloads.jobById(jobId) || ({ job: jobId, game: "", state: "", verb: "" })
                    readonly property string name: downloads.shell.gameName(job.game)
                    readonly property bool canPause: job.state === "queued" || job.state === "running"
                                                     || job.state === "held"
                    // An uninstall whose files already go ends by itself.
                    readonly property bool stoppable: job.going !== true
                    // Pressed, and its state did not move yet.
                    readonly property bool waits: downloads.shell.jobWaits(job)
                    readonly property alias pauseButton: pauseButton
                    readonly property alias cancelButton: cancelButton
                    width: column.width
                    height: Math.max(texts.implicitHeight, buttons.implicitHeight)
                    // The row itself takes the keyboard when it has no buttons (files going).
                    activeFocusOnTab: !stoppable
                    Accessible.role: Accessible.ListItem
                    Accessible.name: name + ", " + Format.jobState(job)
                    Accessible.focusable: !stoppable
                    Keys.onEscapePressed: downloads.closeList()

                    Column {
                        id: texts
                        width: parent.width - (buttons.visible ? buttons.width + Theme.space150 : 0)
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: Theme.space50
                        M3Text {
                            width: parent.width
                            role: "titleSmall"
                            text: row.name
                            elide: Text.ElideRight
                            color: Theme.contentSurface
                        }
                        M3Text {
                            width: parent.width
                            role: "bodySmall"
                            text: Format.jobState(row.job)
                            elide: Text.ElideRight
                            color: Theme.contentSurfaceVariant
                        }
                        DownloadBar {
                            width: parent.width
                            progress: Format.jobProgress(row.job)
                            waiting: row.job.state !== "running"
                            label: row.name
                        }
                        M3Text {
                            width: parent.width
                            visible: text !== ""
                            role: "bodySmall"
                            text: Format.jobDetail(row.job)
                            elide: Text.ElideRight
                            color: Theme.contentSurfaceVariant
                        }
                    }
                    FocusRing {
                        shown: row.activeFocus && Theme.keyboard
                        targetRadius: Theme.cornerSmall
                    }
                    Row {
                        id: buttons
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: Theme.space50
                        visible: row.stoppable
                        IconButton {
                            id: pauseButton
                            icon: row.canPause ? "pause" : "play_arrow"
                            enabled: !row.waits
                            tip: row.canPause
                                 //% "Pause"
                                 ? qsTrId("downloads.pause")
                                 //% "Resume"
                                 : qsTrId("downloads.resume")
                            Keys.onEscapePressed: downloads.closeList()
                            onClicked: downloads.shell.controlJob(row.canPause ? "pause" : "resume", row.job)
                        }
                        IconButton {
                            id: cancelButton
                            icon: "close"
                            enabled: !row.waits
                            //% "Cancel"
                            tip: qsTrId("downloads.cancel")
                            Keys.onEscapePressed: downloads.closeList()
                            onClicked: downloads.shell.controlJob("cancel", row.job)
                        }
                    }
                }
            }
        }
    }
}
