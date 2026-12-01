pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit

// The hand-picked seed colours of "My colour", the quick picks of the colour picker
// (parts/ColourPicker.qml): one circle per colour, well apart on the hue wheel and mid in tone,
// so the Material 3 scheme each seeds stays calm and readable (the window wears it at once).
// One tab stop for the strip (the chosen circle, else the first); the arrows walk them, Enter
// or Space picks. The chosen one wears a ring (and a check where there is room), so it never
// shows by colour alone.
Flow {
    id: strip

    // [{ value: "#rrggbb", name: "Red" }] - the names come from the page's data.
    property var seeds: []
    property string selected: ""
    readonly property int count: seeds.length
    // One circle's cell (px): the circle fills most of it, the chosen ring the rest.
    property real size: 48
    readonly property bool anyChosen: seeds.some(seed => seed.value === selected)
    signal picked(string value)

    function itemAt(index) {
        return repeater.itemAt(index)
    }
    // The arrows walk the strip; at its ends they stay.
    function focusSibling(index, step) {
        const next = Math.max(0, Math.min(seeds.length - 1, index + step))
        const item = repeater.itemAt(next)
        if (item)
            item.forceActiveFocus(Qt.TabFocusReason)
    }

    spacing: size / 4
    Repeater {
        id: repeater
        model: strip.seeds
        delegate: Item {
            id: swatch
            required property var modelData
            required property int index
            readonly property bool chosen: strip.selected === modelData.value

            width: strip.size
            height: strip.size
            // The strip is one stop of the Tab order: the arrows walk inside it.
            activeFocusOnTab: chosen || (!strip.anyChosen && index === 0)
            Accessible.role: Accessible.RadioButton
            Accessible.name: modelData.name
            Accessible.checkable: true
            Accessible.checked: chosen
            Accessible.onPressAction: swatch.pick()
            Accessible.onToggleAction: swatch.pick()

            function pick() {
                strip.picked(modelData.value)
            }

            // Lit by the pointer: the circle breathes a little (motion is a spring).
            Spring {
                id: lift
                motion: "spatialFast"
                epsilon: 0.001
                target: tap.pressed ? 0.92 : (hover.hovered ? 1.08 : 1)
            }
            Rectangle {
                anchors.centerIn: parent
                width: strip.size * 5 / 6
                height: width
                radius: width / 2
                color: swatch.modelData.value
                scale: lift.value
                antialiasing: true
            }
            // The chosen one: a ring outside the circle, not colour alone.
            Rectangle {
                anchors.centerIn: parent
                width: strip.size - 2
                height: width
                radius: width / 2
                visible: swatch.chosen
                color: "transparent"
                border.width: 2
                border.color: Theme.contentSurface
                antialiasing: true
            }
            // ... and, where there is room, a check in the theme's own pair, so it reads on any
            // seed colour.
            Rectangle {
                anchors.centerIn: parent
                visible: swatch.chosen && strip.size >= 40
                width: 20
                height: 20
                radius: width / 2
                color: Theme.surface
                antialiasing: true
                Icon {
                    anchors.centerIn: parent
                    name: "check"
                    size: Theme.iconExtraSmall
                    weight: 600
                    color: Theme.contentSurface
                }
            }
            FocusRing {
                targetRadius: swatch.height / 2
                shown: swatch.activeFocus && Theme.keyboard
            }
            HoverHandler {
                id: hover
                cursorShape: Qt.PointingHandCursor
            }
            TapHandler {
                id: tap
                // Takes the press for itself, like every kit control.
                gesturePolicy: TapHandler.ReleaseWithinBounds
                onTapped: swatch.pick()
            }
            Keys.onLeftPressed: event => { Theme.keyboard = true; strip.focusSibling(swatch.index, -1); event.accepted = true }
            Keys.onRightPressed: event => { Theme.keyboard = true; strip.focusSibling(swatch.index, 1); event.accepted = true }
            // A wrapped row walks the same way: the neighbour above or below.
            Keys.onUpPressed: event => { Theme.keyboard = true; strip.focusSibling(swatch.index, -1); event.accepted = true }
            Keys.onDownPressed: event => { Theme.keyboard = true; strip.focusSibling(swatch.index, 1); event.accepted = true }
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Home) {
                    Theme.keyboard = true
                    strip.focusSibling(0, 0)
                    event.accepted = true
                } else if (event.key === Qt.Key_End) {
                    Theme.keyboard = true
                    strip.focusSibling(swatch.index, strip.count - 1 - swatch.index)
                    event.accepted = true
                } else if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                    swatch.pick()
                    event.accepted = true
                }
            }
        }
    }
}
