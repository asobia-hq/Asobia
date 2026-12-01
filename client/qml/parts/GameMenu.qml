pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Effects
import Asobia.Kit
import Asobia.App

// The context menu of a library card (parts/GameCard.qml opens it: a right click, the
// Menu key or Shift+F10). It starts with the game it is about (its small cover, its title
// and where it comes from), and the card stays lit while it is open. The items hide the
// game from the library or bring it back, say the game has no saves or that it may have
// them again, and remove a game the user added by hand (the daemon's games file loses it;
// its save copies stay) - the removal asks first, in the kit's dialog. The three go to the
// daemon (protocol 1.6, feature `game_actions`); a daemon without them serves no menu at
// all.
Menu {
    id: menu

    required property var shell
    required property var backend
    // The game the menu is about: { gameId, name, provider, providerName, protection,
    // hidden, cover, hue, icon }.
    property var game: null
    // The id of the game whose menu is open, "" when it is closed (its card stays lit).
    readonly property string openId: open && game ? game.gameId : ""

    readonly property bool canActions: backend.canGameActions
    readonly property int hideIndex: 0
    readonly property int noSavesIndex: 1
    readonly property int removeIndex: 2
    // The question before the removal (the smoke test presses its buttons too).
    readonly property alias confirmDialog: confirm
    readonly property alias confirmCancel: confirmCancel
    readonly property alias confirmRemove: confirmRemove

    //% "Game menu"
    name: qsTrId("game.menu")
    items: {
        if (!menu.game || !menu.canActions)
            return []
        const items = []
        items.push(menu.game.hidden
                    //% "Return to library"
                    ? { label: qsTrId("game.unhide"), icon: "visibility" }
                    //% "Hide from library"
                    : { label: qsTrId("game.hide"), icon: "visibility_off" })
        // Said as what the item does, not as a fact about the game: "This game has no saves"
        // left the author wondering what pressing it would do (01.12.2026). The launch
        // question keeps the fact (parts/LaunchSheet.qml), where it answers "where are they?".
        items.push(menu.game.protection === "off"
                    //% "Copy saves again"
                    ? { label: qsTrId("game.menu.copy_saves"), icon: "save" }
                    //% "Don't copy saves"
                    : { label: qsTrId("game.menu.skip_saves"), icon: "save_off" })
        // Only a game added by hand can be removed: a store's game comes from the store.
        // It stands apart, below a divider.
        if (menu.game.provider === "manual")
            items.push({
                //% "Remove from library"
                label: qsTrId("game.remove"),
                icon: "delete",
                danger: true,
                group: "remove"
            })
        return items
    }

    // What the menu is about: the game's small cover (or its generated one), its title on
    // one line and where it comes from. A long title elides, and runs like the card's
    // ticker while the pointer is on it.
    header: Component {
        Item {
            id: head
            // The cover lines up with the items' icons below it.
            readonly property real padX: 12
            readonly property real padY: 10
            readonly property real coverW: 40
            readonly property real coverH: 60
            readonly property real gap: 14
            readonly property string source: menu.game
                                             ? Format.provider(menu.game.provider, menu.game.providerName) : ""
            implicitWidth: padX + coverW + gap + Math.max(title.textWidth, from.implicitWidth) + padX
            implicitHeight: coverH + 2 * padY
            Accessible.role: Accessible.StaticText
            Accessible.name: menu.game ? menu.game.name + ", " + head.source : ""

            HoverHandler {
                id: headHover
            }
            Item {
                id: thumb
                x: head.padX
                y: head.padY
                width: head.coverW
                height: head.coverH
                RectangularShadow {
                    anchors.fill: parent
                    radius: Theme.cornerSmall
                    offset.y: 1
                    blur: 4
                    color: Theme.alpha(Theme.shadow, 0.3)
                }
                Surface {
                    anchors.fill: parent
                    role: "surfaceContainerHighest"
                    radius: Theme.cornerSmall
                }
                RoundedImage {
                    anchors.fill: parent
                    visible: menu.game !== null && menu.game.cover !== ""
                    source: menu.game ? menu.game.cover : ""
                    radius: Theme.cornerSmall
                    decodeWidth: Math.round(head.coverW * 2)
                }
                // A game without art: its generated cover, laid out at the card's size and
                // scaled down (as the game page does), so it is the same picture.
                FallbackCover {
                    readonly property real fit: head.coverW / width
                    visible: menu.game !== null && menu.game.cover === ""
                    width: 220
                    height: 330
                    scale: fit
                    transformOrigin: Item.TopLeft
                    name: menu.game ? menu.game.name : ""
                    hue: menu.game ? menu.game.hue : 0.6
                    icon: menu.game ? menu.game.icon : ""
                    radius: Theme.cornerSmall / fit
                    Accessible.ignored: true
                }
            }
            Column {
                x: thumb.x + thumb.width + head.gap
                width: head.width - x - head.padX
                anchors.verticalCenter: parent.verticalCenter
                spacing: 2
                Marquee {
                    id: title
                    width: parent.width
                    role: "titleMedium"
                    active: headHover.hovered
                    text: menu.game ? menu.game.name : ""
                    color: Theme.contentSurface
                }
                M3Text {
                    id: from
                    width: parent.width
                    role: "bodyMedium"
                    text: head.source
                    elide: Text.ElideRight
                    color: Theme.contentSurfaceVariant
                }
            }
        }
    }

    // Opens the menu for `card`, at the pointer (`x`, `y` in the card's coordinates) or,
    // by the keyboard, at the card's own corner.
    function showFor(card, x, y) {
        if (!card || !menu.canActions)
            return
        menu.game = {
            gameId: card.gameId,
            name: card.name,
            provider: card.provider,
            providerName: card.providerName,
            protection: card.protection,
            hidden: card.hidden,
            cover: card.cover,
            hue: card.hue,
            icon: card.icon
        }
        const at = card.mapToItem(menu, x === undefined ? 0 : x, y === undefined ? 0 : y)
        menu.show(at.x, at.y)
    }

    onTriggered: index => {
        if (!menu.game)
            return
        if (index === menu.hideIndex)
            backend.setHidden(menu.game.gameId, !menu.game.hidden)
        else if (index === menu.noSavesIndex)
            backend.setNoSaves(menu.game.gameId, menu.game.protection !== "off")
        else if (index === menu.removeIndex)
            confirm.open = true
    }

    // A failed action says why in words (the snackbar); the menu may be closed by then.
    Connections {
        target: menu.backend
        function onGameActionFinished(id, action, errorKind) {
            if (errorKind !== "")
                menu.shell.notify(Format.errorKind(errorKind), "info")
        }
    }

    // The question before the removal, in the kit's dialog. It lives in the menu's parent,
    // not in the menu: the menu closes as the question opens, and a closed menu draws
    // nothing - its children too.
    ModalDialog {
        id: confirm
        parent: menu.parent
        anchors.fill: parent
        returnFocus: menu.returnFocus
        //% "Remove “%1” from the library?"
        title: menu.game ? qsTrId("game.remove_confirm.title").arg(menu.game.name) : ""
        M3Text {
            width: parent ? parent.width : 0
            role: "bodyLarge"
            wrapMode: Text.Wrap
            //% "I'll take the game out of the library. Its save copies stay, and you can add the game again."
            text: qsTrId("game.remove_confirm.body")
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        footer: Item {
            width: parent ? parent.width : 0
            height: 40
            Row {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                spacing: 8
                Button {
                    id: confirmCancel
                    variant: "text"
                    //% "Cancel"
                    label: qsTrId("game.remove_confirm.cancel")
                    onClicked: confirm.open = false
                }
                Button {
                    id: confirmRemove
                    variant: "filled"
                    //% "Remove"
                    label: qsTrId("game.remove_confirm.remove")
                    onClicked: {
                        confirm.open = false
                        if (menu.game)
                            backend.removeGame(menu.game.gameId)
                    }
                }
            }
        }
        onDismissed: open = false
    }
}
