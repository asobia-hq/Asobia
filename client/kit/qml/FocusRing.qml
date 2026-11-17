import QtQuick

// M3 focus indicator: 3 px in `secondary`, 2 px outside the component, following its corners.
// Only shown for keyboard focus (the shell tracks whether the last input came from the keys).
Rectangle {
    id: ring

    property Item target: parent
    property real targetRadius: 0
    property bool shown: false
    readonly property real gap: 2
    readonly property real thickness: 3

    x: -gap - thickness
    y: -gap - thickness
    width: (target ? target.width : 0) + 2 * (gap + thickness)
    height: (target ? target.height : 0) + 2 * (gap + thickness)
    radius: targetRadius + gap + thickness
    color: "transparent"
    border.width: thickness
    border.color: Theme.secondary
    opacity: fade.value
    visible: opacity > 0.01
    z: 100

    Spring {
        id: fade
        motion: "effectsFast"
        target: ring.shown ? 1 : 0
    }
}
