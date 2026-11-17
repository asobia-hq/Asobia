pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Shapes
import QtQuick.Effects
import Asobia.Kit
import Asobia.App

// The game page, opened with an M3 container transform: the hovered card's tonal container
// grows into the whole content pane on a spatial spring (slow token: it is a full-pane move),
// its corners and colour blend into the page's, the cover flies to the poster slot, and the
// page content fades through (it appears once the container is a third of the way, scaled to
// the container's width so it never spills out). Back runs the same spring in reverse into
// wherever the card is now. Interruptible in both directions. (From the prototype's
// DetailView.qml, without the trailer: video is not part of v0.1.)
FocusScope {
    id: detail

    // { gameId, name, cover, hue, playtime, lastPlayed, installed, protection, provider }
    property var game: null
    property bool open: false
    property var shell
    // Where the transform starts / ends, in this item's coordinates.
    property rect cardRect: Qt.rect(width / 2 - 90, height / 2 - 160, 180, 320)
    property rect coverRect: Qt.rect(width / 2 - 90, height / 2 - 160, 180, 270)
    property real cardRadius: Theme.cornerLarge
    property real coverRadius: Theme.cornerLarge
    property real cardCoverDecode: 180

    readonly property real p: grow.value
    readonly property real pc: Math.max(0, Math.min(1, p))
    readonly property bool covering: p > 0.999 && Math.abs(grow.velocity) < 0.05
    readonly property real contentIn: Math.max(0, Math.min(1, (p - 0.32) / 0.5))

    // Page layout (full size)
    readonly property real heroH: Math.round(Math.max(260, height * 0.54))
    readonly property real side: Math.round(Math.max(32, Math.min(64, width * 0.035)))
    readonly property real posterW: Math.round(Math.max(170, Math.min(300, height * 0.30)))
    readonly property real posterH: Math.round(posterW * 1.5)
    readonly property rect posterRect: Qt.rect(side, heroH - Math.round(posterH * 0.58), posterW, posterH)

    signal closed()

    visible: p > 0.001 || open

    Spring {
        id: grow
        motion: "spatialSlow"
        epsilon: 0.001
        target: detail.open ? 1 : 0
        onSettled: if (!detail.open) detail.closed()
    }

    onOpenChanged: if (open) forceActiveFocus()

    function lerp(a, b, t) { return a + (b - a) * t }

    // Swallow pointer input so the grid underneath does not react.
    MouseArea {
        anchors.fill: parent
        enabled: detail.open
        hoverEnabled: true
        acceptedButtons: Qt.AllButtons
        onWheel: wheel => wheel.accepted = true
        onClicked: mouse => {
            if (mouse.button === Qt.BackButton)
                detail.shell.closeDetail()
        }
    }

    // ---- the container
    Surface {
        id: container
        role: "surface"
        x: detail.lerp(detail.cardRect.x, 0, detail.p)
        y: detail.lerp(detail.cardRect.y, 0, detail.p)
        width: Math.max(1, detail.lerp(detail.cardRect.width, detail.width, detail.p))
        height: Math.max(1, detail.lerp(detail.cardRect.height, detail.height, detail.p))
        radius: detail.lerp(detail.cardRadius, Theme.cornerExtraLarge, detail.pc)
        color: Theme.over(Theme.secondaryContainer, Theme.surface, detail.pc)
    }

    // ---- the page, laid out at full size and scaled to the container's width while it grows
    Item {
        id: page
        x: container.x
        y: container.y
        width: detail.width
        height: detail.height
        scale: container.width / Math.max(1, detail.width)
        transformOrigin: Item.TopLeft
        opacity: detail.contentIn
        visible: opacity > 0.001

        // Hero: a tonal gradient in the game's colours (hero art comes with the media cache).
        Item {
            id: hero
            width: page.width
            height: detail.heroH

            Shape {
                anchors.fill: parent
                preferredRendererType: Shape.CurveRenderer
                ShapePath {
                    strokeWidth: -1
                    strokeColor: "transparent"
                    fillGradient: LinearGradient {
                        x1: 0; y1: 0; x2: hero.width; y2: hero.height
                        GradientStop { position: 0; color: Theme.primaryContainer }
                        GradientStop { position: 1; color: Theme.tertiaryContainer }
                    }
                    PathRectangle {
                        width: hero.width
                        height: hero.height
                        topLeftRadius: Theme.cornerExtraLarge
                        topRightRadius: Theme.cornerExtraLarge
                    }
                }
            }
            // Scrim into the page tone: the title and the poster sit on it.
            Rectangle {
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                height: parent.height * 0.62
                gradient: Gradient {
                    GradientStop { position: 0.0; color: Theme.alpha(Theme.surface, 0.0) }
                    GradientStop { position: 0.55; color: Theme.alpha(Theme.surface, 0.55) }
                    GradientStop { position: 1.0; color: Theme.surface }
                }
            }
        }

        IconButton {
            id: back
            x: 20
            y: 20
            size: 48
            variant: "tonal"
            icon: "arrow_back"
            //% "Back to the library"
            tip: qsTrId("game.back")
            onClicked: detail.shell.closeDetail()
        }

        // Title, facts, actions.
        Column {
            id: info
            x: detail.posterRect.x + detail.posterW + 36
            y: detail.heroH - titleText.height + 6
            width: page.width - x - detail.side
            spacing: 18

            M3Text {
                id: titleText
                width: parent.width
                role: "displayLarge"
                sizeOverride: Math.round(Math.max(Theme.gameTitleMinSize, Math.min(Theme.gameTitleMaxSize, page.width * 0.045)))
                weight: Theme.weightGameTitle
                widthAxis: 112
                text: detail.game ? detail.game.name : ""
                color: Theme.contentSurface
                wrapMode: Text.WordWrap
                maximumLineCount: 2
                elide: Text.ElideRight
                lineHeightMode: Text.ProportionalHeight
                lineHeight: 0.98
                verticalAlignment: Text.AlignBottom
                font.letterSpacing: Theme.gameTitleTracking
                renderType: Text.CurveRendering
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }
            Flow {
                width: parent.width
                spacing: 8
                InfoChip {
                    icon: "schedule"
                    label: detail.game && detail.game.playtime > 0
                           //% "%1 played"
                           ? qsTrId("card.played").arg(Format.playtime(detail.game.playtime))
                           //% "Not launched yet"
                           : qsTrId("card.never_launched")
                }
                InfoChip {
                    visible: detail.game ? detail.game.lastPlayed > 0 : false
                    icon: "history"
                    label: detail.game ? Format.lastPlayed(detail.game.lastPlayed) : ""
                }
                InfoChip {
                    icon: "hard_drive"
                    label: detail.game && detail.game.installed
                           //% "Installed"
                           ? qsTrId("card.installed")
                           //% "Not installed"
                           : qsTrId("game.not_installed")
                }
                InfoChip {
                    icon: "backup"
                    label: detail.game ? Format.protection(detail.game.protection) : ""
                }
                InfoChip {
                    icon: "storefront"
                    label: detail.game ? Format.provider(detail.game.provider, detail.game.providerName) : ""
                }
            }
            Row {
                spacing: 16
                topPadding: 6
                ExtendedFab {
                    id: playFab
                    //% "Play"
                    label: qsTrId("game.play")
                    onClicked: detail.shell.play(detail.game)
                }
                Row {
                    anchors.verticalCenter: playFab.verticalCenter
                    spacing: 8
                    IconButton {
                        size: 56
                        variant: "tonal"
                        icon: "backup"
                        //% "Save snapshots"
                        tip: qsTrId("game.snapshots")
                        //% "Save snapshots come in the first version"
                        onClicked: detail.shell.notify(qsTrId("game.snapshots_soon"), "backup")
                    }
                    IconButton {
                        size: 56
                        variant: "tonal"
                        icon: "layers"
                        //% "Mods"
                        tip: qsTrId("game.mods")
                        //% "Mod layers are still a plan"
                        onClicked: detail.shell.notify(qsTrId("game.mods_soon"), "layers")
                    }
                    IconButton {
                        size: 56
                        variant: "tonal"
                        icon: "folder_open"
                        //% "Game folder"
                        tip: qsTrId("game.folder")
                        //% "The skeleton does not open folders"
                        onClicked: detail.shell.notify(qsTrId("game.folder_soon"), "folder_open")
                    }
                }
            }
            // The saves promise: the MVP feature, told where the Play button lives.
            Surface {
                id: saves
                role: "surfaceContainer"
                width: Math.min(620, info.width)
                // Only when it fits under the actions (small windows drop it).
                visible: detail.height - (info.y + titleText.height + 18 + 32 + 18 + 86 + 18) > height + 24
                height: 96
                radius: Theme.cornerExtraLarge
                MorphShape {
                    id: savesBadge
                    x: 20
                    anchors.verticalCenter: parent.verticalCenter
                    width: 56
                    height: 56
                    from: "cookie12"
                    to: "flower"
                    progress: Math.max(0, Math.min(1, savesHover.value))
                    rotationDeg: savesHover.value * 30
                    color: Theme.tertiaryContainer
                    Spring {
                        id: savesHover
                        motion: "spatialFast"
                        target: savesHoverHandler.hovered ? 1 : 0
                    }
                }
                Icon {
                    anchors.centerIn: savesBadge
                    name: "cloud_sync"
                    color: Theme.contentTertiaryContainer
                }
                Column {
                    x: 96
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width - x - 24
                    spacing: 2
                    M3Text {
                        role: "titleMedium"
                        emphasized: true
                        //% "A save snapshot before every launch"
                        text: qsTrId("game.saves_title")
                    }
                    M3Text {
                        width: parent.width
                        role: "bodyMedium"
                        color: Theme.contentSurfaceVariant
                        //% "If something breaks, your progress comes back in one click"
                        text: qsTrId("game.saves_body")
                        wrapMode: Text.WordWrap
                        lineHeightMode: Text.FixedHeight
                    }
                }
                HoverHandler {
                    id: savesHoverHandler
                }
            }
        }
    }

    // ---- the cover, flying from the card into the poster slot
    // The flyer keeps the poster's size and only moves and scales. Animating the size (and with
    // it the fill transform) of image-filled Shapes every frame leaks several MB per open, in Qt
    // 6.11.3 and still in 6.12.0 (spike S1); a transform does not touch their geometry.
    // Never bind width or height here to anything that animates.
    Item {
        id: flyer
        z: 10
        readonly property real s: Math.max(0.01, detail.lerp(detail.coverRect.width, detail.posterW, detail.p) / detail.posterW)
        // Corner radius on screen springs from the card's to large-increased; in item units it
        // is divided by the scale.
        readonly property real radius: detail.lerp(detail.coverRadius, Theme.cornerLargeIncreased, detail.pc) / s
        x: detail.lerp(detail.coverRect.x, detail.posterRect.x, detail.p)
        y: detail.lerp(detail.coverRect.y, detail.posterRect.y, detail.p)
        width: detail.posterW
        height: detail.posterH
        scale: s
        transformOrigin: Item.TopLeft
        visible: detail.game !== null && detail.p > 0.001

        RectangularShadow {
            anchors.fill: parent
            radius: flyer.radius
            offset.y: 10 * detail.pc / flyer.s
            blur: 30 * detail.pc / flyer.s
            color: Theme.alpha(Theme.shadow, 0.45 * detail.pc)
            visible: detail.pc > 0.01
        }
        Surface {
            anchors.fill: parent
            role: "surfaceContainerHighest"
            radius: flyer.radius
        }
        // Same URL and decode size as the card: a pixmap-cache hit, so the first frame is instant.
        RoundedImage {
            anchors.fill: parent
            visible: detail.game && detail.game.cover !== ""
            source: detail.game ? detail.game.cover : ""
            radius: flyer.radius
            decodeWidth: Math.min(300, Math.ceil(detail.cardCoverDecode))
            fade: false
        }
        // Sharper layer for the poster size: at most 300 px, the width of Steam's smallest
        // portrait files (never ask for an upscale, see RoundedImage).
        RoundedImage {
            anchors.fill: parent
            visible: detail.game && detail.game.cover !== "" && detail.open
            source: visible ? detail.game.cover : ""
            radius: flyer.radius
            decodeWidth: 300
        }
        FallbackCover {
            anchors.fill: parent
            visible: detail.game && detail.game.cover === ""
            name: detail.game ? detail.game.name : ""
            hue: detail.game ? detail.game.hue : 0.6
            radius: flyer.radius
        }
    }
    Keys.onEscapePressed: shell.closeDetail()
    Keys.onReturnPressed: shell.play(game)
    Keys.onEnterPressed: shell.play(game)
}
