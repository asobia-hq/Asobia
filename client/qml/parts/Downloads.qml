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
// back to the button.
Item {
    id: downloads

    required property var shell
    // The jobs that are on their way (the shell's activeJobs), in the order they came.
    property var jobs: []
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

    onShownChanged: if (!shown) expanded = false

    // Opens the list; from the keyboard the focus goes to its first row's first button.
    function openList(byKeys) {
        if (!shown)
            return
        expanded = true
        if (byKeys)
            Qt.callLater(() => {
                const first = rowsRepeater.itemAt(0)
                if (first)
                    first.pauseButton.forceActiveFocus()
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
                // By count, not the array itself: the array is new at every piece of news (a
                // few times a second), and rows made anew each time would lose the focus.
                model: downloads.jobs.length
                delegate: Item {
                    id: row
                    required property int index
                    readonly property var job: downloads.jobs[index] || ({ job: "", game: "", state: "", verb: "" })
                    readonly property string name: downloads.shell.gameName(job.game)
                    readonly property bool canPause: job.state === "queued" || job.state === "running"
                                                     || job.state === "held"
                    readonly property alias pauseButton: pauseButton
                    readonly property alias cancelButton: cancelButton
                    width: column.width
                    height: Math.max(texts.implicitHeight, buttons.implicitHeight)
                    Accessible.role: Accessible.ListItem
                    Accessible.name: name + ", " + Format.jobState(job)
                    Keys.onEscapePressed: downloads.closeList()

                    Column {
                        id: texts
                        width: parent.width - buttons.width - Theme.space150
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
                    Row {
                        id: buttons
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: Theme.space50
                        IconButton {
                            id: pauseButton
                            icon: row.canPause ? "pause" : "play_arrow"
                            tip: row.canPause
                                 //% "Pause"
                                 ? qsTrId("downloads.pause")
                                 //% "Go on"
                                 : qsTrId("downloads.resume")
                            Keys.onEscapePressed: downloads.closeList()
                            onClicked: downloads.shell.controlJob(row.canPause ? "pause" : "resume", row.job.job)
                        }
                        IconButton {
                            id: cancelButton
                            icon: "close"
                            //% "Cancel"
                            tip: qsTrId("downloads.cancel")
                            Keys.onEscapePressed: downloads.closeList()
                            onClicked: downloads.shell.controlJob("cancel", row.job.job)
                        }
                    }
                }
            }
        }
    }
}
