pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Effects
import QtQuick.Shapes
import Asobia.Kit
import Asobia.App

// The game page (the frame of the v6 mockup, without a theme): no cover poster; the header is
// the game's hero art across the whole width, fading into the page on the left and at the
// bottom, with the game's logo on it (or its title), Play (Download for a game that is not
// installed), round buttons (the saves one with a dot for how well they are protected), a meta
// line (time played, when last played) and, at the right, a ledger of what Asobia knows: where
// the game comes from, its store accounts, its save snapshots. Under the hero, beside the
// ledger, the tabs (parts/GameTabs.qml): About, History, Saves. The page scrolls when they
// need more room than the window has (the hero goes up with them, as on a store's page).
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

    // { gameId, name, cover, playtime, lastPlayed, installed, protection, provider,
    //   providerName, trailer }
    property var game: null
    property bool open: false
    property var shell
    // Room kept free at the trailing end of the top bar: the window's own buttons stand there.
    property real trailingInset: 0
    // Room the shell keeps free at the bottom for its snackbar (Main.qml): the page at its end
    // glides its last rows up above it.
    property real bottomInset: 0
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
    // Where the store sets the logo on its art (game.get 1.14, set by the shell):
    // "bottom_left", "upper_center", "center_center", "bottom_center", or "" for the page's
    // own place (bottom left, above Play); the logo's box in whole percent of the art's width
    // and height (0: the store does not say).
    property string logoPin: ""
    property int logoWidthPct: 0
    property int logoHeightPct: 0
    property int snapshots: -1
    property real lastSnapshot: 0
    // Less motion when this opening started (the shell sets it): a crossfade.
    property bool plain: false
    // The screenshot viewer covers the page (the shell sets it): the trailer stops under it, so
    // a page nobody sees draws nothing.
    property bool covered: false
    // The tab the player chose last ("" until one is chosen), kept while the window runs for
    // every game. Until then a store's game opens on About (what the store says is what one
    // wants to see first), any other on History (nothing to say about it yet).
    property string tab: ""
    // Steam's and Epic's games have a store page (the daemon reads Epic's for a game with
    // no Steam copy).
    readonly property string shownTab: tab !== "" ? tab
        : (game && (game.provider === "steam" || game.provider === "epic") ? "about" : "history")
    // The language the store's text is asked in: the one the window speaks, as a language tag
    // ("de", "pt-BR"). A language the window has no words in reads as English, as the window's
    // own words do. Only Chinese, Spanish and Portuguese keep their region: Steam has two
    // texts for each (simplified and traditional, Spain's and Latin America's, Portugal's and
    // Brazil's), and the daemon picks by it.
    readonly property string tabLang: {
        const chosen = shell && shell.prefs ? shell.prefs.language : ""
        const tag = (chosen !== "" ? chosen : Format.localeName).replace("_", "-")
        const primary = tag.split("-")[0].toLowerCase()
        if (["zh", "es", "pt"].indexOf(primary) >= 0)
            return tag
        return ["ru", "de", "fr", "ja", "ko"].indexOf(primary) >= 0 ? primary : "en"
    }
    // Each ask of the daemon made by the tabs (the smoke test: none while the page is closed).
    property int tabAsks: 0
    // History's calendar period, kept for the window's session ("" until one is chosen).
    property string historyPeriod: ""
    readonly property alias tabsLoader: tabsLoader
    readonly property alias scroller: scroller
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
    // The store accounts that have the game: [{ name, avatar, played, playtime }]
    // (shell.gameAccounts).
    readonly property var accounts: game && shell ? shell.gameAccounts(game.gameId) : []
    // Installed now, as the library's last load says (a scan may have installed or removed it
    // while the page is open), else as the page opened: Play or Download, and Enter, follow it.
    readonly property bool installed: game ? (shell ? shell.installedNow(game) : game.installed !== false) : true
    // Why a game that is not installed has no Download (protocol 1.15): "later" (an Epic game:
    // Asobia cannot download those yet), "folder_missing", "unfinished", "store_missing",
    // "other"; "" when Download is offered. For an installed game only "start_later" (1.17:
    // Asobia downloaded it, but cannot start it yet). The button is then off and a line under
    // it says why.
    readonly property string blockNow: game && shell ? shell.installBlockOf(game.gameId) : ""
    readonly property string installBlock: !installed || blockNow === "start_later" ? blockNow : ""
    readonly property alias installNote: installNote
    // Asobia's own download of the game while it is on its way (protocol 1.16), else null:
    // Play itself becomes the job (kit PlayPill: what happens and how far), its pause (or
    // resume) and stop beside it, the bytes, the speed and the time under it.
    readonly property var job: game && shell ? shell.jobOf(game.gameId) : null
    // The game's newest job in the queue's list, ended ones too: a download or a check of the
    // files that did not work keeps "Try again" on the pill and the reason under it, until the
    // player tries again (as the card, parts/GameCard.qml).
    readonly property var lastJob: {
        const jobs = shell && game ? shell.installJobs : []
        let last = null
        for (let i = 0; i < jobs.length; i++) {
            if (jobs[i].game === game.gameId)
                last = jobs[i]
        }
        return last
    }
    // A download or a check of the files that did not work and was not dismissed: the card says
    // "Didn't work" for it, and so does the line under the pill here (as the card).
    readonly property bool jobFailedShown: job === null && lastJob !== null && lastJob.state === "failed"
                                           && (lastJob.verb === "install" || lastJob.verb === "repair")
                                           && !shell.jobDismissed(lastJob)
    // ... with a fix: the pill offers it (a failure nothing fixes, such as a game no account
    // owns, keeps the pill as it was and only says why).
    readonly property bool jobFailed: jobFailedShown && shell.failActionLabel(lastJob) !== ""
    // The pill's mode (kit PlayPill): "job", "failed", "connect" (an Epic game before Epic is
    // signed in), "download" or "play".
    readonly property string pillMode: job !== null ? "job"
                                     : jobFailed && Format.jobWaitsForFix(lastJob) ? "fix"
                                     : jobFailed ? "failed"
                                     : !installed && installBlock === "sign_in" ? "connect"
                                     : !installed ? "download" : "play"
    readonly property bool jobWaiting: job !== null && (job.state === "queued" || job.state === "paused" || job.state === "held")
    // The job can be paused (or resumed) and stopped: not an uninstall whose files already go.
    readonly property bool jobStoppable: job !== null && job.going !== true
    readonly property bool jobCanPause: job !== null && job.state !== "paused"
    // Pressed, and the job's state did not move yet: its buttons wait.
    readonly property bool jobWaits: shell ? shell.jobWaits(job) : false
    readonly property alias pauseButton: jobPause
    readonly property alias stopButton: jobStop
    readonly property alias menuButton: menuButton
    readonly property alias jobNoteItem: jobNoteText
    // The time left shows only after Theme.etaSettle of running (the first estimates jump).
    property bool etaSettled: false
    property string _etaJob: ""
    onJobChanged: {
        const running = job !== null && job.state === "running"
        const id = running ? job.job : ""
        if (id !== _etaJob) {
            etaSettled = false
            etaTimer.stop()
            if (running)
                etaTimer.start()
        }
        _etaJob = id
    }
    Timer {
        id: etaTimer
        interval: Theme.etaSettle
        onTriggered: detail.etaSettled = true
    }
    // Bumped when the job's bytes move: an unknown size's segment steps on it.
    property int jobTick: 0
    property real _jobDone: -1
    readonly property real jobDoneBytes: job !== null ? job.done : -1
    onJobDoneBytesChanged: if (jobDoneBytes !== _jobDone) { jobTick += 1; _jobDone = jobDoneBytes }
    // The pill pressed: what it does in its mode.
    function pillPressed() {
        switch (pillMode) {
        case "job":
            shell.openDownloads()
            break
        case "fix":
        case "failed":
            shell.retryJob(lastJob, playButton)
            break
        case "connect":
            // The consent, the sign-in, then the game's Download asks its question
            // (Main.connectEpic); where the window cannot sign in, the settings say why.
            if (detail.backend.canEpic)
                shell.connectEpic(game, playButton)
            else
                shell.openSettings()
            break
        case "download":
            shell.install(game, playButton)
            break
        default:
            shell.play(game)
        }
    }
    readonly property string pillLabel: {
        switch (pillMode) {
        case "job": return Format.jobState(job)
        // Try again, or the fix the failure asks for (Format.jobFix: "Turn on", "Sign in again").
        case "fix":
        case "failed": return shell.failActionLabel(lastJob)
        //% "Connect Epic"
        case "connect": return qsTrId("epic.connect")
        }
        return Format.playLabel(playState, installed)
    }
    // The line under the pill: the bytes, the speed and the time left; after a failure why.
    readonly property string jobNote: job !== null ? Format.jobDetail(job, etaSettled)
                                        : jobFailedShown && Format.jobWaitsForFix(lastJob)
                                          ? [Format.jobState(lastJob), Format.jobDetail(lastJob)].filter(t => t !== "").join(" · ")
                                        : jobFailedShown ? Format.installError(lastJob.error || "", game ? game.name : "")
                                        : ""
    // The icon of the pill's fix (Format.jobFix): the drive, the folder, the sign-in, Try again.
    readonly property string fixIcon: jobFailed ? ((shell.jobFixOf(lastJob) || { icon: "refresh" }).icon) : ""
    // What the daemon does with the game now ("idle", "launching", "running", "exiting"),
    // and its play time and last play as the latest session left them (the shell's news).
    readonly property string playState: game ? shell.playStateOf(game.gameId) : "idle"
    readonly property real playtime: game ? shell.playtimeOf(game.gameId, game.playtime) : 0
    readonly property real lastPlayed: game ? shell.lastPlayedOf(game.gameId, game.lastPlayed) : 0
    readonly property alias playButton: playButton
    readonly property alias folderButton: folderButton
    readonly property alias logoImage: logoImage
    readonly property alias titleText: titleText
    readonly property alias heroArt: heroImage
    readonly property alias ledger: ledger
    readonly property alias clipWindow: clipWindow
    // The page's side margin (the smoke test samples the header's edges beside it).
    readonly property real side: page.side
    // The page's panes (kit PaneLayout): the tabs are the primary pane, the ledger the
    // supporting one.
    readonly property alias panes: panes
    // The back button (on the top bar, over the art at rest), the page's top edge, under
    // which the content fades out while the page is scrolled, and the top bar that comes in
    // once the hero has gone, with the game's name and its own Play.
    readonly property alias backButton: topBar.backButton
    readonly property alias topEdge: topEdge
    readonly property alias topBar: topBar
    readonly property alias barTitle: barTitle
    readonly property alias lastPlayedItem: lastPlayedText
    readonly property alias barPlay: barPlay
    // Where the top bar's surface comes in (the page's scroll, see page.barFrom), and where
    // what sticks under it stands (History's columns, the ledger beside them).
    readonly property real barFrom: page.barFrom
    readonly property real stickTop: page.clearTop
    // What follows the keyboard focus to scroll it into view (the smoke test feeds it).
    readonly property alias focusReveal: focusReveal
    // For the smoke test: the header's stand-ins and the ledger's groups on show.
    readonly property bool coverFieldShown: coverField.wanted && coverField.status === Image.Ready
    readonly property bool accountsShown: accountsGroup.visible

    // Where the window starts and ends (the pressed cover, in this item's coordinates), its
    // corner there, and the cover to show in it (the card's own picture and decode width: a
    // pixmap-cache hit, the first frame is instant).
    property rect coverRect: Qt.rect(width / 2 - 90, height / 2 - 135, 180, 270)
    property real coverRadius: Theme.cornerLarge
    property real cardCoverDecode: 220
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
    readonly property alias heroMedia: media
    readonly property alias logoBoxItem: logoBox
    // The spot under the logo and buttons (see page.veilNeed, page.blurNeed), and whether the
    // art is the light theme's dark island.
    readonly property real spotVeil: page.veilNeed
    readonly property real spotBlur: page.blurNeed
    readonly property bool island: page.island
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
            glide.stop()
            scroller.contentY = 0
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
        // The wheel scrolls the page (and never reaches the grid underneath).
        onWheel: wheel => {
            wheel.accepted = true
            page.wheel(wheel)
        }
        onClicked: mouse => {
            // Under the viewer the back button is the viewer's (it never reaches here then).
            if (mouse.button === Qt.BackButton && !detail.covered)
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
        // Only while the window is smaller than the pane, or the page is scrolled (the art's
        // square edge must not show past the pane's round corners): at rest the page is drawn
        // as it is.
        clipping: (!detail.plain && detail.g < 0.9995) || scroller.contentY > 0.5
        opacity: detail.windowOpacity
        visible: detail.visible && opacity > 0.001

        // ---- the page, at its full size from the first frame
        Item {
            id: page
            width: detail.width
            height: detail.height

            // The art's readings (the veil, the blur and the logo's halo below) wait while the
            // page changes size: each one walks the art in Rust, and a window drag moves the
            // layout on every frame (the author's resize lag, 01.12.2026). They keep their last
            // values meanwhile and read once, when the size rests.
            property bool sizing: false
            function sized() {
                sizing = true
                sizeRest.restart()
            }
            onWidthChanged: sized()
            onHeightChanged: sized()
            Timer {
                id: sizeRest
                interval: Theme.sizeRestDelay
                onTriggered: page.sizing = false
            }
            // A reading is asked only while the page shows and its size rests.
            readonly property bool reads: detail.visible && !sizing

            // Page layout (px). The margins and the panes are the shared ones (kit PaneLayout):
            // the tabs are the flexible primary pane, the ledger the fixed supporting pane
            // beside it (below the tabs when the primary pane would get too narrow), and at
            // extra-large each tab divides into two columns (GameTabs).
            PaneLayout {
                id: panes
                windowWidth: detail.shell ? detail.shell.width : 0
                pageWidth: page.width
                supporting: true
                divisible: true
            }
            readonly property real side: panes.margin
            // 70 % of the height, but never so tall that the tabs fall to the bottom of a tall
            // window's first screen, and leaving Theme.heroBelowRoom under it for the tabs, the
            // first words of About and the top of its carousel (the author, 05.12.2026).
            readonly property real heroH: Math.round(Math.max(300, Math.min(height * 0.70, Theme.heroMaxHeight,
                                                                            height - Theme.heroBelowRoom)))
            readonly property real infoW: Math.round(Math.min(560, width * 0.42))
            readonly property real logoW: Math.round(Math.min(440, width * 0.32))
            // A lower hero (a short window, Theme.heroBelowRoom) has a smaller logo: it stays a
            // spacer clear of the back button above it (the buttons and the meta line stand under
            // it, after Theme.gameLogoGap and Theme.gameMetaGap). The title in words keeps to the
            // same box (titleText), so it never runs under the button either.
            readonly property real logoH: Math.round(Math.max(64, Math.min(180, height * 0.19,
                infoBottom - (Theme.gameLogoGap + actions.height + noteH + Theme.gameMetaGap + meta.height) - logoFreeTop)))
            // The line under Play that says why there is no Download, when it shows.
            readonly property real noteH: installNote.visible ? installNote.height : 0
            // Where the column of the logo, the buttons and the meta line ends on the art.
            readonly property real infoBottom: Math.round(heroH * Theme.gameInfoBottom)
            // The top of the room a logo has on the art: a spacer below the back button.
            readonly property real logoFreeTop: topBar.backButton.y + topBar.backButton.height + Theme.space200
            // A logo the store sets somewhere else than the page's own place (bottom left, above
            // Play) stands on the art by itself, centred across it: at the top of its room, in
            // the middle or at the bottom, above the buttons (Steam's logo_position).
            readonly property bool logoFree: logoBox.logoShown
                                             && ["upper_center", "center_center", "bottom_center"].indexOf(detail.logoPin) >= 0
            // Above Play by the logo's gap: where the column without the logo starts (worked out
            // as the column stacks, not read from it, so it holds before the column's next
            // layout too).
            readonly property real logoFreeBottom: infoBottom - (actions.height + noteH + Theme.gameMetaGap + meta.height) - Theme.gameLogoGap
            readonly property point logoFreeAt: Qt.point(
                Math.round((width - logoBox.width) / 2),
                Math.round(detail.logoPin === "upper_center" ? logoFreeTop
                           : detail.logoPin === "bottom_center" ? logoFreeBottom - logoBox.height
                           : logoFreeTop + (logoFreeBottom - logoFreeTop - logoBox.height) / 2))
            readonly property real ledgerW: panes.supportingWidth
            // The light theme's art is a dark island: it ends in its own rounded edge instead of
            // fading into the light page, and what stands on it is light, as in the dark theme
            // (the author, 25.11.2026: store logos are drawn for dark art, and a fade into white
            // reads as fog).
            readonly property bool island: !Theme.dark
            // 0 in the dark theme, 1 on the island: everything that differs between the two
            // moves with the theme's own colours on the same spring, so switching the theme
            // slides and blends instead of jumping (the author saw it flicker, 25.11.2026).
            readonly property real islandT: islandSpring.value
            Spring {
                id: islandSpring
                motion: "effectsSlow"
                epsilon: 0.001
                target: page.island ? 1 : 0
            }
            // The tabs: clear of the meta line, and low enough that the art has faded out behind
            // the ledger beside them (text over the art's last details read badly); on the
            // island, below the art.
            readonly property real tabsTop: Math.round(Math.max(heroH * Theme.gameInfoBottom + 36,
                                                                detail.lerp(heroH * 0.95, heroH + 28, islandT) - 9))
            // The ledger on the tabs' line: its first row's words level with the tabs' labels
            // (the tab row is 48 high, a ledger row 30). It started higher in the dark theme,
            // beside the art (the design review, 06.12.2026).
            readonly property real ledgerTop: tabsTop + (48 - ledger.rowH) / 2
            // The ledger reflowed: under the tabs' content, one spacer below it.
            readonly property real ledgerBelowY: Math.round(tabsTop + tabsLoader.height + panes.spacer)
            // The top bar's surface comes in just before the page's own content (the tabs, the
            // ledger) reaches it: the hero's words and buttons go up with the art and fade out
            // under the top edge as before, and the art keeps the top while it is there (the
            // author, 04.12.2026: no bar over the art). The bar comes when the hero has gone.
            readonly property real barFrom: Math.min(tabsTop, ledger.restY) - Theme.topBarHeight - Theme.space300
            // The hero's Play has gone under the top bar: the bar's own Play comes in.
            readonly property bool playGone: info.y + actions.y + playButton.height - scroller.contentY < Theme.topBarHeight
            // What scrolls into view, and what sticks, keeps this far from the page's top: under
            // the top bar, one spacer below it.
            readonly property real clearTop: Theme.topBarHeight + Theme.space300
            // A reflow moves the ledger to its new place on a spring (at once with less
            // motion); any other change of the layout (the window's width) it simply follows.
            Spring {
                id: reflowX
                motion: "spatialDefault"
                epsilon: 0.5
            }
            Spring {
                id: reflowY
                motion: "spatialDefault"
                epsilon: 0.5
            }
            Connections {
                target: panes
                function onSideBySideChanged() {
                    if (Theme.reducedMotion || !detail.open) {
                        reflowX.snap()
                        reflowY.snap()
                        return
                    }
                    const besideX = panes.contentRight - panes.fixedWidth, belowX = panes.contentX
                    const dx = panes.sideBySide ? belowX - besideX : besideX - belowX
                    const dy = panes.sideBySide ? page.ledgerBelowY - page.ledgerTop : page.ledgerTop - page.ledgerBelowY
                    reflowX.from(dx + reflowX.value)
                    reflowY.from(dy + reflowY.value)
                }
            }

            // The colours of what stands on the art: the dark theme's (in either theme, the
            // light island is dark art too); on the island over light art (snow, a yellow
            // city), the light theme's dark text with a light veil instead, whichever needs the
            // weaker veil (src/hero_shade.rs; white text there needed a grey veil that read as
            // a dirty box, the author, 25.11.2026). A clear margin keeps it from flipping.
            readonly property color inkLight: Theme.darkContentSurface
            readonly property color inkLightQuiet: Theme.darkContentSurfaceVariant
            readonly property color inkDark: Theme.contentSurface
            readonly property color inkDarkQuiet: Theme.contentSurfaceVariant
            readonly property bool darkInk: island && veilDarkInk + 0.1 < veilLightInk
            readonly property real inkT: inkSpring.value
            Spring {
                id: inkSpring
                motion: "effectsSlow"
                epsilon: 0.001
                target: page.darkInk ? 1 : 0
            }
            function mixColour(a, b, t) {
                return Qt.rgba(a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t, a.b + (b.b - a.b) * t, 1)
            }
            readonly property color onArt: mixColour(inkLight, inkDark, inkT)
            readonly property color onArtQuiet: mixColour(inkLightQuiet, inkDarkQuiet, inkT)
            // The art's corners: the page's at the top, and on the island its own at the bottom.
            readonly property real artCornerTL: Theme.cornerExtraLarge
            readonly property real artCornerBottom: Theme.cornerExtraLarge * islandT

            // The logo, sized by its area rather than by a fixed width: its transparent margins
            // cut off (Backend.logoTrim, the drawn part and the picture's aspect), then as big as
            // the reference logo's area, within the limits; its bottom stays on the line above
            // the buttons. Until the margins are known, the whole picture counts.
            readonly property var logoTrim: detail.game && detail.backend.logoTrimId === detail.game.gameId
                                            ? detail.backend.logoTrim(detail.game.gameId) : []
            readonly property var logoFit: {
                const t = logoTrim, known = t.length === 5
                const fx = known ? t[2] - t[0] : 1, fy = known ? t[3] - t[1] : 1
                const aspect = known ? t[4]
                                     : (logoImage.implicitHeight > 0 ? logoImage.implicitWidth / logoImage.implicitHeight : 2)
                const ratio = Math.max(0.05, fx * aspect / Math.max(0.001, fy))
                let w = Math.sqrt(Theme.gameLogoArea * ratio), h = w / ratio
                // No taller than the hero leaves room for (page.logoH: a low hero, a small logo),
                // and no larger than the box the store gives it, if it gives one (its share of
                // the hero's box, the area the art is cropped to fill, as Steam measures it;
                // 100 % is the whole box).
                const boxW = detail.logoWidthPct > 0 ? width * detail.logoWidthPct / 100 : Infinity
                const boxH = detail.logoHeightPct > 0 ? heroH * detail.logoHeightPct / 100 : Infinity
                const k = Math.min(1, Math.min(Theme.gameLogoMaxWidth, width * 0.45, boxW) / w,
                                   Math.min(Theme.gameLogoMaxHeight, logoH, boxH) / h)
                w *= k
                h *= k
                return { w: Math.round(w), h: Math.round(h), fx: fx, fy: fy, x0: known ? t[0] : 0, y0: known ? t[1] : 0 }
            }

            // ---- the spot under the logo, the buttons and the meta line (fades below)
            // Their box on the hero. The spot is a soft shade that grows out of the hero's
            // leading bottom corner, as the art's own light falls off there: its core an ellipse
            // centred on that corner, its radii a little past the box's far corner (the box padded
            // by Theme.heroSpotPad, the radii Theme.heroSpotReach of that), its soft edge beyond.
            // An ellipse around the text itself floated on the art as a dark blot, which read as
            // dirt on light art (the design review, 06.12.2026).
            readonly property rect infoBox: Qt.rect(info.x, info.y, Math.max(logoFree ? 0 : logoBox.width, actions.width, meta.width), info.height)
            readonly property point spotCentre: Qt.point(0, heroH)
            readonly property size spotHalf: Qt.size(
                Math.max(1, (infoBox.x + infoBox.width + Theme.heroSpotPad) * Theme.heroSpotReach),
                Math.max(1, (heroH - infoBox.y + Theme.heroSpotPad) * Theme.heroSpotReach))
            // The art as painted (cropped to fill the hero): its size and its top-left corner.
            readonly property real artW: Math.max(1, heroImage.paintedWidth)
            readonly property real artH: Math.max(1, heroImage.paintedHeight)
            readonly property real artX: (hero.width - artW) / 2
            readonly property real artY: (hero.height - artH) / 2
            // The art is only known while it is shown as decoded (not loaded yet, a trailer over
            // it, the blurred cover in its place: unknown).
            readonly property bool artSampled: detail.game !== null && heroImage.status === Image.Ready
                                               && detail.backend.heroSampleId === detail.game.gameId
            // How strong the spot's veil must be for the page's own text on the art to read
            // (src/hero_shade.rs): the meta line, and the title when there is no logo (a logo is
            // drawn for its art, and keeps its shadow). For light text under a dark veil, and
            // on the island for dark text under a light one (see darkInk).
            readonly property real veilNeed: darkInk ? veilDarkInk : veilLightInk
            // With the colours where a theme switch lands, not as they blend: worked out per
            // frame of the blend, the veil swelled into a dark ellipse for a moment (the
            // author, 25.11.2026).
            readonly property real veilLightInk: reads ? shadeFor(Theme.settled("contentSurfaceVariant", true),
                                                                  Theme.settled("surface", true))
                                                       : heldLightInk
            readonly property real veilDarkInk: !island ? 1
                                                : reads ? shadeFor(Theme.settled("contentSurfaceVariant", false),
                                                                   Theme.settled("surface", false))
                                                : heldDarkInk
            // The last readings, kept while `reads` is off (a closed page starts from none).
            property real heldLightInk: 0
            property real heldDarkInk: 0
            property real heldBlur: 0
            property var heldHalo: [0, 0]
            onVeilLightInkChanged: heldLightInk = detail.visible ? veilLightInk : 0
            onVeilDarkInkChanged: heldDarkInk = detail.visible ? veilDarkInk : 0
            onBlurNeedChanged: heldBlur = detail.visible ? blurNeed : 0
            // Only a fresh reading is held: while `reads` is off the halo *is* the held one, and
            // holding it again would set off its own binding once more (a new array every time,
            // so "changed" every time: the binding loop the author's log was full of).
            onLogoHaloChanged: {
                if (!detail.visible)
                    heldHalo = [0, 0]
                else if (reads)
                    heldHalo = logoHalo
            }
            function shadeFor(text, veilColour) {
                const g = detail.game
                if (!g)
                    return 0
                let box = Qt.rect(info.x + meta.x, info.y + meta.y, meta.width, meta.height)
                if (titleText.visible) {
                    const top = logoBox.y + titleText.y + titleText.height - titleText.contentHeight
                    const left = Math.min(box.x, logoBox.x)
                    box = Qt.rect(left, top, Math.max(box.x + box.width, logoBox.x + titleText.contentWidth) - left,
                                  box.y + box.height - top)
                }
                const c = spotCentre, r = spotHalf
                // The bottom fade where it settles (on the island: none).
                const geometry = [(box.x - artX) / artW, (box.y - artY) / artH,
                                  (box.x + box.width - artX) / artW, (box.y + box.height - artY) / artH,
                                  (c.x - artX) / artW, (c.y - artY) / artH,
                                  r.width / artW, r.height / artH, Theme.heroSpotEdge,
                                  box.y / fades.height, (box.y + box.height) / fades.height,
                                  island ? 2 : 0.5, island ? 3 : 0.97]
                return detail.backend.heroShade(g.gameId, geometry, text, veilColour,
                                                Theme.settled("surface", !island), artSampled && heroVideo.shown < 0.01)
            }
            // A halo behind the logo when it is lost on its art in a way no blur helps (a black
            // logo on a dark art): light behind a dark logo, dark behind a light one
            // (src/hero_shade.rs logo_halo). [strength, 1 for light].
            readonly property var logoHalo: {
                if (!reads)
                    return detail.visible ? heldHalo : [0, 0]
                const g = detail.game
                if (!g || !logoBox.logoShown || !artSampled || logoTrim.length !== 5)
                    return [0, 0]
                const x = logoBox.x, y = logoBox.y
                const h = detail.backend.logoHalo(g.gameId, [(x - artX) / artW, (y - artY) / artH,
                                                             (x + logoBox.width - artX) / artW, (y + logoBox.height - artY) / artH])
                return h.length === 2 ? h : [0, 0]
            }
            // How much of the spot is the blurred art: only for art crowded with small sharp
            // details behind the logo and buttons (most art is left exactly as it is, the
            // author: a beautiful cover must not be blurred). A trailer keeps its art's value.
            readonly property real blurNeed: {
                if (!reads)
                    return detail.visible ? heldBlur : 0
                const g = detail.game
                if (!g || !fades.shaders || !artSampled)
                    return 0
                const b = infoBox
                const busy = detail.backend.heroBusy(g.gameId, [(b.x - artX) / artW, (b.y - artY) / artH,
                                                                (b.x + b.width - artX) / artW, (b.y + b.height - artY) / artH])
                return Math.max(0, busy)
            }

            Surface {
                anchors.fill: parent
                role: "surface"
                radius: Theme.cornerExtraLarge
            }

            // ---- everything that scrolls: the header, the ledger and the tabs, moved up by
            // `contentY`. Not a Flickable: an item that takes the pointer would stop the header
            // from dragging the window (WindowFrame), so the wheel comes from the page's own
            // mouse area underneath (wheel()), gliding on a spring as the settings page does,
            // and a control that takes the keyboard focus scrolls into view. A short page does
            // not scroll at all.
            Item {
                id: scroller
                anchors.fill: parent
                property real contentY: 0
                readonly property real contentWidth: width
                // Where the content ends; with the snackbar's room under it once it reaches the
                // page's bottom.
                readonly property real body: Math.max(tabsLoader.y + tabsLoader.height + page.side,
                                                      ledger.restY + ledger.height + page.side)
                readonly property real contentHeight: Math.max(height, body + detail.bottomInset)
                readonly property bool interactive: contentHeight > height + 0.5
                readonly property alias contentItem: scrolled
                // Shorter content (another tab): stay within it.
                onContentHeightChanged: {
                    const end = Math.max(0, contentHeight - height)
                    if (contentY > end) {
                        glide.stop()
                        contentY = end
                    }
                }

                Item {
                    id: scrolled
                    y: -scroller.contentY
                    width: scroller.width
                    height: scroller.contentHeight

                    // ---- the header: the hero art (or what stands in for it), the trailer over it,
                    // and the fades into the page.
                    Item {
                        id: hero
                        width: page.width
                        height: page.heroH

                        // The art and the trailer: the spot's blur reads them as one picture.
                        Item {
                            id: media
                            anchors.fill: parent

                            RoundClip {
                                anchors.fill: parent
                                topLeftRadius: page.artCornerTL
                                topRightRadius: Theme.cornerExtraLarge
                                bottomLeftRadius: page.artCornerBottom
                                bottomRightRadius: page.artCornerBottom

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
                                    // its colours. Not a card drawn for a game without one: the colours
                                    // under it are its palette's already.
                                    Image {
                                        id: coverField
                                        anchors.fill: parent
                                        readonly property bool wanted: detail.detailsKnown && detail.game !== null
                                                                       && detail.game.cover.startsWith("file:")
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
                            active: detail.settledOpen && !detail.covered
                            topLeftRadius: page.artCornerTL
                            topRightRadius: Theme.cornerExtraLarge
                            bottomLeftRadius: page.artCornerBottom
                            bottomRightRadius: page.artCornerBottom
                        }
                        }

                        // Over the art, in one dithered pass (kit/shaders/herofade.frag): the spot under the
                        // logo, the buttons and the meta line (the art blurred, only where it is crowded
                        // with detail, and a veil only as dark as the text needs; src/hero_shade.rs), and
                        // the bottom fade into exactly the page's colour (none on the light theme's
                        // island). One screen pixel wider than the art on each side, so no edge of the
                        // art can show beside it while the window moves.
                        Item {
                            id: fades
                            readonly property color end: detail.containerColor
                            // Dark under light text, the page's own colour under dark text.
                            readonly property color veilColor: page.mixColour(Theme.darkSurface, end, page.inkT)
                            // On the island the fade slides down past the art's edge and is gone.
                            readonly property real bottomFrom: detail.lerp(0.5, 2, page.islandT)
                            readonly property real bottomTo: detail.lerp(0.97, 3, page.islandT)
                            readonly property real veil: veilSpring.value
                            readonly property real blur: blurSpring.value
                            // The software renderer (the smoke test's, a computer without a GPU) draws no
                            // shaders: there, the bottom fade as a plain gradient, and no spot.
                            readonly property bool shaders: GraphicsInfo.api !== GraphicsInfo.Software
                            x: -1
                            width: parent.width + 2
                            height: parent.height + 1

                            Spring {
                                id: veilSpring
                                motion: "effectsDefault"
                                epsilon: 0.002
                                target: page.veilNeed
                            }
                            Spring {
                                id: blurSpring
                                motion: "effectsDefault"
                                epsilon: 0.002
                                target: page.blurNeed
                            }

                            // The art and the trailer under the spot, to the end of its soft edge, mipmapped: the
                            // shader's blur samples a deep level. Drawn only while there is a blur.
                            ShaderEffectSource {
                                id: spotSource
                                readonly property rect area: {
                                    const e = Theme.heroSpotEdge
                                    const cx = page.spotCentre.x, cy = page.spotCentre.y
                                    const hx = page.spotHalf.width * e, hy = page.spotHalf.height * e
                                    const x0 = Math.max(0, Math.floor(cx - hx)), y0 = Math.max(0, Math.floor(cy - hy))
                                    const x1 = Math.min(hero.width, Math.ceil(cx + hx))
                                    const y1 = Math.min(hero.height, Math.ceil(cy + hy))
                                    return Qt.rect(x0, y0, Math.max(1, x1 - x0), Math.max(1, y1 - y0))
                                }
                                width: area.width
                                height: area.height
                                sourceItem: media
                                sourceRect: area
                                live: fades.shaders && fades.blur > 0.005
                                mipmap: true
                                hideSource: false
                                visible: false
                            }

                            ShaderEffect {
                                anchors.fill: parent
                                visible: fades.shaders
                                property color fadeColor: fades.end
                                property color veilColor: fades.veilColor
                                property var spotTex: spotSource
                                // In this item's units: it starts one pixel left of the art.
                                property vector4d spotRect: Qt.vector4d(spotSource.area.x + 1, spotSource.area.y,
                                                                        spotSource.area.width, spotSource.area.height)
                                property size size: Qt.size(width, height)
                                property point spotCenter: Qt.point(page.spotCentre.x + 1, page.spotCentre.y)
                                property size spotHalf: page.spotHalf
                                property real spotEdge: Theme.heroSpotEdge
                                property real blur: fades.blur
                                property real veil: fades.veil
                                // One texel of spotTex (its texture is the area in device pixels).
                                property size spotTexel: Qt.size(1 / Math.max(1, spotSource.area.width * Screen.devicePixelRatio),
                                                                 1 / Math.max(1, spotSource.area.height * Screen.devicePixelRatio))
                                property real lod: Theme.heroSpotBlurLod
                                property real bottomFrom: fades.bottomFrom
                                property real bottomTo: fades.bottomTo
                                // The art's rectangle (one pixel in from this item's left) and its
                                // corners, as its RoundClip has them: the shader keeps within them.
                                property vector4d artRect: Qt.vector4d(1, 0, hero.width, hero.height)
                                property vector4d artRadii: Qt.vector4d(page.artCornerBottom, Theme.cornerExtraLarge,
                                                                        page.artCornerBottom, page.artCornerTL)
                                fragmentShader: "qrc:/qt/qml/Asobia/Kit/shaders/herofade.frag.qsb"
                            }

                            // Without shaders: the bottom fade, undithered (its stops follow the
                            // shader's smoothstep).
                            Rectangle {
                                visible: !fades.shaders && !page.island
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
                            // In the art's bottom trailing corner, one page margin in from its
                            // right and bottom edges, in either theme: inside the light theme's
                            // island (a place under the ledger's top let it hang over the island's
                            // rounded edge, the author 04.12.2026) and above the ledger beside it.
                            // It scrolls away with the art.
                            x: Math.round(panes.contentRight - width)
                            y: Math.round(page.heroH - panes.margin - height)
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

                    // The logo, or the title in words. Nothing until `game.get` answered, so the
                    // title never flashes before the logo. In its slot of the column above Play,
                    // or where the store sets it on the art (page.logoFree, page.logoFreeAt).
                    // Declared before the column: it is the page's heading, and a screen reader
                    // reads the page's items in this order (Play came first when it was after).
                    Item {
                        id: logoBox
                        x: page.logoFree ? page.logoFreeAt.x : info.x + logoSlot.x
                        y: page.logoFree ? page.logoFreeAt.y : info.y + logoSlot.y
                        width: logoShown ? page.logoFit.w : page.logoW
                        height: logoShown ? page.logoFit.h : page.logoH
                        opacity: riseLogo.value
                        transform: Translate { y: (detail.plain ? 0 : Theme.openRiseLogo) * (1 - riseLogo.value) }
                        readonly property bool logoShown: detail.logo !== "" && logoImage.status !== Image.Error

                        // The whole picture, placed so that its drawn part fills the box.
                        Image {
                            id: logoImage
                            x: -page.logoFit.x0 * width
                            y: -page.logoFit.y0 * height
                            width: page.logoFit.w / page.logoFit.fx
                            height: page.logoFit.h / page.logoFit.fy
                            source: detail.logo
                            fillMode: Image.Stretch
                            asynchronous: true
                            visible: logoBox.logoShown && status === Image.Ready
                            // A soft shadow keeps a logo's edge on any art; a logo lost on its art gets
                            // a wide halo of the other brightness instead (page.logoHalo).
                            readonly property real halo: haloSpring.value
                            readonly property bool lightHalo: page.logoHalo[1] > 0.5
                            Spring {
                                id: haloSpring
                                motion: "effectsDefault"
                                epsilon: 0.005
                                target: page.logoHalo[0]
                            }
                            layer.enabled: visible
                            layer.effect: MultiEffect {
                                shadowEnabled: true
                                shadowColor: logoImage.lightHalo && logoImage.halo > 0.01 ? page.onArt : Theme.shadow
                                shadowOpacity: detail.lerp(0.55, 0.95, logoImage.halo)
                                shadowBlur: detail.lerp(0.5, 1, logoImage.halo)
                                shadowScale: detail.lerp(1, 1.04, logoImage.halo)
                                shadowVerticalOffset: detail.lerp(2, 0, logoImage.halo)
                            }
                            Accessible.role: Accessible.Heading
                            Accessible.name: detail.game ? detail.game.name : ""
                        }
                        // The title in words fills the logo's box and no more: its size follows
                        // the window's width, and where two lines of it would not fit the box
                        // (a low hero), it shrinks until they do. It grew upwards out of the box
                        // before and ran under the back button (the design review, 06.12.2026).
                        M3Text {
                            id: titleText
                            anchors.fill: parent
                            visible: detail.detailsKnown && !logoBox.logoShown
                            role: "displayLarge"
                            sizeOverride: Math.round(Math.max(Theme.gameTitleMinSize, Math.min(Theme.gameTitleMaxSize, page.width * 0.045)))
                            fontSizeMode: Text.Fit
                            minimumPixelSize: Theme.gameTitleFitMinSize
                            weight: Theme.weightGameTitle
                            widthAxis: 112
                            text: detail.game ? detail.game.name : ""
                            color: page.onArt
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

                    // ---- on the art, at the left: logo, actions, meta line. Bottom-aligned at the
                    // lower part of the header.
                    Column {
                        id: info
                        x: panes.contentX
                        y: page.infoBottom - height
                        width: page.infoW
                        spacing: 0

                        // The logo's place in the column. The logo itself (logoBox, above) stands
                        // here unless the store sets it elsewhere on the art (page.logoFree).
                        Item {
                            id: logoSlot
                            width: page.logoFree ? 0 : logoBox.width
                            height: page.logoFree ? 0 : logoBox.height
                        }

                        Item { width: 1; height: page.logoFree ? 0 : Theme.gameLogoGap }

                        // Play (or Download), then the folder.
                        Row {
                            id: actions
                            spacing: 12
                            opacity: riseActions.value
                            transform: Translate { y: (detail.plain ? 0 : Theme.openRiseActions) * (1 - riseActions.value) }

                            // Play, Download, Connect Epic, Try again, or the job itself: one
                            // pill that changes, never hides (the install UI's plan 3.4). Pressed
                            // during a job it opens the downloads; the pause is the button beside
                            // it, so a second click after Download breaks nothing.
                            PlayPill {
                                id: playButton
                                // A failure that only waits for the player (the games' switch off,
                                // the disk full midway) offers its fix as a plain filled pill.
                                mode: detail.pillMode === "fix" ? "download" : detail.pillMode
                                actionIcon: detail.fixIcon
                                label: detail.pillLabel
                                playIcon: Format.playIcon(detail.playState, true)
                                progress: Format.jobProgress(detail.job)
                                tick: detail.jobTick
                                waiting: detail.jobWaiting
                                tone: "art"
                                contentArt: page.onArt
                                // Off (and out of the Tab order) when there is no Download to
                                // offer, or a game that cannot start yet: the line below says why.
                                enabled: (detail.pillMode !== "download" && detail.pillMode !== "play")
                                         || detail.installBlock === ""
                                accessibleName: detail.pillMode === "job"
                                                //% "Open downloads. “%1”: %2"
                                                ? qsTrId("game.pill.open_downloads").arg(detail.game ? detail.game.name : "").arg(label)
                                                : label
                                Accessible.description: installNote.visible ? installNote.text
                                                        : jobNoteText.visible ? jobNoteText.text : ""
                                onClicked: detail.pillPressed()
                            }
                            // One look for every round button beside the pill, tonal: it reads on
                            // light and dark art alike (the design review, 12.12.2026: the art's
                            // see-through ones beside tonal ones looked like two kinds).
                            // The job's pause (or resume) and stop, only while it is on (an
                            // uninstall whose files already go ends by itself: none). Pressed, they
                            // wait (off) until the job's state moves.
                            IconButton {
                                id: jobPause
                                anchors.verticalCenter: parent.verticalCenter
                                visible: detail.jobStoppable
                                enabled: !detail.jobWaits
                                size: Theme.space700
                                variant: "tonal"
                                icon: detail.jobCanPause ? "pause" : "download"
                                tip: detail.jobCanPause
                                     //% "Pause"
                                     ? qsTrId("downloads.pause")
                                     //% "Resume"
                                     : qsTrId("downloads.resume")
                                onClicked: if (detail.job) detail.shell.controlJob(detail.jobCanPause ? "pause" : "resume", detail.job)
                            }
                            IconButton {
                                id: jobStop
                                anchors.verticalCenter: parent.verticalCenter
                                visible: detail.jobStoppable
                                enabled: !detail.jobWaits
                                size: Theme.space700
                                variant: "tonal"
                                icon: "close"
                                //% "Stop"
                                tip: qsTrId("downloads.stop")
                                onClicked: if (detail.job) detail.shell.controlJob("cancel", detail.job)
                            }
                            // No saves or mods button here (the author, 03.12.2026): the saves have
                            // their own tab under the hero, mods come later. The folder stays, for a
                            // game that is installed: a game that is not has no folder to show.
                            IconButton {
                                id: folderButton
                                anchors.verticalCenter: parent.verticalCenter
                                visible: detail.shell.installedNow(detail.game)
                                size: Theme.space700
                                variant: "tonal"
                                icon: "folder_open"
                                //% "Game folder"
                                tip: qsTrId("game.folder")
                                onClicked: detail.shell.openFolder(detail.game)
                            }
                            // The same menu as the card's (parts/GameMenu.qml): hide, saves, check
                            // files, delete from the disk. Only where the daemon has the actions.
                            IconButton {
                                id: menuButton
                                anchors.verticalCenter: parent.verticalCenter
                                visible: detail.backend.canGameActions && detail.game !== null
                                size: Theme.space700
                                variant: "tonal"
                                icon: "more_vert"
                                //% "More"
                                tip: qsTrId("game.more")
                                onClicked: detail.shell.gameMenu.showForPage(detail.game, menuButton,
                                                                            menuButton.width / 2, menuButton.height)
                            }
                        }

                        // Under the pill during a job: "12.9 GB of 38.1 GB · 18 MB/s · about 24
                        // min" (no time for the first Theme.etaSettle); after a failure why, in
                        // plain words.
                        // While it shows, it takes the place of the play time below (the gap and
                        // the line), at least as tall: the column keeps its height, so the logo
                        // and the pill stay where they are when a job starts and ends (the design
                        // review, 12.12.2026: the pill jumped 32 px under the pointer).
                        M3Text {
                            id: jobNoteText
                            visible: text !== "" && !installNote.visible
                            height: Math.max(implicitHeight, metaGap.height + meta.implicitHeight)
                            // The whole column's width (left aligned): its height then follows
                            // the text alone, and the logo's room (page.logoH) reads it safely.
                            width: page.infoW
                            topPadding: Theme.space150
                            role: "bodyMedium"
                            color: page.onArtQuiet
                            wrapMode: Text.Wrap
                            opacity: riseActions.value
                            font.features: ({ "tnum": 1 })
                            text: detail.jobNote
                        }

                        // Why there is no Download (protocol 1.15), in plain words.
                        M3Text {
                            id: installNote
                            visible: detail.installBlock !== ""
                            width: Math.min(implicitWidth, page.infoW)
                            topPadding: Theme.space150
                            role: "bodyMedium"
                            color: page.onArtQuiet
                            wrapMode: Text.Wrap
                            opacity: riseActions.value
                            text: Format.installBlockText(detail.installBlock)
                        }
                        // Signing in to Epic happens in the settings: one press away from the
                        // note that asks for it.
                        Button {
                            id: signInButton
                            visible: detail.installBlock === "sign_in"
                            variant: "text"
                            icon: "settings"
                            label: qsTrId("nav.settings")
                            opacity: riseActions.value
                            onClicked: detail.shell.openSettings()
                        }

                        Item {
                            id: metaGap
                            width: 1
                            height: Theme.gameMetaGap
                            visible: !jobNoteText.visible
                        }

                        // Time played and when (the job's line stands in its place meanwhile).
                        Row {
                            id: meta
                            visible: !jobNoteText.visible
                            spacing: 10
                            opacity: riseActions.value
                            transform: Translate { y: (detail.plain ? 0 : Theme.openRiseActions) * (1 - riseActions.value) }
                            M3Text {
                                role: "bodyLarge"
                                emphasized: true
                                color: page.onArt
                                text: detail.playtime > 0
                                      //% "%1 played"
                                      ? qsTrId("card.played").arg(Format.playtime(detail.playtime))
                                      //% "Not launched yet"
                                      : qsTrId("card.never_launched")
                            }
                            M3Text {
                                visible: lastPlayedText.visible
                                role: "bodyLarge"
                                color: page.onArtQuiet
                                text: "·"
                                Accessible.ignored: true
                            }
                            M3Text {
                                id: lastPlayedText
                                visible: detail.lastPlayed > 0
                                role: "bodyLarge"
                                color: page.onArtQuiet
                                text: Format.lastPlayedLine(detail.lastPlayed)
                            }
                        }
                    }

                    // ---- the ledger: what Asobia knows of the game, in short lines with thin rules
                    // between the groups. Groups without data are left out.
                    Column {
                        id: ledger
                        x: panes.supportingX
                        // Where it rests (beside the tabs, or below them).
                        readonly property real restY: panes.sideBySide ? page.ledgerTop : page.ledgerBelowY
                        // Beside History, it sticks under the top bar while the sessions scroll
                        // (the design review, 06.12.2026: scrolled, the list stood alone as a
                        // narrow strip with empty sides), but never past the end of the tab.
                        readonly property bool sticks: panes.sideBySide && detail.shownTab === "history"
                        readonly property real stuck: sticks ? Math.max(0, Math.min(scroller.contentY + page.clearTop - restY,
                                                                                    page.tabsTop + tabsLoader.height - height - restY))
                                                             : 0
                        y: restY + stuck
                        width: page.ledgerW
                        spacing: 0
                        opacity: riseLedger.value
                        transform: [
                            Translate { y: (detail.plain ? 0 : Theme.openRiseLedger) * (1 - riseLedger.value) },
                            Translate { x: reflowX.value; y: reflowY.value }
                        ]
                        readonly property real rowH: 30
                        // Beside the tabs: the accounts that fit above the page's bottom margin
                        // (the rest as "+N"). Below them, the page scrolls to all of them.
                        readonly property int accountRoom: !panes.sideBySide ? Math.max(1, detail.accounts.length)
                                                           : Math.max(1, Math.floor((page.height - page.side - restY
                                                                                     - (savesGroup.visible ? savesGroup.height : 0)
                                                                                     - 2 * rowH - 40) / rowH) - 1)

                        // Below the tabs, a rule sets the ledger apart from their content.
                        LedgerRule {
                            visible: !panes.sideBySide
                        }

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
                                    avatar: modelData.avatar || ""
                                    monogram: Format.firstLetter(label)
                                    label: modelData.name !== "" ? modelData.name : qsTrId("game.account_unnamed")
                                    // One account: its time is the hero's, said once (the design
                                    // review 10.12.2026); several: each its own.
                                    value: detail.accounts.length < 2 ? ""
                                           : modelData.played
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
                                //% "Copies of the saves"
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
                                //% "%n copies"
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

                    // ---- the tabs: About, History, Saves (parts/GameTabs.qml). Made only while the
                    // page shows (a closed page keeps nothing that a resize would lay out again, and
                    // asks nothing), made a little per frame so the opening flight does not wait;
                    // they rise with the ledger.
                    Loader {
                        id: tabsLoader
                        x: panes.primaryX
                        y: page.tabsTop
                        width: panes.primaryWidth
                        active: detail.visible
                        asynchronous: true
                        opacity: riseLedger.value
                        transform: Translate { y: (detail.plain ? 0 : Theme.openRiseLedger) * (1 - riseLedger.value) }
                        sourceComponent: GameTabs {
                            backend: detail.backend
                            shell: detail.shell
                            game: detail.game
                            playState: detail.playState
                            current: detail.shownTab
                            lang: detail.tabLang
                            divided: panes.divided
                            gap: panes.spacer
                            // About's carousel: across the content (under the ledger, which
                            // it must clear), its ribbon on to the page's right edge.
                            mediaSpan: panes.contentRight - panes.primaryX
                            mediaBleed: Math.max(0, page.width - panes.contentRight)
                            asideBottom: panes.sideBySide ? page.ledgerTop + ledger.height - page.tabsTop : 0
                            viewHeight: page.height
                            onChosen: key => detail.tab = key
                            historyPeriod: detail.historyPeriod
                            onHistoryPeriodChosen: key => detail.historyPeriod = key
                            onReveal: item => page.reveal(item)
                            onAsksChanged: detail.tabAsks += 1
                            // The line under the top bar, in the tabs' coordinates.
                            stickAt: scroller.contentY + page.clearTop - page.tabsTop
                        }
                    }
                }
            }

            ScrollEnd {
                view: scroller
                body: scroller.body
                room: detail.bottomInset
            }

            // ---- scrolling by the wheel and to what takes the keyboard focus
            readonly property int wheelLines: Qt.styleHints.wheelScrollLines
            readonly property real wheelStep: wheelLines > 0 && wheelLines <= 20 ? wheelLines * Theme.wheelLine
                                                                                 : Math.max(Theme.wheelLine, height - Theme.wheelLine)
            function clampScroll(y) {
                return Math.max(0, Math.min(Math.max(0, scroller.contentHeight - scroller.height), y))
            }
            function wheel(event) {
                if (!scroller.interactive)
                    return
                if (event.pixelDelta.y !== 0) {
                    glide.stop()
                    scroller.contentY = clampScroll(scroller.contentY - event.pixelDelta.y)
                } else if (event.angleDelta.y !== 0) {
                    const from = glide.running ? glide.target : scroller.contentY
                    glideTo(from - event.angleDelta.y / 120 * wheelStep)
                }
            }
            function glideTo(y) {
                if (!glide.running) {
                    glide.value = scroller.contentY
                    glide.velocity = 0
                }
                glide.target = clampScroll(y)
                glide.kick()
            }
            Spring {
                id: glide
                motion: "scroll"
                epsilon: 0.5
                onValueChanged: if (running) scroller.contentY = page.clampScroll(value)
                onSettled: scroller.contentY = page.clampScroll(target)
            }
            // A control under the hero that takes the keyboard focus scrolls into view.
            // Only the keyboard's moves, never a click's focus or the focus coming back after
            // Alt+Tab (kit FocusReveal).
            FocusReveal {
                id: focusReveal
                active: detail.open
                onMoved: item => {
                    let inside = false
                    for (let p = item; p && !inside; p = p.parent)
                        inside = p === scroller.contentItem
                    if (inside)
                        page.reveal(item)
                }
            }
            // Glides the least that shows `item` (a part of what scrolls) with a margin; one
            // taller than the page shows its top. Also asked by a tab (History's picked day).
            function reveal(item) {
                if (!item || !scroller.interactive)
                    return
                const top = item.mapToItem(scroller.contentItem, 0, 0).y
                // Judged where the page is going, not where a glide has got to: an item in view
                // half way through a glide elsewhere was left there (History's day picked by
                // Enter right after the calendar was brought back, on a tall window).
                const at = glide.running ? glide.target : scroller.contentY
                // Its top lands under the top bar (which is in by then), one spacer below it.
                if (top - page.clearTop < at || item.height + page.clearTop + 24 > scroller.height)
                    glideTo(top - page.clearTop)
                else if (top + item.height + 24 > at + scroller.height)
                    glideTo(top + item.height + 24 - scroller.height)
            }

            // ---- the top edge while the page is scrolled: no bar (the author, 04.12.2026: the
            // art goes up to the top, as before), but what scrolls fades out under the back
            // button and the window's buttons instead of passing under them. Only the page's
            // content fades, never the art (a fade over everything washed the art out, a white
            // fog in the light theme, 03.12.2026): the art's own strip under the edge is drawn
            // again over the content, from a copy of the hero, on the page's colour where the
            // art has gone. Solid down to just below the back button, then a short fade.
            // Nothing while the page is at its top (nothing stands under the buttons then), so
            // at rest it costs nothing; the copy is the strip only. It takes the hover from
            // what fades under it, and it is no control: its empty parts still drag the window.
            Item {
                id: topEdge
                readonly property real solid: topBar.backButton.y + topBar.backButton.height + Theme.space50
                readonly property real reach: solid + Theme.space300
                // The whole time the page is scrolled: the top bar is flat, it never covers it.
                readonly property bool shown: scroller.contentY > 0.5
                width: page.width
                height: reach
                visible: shown
                HoverHandler {
                    blocking: true
                }
                Item {
                    id: edgeStrip
                    width: parent.width
                    // Without shaders (the software renderer) there is no fade: a hard edge
                    // halfway down the fade.
                    height: fades.shaders ? topEdge.reach : Math.round((topEdge.solid + topEdge.reach) / 2)
                    layer.enabled: fades.shaders
                    layer.effect: MultiEffect {
                        maskEnabled: true
                        maskSource: edgeMask
                        // The mask's alpha as it is, softened: from clear at 0 to whole at 1.
                        maskThresholdMin: 0.5
                        maskSpreadAtMin: 1
                    }
                    Rectangle {
                        anchors.fill: parent
                        color: detail.containerColor
                    }
                    ShaderEffectSource {
                        anchors.fill: parent
                        sourceItem: hero
                        sourceRect: Qt.rect(0, scroller.contentY, page.width, edgeStrip.height)
                        live: topEdge.shown
                    }
                }
                // Opaque down to `solid`, then clear by `reach`.
                Item {
                    id: edgeMask
                    width: edgeStrip.width
                    height: edgeStrip.height
                    visible: false
                    layer.enabled: fades.shaders
                    Rectangle {
                        anchors.fill: parent
                        gradient: Gradient {
                            GradientStop { position: 0; color: "black" }
                            GradientStop { position: topEdge.solid / topEdge.reach; color: "black" }
                            GradientStop { position: 1; color: "transparent" }
                        }
                    }
                }
            }

            // ---- the top bar (kit TopBar). At rest only its back button shows, floating over
            // the art at the top left on its own tonal tile (it reads on any art), its centre on
            // the window buttons' line. Once the hero has gone (page.barFrom), the game's logo on
            // a pill (its name, without a logo) and Play come in beside it, so Play is at hand
            // however far down the page is. The bar stays flat, with no surface (the author,
            // 07.12.2026: a square strip under the pane's round corners looked wrong): what
            // scrolls fades out under it (topEdge). Its empty parts still drag the window.
            TopBar {
                id: topBar
                width: page.width
                flat: true
                raised: scroller.contentY > page.barFrom
                title: detail.game ? detail.game.name : ""
                //% "Back to the library"
                backTip: qsTrId("game.back")
                trailingInset: page.side - Theme.space100 + detail.trailingInset
                onBack: detail.shell.closeDetail()
                // The logo on a pill as tall as the back button, the pill as wide as the logo
                // (the author, 07.12.2026). The pill is the back button's tonal tile in the dark
                // theme and dark in the light one: store logos are drawn for dark art (see
                // page.island). Without a logo, the name in words on the same pill.
                titleContent: [
                    Surface {
                        id: barTitle
                        readonly property bool logoShown: logoBox.logoShown && logoImage.status === Image.Ready
                        readonly property real pad: logoShown ? Theme.space200 : Theme.space250
                        readonly property real room: Math.max(0, parent ? parent.width : 0)
                        // The drawn part of the logo (page.logoFit), at most 32 high and 240 wide.
                        readonly property real ratio: page.logoFit.w / Math.max(1, page.logoFit.h)
                        readonly property real logoH: Math.min(32, Math.min(240, room - 2 * pad) / ratio)
                        readonly property real logoW: Math.round(logoH * ratio)
                        anchors.verticalCenter: parent ? parent.verticalCenter : undefined
                        height: topBar.backButton.height
                        width: Math.min(room, (logoShown ? logoW : barName.implicitWidth) + 2 * pad)
                        radius: height / 2
                        role: "secondaryContainer"
                        color: page.mixColour(Theme.secondaryContainer, Theme.darkSurface, page.islandT)
                        Item {
                            x: barTitle.pad
                            anchors.verticalCenter: parent.verticalCenter
                            width: barTitle.logoW
                            height: Math.round(barTitle.logoH)
                            clip: true
                            visible: barTitle.logoShown
                            Image {
                                x: -page.logoFit.x0 * width
                                y: -page.logoFit.y0 * height
                                width: parent.width / page.logoFit.fx
                                height: parent.height / page.logoFit.fy
                                source: barTitle.logoShown ? detail.logo : ""
                                fillMode: Image.Stretch
                                asynchronous: true
                                // Decoded at the size it is drawn (a smooth scale on load): the
                                // full logo squeezed to 32 px on the GPU came out jagged (the
                                // author, 07.12.2026). The hero's copy stays full size.
                                sourceSize.width: Math.ceil(width * Screen.devicePixelRatio)
                                sourceSize.height: Math.ceil(height * Screen.devicePixelRatio)
                            }
                        }
                        M3Text {
                            id: barName
                            x: barTitle.pad
                            anchors.verticalCenter: parent.verticalCenter
                            width: Math.max(0, barTitle.width - 2 * barTitle.pad)
                            visible: !barTitle.logoShown
                            role: "titleMedium"
                            text: topBar.title
                            elide: Text.ElideRight
                            color: page.mixColour(Theme.contentSecondaryContainer, Theme.darkContentSurface, page.islandT)
                        }
                    }
                ]
                actions: [
                    // The hero's pill again, its own size (no wider than its label needs), once
                    // the hero's has gone under the bar: the same mode, words and progress.
                    PlayPill {
                        id: barPlay
                        readonly property real shown: barPlayIn.value
                        anchors.verticalCenter: parent ? parent.verticalCenter : undefined
                        height: Theme.space500
                        minWidth: 0
                        mode: playButton.mode
                        label: playButton.label
                        playIcon: playButton.playIcon
                        progress: playButton.progress
                        tick: playButton.tick
                        waiting: playButton.waiting
                        enabled: playButton.enabled
                        accessibleName: playButton.accessibleName
                        opacity: shown
                        visible: shown > 0.01
                        onClicked: detail.pillPressed()
                        Spring {
                            id: barPlayIn
                            motion: "effectsDefault"
                            epsilon: 0.005
                            target: topBar.raised && page.playGone ? 1 : 0
                            onTargetChanged: if (Theme.reducedMotion) snap()
                        }
                    },
                    // The job's pause beside the bar's pill, as beside the hero's.
                    IconButton {
                        id: barPause
                        anchors.verticalCenter: parent ? parent.verticalCenter : undefined
                        opacity: barPlay.shown
                        visible: barPlay.visible && detail.jobStoppable
                        enabled: !detail.jobWaits
                        variant: "tonal"
                        icon: jobPause.icon
                        tip: jobPause.tip
                        onClicked: jobPause.clicked()
                    },
                    // Air between the bar's pause and the window's own buttons, so it does not
                    // read as one of them.
                    Item {
                        width: Theme.space300
                        height: 1
                        visible: barPause.visible
                    }
                ]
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
                sourceSize.width: detail.cardCoverDecode
                fillMode: Image.PreserveAspectCrop
                asynchronous: true
                scale: flyer.zoom
            }
        }
    }

    // ---- the pane's bottom corners while the page is not clipped (at rest at the top): the
    // carousel's ribbon runs on to the page's right edge and would square the pane's round
    // corner there (the author's screenshot, 05.12.2026). Each is the bit past the round
    // corner, in the window's own colour (Main.qml), as the pane's corner would leave it.
    // Clipping (moving or scrolled), the window clips its own corners.
    Repeater {
        model: [false, true]
        delegate: Shape {
            required property bool modelData
            readonly property real r: Theme.cornerExtraLarge
            x: modelData ? detail.width - r : 0
            y: detail.height - r
            width: r
            height: r
            opacity: detail.windowOpacity
            visible: clipWindow.visible && !clipWindow.clipping
            preferredRendererType: Shape.CurveRenderer
            // Drawn for the right corner, mirrored for the left.
            transform: Scale { origin.x: r / 2; xScale: modelData ? 1 : -1 }
            ShapePath {
                fillColor: Theme.surfaceContainer
                strokeColor: "transparent"
                startX: r
                startY: 0
                PathArc { x: 0; y: r; radiusX: r; radiusY: r }
                PathLine { x: r; y: r }
                PathLine { x: r; y: 0 }
            }
        }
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
        // An account's avatar (a `file:` URL) and the first letter of its name, shown round
        // before the label: the letter where there is no picture (as in the settings), so every
        // account's name starts on the same line (the design review, 06.12.2026).
        property string avatar: ""
        property string monogram: ""
        readonly property bool hasFace: avatar !== "" || monogram !== ""
        width: parent ? parent.width : 0
        height: 30
        Accessible.role: Accessible.StaticText
        Accessible.name: value !== "" ? label + ": " + value : label
        // The account's face; the name says it too.
        Rectangle {
            id: face
            visible: row.hasFace
            anchors.left: parent.left
            anchors.verticalCenter: parent.verticalCenter
            width: Theme.iconSmall
            height: Theme.iconSmall
            radius: width / 2
            antialiasing: true
            color: Theme.secondaryContainer
            M3Text {
                anchors.centerIn: parent
                visible: !picture.shown
                role: "labelSmall"
                emphasized: true
                text: row.monogram
                color: Theme.contentSecondaryContainer
                Accessible.ignored: true
            }
            RoundedImage {
                id: picture
                readonly property bool shown: status === Image.Ready
                anchors.fill: parent
                visible: row.avatar !== ""
                radius: width / 2
                source: row.avatar
                decodeWidth: Math.ceil(Theme.iconSmall)
                Accessible.ignored: true
            }
        }
        M3Text {
            anchors.left: parent.left
            anchors.leftMargin: row.hasFace ? face.width + 8 : 0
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

    // Esc (the shell's shortcut): closes an open question in a tab first (Put back in Saves);
    // false when there was none, and the shell closes the page.
    function dismiss() {
        return tabsLoader.item !== null && tabsLoader.item.dismiss()
    }
    Keys.onReturnPressed: installed ? shell.play(game) : shell.install(game)
    Keys.onEnterPressed: installed ? shell.play(game) : shell.install(game)
}
