import QtQuick

// A card to choose one of several by (M3 selectable card, a radio button for screen readers):
// the drives in the Download dialog. Any number of them stand together, in a row or a column
// (the owner decides: one or two side by side, three and more one under another); every
// sibling ChoiceCard of the same parent is one group.
//
// - At rest `surfaceContainerLow` with an `outlineVariant` hairline; chosen, `secondaryContainer`
//   with a check in its top trailing corner. Colours move on effects springs.
// - `title` (the drive), `supporting` (free room), anything else in the body (the default
//   property: a drive's bar), `note` under it.
// - `available: false` (a drive without room): it greys out but still takes the focus and
//   says why (`note` in `error`, also its accessible description); it cannot be chosen.
// - Keyboard: the group is one Tab stop (a radio group): Tab comes to the chosen card (the
//   first one while none is chosen, or the one the arrows left the focus on) and goes on past
//   the group. The arrows move the focus to the previous or next card of the group (wrapping),
//   Space or Enter chooses the focused one. The owner sets `selected` in `chosen`. Enter on
//   the card already chosen emits `confirmed` (the owner's main action).
// - Cards side by side do not even out their heights: the owner gives them the tallest one's.
Item {
    id: card

    property bool selected: false
    property bool available: true
    property string title: ""
    property string supporting: ""
    // Why it cannot be chosen (or any short note), under the body.
    property string note: ""
    property string icon: ""
    default property alias content: body.data
    readonly property bool hovered: hover.hovered
    readonly property bool pressed: tap.pressed && available
    readonly property alias bodyItem: body
    signal chosen()
    // Enter on the chosen card: the owner's main action (the Download dialog's Download).
    signal confirmed()

    readonly property real pad: Theme.space200
    // An unavailable card greys its words and body out; its note (the reason) stays clear.
    readonly property real dim: available ? 1 : Theme.disabledOpacity
    implicitWidth: Theme.paneFixedExpanded
    implicitHeight: Math.max(Theme.driveCardMinHeight, column.implicitHeight + 2 * pad)
    height: implicitHeight
    // One Tab stop for the group: the card that has the focus, or else the chosen one, or
    // else the first.
    readonly property bool tabStop: {
        const cards = group()
        if (cards.some(c => c.activeFocus))
            return activeFocus
        const chosen = cards.filter(c => c.selected)
        return chosen.length > 0 ? chosen[0] === card : cards[0] === card
    }
    activeFocusOnTab: tabStop
    // Not on screen: colours and the check land at once, without a frame.
    readonly property bool hidden: !visible || !Window.window || !Window.window.visible
                                   || Window.window.visibility === Window.Minimized
    Accessible.role: Accessible.RadioButton
    Accessible.name: supporting !== "" ? title + ", " + supporting : title
    Accessible.description: note
    Accessible.checkable: true
    Accessible.checked: selected
    Accessible.focusable: true
    Accessible.focused: activeFocus
    Accessible.onPressAction: card.choose()
    Accessible.onToggleAction: card.choose()

    function choose() {
        if (available)
            chosen()
    }
    // The cards of this group: the parent's ChoiceCard children, in their order.
    function group() {
        const all = parent ? parent.children : []
        const cards = []
        for (let i = 0; i < all.length; i++)
            if (all[i].chosen !== undefined && all[i].available !== undefined && all[i].visible)
                cards.push(all[i])
        return cards
    }
    function moveFocus(forward) {
        const cards = group()
        const at = cards.indexOf(card)
        if (cards.length < 2 || at < 0)
            return
        Theme.keyboard = true
        const next = cards[(at + (forward ? 1 : -1) + cards.length) % cards.length]
        next.forceActiveFocus(forward ? Qt.TabFocusReason : Qt.BacktabFocusReason)
    }

    Keys.onPressed: event => {
        // Enter on the chosen card confirms the whole choice (the dialog's main action).
        if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && card.selected) {
            card.confirmed()
            event.accepted = true
        } else if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
            card.choose()
            event.accepted = true
        } else if (event.key === Qt.Key_Right || event.key === Qt.Key_Down) {
            card.moveFocus(true)
            event.accepted = true
        } else if (event.key === Qt.Key_Left || event.key === Qt.Key_Up) {
            card.moveFocus(false)
            event.accepted = true
        }
    }

    ColourSpring {
        id: container
        key: card.selected ? "selected" : "rest"
        still: card.hidden
        colourOf: k => k === "selected" ? Theme.secondaryContainer : Theme.surfaceContainerLow
    }
    ColourSpring {
        id: content
        key: card.selected ? "selected" : "rest"
        still: card.hidden
        colourOf: k => k === "selected" ? Theme.contentSecondaryContainer : Theme.contentSurface
    }
    readonly property color containerColour: container.value
    readonly property color contentColour: content.value

    Surface {
        id: surface
        anchors.fill: parent
        role: card.selected ? "secondaryContainer" : "surfaceContainerLow"
        color: card.containerColour
        radius: Theme.cornerMedium
        border.width: 1
        border.color: card.selected ? "transparent" : Theme.outlineVariant
    }
    StateLayer {
        radius: Theme.cornerMedium
        color: card.contentColour
        hovered: hover.hovered && card.available
        pressed: card.pressed
        focused: card.activeFocus && Theme.keyboard
        pressX: tap.point.pressPosition.x
        pressY: tap.point.pressPosition.y
    }
    Column {
        id: column
        x: card.pad
        y: card.pad
        width: card.width - 2 * card.pad
        spacing: Theme.space100
        Item {
            width: parent.width
            opacity: card.dim
            height: Math.max(titleText.height, Theme.iconMedium)
            Icon {
                id: leadIcon
                visible: card.icon !== ""
                anchors.verticalCenter: parent.verticalCenter
                name: card.icon
                color: card.contentColour
            }
            M3Text {
                id: titleText
                x: leadIcon.visible ? leadIcon.width + Theme.space100 : 0
                width: parent.width - x - check.width - Theme.space100
                anchors.verticalCenter: parent.verticalCenter
                role: "titleMedium"
                text: card.title
                color: card.contentColour
                elide: Text.ElideMiddle
            }
            // The chosen card's check: grows in on a spatial spring.
            Item {
                id: check
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                width: Theme.iconMedium
                height: Theme.iconMedium
                Rectangle {
                    anchors.fill: parent
                    radius: width / 2
                    color: Theme.primary
                    scale: Math.max(0, mark.value)
                    visible: mark.value > 0.01
                    Icon {
                        anchors.centerIn: parent
                        name: "check"
                        size: Theme.iconExtraSmall
                        color: Theme.contentPrimary
                    }
                }
                Spring {
                    id: mark
                    motion: "spatialFast"
                    epsilon: 0.003
                    target: card.selected ? 1 : 0
                    onTargetChanged: if (Theme.reducedMotion || card.hidden) snap()
                }
            }
        }
        Item {
            id: body
            width: parent.width
            opacity: card.dim
            height: childrenRect.height
            visible: children.length > 0
        }
        M3Text {
            width: parent.width
            visible: text !== ""
            role: "bodyMedium"
            text: card.supporting
            opacity: card.dim
            color: card.selected ? card.contentColour : Theme.contentSurfaceVariant
            wrapMode: Text.Wrap
        }
        M3Text {
            width: parent.width
            visible: text !== ""
            role: "bodyMedium"
            text: card.note
            color: card.available ? Theme.contentSurfaceVariant : Theme.error
            wrapMode: Text.Wrap
        }
    }
    FocusRing {
        targetRadius: Theme.cornerMedium
        shown: card.activeFocus && Theme.keyboard
    }
    HoverHandler {
        id: hover
        cursorShape: card.available ? Qt.PointingHandCursor : Qt.ArrowCursor
    }
    TapHandler {
        id: tap
        gesturePolicy: TapHandler.ReleaseWithinBounds
        onTapped: {
            card.forceActiveFocus(Qt.MouseFocusReason)
            card.choose()
        }
    }
}
