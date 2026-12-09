import QtQuick

// A page's top app bar (Material 3 "bars"): a strip across the top of the pane with a back
// button, a title and one or two actions, the window's own buttons beside them at the
// trailing end. At rest it has no surface (the page's top shows through, a game's art say);
// once content scrolls under it (`raised`), its surface and title come in, so nothing that
// scrolls ever shows under the back button, the actions or the window's buttons. The page
// decides when that is: it knows where its content starts.
//
// A `flat` bar never takes a surface: the page fades what scrolls under it itself (the game
// page, the author 07.12.2026: a square strip under the pane's round corners looked wrong).
// Its title then comes in alone. `titleContent` puts something of the page's own in the
// title's place (the game's logo on a pill), the title text stays for the screen reader.
//
// The bar takes no pointer itself, so its empty parts still move the window (WindowFrame);
// only the buttons are controls. It keeps the hover from what is under it.
Item {
    id: bar

    // Content has scrolled under the bar: its surface and its title show.
    property bool raised: false
    property string title: ""
    // No surface ever, see above.
    property bool flat: false
    // In the title's place instead of the title in words, when set (`titleContent: Item {}`).
    property alias titleContent: titleSlot.children
    // The back button's tooltip and name; no back button when "".
    property string backTip: ""
    // Room kept free at the trailing end: the window's own buttons stand there.
    property real trailingInset: 0
    // Where the back button stands from the leading edge.
    property real leadingInset: Theme.space250
    // The bar's top corners: the pane's.
    property real radius: Theme.cornerExtraLarge
    // The actions, as a list (`actions: [Button { ... }]`): a row at the trailing end,
    // before the window's buttons.
    property alias actions: actionRow.children
    readonly property real shown: lift.value
    readonly property alias backButton: backButton
    readonly property alias titleItem: titleText
    readonly property alias actionsItem: actionRow
    readonly property alias surfaceItem: surface
    signal back()

    height: Theme.topBarHeight

    // The surface comes in on an effects spring; with less motion at once.
    Spring {
        id: lift
        motion: "effectsDefault"
        epsilon: 0.005
        target: bar.raised ? 1 : 0
        onTargetChanged: if (Theme.reducedMotion) snap()
    }

    HoverHandler {
        blocking: true
        enabled: bar.raised && !bar.flat
    }

    Surface {
        id: surface
        anchors.fill: parent
        // M3: a top app bar takes a container tone once content scrolls under it. Not
        // surfaceContainer itself: that is the window's frame around the pane here, and the
        // bar in it took the pane's round top corners away. One step lower keeps the pane's
        // edge, and still stands off the page.
        role: "surfaceContainerLow"
        topLeftRadius: bar.radius
        topRightRadius: bar.radius
        bottomLeftRadius: 0
        bottomRightRadius: 0
        opacity: bar.flat ? 0 : bar.shown
        visible: opacity > 0.01
    }

    IconButton {
        id: backButton
        x: bar.leadingInset
        anchors.verticalCenter: parent.verticalCenter
        visible: bar.backTip !== ""
        size: 48
        variant: "tonal"
        icon: "arrow_back"
        tip: bar.backTip
        onClicked: bar.back()
    }

    M3Text {
        id: titleText
        x: backButton.visible ? backButton.x + backButton.width + Theme.space200 : bar.leadingInset
        anchors.verticalCenter: parent.verticalCenter
        width: Math.max(0, actionRow.x - Theme.space200 - x)
        role: "titleLarge"
        text: bar.title
        elide: Text.ElideRight
        opacity: bar.shown
        visible: opacity > 0.01 && text !== "" && titleSlot.children.length === 0
        Accessible.role: Accessible.Heading
        Accessible.name: text
    }

    // The page's own title (titleContent), at the title's place, as tall as the bar.
    Item {
        id: titleSlot
        x: titleText.x
        width: titleText.width
        height: parent.height
        opacity: bar.shown
        visible: opacity > 0.01 && children.length > 0
        Accessible.role: Accessible.Heading
        Accessible.name: bar.title
    }

    Row {
        id: actionRow
        x: bar.width - bar.trailingInset - width
        anchors.verticalCenter: parent.verticalCenter
        spacing: Theme.space100
    }
}
