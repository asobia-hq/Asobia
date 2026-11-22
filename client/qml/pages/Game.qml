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
// wherever the card is now. Interruptible in both directions. The container itself never
// overshoots the pane (see `g`). Once open, the game's trailer plays behind the title: the
// listing's, or the one the daemon looked up online when the page opened (`onlineTrailer`).
// A game that is not installed has Download instead of Play (the store's own download).
// (From the prototype's DetailView.qml.)
FocusScope {
    id: detail

    // { gameId, name, cover, hue, playtime, lastPlayed, installed, protection, provider,
    //   providerName, trailer }
    property var game: null
    property bool open: false
    property var shell
    // The trailer the daemon found online for this game ("" for none, or not yet): set by the
    // shell when `game.trailer` answers, cleared when another page opens. It may still be
    // downloading: it plays as it grows.
    property string onlineTrailer: ""
    // Where the online trailer stands (Backend.trailerState): "" (not asked), "pending",
    // "partial" (playing while it downloads), "complete", "none" or "stalled" (no news came
    // in time: what plays stays, nothing is waited for).
    property string onlineState: ""
    // How much of it is downloaded, 0..1; -1 unknown.
    property real onlineProgress: -1
    // The loading indicator shows on the hero while the online trailer is on its way and has
    // not shown its first frame (for the smoke test too).
    readonly property bool trailerLoading: open && g > 0.999 && Theme.videoAllowed
        && heroVideo.error === ""
        && (onlineState === "pending" || (onlineState === "partial" && !heroVideo.playing))
    readonly property alias trailerIndicator: trailerIndicator

    // An online trailer the player cannot play (a file gone from the cache, a stream that
    // keeps ending at once): the colour again; the next opening asks the daemon anew. The
    // listing's own trailer is left to the player as before.
    Connections {
        target: detail.heroVideo
        function onErrorChanged() {
            if (detail.heroVideo.error !== "" && detail.onlineTrailer !== "") {
                detail.onlineTrailer = ""
                detail.onlineState = "none"
            }
        }
    }
    // Video off (the Feather mode, less motion): nothing to wait for (red team I3).
    Connections {
        target: Theme
        function onVideoAllowedChanged() {
            if (!Theme.videoAllowed && detail.onlineState !== "") {
                detail.shell.stopTrailers()
                detail.onlineTrailer = ""
                detail.onlineState = ""
            }
        }
    }
    // The store accounts that have the game: [{ name, played, playtime }] (shell.gameAccounts).
    readonly property var accounts: game && shell ? shell.gameAccounts(game.gameId) : []
    readonly property bool installed: game ? game.installed !== false : true
    readonly property alias playButton: playFab
    // Where the transform starts / ends, in this item's coordinates.
    property rect cardRect: Qt.rect(width / 2 - 90, height / 2 - 160, 180, 320)
    property rect coverRect: Qt.rect(width / 2 - 90, height / 2 - 160, 180, 270)
    property real cardRadius: Theme.cornerLarge
    property real coverRadius: Theme.cornerLarge
    property real cardCoverDecode: 180

    readonly property real p: grow.value
    readonly property real pc: Math.max(0, Math.min(1, p))
    // The container's own progress: `p` until 0.8, then eased into the pane so it arrives with
    // no speed at 1 and stays there while `p` swings past 1 and back. The spring overshoots
    // (that is the cover's and the content's expressive feel), but the container must never:
    // the pane clips it as a rectangle, and a container grown past the pane lost its rounded
    // corners at the pane's edges (the author's screenshot, 18.11.2026). A function of `p`,
    // not a second spring: interruptions and the landing on the card stay on the same frame.
    readonly property real g: settle(p)
    readonly property alias containerItem: container
    readonly property alias heroVideo: heroVideo
    readonly property alias heroItem: hero
    readonly property alias heroScrim: scrim
    readonly property bool covering: p > 0.999 && Math.abs(grow.velocity) < 0.05
    readonly property real contentIn: Math.max(0, Math.min(1, (p - 0.32) / 0.5))

    // Page layout (full size)
    readonly property real heroH: Math.round(Math.max(260, height * 0.54))
    readonly property real side: Math.round(Math.max(32, Math.min(64, width * 0.035)))
    readonly property real posterW: Math.round(Math.max(170, Math.min(300, height * 0.30)))
    readonly property real posterH: Math.round(posterW * 1.5)
    readonly property rect posterRect: Qt.rect(side, heroH - Math.round(posterH * 0.58), posterW, posterH)

    // False when the card went out of view while the page was open: the cover then shrinks
    // towards the middle and fades out instead of landing (set by the shell on Back).
    property bool landsOnCard: true
    // The scrim's end colour: what lies under the hero, see the hero below.
    readonly property color scrimEnd: container.color
    // For the smoke test: whether the flying cover is on screen, and the colour under the hero.
    readonly property bool flyerShown: flyer.visible && flyer.opacity > 0.01
    readonly property real flyerOpacity: flyer.opacity
    readonly property color containerColor: container.color

    signal closed()

    visible: open || grow.moving || p > 0.001

    Spring {
        id: grow
        motion: "spatialSlow"
        epsilon: 0.001
        target: detail.open ? 1 : 0
        // Back: the cover lands the moment the flight reaches the card. Overshooting, the
        // spring would swing past it and back for most of a second with neither the cover nor
        // the card on screen (the card stays hidden until `closed`). Landing, the card shows
        // again on the same frame.
        landOnTarget: !detail.open
        onSettled: if (!detail.open) detail.closed()
    }

    onOpenChanged: if (open) forceActiveFocus()

    function lerp(a, b, t) { return a + (b - a) * t }
    // `p` below 0.8; from there a cubic (Hermite) that keeps the slope at 0.8 and reaches 1
    // with slope 0, monotonic; 1 from p = 1 on. Continuous in value and speed.
    function settle(v) {
        const k = 0.8
        if (v <= k)
            return v
        if (v >= 1)
            return 1
        const t = (v - k) / (1 - k)
        return k + (1 - k) * (t + t * t - t * t * t)
    }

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
    // Its geometry follows `g`, so it never grows past the pane. Its corner is concentric with
    // the pane's: never smaller than the pane's corner minus the container's distance to the
    // pane's nearest edge, so near the edges its corners follow the pane's curve instead of
    // poking out of it (the pane is `Theme.cornerExtraLarge`, see Main.qml).
    Surface {
        id: container
        role: "surface"
        readonly property real gap: Math.max(0, Math.min(x, y, detail.width - x - width, detail.height - y - height))
        x: detail.lerp(detail.cardRect.x, 0, detail.g)
        y: detail.lerp(detail.cardRect.y, 0, detail.g)
        width: Math.max(1, detail.lerp(detail.cardRect.width, detail.width, detail.g))
        height: Math.max(1, detail.lerp(detail.cardRect.height, detail.height, detail.g))
        radius: Math.min(Math.max(detail.lerp(detail.cardRadius, Theme.cornerExtraLarge, detail.g),
                                  Theme.cornerExtraLarge - gap),
                         width / 2, height / 2)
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

            // No edge may show at the hero's bottom, at any scale of the page while it grows:
            // - the scrim ends in exactly the colour under the hero (the container, which blends
            //   from the card's colour into the page's while the page opens), so its own bottom
            //   edge cannot show;
            // - the colour stops short of the bottom, inside the part where the scrim is already
            //   opaque, so its antialiased edge is covered whole. (The colour's edge used to sit
            //   at the bottom too, a fraction of a pixel off the scrim's while the page scales:
            //   a 1 px line of the colour flashed there.)
            // The scrim's alpha follows a smoothstep: no kink, no band.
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
                        height: Math.round(hero.height * 0.95)
                        topLeftRadius: Theme.cornerExtraLarge
                        topRightRadius: Theme.cornerExtraLarge
                    }
                }
            }
            // The trailer, over the colour (which stays as its poster) and under the scrim. It
            // starts once the page covers the pane (decoding never competes with the flight),
            // fades in on its first frame and fades out on Back while the page shrinks. Its top
            // corners are the page's, and it ends where the colour ends, inside the part where
            // the scrim is already opaque: its bottom edge never shows.
            VideoSurface {
                id: heroVideo
                width: hero.width
                height: Math.round(hero.height * 0.95)
                source: detail.game ? detail.game.trailer || detail.onlineTrailer : ""
                active: detail.open && detail.g > 0.999
                topLeftRadius: Theme.cornerExtraLarge
                topRightRadius: Theme.cornerExtraLarge
                bottomLeftRadius: 0
                bottomRightRadius: 0
            }
            // Scrim into the page tone: the title and the poster sit on it. A plain Rectangle
            // with whole-pixel edges, one screen pixel wider than the colour on each side: it
            // covers the colour's antialiased side edges completely, which would otherwise show
            // as a 1 px line of the colour beside the scrim while the page scales. (Outside the
            // colour it draws the container's own colour, over the container's edge.)
            Rectangle {
                id: scrim
                readonly property real overhang: Math.ceil(1 / Math.max(0.05, page.scale))
                x: -overhang
                width: parent.width + 2 * overhang
                height: parent.height
                gradient: Gradient {
                    // Clear down to a third of the hero, then smoothstep to opaque at 90 %.
                    GradientStop { position: 0.34; color: Theme.alpha(detail.scrimEnd, 0) }
                    GradientStop { position: 0.452; color: Theme.alpha(detail.scrimEnd, 0.104) }
                    GradientStop { position: 0.564; color: Theme.alpha(detail.scrimEnd, 0.352) }
                    GradientStop { position: 0.676; color: Theme.alpha(detail.scrimEnd, 0.648) }
                    GradientStop { position: 0.788; color: Theme.alpha(detail.scrimEnd, 0.896) }
                    GradientStop { position: 0.90; color: detail.scrimEnd }
                }
            }
            // While the online trailer is on its way: the kit's loading indicator in the clear
            // part of the hero, with the download's progress once the daemon knows it. It
            // fades out as the trailer's first frame fades in (and stays away when the
            // download fails: the colour simply stays).
            LoadingIndicator {
                id: trailerIndicator
                readonly property real shown: indicatorFade.value
                anchors.horizontalCenter: parent.horizontalCenter
                y: Math.round(hero.height * 0.3 - height / 2)
                contained: true
                size: 56
                progress: detail.onlineProgress
                opacity: shown
                visible: shown > 0.01
                running: visible
                //% "Loading the trailer"
                label: qsTrId("game.trailer_loading")
                Spring {
                    id: indicatorFade
                    motion: "effectsDefault"
                    epsilon: 0.005
                    target: detail.trailerLoading ? 1 : 0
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
                // Who has the game on this computer: one chip per store account, with its own
                // time (the first three; the rest as "+N").
                Repeater {
                    model: detail.accounts.slice(0, 3)
                    delegate: InfoChip {
                        required property var modelData
                        icon: "sports_esports"
                        label: Format.account(modelData.name, modelData.played, modelData.playtime)
                        Accessible.role: Accessible.StaticText
                        Accessible.name: label
                    }
                }
                InfoChip {
                    visible: detail.accounts.length > 3
                    icon: "sports_esports"
                    //% "+%n account(s)"
                    label: qsTrId("game.more_accounts", detail.accounts.length - 3)
                }
            }
            Row {
                spacing: 16
                topPadding: 6
                ExtendedFab {
                    id: playFab
                    icon: detail.installed ? "play_arrow" : "download"
                    label: detail.installed
                           //% "Play"
                           ? qsTrId("game.play")
                           //% "Download"
                           : qsTrId("game.download")
                    onClicked: detail.installed ? detail.shell.play(detail.game) : detail.shell.install(detail.game)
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
        // From the first frame of opening (the card hides on that frame) to the frame it lands
        // (the card shows again on that frame): while the flight moves, even very close to 0.
        visible: detail.game !== null && (detail.open || grow.moving)
        opacity: detail.open || detail.landsOnCard ? 1 : detail.pc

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
    Keys.onReturnPressed: installed ? shell.play(game) : shell.install(game)
    Keys.onEnterPressed: installed ? shell.play(game) : shell.install(game)
}
