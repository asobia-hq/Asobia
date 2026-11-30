pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The settings page's language choice (kind "language" in parts/SettingsEntry.qml): a centred
// kit ModalDialog, hosted by the shell over the whole window. The one list of languages comes
// from the page, "System" first, every language in its own words; a search filters them by
// their names. The keyboard: Down leaves the search for the list, the arrows walk it, Enter
// picks, Esc or the scrim closes; the focus returns to the row that opened it. A choice
// applies at once (parts/SettingsState.qml switches the words live).
ModalDialog {
    id: sheet

    required property var prefs
    // The settings page, which owns the row's data: after a choice switches the words live its
    // rows are re-made, so the language row the focus returns to is asked for again.
    required property var page
    // [{ value, label }], the page's one data list: adding a language is one entry there.
    property var languages: []

    readonly property alias search: search
    readonly property alias list: list
    readonly property var shownLanguages: {
        const q = search.query.trim().toLocaleLowerCase()
        return q === "" ? languages
               : languages.filter(l => (l.label + " " + l.value).toLocaleLowerCase().indexOf(q) >= 0)
    }

    //% "Language"
    title: qsTrId("settings.language")
    onDismissed: open = false

    // A fresh search, and the keyboard on the language the window shows now.
    function begin() {
        search.clearSearch()
        list.cursor = Math.max(0, shownLanguages.findIndex(l => l.value === prefs.values["ui.language"]))
    }
    // A choice closes the dialog first, so the focus returns to the row while it still stands;
    // then the words switch, which re-makes the page's rows (that row included), so the focus
    // goes to the language row that stands there now. Nothing else changes the words while
    // the dialog is open, so no other close needs this.
    function pick(value) {
        open = false
        const before = prefs.values["ui.language"]
        prefs.set("ui.language", value)
        if (prefs.values["ui.language"] === before)
            return
        const entry = page.entryFor("ui.language")
        if (entry)
            entry.languageButton.forceActiveFocus(Qt.OtherFocusReason)
    }

    Item {
        width: 1
        height: 4
    }
    SearchBar {
        id: search
        width: parent.width
        //% "Search"
        placeholder: qsTrId("settings.language.search")
        clearTip: qsTrId("library.search.clear")
        onLeaveDown: list.forceActiveFocus()
    }
    Item {
        width: 1
        height: 12
    }

    // The languages: one tab stop, the arrows walk it, Enter picks (a click picks at once).
    FocusScope {
        id: list
        width: parent.width
        height: rows.height
        activeFocusOnTab: true
        Accessible.role: Accessible.List
        Accessible.name: sheet.title
        // The row the arrows are on.
        property int cursor: 0

        function go(index) {
            if (shownLanguages.length === 0)
                return
            Theme.keyboard = true
            cursor = Math.max(0, Math.min(shownLanguages.length - 1, index))
        }
        Keys.onUpPressed: event => { go(cursor - 1); event.accepted = true }
        Keys.onDownPressed: event => { go(cursor + 1); event.accepted = true }
        Keys.onPressed: event => {
            if (event.key === Qt.Key_Home) {
                go(0)
                event.accepted = true
            } else if (event.key === Qt.Key_End) {
                go(shownLanguages.length - 1)
                event.accepted = true
            } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_Space) {
                if (shownLanguages.length > 0)
                    pick(shownLanguages[Math.min(cursor, shownLanguages.length - 1)].value)
                event.accepted = true
            }
        }

        Column {
            id: rows
            width: parent.width
            spacing: 2
            Repeater {
                model: sheet.shownLanguages
                delegate: Item {
                    id: option
                    required property var modelData
                    required property int index
                    readonly property bool chosen: sheet.prefs.values["ui.language"] === modelData.value

                    width: rows.width
                    height: 48
                    Accessible.role: Accessible.RadioButton
                    Accessible.name: modelData.label
                    Accessible.checkable: true
                    Accessible.checked: chosen
                    Accessible.onPressAction: sheet.pick(option.modelData.value)

                    Spring {
                        id: tone
                        motion: "effectsDefault"
                        target: option.chosen ? 1 : 0
                    }
                    readonly property color content: Theme.over(Theme.contentSurfaceVariant, Theme.contentSecondaryContainer, tone.value)

                    Surface {
                        anchors.fill: parent
                        role: "secondaryContainer"
                        radius: height / 2
                        opacity: tone.value
                        visible: tone.value > 0.01
                    }
                    StateLayer {
                        radius: height / 2
                        color: option.content
                        hovered: hover.hovered
                        pressed: tap.pressed
                        pressX: tap.point.pressPosition.x
                        pressY: tap.point.pressPosition.y
                    }
                    M3Text {
                        x: 20
                        width: parent.width - x - 20 - (option.chosen ? Theme.iconSmall + 8 : 0)
                        anchors.verticalCenter: parent.verticalCenter
                        role: "titleMedium"
                        emphasized: option.chosen
                        text: option.modelData.label
                        color: option.content
                        elide: Text.ElideRight
                    }
                    Icon {
                        anchors.right: parent.right
                        anchors.rightMargin: 20
                        anchors.verticalCenter: parent.verticalCenter
                        visible: option.chosen
                        name: "check"
                        size: Theme.iconSmall
                        weight: 600
                        color: option.content
                    }
                    FocusRing {
                        targetRadius: option.height / 2
                        shown: list.activeFocus && list.cursor === option.index && Theme.keyboard
                    }
                    HoverHandler {
                        id: hover
                        cursorShape: Qt.PointingHandCursor
                    }
                    TapHandler {
                        id: tap
                        // Takes the press for itself, like every kit control.
                        gesturePolicy: TapHandler.ReleaseWithinBounds
                        onTapped: sheet.pick(option.modelData.value)
                    }
                }
            }
            M3Text {
                visible: sheet.shownLanguages.length === 0
                width: parent.width
                wrapMode: Text.WordWrap
                role: "bodyMedium"
                color: Theme.contentSurfaceVariant
                //% "No language matches"
                text: qsTrId("settings.language.none")
            }
        }
    }
}
