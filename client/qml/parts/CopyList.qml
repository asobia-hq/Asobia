pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// One game's save copies as rows (SaveCopies.qml holds them and their actions): Make a copy
// now and Undo the last put back on top, then each copy, newest first, with when it was made
// and why (before playing, after, by hand), Pin and Put back. Put back never runs at once: it
// asks inside the copy's row first, with what would change (the daemon's plan), and only the
// question's own Put back restores. After a restore that found Steam running, a row asks to
// close Steam, with Try again. Used by the Saves page and the game page's Saves tab.
Column {
    id: list

    required property var copies
    // Make a copy now is offered only where the saves are known.
    property bool canCopy: copies.knowsWhere
    readonly property alias rowsRepeater: rows

    spacing: 12

    // A restore found Steam running: the rest is back, its cloud files wait.
    SettingRow {
        width: parent.width
        visible: list.copies.steamWait !== null
        icon: "cloud_sync"
        //% "Close Steam so I can put back the saves from its cloud."
        title: qsTrId("saves.close_steam")
        supporting: list.copies.steamWait && list.copies.steamWait.partial
                    ? qsTrId("saves.files", list.copies.steamWait.files)
                    //% "%n file(s) in Steam Cloud are still as they were. The rest of the copy is back."
                    : qsTrId("saves.close_steam_files", list.copies.steamWait ? list.copies.steamWait.files : 0)
        first: true
        last: true
        Button {
            variant: "tonal"
            icon: "history"
            enabled: !list.copies.restoring
            //% "Try again"
            label: qsTrId("saves.retry")
            Accessible.name: label
            onClicked: list.copies.retrySteam()
        }
    }
    Row {
        spacing: 8
        visible: list.canCopy || list.copies.hasUndo
        Button {
            id: copyButton
            visible: list.canCopy
            enabled: !list.copies.copying && !list.copies.restoring
            variant: "tonal"
            icon: "inventory_2"
            //% "Make a copy now"
            label: qsTrId("saves.copy_now")
            Accessible.name: label
            onClicked: list.copies.copyNow()
        }
        Button {
            id: undoButton
            visible: list.copies.hasUndo
            enabled: !list.copies.restoring
            variant: "text"
            icon: "history"
            //% "Undo the last put back"
            label: qsTrId("saves.undo")
            Accessible.name: label
            onClicked: list.copies.undo()
        }
    }
    Column {
        width: parent.width
        spacing: 2
        Repeater {
            id: rows
            model: list.copies.copies
            delegate: SettingRow {
                id: copyRow
                required property var modelData
                required property int index
                readonly property bool asking: list.copies.askingId === modelData.id
                width: parent.width
                icon: modelData.pinned ? "inventory_2" : (modelData.kind === "pre_launch" ? "play_arrow" : "history")
                tone: modelData.pinned ? "primary" : "secondary"
                title: list.copies.kindTitle(modelData.kind) + (modelData.label ? " · " + modelData.label : "")
                supporting: list.copies.copyLine(modelData)
                supportingFits: list.copies.copyLineFits(modelData)
                first: index === 0
                last: index === list.copies.copies.length - 1
                belowShown: asking
                Row {
                    spacing: 8
                    IconButton {
                        icon: "inventory_2"
                        toggle: true
                        selected: copyRow.modelData.pinned
                        tip: copyRow.modelData.pinned
                             //% "Unpin: old copies may go"
                             ? qsTrId("saves.unpin")
                             //% "Pin: this copy always stays"
                             : qsTrId("saves.pin")
                        Accessible.name: tip
                        onClicked: list.copies.pin(copyRow.modelData)
                    }
                    Button {
                        variant: "tonal"
                        icon: "history"
                        enabled: !list.copies.restoring
                        //% "Put back"
                        label: qsTrId("saves.put_back")
                        Accessible.name: label
                        onClicked: list.copies.askPutBack(copyRow.modelData)
                    }
                }
                below: Column {
                    width: parent ? parent.width : 0
                    bottomPadding: 8
                    spacing: 12
                    M3Text {
                        width: parent.width
                        role: "bodyMedium"
                        wrapMode: Text.WordWrap
                        text: {
                            const plan = list.copies.plan
                            if (!plan)
                                //% "Looking at the current files…"
                                return qsTrId("saves.plan_loading")
                            if (plan.changes.length > 0)
                                //% "Files: %1 to replace, %2 to add, %3 to remove. First I'll make a copy of the saves as they are now, so you can always undo it."
                                return qsTrId("saves.plan_text").arg(plan.totals.replace)
                                       .arg(plan.totals.add).arg(plan.totals.remove)
                            if (plan.warnings.length > 0)
                                //% "I won't change any files."
                                return qsTrId("saves.plan_no_changes")
                            //% "Your files already match this copy."
                            return qsTrId("saves.plan_nothing")
                        }
                    }
                    M3Text {
                        width: parent.width
                        visible: list.copies.incomplete
                        role: "bodyMedium"
                        color: Theme.error
                        wrapMode: Text.WordWrap
                        //% "This copy is incomplete. Some files are missing."
                        text: qsTrId("saves.plan_incomplete")
                    }
                    M3Text {
                        width: parent.width
                        visible: list.copies.skipped > 0
                        role: "bodyMedium"
                        color: Theme.error
                        wrapMode: Text.WordWrap
                        //% "I don't know where to put some files back. Files I'll skip: %1."
                        text: qsTrId("saves.plan_skipped").arg(list.copies.skipped)
                    }
                    M3Text {
                        width: parent.width
                        visible: list.copies.notice("saves.client_owned") > 0
                        role: "bodySmall"
                        color: Theme.contentSurfaceVariant
                        wrapMode: Text.WordWrap
                        //% "I don't touch %n file(s) in Steam's own folder: Steam Cloud brings those back."
                        text: qsTrId("saves.plan_client_owned", list.copies.notice("saves.client_owned"))
                    }
                    M3Text {
                        width: parent.width
                        visible: list.copies.notice("saves.waiting_for_steam") > 0
                        role: "bodySmall"
                        color: Theme.contentSurfaceVariant
                        wrapMode: Text.WordWrap
                        //% "Steam is open, so I'll leave %n file(s) in its cloud as they are for now. Close Steam to put those back too."
                        text: qsTrId("saves.plan_waiting_for_steam", list.copies.notice("saves.waiting_for_steam"))
                    }
                    Row {
                        spacing: 8
                        Button {
                            variant: "filled"
                            enabled: list.copies.canPutBack
                            label: qsTrId("saves.put_back")
                            Accessible.name: label
                            onClicked: list.copies.putBack()
                        }
                        Button {
                            variant: "text"
                            //% "Cancel"
                            label: qsTrId("saves.cancel")
                            Accessible.name: label
                            onClicked: list.copies.dismiss()
                        }
                    }
                }
            }
        }
    }
}
