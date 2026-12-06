pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The library's filters in a centred modal dialog (a bottom sheet before; centred reads
// better on a desktop, the author, 27.11.2026), in Airbnb's pattern: sections with headings,
// a chip per option, "Clear all" and a primary "Show N games".
//
// Choices are a draft until Show applies them; Esc, the scrim or the close button drop it.
// Why not apply each tap at once: the grid behind the scrim would reflow on every tap, cards
// flying where nobody looks, and N already tells what the choice does. N is counted by the
// backend (library_rows.rs, the same code that filters the grid) for the draft as it changes,
// with the current search.
//
// Sections are data: `sections` lists them and their options, and a section without options
// is left out (the stores and the accounts come from the games in the library). A new filter
// is an entry here plus its meaning in Main.qml (filterBits) and library_rows.rs. An option is
// a key in the shell's `filters`: "store:<provider id>", "account:<account key>", or a key of
// Main.qml's filterBits.
ModalDialog {
    id: sheet
    maxWidth: 640

    required property var shell
    required property var backend
    // The search the count is for.
    property string query: ""
    property var draft: []

    readonly property var sections: [
        {
            //% "Store"
            title: qsTrId("filters.store"),
            options: sheet.backend.stores.map(id => ({
                key: "store:" + id,
                label: Format.provider(id, sheet.backend.storeName(id)),
                icon: ""
            }))
        },
        {
            //% "Account"
            title: qsTrId("filters.account"),
            options: sheet.backend.accounts.map(key => ({
                key: "account:" + key,
                label: sheet.backend.accountName(key) || qsTrId("game.account_unnamed"),
                icon: "",
                avatar: sheet.backend.accountAvatar(key),
                monogram: Format.firstLetter(sheet.backend.accountName(key) || qsTrId("game.account_unnamed"))
            }))
        },
        {
            //% "State"
            title: qsTrId("filters.state"),
            options: [
                //% "Installed"
                { key: "installed", label: qsTrId("filters.installed"), icon: "download_done" },
                //% "Show hidden"
                { key: "hidden", label: qsTrId("filters.show_hidden"), icon: "" }
            ]
        },
        {
            //% "Playtime"
            title: qsTrId("filters.playtime"),
            options: [
                //% "Played this month"
                { key: "recent", label: qsTrId("filters.recent"), icon: "calendar_month" }
            ]
        }
    ].filter(s => s.options.length > 0)

    // Games the draft would show, counted only while the sheet is shown (not on every search
    // keystroke). Reads total and stores so it counts again when the library (re)loads.
    readonly property int matching: {
        const loaded = backend.total + backend.stores.length + backend.accounts.length
        return visible && loaded >= 0
               ? backend.countMatching(query, shell.flagsOf(draft), shell.storesOf(draft), shell.accountsOf(draft))
               : 0
    }
    readonly property alias clearButton: clear
    readonly property alias showButton: show

    function begin(keys) {
        draft = keys.slice()
    }
    function toggle(key) {
        const i = draft.indexOf(key)
        draft = i >= 0 ? draft.filter(k => k !== key) : draft.concat([key])
    }
    // An option as the sheet offers it ({ key, label, icon, avatar, monogram }), by key, for the
    // library's row of the filters in force; null when the sheet has no such option now.
    function option(key) {
        for (const s of sections) {
            for (const o of s.options) {
                if (o.key === key)
                    return o
            }
        }
        return null
    }
    // The chip of an option, by key (for the smoke test), or null.
    function chip(key) {
        for (let s = 0; s < sectionList.count; s++) {
            const found = sectionList.itemAt(s).chip(key)
            if (found)
                return found
        }
        return null
    }

    //% "Filters"
    title: qsTrId("filters.title")
    //% "Close"
    closeTip: qsTrId("filters.close")

    Repeater {
        id: sectionList
        model: sheet.sections
        delegate: Column {
            id: section
            required property var modelData
            required property int index
            width: parent ? parent.width : 0
            spacing: 12
            function chip(key) {
                for (let o = 0; o < chips.count; o++)
                    if (chips.itemAt(o).key === key)
                        return chips.itemAt(o)
                return null
            }
            Item {
                width: 1
                height: section.index === 0 ? 4 : 20
            }
            M3Text {
                role: "titleMedium"
                emphasized: true
                text: section.modelData.title
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }
            Flow {
                width: parent.width
                spacing: 8
                Repeater {
                    id: chips
                    model: section.modelData.options
                    delegate: FilterChip {
                        required property var modelData
                        readonly property string key: modelData.key
                        label: modelData.label
                        icon: modelData.icon
                        avatar: modelData.avatar || ""
                        monogram: modelData.monogram || ""
                        selected: sheet.draft.indexOf(key) >= 0
                        onToggled: sheet.toggle(key)
                    }
                }
            }
            Item {
                width: 1
                height: 20
            }
            // A divider between sections.
            Surface {
                visible: section.index < sectionList.count - 1
                width: parent.width
                height: 1
                role: "outlineVariant"
                antialiasing: false
            }
        }
    }

    footer: Item {
        width: parent ? parent.width : 0
        height: 40
        Button {
            id: clear
            anchors.verticalCenter: parent.verticalCenter
            x: -12
            variant: "text"
            //% "Clear all"
            label: qsTrId("filters.clear")
            enabled: sheet.draft.length > 0
            onClicked: {
                // It turns off with nothing left to clear: the focus moves on to Show first.
                if (clear.activeFocus)
                    show.forceActiveFocus(Qt.TabFocusReason)
                sheet.draft = []
            }
        }
        Button {
            id: show
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            variant: "filled"
            //% "Show %n game(s)"
            label: qsTrId("filters.show", sheet.matching)
            onClicked: sheet.shell.applyFilters(sheet.draft)
        }
    }
}
