import QtQuick
import QtQuick.Effects

// A pane that comes in from the trailing edge (the downloads): `surfaceContainerLow`, large
// corners on its leading side, as wide as a fixed pane (PaneLayout.sidePaneWidth: 360 at
// expanded, 412 from large).
//
// It fills the room it is given (the window after the rail) and decides how to stand there:
// - pushes: when the page keeps its primary minimum beside it (PaneLayout.sidePanePushes),
//   it stands beside the content, and `pushWidth` tells the owner how much narrower to lay the
//   content out (it follows the slide, so the content reflows on the same spring);
// - overlays: on a narrower page it comes over the content with a scrim; it is modal then:
//   Tab stays inside, a press on the scrim dismisses it.
//
// The same contract as the kit's dialogs: the owner sets `open`; Esc (and the scrim) emit
// `dismissed`, the owner then sets `open` to false. On opening the focus goes to its first
// control, on closing back to `returnFocus` (or what had it before). It slides on a spatial
// spring; with less motion it is there (or gone) at once.
FocusScope {
    id: pane

    property bool open: false
    // What screen readers call it ("Downloads").
    property string title: ""
    // The window's width: the breakpoint (the room given may be narrower: the rail).
    property real windowWidth: width
    property Item returnFocus: null
    default property alias content: body.data
    readonly property alias panel: panel
    readonly property alias body: body
    readonly property bool pushes: layout.sidePanePushes
    readonly property bool modal: open && !pushes
    readonly property real paneWidth: layout.sidePaneWidth
    // How far the pane stands in now, 0..1 (its slide, kept inside the window).
    readonly property real shown: Math.max(0, Math.min(1, slide.value))
    // How much narrower the owner lays out the content beside a pushing pane, now.
    readonly property real pushWidth: pushes ? Math.round(paneWidth * shown) : 0
    // At rest: fully in or fully out.
    readonly property bool settled: !slide.running
    signal dismissed()

    visible: open || slide.value > 0.002
    enabled: open

    PaneLayout {
        id: layout
        windowWidth: pane.windowWidth
        pageWidth: pane.width
    }

    Spring {
        id: slide
        motion: "spatialDefault"
        epsilon: 0.002
        target: pane.open ? 1 : 0
        onTargetChanged: if (Theme.reducedMotion) snap()
    }
    Spring {
        id: fade
        motion: "effectsDefault"
        target: pane.modal ? 1 : 0
        onTargetChanged: if (Theme.reducedMotion) snap()
    }

    property Item _focusBefore: null
    onOpenChanged: {
        if (open) {
            _focusBefore = Window.activeFocusItem
            if (modal)
                Modals.opened(pane)
            Qt.callLater(focusFirst)
        } else {
            Modals.closed(pane)
            _lastInside = null
            const back = returnFocus ? returnFocus : _focusBefore
            _focusBefore = null
            const now = Window.activeFocusItem
            if (back && (now === null || holds(now) || now === pane))
                back.forceActiveFocus(Qt.OtherFocusReason)
        }
    }
    // Pushing on a wide window, modal on a narrow one: a resize can turn it from one into
    // the other while it is open.
    onModalChanged: {
        if (modal)
            Modals.opened(pane)
        else
            Modals.closed(pane)
    }
    Component.onDestruction: Modals.closed(pane)

    function holds(item) {
        for (let p = item; p; p = p.parent)
            if (p === panel)
                return true
        return false
    }
    // The pane's controls in Tab order: its visible, enabled items that take the focus by Tab,
    // depth first in the order they stand (the window's whole focus chain is far longer).
    function controls() {
        const found = []
        const walk = item => {
            for (let i = 0; i < item.children.length; i++) {
                const c = item.children[i]
                if (!c.visible || !c.enabled)
                    continue
                if (c.activeFocusOnTab)
                    found.push(c)
                walk(c)
            }
        }
        walk(panel)
        return found
    }
    // The next control inside the pane after `from` in the Tab order (wrapping around); the
    // window's Tab asks the topmost modal (kit Modals) through this.
    function nextFocus(from, forward) {
        const list = controls()
        if (list.length === 0)
            return null
        let at = -1
        for (let p = from; p && at < 0; p = p.parent)
            at = list.indexOf(p)
        if (at < 0)
            return forward ? list[0] : list[list.length - 1]
        return list[(at + (forward ? 1 : -1) + list.length) % list.length]
    }
    function focusFirst() {
        if (!open)
            return
        const first = nextFocus(panel, true)
        if (first)
            first.forceActiveFocus(Qt.TabFocusReason)
        else
            panel.forceActiveFocus(Qt.OtherFocusReason)
    }
    function moveFocus(forward) {
        Theme.keyboard = true
        const from = Window.activeFocusItem
        const next = nextFocus(from && holds(from) ? from : panel, forward)
        if (next)
            next.forceActiveFocus(forward ? Qt.TabFocusReason : Qt.BacktabFocusReason)
    }
    // Modal: Tab stays inside, through the window's Tab shortcut (it asks `nextFocus` of the
    // topmost modal, kit Modals) and through the trap below for a Tab that reaches a control
    // itself. Pushing: Tab goes on through the window as usual.
    // Esc belongs to the pane while the focus is in it, before any window shortcut.
    Keys.onShortcutOverride: event => event.accepted = pane.open && event.key === Qt.Key_Escape
    Keys.onEscapePressed: event => { pane.dismissed(); event.accepted = true }

    // The modal pane keeps the focus: a control with activeFocusOnTab moves the focus along
    // the window's own chain when a Tab reaches it without the window's Tab shortcut, and
    // whatever takes the focus outside while it is modal, the focus comes back: to the next
    // control after the last one inside, in the way the chain went (as kit ModalDialog).
    property Item _lastInside: null
    property bool _trapping: false
    Connections {
        target: pane.Window.window
        function onActiveFocusItemChanged() {
            pane._focusMoved()
        }
    }
    function _focusMoved() {
        const item = Window.window ? Window.window.activeFocusItem : null
        if (!item || !open)
            return
        if (holds(item)) {
            _lastInside = item
            return
        }
        if (!modal || Modals.top !== pane || _trapping)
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
    }

    // ---- the scrim (modal only): takes every press, wheel turn and hover of the content
    Item {
        anchors.fill: parent
        visible: fade.value > 0.002
        TapHandler {
            enabled: pane.modal
            acceptedButtons: Qt.AllButtons
            gesturePolicy: TapHandler.WithinBounds
            onTapped: pane.dismissed()
        }
        MouseArea {
            anchors.fill: parent
            enabled: pane.modal
            hoverEnabled: true
            acceptedButtons: Qt.NoButton
            onWheel: wheel => wheel.accepted = true
        }
        Rectangle {
            anchors.fill: parent
            color: Theme.alpha(Theme.scrim, Theme.scrimOpacity * Math.max(0, Math.min(1, fade.value)))
        }
    }

    // ---- the pane
    Item {
        id: panel
        width: pane.paneWidth
        height: pane.height
        x: pane.width - width * pane.shown
        activeFocusOnTab: false
        Accessible.role: Accessible.Pane
        Accessible.name: pane.title

        RectangularShadow {
            anchors.fill: parent
            visible: pane.modal || fade.value > 0.002
            opacity: Math.max(0, Math.min(1, fade.value))
            radius: Theme.cornerLarge
            blur: Theme.sheetShadowBlur
            color: Theme.alpha(Theme.shadow, Theme.sheetShadowAlpha)
        }
        Surface {
            anchors.fill: parent
            role: "surfaceContainerLow"
            elevation: pane.modal ? 1 : 0
            topLeftRadius: Theme.cornerLarge
            bottomLeftRadius: Theme.cornerLarge
            topRightRadius: 0
            bottomRightRadius: 0
        }
        // Presses on the pane stay on it (on the scrim they would close it).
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
        Item {
            id: body
            anchors.fill: parent
        }
    }
}
