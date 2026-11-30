pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The context menu of a library card (parts/GameCard.qml opens it: a right click, the
// Menu key or Shift+F10). The items hide the game from the library or bring it back,
// say the game has no saves or that it may have them again, and remove a game the user
// added by hand (the daemon's games file loses it; its save copies stay) - the removal
// asks first, in the kit's dialog. The three go to the daemon (protocol 1.6, feature
// `game_actions`); a daemon without them serves no menu at all.
//
// The items carry no icons: the bundled font subset has no glyphs for them, and the
// labels say everything (the removal's danger says its colour).
Menu {
    id: menu

    required property var shell
    required property var backend
    // The game the menu is about: { gameId, name, provider, protection, hidden }.
    property var game: null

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
                    ? { label: qsTrId("game.unhide") }
                    //% "Hide from library"
                    : { label: qsTrId("game.hide") })
        items.push(menu.game.protection === "off"
                    //% "This game has saves"
                    ? { label: qsTrId("game.has_saves") }
                    //% "This game has no saves"
                    : { label: qsTrId("game.no_saves") })
        // Only a game added by hand can be removed: a store's game comes from the store.
        if (menu.game.provider === "manual")
            items.push({
                //% "Remove from library"
                label: qsTrId("game.remove"),
                danger: true
            })
        return items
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
            protection: card.protection,
            hidden: card.hidden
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
