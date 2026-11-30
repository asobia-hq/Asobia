pragma Singleton
import QtQuick

// The kit's open modal surfaces (ModalDialog, ModalSheet), in the order they opened. Two can
// be open at once (a launch failure comes over the filters; a dropped file brings the Add
// sheet over anything): only the topmost keeps the focus inside itself and answers the
// window's Tab; the ones under it wait until it closes.
QtObject {
    property var stack: []
    readonly property var top: stack.length > 0 ? stack[stack.length - 1] : null

    function opened(modal) {
        stack = stack.filter(m => m !== modal).concat([modal])
    }
    function closed(modal) {
        if (stack.indexOf(modal) >= 0)
            stack = stack.filter(m => m !== modal)
    }
}
