pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The colour picker of "My colour" (parts/SettingsEntry.qml, kind "color"), unfolded under
// its row: a square of richness (left to right) and brightness (bottom to top) in the chosen
// hue, a hue bar under it, the colour before and now, its code (#rrggbb) and the hand-picked
// seeds as quick picks. Wide, the square and the bar stand on the left and the rest beside
// them; narrow, everything stacks.
//
// Why under the row and not in a dialog: the whole window wears the colour as it changes, and
// a dialog's scrim would dim exactly what the user is looking at.
//
// Live, and what is kept: while the square or the bar is dragged, the handle and "now" follow
// the hand every frame, and the window wears the colour as soon as the hand rests
// (Theme.pickerRestDelay) or lets go (`previewed`). Not every frame: re-colouring the whole
// window costs about 13 ms on the author's machine (measured on the GPU with
// ASOBIA_BENCH=picker, 01.12.2026: a drag that re-coloured every frame took 21 ms a frame, p95
// 49, and the handle fell behind the pointer). Only letting go keeps the colour (`committed`,
// which goes to the daemon): a drag is not hundreds of saves. The arrows wear each step at
// once and keep it a moment after the last step (Theme.pickerKeepDelay), a typed code on
// Enter or when it is a whole six-digit code, a quick pick at once.
//
// The keyboard: the square, the bar, "before", the code and the quick picks are tab stops; the
// arrows move a handle (Shift: ten times further), Home and End go to the ends.
Item {
    id: picker

    // The kept colour ("#rrggbb", the setting `ui.color_seed`).
    property string value: ""
    // [{ value: "#rrggbb", name }]: the hand-picked seeds of the page (pages/Settings.qml).
    property var seeds: []
    // The colour when the picker was made: "before" goes back to it.
    property string before: ""
    signal previewed(string hex)
    signal committed(string hex)

    // What the handles stand on (each 0..1); the colour is made of them.
    property real hue: 0
    property real sat: 0
    property real val: 0
    readonly property string hex: Colours.hsvToHex(hue, sat, val)
    readonly property bool dragging: squareArea.pressed || hueArea.pressed
    // The code typed could not be read (shown under the field once Enter or leaving it asks).
    property bool invalid: false

    readonly property bool wide: width >= 520
    readonly property real gap: 24
    readonly property real handleSize: 24

    // The square's own content, not theme colours: the pure hue fading to white across and to
    // black down, exactly the HSV model the handles move in.
    readonly property color white: Qt.hsva(0, 0, 1, 1)
    readonly property color clearWhite: Qt.hsva(0, 0, 1, 0)
    readonly property color black: Qt.hsva(0, 0, 0, 1)
    readonly property color clearBlack: Qt.hsva(0, 0, 0, 0)

    readonly property alias square: square
    readonly property alias hueBar: hueBar
    readonly property alias code: code
    readonly property alias beforeSwatch: beforeSwatch
    readonly property alias swatches: quick
    readonly property alias squareHandle: squareHandle

    height: wide ? Math.max(hueBar.y + hueBar.height, side.height) : side.y + side.height

    // Shows a colour on the handles. A grey has no hue and black no richness: those handles
    // stay where they were instead of jumping to the left.
    function show(hexValue) {
        const c = Colours.hexToHsv(hexValue)
        if (!c)
            return
        if (c.s > 0 && c.v > 0)
            hue = c.h
        if (c.v > 0)
            sat = c.s
        val = c.v
    }
    // A new colour from the user. `how`: "drag" (worn now, kept on letting go), "step" (worn
    // now, kept a moment after the last step) or "keep" (worn and kept now).
    function change(h, s, v, how) {
        hue = Colours.clamp(h)
        sat = Colours.clamp(s)
        val = Colours.clamp(v)
        syncCode()
        if (how === "keep") {
            keep()
            return
        }
        if (how === "drag") {
            restLater.restart()
        } else {
            previewTick.start()
            if (how === "step")
                keepLater.restart()
        }
    }
    // A whole colour at once (a quick pick, a typed code, "before").
    function pick(hexValue, how) {
        const c = Colours.hexToHsv(hexValue)
        if (!c)
            return
        const h = c.s > 0 && c.v > 0 ? c.h : hue
        change(h, c.v > 0 ? c.s : sat, c.v, how)
        glide()
    }
    function keep() {
        keepLater.stop()
        restLater.stop()
        previewTick.stop()
        previewed(hex)
        committed(hex)
    }
    // The code field follows the handles, unless it is being typed into.
    function syncCode() {
        if (!code.activeFocus) {
            code.text = hex
            invalid = false
        }
    }
    // Handles glide to a colour set from elsewhere; under a pointer (or with less motion) they
    // are simply there.
    function glide() {
        if (Theme.reducedMotion)
            snapHandles()
    }
    function snapHandles() {
        squareX.snap()
        squareY.snap()
        hueX.snap()
    }
    // Reads the code field: a colour is taken, anything else is said calmly under it.
    function readCode(how) {
        const c = Colours.normalise(code.text)
        if (c === "") {
            invalid = code.text.trim() !== ""
            return false
        }
        invalid = false
        if (c !== hex || how === "keep")
            pick(c, how)
        return true
    }

    onValueChanged: {
        if (!dragging && !keepLater.running && value !== hex) {
            show(value)
            syncCode()
        }
    }
    Component.onCompleted: {
        before = value
        show(value)
        syncCode()
        snapHandles()
    }
    // A step not kept yet when the page re-makes its rows: kept now, so the window never wears
    // a colour the settings do not have.
    Component.onDestruction: {
        if (keepLater.running)
            committed(hex)
    }

    // At most one new scheme per rendered frame while dragging: the last position wins.
    FrameAnimation {
        id: previewTick
        onTriggered: {
            stop()
            picker.previewed(picker.hex)
        }
    }
    // A drag's hand at rest: the window wears the colour under it.
    Timer {
        id: restLater
        interval: Theme.pickerRestDelay
        onTriggered: picker.previewed(picker.hex)
    }
    Timer {
        id: keepLater
        interval: Theme.pickerKeepDelay
        onTriggered: picker.keep()
    }

    // The handles' places, 0..1 of their track: they spring to a colour chosen by the keys or
    // a pick, and follow a drag at once.
    Spring {
        id: squareX
        motion: "spatialFast"
        epsilon: 0.001
        target: picker.sat
    }
    Spring {
        id: squareY
        motion: "spatialFast"
        epsilon: 0.001
        target: 1 - picker.val
    }
    Spring {
        id: hueX
        motion: "spatialFast"
        epsilon: 0.001
        target: picker.hue
    }

    // A round handle: the colour it points at in a light ring with a thin dark edge. It grows a
    // little under the pointer and more while held.
    component Handle: Item {
        id: handle
        property color fill
        property bool lit: false
        property bool held: false
        width: picker.handleSize
        height: picker.handleSize
        scale: grow.value
        Spring {
            id: grow
            motion: "spatialFast"
            epsilon: 0.001
            target: handle.held ? 1.25 : (handle.lit ? 1.12 : 1)
        }
        Rectangle {
            anchors.centerIn: parent
            width: parent.width + 2
            height: width
            radius: width / 2
            color: Theme.pickerEdge
            antialiasing: true
        }
        Rectangle {
            anchors.fill: parent
            radius: width / 2
            color: Theme.pickerRing
            antialiasing: true
        }
        Rectangle {
            anchors.centerIn: parent
            width: parent.width - 2 * Theme.pickerRingWidth
            height: width
            radius: width / 2
            color: handle.fill
            antialiasing: true
        }
    }

    // ---------------------------------------------------------------- the square
    Item {
        id: square
        width: picker.wide ? Math.min(340, Math.max(220, picker.width - picker.gap - 256)) : picker.width
        height: picker.wide ? Math.max(160, side.height - picker.gap - hueBar.height) : 176
        activeFocusOnTab: true
        Accessible.role: Accessible.Slider
        //% "Richness and brightness"
        Accessible.name: qsTrId("settings.color.shade") + ": " + picker.hex
        Accessible.description: picker.hex

        // The three layers are square and clipped once, together: three rounded layers drew
        // three antialiased corners over each other, and the white one showed as a pale fringe
        // round the dark corners (the author, 01.12.2026).
        RoundClip {
            anchors.fill: parent
            radius: Theme.cornerLarge
            Rectangle {
                width: square.width
                height: square.height
                color: Qt.hsva(picker.hue, 1, 1, 1)
            }
            Rectangle {
                width: square.width
                height: square.height
                gradient: Gradient {
                    orientation: Gradient.Horizontal
                    GradientStop { position: 0; color: picker.white }
                    GradientStop { position: 1; color: picker.clearWhite }
                }
            }
            Rectangle {
                width: square.width
                height: square.height
                gradient: Gradient {
                    GradientStop { position: 0; color: picker.clearBlack }
                    GradientStop { position: 1; color: picker.black }
                }
            }
        }
        // A hairline edge, so a pale corner does not melt into a light page.
        Rectangle {
            anchors.fill: parent
            radius: Theme.cornerLarge
            color: "transparent"
            border.width: 1
            border.color: Theme.alpha(Theme.outlineVariant, 0.6)
            antialiasing: true
        }
        Handle {
            id: squareHandle
            x: squareX.value * square.width - width / 2
            y: squareY.value * square.height - height / 2
            fill: picker.hex
            lit: squareArea.containsMouse
            held: squareArea.pressed
        }
        FocusRing {
            targetRadius: Theme.cornerLarge
            shown: square.activeFocus && Theme.keyboard
        }
        MouseArea {
            id: squareArea
            anchors.fill: parent
            hoverEnabled: true
            // The page scrolls by dragging too: a drag that starts here stays here.
            preventStealing: true
            cursorShape: Qt.CrossCursor
            function follow(mouse) {
                picker.change(picker.hue, mouse.x / width, 1 - mouse.y / height, "drag")
                squareX.snap()
                squareY.snap()
            }
            onPressed: mouse => {
                square.forceActiveFocus(Qt.MouseFocusReason)
                // The handle glides to where the press landed; a drag from there follows it.
                picker.change(picker.hue, mouse.x / width, 1 - mouse.y / height, "drag")
                picker.glide()
            }
            onPositionChanged: mouse => {
                if (pressed)
                    follow(mouse)
            }
            onReleased: picker.keep()
            onCanceled: picker.keep()
        }
        Keys.onPressed: event => {
            const step = (event.modifiers & Qt.ShiftModifier) ? 0.1 : 0.01
            let s = picker.sat, v = picker.val
            switch (event.key) {
            case Qt.Key_Left: s -= step; break
            case Qt.Key_Right: s += step; break
            case Qt.Key_Up: v += step; break
            case Qt.Key_Down: v -= step; break
            case Qt.Key_Home: s = 0; break
            case Qt.Key_End: s = 1; break
            case Qt.Key_PageUp: v = 1; break
            case Qt.Key_PageDown: v = 0; break
            default: return
            }
            Theme.keyboard = true
            picker.change(picker.hue, s, v, "step")
            picker.glide()
            event.accepted = true
        }
    }

    // ---------------------------------------------------------------- the hue bar
    Item {
        id: hueBar
        y: square.height + picker.gap
        width: square.width
        height: picker.handleSize
        activeFocusOnTab: true
        Accessible.role: Accessible.Slider
        //% "Hue"
        Accessible.name: qsTrId("settings.color.hue") + ": " + picker.hex
        Accessible.description: picker.hex
        // The slider's value for a screen reader, in degrees round the colour wheel.
        readonly property int value: Math.round(picker.hue * 360)
        readonly property int minimumValue: 0
        readonly property int maximumValue: 360
        // The handle's centre stays on the rounded track: its ends are the track's round caps.
        readonly property real inset: track.height / 2

        Rectangle {
            id: track
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width
            height: 14
            radius: height / 2
            antialiasing: true
            // Red, yellow, green, cyan, blue, magenta and red again: the whole wheel.
            gradient: Gradient {
                orientation: Gradient.Horizontal
                GradientStop { position: 0 / 6; color: Qt.hsva(0 / 6, 1, 1, 1) }
                GradientStop { position: 1 / 6; color: Qt.hsva(1 / 6, 1, 1, 1) }
                GradientStop { position: 2 / 6; color: Qt.hsva(2 / 6, 1, 1, 1) }
                GradientStop { position: 3 / 6; color: Qt.hsva(3 / 6, 1, 1, 1) }
                GradientStop { position: 4 / 6; color: Qt.hsva(4 / 6, 1, 1, 1) }
                GradientStop { position: 5 / 6; color: Qt.hsva(5 / 6, 1, 1, 1) }
                GradientStop { position: 6 / 6; color: Qt.hsva(0, 1, 1, 1) }
            }
        }
        Handle {
            id: hueHandle
            x: hueBar.inset + hueX.value * (hueBar.width - 2 * hueBar.inset) - width / 2
            anchors.verticalCenter: parent.verticalCenter
            fill: Qt.hsva(picker.hue, 1, 1, 1)
            lit: hueArea.containsMouse
            held: hueArea.pressed
        }
        FocusRing {
            targetRadius: hueBar.height / 2
            shown: hueBar.activeFocus && Theme.keyboard
        }
        MouseArea {
            id: hueArea
            anchors.fill: parent
            hoverEnabled: true
            preventStealing: true
            cursorShape: Qt.PointingHandCursor
            function hueAt(x) {
                return (x - hueBar.inset) / (hueBar.width - 2 * hueBar.inset)
            }
            onPressed: mouse => {
                hueBar.forceActiveFocus(Qt.MouseFocusReason)
                picker.change(hueAt(mouse.x), picker.sat, picker.val, "drag")
                picker.glide()
            }
            onPositionChanged: mouse => {
                if (!pressed)
                    return
                picker.change(hueAt(mouse.x), picker.sat, picker.val, "drag")
                hueX.snap()
            }
            onReleased: picker.keep()
            onCanceled: picker.keep()
        }
        Keys.onPressed: event => {
            const step = ((event.modifiers & Qt.ShiftModifier) ? 15 : 1) / 360
            let h = picker.hue
            switch (event.key) {
            case Qt.Key_Left: case Qt.Key_Down: h -= step; break
            case Qt.Key_Right: case Qt.Key_Up: h += step; break
            case Qt.Key_Home: h = 0; break
            case Qt.Key_End: h = 1; break
            default: return
            }
            Theme.keyboard = true
            picker.change(h, picker.sat, picker.val, "step")
            picker.glide()
            event.accepted = true
        }
    }

    // ---------------------------------------------------------------- beside: before and now,
    // the code, the quick picks
    Column {
        id: side
        x: picker.wide ? square.width + picker.gap : 0
        y: picker.wide ? 0 : hueBar.y + hueBar.height + picker.gap
        width: picker.wide ? picker.width - x : picker.width
        spacing: 16

        // Before and now: two halves of one pill. "Before" takes the colour back.
        Item {
            width: parent.width
            height: compareRow.height + 4 + beforeLabel.height
            Row {
                id: compareRow
                width: parent.width
                height: 56
                spacing: 2
                Item {
                    id: beforeSwatch
                    width: (compareRow.width - compareRow.spacing) / 2
                    height: compareRow.height
                    readonly property bool usable: Colours.normalise(picker.before) !== "" && picker.before !== picker.hex
                    activeFocusOnTab: usable
                    Accessible.role: Accessible.Button
                    //% "Back to the colour before"
                    Accessible.name: qsTrId("settings.color.back") + ": " + picker.before
                    Accessible.onPressAction: if (beforeSwatch.usable) picker.pick(picker.before, "keep")
                    Rectangle {
                        id: beforeFill
                        anchors.fill: parent
                        topLeftRadius: Theme.cornerLarge
                        bottomLeftRadius: Theme.cornerLarge
                        topRightRadius: Theme.cornerExtraSmall
                        bottomRightRadius: Theme.cornerExtraSmall
                        color: Colours.normalise(picker.before) !== "" ? picker.before : picker.hex
                        antialiasing: true
                    }
                    StateLayer {
                        topLeftRadius: beforeFill.topLeftRadius
                        bottomLeftRadius: beforeFill.bottomLeftRadius
                        topRightRadius: beforeFill.topRightRadius
                        bottomRightRadius: beforeFill.bottomRightRadius
                        color: Theme.pickerRing
                        hovered: beforeHover.hovered && beforeSwatch.usable
                        pressed: beforeTap.pressed && beforeSwatch.usable
                        pressX: beforeTap.point.pressPosition.x
                        pressY: beforeTap.point.pressPosition.y
                    }
                    FocusRing {
                        targetRadius: Theme.cornerLarge
                        shown: beforeSwatch.activeFocus && Theme.keyboard
                    }
                    HoverHandler {
                        id: beforeHover
                        enabled: beforeSwatch.usable
                        cursorShape: Qt.PointingHandCursor
                    }
                    TapHandler {
                        id: beforeTap
                        enabled: beforeSwatch.usable
                        // Takes the press for itself, like every kit control.
                        gesturePolicy: TapHandler.ReleaseWithinBounds
                        onTapped: picker.pick(picker.before, "keep")
                    }
                    Keys.onPressed: event => {
                        if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                            if (beforeSwatch.usable)
                                picker.pick(picker.before, "keep")
                            event.accepted = true
                        }
                    }
                }
                Rectangle {
                    width: beforeSwatch.width
                    height: compareRow.height
                    topLeftRadius: Theme.cornerExtraSmall
                    bottomLeftRadius: Theme.cornerExtraSmall
                    topRightRadius: Theme.cornerLarge
                    bottomRightRadius: Theme.cornerLarge
                    color: picker.hex
                    antialiasing: true
                }
            }
            M3Text {
                id: beforeLabel
                x: 4
                y: compareRow.height + 4
                role: "labelMedium"
                color: Theme.contentSurfaceVariant
                //% "Before"
                text: qsTrId("settings.color.before")
            }
            M3Text {
                x: beforeSwatch.width + compareRow.spacing + 4
                y: beforeLabel.y
                role: "labelMedium"
                color: Theme.contentSurfaceVariant
                //% "Now"
                text: qsTrId("settings.color.now")
            }
        }

        // The colour's code: typed, pasted, or following the handles.
        Item {
            width: parent.width
            height: codeBox.height + 4 + codeHint.height
            Surface {
                id: codeBox
                width: parent.width
                height: 48
                role: "surfaceContainerHighest"
                radius: Theme.cornerMedium
                border.width: picker.invalid || code.activeFocus ? 2 : 0
                border.color: picker.invalid ? Theme.error : Theme.primary
                // The colour of the code, at the start of the field.
                Rectangle {
                    id: codeDot
                    x: 14
                    anchors.verticalCenter: parent.verticalCenter
                    width: 20
                    height: 20
                    radius: width / 2
                    color: picker.hex
                    border.width: 1
                    border.color: Theme.alpha(Theme.outline, 0.5)
                    antialiasing: true
                }
                TextInput {
                    id: code
                    anchors.left: codeDot.right
                    anchors.leftMargin: 12
                    anchors.right: parent.right
                    anchors.rightMargin: 14
                    anchors.verticalCenter: parent.verticalCenter
                    color: Theme.contentSurface
                    selectionColor: Theme.alpha(Theme.primary, 0.4)
                    selectedTextColor: Theme.contentSurface
                    font.family: Theme.flex
                    font.pixelSize: Theme.typeScale.bodyLarge[0]
                    font.letterSpacing: Theme.typeScale.labelLarge[2]
                    font.variableAxes: ({ "wght": Theme.typeScale.titleMedium[3], "opsz": Theme.typeScale.bodyLarge[0] })
                    // "#rrggbb" and a space or two of a paste.
                    maximumLength: 9
                    clip: true
                    selectByMouse: true
                    activeFocusOnTab: true
                    inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhPreferLowercase
                    Accessible.role: Accessible.EditableText
                    //% "Colour code"
                    Accessible.name: qsTrId("settings.color.code")
                    Accessible.description: codeHint.text
                    // A whole six-digit code is worn as it is typed (a three-digit one may be on
                    // its way to six, so it waits for Enter).
                    onTextEdited: {
                        picker.invalid = false
                        if (text.replace("#", "").trim().length === 6)
                            picker.readCode("step")
                    }
                    onAccepted: {
                        Theme.keyboard = true
                        if (picker.readCode("keep"))
                            text = picker.hex
                    }
                    onActiveFocusChanged: {
                        if (activeFocus)
                            selectAll()
                        else if (picker.readCode("keep") || text.trim() === "")
                            text = picker.hex
                    }
                    Keys.onTabPressed: event => { Theme.keyboard = true; event.accepted = false }
                }
                HoverHandler {
                    cursorShape: Qt.IBeamCursor
                }
                TapHandler {
                    onTapped: code.forceActiveFocus(Qt.MouseFocusReason)
                }
            }
            M3Text {
                id: codeHint
                x: 4
                y: codeBox.height + 4
                width: parent.width - 8
                role: "bodySmall"
                elide: Text.ElideRight
                color: picker.invalid ? Theme.error : Theme.contentSurfaceVariant
                text: picker.invalid
                      //% "I can't read this colour. Try one like #ff8800"
                      ? qsTrId("settings.color.code.invalid")
                      //% "A code like #ff8800 or #f80"
                      : qsTrId("settings.color.code.hint")
            }
        }

        // The hand-picked seeds, as before, small: one click still picks a calm colour.
        SeedSwatches {
            id: quick
            size: 32
            width: Math.min(parent.width, 6 * size + 5 * spacing)
            seeds: picker.seeds
            selected: picker.hex
            onPicked: value => picker.pick(value, "keep")
        }
    }
}
