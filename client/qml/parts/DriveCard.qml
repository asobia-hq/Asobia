import QtQuick
import Asobia.Kit
import Asobia.App

// One drive of the Download dialog (parts/InstallDialog.qml): the kit's ChoiceCard with the
// drive's letter and name, a bar of three parts and how much room it has.
//
//   taken (outline) | this game (tertiary) | free (outlineVariant)
//
// - `need` is what the game takes on the disk (0 when not known: the game's part is left out
//   and the card says only what is free).
// - A drive without room is still listed: it cannot be chosen, and says how much more it
//   needs in `error` (also its accessible description, ChoiceCard).
// - The game's part glides to its place on an effects spring when the card is chosen or the
//   numbers change; with less motion or hidden it is there at once.
ChoiceCard {
    id: drive

    // { id, name, free, total } as the plan gives it (bytes).
    required property var disk
    property real need: 0

    readonly property real total: Math.max(1, disk.total || 0)
    readonly property real free: Math.max(0, disk.free || 0)
    readonly property bool fits: free >= need
    readonly property real takenPart: Math.max(0, Math.min(1, (total - free) / total))
    readonly property real gamePart: fits ? Math.max(0, Math.min(1 - takenPart, need / total)) : 0

    title: disk.name !== "" ? disk.id + ": " + disk.name : disk.id + ":"
    available: fits
    supporting: !fits ? ""
                : need > 0 ? qsTrId("install.drive_room").arg(Format.bytes(free)).arg(Format.bytes(free - need))
                //% "%1 free"
                : qsTrId("install.drive_free").arg(Format.bytes(free))
    note: fits ? "" : qsTrId("install.drive_short").arg(Format.bytes(need - free))

    Spring {
        id: gameGlide
        motion: "effectsDefault"
        target: drive.gamePart
        onTargetChanged: if (Theme.reducedMotion || drive.hidden) snap()
        Component.onCompleted: snap()
    }

    Item {
        id: bar
        width: parent ? parent.width : 0
        height: Theme.downloadBarHeight
        Accessible.ignored: true
        // Free: the track, under everything.
        Rectangle {
            width: parent.width
            height: parent.height
            radius: height / 2
            color: Theme.outlineVariant
        }
        Rectangle {
            id: taken
            width: Math.max(height, parent.width * drive.takenPart)
            height: parent.height
            radius: height / 2
            color: Theme.outline
        }
        // This game: never thinner than Theme.space150, so a small game on a big drive still
        // shows (the design review, 12.12.2026: 6 px read as nothing).
        Rectangle {
            x: taken.width + Theme.progressGap
            width: gameGlide.value > 0.0005 ? Math.max(Theme.space150, parent.width * gameGlide.value - Theme.progressGap) : 0
            visible: width > 0.5
            height: parent.height
            radius: height / 2
            color: Theme.tertiary
        }
    }
}
