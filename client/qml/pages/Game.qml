pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Effects
import Asobia.Kit
import Asobia.App

// The game page (the frame of the v6 mockup, without a theme): no cover poster; the header is
// the game's hero art across the whole width, fading into the page on the left and at the
// bottom, with the game's logo on it (or its title), Play (Download for a game that is not
// installed), round buttons (the saves one with a dot for how well they are protected), a meta
// line (time played, when last played) and, at the right, a ledger of what Asobia knows: where
// the game comes from, its store accounts, its save snapshots. Nothing is drawn that has no
// data behind it (no "where you stopped", screenshots, about, DLC or achievements yet), and with
// one tab of content there is no tab bar.
//
// Opening ("Растущая 2.0", the prototype OpenGameMotion, morph2): the shell first lets the
// pressed cover sink (Main.qml); then the page, laid out at full size from the first frame, is
// seen through a window (ClipWindow) that grows from the cover's rectangle into the pane on a
// spring (`grow`, swinging past by 0.6 %: the window itself never grows past the pane, see `g`).
// The cover inside the window fades with a slight zoom, the hero art eases in from a zoom
// (`heroZoom`) and then stands still (no slow zoom while the trailer loads or when there is
// none: the author's call, 23.11.2026), the library behind recedes (scale,
// dim, blur: Main.qml follows `recede`), the window casts a shadow while it flies, and the
// logo, the actions and the ledger rise in that order. Back: the content fades fast and the
// window shrinks into the same cover, wherever the card is now (or into the middle, fading,
// when it scrolled away). Interruptible both ways. With less motion: a short crossfade, the
// page at full size, nothing scaled or blurred.
FocusScope {
    id: detail

    // { gameId, name, cover, hue, playtime, lastPlayed, installed, protection, provider,
    //   providerName, trailer }
    property var game: null
    property bool open: false
    property var shell
    // The window's Backend: the art's left fade asks it how strong to be (heroShade).
    required property var backend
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
    // What `game.get` told (Backend.detailsReady), set by the shell: the hero art and the logo
    // as URLs ("" for none), how many save snapshots there are (-1: unknown, nothing is said
    // about them) and when the newest was taken (Unix seconds). `detailsKnown` is false until
    // the answer came: meanwhile the header shows neither a fallback nor the title.
    property bool detailsKnown: false
    property string hero: ""
    property string logo: ""
    property int snapshots: -1
    property real lastSnapshot: 0
    // Less motion when this opening started (the shell sets it): a crossfade.
    property bool plain: false
    // The loading pill shows on the hero while the online trailer is on its way and has
    // not shown its first frame (for the smoke test too).
    readonly property bool trailerLoading: open && settledOpen && Theme.videoAllowed
        && heroVideo.error === ""
        && (onlineState === "pending" || (onlineState === "partial" && !heroVideo.playing))
    readonly property alias trailerIndicator: trailerPill
    readonly property alias ledgerItem: ledger
    readonly property alias artCornerTL: page.artCornerTL

    // An online trailer the player cannot play (a file gone from the cache, a stream that
    // keeps ending at once): the art again; the next opening asks the daemon anew. The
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
    readonly property alias playButton: playButton
    readonly property alias logoImage: logoImage
    readonly property alias titleText: titleText
    readonly property alias heroArt: heroImage
    readonly property alias ledger: ledger
    readonly property alias clipWindow: clipWindow
    // The page's side margin (the smoke test samples the header's edges beside it).
    readonly property real side: page.side
    // For the smoke test: the header's stand-ins and the ledger's groups on show.
    readonly property bool coverFieldShown: coverField.wanted && coverField.status === Image.Ready
    readonly property bool accountsShown: accountsGroup.visible

    // Where the window starts and ends (the pressed cover, in this item's coordinates), its
    // corner there, and the cover to show in it (the card's own picture and decode width: a
    // pixmap-cache hit, the first frame is instant).
    property rect coverRect: Qt.rect(width / 2 - 90, height / 2 - 135, 180, 270)
    property real coverRadius: Theme.cornerLarge
    property real cardCoverDecode: 220
    property real coverBaseWidth: 220
    // The point the hero art zooms from and the library recedes to: the cover's centre.
    readonly property point origin: Qt.point(coverRect.x + coverRect.width / 2, coverRect.y + coverRect.height / 2)

    // ---- progress
    readonly property real p: plain ? (open ? 1 : 0) : grow.value
    readonly property real pc: Math.max(0, Math.min(1, p))
    // The window's own progress: `p` until 0.8, then eased into the pane so it arrives with no
    // speed at 1 and stays there while `p` swings past 1 and back. The spring swings past (the
    // expressive feel, kept in the content), the window must not: the pane clips it as a
    // rectangle, and a window grown past the pane loses its rounded corners at the pane's edges
    // (the author's screenshot, 18.11.2026). A function of `p`, not a second spring:
    // interruptions and the landing on the card stay on the same frame.
    readonly property real g: plain ? 1 : settle(p)
    // How far the library behind has receded (Main.qml): with the window, none with less motion.
    readonly property real recede: plain ? 0 : g
    // The page covers the pane and nothing moves: the library underneath can stop drawing.
    readonly property bool covering: plain ? (fade.value > 0.999 && !fade.moving)
                                           : (p > 0.999 && Math.abs(grow.velocity) < 0.05)
    // Fully open and still (the trailer starts then, never during the flight).
    readonly property bool settledOpen: open && (plain ? fade.value > 0.999 : g > 0.999)
    // The whole window's opacity: the crossfade with less motion; a card that scrolled away
    // while the page was open is not landed on, the window fades as it shrinks instead.
    readonly property real windowOpacity: plain ? fade.value : (open || landsOnCard ? 1 : pc)
    // The cover inside the window: gone by the time the window nearly fills the pane, back in
    // full when it lands on the card again.
    readonly property real coverShown: plain ? 0 : 1 - smooth(0.1, 0.95, pc)
    // The window's shadow: lifts with the cover, gone once it fills the pane.
    readonly property real shadowShown: plain ? 0 : (1 - g) * Math.min(1, g * 8)

    // False when the card went out of view while the page was open: the window then shrinks
    // towards the middle and fades out instead of landing (set by the shell on Back).
    property bool landsOnCard: true
    // For the smoke test: the window, as a rectangle with a radius; whether the cover in it is
    // on screen and how opaque; the page's colour (what the header fades into).
    readonly property alias containerItem: frame
    readonly property bool flyerShown: visible && windowOpacity * coverShown > 0.01 && !plain
    readonly property real flyerOpacity: windowOpacity * coverShown
    readonly property bool windowShown: visible && windowOpacity > 0.01 && frame.width > 1
    readonly property color containerColor: Theme.surface
    readonly property color scrimEnd: fades.end
    readonly property alias heroVideo: heroVideo
    readonly property alias heroItem: hero
    readonly property alias heroScrim: fades
    readonly property real heroZoomNow: artMotion.zoom
    readonly property alias heroFades: fades
    // How strong the left fade has to be on this art (see page.shadeNeed).
    readonly property real shadeNeed: page.shadeNeed
    // The content groups as they rise (0..1): the logo, the actions, the ledger.
    readonly property var rises: [riseLogo.value, riseActions.value, riseLedger.value]

    signal closed()

    visible: open || grow.moving || fade.moving || (plain ? fade.value > 0.001 : p > 0.001)

    Spring {
        id: grow
        motion: "openGrow"
        epsilon: 0.001
        target: detail.open && !detail.plain ? 1 : 0
        // Back: the cover lands the moment the window reaches it. Swinging past, the window
        // would shrink below the cover and come back with neither on screen (the card stays
        // hidden until `closed`). Landing, the card shows again on the same frame.
        landOnTarget: !detail.open
        onSettled: if (!detail.open && !detail.plain) detail.closed()
    }
    // Less motion: a crossfade, short.
    Spring {
        id: fade
        motion: "effectsDefault"
        epsilon: 0.002
        target: detail.open && detail.plain ? 1 : 0
        onSettled: if (!detail.open && detail.plain) detail.closed()
    }
    // The hero art's zoom on the way in: 1 is the start (Theme.openHeroZoom), 0 at rest.
    Spring {
        id: heroZoom
        motion: "heroSettle"
        epsilon: 0.002
        target: detail.open && !detail.plain ? 0 : 1
    }
    Component.onCompleted: heroZoom.snap()

    // The content rises in stages, the logo first; Back takes it all away at once, fast.
    property int stage: 0
    Timer {
        id: stager
        interval: detail.stage === 0 ? Theme.openContentDelay : Theme.openContentStagger
        repeat: true
        running: detail.open && detail.stage < 3
        onTriggered: detail.stage += 1
    }
    onOpenChanged: {
        if (open) {
            stage = plain ? 3 : 0
            forceActiveFocus()
        } else {
            stage = 0
        }
    }
    Spring {
        id: riseLogo
        motion: detail.open ? "contentRise" : "effectsFast"
        epsilon: 0.002
        target: detail.stage >= 1 ? 1 : 0
    }
    Spring {
        id: riseActions
        motion: detail.open ? "contentRise" : "effectsFast"
        epsilon: 0.002
        target: detail.stage >= 2 ? 1 : 0
    }
    Spring {
        id: riseLedger
        motion: detail.open ? "contentRise" : "effectsFast"
        epsilon: 0.002
        target: detail.stage >= 3 ? 1 : 0
    }

    function lerp(a, b, t) { return a + (b - a) * t }
    function smooth(a, b, v) {
        const t = Math.max(0, Math.min(1, (v - a) / (b - a)))
        return t * t * (3 - 2 * t)
    }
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

    // ---- the window: a rectangle with a radius (what the smoke test measures)
    // From the cover to the pane, following `g`, so it never grows past the pane. Its corner is
    // concentric with the pane's: never smaller than the pane's corner minus the window's
    // distance to the pane's nearest edge, so near the edges its corners follow the pane's
    // curve instead of poking out of it (the pane is Theme.cornerExtraLarge, see Main.qml).
    Item {
        id: frame
        readonly property real gap: Math.max(0, Math.min(x, y, detail.width - x - width, detail.height - y - height))
        readonly property real radius: Math.min(Math.max(detail.lerp(detail.coverRadius, Theme.cornerExtraLarge, detail.g),
                                                         Theme.cornerExtraLarge - gap),
                                                width / 2, height / 2)
        x: detail.lerp(detail.coverRect.x, 0, detail.g)
        y: detail.lerp(detail.coverRect.y, 0, detail.g)
        width: Math.max(1, detail.lerp(detail.coverRect.width, detail.width, detail.g))
        height: Math.max(1, detail.lerp(detail.coverRect.height, detail.height, detail.g))
    }

    // The flying window's shadow, under it.
    RectangularShadow {
        x: frame.x
        y: frame.y
        width: frame.width
        height: frame.height
        radius: frame.radius
        offset.y: Theme.openShadowOffset * detail.shadowShown
        blur: Theme.openShadowBlur * detail.shadowShown
        color: Theme.alpha(Theme.shadow, Theme.openShadowAlpha * detail.shadowShown * detail.windowOpacity)
        visible: detail.shadowShown > 0.01 && detail.windowOpacity > 0.01
    }

    ClipWindow {
        id: clipWindow
        anchors.fill: parent
        box: Qt.rect(frame.x, frame.y, frame.width, frame.height)
        radius: frame.radius
        // Only while the window is smaller than the pane: at rest the page is drawn as it is.
        clipping: !detail.plain && detail.g < 0.9995
        opacity: detail.windowOpacity
        visible: detail.visible && opacity > 0.001

        // ---- the page, at its full size from the first frame
        Item {
            id: page
            width: detail.width
            height: detail.height

            // Page layout (px)
            readonly property real side: Math.round(Math.max(32, Math.min(64, width * 0.035)))
            readonly property real heroH: Math.round(Math.max(300, height * 0.70))
            readonly property real infoW: Math.round(Math.min(560, width * 0.42))
            readonly property real logoW: Math.round(Math.min(440, width * 0.32))
            readonly property real logoH: Math.round(Math.max(96, Math.min(180, height * 0.19)))
            readonly property real ledgerW: Math.round(Math.max(240, Math.min(320, width * 0.2)))
            // Low enough that the art has faded out behind it: text over the art's last
            // details (lights, hills) read badly.
            readonly property real ledgerTop: Math.round(heroH * 0.95)
            // How much of the art's left fade the page's own text needs on this art (0..1):
            // the meta line, and the title when the game has no logo (a logo is made to stand on
            // its art, and keeps its shadow). The art counts as unknown (black and white both)
            // while it is not shown as decoded: not loaded yet, a trailer over it, the blurred
            // cover in its place.
            readonly property real shadeNeed: {
                const g = detail.game
                if (!g)
                    return 1
                let box = Qt.rect(info.x + meta.x, info.y + meta.y, meta.width, meta.height)
                if (titleText.visible) {
                    const top = info.y + logoBox.y + titleText.y + titleText.height - titleText.contentHeight
                    const left = Math.min(box.x, info.x + logoBox.x)
                    box = Qt.rect(left, top, Math.max(box.x + box.width, info.x + logoBox.x + titleText.contentWidth) - left,
                                  box.y + box.height - top)
                }
                const pw = Math.max(1, heroImage.paintedWidth), ph = Math.max(1, heroImage.paintedHeight)
                const ox = (hero.width - pw) / 2, oy = (hero.height - ph) / 2
                const geometry = [(box.x - ox) / pw, (box.y - oy) / ph,
                                  (box.x + box.width - ox) / pw, (box.y + box.height - oy) / ph,
                                  box.x / fades.leftWidth, (box.x + box.width) / fades.leftWidth,
                                  box.y / fades.height, (box.y + box.height) / fades.height,
                                  fades.bottomFrom, fades.bottomTo]
                const seen = heroImage.status === Image.Ready && heroVideo.shown < 0.01
                             && detail.backend.heroSampleId === g.gameId
                return detail.backend.heroShade(g.gameId, geometry, fades.leftStops,
                                                         Theme.contentSurfaceVariant.toString(),
                                                         detail.containerColor.toString(), seen)
            }
            // The art's (and the trailer's) top-left corner, a little rounder than the page's:
            // the left fade over it has the page's corner, and two antialiased edges on the
            // same curve let the art show through as a light rim. This way the art's edge lies
            // under the fade and only the fade's edge is seen.
            readonly property real artCornerTL: Theme.cornerExtraLarge + 3

            Surface {
                anchors.fill: parent
                role: "surface"
                radius: Theme.cornerExtraLarge
            }

            // ---- the header: the hero art (or what stands in for it), the trailer over it,
            // and the fades into the page.
            Item {
                id: hero
                width: page.width
                height: page.heroH

                RoundClip {
                    anchors.fill: parent
                    topLeftRadius: page.artCornerTL
                    topRightRadius: Theme.cornerExtraLarge

                    Item {
                        id: artMotion
                        // The zoom on the way in (from the cover's centre); at rest the art stands still.
                        readonly property real zoom: detail.plain ? 1 : detail.lerp(1, Theme.openHeroZoom, heroZoom.value)
                        width: hero.width
                        height: hero.height
                        transform: Scale {
                            origin.x: detail.origin.x
                            origin.y: detail.origin.y
                            xScale: artMotion.zoom
                            yScale: artMotion.zoom
                        }

                        // Always underneath: the game's colours (the scheme of its cover or
                        // seed colour). The whole header for a game with neither hero nor cover.
                        Rectangle {
                            anchors.fill: parent
                            gradient: Gradient {
                                orientation: Gradient.Horizontal
                                GradientStop { position: 0; color: Theme.primaryContainer }
                                GradientStop { position: 1; color: Theme.tertiaryContainer }
                            }
                        }
                        // No hero but a cover: the cover, blown up and blurred into a field of
                        // its colours.
                        Image {
                            id: coverField
                            anchors.fill: parent
                            readonly property bool wanted: detail.detailsKnown && detail.game !== null
                                                           && detail.game.cover !== ""
                                                           && (detail.hero === "" || heroImage.status === Image.Error)
                            source: wanted ? detail.game.cover : ""
                            sourceSize.width: 300
                            fillMode: Image.PreserveAspectCrop
                            asynchronous: true
                            visible: false
                        }
                        MultiEffect {
                            anchors.fill: parent
                            source: coverField
                            visible: coverField.wanted && coverField.status === Image.Ready
                            blurEnabled: true
                            blurMax: 64
                            blur: 1
                            saturation: 0.1
                        }
                        // The hero art, faded in once decoded. Steam's is 1920 px wide: never
                        // decoded larger than that.
                        Image {
                            id: heroImage
                            anchors.fill: parent
                            source: detail.hero
                            fillMode: Image.PreserveAspectCrop
                            asynchronous: true
                            opacity: artIn.value
                            visible: opacity > 0.001
                            Spring {
                                id: artIn
                                motion: "effectsSlow"
                                epsilon: 0.005
                                target: heroImage.status === Image.Ready ? 1 : 0
                            }
                        }
                    }
                }

                // The trailer, over the art (which stays as its poster) and under the fades. It
                // starts once the page covers the pane (decoding never competes with the flight),
                // fades in on its first frame and fades out on Back. Its top corners are the
                // page's.
                VideoSurface {
                    id: heroVideo
                    width: hero.width
                    height: hero.height
                    source: detail.game ? detail.game.trailer || detail.onlineTrailer : ""
                    active: detail.settledOpen
                    topLeftRadius: page.artCornerTL
                    topRightRadius: Theme.cornerExtraLarge
                    bottomLeftRadius: 0
                    bottomRightRadius: 0
                }

                // The art fades into the page, in one dithered pass (kit/shaders/herofade.frag):
                // at the bottom into exactly the page's colour (a smoothstep: no band), and on
                // the left where the page's own text stands, as strong as this art needs for
                // that text to read and no stronger (`shade`, worked out by src/hero_shade.rs;
                // the author, 25.11.2026). One screen pixel wider than the art on each side, so
                // no edge of the art can show beside it while the window moves; the left fade's
                // top-left corner is the page's rounded one.
                Item {
                    id: fades
                    readonly property color end: detail.containerColor
                    // The left fade's stops, position and alpha; heroShade gets the same.
                    readonly property var leftStops: [0, 0.97, 0.43, 0.9, 0.77, 0.35, 1, 0]
                    readonly property real leftWidth: Math.max(hero.width * 0.6, page.side + page.infoW + 160)
                    readonly property real radius: Theme.cornerExtraLarge
                    readonly property real strength: shade.value
                    readonly property real bottomFrom: 0.5
                    readonly property real bottomTo: 0.97
                    // The software renderer (the smoke test's, a computer without a GPU) draws no
                    // shaders: there, two plain gradients.
                    readonly property bool shaders: GraphicsInfo.api !== GraphicsInfo.Software
                    x: -1
                    width: parent.width + 2
                    height: parent.height + 1

                    Spring {
                        id: shade
                        motion: "effectsDefault"
                        epsilon: 0.002
                        target: page.shadeNeed
                    }

                    ShaderEffect {
                        anchors.fill: parent
                        visible: fades.shaders
                        property color fadeColor: fades.end
                        property vector4d leftPos: Qt.vector4d(fades.leftStops[0], fades.leftStops[2], fades.leftStops[4], fades.leftStops[6])
                        property vector4d leftAlpha: Qt.vector4d(fades.leftStops[1], fades.leftStops[3], fades.leftStops[5], fades.leftStops[7])
                        property size size: Qt.size(width, height)
                        property real leftWidth: fades.leftWidth
                        property real radius: fades.radius
                        property real inset: 1
                        property real strength: fades.strength
                        property real bottomFrom: fades.bottomFrom
                        property real bottomTo: fades.bottomTo
                        fragmentShader: "qrc:/qt/qml/Asobia/Kit/shaders/herofade.frag.qsb"
                    }

                    // Without shaders: the same fades, undithered (the bottom one's stops follow
                    // the shader's smoothstep).
                    Rectangle {
                        visible: !fades.shaders
                        x: 1
                        width: fades.leftWidth
                        height: parent.height - 1
                        topLeftRadius: fades.radius
                        gradient: Gradient {
                            orientation: Gradient.Horizontal
                            GradientStop { position: fades.leftStops[0]; color: Theme.alpha(fades.end, fades.leftStops[1] * fades.strength) }
                            GradientStop { position: fades.leftStops[2]; color: Theme.alpha(fades.end, fades.leftStops[3] * fades.strength) }
                            GradientStop { position: fades.leftStops[4]; color: Theme.alpha(fades.end, fades.leftStops[5] * fades.strength) }
                            GradientStop { position: fades.leftStops[6]; color: Theme.alpha(fades.end, fades.leftStops[7] * fades.strength) }
                        }
                    }
                    Rectangle {
                        visible: !fades.shaders
                        anchors.fill: parent
                        gradient: Gradient {
                            GradientStop { position: 0.5; color: Theme.alpha(fades.end, 0) }
                            GradientStop { position: 0.6; color: Theme.alpha(fades.end, 0.104) }
                            GradientStop { position: 0.7; color: Theme.alpha(fades.end, 0.352) }
                            GradientStop { position: 0.8; color: Theme.alpha(fades.end, 0.648) }
                            GradientStop { position: 0.9; color: Theme.alpha(fades.end, 0.896) }
                            GradientStop { position: 0.97; color: fades.end }
                        }
                    }
                }

                // While the online trailer is on its way: a small pill in the art's bottom-right
                // corner, above the ledger, where the art has faded and nothing else stands
                // (the author's pick, 24.11.2026): the kit's loading indicator and "Loading the
                // trailer" (no percentage: the author's call). It is also the quick way out: pointed at (or focused), it says
                // "Turn trailers off", and a press turns them off everywhere (the setting
                // `trailers.play`, back on in Settings). It stays while the pointer is on it, so
                // it does not run away from a click when the trailer arrives.
                Item {
                    id: trailerPill
                    readonly property bool asking: hover.hovered || (activeFocus && Theme.keyboard)
                    readonly property real shown: indicatorFade.value
                    // Laid out like an assist chip with a leading icon: the indicator, then the words.
                    readonly property int padStart: 12
                    readonly property int padEnd: 16
                    readonly property string text: asking
                        //% "Turn trailers off"
                        ? qsTrId("game.trailers_turn_off")
                        : qsTrId("game.trailer_loading")
                    x: Math.round(page.width - page.side - width)
                    y: Math.round(page.ledgerTop - height - 20)
                    // As wide as what it says, nothing to spare: pointed at, it grows (or
                    // shrinks) to the new words on a spring, towards the left.
                    width: Math.round(pillWidth.value)
                    height: 40
                    opacity: shown
                    visible: shown > 0.01
                    activeFocusOnTab: visible
                    Accessible.role: Accessible.Button
                    Accessible.name: qsTrId("game.trailers_turn_off")
                    //% "Loading the trailer"
                    Accessible.description: qsTrId("game.trailer_loading")
                    Accessible.onPressAction: detail.shell.turnTrailersOff()

                    Spring {
                        id: indicatorFade
                        motion: "effectsDefault"
                        epsilon: 0.005
                        target: detail.trailerLoading || (trailerPill.asking && indicatorFade.value > 0.01) ? 1 : 0
                    }
                    Spring {
                        id: pillWidth
                        motion: "spatialFast"
                        epsilon: 0.5
                        target: Math.ceil(pillRow.implicitWidth) + trailerPill.padStart + trailerPill.padEnd
                    }
                    // Hidden, it already has its width: it never grows out of nothing.
                    function snapWidth() {
                        pillWidth.value = pillWidth.target
                        pillWidth.velocity = 0
                    }
                    Component.onCompleted: snapWidth()
                    onVisibleChanged: if (!visible) snapWidth()

                    Surface {
                        anchors.fill: parent
                        role: trailerPill.asking ? "secondaryContainer" : "surfaceContainerHigh"
                        radius: height / 2
                    }
                    StateLayer {
                        anchors.fill: parent
                        radius: height / 2
                        color: Theme.contentSurface
                        hovered: hover.hovered
                        pressed: tap.pressed
                        focused: trailerPill.activeFocus && Theme.keyboard
                    }
                    Row {
                        id: pillRow
                        x: trailerPill.padStart
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 8
                        // Bare, in primary: a container of its own inside the pill read as a
                        // blot in a circle in a pill (the author, 25.11.2026).
                        LoadingIndicator {
                            anchors.verticalCenter: parent.verticalCenter
                            size: 24
                            // Without a percentage beside it, no progress either: the download
                            // comes in bursts, and a shape that follows it stalled and jerked
                            // (the author, 25.11.2026). It just keeps morphing.
                            running: trailerPill.visible
                            label: ""
                        }
                        M3Text {
                            anchors.verticalCenter: parent.verticalCenter
                            role: "labelLarge"
                            text: trailerPill.text
                            color: trailerPill.asking ? Theme.contentSecondaryContainer : Theme.contentSurface
                        }
                    }
                    FocusRing {
                        targetRadius: trailerPill.height / 2
                        shown: trailerPill.activeFocus && Theme.keyboard
                    }
                    HoverHandler {
                        id: hover
                        enabled: trailerPill.visible
                        cursorShape: Qt.PointingHandCursor
                    }
                    TapHandler {
                        id: tap
                        enabled: trailerPill.visible
                        gesturePolicy: TapHandler.ReleaseWithinBounds
                        onTapped: detail.shell.turnTrailersOff()
                    }
                    Keys.onPressed: event => {
                        if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                            detail.shell.turnTrailersOff()
                            event.accepted = true
                        }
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

            // ---- on the art, at the left: logo, actions, meta line. Bottom-aligned at the
            // lower part of the header.
            Column {
                id: info
                x: page.side + 4
                y: Math.round(page.heroH * 0.92) - height
                width: page.infoW
                spacing: 0

                // The logo, or the title in words. Nothing until `game.get` answered, so the
                // title never flashes before the logo.
                Item {
                    id: logoBox
                    width: page.logoW
                    height: page.logoH
                    opacity: riseLogo.value
                    transform: Translate { y: (detail.plain ? 0 : Theme.openRiseLogo) * (1 - riseLogo.value) }
                    readonly property bool logoShown: detail.logo !== "" && logoImage.status !== Image.Error

                    Image {
                        id: logoImage
                        anchors.fill: parent
                        source: detail.logo
                        fillMode: Image.PreserveAspectFit
                        horizontalAlignment: Image.AlignLeft
                        verticalAlignment: Image.AlignBottom
                        asynchronous: true
                        visible: logoBox.logoShown && status === Image.Ready
                        // A light logo on a light page, a dark one on a dark page: a soft shadow
                        // keeps its edge.
                        layer.enabled: visible
                        layer.effect: MultiEffect {
                            shadowEnabled: true
                            shadowColor: Theme.alpha(Theme.shadow, Theme.dark ? 0.55 : 0.45)
                            shadowBlur: 0.5
                            shadowVerticalOffset: 2
                        }
                        Accessible.role: Accessible.Heading
                        Accessible.name: detail.game ? detail.game.name : ""
                    }
                    M3Text {
                        id: titleText
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        visible: detail.detailsKnown && !logoBox.logoShown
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
                }

                Item { width: 1; height: 28 }

                // Play (or Download), then the round buttons.
                Row {
                    id: actions
                    spacing: 12
                    opacity: riseActions.value
                    transform: Translate { y: (detail.plain ? 0 : Theme.openRiseActions) * (1 - riseActions.value) }

                    Button {
                        id: playButton
                        size: "medium"
                        variant: "filled"
                        icon: detail.installed ? "play_arrow" : "download"
                        label: detail.installed
                               //% "Play"
                               ? qsTrId("game.play")
                               //% "Download"
                               : qsTrId("game.download")
                        onClicked: detail.installed ? detail.shell.play(detail.game) : detail.shell.install(detail.game)
                    }
                    // Saves: the protection state as a dot (and in words, in the tip and the
                    // ledger).
                    IconButton {
                        id: savesButton
                        size: 56
                        variant: "tonal"
                        icon: "cloud_sync"
                        tip: detail.game ? Format.protection(detail.game.protection) : ""
                        //% "Save snapshots come in the first version"
                        onClicked: detail.shell.notify(qsTrId("game.snapshots_soon"), "backup")
                        Rectangle {
                            x: parent.width - 17
                            y: 9
                            width: 8
                            height: 8
                            radius: 4
                            color: detail.protectionColor
                        }
                    }
                    IconButton {
                        size: 56
                        variant: "tonal"
                        icon: "layers"
                        //% "Mods"
                        tip: qsTrId("game.mods")
                        //% "Mods are still a plan"
                        onClicked: detail.shell.notify(qsTrId("game.mods_soon"), "layers")
                    }
                    IconButton {
                        size: 56
                        variant: "tonal"
                        icon: "folder_open"
                        //% "Game folder"
                        tip: qsTrId("game.folder")
                        //% "Opening folders comes later"
                        onClicked: detail.shell.notify(qsTrId("game.folder_soon"), "folder_open")
                    }
                }

                Item { width: 1; height: 22 }

                // Time played and when.
                Row {
                    id: meta
                    spacing: 10
                    opacity: riseActions.value
                    transform: Translate { y: (detail.plain ? 0 : Theme.openRiseActions) * (1 - riseActions.value) }
                    M3Text {
                        role: "bodyLarge"
                        emphasized: true
                        text: detail.game && detail.game.playtime > 0
                              //% "%1 played"
                              ? qsTrId("card.played").arg(Format.playtime(detail.game.playtime))
                              //% "Not launched yet"
                              : qsTrId("card.never_launched")
                    }
                    M3Text {
                        visible: lastPlayedText.visible
                        role: "bodyLarge"
                        color: Theme.contentSurfaceVariant
                        text: "·"
                        Accessible.ignored: true
                    }
                    M3Text {
                        id: lastPlayedText
                        visible: detail.game ? detail.game.lastPlayed > 0 : false
                        role: "bodyLarge"
                        color: Theme.contentSurfaceVariant
                        text: detail.game ? Format.lastPlayed(detail.game.lastPlayed) : ""
                    }
                }
            }

            // ---- the ledger: what Asobia knows of the game, in short lines with thin rules
            // between the groups. Groups without data are left out.
            Column {
                id: ledger
                x: page.width - page.side - page.ledgerW
                y: page.ledgerTop
                width: page.ledgerW
                spacing: 0
                opacity: riseLedger.value
                transform: Translate { y: (detail.plain ? 0 : Theme.openRiseLedger) * (1 - riseLedger.value) }
                readonly property real rowH: 30
                // Accounts that fit above the page's bottom margin (the rest as "+N").
                readonly property int accountRoom: Math.max(1, Math.floor((page.height - page.side - y
                                                                          - (savesGroup.visible ? savesGroup.height : 0)
                                                                          - 2 * rowH - 40) / rowH) - 1)

                LedgerRow {
                    //% "From"
                    label: qsTrId("game.ledger_from")
                    value: detail.game ? Format.provider(detail.game.provider, detail.game.providerName) : ""
                }
                Column {
                    id: accountsGroup
                    width: parent.width
                    visible: detail.accounts.length > 0
                    LedgerRule {}
                    M3Text {
                        height: 26
                        role: "labelMedium"
                        color: Theme.contentSurfaceVariant
                        //% "Accounts"
                        text: qsTrId("game.ledger_accounts")
                        Accessible.role: Accessible.Heading
                        Accessible.name: text
                    }
                    Repeater {
                        model: detail.accounts.slice(0, detail.accounts.length > ledger.accountRoom ? ledger.accountRoom - 1 : ledger.accountRoom)
                        delegate: LedgerRow {
                            required property var modelData
                            label: modelData.name !== "" ? modelData.name : qsTrId("game.account_unnamed")
                            value: modelData.played
                                   ? Format.playtime(modelData.playtime)
                                   : qsTrId("game.account_not_played")
                        }
                    }
                    LedgerRow {
                        readonly property int shown: detail.accounts.length > ledger.accountRoom ? ledger.accountRoom - 1 : ledger.accountRoom
                        visible: detail.accounts.length > shown
                        //% "+%n account(s)"
                        label: qsTrId("game.more_accounts", detail.accounts.length - shown)
                        value: ""
                    }
                }
                // Saves: how they are protected, and the snapshots once the daemon said.
                Column {
                    id: savesGroup
                    width: parent.width
                    LedgerRule {}
                    M3Text {
                        height: 26
                        role: "labelMedium"
                        color: Theme.contentSurfaceVariant
                        //% "Save snapshots"
                        text: qsTrId("game.snapshots")
                        Accessible.role: Accessible.Heading
                        Accessible.name: text
                    }
                    LedgerRow {
                        label: detail.game ? Format.protection(detail.game.protection) : ""
                        value: ""
                    }
                    // No copies yet: the protection line above already says so.
                    LedgerRow {
                        visible: detail.snapshots > 0
                        //% "%n snapshot(s)"
                        label: qsTrId("game.ledger_count", detail.snapshots)
                        value: ""
                    }
                    LedgerRow {
                        visible: detail.snapshots > 0 && detail.lastSnapshot > 0
                        //% "Latest"
                        label: qsTrId("game.ledger_latest")
                        value: Format.lastPlayed(detail.lastSnapshot)
                    }
                }
            }
        }

        // ---- the cover inside the window: fills it (cropped) and fades with a slight zoom.
        // A plain image (the window clips its corners), never resized by a Shape.
        Item {
            id: flyer
            x: frame.x
            y: frame.y
            width: frame.width
            height: frame.height
            opacity: detail.coverShown
            visible: opacity > 0.002 && detail.game !== null
            readonly property real zoom: detail.lerp(1, Theme.openCoverZoom, 1 - detail.coverShown)

            Surface {
                anchors.fill: parent
                role: "surfaceContainerHighest"
                radius: 0
            }
            // Same URL and decode size as the card: a pixmap-cache hit.
            Image {
                anchors.fill: parent
                visible: detail.game !== null && detail.game.cover !== ""
                source: visible ? detail.game.cover : ""
                sourceSize.width: Math.min(300, Math.ceil(detail.cardCoverDecode))
                fillMode: Image.PreserveAspectCrop
                asynchronous: true
                scale: flyer.zoom
            }
            // A generated cover: laid out at the card's size, scaled to fill the window.
            FallbackCover {
                readonly property real fill: Math.max(flyer.width / width, flyer.height / height) * flyer.zoom
                visible: detail.game !== null && detail.game.cover === ""
                width: detail.coverBaseWidth
                height: Math.round(detail.coverBaseWidth * 1.5)
                x: (flyer.width - width) / 2
                y: (flyer.height - height) / 2
                scale: fill
                name: detail.game ? detail.game.name : ""
                hue: detail.game ? detail.game.hue : 0.6
                radius: 0
            }
        }
    }

    // The saves dot: protected, needs a look, or nothing known (the words say which).
    readonly property color protectionColor: {
        const p = game ? game.protection : ""
        if (p === "protected")
            return Theme.primary
        if (p === "error")
            return Theme.error
        if (p === "stale" || p === "partial" || p === "needs_confirm")
            return Theme.tertiary
        return Theme.outline
    }

    component LedgerRule: Item {
        width: parent ? parent.width : 0
        height: 21
        Rectangle {
            y: 10
            width: parent.width
            height: 1
            color: Theme.outlineVariant
        }
    }
    component LedgerRow: Item {
        id: row
        property string label: ""
        property string value: ""
        width: parent ? parent.width : 0
        height: 30
        Accessible.role: Accessible.StaticText
        Accessible.name: value !== "" ? label + ": " + value : label
        M3Text {
            anchors.left: parent.left
            anchors.right: valueText.left
            anchors.rightMargin: 12
            anchors.verticalCenter: parent.verticalCenter
            role: "bodyMedium"
            color: Theme.contentSurfaceVariant
            text: row.label
            elide: Text.ElideRight
            Accessible.ignored: true
        }
        M3Text {
            id: valueText
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            width: Math.min(implicitWidth, row.width * 0.6)
            horizontalAlignment: Text.AlignRight
            role: "bodyMedium"
            color: Theme.contentSurface
            text: row.value
            elide: Text.ElideRight
            Accessible.ignored: true
        }
    }

    Keys.onEscapePressed: shell.closeDetail()
    Keys.onReturnPressed: installed ? shell.play(game) : shell.install(game)
    Keys.onEnterPressed: installed ? shell.play(game) : shell.install(game)
}
