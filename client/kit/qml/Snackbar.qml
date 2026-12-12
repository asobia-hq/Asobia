import QtQuick

// M3 snackbar: inverse surface, body medium (one line, two when it does not fit),
// extra-small corners. Slides up on a spatial spring
// and fades on an effects spring; a new message while one is shown just swaps the text.
//
// One action at most (`actionLabel`, a text button in `inversePrimary`; pressing it emits
// `actionTriggered` and hides the bar). A `sticky` snackbar (a failure that needs an answer)
// stays until it is answered or closed with its close button (`closeTip` names it) and then
// emits `dismissed`; any other one hides by itself after Theme.snackbarDuration (later while
// the keyboard's focus is on its action). Both buttons take the keyboard's focus in the usual
// Tab order.
Item {
    id: bar

    property string message: ""
    property string icon: "info"
    property bool shown: false
    property string actionLabel: ""
    property bool sticky: false
    property string closeTip: ""
    readonly property alias actionButton: action
    readonly property alias closeButton: close
    signal actionTriggered()
    signal dismissed()

    // show(text, glyph, action, sticky): the action and stickiness are optional.
    function show(text, glyph, actionText, stays) {
        message = text
        icon = glyph || "info"
        actionLabel = actionText || ""
        sticky = stays === true
        shown = true
        if (sticky)
            hideTimer.stop()
        else
            hideTimer.restart()
    }
    function hide() {
        hideTimer.stop()
        shown = false
    }

    readonly property real maxWidth: Theme.snackbarMaxWidth
    readonly property real pad: Theme.space200
    width: Math.min(maxWidth, row.implicitWidth + 2 * pad - (sticky ? Theme.space100 : 0))
    // Read out by screen readers when it appears.
    Accessible.role: Accessible.AlertMessage
    Accessible.name: message
    // One line: 48 px; a message that needs two lines (a failure's reason) gets them.
    height: Math.max(Theme.space600, messageText.height + 2 * Theme.space150)
    opacity: fade.value
    visible: opacity > 0.01
    enabled: shown
    transform: Translate { y: (1 - slide.value) * Theme.space300 }

    Spring {
        id: slide
        motion: "spatialDefault"
        target: bar.shown ? 1 : 0
        onTargetChanged: if (Theme.reducedMotion) snap()
    }
    Spring {
        id: fade
        motion: "effectsDefault"
        target: bar.shown ? 1 : 0
    }
    Timer {
        id: hideTimer
        interval: Theme.snackbarDuration
        // Not while the keyboard's focus is on its action: it waits for the focus to leave.
        onTriggered: {
            if (action.activeFocus)
                restart()
            else
                bar.shown = false
        }
    }

    Surface {
        anchors.fill: parent
        role: "inverseSurface"
        elevation: 3
        radius: Theme.cornerExtraSmall
    }
    Row {
        id: row
        anchors.verticalCenter: parent.verticalCenter
        x: bar.pad
        spacing: Theme.space150
        Icon {
            anchors.verticalCenter: parent.verticalCenter
            name: bar.icon
            size: Theme.iconSmall
            color: Theme.inversePrimary
        }
        M3Text {
            id: messageText
            anchors.verticalCenter: parent.verticalCenter
            role: "bodyMedium"
            text: bar.message
            color: Theme.inverseOnSurface
            wrapMode: Text.Wrap
            maximumLineCount: 2
            elide: Text.ElideRight
            width: Math.min(implicitWidth, bar.maxWidth - 2 * bar.pad - Theme.iconSmall - parent.spacing
                            - (bar.actionLabel !== "" ? action.implicitWidth + parent.spacing : 0)
                            - (bar.sticky ? close.width + parent.spacing : 0))
        }
        Button {
            id: action
            anchors.verticalCenter: parent.verticalCenter
            visible: bar.actionLabel !== ""
            variant: "inverseText"
            label: bar.actionLabel
            onClicked: {
                bar.hide()
                bar.actionTriggered()
            }
        }
        IconButton {
            id: close
            anchors.verticalCenter: parent.verticalCenter
            visible: bar.sticky
            variant: "inverse"
            icon: "close"
            tip: bar.closeTip
            onClicked: {
                bar.hide()
                bar.dismissed()
            }
        }
    }
}
