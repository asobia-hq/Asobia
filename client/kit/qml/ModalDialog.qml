import QtQuick
import QtQuick.Effects

// M3 basic dialog, for questions and warnings on a desktop window: a scrim over the whole
// window and a dialog in its middle, at most `maxWidth` (560) px wide, extra-large corners,
// the headline at its top left and the actions at its bottom right. It comes in on a spatial
// spring (from a little smaller, growing out of its centre) while it and the scrim fade in on
// an effects spring; with less motion it only fades. (The bottom sheet, ModalSheet, stays in
// the kit for a phone-sized window; on a desktop a question comes in the middle, 27.11.2026.)
//
// The same contract as ModalSheet, so an owner swaps one for the other: the owner gives the
// title, the body (the default property: a column that scrolls when it is taller than the
// room) and `footer` (the actions, always in view). Esc or a click on the scrim (unless
// `scrimDismisses` is off) emit `dismissed`; the owner then sets `open` to false. While open, Tab and Shift+Tab move only
// between the dialog's controls (the window's own Tab shortcut asks `nextFocus`), the first
// control takes the focus, and on closing the focus goes back to `returnFocus` (or to what
// had it when the dialog opened).
FocusScope {
    id: dialog

    property bool open: false
    property string title: ""
    // Kept for the ModalSheet contract: a dialog has no close button (Esc, the scrim and its
    // own actions close it).
    property string closeTip: ""
    property Item returnFocus: null
    // Whether a click on the scrim dismisses it (Esc always does). Off while the user works
    // in another window the dialog waits for: a click that only brings this window forward
    // lands on the scrim.
    property bool scrimDismisses: true
    property real maxWidth: 560
    property real minWidth: 280
    // Room kept free around the dialog in a small window.
    property real margin: 48
    default property alias content: column.data
    property alias footer: footerSlot.data
    readonly property alias box: box
    readonly property alias body: flick
    // At rest: fully open or fully gone.
    readonly property bool settled: !grow.running && !fade.running
    signal dismissed()

    visible: open || fade.value > 0.002
    enabled: open
    // Fading out after it closed: off already, but its buttons keep their look (kit Button).
    readonly property bool modalClosing: !open && visible

    // What had the focus when the dialog opened, for its return when there is no returnFocus.
    property Item _focusBefore: null
    onOpenChanged: {
        if (open) {
            Modals.opened(dialog)
            _focusBefore = Window.activeFocusItem
            flick.contentY = 0
            // A tick later: the dialog has turned visible and enabled by then.
            Qt.callLater(focusFirst)
        } else {
            Modals.closed(dialog)
            _lastInside = null
            const back = returnFocus ? returnFocus : _focusBefore
            _focusBefore = null
            if (back && !holds(back))
                back.forceActiveFocus(Qt.OtherFocusReason)
        }
    }
    function focusFirst() {
        if (!open || Modals.top !== dialog)
            return
        const first = nextFocus(box, true)
        if (first)
            first.forceActiveFocus(Qt.TabFocusReason)
    }

    // True when `item` is inside the dialog.
    function holds(item) {
        for (let p = item; p; p = p.parent)
            if (p === box)
                return true
        return false
    }
    // The next control inside the dialog after `from` in the Tab order (wrapping around).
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
        const from = dialog.Window.activeFocusItem
        const next = nextFocus(from && holds(from) ? from : box, forward)
        if (next)
            next.forceActiveFocus(forward ? Qt.TabFocusReason : Qt.BacktabFocusReason)
    }
    Keys.onTabPressed: event => { moveFocus(true); event.accepted = true }
    Keys.onBacktabPressed: event => { moveFocus(false); event.accepted = true }
    // Esc belongs to the dialog while it is open, before any window shortcut.
    Keys.onShortcutOverride: event => event.accepted = dialog.open && event.key === Qt.Key_Escape
    Keys.onEscapePressed: event => { dialog.dismissed(); event.accepted = true }

    // A control that takes the focus scrolls into view. Followed through the window's signal,
    // not a binding: the trap below moves the focus while the change is being told, and a
    // property bound to the focus then counted that as a binding loop (QML's warning).
    // The last control inside that had the focus: the trap below starts from it.
    property Item _lastInside: null
    property bool _trapping: false
    Component.onDestruction: Modals.closed(dialog)
    Connections {
        target: dialog.Window.window
        function onActiveFocusItemChanged() {
            dialog._focusMoved()
        }
    }
    function _focusMoved() {
        const item = dialog.Window.window ? dialog.Window.window.activeFocusItem : null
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
            if (Modals.top !== dialog || _trapping)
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
        id: grow
        motion: "spatialDefault"
        epsilon: 0.001
        target: dialog.open || Theme.reducedMotion ? 1 : Theme.dialogEnterScale
    }
    Spring {
        id: fade
        motion: "effectsDefault"
        target: dialog.open ? 1 : 0
    }

    // The scrim takes every press, wheel turn and hover from what lies under it. Presses go to
    // a handler that grabs them for itself: an item that only accepts a press (a MouseArea)
    // still lets it reach the pointer handlers under it (a card's TapHandler, a rail button),
    // which would then react to a click on the dialog (see ModalSheet).
    TapHandler {
        acceptedButtons: Qt.AllButtons
        gesturePolicy: TapHandler.WithinBounds
        onTapped: {
            if (dialog.scrimDismisses)
                dialog.dismissed()
        }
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
        readonly property real room: dialog.height - 2 * dialog.margin
        width: Math.max(Math.min(dialog.minWidth, dialog.width - 32),
                        Math.min(dialog.maxWidth, dialog.width - 2 * dialog.margin))
        height: Math.min(room, header.height + column.implicitHeight + footerArea.height)
        x: Math.round((dialog.width - width) / 2)
        y: Math.round((dialog.height - height) / 2)
        opacity: Math.max(0, Math.min(1, fade.value))
        scale: grow.value
        Accessible.role: Accessible.Dialog
        Accessible.name: dialog.title

        RectangularShadow {
            anchors.fill: parent
            radius: Theme.cornerExtraLarge
            offset.y: 6
            blur: 24
            color: Theme.alpha(Theme.shadow, 0.3)
        }
        Surface {
            anchors.fill: parent
            role: "surfaceContainerHigh"
            elevation: 3
            radius: Theme.cornerExtraLarge
        }
        // Presses on the dialog itself stay on it (they would close it on the scrim), grabbed
        // by a handler for the reason above. Wheel turns go on to the body.
        TapHandler {
            acceptedButtons: Qt.AllButtons
            gesturePolicy: TapHandler.WithinBounds
        }
        MouseArea {
            anchors.fill: parent
            acceptedButtons: Qt.NoButton
            onWheel: wheel => wheel.accepted = false
        }

        Item {
            id: header
            width: box.width
            height: headline.y + headline.height + 16
            M3Text {
                id: headline
                x: 24
                y: 24
                width: box.width - 48
                role: "headlineSmall"
                text: dialog.title
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }
        }

        Flickable {
            id: flick
            y: header.height
            width: box.width
            height: box.height - header.height - footerArea.height
            contentWidth: width
            contentHeight: column.implicitHeight
            clip: contentHeight > height + 0.5
            interactive: clip
            boundsBehavior: Flickable.StopAtBounds
            flickDeceleration: 2600
            Column {
                id: column
                x: 24
                width: flick.width - 48
            }
        }
        // A body that scrolls shows a divider at the edge where more of it is hidden (M3's
        // scrolling dialog), so a cut line reads as "there is more", not as the end.
        Rectangle {
            x: 0
            y: flick.y
            width: box.width
            height: Theme.dividerThickness
            color: Theme.outlineVariant
            visible: flick.interactive && flick.contentY > 0.5
        }
        Rectangle {
            x: 0
            y: flick.y + flick.height - height
            width: box.width
            height: Theme.dividerThickness
            color: Theme.outlineVariant
            visible: flick.interactive && flick.contentY < flick.contentHeight - flick.height - 0.5
        }

        Item {
            id: footerArea
            y: box.height - height
            width: box.width
            height: footerSlot.height + 24 + 24
            Item {
                id: footerSlot
                x: 24
                y: 24
                width: footerArea.width - 48
                height: childrenRect.height
            }
        }
    }
}
