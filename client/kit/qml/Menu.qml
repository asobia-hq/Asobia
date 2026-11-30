pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Effects

// A context menu, for the corner of a desktop window that has no Qt Quick Controls: a
// panel of items floating where it was asked for, over a scrim that closes it on any
// press outside. The owner gives `items` (each {label, icon, danger, enabled}) and calls
// `show(x, y)`; Esc, the scrim or a triggered item close it again (the owner only
// reacts: `triggered` says which item, `dismissed` that it closed on its own). While
// open, Up, Down, Home and End move between the items, Enter triggers, Tab stays inside
// (as in the kit's ModalDialog), and on closing the focus goes back to `returnFocus`
// (or to what had it when the menu opened).
//
// The panel springs in from a little smaller while it and the scrim fade in, and lands
// inside the window whatever was asked: it grows down-right from the point, or up from
// it when that does not fit. With less motion it only fades. Like every kit part, only
// Theme tokens colour it; the motion is the kit's Spring.
FocusScope {
    id: menu

    property bool open: false
    property var items: []
    // The menu's name for screen readers (what it is a menu of).
    property string name: ""
    // Where the pointer or the keyboard was asked for it, in this item's own coordinates.
    property real atX: 0
    property real atY: 0
    property Item returnFocus: null
    // The panel is never narrower than this (a label alone may be short).
    property real minWidth: 220
    // The panel itself (the smoke test reads its name and its place).
    readonly property alias menuPanel: panel
    signal dismissed()
    signal triggered(int index)

    visible: open || fade.value > 0.002
    enabled: open

    // What had the focus when the menu opened, for its return when there is no returnFocus.
    property Item _focusBefore: null
    onOpenChanged: {
        if (open) {
            _focusBefore = Window.activeFocusItem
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
            if (item && item.enabled)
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
    function moveFocus(from, forward) {
        Theme.keyboard = true
        const at = from && holds(from) ? from.index : -1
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
            focusFirst()
            event.accepted = true
        } else if (event.key === Qt.Key_End) {
            const last = step(rows.count, false)
            if (last)
                last.forceActiveFocus(Qt.TabFocusReason)
            event.accepted = true
        }
    }

    Spring {
        id: fade
        motion: "effectsDefault"
        target: menu.open ? 1 : 0
    }
    Spring {
        id: grow
        motion: "spatialFast"
        epsilon: 0.001
        target: menu.open || Theme.reducedMotion ? 1 : 0.94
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

    // The widest item decides the panel; every item stretches to it, so the state
    // layer and the focus ring fill the row.
    readonly property real contentWidth: {
        let widest = 0
        for (let i = 0; i < rows.count; i++) {
            const item = rows.itemAt(i)
            if (item)
                widest = Math.max(widest, item.implicitWidth)
        }
        return Math.max(minWidth, widest)
    }
    readonly property real contentHeight: rows.count * rowHeight

    // One item's height; M3 keeps menus compact.
    readonly property real rowHeight: 40

    Item {
        id: panel
        width: menu.contentWidth
        height: menu.contentHeight
        // Grows down and right from the point asked for, or up when that does not fit;
        // never outside the window.
        x: Math.max(4, Math.min(menu.atX, menu.width - width - 4))
        y: menu.atY + height + 4 <= menu.height - 4
              ? Math.max(4, menu.atY)
              : Math.max(4, menu.atY - height)
        opacity: Math.max(0, Math.min(1, fade.value))
        scale: grow.value
        Accessible.role: Accessible.PopupMenu
        Accessible.name: menu.name

        RectangularShadow {
            anchors.fill: parent
            radius: Theme.cornerSmall
            offset.y: 3
            blur: 12
            color: Theme.alpha(Theme.shadow, 0.35)
        }
        Surface {
            anchors.fill: parent
            role: "surfaceContainerHigh"
            radius: Theme.cornerSmall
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
            Repeater {
                id: rows
                model: menu.items
                delegate: Item {
                    id: row
                    required property var modelData
                    required property int index
                    enabled: modelData.enabled === undefined || modelData.enabled
                    readonly property real pad: 14
                    readonly property real iconRoom: modelData.icon && modelData.icon !== ""
                                                         ? Theme.iconExtraSmall + 12 : 0
                    implicitWidth: pad * 2 + iconRoom + label.implicitWidth
                    width: panel.width
                    height: menu.rowHeight
                    Accessible.role: Accessible.MenuItem
                    Accessible.name: modelData.label
                    Accessible.focusable: true
                    Accessible.focused: row.activeFocus
                    Accessible.onPressAction: if (row.enabled) menu.trigger(row.index)
                    Keys.onPressed: event => {
                        if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                            if (row.enabled)
                                menu.trigger(row.index)
                            event.accepted = true
                        }
                    }

                    HoverHandler {
                        id: hover
                        cursorShape: Qt.PointingHandCursor
                    }
                    StateLayer {
                        color: Theme.contentSurface
                        radius: Theme.cornerExtraSmall
                        hovered: hover.hovered && row.enabled
                        focused: row.activeFocus
                        pressed: tap.pressed
                        pressX: tap.point.pressPosition.x
                        pressY: tap.point.pressPosition.y
                    }
                    TapHandler {
                        id: tap
                        enabled: row.enabled
                        onTapped: menu.trigger(row.index)
                    }
                    Icon {
                        id: glyph
                        x: row.pad
                        anchors.verticalCenter: parent.verticalCenter
                        name: row.modelData.icon ? row.modelData.icon : ""
                        size: Theme.iconExtraSmall
                        filled: true
                        color: row.modelData.danger ? Theme.contentError : Theme.contentPrimary
                    }
                    M3Text {
                        id: label
                        x: row.pad + row.iconRoom
                        anchors.verticalCenter: parent.verticalCenter
                        role: "bodyLarge"
                        text: row.modelData.label
                        color: row.modelData.danger ? Theme.contentError : Theme.contentSurface
                    }
                }
            }
        }
    }
}
