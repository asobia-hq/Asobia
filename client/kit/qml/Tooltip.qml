import QtQuick

// M3 plain tooltip: inverse surface, body small, extra-small corners, after a short dwell.
Surface {
    id: tip

    property string text: ""
    property bool shown: false
    property bool above: false
    // Beside the item, on its right (the navigation rail: below or above would leave
    // the window or cover the next item).
    property bool beside: false

    readonly property bool _wanted: shown && dwell.done
    z: 200
    width: label.implicitWidth + 16
    height: 24
    radius: Theme.cornerExtraSmall
    role: "inverseSurface"
    elevation: 2
    x: beside ? parent.width + 8 : Math.round((parent.width - width) / 2)
    y: beside ? Math.round((parent.height - height) / 2)
              : above ? -height - 6 : parent.height + 6
    opacity: fade.value
    scale: 0.9 + 0.1 * fade.value
    visible: opacity > 0.01

    Timer {
        id: dwell
        property bool done: false
        interval: Theme.tooltipDelay
        running: tip.shown && !done
        onTriggered: done = true
    }
    onShownChanged: if (!shown) dwell.done = false

    Spring {
        id: fade
        motion: "effectsFast"
        target: tip._wanted ? 1 : 0
    }

    M3Text {
        id: label
        anchors.centerIn: parent
        role: "bodySmall"
        text: tip.text
        color: Theme.inverseOnSurface
    }
}
