pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// One row of the settings page (pages/Settings.qml), made from its data: a switch, a choice,
// a colour (a choice plus, for "My colour", the colour picker), a language (a dialog the page
// opens), a store account, an Epic account and its Add (dialogs the shell hosts), the trailer
// cache with its in-row confirmation, a licence or words only.
// The values come from the settings (parts/SettingsState.qml) and changes go back there.
SettingRow {
    id: e

    required property var page
    required property var prefs
    // { row, first, last } from the page's `shown`.
    required property var entry
    readonly property var row: entry.row
    readonly property string kind: row.kind
    readonly property var value: row.key ? prefs.values[row.key] : undefined

    first: entry.first
    last: entry.last
    title: row.title
    supporting: kind === "cache" ? cacheText : (whyOff !== "" ? whyOff : (row.supporting || ""))
    icon: row.key === "ui.theme" ? (Theme.dark ? "dark_mode" : "light_mode") : (row.icon || "")
    monogram: row.monogram || ""
    avatar: row.avatar || ""
    tone: row.tone || (kind === "licence" ? "primary" : "secondary")
    // The whole search when the title has it, else its first word the title has.
    match: {
        const title = row.title.toLocaleLowerCase()
        const query = page.query.toLocaleLowerCase()
        if (query !== "" && title.indexOf(query) >= 0)
            return query
        return page.tokens.find(t => title.indexOf(t) >= 0) || ""
    }
    // Older daemons have a sign-in handle only. It is not a library key.
    splitToggle: kind === "epic_account" && !!row.key
    toggle: kind === "switch" || kind === "account" || splitToggle
    readonly property bool accountToggle: kind === "account" || splitToggle
    //% "Show games from %1"
    toggleName: accountToggle ? qsTrId("settings.account.show").arg(title) : title
    checked: accountToggle ? prefs.hiddenAccounts.indexOf(row.key) < 0 : value === true
    // Trailer sound: there is no sound yet (an honest "later", not a switch that does nothing).
    enabled: !(row.soon === true) && whyOff === ""
    // "choice" and "color" both carry a kit ButtonGroup in the trailing slot.
    stacked: (kind === "choice" || kind === "color") && width - 2 * pad - lead - choice.implicitWidth < 240
    // Under the row: the cache's question, or the colour picker of "My colour".
    belowShown: kind === "cache" ? page.confirmClear : (kind === "color" && value === "custom")
    onToggled: {
        if (accountToggle) {
            const hidden = prefs.hiddenAccounts.slice()
            const at = hidden.indexOf(row.key)
            if (at >= 0)
                hidden.splice(at, 1)
            else
                hidden.push(row.key)
            prefs.set("library.hidden_accounts", hidden.sort())
        } else {
            prefs.set(row.key, !checked)
        }
    }

    // Trailers do not play while the motion is reduced: say so on their row.
    readonly property string whyOff: row.key === "trailers.play" && Theme.reducedMotion
                                     //% "Off while there is less motion"
                                     ? qsTrId("settings.trailers.play.motion") : ""
    readonly property string cacheText: {
        if (page.cacheBytes < 0)
            //% "The size is not known: the Asobia service does not answer"
            return qsTrId("settings.cache.unknown")
        if (page.cacheBytes === 0)
            //% "Empty"
            return qsTrId("settings.cache.empty")
        //% "%1 in %n trailer(s), up to %2"
        return qsTrId("settings.cache.size", page.cacheTrailers).arg(Format.bytes(page.cacheBytes))
               .arg(Format.bytes(page.cacheLimit))
    }

    // ---- trailing controls
    ButtonGroup {
        id: choice
        visible: e.kind === "choice" || e.kind === "color"
        // Only the row's own control takes room in the trailing slot.
        width: visible ? implicitWidth : 0
        height: visible ? implicitHeight : 0
        name: e.row.title
        options: e.row.options || []
        current: {
            const options = e.row.options || []
            return Math.max(0, options.findIndex(o => o.value === e.value))
        }
        onActivated: index => e.prefs.set(e.row.key, e.row.options[index].value)
    }
    Button {
        id: clearButton
        visible: e.kind === "cache"
        width: visible ? implicitWidth : 0
        height: visible ? implicitHeight : 0
        variant: "tonal"
        icon: "clear"
        //% "Clear"
        label: qsTrId("settings.cache.clear")
        enabled: e.page.cacheBytes > 0 && !e.page.confirmClear && !e.page.clearing
        Accessible.name: qsTrId("settings.cache.clear") + ": " + e.title
        onClicked: {
            e.page.confirmClear = true
            Qt.callLater(() => keepButton.forceActiveFocus())
        }
    }
    Surface {
        id: licence
        visible: e.kind === "licence"
        width: visible ? licenceText.implicitWidth + 24 : 0
        height: visible ? 28 : 0
        radius: height / 2
        role: "surfaceContainerHighest"
        M3Text {
            id: licenceText
            anchors.centerIn: parent
            role: "labelMedium"
            emphasized: true
            text: e.row.licence || ""
            color: Theme.contentSurfaceVariant
        }
    }
    // The language (kind "language"): the current one on a button; the choice is a centred
    // dialog over the whole window (parts/LanguageSheet.qml), which the page opens.
    Button {
        id: languageButton
        visible: e.kind === "language"
        width: visible ? implicitWidth : 0
        height: visible ? implicitHeight : 0
        variant: "tonal"
        label: {
            const langs = e.row.languages || []
            const found = langs.find(l => l.value === e.value)
            return found ? found.label : (langs.length > 0 ? langs[0].label : "")
        }
        Accessible.name: e.row.title + ": " + label
        onClicked: e.page.chooseLanguage()
    }

    // An Epic account (kind "epic_account", protocol 1.17): Sign out, or Sign in again for one
    // whose sign-in went; Add (kind "epic_add") starts a sign-in. The shell hosts the dialogs
    // (parts/EpicAccounts.qml); the button is handed over, so the focus comes back to it. A
    // sign-in on its way without its dialog (the window came back while it ran) gets Stop on
    // the Add row: nothing else could end it but the sign-in window (or the browser way's
    // dialog, which is gone).
    Loader {
        id: signOut
        active: e.kind === "epic_account" && e.row.signedIn
        sourceComponent: IconButton {
            id: door
            icon: "logout"
            variant: "danger"
            //% "Sign out"
            tip: qsTrId("settings.epic.sign_out")
            Accessible.name: tip + ": " + e.title
            enabled: !e.page.epicSigningIn
            opacity: enabled ? 1 : 0.38
            onClicked: if (enabled) e.page.shell.epicSignOut(e.row.account, e.title, door)
        }
    }
    Button {
        id: epicButton
        visible: (e.kind === "epic_account" && !e.row.signedIn) || e.kind === "epic_add"
        width: visible ? implicitWidth : 0
        height: visible ? implicitHeight : 0
        variant: "tonal"
        icon: e.kind === "epic_add" ? "add" : ""
        readonly property bool stops: e.kind === "epic_add" && e.page.epicSigningIn
                                      && !e.page.shell.epicAccounts.open
        label: {
            if (stops)
                //% "Stop"
                return qsTrId("settings.epic.stop")
            if (e.kind === "epic_add")
                //% "Add"
                return qsTrId("settings.epic.add_button")
            //% "Sign in"
            return qsTrId("settings.epic.sign_in")
        }
        enabled: stops || (e.kind === "epic_add" ? !e.row.unsupported && !e.page.epicSigningIn
                                                 : !e.page.epicSigningIn)
        Accessible.name: label + ": " + e.title
        onClicked: {
            if (stops)
                e.page.backend.epicSignInCancel()
            else if (e.kind === "epic_add")
                e.page.shell.epicAdd(epicButton)
            else
                e.page.shell.epicSignInAgain(e.row.account, e.row.accountName, epicButton)
        }
    }

    // ---- under the row: the cache's question, or the colour picker of "My colour"
    below: Item {
        width: parent ? parent.width : 0
        height: childrenRect.height
        Item {
            width: parent.width
            visible: e.kind === "cache"
            height: visible ? confirm.height + 8 : 0
            Surface {
                id: confirm
                width: parent.width
                height: buttons.y + buttons.height + 12
                role: "surfaceContainerHigh"
                radius: Theme.cornerLarge
                Accessible.role: Accessible.AlertMessage
                Accessible.name: confirmText.text
                M3Text {
                    id: confirmText
                    x: 16
                    y: 16
                    width: parent.width - 32
                    role: "bodyMedium"
                    wrapMode: Text.WordWrap
                    //% "Delete %1 of trailers? They download again the next time a game page wants one."
                    text: qsTrId("settings.cache.confirm").arg(Format.bytes(e.page.cacheBytes))
                }
                Row {
                    id: buttons
                    anchors.right: parent.right
                    anchors.rightMargin: 12
                    y: confirmText.y + confirmText.height + 12
                    spacing: 8
                    Button {
                        id: keepButton
                        variant: "text"
                        //% "Keep"
                        label: qsTrId("settings.cache.keep")
                        activeFocusOnTab: e.page.confirmClear
                        onClicked: {
                            e.page.confirmClear = false
                            clearButton.forceActiveFocus()
                        }
                    }
                    Button {
                        id: deleteButton
                        variant: "filled"
                        icon: "clear"
                        //% "Delete"
                        label: qsTrId("settings.cache.delete")
                        activeFocusOnTab: e.page.confirmClear
                        enabled: !e.page.clearing
                        onClicked: {
                            e.page.clearing = true
                            e.page.backend.clearTrailerCache()
                        }
                    }
                }
            }
        }
        // "My colour": the picker. The window wears its colour while it is dragged and keeps it
        // when let go (why: parts/ColourPicker.qml).
        Item {
            width: parent.width
            visible: e.kind === "color"
            height: visible ? colourPicker.height + 16 : 0
            ColourPicker {
                id: colourPicker
                y: 4
                width: parent.width
                seeds: e.row.seeds || []
                value: e.prefs.values["ui.color_seed"] || ""
                onPreviewed: hex => e.page.shell.previewColour(hex)
                onCommitted: hex => e.prefs.set("ui.color_seed", hex)
            }
        }
    }
    // The question closed (Keep, Esc, or the cache was cleared) with the focus on its
    // buttons: back to Clear, or, when Clear has nothing left to clear, the row above.
    Connections {
        target: e.page
        function onConfirmClearChanged() {
            if (e.page.confirmClear || !(keepButton.activeFocus || deleteButton.activeFocus))
                return
            if (e.page.cacheBytes > 0 && !e.page.clearing)
                clearButton.forceActiveFocus()
            else
                e.page.focusAfterCache()
        }
    }
    readonly property alias clearButtonItem: clearButton
    readonly property alias deleteButtonItem: deleteButton
    readonly property alias keepButtonItem: keepButton
    readonly property alias choiceItem: choice
    readonly property alias colourPicker: colourPicker
    readonly property alias languageButton: languageButton
    readonly property alias epicButton: epicButton
    readonly property alias epicSignOut: signOut.item
}
