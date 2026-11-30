import QtQuick

// M3 search bar: a full-round 56 px container in surface-container-high with a leading search
// icon. Focus widens it on a spatial spring and lifts its tone; typing shows a clear button.
Item {
    id: bar

    property alias query: input.text
    // Texts come from the app (the kit knows no words of its own).
    property string placeholder: ""
    property string clearTip: ""
    // The key hint at the right end: the shortcut that focuses the search, and the key that
    // leaves it (both from the app, which knows the platform's spelling).
    property string shortcutHint: ""
    property string leaveHint: ""
    property real restWidth: 520
    property real focusWidth: 680
    readonly property bool searching: input.activeFocus

    function focusSearch() {
        input.forceActiveFocus()
        input.selectAll()
    }
    function typeIntoSearch(text) {
        input.forceActiveFocus()
        input.insert(input.cursorPosition, text)
    }
    function clearSearch() {
        input.text = ""
        input.focus = false
    }

    signal leaveDown()

    height: 56
    width: grow.value

    Spring {
        id: grow
        motion: "spatialDefault"
        epsilon: 0.5
        target: input.activeFocus || input.text !== "" ? bar.focusWidth : bar.restWidth
    }
    Spring {
        id: lift
        motion: "effectsDefault"
        target: input.activeFocus ? 1 : 0
    }

    Surface {
        id: field
        anchors.fill: parent
        role: "surfaceContainerHigh"
        radius: height / 2
        color: Theme.over(Theme.surfaceContainerHigh, Theme.surfaceContainerHighest, lift.value)
    }
    StateLayer {
        radius: height / 2
        hovered: hover.hovered && !input.activeFocus
    }
    HoverHandler {
        id: hover
        cursorShape: Qt.IBeamCursor
    }
    TapHandler {
        onTapped: input.forceActiveFocus()
    }

    Icon {
        id: glyph
        x: 16
        anchors.verticalCenter: parent.verticalCenter
        name: "search"
        color: Theme.contentSurface
    }
    TextInput {
        id: input
        anchors.left: glyph.right
        anchors.leftMargin: 16
        anchors.right: trailing.left
        anchors.rightMargin: 12
        anchors.verticalCenter: parent.verticalCenter
        color: Theme.contentSurface
        selectionColor: Theme.alpha(Theme.primary, 0.4)
        selectedTextColor: Theme.contentSurface
        font.family: Theme.flex
        font.pixelSize: Theme.typeScale.bodyLarge[0]
        font.letterSpacing: Theme.typeScale.bodyLarge[2]
        font.variableAxes: ({ "wght": Theme.typeScale.bodyLarge[3], "opsz": Theme.typeScale.bodyLarge[0] })
        clip: true
        selectByMouse: true
        activeFocusOnTab: true
        Accessible.role: Accessible.EditableText
        Accessible.name: bar.placeholder
        Accessible.searchEdit: true
        // Esc clears what is typed; an empty search passes the key on, so a dialog the search
        // is in can close on it. On a page the window's own Esc shortcut takes the key before
        // this handler could ever run.
        Keys.onEscapePressed: event => {
            if (input.text !== "")
                bar.clearSearch()
            else
                event.accepted = false
        }
        Keys.onDownPressed: { Theme.keyboard = true; bar.leaveDown() }
        Keys.onTabPressed: event => { Theme.keyboard = true; event.accepted = false }
    }
    M3Text {
        anchors.left: input.left
        anchors.verticalCenter: parent.verticalCenter
        visible: input.text === ""
        role: "bodyLarge"
        text: bar.placeholder
        color: Theme.contentSurfaceVariant
    }
    Item {
        id: trailing
        anchors.right: parent.right
        anchors.rightMargin: input.text !== "" ? 4 : 20
        anchors.verticalCenter: parent.verticalCenter
        width: input.text !== "" ? 48 : hint.implicitWidth
        height: 48
        M3Text {
            id: hint
            anchors.centerIn: parent
            visible: input.text === ""
            role: "labelMedium"
            text: input.activeFocus ? bar.leaveHint : bar.shortcutHint
            color: Theme.contentSurfaceVariant
        }
        IconButton {
            anchors.centerIn: parent
            visible: input.text !== ""
            icon: "close"
            tip: bar.clearTip
            activeFocusOnTab: false
            onClicked: bar.clearSearch()
        }
    }
    FocusRing {
        targetRadius: bar.height / 2
        shown: input.activeFocus && Theme.keyboard
    }
}
