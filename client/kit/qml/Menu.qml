pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Effects

// A context menu, for the corner of a desktop window that has no Qt Quick Controls: a
// panel of items floating where it was asked for, over a scrim that closes it on any
// press outside. The owner gives `items` and calls `show(x, y)`; Esc, the scrim or a
// triggered item close it again (the owner only reacts: `triggered` says which item,
// `dismissed` that it closed on its own). While open, Up, Down, Home and End move between
// the items, Enter or Space triggers, Tab stays inside (as in the kit's ModalDialog), and
// on closing the focus goes back to `returnFocus` (or to what had it when the menu opened).
//
// An item is { label, icon, danger, enabled, group, checked, note }: `icon` a symbol name for
// the kit's Icon, `danger` paints it in the error colours (a removal), and a divider stands
// between two items whose `group` differs. `note` is a second, quieter line under the label:
// on an item that is off (`enabled: false`) it says why ("Wait until I'm done with this game
// first"), and such an item still takes the keyboard's focus, so the reason is read out (its
// accessible description) though it cannot be triggered. An item with `checked` (true or false) is one
// choice of several: a check marks the chosen one where the icon stands. A `header` (a Component) may sit above the items, with
// a divider under it: what the menu is about.
//
// The panel grows out of the point it was asked for on a spatial spring while it fades in,
// and lands inside the window whatever was asked: down and right from the point, or to
// the left of it and up from it where that does not fit. With less motion it only fades.
// Like every kit part, only Theme tokens colour it; the motion is the kit's Spring.
FocusScope {
    id: menu

    property bool open: false
    property var items: []
    // Drawn above the items (sized to the panel's width, its own height).
    property Component header: null
    // The menu's name for screen readers (what it is a menu of).
    property string name: ""
    // Where the pointer or the keyboard was asked for it, in this item's own coordinates.
    property real atX: 0
    property real atY: 0
    property Item returnFocus: null
    // The panel is never narrower than minWidth (a label alone may be short) and a header
    // never makes it wider than maxWidth (its text elides there).
    property real minWidth: 248
    property real maxWidth: 340
    // The panel itself (the smoke test reads its name and its place), and the header.
    readonly property alias menuPanel: panel
    readonly property Item headerItem: headerLoader.item
    signal dismissed()
    signal triggered(int index)

    visible: open || fade.value > 0.002
    enabled: open

    // What had the focus when the menu opened, for its return when there is no returnFocus.
    property Item _focusBefore: null
    onOpenChanged: {
        if (open) {
            _focusBefore = Window.activeFocusItem
            // Grows from nothing each time, even when it opens again while it fades out.
            grow.value = Theme.reducedMotion ? 1 : 0
            grow.velocity = 0
            grow.kick()
            // A tick later: the menu has turned visible and enabled by then.
            Qt.callLater(focusFirst)
        } else {
            const back = returnFocus ? returnFocus : _focusBefore
            _focusBefore = null
            if (back && !holds(back))
                back.forceActiveFocus(Qt.OtherFocusReason)
        }
    }

    function show(x, y) {
        atX = x
        atY = y
        open = true
    }
    function close() {
        open = false
    }
    // The row of item `index` (a smoke test clicks one), or null.
    function rowAt(index) {
        return rows.itemAt(index)
    }
    function trigger(index) {
        open = false
        triggered(index)
    }

    // True when `item` is inside the menu.
    function holds(item) {
        for (let p = item; p; p = p.parent)
            if (p === panel)
                return true
        return false
    }
    // The next enabled item after `from` in the given direction (wrapping around).
    function step(from, forward) {
        const n = rows.count
        for (let i = 1; i <= n; i++) {
            const index = ((from + (forward ? i : -i)) % n + n) % n
            const item = rows.itemAt(index)
            if (item && item.focusable)
                return item
        }
        return null
    }
    function focusFirst() {
        if (!open)
            return
        const first = step(-1, true)
        if (first)
            first.forceActiveFocus(Qt.TabFocusReason)
    }
    function focusLast() {
        const last = step(rows.count, false)
        if (last)
            last.forceActiveFocus(Qt.BacktabFocusReason)
    }
    function moveFocus(from, forward) {
        Theme.keyboard = true
        const at = from && holds(from) && from.index !== undefined ? from.index : -1
        const next = step(at, forward)
        if (next)
            next.forceActiveFocus(forward ? Qt.TabFocusReason : Qt.BacktabFocusReason)
    }

    // Esc, Tab and Backtab belong to the menu while it is open, before any window shortcut
    // (the shell's Tab walks the sheets' chains and its Esc closes them; an open menu keeps
    // its keys to itself, as the kit's ModalDialog keeps Esc).
    Keys.onShortcutOverride: event => {
        event.accepted = menu.open && (event.key === Qt.Key_Escape
                                       || event.key === Qt.Key_Tab
                                       || event.key === Qt.Key_Backtab)
    }
    Keys.onEscapePressed: event => { menu.open = false; menu.dismissed(); event.accepted = true }
    Keys.onTabPressed: event => { moveFocus(Window.activeFocusItem, true); event.accepted = true }
    Keys.onBacktabPressed: event => { moveFocus(Window.activeFocusItem, false); event.accepted = true }
    Keys.onUpPressed: event => { moveFocus(Window.activeFocusItem, false); event.accepted = true }
    Keys.onDownPressed: event => { moveFocus(Window.activeFocusItem, true); event.accepted = true }
    // Home and End have no signals of their own in Keys: they come through onPressed.
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Home) {
            Theme.keyboard = true
            focusFirst()
            event.accepted = true
        } else if (event.key === Qt.Key_End) {
            Theme.keyboard = true
            focusLast()
            event.accepted = true
        }
    }

    Spring {
        id: fade
        motion: "effectsDefault"
        target: menu.open ? 1 : 0
    }
    // 0 to 1 as the panel opens (a little past 1 and back: the spatial spring's swing).
    Spring {
        id: grow
        motion: "spatialDefault"
        epsilon: 0.001
        target: menu.open || Theme.reducedMotion ? 1 : 0
    }

    // The scrim takes every press, wheel turn and hover from what lies under it (the
    // lit card beneath must not light up through it); a tap closes the menu.
    TapHandler {
        acceptedButtons: Qt.AllButtons
        gesturePolicy: TapHandler.WithinBounds
        onTapped: {
            menu.open = false
            menu.dismissed()
        }
    }
    MouseArea {
        anchors.fill: parent
        hoverEnabled: true
        acceptedButtons: Qt.NoButton
        onWheel: wheel => wheel.accepted = true
    }

    // ---- measures
    // Room between the panel and the window's edge, and around the items inside it.
    readonly property real edge: 8
    readonly property real inset: 6
    // One item's height, and the room a divider takes between two groups.
    readonly property real rowHeight: 44
    readonly property real dividerRoom: 9

    // The widest item (or the header, up to maxWidth) decides the panel; every item
    // stretches to it, so the state layer and the focus ring fill the row.
    readonly property real contentWidth: {
        let widest = 0
        for (let i = 0; i < rows.count; i++) {
            const item = rows.itemAt(i)
            if (item)
                widest = Math.max(widest, item.implicitWidth + 2 * inset)
        }
        const head = headerLoader.item ? Math.min(maxWidth, headerLoader.item.implicitWidth + 2 * inset) : 0
        return Math.max(minWidth, widest, head)
    }

    Item {
        id: panel
        width: menu.contentWidth
        height: list.implicitHeight + 2 * menu.inset
        // Down and right from the point asked for; to the left or up where that does not
        // fit; never outside the window.
        x: {
            const right = menu.atX + width + menu.edge <= menu.width ? menu.atX : menu.atX - width
            return Math.max(menu.edge, Math.min(right, menu.width - width - menu.edge))
        }
        y: {
            const down = menu.atY + height + menu.edge <= menu.height ? menu.atY : menu.atY - height
            return Math.max(menu.edge, Math.min(down, menu.height - height - menu.edge))
        }
        opacity: Math.max(0, Math.min(1, fade.value))
        // Grows out of the point asked for: wider a little, taller more, as an M3 menu
        // unfolds.
        transform: Scale {
            origin.x: Math.max(0, Math.min(panel.width, menu.atX - panel.x))
            origin.y: Math.max(0, Math.min(panel.height, menu.atY - panel.y))
            xScale: 0.8 + 0.2 * grow.value
            yScale: 0.5 + 0.5 * grow.value
        }
        Accessible.role: Accessible.PopupMenu
        Accessible.name: menu.name

        RectangularShadow {
            anchors.fill: parent
            radius: Theme.cornerLarge
            offset.y: 6
            blur: 24
            spread: -2
            color: Theme.alpha(Theme.shadow, Theme.dark ? 0.6 : 0.28)
        }
        // M3's menu container, with a hairline: on a cover of the same tone the edge would
        // otherwise be lost.
        Surface {
            anchors.fill: parent
            role: "surfaceContainer"
            elevation: 3
            radius: Theme.cornerLarge
            border.width: 1
            border.color: Theme.alpha(Theme.outlineVariant, 0.6)
        }
        // Presses on the panel itself stay on it (they would close it on the scrim).
        TapHandler {
            acceptedButtons: Qt.AllButtons
            gesturePolicy: TapHandler.WithinBounds
        }
        MouseArea {
            anchors.fill: parent
            hoverEnabled: true
            acceptedButtons: Qt.NoButton
            onWheel: wheel => wheel.accepted = false
        }

        Column {
            id: list
            x: menu.inset
            y: menu.inset
            width: panel.width - 2 * menu.inset

            Loader {
                id: headerLoader
                width: parent.width
                sourceComponent: menu.header
                active: menu.header !== null
            }
            Item {
                width: parent.width
                height: menu.dividerRoom
                visible: headerLoader.item !== null && rows.count > 0
                Rectangle {
                    x: menu.inset
                    width: parent.width - 2 * menu.inset
                    height: 1
                    anchors.verticalCenter: parent.verticalCenter
                    color: Theme.outlineVariant
                }
            }

            Repeater {
                id: rows
                model: menu.items
                delegate: Item {
                    id: row
                    required property var modelData
                    required property int index
                    readonly property bool danger: modelData.danger === true
                    // A divider above the first item of a new group.
                    readonly property bool opensGroup: index > 0
                                                       && (menu.items[index - 1].group ?? "") !== (modelData.group ?? "")
                    readonly property real gapAbove: opensGroup ? menu.dividerRoom : 0
                    readonly property real pad: 12
                    readonly property bool choice: modelData.checked !== undefined
                    readonly property real iconRoom: modelData.icon || choice ? Theme.iconSmall + 12 : 0
                    // The label's colour, and the icon's: the error colour on a danger item.
                    readonly property color contentColor: danger ? Theme.error : Theme.contentSurface
                    // Can be triggered; and can take the focus (an item that is off but says
                    // why still does: a disabled item could not hold the focus at all).
                    readonly property bool usable: modelData.enabled === undefined || modelData.enabled
                    readonly property string note: modelData.note ?? ""
                    readonly property bool focusable: usable || note !== ""
                    enabled: focusable
                    // Only an item the owner turns off dims (M3's disabled item): the menu as a
                    // whole is disabled while closed, and its rows must not dim with it. Its
                    // note (the reason) stays readable.
                    readonly property real dim: usable ? 1 : Theme.disabledOpacity
                    opacity: !usable && note === "" ? Theme.disabledOpacity : 1
                    implicitWidth: pad * 2 + iconRoom + label.implicitWidth
                    width: parent.width
                    height: gapAbove + body.height
                    Accessible.role: Accessible.MenuItem
                    Accessible.name: modelData.label
                    Accessible.description: note
                    Accessible.checkable: choice
                    Accessible.checked: modelData.checked === true
                    Accessible.focusable: true
                    Accessible.focused: row.activeFocus
                    Accessible.onPressAction: if (row.usable) menu.trigger(row.index)
                    Keys.onPressed: event => {
                        if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                                || event.key === Qt.Key_Space) {
                            if (row.usable)
                                menu.trigger(row.index)
                            event.accepted = true
                        }
                    }

                    Rectangle {
                        visible: row.opensGroup
                        x: menu.inset
                        width: parent.width - 2 * menu.inset
                        height: 1
                        y: Math.round(row.gapAbove / 2)
                        color: Theme.outlineVariant
                    }
                    // The row itself, below its divider: what the pointer hits and lights.
                    Item {
                        id: body
                        y: row.gapAbove
                        width: row.width
                        height: Math.max(menu.rowHeight, words.height + 2 * Theme.space100)
                        HoverHandler {
                            id: hover
                            cursorShape: row.usable ? Qt.PointingHandCursor : Qt.ArrowCursor
                        }
                        TapHandler {
                            id: tap
                            enabled: row.usable
                            onTapped: menu.trigger(row.index)
                        }
                        StateLayer {
                            color: row.contentColor
                            radius: Theme.cornerMedium
                            hovered: hover.hovered && row.usable
                            focused: row.activeFocus && Theme.keyboard
                            pressed: tap.pressed
                            pressX: tap.point.pressPosition.x
                            pressY: tap.point.pressPosition.y
                        }
                        Icon {
                            x: row.pad
                            y: row.note === "" ? (parent.height - height) / 2 : words.y + (label.height - height) / 2
                            opacity: row.dim
                            visible: row.iconRoom > 0 && (!row.choice || row.modelData.checked === true)
                            name: row.choice ? "check" : (row.modelData.icon ?? "")
                            size: Theme.iconSmall
                            color: row.danger ? Theme.error : Theme.contentSurfaceVariant
                        }
                        Column {
                            id: words
                            x: row.pad + row.iconRoom
                            width: row.width - x - row.pad
                            anchors.verticalCenter: parent.verticalCenter
                            M3Text {
                                id: label
                                role: "labelLarge"
                                text: row.modelData.label
                                color: row.contentColor
                                opacity: row.dim
                            }
                            M3Text {
                                width: parent.width
                                visible: row.note !== ""
                                role: "bodySmall"
                                text: row.note
                                color: Theme.contentSurfaceVariant
                                wrapMode: Text.Wrap
                            }
                        }
                    }
                }
            }
        }
    }
}
