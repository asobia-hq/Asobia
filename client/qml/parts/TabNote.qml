pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// A calm word in a tab of the game page when there is nothing to show yet, or it could not be
// had: the tab's icon on a soft Material shape, one line, a sentence under it, and an
// optional button (Try again). Smaller than the kit's EmptyState: it stands in a tab under
// the game's art, not in the middle of an empty page.
Item {
    id: note

    property string icon: "info"
    property string shape: "cookie9"
    property string title: ""
    property string body: ""
    property string action: ""
    property string actionIcon: ""
    readonly property alias button: actionButton
    signal actionTriggered()

    implicitHeight: Math.max(mark.height, texts.height) + 8
    Accessible.role: Accessible.StaticText
    Accessible.name: body !== "" ? title + ". " + body : title

    Item {
        id: mark
        y: 4
        width: 56
        height: 56
        MorphShape {
            anchors.fill: parent
            from: note.shape
            to: note.shape
            color: Theme.secondaryContainer
        }
        Icon {
            anchors.centerIn: parent
            name: note.icon
            filled: true
            color: Theme.contentSecondaryContainer
        }
    }
    Column {
        id: texts
        x: mark.width + 20
        y: 4
        width: Math.max(0, note.width - x)
        spacing: 4
        // The title is a heading, not running text: it may run past the sentence's reading
        // width, up to the tab's own width, to stay one line (it left a lone last word on a
        // line of its own, "yet", the design review 06.12.2026). Longer still, it wraps.
        M3Text {
            readonly property real room: Math.max(parent.width, (note.parent ? note.parent.width : note.width) - note.x - texts.x)
            width: implicitWidth <= room ? implicitWidth : parent.width
            role: "titleLarge"
            text: note.title
            wrapMode: Text.Wrap
            Accessible.ignored: true
        }
        M3Text {
            width: parent.width
            visible: note.body !== ""
            role: "bodyMedium"
            color: Theme.contentSurfaceVariant
            text: note.body
            wrapMode: Text.Wrap
            Accessible.ignored: true
        }
        Item {
            width: 1
            height: 8
            visible: actionButton.visible
        }
        Button {
            id: actionButton
            visible: note.action !== ""
            variant: "tonal"
            icon: note.actionIcon
            label: note.action
            Accessible.name: label
            onClicked: note.actionTriggered()
        }
    }
}
