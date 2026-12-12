import QtQuick
import QtQuick.Effects

// A pane that comes in from the trailing edge (the downloads): `surfaceContainerLow`, large
// corners on its leading side, as wide as a fixed pane (PaneLayout.sidePaneWidth: 360 at
// expanded, 412 from large).
//
// It fills the room it is given (the window after the rail) and decides how to stand there:
// - pushes: when the page keeps its primary minimum beside it (PaneLayout.sidePanePushes),
//   it stands beside the content as one more page pane (the page's `surface`, every corner
//   extra large, no shadow), and `pushWidth` tells the owner how much narrower to lay the
//   content out: the pane and the spacer before it (it follows the slide, so the content
//   reflows on the same spring; a resize across the threshold moves it on a spring too);
// - overlays: on a narrower page it comes over the content with a scrim; it is modal then:
//   Tab stays inside, a press on the scrim dismisses it. The scrim reaches `scrimLeading`
//   past the pane's leading edge: the owner gives the rail's width, so the whole window is
//   dimmed and nothing beside the pane takes a press.
// - `inset`: the frame the window keeps around its page panes (the content pane stands that
//   far from the window's top, bottom and trailing edges). A pushing pane stands inside it,
//   as one more page pane; over the content it reaches the window's edges. Give the pane the
//   room up to the window's edges then: the threshold is worked out without the inset.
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
    // How far the scrim reaches past the leading edge (the rail beside the room given).
    property real scrimLeading: 0
    // The window's frame around page panes (see above); 0: none.
    property real inset: 0
    default property alias content: body.data
    readonly property alias panel: panel
    readonly property alias body: body
    readonly property alias scrim: scrim
    readonly property bool pushes: layout.sidePanePushes
    readonly property bool modal: open && !pushes
    readonly property real paneWidth: layout.sidePaneWidth
    // How far the pane stands in now, 0..1 (its slide, kept inside the window).
    readonly property real shown: Math.max(0, Math.min(1, slide.value))
    // How much narrower the owner lays out the content beside a pushing pane, now: the pane
    // and the spacer between it and the content.
    readonly property real pushWidth: Math.round((paneWidth + Theme.paneSpacer) * shown
                                                 * Math.max(0, Math.min(1, pushing.value)))
    // At rest: fully in or fully out.
    readonly property bool settled: !slide.running && !pushing.running
    // How far the pane stands inside the window's frame now (`inset` when pushing, 0 over the
    // content; between the two while a resize crosses the threshold).
    readonly property real frame: inset * Math.max(0, Math.min(1, pushing.value))
    signal dismissed()

    // Open as far as its controls go: set after the focus has gone back on closing, so the
    // focus never drops out of a pane that turned off under it first.
    property bool _live: false
    visible: _live || slide.value > 0.002
    enabled: _live

    PaneLayout {
        id: layout
        windowWidth: pane.windowWidth
        pageWidth: pane.width - pane.inset
    }

    Spring {
        id: slide
        motion: "spatialDefault"
        epsilon: 0.002
        target: pane.open ? 1 : 0
        onTargetChanged: if (Theme.reducedMotion) snap()
    }
    // Pushing (1) or over the content (0): a resize across the threshold while it is open.
    Spring {
        id: pushing
        motion: "spatialDefault"
        epsilon: 0.002
        target: pane.pushes ? 1 : 0
        onTargetChanged: if (Theme.reducedMotion || !pane.open) snap()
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
            _live = true
            if (modal)
                Modals.opened(pane)
            Qt.callLater(focusFirst)
        } else {
            Modals.closed(pane)
            _lastInside = null
            const back = returnFocus ? returnFocus : _focusBefore
            _focusBefore = null
            // The focus goes back when it was in the pane, or nowhere in particular (the
            // window's own content item, or a scope the pane stands in).
            const now = Window.activeFocusItem
            const nowhere = now === null || now === pane || holds(now)
                            || (Window.window && now === Window.window.contentItem)
                            || (now !== null && isAncestor(now, pane))
            if (back && back !== now && nowhere)
                back.forceActiveFocus(Qt.OtherFocusReason)
            _live = false
        }
    }
    // Pushing on a wide window, modal on a narrow one: a resize can turn it from one into
    // the other while it is open; turning modal, it takes the focus in.
    onModalChanged: {
        if (modal) {
            Modals.opened(pane)
            if (!holds(Window.activeFocusItem))
                Qt.callLater(focusFirst)
        } else {
            Modals.closed(pane)
        }
    }
    // Open from the start (no change to react to).
    Component.onCompleted: {
        if (open) {
            _live = true
            if (modal)
                Modals.opened(pane)
        }
    }
    Component.onDestruction: Modals.closed(pane)

    function holds(item) {
        return isAncestor(panel, item)
    }
    // `item` is `outer` or stands inside it.
    function isAncestor(outer, item) {
        for (let p = item; p; p = p.parent)
            if (p === outer)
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

    // ---- the scrim (modal only): takes every press, wheel turn and hover of the content, and
    // of the rail beside it (`scrimLeading`)
    Item {
        id: scrim
        x: -pane.scrimLeading
        width: pane.width + pane.scrimLeading
        height: pane.height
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
        height: pane.height - 2 * pane.frame
        y: pane.frame
        x: pane.width - (width + pane.frame) * pane.shown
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
        // Over the content: a sheet with its leading corners. Beside it: a page pane.
        Surface {
            anchors.fill: parent
            role: pane.pushes ? "surface" : "surfaceContainerLow"
            elevation: pane.modal ? 1 : 0
            topLeftRadius: pane.pushes ? Theme.cornerExtraLarge : Theme.cornerLarge
            bottomLeftRadius: pane.pushes ? Theme.cornerExtraLarge : Theme.cornerLarge
            topRightRadius: pane.pushes ? Theme.cornerExtraLarge : 0
            bottomRightRadius: pane.pushes ? Theme.cornerExtraLarge : 0
        }
        // Presses on the pane stay on it (on the scrim they would close it), and so do wheel
        // turns over its empty parts (what stands under a pushing pane must not scroll).
        TapHandler {
            acceptedButtons: Qt.AllButtons
            gesturePolicy: TapHandler.WithinBounds
        }
        MouseArea {
            anchors.fill: parent
            hoverEnabled: true
            acceptedButtons: Qt.NoButton
            onWheel: wheel => wheel.accepted = true
        }
        Item {
            id: body
            anchors.fill: parent
        }
    }
}
