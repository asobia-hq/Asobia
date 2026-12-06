import QtQuick
import QtQuick.Effects

// M3 modal bottom sheet, as on a large screen: a scrim over the whole window and a sheet of
// at most `maxWidth` (640) px, centred at the bottom, with extra-large top corners. It rises
// on a spatial spring (its surface reaches below the window's edge, so an overshoot shows no
// gap) and the scrim fades on an effects spring.
//
// The owner gives the title, the body (the default property: a column that scrolls when it
// is taller than the room) and `footer` (actions that always stay in view, under a divider).
// Esc, a click on the scrim or the close button emit `dismissed`; the owner then sets
// `open` to false. While open, Tab and Shift+Tab move only between the sheet's controls (the
// window's own Tab shortcut asks `nextFocus`), the first control takes the focus, and on
// closing the focus goes back to `returnFocus` (the button that opened it).
FocusScope {
    id: sheet

    property bool open: false
    property string title: ""
    property string closeTip: ""
    property Item returnFocus: null
    property real maxWidth: 640
    // Room kept free above the sheet: it never covers a large window to the top.
    property real topGap: 72
    default property alias content: column.data
    property alias footer: footerSlot.data
    readonly property alias box: box
    readonly property alias body: flick
    readonly property alias closeButton: closeButton
    // At rest: fully open or fully gone.
    readonly property bool settled: !rise.running && !fade.running
    signal dismissed()

    visible: open || rise.value > 0.001 || fade.value > 0.002
    enabled: open
    // Fading out after it closed: off already, but its buttons keep their look (kit Button).
    readonly property bool modalClosing: !open && visible

    onOpenChanged: {
        if (open) {
            Modals.opened(sheet)
            flick.contentY = 0
            // A tick later: the sheet has turned visible and enabled by then.
            Qt.callLater(focusFirst)
        } else {
            Modals.closed(sheet)
            _lastInside = null
            if (returnFocus)
                returnFocus.forceActiveFocus(Qt.OtherFocusReason)
        }
    }
    function focusFirst() {
        if (!open || Modals.top !== sheet)
            return
        const first = nextFocus(box, true)
        if (first)
            first.forceActiveFocus(Qt.TabFocusReason)
    }

    // True when `item` is inside the sheet.
    function holds(item) {
        for (let p = item; p; p = p.parent)
            if (p === box)
                return true
        return false
    }
    // The next control inside the sheet after `from` in the Tab order (wrapping around).
    function nextFocus(from, forward) {
        let item = from
        for (let i = 0; i < 1000 && item; i++) {
            item = item.nextItemInFocusChain(forward)
            if (item && item !== box && holds(item) && item.activeFocusOnTab)
                return item
            if (item === from)
                break
        }
        return null
    }
    function moveFocus(forward) {
        Theme.keyboard = true
        const from = sheet.Window.activeFocusItem
        const next = nextFocus(from && holds(from) ? from : box, forward)
        if (next)
            next.forceActiveFocus(forward ? Qt.TabFocusReason : Qt.BacktabFocusReason)
    }
    Keys.onTabPressed: event => { moveFocus(true); event.accepted = true }
    Keys.onBacktabPressed: event => { moveFocus(false); event.accepted = true }
    // Esc belongs to the sheet while it is open, before any window shortcut.
    Keys.onShortcutOverride: event => event.accepted = sheet.open && event.key === Qt.Key_Escape
    Keys.onEscapePressed: event => { sheet.dismissed(); event.accepted = true }

    // A control that takes the focus scrolls into view. Followed through the window's signal,
    // not a binding: the trap below moves the focus while the change is being told (see
    // ModalDialog).
    // The last control inside that had the focus: the trap below starts from it.
    property Item _lastInside: null
    property bool _trapping: false
    Component.onDestruction: Modals.closed(sheet)
    Connections {
        target: sheet.Window.window
        function onActiveFocusItemChanged() {
            sheet._focusMoved()
        }
    }
    function _focusMoved() {
        const item = sheet.Window.window ? sheet.Window.window.activeFocusItem : null
        if (!open || !item)
            return
        // The trap: a control with activeFocusOnTab moves the focus along the window's own
        // chain when a Tab or Shift+Tab reaches it without the window's Tab shortcut (a key
        // the shortcut map never saw). Whatever takes the focus outside while open, the
        // focus comes back: to the next control after the last one inside, in the way the
        // window's chain went (forward when it took the next item, backward otherwise).
        if (!holds(item)) {
            // Only the topmost modal traps (another one opened over this holds the focus
            // now), and never from inside its own correction.
            if (Modals.top !== sheet || _trapping)
                return
            _trapping = true
            const last = _lastInside
            if (last && last.visible && holds(last)) {
                const forward = last.nextItemInFocusChain(true) === item
                const back = nextFocus(last, forward)
                if (back)
                    back.forceActiveFocus(forward ? Qt.TabFocusReason : Qt.BacktabFocusReason)
            } else {
                Qt.callLater(focusFirst)
            }
            _trapping = false
            return
        }
        // The focus back on the control it was on before the window lost it (Alt+Tab away
        // and back): no move, the body stays where it was read.
        const back = item === _lastInside
        _lastInside = item
        if (back)
            return
        let inBody = false
        for (let p = item; p && !inBody; p = p.parent)
            inBody = p === column
        if (!inBody)
            return
        const top = item.mapToItem(column, 0, 0).y
        const most = Math.max(0, flick.contentHeight - flick.height)
        if (top - 8 < flick.contentY)
            flick.contentY = Math.max(0, top - 8)
        else if (top + item.height + 8 > flick.contentY + flick.height)
            flick.contentY = Math.min(most, top + item.height + 8 - flick.height)
    }

    Spring {
        id: rise
        motion: "spatialDefault"
        epsilon: 0.001
        target: sheet.open ? 1 : 0
    }
    Spring {
        id: fade
        motion: "effectsDefault"
        target: sheet.open ? 1 : 0
    }

    // The scrim takes every press, wheel turn and hover from what lies under it. Presses go to
    // a handler that grabs them for itself: an item that only accepts a press (a MouseArea)
    // still lets it reach the pointer handlers under it (the default TapHandler of a card, a
    // rail button), which then react to a click on the sheet (22.11.2026). The same holds for
    // the sheet's own controls (kit buttons and chips grab their presses) and for the sheet's
    // body (the handler on `box`).
    TapHandler {
        acceptedButtons: Qt.AllButtons
        gesturePolicy: TapHandler.WithinBounds
        onTapped: sheet.dismissed()
    }
    MouseArea {
        anchors.fill: parent
        hoverEnabled: true
        acceptedButtons: Qt.NoButton
        onWheel: wheel => wheel.accepted = true
        Rectangle {
            anchors.fill: parent
            color: Theme.alpha(Theme.scrim, 0.32 * fade.value)
        }
    }

    Item {
        id: box
        readonly property real overhang: 48
        readonly property real room: sheet.height - sheet.topGap
        width: Math.min(sheet.maxWidth, sheet.width - 32)
        height: Math.min(room, header.height + column.implicitHeight + 16 + footerArea.height)
        x: Math.round((sheet.width - width) / 2)
        y: sheet.height - height + (1 - rise.value) * (height + 32)
        Accessible.role: Accessible.Dialog
        Accessible.name: sheet.title

        RectangularShadow {
            x: 0
            y: 0
            width: box.width
            height: box.height + box.overhang
            radius: Theme.cornerExtraLarge
            offset.y: -1
            blur: 12
            color: Theme.alpha(Theme.shadow, 0.25 * fade.value)
        }
        Surface {
            width: box.width
            height: box.height + box.overhang
            role: "surfaceContainerLow"
            elevation: 1
            radius: Theme.cornerExtraLarge
            bottomLeftRadius: 0
            bottomRightRadius: 0
        }
        // Presses on the sheet itself stay on it (they would close it on the scrim), grabbed by
        // a handler for the reason above. Wheel turns go on to the body.
        TapHandler {
            acceptedButtons: Qt.AllButtons
            gesturePolicy: TapHandler.WithinBounds
        }
        MouseArea {
            width: box.width
            height: box.height + box.overhang
            acceptedButtons: Qt.NoButton
            onWheel: wheel => wheel.accepted = false
        }

        Item {
            id: header
            width: box.width
            height: 72
            M3Text {
                x: 24
                anchors.verticalCenter: parent.verticalCenter
                width: closeButton.x - x - 8
                role: "headlineSmall"
                text: sheet.title
                elide: Text.ElideRight
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }
            IconButton {
                id: closeButton
                x: box.width - width - 12
                anchors.verticalCenter: parent.verticalCenter
                size: 48
                icon: "close"
                tip: sheet.closeTip
                onClicked: sheet.dismissed()
            }
        }

        Flickable {
            id: flick
            y: header.height
            width: box.width
            height: box.height - header.height - footerArea.height
            contentWidth: width
            contentHeight: column.implicitHeight + 16
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            flickDeceleration: 2600
            Column {
                id: column
                x: 24
                width: flick.width - 48
            }
        }

        Item {
            id: footerArea
            y: box.height - height
            width: box.width
            height: footerSlot.height + 16 + 24
            Surface {
                width: parent.width
                height: 1
                role: "outlineVariant"
                antialiasing: false
            }
            Item {
                id: footerSlot
                x: 24
                y: 16
                width: footerArea.width - 48
                height: childrenRect.height
            }
        }
    }
}
