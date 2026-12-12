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
// all. A game Asobia downloaded itself (protocol 1.15, `installedBy`) also gets "Check
// files" and "Delete from disk"; the deletion asks first and says what happens to the saves
// (a copy first; what can be copied when some can't; none when nobody knows where they are
// or the game keeps none; and, after a copy that did not work, none if the user says so),
// that the files go for good, and its button is the kit's "danger" one. While Asobia works
// on the game (a job on its way) both stay in the menu, off, with the reason under them
// (kit Menu's `note`): the keyboard still reaches them and a screen reader reads why.
// The game page opens the same menu from its more_vert button (showForPage).
Menu {
    id: menu

    required property var shell
    required property var backend
    // The game the menu is about: { gameId, name, provider, providerName, protection,
    // hidden, cover, installed, installedBy }.
    property var game: null
    // The id of the game whose menu is open, "" when it is closed (its card stays lit).
    readonly property string openId: open && game ? game.gameId : ""

    readonly property bool canActions: backend.canGameActions
    // The question before the removal (the smoke test presses its buttons too).
    readonly property alias confirmDialog: confirm
    readonly property alias confirmCancel: confirmCancel
    readonly property alias confirmRemove: confirmRemove
    // The question before "Delete from disk".
    readonly property alias uninstallDialog: uninstallConfirm
    readonly property alias uninstallCancel: uninstallCancel
    readonly property alias uninstallDelete: uninstallDelete
    // Asobia downloaded the game itself and it is on the disk: it may check or delete it.
    readonly property bool ours: game !== null && game.installed === true && (game.installedBy || "") !== ""
    // Asobia works on the game now (protocol 1.15): checking or deleting it waits.
    readonly property bool busy: game !== null && shell.jobOf(game.gameId) !== null
    //% "Wait until I'm done with this game first"
    readonly property string busyNote: qsTrId("game.menu.wait_for_job")
    // What each item does, in the order shown (`items`).
    readonly property var actions: {
        const list = ["hide", "no_saves"]
        if (menu.ours)
            list.push("repair", "uninstall")
        if (menu.game && menu.game.provider === "manual")
            list.push("remove")
        return list
    }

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
        // A game Asobia downloaded itself: its files can be checked, or deleted (below the
        // divider, with the removal).
        if (menu.ours) {
            items.push({
                //% "Check files"
                label: qsTrId("game.menu.check_files"),
                icon: "check",
                enabled: !menu.busy,
                note: menu.busy ? menu.busyNote : ""
            })
            items.push({
                //% "Delete from disk"
                label: qsTrId("game.menu.uninstall"),
                icon: "delete",
                danger: true,
                group: "remove",
                enabled: !menu.busy,
                note: menu.busy ? menu.busyNote : ""
            })
        }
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
            installed: card.installed,
            installedBy: menu.shell.installedBy(card.gameId)
        }
        // The focus goes back to the card (what had it when the menu opened).
        menu.returnFocus = null
        const at = card.mapToItem(menu, x === undefined ? 0 : x, y === undefined ? 0 : y)
        menu.show(at.x, at.y)
    }

    // Opens the menu for the game page's game (`g`, the page's game object), under `item` (its
    // more_vert button) at `x`, `y` in the item's coordinates. The library's last load says
    // whether the game is hidden and how its saves are kept (the page's object may be older).
    function showForPage(g, item, x, y) {
        if (!g || !item || !menu.canActions)
            return
        const hidden = menu.backend.hiddenOf(g.gameId)
        const protection = menu.backend.protectionOf(g.gameId)
        menu.game = {
            gameId: g.gameId,
            name: g.name,
            provider: g.provider,
            providerName: g.providerName,
            protection: protection !== "" ? protection : g.protection,
            hidden: hidden === 1,
            cover: g.cover,
            installed: menu.shell.installedNow(g),
            installedBy: menu.shell.installedBy(g.gameId)
        }
        menu.returnFocus = item
        const at = item.mapToItem(menu, x, y)
        menu.show(at.x, at.y)
    }

    onTriggered: index => {
        if (!menu.game)
            return
        switch (menu.actions[index]) {
        case "hide":
            backend.setHidden(menu.game.gameId, !menu.game.hidden)
            break
        case "no_saves":
            backend.setNoSaves(menu.game.gameId, menu.game.protection !== "off")
            break
        case "repair":
            menu.shell.repair(menu.game)
            break
        case "uninstall":
            uninstallConfirm.open = true
            break
        case "remove":
            confirm.open = true
            break
        }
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
            height: confirmRemove.implicitHeight
            Row {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                spacing: Theme.space100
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
    // The question before "Delete from disk" (Asobia's own downloads, protocol 1.15). It says
    // what happens to the saves, and sends the daemon the copy that matches what it said:
    //   a copy first                                  -> required
    //   some saves can't be copied (partial, needs_confirm): what can be -> allow_incomplete
    //   nobody knows where they are (unknown_paths)   -> skip
    //   the game keeps none (off, online)             -> skip
    //   the last try could not copy them              -> skip, the button says "without a copy"
    ModalDialog {
        id: uninstallConfirm
        parent: menu.parent
        anchors.fill: parent
        returnFocus: menu.returnFocus
        readonly property string protection: menu.game ? menu.game.protection : ""
        readonly property string mode: {
            if (!menu.game)
                return "copy"
            if (menu.shell.uninstallNoCopy[menu.game.gameId] === true)
                return "no_copy"
            switch (protection) {
            case "unknown_paths": return "unknown"
            case "off":
            case "online": return "none"
            case "partial":
            case "needs_confirm": return "partial"
            }
            return "copy"
        }
        readonly property string policy: mode === "copy" ? "required"
                                         : mode === "partial" ? "allow_incomplete" : "skip"
        //% "Delete “%1” from the disk?"
        title: menu.game ? qsTrId("game.uninstall_confirm.title").arg(menu.game.name) : ""
        // The game's size on the disk, in bytes; 0 while the daemon does not tell it (the
        // install UI's plan 6: `installs.plan`).
        readonly property real size: menu.game && menu.game.size > 0 ? menu.game.size : 0
        readonly property alias forGoodText: forGood
        M3Text {
            width: parent ? parent.width : 0
            role: "bodyLarge"
            wrapMode: Text.Wrap
            text: {
                switch (uninstallConfirm.mode) {
                //% "I don't know where this game keeps its saves, so I won't make a copy. Its files will be gone for good."
                case "unknown": return qsTrId("game.uninstall_confirm.body_unknown")
                //% "This game keeps no saves, so I'll just delete its files."
                case "none": return qsTrId("game.uninstall_confirm.body_off")
                //% "I can't copy some of its saves. I'll copy the ones I can, then delete the game's files. The copy stays in Asobia."
                case "partial": return qsTrId("game.uninstall_confirm.body_partial")
                //% "Last time I couldn't copy its saves. If you delete it now, I won't make a copy: saves kept in the game's folder will be gone for good."
                case "no_copy": return qsTrId("game.uninstall_confirm.body_no_copy")
                }
                //% "First I'll make a copy of its saves, then delete the game's files. The copy stays in Asobia."
                return qsTrId("game.uninstall_confirm.body")
            }
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        Item {
            width: 1
            height: Theme.space150
        }
        // What the deletion frees and that it is for good: the files do not go to the bin.
        M3Text {
            id: forGood
            width: parent ? parent.width : 0
            role: "bodyLarge"
            wrapMode: Text.Wrap
            text: uninstallConfirm.size > 0
                  //% "This frees %1. I'll delete the files for good, not to the bin."
                  ? qsTrId("game.uninstall_confirm.frees").arg(Format.bytes(uninstallConfirm.size))
                  //% "I'll delete the files for good, not to the bin."
                  : qsTrId("game.uninstall_confirm.for_good")
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        footer: Item {
            width: parent ? parent.width : 0
            height: uninstallDelete.implicitHeight
            Row {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                spacing: Theme.space100
                Button {
                    id: uninstallCancel
                    variant: "text"
                    //% "Cancel"
                    label: qsTrId("game.uninstall_confirm.cancel")
                    onClicked: uninstallConfirm.open = false
                }
                Button {
                    id: uninstallDelete
                    variant: "danger"
                    label: uninstallConfirm.mode === "no_copy"
                           //% "Delete without a copy"
                           ? qsTrId("game.uninstall_confirm.delete_no_copy")
                           //% "Delete"
                           : qsTrId("game.uninstall_confirm.delete")
                    onClicked: {
                        uninstallConfirm.open = false
                        if (menu.game)
                            menu.shell.uninstall(menu.game, uninstallConfirm.policy)
                    }
                }
            }
        }
        onDismissed: open = false
    }
}
