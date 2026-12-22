import QtQuick
import QtQuick.Window
import QtQuick.Effects
import Asobia.Kit
import Asobia.App

// The headless smoke test (ASOBIA_SMOKE=1, run by scripts/smoke.ps1). Loaded by Main.qml only
// in that mode. It walks the window through one short session and exits with 0 when every
// check passed, 1 otherwise. Each check prints "PASS name" or "FAIL name" through the
// backend's log.
//
// ASOBIA_FAKE picks the fake daemon's behaviour (see src/fake_daemon.rs); some scenarios add
// their own checks before the common walk:
//   slow     filters chosen while loading are kept, a loading indicator shows meanwhile
//   fail     the failure is shown in words with Try again, and trying again works
//   hostile  titles with markup stay plain text; duplicates and junk do not break the grid
//   big      ASOBIA_FAKE_GAMES games (default 30000) arrive over many pages
// The ordinary library (normal, slow, fail) also checks the accounts of a game and their
// filter, Download on the page of a game that is not installed (the fake daemon opens
// nothing), Play through the fake daemon (src/fake_launch.rs, nothing is started: the
// question for a game whose saves are unknown, an incomplete copy, the button and the play
// time through a session), and a trailer that only the online lookup (game.trailer) gives.
Item {
    id: smoke

    required property var shell
    required property var backend

    readonly property string fake: backend.env("ASOBIA_FAKE")
    // The eleven ordinary games of the fake daemon (src/fake_daemon.rs), with their ids. Never
    // with a real daemon (ASOBIA_DAEMON=real): these checks press Download, and a real daemon
    // would open the store's download.
    readonly property bool ordinary: backend.serverName === "asobia-fake-daemon"
                                     && (fake === "" || fake === "slow" || fake === "fail")
    readonly property var page: shell.libraryView
    // A ticker line (kit Marquee, the cards' titles) with a text that cannot fit, out of sight,
    // for its own check in the first steps of the walk.
    Marquee {
        id: probeMarquee
        x: -4000
        width: 80
        role: "titleSmall"
        text: "A title far too long for its line"
    }
    property int failures: 0
    property int passes: 0
    property int step: 0
    property bool retried: false

    // The logo on the open page of Lantern Tide (a hero and a logo): in its slot above Play by
    // the logo's gap, at the column's leading edge, clear of the back button. Whatever place
    // the store gives it (game.get's logo_position) the page does not use (the author,
    // 13.12.2026). `short`: the window at its least height, where the logo's least height may be
    // more than its room; it must still stay clear of the back button and of Play.
    function checkLogoPlaces(d, short) {
        const lb = d.logoBoxItem, play = d.playButton, back = d.backButton
        const near = (a, b) => Math.abs(a - b) <= 1
        const prefix = short ? "page, short window (" + Math.round(d.height) + " px): " : "page: "
        // Play's column (its row's parent) lays itself out at the next polish: forced here, so
        // the place is measured as the frame will draw it.
        const column = play.parent.parent
        // The logo is the page's heading: a screen reader reads it before Play (the items in
        // the order of their parent's children).
        const kids = Array.from(lb.parent.children)
        if (!short)
            smoke.check("page: the logo comes before Play for a screen reader (items " + kids.indexOf(lb) + " and "
                        + kids.indexOf(column) + ")", kids.indexOf(lb) >= 0 && kids.indexOf(lb) < kids.indexOf(column))
        column.forceLayout()
        const r = lb.mapToItem(d, 0, 0, lb.width, lb.height)
        const playAt = play.mapToItem(d, 0, 0)
        const roomTop = back.mapToItem(d, 0, back.height).y + Theme.space200
        const roomBottom = playAt.y - Theme.gameLogoGap
        const backBottom = back.mapToItem(d, 0, back.height).y
        const clear = short ? r.y >= backBottom && r.y + r.height <= playAt.y
                            : r.y >= roomTop - 1 && r.y + r.height <= roomBottom + 1
        smoke.check(prefix + "the logo stands above Play at its leading edge ("
                    + Math.round(r.x) + ", " + Math.round(r.y) + ", " + Math.round(r.width) + " x " + Math.round(r.height)
                    + "; room " + Math.round(roomTop) + " to " + Math.round(roomBottom) + ", back button to "
                    + Math.round(backBottom) + ", Play at " + Math.round(playAt.x) + ", " + Math.round(playAt.y) + ")",
                    lb.visible && d.logoImage.visible && near(r.y + r.height, roomBottom) && near(r.x, playAt.x) && clear)
    }

    function check(name, ok) {
        backend.log((ok ? "PASS " : "FAIL ") + name)
        if (ok)
            passes += 1
        else
            failures += 1
    }

    // Minimise only the synthetic window. Restoring it in the same step also checks
    // that a paused render loop cannot keep the preview's decoder alive.
    function whileMinimized(inspect) {
        if (Qt.platform.pluginName !== "offscreen" || !shell.visible)
            return
        const previous = shell.visibility
        shell.showMinimized()
        try {
            check("trailers: minimising suspends video", Theme.videoSuspended)
            inspect()
        } finally {
            shell.visibility = previous
        }
    }

    // Moves the pointer to the middle of an item, so its hover handlers see it.
    function pointAt(item) {
        const p = item.mapToItem(null, item.width / 2, item.height / 2)
        backend.smokePointer(0, p.x, p.y)
    }
    // What the window frame's hit test says at the middle of an item.
    function hitOver(item) {
        const p = item.mapToItem(null, item.width / 2, item.height / 2)
        return shell.windowFrame.hitAt(p.x, p.y)
    }

    // Pixels from Backend.smokePixel (0xRRGGBB) against theme colours.
    function rgbOf(c) {
        return (Math.round(c.r * 255) << 16) | (Math.round(c.g * 255) << 8) | Math.round(c.b * 255)
    }
    function near(px, c) {
        const q = rgbOf(c)
        return px >= 0 && [16, 8, 0].every(s => Math.abs(((px >> s) & 255) - ((q >> s) & 255)) <= 3)
    }
    function hex(px) {
        return px < 0 ? "none" : "#" + px.toString(16).padStart(6, "0")
    }

    // ASOBIA_SMOKE_SHOT=<file.png>: also save what the window shows (rendered offscreen),
    // with `suffix` added before ".png".
    // The text audit of the pseudo-language (ASOBIA_LANG=pseudo, qml/TextAudit.qml): every
    // picture the walk takes is also a moment to read the window's texts, so the audit sees
    // every page and sheet the walk opens. Words that are the fake daemon's data are not the
    // window's.
    readonly property bool pseudo: backend.env("ASOBIA_LANG") === "pseudo"
    TextAudit {
        id: textAudit
        log: line => smoke.backend.log(line)
        // The fake daemon's games, accounts and store text (src/fake_daemon.rs, fake_tabs.rs),
        // programs and licenses, the languages' own names, a key hint.
        data: ["Steam", "Asobia", "Lantern Tide", "Paper Comet", "Saltwind", "Quiet Orbit", "Clockwork",
               "Hollow Bell", "Moss and Iron", "Ninth Lighthouse", "Starfall", "Ember Tide", "Kitsune", "Mori",
               "made-up", "Made-up", "Paper Lantern Works", "Adventure", "Indie", "Cozy", "Windows 1",
               "Processor", "Memory", "Graphics", "GB RAM", "LGPL", "OFL", "Apache", "FFmpeg", "Roboto",
               "Material", "Ctrl+", "English", "Espa", "Portugu", "Deutsch", "Fran"]
        dataPatterns: [/^((Mon|Tues?|Wed(nes)?|Thu(rs)?|Fri|Sat(ur)?|Sun)[a-z]*,? )?(\d{1,2} )?(Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)[a-z]*(,? \d{4})?$/,
                       /^(Mon|Tue|Wed|Thu|Fri|Sat|Sun)$/]
    }
    function auditText(state) {
        const name = state === "" ? "-main" : state
        const hard = textAudit.run(shell.contentItem, name)
        check("i18n text " + name + " (" + hard + " hard findings)", hard === 0)
    }

    function shot(suffix) {
        if (pseudo)
            auditText(suffix)
        const path = backend.env("ASOBIA_SMOKE_SHOT")
        if (path !== "")
            shell.contentItem.grabToImage(r => r.saveToFile(path.replace(/\.png$/, suffix + ".png")))
    }

    function finish() {
        backend.log("smoke " + (failures === 0 ? "ok" : "failed") + " (" + (fake || "normal") + "): "
                    + passes + " passed, " + failures + " failed")
        Qt.exit(failures === 0 ? 0 : 1)
    }

    // Nothing may hang: the whole walk has a deadline.
    readonly property alias hangGuard: hangGuard
    Timer {
        id: hangGuard
        // A guard against a hang, not a speed limit: a run takes 130 to 155 s when other builds
        // and smoke windows share the machine (22.11.2026), so 160 s cut healthy runs short.
        // The card menu, hiding and removal walks (30.11.2026) brought a healthy run to 240 s
        // on a busy machine, hence 360.
        // The settings page's walk (SmokeSettings.qml) restarts it with a guard of its own.
        // More when ASOBIA_TRAILER_CYCLES asks for more than 50 trailer cycles, or
        // ASOBIA_FAKE_ONLINE_TRAILER for a trailer of its own.
        interval: 360000 + Math.max(0, trailers.cycles - 50) * 400
                  + (backend.env("ASOBIA_FAKE_ONLINE_TRAILER") !== "" ? 60000 : 0)
        running: true
        onTriggered: {
            smoke.check("finished within " + Math.round(interval / 1000) + " s (stuck at step " + smoke.step + ")", false)
            smoke.finish()
        }
    }

    // The settings page, at the end of the walk.
    SmokeSettings {
        id: settingsWalk
        smoke: smoke
    }
    // The settings as a sheet over the screen, and the rail around an open game page, before it.
    SmokeOverlay {
        id: overlayWalk
        smoke: smoke
    }
    // The Saves page, just before it.
    SmokeSaves {
        id: savesWalk
        smoke: smoke
    }
    // Adding a game of one's own, before that.
    SmokeAddGame {
        id: addGameWalk
        smoke: smoke
    }
    // Asobia's own downloads, after adding a game.
    SmokeInstalls {
        id: installsWalk
        smoke: smoke
    }
    // The kit's parts for downloads (SmokeInstallKit.qml): their walk after the downloads'
    // walk, and their gallery (ASOBIA_PROBE=installkit).
    SmokeInstallKit {
        id: installKit
        smoke: smoke
    }
    // ASOBIA_PROBE=installui: pictures of the window's own download surfaces (cards, the game
    // page's PlayPill, menus, the deletion's question) in every state.
    SmokeInstallUi {
        id: installUi
        smoke: smoke
    }
    // ASOBIA_PROBE=downloads: the downloads' pictures in the real window (SmokeDownloads.qml).
    SmokeDownloads {
        id: downloadsShots
        smoke: smoke
    }
    // ASOBIA_PROBE=installdialog: the Download dialog, the waiting states and the Epic card.
    SmokeInstallDialog {
        id: installDialogProbe
        smoke: smoke
    }
    // ASOBIA_PROBE=covers: covers at every screen scale, on the GPU.
    SmokeCovers {
        id: coversProbe
        smoke: smoke
    }
    // The game page's tabs (About, History, Saves), before that.
    SmokeTabs {
        id: tabsWalk
        smoke: smoke
    }

    // The synthetic trailers (assets/trailers, ASOBIA_FAKE_TRAILERS) as file URLs.
    function clipUrl(name) {
        const folder = backend.env("ASOBIA_FAKE_TRAILERS").replace(/\\/g, "/").replace(/^\/+/, "")
        return folder === "" ? "" : "file:///" + folder.split("/").map(encodeURIComponent).join("/")
                                    .replace(/^([A-Za-z])%3A/, "$1:") + "/" + name
    }

    // ---- ASOBIA_PROBE=page: the game page as the GPU draws it
    //
    // The window stays hidden (as for `shapes`); with QT_QUICK_BACKEND=rhi each picture is a
    // grab of the hidden window by the real graphics API (Backend.smokeGrab), so the hero art,
    // its rounded clip, the logo's shadow, the growing window and the library's blur show as
    // they do on screen (the software renderer of the plain smoke test draws no shaders).
    // Saves ASOBIA_SMOKE_SHOT with: "-motion-1".."-motion-4" (Lantern Tide opening, dark),
    // "-page-dark", "-page-light", "-page-fallback-cover" (Quiet Orbit: a cover, no hero, no
    // logo), "-page-fallback-colour" (Hollow Bell Station: none of them), "-page-logo-no-hero"
    // (Saltwind Harbor), "-page-not-installed" (Moss and Iron), "-page-trailer-loading" (Saltwind Harbor while its
    // online trailer is pending: the loading pill; "-page-trailer-loading-light" on the light
    // theme's island), and "-less-motion-1", "-2" and
    // "-open" (the crossfade). Trailers are off meanwhile, so the art shows. The run checks
    // only that each picture was saved.
    Item {
        id: pageProbe
        property var steps: []
        property var marks: []
        property int taken: 0

        // ASOBIA_PROBE_ONLY=<name> ("-page-dark"): only that picture, then the run ends. A
        // second grab of the hidden window can come out without the Shapes (buttons, the
        // brand mark; see `shapes` above), so the pictures to keep are taken one per run.
        readonly property string only: smoke.backend.env("ASOBIA_PROBE_ONLY")
        function grab(name) {
            if (only !== "" && only !== name)
                return
            const base = smoke.backend.env("ASOBIA_SMOKE_SHOT").replace(/\.png$/, "")
            smoke.check("page probe: " + name + " saved",
                        smoke.backend.smokeGrab(base + name + ".png", 0, 0, smoke.shell.width, smoke.shell.height, 1))
            if (only !== "")
                smoke.finish()
        }
        function open(id) {
            const card = smoke.shell.cardOf(id)
            smoke.check("page probe: " + id + " on screen", card !== null)
            if (card)
                smoke.shell.openDetail(card)
        }
        function begin() {
            Theme.trailersOn = false
            Theme.feather = false
            Theme.reducedMotion = false
            Theme.setDark(true, false)
            steps = [
                400,
                () => { marks = [0.12, 0.4, 0.7, 0.95]; taken = 0; watcher.start(); open("steam-900001") },
                2000, () => grab("-page-dark"),
                () => Theme.setDark(false, false),
                700, () => grab("-page-light"),
                () => smoke.shell.closeDetail(),
                1200, () => open("local-0193a5e2-0001"),
                1600, () => grab("-page-fallback-cover"),
                () => smoke.shell.closeDetail(),
                1200, () => open("steam-900004"),
                1600, () => grab("-page-fallback-colour"),
                () => smoke.shell.closeDetail(),
                1200, () => open("steam-900005"),
                1600, () => grab("-page-logo-no-hero"),
                () => smoke.shell.closeDetail(),
                1200, () => open("steam-900003"),
                1600, () => grab("-page-not-installed"),
                () => smoke.shell.closeDetail(),
                1200, () => { Theme.trailersOn = true; open("steam-900005") },
                1100, () => grab("-page-trailer-loading"),
                // The same pill on the light theme's island: inside its rounded edge.
                () => Theme.setDark(false, false),
                500, () => grab("-page-trailer-loading-light"),
                () => Theme.setDark(true, false),
                () => { smoke.shell.closeDetail(); Theme.trailersOn = false },
                1200, () => { Theme.reducedMotion = true; open("steam-900002") },
                40, () => grab("-less-motion-1"),
                60, () => grab("-less-motion-2"),
                900, () => grab("-less-motion-open"),
                () => smoke.shell.closeDetail(),
                800, () => smoke.finish()
            ]
            next()
        }
        function next() {
            while (steps.length > 0) {
                const s = steps.shift()
                if (typeof s === "number") {
                    probePause.interval = s
                    probePause.restart()
                    return
                }
                s()
            }
        }
        Timer {
            id: probePause
            onTriggered: pageProbe.next()
        }
        // The opening's frames: a grab as soon as the window has grown past each mark.
        FrameAnimation {
            id: watcher
            running: false
            onTriggered: {
                const d = smoke.shell.gamePage
                if (pageProbe.marks.length === 0) {
                    stop()
                    return
                }
                if (d.visible && d.g >= pageProbe.marks[0]) {
                    pageProbe.taken += 1
                    smoke.backend.log("page probe: motion " + pageProbe.taken + " at g " + d.g.toFixed(3)
                                      + ", p " + d.p.toFixed(3) + ", hero zoom " + d.heroZoomNow.toFixed(3))
                    pageProbe.grab("-motion-" + pageProbe.taken)
                    pageProbe.marks = pageProbe.marks.slice(1)
                }
            }
        }
    }

    // ---- ASOBIA_PROBE=tabs: the game page's tabs as the GPU draws them
    //
    // Like `page`: the window stays hidden and each picture is a grab by the real graphics API.
    // Lantern Tide's page with each tab, in the dark and the light theme, scrolled down too;
    // Moss and Iron's empty History, Saltwind Harbor's failed About, and History in the
    // smallest window. Saves ASOBIA_SMOKE_SHOT with "-tabs-<tab>-<theme>[-scrolled]",
    // "-tabs-calendar-dark" and "-light" (History's calendar with the keyboard on a day: its
    // ring and tooltip),
    // "-tabs-empty-dark", "-tabs-error-dark", "-tabs-small-dark"; About's screenshots:
    // "-tabs-media-dark" and "-light" (the carousel in view), "-tabs-media-moving-dark" (a
    // moment into a move by three items), "-tabs-media-end-dark" (at the last item), the
    // viewer over the window "-viewer-dark", "-viewer-light" and its grid "-viewer-grid-dark",
    // Paper Comet's pictures that could not be had "-tabs-media-errors-dark",
    // and in the smallest window "-tabs-media-small-dark" and "-viewer-small-dark". Trailers
    // (protocol 1.9; the carousel's first two items are trailers): the first one's muted preview
    // in the large slot "-tabs-media-trailer-dark", one playing in the viewer with its controls
    // "-viewer-trailer-dark" and with its chrome hidden under a resting pointer
    // "-viewer-trailer-hidden-dark", a moment into that fade "-viewer-trailer-fading-dark", a
    // pick of 1080p on its way "-viewer-switching-dark" (protocol 1.12), its quality menu
    // "-viewer-quality-dark" (protocol 1.10),
    // one that could not be had "-viewer-trailer-error-dark", and in the smallest window
    // "-viewer-trailer-small-dark"; the settings' trailer section with the quality row
    // "-settings-quality-dark". The probe is muted (ASOBIA_SMOKE).
    // ASOBIA_PROBE_ONLY=<name>: that picture only, one per run (see `page`). Trailers are off,
    // so the art shows.
    Item {
        id: tabsShots
        property var steps: []
        readonly property var detail: smoke.shell.gamePage
        function grab(name) {
            if (pageProbe.only !== "" && pageProbe.only !== name)
                return
            const base = smoke.backend.env("ASOBIA_SMOKE_SHOT").replace(/\.png$/, "")
            smoke.check("tabs probe: " + name + " saved",
                        smoke.backend.smokeGrab(base + name + ".png", 0, 0, smoke.shell.width, smoke.shell.height, 1))
            if (pageProbe.only !== "")
                smoke.finish()
        }
        // The hidden window lays its columns out only when it is drawn (the grab): lay them
        // out now, deepest first, so the page knows its height before it is scrolled.
        function layoutAll(item) {
            if (!item)
                return
            for (let i = 0; i < item.children.length; i++)
                layoutAll(item.children[i])
            if (typeof item.forceLayout === "function")
                item.forceLayout()
        }
        function aboutOf() {
            return detail.tabsLoader.item.aboutPane.item
        }
        function mediaOf() {
            return aboutOf().mediaItem
        }
        // About with its carousel in view (the facts over it), or its middle in the middle of
        // the page.
        function showMedia(middle) {
            detail.tab = "about"
            Qt.callLater(() => {
                layoutAll(detail.tabsLoader.item)
                const m = mediaOf()
                const top = m.mapToItem(detail.scroller.contentItem, 0, 0).y
                const y = middle ? top + (m.height - detail.scroller.height) / 2 : top - 200
                detail.scroller.contentY = Math.max(0, Math.min(detail.scroller.contentHeight - detail.scroller.height, y))
            })
        }
        function show(tab, scrolled) {
            detail.tab = tab
            Qt.callLater(() => {
                layoutAll(detail.tabsLoader.item)
                detail.scroller.contentY = scrolled ? detail.scroller.contentHeight - detail.scroller.height : 0
            })
        }
        function begin() {
            Theme.trailersOn = false
            Theme.feather = false
            Theme.reducedMotion = false
            Theme.setDark(true, false)
            const open = id => () => { detail.tab = ""; pageProbe.open(id) }
            const close = () => smoke.shell.closeDetail()
            steps = [
                400, open("steam-900001"),
                2000, () => show("about", false),
                600, () => grab("-tabs-about-dark"),
                // The screenshots: the carousel at rest, a moment into a move, at its end, the
                // viewer and its grid.
                () => showMedia(false),
                1500, () => grab("-tabs-media-dark"),
                () => mediaOf().go(3),
                70, () => grab("-tabs-media-moving-dark"),
                1200, () => mediaOf().go(mediaOf().count - 1),
                1500, () => grab("-tabs-media-end-dark"),
                () => mediaOf().follow(0),
                600, () => aboutOf().openViewer(2),
                1500, () => grab("-viewer-dark"),
                () => smoke.shell.mediaViewer.stage.showGrid(),
                1200, () => grab("-viewer-grid-dark"),
                () => smoke.shell.mediaViewer.close(),
                // Trailers: the first one's preview in the large slot (only while trailers play
                // by themselves), then the viewer's trailer, which plays because the user opened it.
                800, () => { Theme.trailersOn = true; mediaOf().follow(0); showMedia(false) },
                4500, () => grab("-tabs-media-trailer-dark"),
                () => { Theme.trailersOn = false },
                600, () => aboutOf().openViewer(0),
                // Its chrome shown (as just after a move of the pointer), then hidden once the
                // pointer has rested; then its quality menu.
                3700, () => smoke.shell.mediaViewer.stage.wake(),
                300, () => grab("-viewer-trailer-dark"),
                Theme.viewerChromeIdle + 1200, () => grab("-viewer-trailer-hidden-dark"),
                // A moment into the fade (the bar sliding down, the top row up), then a pick of
                // 1080p while the trailer plays on: the "Switching to 1080p…" hint.
                () => smoke.shell.mediaViewer.stage.wake(),
                Theme.viewerChromeIdle + 170, () => grab("-viewer-trailer-fading-dark"),
                () => {
                    const tv = smoke.shell.mediaViewer.stage.trailer
                    if (tv.player)
                        tv.player.seek(500)
                    tv.chooseQuality("1080")
                },
                600, () => grab("-viewer-switching-dark"),
                () => smoke.shell.mediaViewer.stage.trailer.chooseQuality("720"),
                1500,
                // The controls come back first (the menu grows out of its button).
                () => smoke.shell.mediaViewer.stage.wake(),
                // Back a little: the clip is short and would have ended.
                400, () => {
                    const tv = smoke.shell.mediaViewer.stage.trailer
                    if (tv.player)
                        tv.player.seek(2000)
                    tv.openQualityMenu()
                },
                900, () => grab("-viewer-quality-dark"),
                () => smoke.shell.mediaViewer.stage.trailer.qualityMenu.close(),
                300,
                () => smoke.shell.mediaViewer.stage.go(1),
                2000, () => grab("-viewer-trailer-error-dark"),
                () => smoke.shell.mediaViewer.close(),
                800, () => show("about", true),
                600, () => grab("-tabs-about-dark-scrolled"),
                () => show("history", false),
                600, () => grab("-tabs-history-dark"),
                () => show("history", true),
                600, () => grab("-tabs-history-dark-scrolled"),
                // The calendar with the keyboard on a played day: its ring and its tooltip.
                () => { show("history", false); Theme.keyboard = true },
                600, () => {
                    const h = detail.tabsLoader.item.historyPane.item
                    const days = h.cal.days
                    let i = days.length - 1
                    while (i > 0 && days[i].n === 0)
                        i--
                    h.calendarItem.forceActiveFocus()
                    h.calendarItem.moveTo(i)
                },
                1500, () => grab("-tabs-calendar-dark"),
                () => detail.tabsLoader.item.historyPane.item.choosePeriod("half"),
                900, () => grab("-tabs-calendar-half-dark"),
                () => detail.tabsLoader.item.historyPane.item.choosePeriod("year"),
                900, () => grab("-tabs-calendar-year-dark"),
                () => detail.tabsLoader.item.historyPane.item.choosePeriod("quarter"),
                () => Theme.setDark(false, false),
                900, () => grab("-tabs-calendar-light"),
                () => { Theme.setDark(true, false); Theme.keyboard = false; detail.tabsLoader.item.bar.forceActiveFocus() },
                () => show("saves", false),
                600, () => grab("-tabs-saves-dark"),
                () => { Theme.setDark(false, false); show("about", false) },
                900, () => grab("-tabs-about-light"),
                () => showMedia(false),
                900, () => grab("-tabs-media-light"),
                () => aboutOf().openViewer(2),
                1500, () => grab("-viewer-light"),
                () => smoke.shell.mediaViewer.close(),
                800,
                () => show("history", false),
                600, () => grab("-tabs-history-light"),
                () => show("saves", false),
                600, () => grab("-tabs-saves-light"),
                () => { Theme.setDark(true, false); close() },
                1200, open("steam-900003"),
                1800, () => show("history", false),
                600, () => grab("-tabs-empty-dark"),
                close,
                1200, open("steam-900005"),
                1800, () => show("about", false),
                600, () => grab("-tabs-error-dark"),
                close,
                // Paper Comet's pictures that could not be had, the keyboard on one: its ring and words.
                1200, open("steam-900002"),
                1800, () => showMedia(false),
                900, () => {
                    Theme.keyboard = true
                    mediaOf().go(1)
                    mediaOf().ribbon.forceActiveFocus()
                },
                1200, () => grab("-tabs-media-errors-dark"),
                () => { Theme.keyboard = false; close() },
                1200, () => { smoke.shell.width = 960; smoke.shell.height = 600 },
                600, open("steam-900001"),
                1800, () => show("history", false),
                // History's calendar in view: its chips stand under it here.
                300, () => {
                    const h = detail.tabsLoader.item.historyPane.item
                    detail.scroller.contentY = h.calendarItem.mapToItem(detail.scroller.contentItem, 0, 0).y - 220
                },
                600, () => grab("-tabs-small-dark"),
                () => showMedia(false),
                1200, () => grab("-tabs-media-small-dark"),
                () => aboutOf().openViewer(4),
                2500, () => grab("-viewer-small-dark"),
                () => smoke.shell.mediaViewer.stage.go(0),
                2700, () => smoke.shell.mediaViewer.stage.wake(),
                300, () => grab("-viewer-trailer-small-dark"),
                () => smoke.shell.mediaViewer.close(),
                // The settings' trailer section, its quality row in view.
                800, () => { close(); smoke.shell.width = 1600; smoke.shell.height = 900 },
                1200, () => smoke.shell.openSettings(),
                // Straight there (the hidden window's springs need frames it does not draw).
                900, () => {
                    const sp = smoke.shell.settingsPage
                    layoutAll(sp)
                    const it = sp.sectionItem(2)
                    if (it)
                        sp.view.contentY = sp.clampScroll(it.y - 8)
                    smoke.backend.log("settings probe: section at " + (it ? Math.round(it.y) : "none") + ", scrolled to "
                                      + Math.round(sp.view.contentY) + " of " + Math.round(sp.view.contentHeight))
                },
                1500, () => grab("-settings-quality-dark"),
                () => smoke.shell.closeSettings(),
                800, () => smoke.finish()
            ]
            next()
        }
        function next() {
            while (steps.length > 0) {
                const s = steps.shift()
                if (typeof s === "number") {
                    tabsShotPause.interval = s
                    tabsShotPause.restart()
                    return
                }
                s()
            }
        }
        Timer {
            id: tabsShotPause
            onTriggered: tabsShots.next()
        }
    }

    // ---- ASOBIA_PROBE=layout: every page at the window's size (ASOBIA_WINDOW), for the layout
    //
    // Library, Saves (a game open), Settings and the game page's About, History and Saves
    // (Lantern Tide), each at the top and scrolled to the middle, trailers off. Saves
    // ASOBIA_SMOKE_SHOT with "-layout-<page>" and "-layout-<page>-scrolled" (pages "library",
    // "saves", "settings", "game-about", "game-history", "game-saves"). Each picture logs
    // the page's breakpoint and panes (and About's characters per line of the description).
    //
    // With QT_QPA_PLATFORM=offscreen the window is "shown" on the offscreen platform and each
    // picture is a grab of the scene (software renderer: no shaders, so no spot under the
    // logo), at exactly ASOBIA_WINDOW's size whatever the monitor; all pictures in one run.
    // On the GPU the window stays hidden and is grabbed by the graphics API, but the system
    // keeps a window within the screen, so sizes larger than the monitor come out smaller
    // (04.12.2026): there, one picture per run (ASOBIA_PROBE_ONLY), as for `page`.
    Item {
        id: layoutProbe
        property var steps: []
        readonly property bool soft: Qt.platform.pluginName === "offscreen" && smoke.backend.env("ASOBIA_PROBE_HIDDEN") !== "1"
        readonly property var detail: smoke.shell.gamePage
        // A pause after each picture before the next step changes the page. On the offscreen
        // platform grabToImage takes the picture at the next frame, after the step that follows
        // it in the same turn (a scroll, a tab): without the pause the "top" pictures came out
        // scrolled (06.12.2026).
        readonly property int afterGrab: 300
        TextMetrics {
            id: probeMetrics
        }
        function describe(name) {
            const d = detail, pn = d.panes
            let line = "layout probe: " + name + " at " + smoke.shell.width + "x" + smoke.shell.height
                       + ", margin " + Theme.paneMargin
            if (d.open) {
                line += ", " + pn.breakpoint + ", primary " + pn.primaryX + "+" + pn.primaryWidth
                        + (pn.sideBySide ? ", supporting " + pn.supportingX + "+" + pn.supportingWidth : ", supporting below")
                        + (pn.divided ? ", divided " + pn.columnWidth + " + " + pn.columnWidth : "")
                        + ", hero " + Math.round(d.heroItem.height) + ", scrolled " + Math.round(d.scroller.contentY)
                        + ", top edge " + (d.topEdge.visible ? "shown" : "clear")
                const tabs = d.tabsLoader.item
                const a = tabs ? tabs.aboutPane.item : null
                if (d.shownTab === "about" && a && a.descriptionItem.text !== "") {
                    probeMetrics.font = a.descriptionItem.font
                    probeMetrics.text = a.descriptionItem.text.substring(0, 400)
                    const per = probeMetrics.advanceWidth / Math.max(1, probeMetrics.text.length)
                    line += ", description " + Math.round(a.descriptionItem.width) + " px, about "
                            + Math.round(a.descriptionItem.width / per) + " characters a line"
                }
            }
            smoke.backend.log(line)
        }
        function grab(name) {
            if (pageProbe.only !== "" && pageProbe.only !== name)
                return
            describe(name)
            const base = smoke.backend.env("ASOBIA_SMOKE_SHOT").replace(/\.png$/, "")
            if (soft) {
                const path = base + name + ".png"
                smoke.shell.contentItem.grabToImage(r => smoke.check("layout probe: " + name + " saved", r.saveToFile(path)))
            } else {
                smoke.check("layout probe: " + name + " saved",
                            smoke.backend.smokeGrab(base + name + ".png", 0, 0, smoke.shell.width, smoke.shell.height, 1))
            }
            if (pageProbe.only !== "")
                layoutEnd.start()
        }
        Timer {
            id: layoutEnd
            interval: 500
            onTriggered: smoke.finish()
        }
        function scrollGame() {
            const d = detail
            // A hidden window lays its columns out only when it is drawn: now, so the page
            // knows its height before it is scrolled.
            tabsShots.layoutAll(d.tabsLoader.item)
            const end = Math.max(0, d.scroller.contentHeight - d.scroller.height)
            d.scroller.contentY = Math.min(end, Math.max(d.heroItem.height * 0.8, end / 2))
        }
        function gameTab(key) {
            return [
                () => { detail.scroller.contentY = 0; detail.tab = key },
                1500, () => grab("-layout-game-" + key), layoutProbe.afterGrab,
                () => scrollGame(),
                700, () => grab("-layout-game-" + key + "-scrolled")
            ]
        }
        function begin() {
            Theme.trailersOn = false
            Theme.reducedMotion = false
            const shell = smoke.shell
            steps = [
                800, () => grab("-layout-library"), layoutProbe.afterGrab,
                () => { smoke.page.grid.contentY = smoke.page.scrollTop + 560 },
                700, () => grab("-layout-library-scrolled"), layoutProbe.afterGrab,
                // A drawn card small (the menu's head) and in the question before a game is added.
                () => { smoke.page.scrollToTop(); shell.openGameMenu(shell.cardOf("steam-900005")) },
                900, () => grab("-layout-menu"), layoutProbe.afterGrab,
                () => { shell.gameMenu.open = false; shell.addGame.dropFiles([addGameWalk.exeUrl]) },
                1500, () => grab("-layout-add"), layoutProbe.afterGrab,
                () => { shell.addGame.close(); shell.navRail.navigate(1) },
                1200, () => {
                    const sp = shell.savesPage
                    if (sp.games.length > 0)
                        sp.toggle(sp.games[0].game)
                },
                1500, () => grab("-layout-saves"), layoutProbe.afterGrab,
                () => {
                    const v = shell.savesPage.view
                    v.contentY = Math.max(0, Math.min(v.contentHeight - v.height, 360))
                },
                700, () => grab("-layout-saves-scrolled"), layoutProbe.afterGrab,
                () => shell.openSettings(),
                1200, () => grab("-layout-settings"), layoutProbe.afterGrab,
                () => {
                    const v = shell.settingsPage.view
                    v.contentY = Math.max(0, Math.min(v.contentHeight - v.height, 700))
                },
                700, () => grab("-layout-settings-scrolled"), layoutProbe.afterGrab,
                () => { shell.closeSettings(); shell.navRail.navigate(0) },
                900, () => {
                    detail.tab = "about"
                    const card = shell.cardOf("steam-900001")
                    smoke.check("layout probe: Lantern Tide on screen", card !== null)
                    if (card)
                        shell.openDetail(card)
                },
                1500
            ].concat(gameTab("about")).concat(gameTab("history")).concat(gameTab("saves")).concat([
                1000, () => smoke.finish()
            ])
            next()
        }
        function next() {
            while (steps.length > 0) {
                const step = steps.shift()
                if (typeof step === "number") {
                    layoutPause.interval = step
                    layoutPause.restart()
                    return
                }
                step()
            }
        }
        Timer {
            id: layoutPause
            onTriggered: layoutProbe.next()
        }
    }

    // ---- ASOBIA_PROBE=video and ASOBIA_PROBE=videobench: clipped video on the GPU
    //
    // The window stays hidden; RenderBench (cpp/render_bench.h) renders qml/VideoBench.qml
    // offscreen with the real graphics API (Direct3D 11 on Windows) and one device for the whole
    // run. `video` plays the flat magenta probe clip in the four tiles of each way of clipping,
    // at 100, 125 and 150 %, and counts magenta pixels more than a device pixel outside each
    // tile's rounded rectangle: the kit's way (VideoSurface) must leave none. Saves
    // ASOBIA_SMOKE_SHOT with "-video-<way>-<scale>". `videobench` measures each way for 600
    // frames, animated (corners and scale on the move) and still: CPU and GPU time per frame,
    // and how often the still scene asks to be drawn again. Numbers go to the log
    // ("video bench ...", with ASOBIA_SMOKE_SHOT also each run's last frame as "-bench-<way>");
    // the comparison is in client/README.md, "Trailers".
    Item {
        id: videoProbe
        readonly property url scene: "qrc:/qt/qml/Asobia/App/qml/VideoBench.qml"
        property var runs: []
        property var run: null

        RenderBench {
            id: renderBench
            onFinished: stats => videoProbe.done(stats)
        }

        function begin() {
            const ways = ["shader", "mask", "shape", "plain"]
            runs = []
            if (smoke.probe === "video") {
                for (const scale of [1, 1.25, 1.5])
                    for (const way of ways)
                        runs.push({ way: way, scale: scale, animate: true, frames: 30, clip: "probe.mp4" })
            } else {
                for (const animate of [true, false])
                    for (const way of ways)
                        runs.push({ way: way, scale: 1, animate: animate, frames: 600, clip: "pattern.mp4" })
            }
            next()
        }
        function next() {
            renderBench.stop()
            if (runs.length === 0) {
                smoke.finish()
                return
            }
            run = runs.shift()
            const ok = renderBench.start(scene, { variant: run.way, animate: run.animate, source: smoke.clipUrl(run.clip) },
                                         980, 380, run.scale, run.frames, smoke.probe === "video" ? 16 : 6)
            if (!ok) {
                smoke.check("video " + run.way + ": the offscreen GPU renderer starts", false)
                Qt.callLater(next)
            }
        }
        function done(stats) {
            const name = run.way + " " + Math.round(run.scale * 100) + " %" + (run.animate ? "" : " still")
            if (!stats.ready) {
                smoke.check("video " + name + ": the clips play", false)
                Qt.callLater(next)
                return
            }
            if (smoke.probe === "video") {
                const shot = smoke.backend.env("ASOBIA_SMOKE_SHOT")
                if (shot !== "")
                    renderBench.save(shot.replace(/\.png$/, "-video-" + run.way + "-" + Math.round(run.scale * 100) + ".png"))
                const shapes = renderBench.root.shapes()
                // Outside: any magenta tint at all; inside: the clip's colour itself.
                const outside = shapes.map(s => renderBench.countNear(s.x, s.y, s.w, s.h, s.r, "#ff00ff", -1, false))
                const inside = shapes.map(s => renderBench.countNear(s.x, s.y, s.w, s.h, s.r, "#ff00ff", 48, true))
                const line = "video probe " + name + ": magenta outside the shape " + outside.join(" / ")
                             + ", inside " + inside.join(" / ") + " (at rest, lit, springing corner, scaling)"
                if (run.way === "shader")
                    smoke.check(line, outside.every(n => n === 0) && inside.every(n => n > 20000 * run.scale * run.scale))
                else
                    smoke.backend.log(line)
            } else {
                const shot = smoke.backend.env("ASOBIA_SMOKE_SHOT")
                if (shot !== "")
                    renderBench.save(shot.replace(/\.png$/, "-bench-" + run.way + (run.animate ? "" : "-still") + ".png"))
                const f = (s, k) => s && s[k] !== undefined ? s[k].toFixed(3) : "-"
                smoke.backend.log("video bench " + name + ": cpu ms mean " + f(stats.cpuMs, "mean") + " p95 " + f(stats.cpuMs, "p95")
                                  + ", gpu ms mean " + f(stats.gpuMs, "mean") + " p95 " + f(stats.gpuMs, "p95")
                                  + " (" + (stats.gpuMs.count || 0) + " samples)"
                                  + (run.animate ? "" : ", redraws asked " + stats.requests.toFixed(1) + "/s")
                                  + " over " + stats.seconds.toFixed(2) + " s on " + stats.device)
            }
            Qt.callLater(next)
        }
    }

    // ---- ASOBIA_PROBE=shapes: the kit's morph shapes as the GPU draws them, instead of the walk
    //
    // The window stays hidden (Main.qml), and Backend.smokeGrab renders it offscreen with the
    // graphics API in use: with QT_QUICK_BACKEND=rhi that is the real window's GPU renderer
    // (the software renderer of the plain smoke test draws shapes differently). Saves
    // ASOBIA_SMOKE_SHOT with "-shapes" in device pixels: the game page's save badge at rest,
    // half way and hovered, a card's play button hovered and pressed, a few bare shapes, a
    // large badge, and 64 morph states on the right (x 460, y 20, 64 px cells) to zoom into or
    // count flaws in (MorphShape.qml tells what was found). One grab per run: a second grab of
    // the hidden window can come out without the shapes. QT_SCALE_FACTOR gives 125, 150 %.
    readonly property string probe: backend.env("ASOBIA_PROBE")
    Item {
        id: shapeProbe
        parent: smoke.shell.contentItem
        width: smoke.shell.width
        height: smoke.shell.height
        z: 1000
        visible: smoke.probe === "shapes"
        readonly property var offsets: [0, 0.25, 0.5, 0.75]
        Surface {
            anchors.fill: parent
            role: "surface"
        }
        Column {
            x: 20
            y: 20
            spacing: 8
            // The save badge of the game page as it is there (Game.qml): at rest, half way
            // to its hover shape and hovered; each at four sub-pixel offsets.
            Repeater {
                model: [0, 0.5, 1]
                delegate: Row {
                    id: badgeRow
                    required property real modelData
                    spacing: 8
                    Repeater {
                        model: shapeProbe.offsets
                        delegate: Surface {
                            required property real modelData
                            width: 96
                            height: 96
                            role: "surfaceContainer"
                            radius: Theme.cornerExtraLarge
                            MorphShape {
                                id: badge
                                x: 20 + parent.modelData
                                y: 20 + parent.modelData
                                width: 56
                                height: 56
                                from: "cookie12"
                                to: "flower"
                                progress: badgeRow.modelData
                                rotationDeg: badgeRow.modelData * 30
                                color: Theme.tertiaryContainer
                            }
                            Icon {
                                anchors.centerIn: badge
                                name: "cloud_sync"
                                color: Theme.contentTertiaryContainer
                            }
                        }
                    }
                }
            }
            // A card's play button (GameCard.qml), hovered (the nine-bump cookie) and pressed
            // half way, on a lit cover (scaled by 1.02), with its shadow.
            Repeater {
                model: [1, 1.5]
                delegate: Row {
                    id: playRow
                    required property real modelData
                    spacing: 8
                    Repeater {
                        model: shapeProbe.offsets
                        delegate: Item {
                            required property real modelData
                            width: 96
                            height: 72
                            Item {
                                x: 24 + parent.modelData
                                y: 12 + parent.modelData
                                width: 48
                                height: 48
                                scale: 1.02
                                RectangularShadow {
                                    anchors.fill: parent
                                    radius: width / 2
                                    offset.y: 3
                                    blur: 12
                                    color: Theme.alpha(Theme.shadow, 0.35)
                                }
                                MorphShape {
                                    anchors.fill: parent
                                    from: playRow.modelData <= 1 ? "circle" : "cookie9"
                                    to: playRow.modelData <= 1 ? "cookie9" : "sunny"
                                    progress: playRow.modelData <= 1 ? playRow.modelData : playRow.modelData - 1
                                    rotationDeg: playRow.modelData * 24
                                    color: Theme.primaryContainer
                                }
                                Icon {
                                    anchors.centerIn: parent
                                    name: "play_arrow"
                                    filled: true
                                    size: Theme.iconPlay
                                    color: Theme.contentPrimaryContainer
                                }
                            }
                        }
                    }
                }
            }
            // Bare shapes, and one badge four times as large (an edge flaw then shows more).
            Row {
                spacing: 8
                Repeater {
                    model: ["cookie4", "cookie7", "sunny", "softBurst"]
                    delegate: Item {
                        required property string modelData
                        width: 96
                        height: 64
                        MorphShape {
                            x: 20.3
                            y: 4.6
                            width: 56
                            height: 56
                            from: parent.modelData
                            to: parent.modelData
                            color: Theme.primaryContainer
                        }
                    }
                }
            }
            MorphShape {
                width: 224
                height: 224
                from: "cookie12"
                to: "flower"
                color: Theme.tertiaryContainer
            }
        }
        // 64 morph states for counting flaws (see scripts in the report): a row per pair of
        // shapes, columns half way to all the way, each turned and at its own sub-pixel offset.
        Column {
            x: 460
            y: 20
            Repeater {
                model: [["cookie12", "flower", 3.7], ["circle", "cookie9", 5.3], ["cookie9", "sunny", 2.9],
                        ["cookie12", "flower", 11.1]]
                delegate: Row {
                    id: gridRow
                    required property var modelData
                    Repeater {
                        model: 16
                        delegate: Item {
                            id: cell
                            required property int index
                            width: 64
                            height: 64
                            MorphShape {
                                x: 4 + (cell.index % 4) * 0.25
                                y: 4 + (cell.index % 3) * 0.33
                                width: 56
                                height: 56
                                from: gridRow.modelData[0]
                                to: gridRow.modelData[1]
                                progress: 0.25 + 0.75 * (cell.index % 8) / 7
                                rotationDeg: cell.index * gridRow.modelData[2]
                                color: Theme.tertiaryContainer
                            }
                        }
                    }
                }
            }
        }
        Timer {
            running: smoke.probe === "shapes"
            interval: 800
            onTriggered: {
                const path = smoke.backend.env("ASOBIA_SMOKE_SHOT")
                const base = path.replace(/\.png$/, "")
                smoke.check("shape probe saved", smoke.backend.smokeGrab(base + "-shapes.png", 0, 0, 1500, 840, 1))
                smoke.finish()
            }
        }
    }

    Component.onCompleted: {
        if (probe === "video" || probe === "videobench")
            videoProbe.begin()
        if (probe !== "")
            return
        if (fake === "slow") {
            // Chosen before the library arrives: must still apply when it does.
            shell.applyFilters(["installed"])
            loadingCheck.start()
        }
    }
    Timer {
        id: loadingCheck
        interval: 500
        onTriggered: smoke.check("loading indicator while the library is on its way",
                                 smoke.backend.status === "connecting" && smoke.page.loadingShown)
    }

    // Model resets so far (the sort check counts them).
    property int resets: 0
    Connections {
        target: smoke.backend
        function onModelReset() {
            smoke.resets += 1
        }
        function onLoaded() {
            const b = smoke.backend
            if (smoke.probe === "page")
                pageProbe.begin()
            if (smoke.probe === "tabs")
                tabsShots.begin()
            if (smoke.probe === "layout")
                layoutProbe.begin()
            if (smoke.probe === "covers")
                coversProbe.begin()
            // ASOBIA_PROBE=installkit: the gallery of the kit's download parts.
            if (smoke.probe === "installkit")
                installKit.pictures()
            // ASOBIA_PROBE=jobs: the frames the download parts draw per state (SmokeInstallKit.qml).
            if (smoke.probe === "jobs")
                installKit.jobsProbe()
            if (smoke.probe === "installui")
                installUi.pictures()
            if (smoke.probe === "downloads")
                downloadsShots.pictures()
            if (smoke.probe === "installdialog")
                installDialogProbe.pictures()
            if (smoke.probe === "marquee")
                marqueeProbe.start()
            if (smoke.probe === "picker")
                pickerBench.begin()
            if (smoke.probe === "card")
                cardProbe.start()
            // ASOBIA_PROBE=tabswalk: only the game page tabs' walk (SmokeTabs.qml), for working on it.
            if (smoke.probe === "tabswalk")
                tabsWalk.begin(() => smoke.finish())
            // ASOBIA_PROBE=overlay: the settings sheet's pictures (SmokeOverlay.qml);
            // ASOBIA_PROBE=overlaywalk: only its walk.
            if (smoke.probe === "overlay")
                overlayWalk.pictures()
            if (smoke.probe === "overlaywalk")
                overlayWalk.begin(() => smoke.finish())
            // The settings walk needs a connected daemon, even when testing the
            // initial connection failure. Let it follow the usual Try again path.
            if (smoke.probe !== "" && smoke.probe !== "settingswalk" && smoke.probe !== "accounts")
                return
            if (smoke.fake === "fail" && !smoke.retried) {
                smoke.check("failure reported: status " + b.status, b.status === "failed")
                smoke.check("failure shown on the page with Try again", smoke.page.failureShown)
                smoke.check("failure: no \"0 games\", no sorting and no filters over the note",
                            smoke.page.loadFailed && !smoke.page.filtersButton.visible)
                smoke.check("failure told in words, not as a key",
                            Format.errorKind(b.errorKind) !== b.errorKind && Format.errorKind(b.errorKind) !== "")
                smoke.retried = true
                failureFrame.start()
                return
            }
            if (smoke.probe === "settingswalk" || smoke.probe === "accounts") {
                settingsWalk.begin()
                return
            }
            smoke.check("backend answered: status " + b.status, b.status === "ready")
            smoke.check("server is the fake daemon", b.serverName === "asobia-fake-daemon")
            smoke.check("library has games: " + b.total, b.total > 0)
            smoke.check("start game known", b.startId !== "")
            if (smoke.fake === "slow") {
                smoke.check("filter chosen while loading applies: " + b.count + " of " + b.total,
                            smoke.shell.filters.indexOf("installed") >= 0 && b.count > 0 && b.count < b.total)
                smoke.shell.resetFilters()
            }
            smoke.check("all games shown", b.count === b.total)
            if (smoke.ordinary)
                tabsProbe.start()
            if (smoke.fake === "hostile")
                // The eleven ordinary games and the hostile ones, one duplicate fewer.
                smoke.check("duplicate id dropped: " + b.total, b.total === 15)
            if (smoke.fake === "big") {
                const want = parseInt(b.env("ASOBIA_FAKE_GAMES") || "30000")
                smoke.check("big library complete: " + b.total, b.total === want)
            }
            if (b.env("ASOBIA_BENCH") === "resize")
                resizeBench.begin()
            else if (b.env("ASOBIA_BENCH") === "resize-after-page")
                resizeBench.afterPage()
            else if (b.env("ASOBIA_BENCH") === "picker")
                pickerBench.begin()
            else if (b.env("ASOBIA_BENCH") === "tint")
                tintBench.start()
            else if (b.env("ASOBIA_BENCH") === "sort")
                sortBench.start()
            else if (b.env("ASOBIA_BENCH") === "parts")
                partsBench.run()
            // ASOBIA_SMOKE_ONLY=installkit: only the walk of the kit's download parts.
            else if (b.env("ASOBIA_SMOKE_ONLY") === "installkit")
                installKit.begin(() => smoke.finish())
            else
                walk.start()
        }
    }

    // The game page's History and About tabs ask the daemon (protocol 1.7); the fake daemon
    // answers both as JSON. Only the data is checked here, the tabs have their own walk.
    QtObject {
        id: tabsProbe
        property bool started: false
        function start() {
            started = true
            smoke.check("tabs: the daemon offers history and about",
                        smoke.backend.canHistory && smoke.backend.canAbout)
            smoke.backend.requestHistory("steam-900001")
            smoke.backend.requestAbout("steam-900001", "en")
        }
        // Only the first answers: the tabs' own walk (SmokeTabs.qml) asks about other games.
        property bool heardHistory: false
        property bool heardAbout: false
        property Connections answers: Connections {
            target: smoke.backend
            enabled: tabsProbe.started && (!tabsProbe.heardHistory || !tabsProbe.heardAbout)
            function onHistoryReady(id, json) {
                if (tabsProbe.heardHistory)
                    return
                tabsProbe.heardHistory = true
                const h = JSON.parse(json)
                smoke.check("tabs: history answers with sessions, newest first (" + h.count + ")",
                            id === "steam-900001" && Array.isArray(h.sessions) && h.count > 1
                            && h.sessions[0].started_at > h.sessions[1].started_at)
            }
            function onAboutReady(id, lang, json) {
                if (tabsProbe.heardAbout)
                    return
                tabsProbe.heardAbout = true
                const a = JSON.parse(json)
                smoke.check("tabs: about answers with plain text",
                            id === "steam-900001" && typeof a.about.description === "string"
                            && a.about.genres.length > 0)
            }
        }
    }

    // The fake failure can reach onLoaded before the first layout (a 0 x 0
    // viewport). Check the actual failure page, then give its grab a frame.
    Timer {
        id: failureFrame
        interval: 200
        onTriggered: {
            smoke.check("scrollbar: none while nothing scrolls",
                        smoke.page.height > 0 && smoke.page.failureShown && !smoke.page.scrollBar.visible)
            smoke.shot("-failed")
            retry.start()
        }
    }
    Timer {
        id: retry
        interval: 200
        onTriggered: smoke.backend.load()
    }

    // Then a few steps, one per tick, so the grid and the springs get frames in between.
    Timer {
        id: walk
        interval: 400
        repeat: true
        onTriggered: {
            const grid = smoke.shell.grid
            const b = smoke.backend
            smoke.step += 1
            switch (smoke.step) {
            case 1: {
                smoke.check("fonts loaded", Theme.fontsReady)
                //% "Library"
                smoke.check("translations loaded", qsTrId("library.title") !== "library.title")
                smoke.check("grid has a row per game: " + grid.count, grid.count === b.count)
                const first = grid.itemAtIndex(0)
                smoke.check("first card created", first !== null && first.gameId !== "")
                smoke.check("titles are plain text", first !== null && first.titleItem.textFormat === Text.PlainText)
                smoke.check("window wears the start game's colours", Theme.sourceColor !== "#1e50a2")
                // What the system paints into strips a live resize uncovers (WindowFrame).
                const frame = smoke.shell.windowFrame
                // Compare both colours at full precision while a tint may still be animating.
                // Converting just one to hex first rounds its channels to eight bits.
                smoke.check("resize background is the window colour",
                            Qt.colorEqual(frame.background, smoke.shell.color))
                const before = frame.background.toString() // snapshot before switching themes
                Theme.setDark(!Theme.dark, false)
                smoke.check("resize background follows a theme change: " + before + " to " + frame.background,
                            !Qt.colorEqual(frame.background, before) && Qt.colorEqual(frame.background, Theme.surfaceContainer))
                Theme.setDark(!Theme.dark, false)
                const drawn = []
                let coverless = 0
                for (let k = 0; k < grid.count; k++) {
                    const c = grid.itemAtIndex(k)
                    if (c && c.cover === "")
                        coverless += 1
                    if (c && c.cover.startsWith("image://asobia-card/"))
                        drawn.push(c)
                }
                smoke.check("games without a cover wear a drawn card, and it is drawn (" + drawn.length + " in view)",
                            coverless === 0 && drawn.length > 0
                            && drawn.every(c => c.coverArt && c.coverArt.status === Image.Ready
                                                && c.coverArt.image.implicitHeight === Math.round(c.coverArt.image.implicitWidth * 1.5)))
                if (smoke.fake === "hostile") {
                    const row = b.indexOf("local-hostile-markup")
                    const card = row >= 0 ? grid.itemAtIndex(row) : null
                    smoke.check("markup in a title is shown as text",
                                card !== null && card.titleItem.text.indexOf("<img") === 0
                                && card.titleItem.textFormat === Text.PlainText)
                }
                smoke.shot("")
                // Keyboard: an arrow moves the current card and turns on keyboard mode.
                smoke.page.focusCards()
                Theme.keyboard = false
                b.smokeKey(Qt.Key_Right, 0)
                // The ticker: lit, a line that does not fit waits, then runs (checked in step 5).
                smoke.check("marquee: a title that does not fit is elided at rest ("
                            + Math.round(probeMarquee.textWidth) + " px in 80)",
                            probeMarquee.overflows && !probeMarquee.running && probeMarquee.label.visible
                            && probeMarquee.label.truncated)
                probeMarquee.active = true
                break
            }
            case 2:
                smoke.check("arrow key: keyboard mode and next card", Theme.keyboard && grid.currentIndex === 1
                            && grid.currentItem !== null && grid.currentItem.keyboardCurrent)
                b.smokeKey(Qt.Key_End, 0)
                break
            case 3:
                smoke.check("End goes to the last card", grid.currentIndex === grid.count - 1)
                b.smokeKey(Qt.Key_Home, 0)
                break
            case 4:
                smoke.check("Home goes to the first card", grid.currentIndex === 0)
                Theme.keyboard = false
                b.smokeKey(Qt.Key_Tab, 0)
                break
            case 5: {
                smoke.check("marquee: lit, it runs after its wait (moved " + probeMarquee.offset.toFixed(1) + " px)",
                            probeMarquee.running && probeMarquee.offset > 1 && !probeMarquee.label.visible)
                // Its left edge dissolves once it has moved (the mask itself needs a GPU: the
                // software renderer here clips instead).
                // (The game page's fades know whether this renderer draws shaders.)
                const shaders = smoke.shell.gamePage.heroFades.shaders
                smoke.check("marquee: moving, its left edge fades (" + probeMarquee.leftFade.toFixed(2)
                            + (probeMarquee.fades ? ", masked" : ", clipped") + ")",
                            probeMarquee.leftFade > 0 && probeMarquee.fades === shaders)
                probeMarquee.active = false
                smoke.check("marquee: dark again, the elided line is back at once",
                            probeMarquee.offset === 0 && probeMarquee.label.visible)
                const less = Theme.reducedMotion
                Theme.reducedMotion = true
                probeMarquee.active = true
                smoke.check("marquee: with less motion it never runs", !probeMarquee.running && probeMarquee.label.visible)
                probeMarquee.active = false
                Theme.reducedMotion = less
                smoke.check("Tab turns on keyboard mode (focus rings)", Theme.keyboard)
                smoke.page.focusCards()
                smoke.shell.applyFilters(["installed"])
                break
            }
            case 6:
                smoke.check("installed filter hides games: " + b.count, b.count > 0 && b.count < b.total)
                smoke.check("the Filters button counts the filters in force: badge " + smoke.page.filtersButton.badge,
                            smoke.page.filtersButton.badge === "1")
                {
                    // "On disk" in force: its own chip beside the button is on (and no second
                    // chip for it); a click on it takes the filter off.
                    const shown = smoke.page.activeFilters
                    const item = smoke.page.onDiskChip
                    smoke.check("the On disk filter in force is its chip beside the button, on ("
                                + (item ? item.label + ", " + item.selected : "none") + ")",
                                item !== null && item.selected && item.label === qsTrId("filters.installed")
                                && shown !== null && shown.count === 0)
                    if (item !== null)
                        item.toggled()
                    else
                        smoke.shell.resetFilters()
                }
                break
            case 7:
                smoke.check("its chip took the filter off: all games again, the chip off (" + b.count + " of " + b.total + ")",
                            b.count === b.total && smoke.shell.filters.length === 0
                            && smoke.page.activeFilters !== null && smoke.page.activeFilters.count === 0
                            && smoke.page.onDiskChip !== null && !smoke.page.onDiskChip.selected)
                smoke.shell.resetFilters()
                smoke.shell.openDetail(grid.itemAtIndex(0))
                break
            case 8: {
                smoke.check("game page opened", smoke.shell.detailOpen && smoke.shell.selected !== null)
                const detail = smoke.shell.gamePage
                smoke.check("game page: an installed game has Play (" + detail.playButton.label + ")",
                            smoke.shell.selected.installed === false || detail.playButton.icon === "play_arrow")
                if (smoke.ordinary) {
                    const two = smoke.shell.gameAccounts("steam-900001")
                    smoke.check("accounts: a game lists its accounts with names and times (" + two.length + ")",
                                two.length === 2 && two[0].name === "Kitsune" && two[0].played && two[0].playtime > 0
                                && two[1].name === "Mori")
                    smoke.check("accounts: one option per account for the filter (" + b.accounts.length + ")",
                                b.accounts.length === 2 && b.accountName(b.accounts[0]) !== "")
                    const one = b.countMatching("", 0, [], [b.accounts[1]])
                    smoke.check("accounts: an account narrows the count (" + one + " of " + b.total + ")",
                                one > 0 && one < b.total)
                    smoke.check("download: a game that is not installed is known as such",
                                b.isInstalled("steam-900003") === 0 && b.isInstalled("steam-900001") === 1
                                && b.isInstalled("nope") === -1)
                }
                if (smoke.fake === "hostile") {
                    // The markup game is first: its hero is a URL and its logo on a network share.
                    smoke.check("hostile: the page loads no hero URL and no logo from a network share ("
                                + detail.detailsKnown + ")",
                                smoke.shell.selected.gameId !== "local-hostile-markup"
                                || (detail.detailsKnown && detail.hero === "" && detail.logo === ""))
                    const names = smoke.shell.gameAccounts("local-hostile-markup").map(a => a.name)
                    smoke.check("accounts: hostile names arrive as short plain lines, odd keys dropped ("
                                + names.length + ")",
                                names.length === 3 && names.every(n => n.length > 0 && n.length <= 64
                                                                  && n.indexOf("\n") < 0 && n.indexOf("\u202E") < 0))
                }
                break
            }
            case 9:
                if (smoke.shell.windowFrame.custom) {
                    // The game page's header drags the window too, except its back button. (The
                    // game page's own corner: the library behind it has stepped back.)
                    const top = smoke.shell.gamePage.mapToItem(null, 0, 0)
                    smoke.check("hit test: game page header drags the window",
                                smoke.shell.windowFrame.hitAt(top.x + smoke.shell.gamePage.width / 2, top.y + 40) === "caption")
                    smoke.check("hit test: game page back button is the app's",
                                smoke.shell.windowFrame.hitAt(top.x + 44, top.y + 44) === "client")
                }
                smoke.shot("-game")
                smoke.shell.closeDetail()
                break
            case 10: {
                smoke.check("game page closed", !smoke.shell.detailOpen)
                // The window's own title bar buttons (WindowFrame, parts/WindowControls.qml).
                const frame = smoke.shell.windowFrame
                const controls = smoke.shell.windowControls
                if (!frame.custom) {
                    // The system frame stays on this platform: nothing of ours to check.
                    walk.stop()
                    pointer.start()
                    break
                }
                const buttons = [controls.minimizeButton, controls.maximizeButton, controls.closeButton]
                smoke.check("window buttons shown", controls.visible && buttons.every(btn => btn.visible && btn.width > 0))
                const names = buttons.map(btn => btn.Accessible.name)
                smoke.check("window buttons have names: " + names.join(" | "),
                            names.every(n => n !== "" && n.indexOf("window.") !== 0)
                            && new Set(names).size === 3)
                smoke.check("window buttons take the keyboard focus", buttons.every(btn => btn.activeFocusOnTab))
                smoke.check("hit test: maximise button", smoke.hitOver(controls.maximizeButton) === "maximize")
                smoke.check("hit test: close button is the app's", smoke.hitOver(controls.closeButton) === "client")
                smoke.check("hit test: search bar is the app's", smoke.hitOver(smoke.page.search) === "client")
                const searchStart = smoke.page.search.mapToItem(null, 6, smoke.page.search.height / 2)
                smoke.check("hit test: search bar edge is the app's",
                            frame.hitAt(searchStart.x, searchStart.y) === "client")
                const pane = smoke.page.mapToItem(null, 0, 0)
                smoke.check("hit test: strip above the pane drags the window",
                            frame.hitAt(pane.x + smoke.page.width / 2, pane.y / 2) === "caption")
                // A double-click maximises or restores along the top only; low on the rail
                // (empty, a drag area too) it does nothing.
                const railGap = smoke.shell.navRail.mapToItem(null, smoke.shell.navRail.width / 2,
                                                              smoke.shell.navRail.height - 160)
                smoke.check("double-click: the top strip maximises or restores, the rail does nothing ("
                            + frame.hitAt(railGap.x, railGap.y) + ")",
                            frame.doubleClickAt(pane.x + smoke.page.width / 2, pane.y / 2) === "toggle"
                            && frame.hitAt(railGap.x, railGap.y) === "caption"
                            && frame.doubleClickAt(railGap.x, railGap.y) === "nothing")
                const searchEnd = smoke.page.search.mapToItem(null, smoke.page.search.width, 0).x
                const gapX = (searchEnd + smoke.page.mapToItem(null, smoke.page.width / 2, 0).x) / 2
                smoke.check("hit test: empty top bar drags the window",
                            frame.hitAt(gapX, pane.y + Theme.topBarHeight / 2) === "caption")
                smoke.check("hit test: the grid is the app's", smoke.hitOver(smoke.shell.grid) === "client")
                // The navigation rail drags the window by its empty parts; its buttons stay ours.
                const rail = smoke.shell.navRail
                const onRail = (x, y) => { const p = rail.mapToItem(null, x, y); return frame.hitAt(p.x, p.y) }
                const railMiddle = rail.width / 2
                smoke.check("hit test: the rail's empty space drags the window",
                            onRail(railMiddle, 210) === "caption" && onRail(railMiddle, (500 + rail.height - 124) / 2) === "caption"
                            && onRail(railMiddle, 6) === "caption")
                smoke.check("hit test: the rail's brand mark drags the window", onRail(48, 40) === "caption")
                // [name, y of its middle] in the collapsed rail (kit/qml/NavRail.qml). The theme
                // button stands where the rail has it: above the settings when collapsed, beside
                // them when expanded (a window 1800 wide or wider, 2560x1440 say).
                const themeAt = (() => {
                    const find = item => {
                        if (item.icon === "light_mode" || item.icon === "dark_mode")
                            return item
                        for (let i = 0; i < item.children.length; ++i) {
                            const f = find(item.children[i])
                            if (f)
                                return f
                        }
                        return null
                    }
                    const t = find(rail)
                    return t ? t.mapToItem(rail, t.width / 2, t.height / 2) : Qt.point(48, rail.height - 100)
                })()
                const railButtons = [["menu", 48, 100], ["continue", 48, 164], ["first destination", 48, 260],
                                     ["second destination", 48, 328], ["theme", themeAt.x, themeAt.y],
                                     ["settings", 48, rail.height - 44]]
                const lost = railButtons.filter(b => onRail(b[1], b[2]) !== "client").map(b => b[0])
                smoke.check("hit test: the rail's buttons stay the app's" + (lost.length ? " (not: " + lost.join(", ") + ")" : ""),
                            lost.length === 0)
                smoke.shot("-chrome")
                smoke.pointAt(controls.minimizeButton)
                break
            }
            case 11: {
                const controls = smoke.shell.windowControls
                const btn = controls.minimizeButton
                smoke.check("minimise: hover morphs the circle",
                            btn.hovered && btn.morphTarget === (Theme.reducedMotion ? 0 : 1))
                smoke.shot("-hover-minimize")
                smoke.pointAt(controls.maximizeButton)
                break
            }
            case 12: {
                const controls = smoke.shell.windowControls
                const btn = controls.maximizeButton
                smoke.check("maximise: hover morphs the circle",
                            btn.hovered && btn.morphTarget === (Theme.reducedMotion ? 0 : 1)
                            && !controls.minimizeButton.hovered)
                smoke.shot("-hover-maximize")
                smoke.pointAt(controls.closeButton)
                break
            }
            case 13: {
                const controls = smoke.shell.windowControls
                const btn = controls.closeButton
                smoke.check("close: hover morphs and turns to the error colour",
                            btn.hovered && btn.morphTarget === (Theme.reducedMotion ? 0 : 1)
                            && Qt.colorEqual(btn.hotContainer, Theme.error))
                // The screenshot is taken at the next frame: maximise only on the next step.
                smoke.shot("-hover-close")
                break
            }
            case 14: {
                const controls = smoke.shell.windowControls
                const btn = controls.closeButton
                smoke.pointAt(smoke.shell.grid)
                smoke.check("pointer away: no window button hot", !btn.hovered && btn.morphTarget === 0)
                controls.toggleMaximized()
                break
            }
            case 15: {
                const controls = smoke.shell.windowControls
                smoke.check("maximise: window maximised, the button shows restore",
                            smoke.shell.visibility === Window.Maximized && controls.maximizeButton.kind === "restore")
                controls.toggleMaximized()
                break
            }
            case 16: {
                const controls = smoke.shell.windowControls
                smoke.check("restore: window back to normal",
                            smoke.shell.visibility !== Window.Maximized && controls.maximizeButton.kind === "maximize")
                walk.stop()
                pointer.start()
                break
            }
            }
        }
    }

    // ---- ASOBIA_BENCH=resize: a scripted window drag instead of the walk
    //
    // The window width follows a drag, 6 px per frame (about 360 px a second at 60 Hz): 1600
    // to 1100, to 1900, to 1500, then a second at rest. Every frame logs "bench frame" with
    // the time since the last frame, the width, the card width and the column count, so runs
    // of different builds can be compared frame by frame. Run with
    // QT_LOGGING_RULES=qt.scenegraph.time.renderloop=true to get Qt's polish, sync and render
    // times of the same frames.
    //
    // ASOBIA_BENCH=resize-after-page: the same drag after a visit to a game page with art;
    // with ASOBIA_BENCH_OFF=open the page stays open for the drag, and "page", "art" or
    // "game" take that part of the closed page away first (to find what a drag pays for).
    // Measure without QT_QPA_PLATFORM=offscreen too: the window then renders on the GPU,
    // far off-screen and without focus (Main.qml), and only that shows GPU costs.
    FrameAnimation {
        id: resizeBench
        property var legs: [[1600, 1100], [1100, 1900], [1900, 1500]]
        property int leg: 0
        property real w: 0
        property int frames: 0
        property real last: 0
        property int rest: 0
        // Milliseconds spent in the bindings a width change sets off, all frames together.
        property real spent: 0
        running: false

        // ASOBIA_BENCH=resize-after-page: the same drag, after the game page of the first
        // card has opened and closed (the author's lag shows only after a visit there).
        function afterPage() {
            // A game with a hero and a logo (src/fake_daemon.rs), so the page has art.
            const grid = smoke.shell.grid
            let card = grid.itemAtIndex(0)
            for (let i = 0; i < grid.count; ++i) {
                const c = grid.itemAtIndex(i)
                if (c && c.name === "Lantern Tide")
                    card = c
            }
            smoke.backend.log("bench page: " + card.name)
            smoke.shell.openDetail(card)
            pageVisit.start()
        }
        // What keeps running in the window: every object with `running` or `playing` set,
        // with the chain of its parents (a bench finding, not a check).
        function runningNow() {
            const found = []
            const seen = new Set()
            function walk(o, path, depth) {
                if (!o || seen.has(o) || depth > 60)
                    return
                seen.add(o)
                const name = String(o).replace(/_QMLTYPE_\d+|\(0x[0-9a-f]+\)/g, "")
                const here = path + "/" + (o.objectName || name)
                if (o.running === true || o.playing === true || o.playbackState === 1)
                    found.push(here)
                const kids = o.data || o.children || []
                for (let i = 0; i < kids.length; ++i)
                    walk(kids[i], here, depth + 1)
            }
            walk(smoke.shell.contentItem, "", 0)
            return found
        }
        function begin() {
            for (const r of runningNow())
                smoke.backend.log("bench running: " + r)
            smoke.shell.width = legs[0][0]
            w = legs[0][0]
            last = Date.now()
            smoke.backend.log("bench start")
            start()
        }
        onTriggered: {
            const now = Date.now()
            const grid = smoke.shell.grid
            const c = grid.itemAtIndex(0)
            // The first card's width on screen, the width a grid that follows the window
            // fluidly would give it (the layout's columns, unquantised), and how many of the
            // cards' springs run this frame.
            const page = smoke.page
            const room = page.layoutWidth - 2 * page.side
            const fluid = (room - (grid.columns - 1) * Theme.gridGap) / grid.columns
            let springs = 0
            for (const k of grid.contentItem.children)
                if (k.cardWidth !== undefined && k.visible)
                    springs += k.springsRunning()
            smoke.backend.log("bench frame " + frames + " dt " + (now - last) + " w " + Math.round(smoke.shell.width)
                              + " card " + (c ? c.cardWidth.toFixed(1) : "-") + " cols " + grid.columns
                              + " vis " + (c ? (c.cardWidth * c.shownScale).toFixed(2) : "0")
                              + " ideal " + fluid.toFixed(2) + " springs " + springs + " glide " + (c && c.gliding ? 1 : 0)
                              + " page " + (smoke.shell.gamePage.visible ? 1 : 0))
            last = now
            frames += 1
            if (leg >= legs.length) {
                rest += 1
                if (rest > 60) {
                    stop()
                    smoke.backend.log("bench end, bindings " + spent + " ms")
                    Qt.exit(0)
                }
                return
            }
            const to = legs[leg][1]
            const dir = to > w ? 1 : -1
            w = dir > 0 ? Math.min(to, w + 6) : Math.max(to, w - 6)
            const t0 = Date.now()
            smoke.shell.width = w
            spent += Date.now() - t0
            if (w === to)
                leg += 1
        }
    }

    // ---- ASOBIA_PROBE=marquee: the probe ticker brought into view and lit, then one picture
    // of it running (ASOBIA_SMOKE_SHOT, "-marquee"), to look at its faded edges as the GPU
    // draws them. One grab per run (see the shapes probe).
    Rectangle {
        parent: smoke.shell.contentItem
        visible: smoke.probe === "marquee"
        x: 24
        y: 24
        width: 208
        height: 64
        z: 999
        color: Theme.surfaceContainerHighest
    }
    Timer {
        id: marqueeProbe
        interval: 1300
        repeat: true
        property int n: 0
        onTriggered: {
            if (n === 0) {
                probeMarquee.parent = smoke.shell.contentItem
                probeMarquee.x = 48
                probeMarquee.y = 48
                probeMarquee.width = 160
                probeMarquee.z = 1000
                probeMarquee.active = true
            } else if (n === 2) {
                const base = smoke.backend.env("ASOBIA_SMOKE_SHOT").replace(/\.png$/, "")
                smoke.backend.smokeGrab(base + "-marquee.png", 0, 0, 256, 112, 3)
            } else if (n > 3) {
                Qt.exit(0)
            }
            n += 1
        }
    }

    // ---- ASOBIA_PROBE=card: a lit card (the synthetic pointer on it) as the GPU draws it: the
    // window three times as large, to look at the card's corners (ASOBIA_PROBE_CARD: which).
    Timer {
        id: cardProbe
        interval: 1200
        repeat: true
        property int n: 0
        property var card: null
        onTriggered: {
            if (n === 0) {
                card = smoke.shell.grid.itemAtIndex(parseInt(smoke.backend.env("ASOBIA_PROBE_CARD") || "1"))
                smoke.shell.pointerTest = true
                const p = card.mapToItem(null, card.width / 2, card.width * 0.7)
                smoke.backend.smokePointer(0, p.x, p.y)
            } else if (n === 2) {
                const base = smoke.backend.env("ASOBIA_SMOKE_SHOT").replace(/[.]png$/, "")
                smoke.backend.smokeGrab(base + "-card.png", 0, 0, smoke.shell.width, smoke.shell.height, parseInt(smoke.backend.env("ASOBIA_PROBE_ZOOM") || "3"))
            } else if (n > 3) {
                Qt.exit(0)
            }
            n += 1
        }
    }

    // ---- ASOBIA_BENCH=tint: what a re-tint of the window costs, frame by frame
    //
    // The window blends to another game's colours (as when a card is pointed at), every 600
    // ms, ten times over the library, then ten times over the settings page. Every frame logs
    // "bench tint <where> <blending 1|0> dt <ms>"; run it on the GPU.
    FrameAnimation {
        id: tintBench
        property int frames: 0
        property real last: 0
        property string where: "library"
        running: false
        onTriggered: {
            const now = Date.now()
            if (last > 0)
                smoke.backend.log("bench tint " + where + " " + (Theme.tint.running ? 1 : 0) + " dt " + (now - last))
            last = now
            frames += 1
            // ASOBIA_BLEND_STEPS: the blend's steps for this run (Theme.blendSteps; 0: every frame).
            if (frames === 1 && smoke.backend.env("ASOBIA_BLEND_STEPS") !== "")
                Theme.blendSteps = parseInt(smoke.backend.env("ASOBIA_BLEND_STEPS"))
            if (frames % 100 === 50) {
                const seeds = ["#c0392b", "#2e7d32", "#1e50a2", "#8e24aa", "#ef6c00"]
                Theme.setScheme(smoke.backend.seedScheme(seeds[(frames / 100 | 0) % seeds.length]), true)
            }
            if (frames === 1000) {
                smoke.shell.openSettings()
                where = "settings"
            } else if (frames === 2100) {
                stop()
                Qt.exit(0)
            }
        }
    }

    // ---- ASOBIA_BENCH=sort: what a sort change costs, over and over
    //
    // Most played, by name, recent, by name, ... with the keyboard on a card (the grid then
    // follows the current card to its new row) and with the mouse. Logs "bench sort <sort>
    // <keyboard|mouse> <ms>" for each change, once the cards of the one before have settled.
    // Best on the big library (smoke.ps1 big, or ASOBIA_FAKE=big).
    Timer {
        id: sortBench
        property int step: 0
        // ASOBIA_BENCH_SORT_MS: the wait between changes (a card that is lit for long enough
        // plays its trailer, and the change then has that to take down too).
        interval: parseInt(smoke.backend.env("ASOBIA_BENCH_SORT_MS") || "500")
        repeat: true
        onTriggered: {
            const order = [2, 0, 1, 0]
            const keyboard = (step / 8 | 0) % 2 === 0
            const s = order[step % order.length]
            if (step >= 32) {
                stop()
                Qt.exit(0)
                return
            }
            Theme.keyboard = keyboard
            smoke.page.focusCards()
            const t0 = Date.now()
            smoke.shell.setSort(s)
            smoke.backend.log("bench sort " + ["by name", "recent", "most played"][s] + " " + (keyboard ? "keyboard" : "mouse") + " " + (Date.now() - t0))
            step += 1
        }
    }

    // ---- ASOBIA_BENCH=parts: what it costs to make one of the card's parts
    //
    // Makes each part 100 times, one at a time, and logs "bench parts <part> <ms each>".
    Item {
        id: partsBench
        visible: false
        function run() {
            const parts = {
                "nothing": "Item {}",
                "Surface": "Surface {}",
                "StateLayer": "StateLayer {}",
                "FocusRing": "FocusRing {}",
                "MorphShape": "MorphShape { from: 'circle'; to: 'cookie9' }",
                "Icon": "Icon { name: 'play_arrow' }",
                "Tooltip": "Item { Tooltip { text: 'Play' } }",
                "Marquee": "Marquee { width: 150; text: 'A game title' }",
                "M3Text": "M3Text { text: 'A game title' }",
                "Spring": "Spring {}",
                "VideoSurface": "VideoSurface {}",
                "RoundedImage": "RoundedImage { width: 220; height: 330 }",
                "RectangularShadow": "RectangularShadow { width: 48; height: 48 }",
                "TapHandler": "Item { TapHandler {} HoverHandler {} }",
                "gradient": "Rectangle { width: 220; height: 330; radius: 16; antialiasing: true; gradient: Gradient { GradientStop { position: 0; color: Theme.fallbackTop(0.3) } GradientStop { position: 1; color: Theme.fallbackBottom(0.3) } } }",
                "plain rect": "Rectangle { width: 220; height: 330; radius: 16; antialiasing: true; color: 'red' }",
                "wrapped title": "M3Text { width: 192; role: 'headlineSmall'; sizeOverride: 27; weight: Theme.weightFallbackTitle; widthAxis: 110; text: 'A rather long game title 123'; wrapMode: Text.WordWrap; maximumLineCount: 4; elide: Text.ElideRight; lineHeightMode: Text.ProportionalHeight; lineHeight: 0.95; verticalAlignment: Text.AlignBottom; anchors.bottom: parent ? parent.bottom : undefined }",
                "wrapped title+lines": "M3Text { property var _l: []; width: 192; role: 'headlineSmall'; sizeOverride: 27; weight: Theme.weightFallbackTitle; widthAxis: 110; text: 'A rather long game title 123'; wrapMode: Text.WordWrap; maximumLineCount: 4; elide: Text.ElideRight; lineHeightMode: Text.ProportionalHeight; lineHeight: 0.95; verticalAlignment: Text.AlignBottom; onLineLaidOut: line => { _l.push(line.y) } }"
            }
            for (const name in parts) {
                const src = "import QtQuick
import QtQuick.Effects
import Asobia.Kit
import Asobia.App
" + parts[name]
                let list = []
                const t0 = Date.now()
                for (let i = 0; i < 100; i++)
                    list.push(Qt.createQmlObject(src, partsBench, "bench"))
                const ms = (Date.now() - t0) / 100
                smoke.backend.log("bench parts " + name + " " + ms.toFixed(3))
                for (const o of list)
                    o.destroy()
            }
            Qt.exit(0)
        }
    }

    // ---- ASOBIA_BENCH=picker: the colour picker's frames (pages/Settings.qml, "My colour")
    //
    // The settings open; "My colour" is chosen (the picker unfolds: phase "open"), then a
    // drag over the square is played one step per frame (phase "drag"). Every frame logs
    // "bench picker <phase> dt <ms>"; run it on the GPU (without QT_QPA_PLATFORM=offscreen).
    FrameAnimation {
        id: pickerBench
        property string phase: "wait"
        property int frames: 0
        property real last: 0
        property var picker: null
        running: false
        function begin() {
            smoke.shell.openSettings()
            last = Date.now()
            start()
        }
        function colourEntry() {
            let found = null
            const walk = item => {
                for (let i = 0; i < item.children.length && !found; i++) {
                    const c = item.children[i]
                    if (c.colourPicker !== undefined && c.row && c.row.key === "ui.color_source")
                        found = c
                    else
                        walk(c)
                }
            }
            walk(smoke.shell.settingsPage.view.contentItem)
            return found
        }
        onTriggered: {
            const now = Date.now()
            if (phase !== "wait")
                smoke.backend.log("bench picker " + phase + " dt " + (now - last))
            last = now
            frames += 1
            if (phase === "wait" && frames === 150) {
                smoke.shell.prefs.set("ui.color_source", "cover")
            } else if (phase === "wait" && frames === 250) {
                phase = "open"
                frames = 0
                smoke.shell.prefs.set("ui.color_source", "custom")
            } else if (phase === "open" && frames === 200) {
                // ASOBIA_PROBE=picker: one picture of the unfolded picker as the GPU draws it.
                if (smoke.probe === "picker") {
                    const row = colourEntry()
                    const at = row ? row.colourPicker.square.mapToItem(null, -24, -24) : Qt.point(0, 0)
                    const base = smoke.backend.env("ASOBIA_SMOKE_SHOT").replace(/[.]png$/, "")
                    smoke.backend.smokeGrab(base + "-picker.png", at.x, at.y, 460, 300, 2)
                }
                const e = colourEntry()
                picker = e ? e.colourPicker : null
                smoke.backend.log("bench picker: entry " + e + ", picker " + picker)
                phase = picker ? "drag" : "done"
                frames = 0
            } else if (phase === "drag") {
                // Round and round the square, as a hand would.
                const t = frames / 60
                picker.change(picker.hue, 0.5 + 0.4 * Math.cos(t), 0.5 + 0.4 * Math.sin(t), "drag")
                if (frames === 400) {
                    picker.keep()
                    phase = "done"
                }
            } else if (phase === "done") {
                stop()
                Qt.exit(0)
            }
        }
    }

    // The game page's visit before the bench: four seconds open, four to settle after.
    Timer {
        id: pageVisit
        interval: 4000
        property bool closed: false
        onTriggered: {
            if (!closed && smoke.backend.env("ASOBIA_BENCH_OFF") === "open") {
                // The drag with the page open.
                closed = true
                resizeBench.begin()
            } else if (!closed) {
                closed = true
                smoke.shell.closeDetail()
                restart()
            } else {
                const d = smoke.shell.gamePage
                smoke.backend.log("bench after page: visible " + d.visible + " recede " + d.recede
                                  + " covering " + d.covering + " lib layer " + smoke.page.layer.enabled
                                  + " lib visible " + smoke.page.visible)
                // ASOBIA_BENCH_OFF: what to take away before the drag, to find the cost.
                const off = smoke.backend.env("ASOBIA_BENCH_OFF").split(",")
                if (off.indexOf("page") >= 0)
                    d.visible = false
                if (off.indexOf("art") >= 0) {
                    d.hero = ""
                    d.logo = ""
                }
                if (off.indexOf("game") >= 0)
                    smoke.shell.selected = null
                resizeBench.begin()
            }
        }
    }

    // ---- the mouse over a card and its play button
    //
    // A synthetic mouse (Backend.smokePointer) walks over the third card. Every frame the
    // check notes whether the card is lit (`active`) and its play button hovered (`hot`); a
    // phase passes when it ends in the expected state and neither flipped more often than the
    // phase allows. This is what caught the blinking play button: the button under the pointer
    // took the hover away from the card, the card went dark, the button shrank away from under
    // the pointer, the card lit up again, and round again every quarter of a second.
    Item {
        id: pointer

        property var card: null
        property var steps: []
        property string phase: ""
        property int flipsActive: 0
        property int flipsHot: 0
        property var last: null
        // A glide moves the pointer once per frame from `from` to `to`.
        property point from
        property point to
        property int glideFrames: 0
        property int glideAt: 0

        function at(item, x, y) { return item.mapToItem(null, x, y) }
        // A point of the play button's resting 48 x 48 box, `dx`, `dy` from its top left.
        function button(dx, dy) { const q = card.quickItem; return at(q.parent, q.x + dx, q.y + dy) }
        function cover() { const c = card.coverItem; return at(c, c.width / 2, c.height / 3) }
        function away() { return at(card, card.width / 2, -12) }
        function send(kind, p) { smoke.backend.smokePointer(kind, p.x, p.y) }
        function moveTo(p) { send(0, p) }
        function click(p) { send(1, p); send(2, p) }
        function glide(a, b, frames) { from = a; to = b; glideFrames = frames; glideAt = 0 }
        function watch(name) { phase = name; flipsActive = 0; flipsHot = 0; last = null }
        // Ends the phase: the card must be `lit` and the button `hot` (or not), after at most
        // `maxActive` and `maxHot` flips on the way.
        function expect(lit, hot, maxActive, maxHot) {
            smoke.check("mouse " + phase + ": card " + (lit ? "lit" : "dark") + ", play button "
                        + (hot ? "hovered" : "not hovered") + " (flips: card " + flipsActive + ", button " + flipsHot + ")",
                        card.active === lit && card.quickItem.hot === hot && flipsActive <= maxActive && flipsHot <= maxHot)
            phase = ""
        }

        function start() {
            const shell = smoke.shell
            Theme.keyboard = false // as a real mouse move does
            // In the normal fake library the third card shows a played time ("61 h played").
            card = shell.grid.itemAtIndex(2)
            shell.pointerTest = true
            steps = [
                () => watch("away from the card"), () => moveTo(away()), 700, () => expect(false, false, 1, 0),
                () => watch("on the cover"), () => moveTo(cover()), 800, () => expect(true, false, 1, 0),
                () => smoke.shot("-hover"),
                () => watch("gliding from the cover onto the play button"), () => glide(cover(), button(24, 24), 30), 1300,
                () => expect(true, true, 0, 1),
                () => smoke.shot("-hover-play"),
                () => watch("at the play button's right edge"), () => moveTo(button(46, 24)), 500, () => expect(true, true, 0, 0),
                () => watch("at the play button's top edge"), () => moveTo(button(24, 2)), 500, () => expect(true, true, 0, 0),
                () => watch("just right of the play button"), () => moveTo(button(50, 24)), 500, () => expect(true, false, 0, 1),
                () => watch("in the corner of the play button's box, off its circle"), () => moveTo(button(3, 3)), 500,
                () => expect(true, false, 0, 0),
                () => watch("away from the card again"), () => moveTo(away()), 900, () => expect(false, false, 1, 1),
                () => watch("from outside straight onto the play button"), () => moveTo(button(24, 24)), 1000,
                () => expect(true, true, 1, 1),
                () => watch("away from the card once more"), () => moveTo(away()), 900, () => expect(false, false, 1, 1),
                () => watch("from outside straight onto the play button's edge"), () => moveTo(button(45, 24)), 1000,
                () => expect(true, true, 1, 1),
                () => click(button(24, 24)), 400,
                // Plays: the daemon starts it (the card's button moves on), asks first (the
                // launch sheet), or the store's download opens (the snackbar says so).
                () => smoke.check("a click on the play button plays, and does not open the page",
                                  !shell.detailOpen && (shell.playStateOf(card.gameId) !== "idle" || shell.launchSheet.open
                                                        || (shell.snackbar.shown && shell.snackbar.message.indexOf(card.name) >= 0))),
                () => { shell.launchSheet.open = false }, 300,
                () => click(cover()), 500,
                () => smoke.check("a click on the cover opens the game page", shell.detailOpen),
                () => shell.closeDetail(), 500,
                () => { shell.pointerTest = false; tint.start() }
            ]
            next()
        }
        function next() {
            while (steps.length > 0) {
                const s = steps.shift()
                if (typeof s === "number") {
                    pause.interval = s
                    pause.restart()
                    return
                }
                s()
            }
        }
        Timer {
            id: pause
            onTriggered: pointer.next()
        }
        FrameAnimation {
            running: pointer.card !== null
            onTriggered: {
                const p = pointer
                if (p.glideAt < p.glideFrames) {
                    p.glideAt += 1
                    const t = p.glideAt / p.glideFrames
                    p.moveTo(Qt.point(p.from.x + (p.to.x - p.from.x) * t, p.from.y + (p.to.y - p.from.y) * t))
                }
                if (p.phase === "")
                    return
                const now = { active: p.card.active, hot: p.card.quickItem.hot }
                if (p.last !== null) {
                    p.flipsActive += now.active !== p.last.active ? 1 : 0
                    p.flipsHot += now.hot !== p.last.hot ? 1 : 0
                }
                p.last = now
            }
        }
    }

    // ---- the window's colour under the pointer (Main.qml, "dynamic colour")
    //
    // Runs after the mouse walk, before `trailers`. Every change of the window's source colour
    // (Theme.sourceColor: a new scheme is on its way) is counted. First the colours of covers
    // (scripts/smoke.ps1 makes the pictures, src/fake_daemon.rs hands them to two games that
    // send no colour of their own): nothing is worked out before it is wanted; the pointer
    // resting on such a card changes the window once, straight to the cover's colour (never to
    // the game's own hue on the way); both pictures give their main colour. The grid scrolled under a
    // still pointer (the content moved frame by frame, as a wheel or a scrollbar moves it, and
    // a flick) must change nothing, also once it stops; a sweep of the pointer across a row of
    // cards changes nothing on the way and at most once after it rests on the last card, and
    // then the window wears that game; closing the game page with the pointer resting on
    // another card changes nothing.
    Item {
        id: tint

        property var steps: []
        property int changes: 0
        property real since: 0
        property real memBefore: 0
        // A frame-by-frame scroll of the grid (contentY), there and back twice.
        property bool ramping: false
        property real rampStart: 0
        property real rampFrom: 0
        property real rampSpan: 0
        readonly property int rampMs: 1600
        // A glide of the pointer, by time.
        property point from
        property point to
        property real glideStart: 0
        property real glideMs: 0
        property var restCard: null
        property real h0: 0
        // The fake daemon's games with a cover and no colour (src/fake_daemon.rs, COVERS), and
        // the main colour of their pictures (scripts/smoke.ps1, New-SmokeCovers). The big
        // library copies them: game i is a copy of base game i % 8.
        readonly property bool big: smoke.fake === "big"
        readonly property string orbitId: big ? "local-big-3" : "local-0193a5e2-0001"
        readonly property string gardenId: big ? "local-big-6" : "local-0193a5e2-0002"
        readonly property color orbitColour: "#e0622a"
        readonly property color gardenColour: "#3f8f3a"
        property var orbitCard: null
        property var seen: []
        // waitFor(): a condition checked every frame until it holds or the time is up.
        property var until: null
        property bool ok: false

        Connections {
            target: Theme
            function onSourceColorChanged() {
                tint.changes += 1
                tint.seen.push(Theme.sourceColor)
            }
        }

        function count() {
            changes = 0
            seen = []
            since = Date.now()
        }
        // The hue of `c` within `degrees` of `want`'s (an orange stays orange).
        function hueNear(c, want, degrees) {
            const hue = Qt.lighter(c, 1).hsvHue
            const a = hue * 360, b = want.hsvHue * 360
            const d = Math.abs(a - b) % 360
            return hue >= 0 && Math.min(d, 360 - d) <= degrees
        }
        // The card of a game, if it is on screen below the top bar.
        function cardOnScreen(id) {
            const grid = smoke.shell.grid
            const row = smoke.backend.indexOf(id)
            const c = row >= 0 ? grid.itemAtIndex(row) : null
            if (c === null)
                return null
            const p = coverPoint(c)
            const top = smoke.page.mapToItem(null, 0, Theme.topBarHeight).y
            return p.y > top + 4 && p.y < smoke.shell.height - 8 ? c : null
        }
        // The cover colour of a game, asked for until it arrives (at most 3 s).
        function coverColour(id) {
            requestScheme(id)
            return waitFor(() => smoke.backend.seedSource(id) !== "pending", 3000)
        }
        function requestScheme(id) {
            return smoke.backend.requestScheme(id)
        }
        function perSecond() {
            return (changes * 1000 / Math.max(1, Date.now() - since)).toFixed(1)
        }
        function coverPoint(c) {
            const item = c.coverItem
            return item.mapToItem(null, item.width / 2, item.height / 3)
        }
        function moveTo(p) {
            smoke.backend.smokePointer(0, p.x, p.y)
        }
        function sourceOf(id) {
            const s = smoke.backend.requestScheme(id)
            return s === "" ? "" : s.split(",")[0]
        }

        function start() {
            const shell = smoke.shell
            const page = smoke.page
            const grid = shell.grid
            Theme.keyboard = false
            shell.pointerTest = true
            page.scrollToTop()
            memBefore = smoke.backend.smokeMemoryMb()
            const b = smoke.backend
            steps = [
                () => {
                    smoke.check("tint: a cover's colour is not worked out before it is wanted (" + b.seedSource(orbitId) + ")",
                                b.seedSource(orbitId) === "pending")
                    orbitCard = cardOnScreen(orbitId)
                    count()
                    if (orbitCard !== null)
                        moveTo(coverPoint(orbitCard))
                    else
                        requestScheme(orbitId)
                    return waitFor(() => b.seedSource(orbitId) !== "pending"
                                   && (orbitCard === null || Theme.sourceColor === sourceOf(orbitId)), 3000)
                },
                () => {
                    const source = sourceOf(orbitId)
                    smoke.check("tint: a JPEG cover gives its main colour (" + b.seedSource(orbitId) + " " + source
                                + ", the picture's " + orbitColour + ")",
                                ok && b.seedSource(orbitId) === "cover" && hueNear(source, orbitColour, 12))
                    if (orbitCard !== null)
                        smoke.check("tint: resting on a card whose cover is still being read changes the colours once, "
                                    + "straight to the cover's (" + seen.join(" ") + ")",
                                    seen.length === 1 && seen[0] === source)
                    else
                        smoke.backend.log("tint: the cover game is not on the first screen, the rest on it is skipped")
                    return coverColour(gardenId)
                },
                () => {
                    const source = sourceOf(gardenId)
                    smoke.check("tint: a PNG cover gives its main colour (" + b.seedSource(gardenId) + " " + source
                                + ", the picture's " + gardenColour + ")",
                                ok && b.seedSource(gardenId) === "cover" && hueNear(source, gardenColour, 12))
                },
                // A short window, so even the small library scrolls.
                () => { h0 = shell.height; shell.height = shell.minimumHeight },
                300,
                // The pointer rests on a card of the first column: the column with the most rows
                // (in the small library the second row has one card).
                () => moveTo(coverPoint(grid.itemAtIndex(0))),
                700,
                // The grid scrolls under the still pointer, frame by frame, there and back twice.
                () => {
                    const end = grid.originY + grid.contentHeight + grid.bottomMargin - grid.height
                    rampFrom = page.scrollTop
                    rampSpan = Math.max(0, Math.min(600, end - rampFrom))
                    count()
                    rampStart = Date.now()
                    ramping = true
                },
                rampMs,
                () => { ramping = false },
                700,
                () => {
                    smoke.backend.log("tint: the grid scrolled " + Math.round(rampSpan) + " px there and back twice under a still pointer in "
                                      + rampMs + " ms, then rested: " + changes + " scheme changes (" + perSecond() + " a second)")
                    smoke.check("tint: scrolling under a still pointer changes no colours (" + changes + " changes, "
                                + Math.round(rampSpan) + " px scrolled)", rampSpan > 100 && changes === 0)
                    count()
                    grid.flick(0, grid.contentY - page.scrollTop < 50 ? -2500 : 2500)
                },
                200,
                () => waitStill(),
                700,
                () => {
                    smoke.backend.log("tint: a flick under a still pointer and a rest: " + changes + " scheme changes ("
                                      + perSecond() + " a second)")
                    smoke.check("tint: a flick under a still pointer changes no colours (" + changes + " changes)", changes === 0)
                    page.scrollToTop()
                },
                300,
                // A sweep of the pointer across the first row, about a quarter of a second a card,
                // then a rest on the last card of the sweep.
                () => moveTo(coverPoint(grid.itemAtIndex(0))),
                700,
                () => {
                    const k = Math.max(1, Math.min(4, grid.columns - 1, grid.count - 1))
                    restCard = grid.itemAtIndex(k)
                    from = coverPoint(grid.itemAtIndex(0))
                    to = coverPoint(restCard)
                    glideMs = 250 * k
                    count()
                    glideStart = Date.now()
                },
                () => waitGlide(),
                () => {
                    smoke.backend.log("tint: a sweep across " + Math.round(glideMs / 250) + " cards in " + glideMs + " ms: "
                                      + changes + " scheme changes (" + perSecond() + " a second)")
                    smoke.check("tint: sweeping across cards changes no colours on the way (" + changes + " changes)", changes === 0)
                    count()
                },
                900,
                () => {
                    const want = sourceOf(restCard.gameId)
                    smoke.backend.log("tint: resting after the sweep: " + changes + " scheme changes")
                    smoke.check("tint: resting on a card after a sweep changes the colours at most once, to that game's ("
                                + changes + " changes, " + Theme.sourceColor + ", the game's " + want + ")",
                                changes <= 1 && want !== "" && Theme.sourceColor === want)
                    shell.openDetail(restCard)
                },
                700,
                // The page closes with the pointer resting on another card: nothing changes until
                // the pointer moves.
                () => {
                    moveTo(coverPoint(grid.itemAtIndex(0)))
                    count()
                    shell.closeDetail()
                },
                900,
                () => {
                    smoke.backend.log("tint: the game page closed over a still pointer: " + changes + " scheme changes")
                    smoke.check("tint: closing the game page over another card changes no colours (" + changes + " changes)",
                                changes === 0)
                    smoke.backend.smokePointer(0, 40, shell.height - 140)
                    shell.pointerTest = false
                    shell.height = h0
                    page.scrollToTop()
                },
                300,
                () => {
                    smoke.backend.log("tint: private memory " + memBefore.toFixed(1) + " -> "
                                      + smoke.backend.smokeMemoryMb().toFixed(1) + " MB over the walk")
                    trailers.start()
                }
            ]
            next()
        }
        // Holds the walk until the grid stops moving (a flick), at most 4 s.
        property real waitDeadline: 0
        property string waiting: ""
        function waitStill() {
            waiting = "still"
            waitDeadline = Date.now() + 4000
            return "wait"
        }
        function waitGlide() {
            waiting = "glide"
            waitDeadline = Date.now() + glideMs + 2000
            return "wait"
        }
        function waitFor(condition, ms) {
            until = condition
            ok = false
            waiting = "until"
            waitDeadline = Date.now() + ms
            return "wait"
        }
        function next() {
            while (steps.length > 0) {
                const s = steps.shift()
                if (typeof s === "number") {
                    tintPause.interval = s
                    tintPause.restart()
                    return
                }
                if (s() === "wait")
                    return
            }
        }
        Timer {
            id: tintPause
            onTriggered: tint.next()
        }
        FrameAnimation {
            running: tint.ramping || tint.waiting !== ""
            onTriggered: {
                const t = tint
                const grid = smoke.shell.grid
                const now = Date.now()
                if (t.ramping) {
                    // A triangle wave: 0 -> span -> 0 -> span -> 0.
                    const phase = ((now - t.rampStart) / (t.rampMs / 2)) % 1
                    grid.contentY = t.rampFrom + t.rampSpan * (phase < 0.5 ? phase * 2 : 2 - phase * 2)
                }
                if (t.waiting === "glide") {
                    const k = Math.min(1, (now - t.glideStart) / t.glideMs)
                    t.moveTo(Qt.point(t.from.x + (t.to.x - t.from.x) * k, t.from.y + (t.to.y - t.from.y) * k))
                    if (k >= 1) {
                        t.waiting = ""
                        t.next()
                    }
                } else if (t.waiting === "still" && (!grid.moving || now > t.waitDeadline)) {
                    t.waiting = ""
                    t.next()
                } else if (t.waiting === "until") {
                    t.ok = t.until()
                    if (t.ok || now > t.waitDeadline) {
                        t.waiting = ""
                        t.next()
                    }
                }
            }
        }
    }

    // ---- trailers (kit/qml/VideoSurface.qml): a lit card's preview and the game page's hero
    //
    // Runs after the mouse walk, before `extra`, on the first card with a trailer (the fake
    // daemon gives Lantern Tide one). Nothing plays before Theme.trailerDelay; then the video's first
    // frame arrives and it fades in over the cover; when the card goes dark the player is
    // destroyed; the Feather mode and reduced motion play nothing; 50 more cycles leave no
    // player, memory or threads behind; the game page plays the trailer under its scrim, whose
    // bottom stays seamless, and stops it on Back. The software renderer of this test draws
    // no video (it needs the GPU): what the clip looks like is ASOBIA_PROBE=video's job.
    Item {
        id: trailers

        property var steps: []
        property var card: null
        property real litAt: 0
        property bool reducedBefore: false
        // waitFor(): a condition checked every frame until it holds or the time is up.
        property var until: null
        property real deadline: 0
        property bool ok: false
        property real waitedMs: 0
        property real waitStart: 0
        // The hover cycles.
        property int cycle: 0
        property string cyclePhase: ""
        property real phaseStart: 0
        property real memBefore: 0
        property int threadsBefore: 0
        property real memAfter: 0
        property int threadsAfter: 0
        property int stuck: 0
        property var samples: []
        property var threadSamples: []
        // The online trailer that downloads as it plays.
        property bool onlineSawIndicator: false
        property bool onlinePillPlaced: false
        property bool onlineSawPartial: false
        property string onlineStateAtFrame: ""
        property real onlineOpenedAt: 0
        // Play through the fake daemon: the play time before a session, the labels seen.
        property real launchBefore: 0
        property bool sawStarting: false
        property bool sawFinishing: false
        property bool sawCopying: false
        // Measured play and stop cycles (ASOBIA_TRAILER_CYCLES, default 50), after `warmup`.
        readonly property int cycles: Math.max(20, parseInt(smoke.backend.env("ASOBIA_TRAILER_CYCLES")) || 50)
        readonly property int warmup: 80

        function coverPoint() {
            const c = card.coverItem
            return c.mapToItem(null, c.width / 2, c.height / 3)
        }
        function pointAtCover() {
            const p = coverPoint()
            smoke.backend.smokePointer(0, p.x, p.y)
        }
        function away() {
            smoke.backend.smokePointer(0, 40, smoke.shell.height - 140)
        }
        function waitFor(condition, ms) {
            until = condition
            ok = false
            waitStart = Date.now()
            deadline = waitStart + ms
            waiter.start()
            return "wait"
        }
        // A game's play time as its row has it (the card's role, from the backend).
        function playtimeRow(id) {
            const row = smoke.backend.indexOf(id)
            const c = row >= 0 ? smoke.shell.grid.itemAtIndex(row) : null
            return c ? c.playtime : -1
        }

        function start() {
            const shell = smoke.shell
            const grid = shell.grid
            const detail = shell.gamePage
            // The first card on screen with a trailer (the fake daemon gives Lantern Tide one).
            card = null
            for (let i = 0; i < Math.min(grid.count, 12) && card === null; i++) {
                const c = grid.itemAtIndex(i)
                if (c && c.trailer !== "")
                    card = c
            }
            if (smoke.fake === "hostile") {
                // Trailers the window must not play arrive as no trailer at all.
                const bad = ["local-hostile-markup", "local-hostile-long", "local-hostile-control"]
                const kept = bad.filter(id => {
                    const row = smoke.backend.indexOf(id)
                    const c = row >= 0 ? grid.itemAtIndex(row) : null
                    return c === null || c.trailer !== ""
                })
                smoke.check("trailers: http, script and qrc trailers from the daemon are dropped"
                            + (kept.length ? " (not: " + kept.join(", ") + ")" : ""), kept.length === 0)
            }
            if (card === null && smoke.fake === "big") {
                // The first screen of the big library is all copies of a game without one.
                smoke.backend.log("trailers: no card on the first screen has a trailer in the big library, skipped")
                extra.start()
                return
            }
            if (card === null || card.trailer === "") {
                smoke.check("trailers: a card on screen has a trailer from the fake daemon (ASOBIA_FAKE_TRAILERS set?)", false)
                extra.start()
                return
            }
            shell.pointerTest = true
            steps = [
                () => {
                    smoke.check("trailers: the daemon's trailer path reaches the card as a file URL",
                                card.trailer.indexOf("file:///") === 0)
                    pointAtCover()
                    litAt = Date.now()
                },
                Math.round(Theme.trailerDelay * 0.6),
                () => smoke.check("trailers: a lit card loads nothing before the hover delay ("
                                  + Theme.trailerDelay + " ms)", card.active && !card.previewing && !card.previewItem.loaded),
                () => waitFor(() => card.previewItem.playing && card.previewItem.shown > 0.99, 5000),
                () => {
                    const v = card.previewItem
                    smoke.backend.log("trailers: first frame " + v.firstFrameMs + " ms after the delay, faded in "
                                      + Math.round(Date.now() - litAt) + " ms after the card lit")
                    smoke.check("trailers: a lit card plays its trailer after the delay and fades it in", ok && card.previewing)
                    smoke.check("trailers: the player has no audio output", v.loaded && v.silent)
                    smoke.check("trailers: the cover stays under the video as its poster",
                                card.coverArt !== null && card.coverArt.visible)
                    smoke.shot("-trailer-card")
                    away()
                },
                () => waitFor(() => !card.previewItem.loaded, 3000),
                () => smoke.check("trailers: the card goes dark, the video fades out and its player is destroyed ("
                                  + Math.round(waitedMs) + " ms)", ok && !card.previewing),
                // The Feather mode and reduced motion: no video at all.
                () => { Theme.feather = true; pointAtCover() },
                Theme.trailerDelay + 700,
                () => {
                    smoke.check("trailers: in the Feather mode a lit card plays nothing",
                                card.active && !card.previewing && !card.previewItem.loaded)
                    away()
                    Theme.feather = false
                    reducedBefore = Theme.reducedMotion
                    Theme.reducedMotion = true
                },
                300,
                () => pointAtCover(),
                Theme.trailerDelay + 700,
                () => {
                    smoke.check("trailers: with reduced motion a lit card plays nothing",
                                card.active && !card.previewing && !card.previewItem.loaded)
                    away()
                    Theme.reducedMotion = reducedBefore
                },
                300,
                // Cycles (see `cycler`): play to the first frame, stop, wait until the player is
                // gone. Memory and threads must come back.
                () => {
                    cycle = 0
                    stuck = 0
                    samples = []
                    threadSamples = []
                    cyclePhase = "on"
                    phaseStart = Date.now()
                    card.previewing = true
                    cycler.start()
                    return "wait"
                },
                () => {
                    const grid = smoke.shell.grid
                    let players = 0
                    for (let i = 0; i < grid.count; i++) {
                        const c = grid.itemAtIndex(i)
                        if (c && c.previewItem.loaded)
                            players += 1
                    }
                    // A decoder that is not freed keeps 5 MB or more (its frames and threads); after
                    // the warm-up the heap only wanders: allow 30 MB over the measured cycles (0.6
                    // MB a cycle over 50; ASOBIA_TRAILER_CYCLES=250 makes the check finer).
                    const mem = memAfter - memBefore
                    smoke.backend.log("trailers: " + cycles + " cycles after " + warmup + " to warm up: private memory "
                                      + memBefore.toFixed(1) + " -> " + memAfter.toFixed(1) + " MB (means of ten cycles), threads "
                                      + threadsBefore + " -> " + threadsAfter)
                    smoke.check("trailers: " + cycles + " play and stop cycles all reach a first frame and free the player ("
                                + stuck + " stuck, " + players + " players left)", stuck === 0 && players === 0)
                    smoke.check("trailers: " + cycles + " cycles leave no memory behind (" + (mem >= 0 ? "+" : "")
                                + mem.toFixed(1) + " MB, at most 30)",
                                memBefore > 0 && mem < 30)
                    // A decoder that is not freed keeps its threads: 50 of them would add dozens;
                    // the pools alone moved the most by up to 8 over four smoke -All runs.
                    smoke.check("trailers: " + cycles + " cycles leave no decoder threads behind (most of the first"
                                + " and of the last ten cycles: " + threadsBefore + " -> " + threadsAfter + ", at most +20)",
                                threadsBefore > 0 && threadsAfter <= threadsBefore + 20)
                    smoke.shell.pointerTest = false
                    smoke.shell.openDetail(card)
                },
                // The game page: the trailer behind the title, under the scrim.
                () => waitFor(() => smoke.shell.gamePage.heroVideo.playing && smoke.shell.gamePage.heroVideo.shown > 0.99, 6000),
                () => {
                    const detail = smoke.shell.gamePage
                    const video = detail.heroVideo
                    const hero = detail.heroItem
                    const scrim = detail.heroScrim
                    smoke.check("hero: the trailer plays once the page is open (first frame "
                                + video.firstFrameMs + " ms after it started)", ok)
                    const kids = Array.from(hero.children)
                    smoke.check("hero: the video lies under the scrim (with the art, read as one by the spot's blur)",
                                video.parent === detail.heroMedia && kids.indexOf(detail.heroMedia) >= 0
                                && kids.indexOf(detail.heroMedia) < kids.indexOf(scrim))
                    smoke.check("hero: the video ends inside the scrim's opaque part (" + Math.round(video.height) + " of "
                                + Math.round(hero.height) + " px)", video.height >= hero.height * 0.9 && video.height <= hero.height)
                    // The page's corners at the top; at the bottom its own on the light theme's
                    // island, none where it fades into the page.
                    smoke.check("hero: the video's corners are the art's (top the page's, bottom "
                                + (detail.island ? "rounded on the island" : "square under the fade") + ")",
                                video.topLeftRadius === Theme.cornerExtraLarge && video.topRightRadius === Theme.cornerExtraLarge
                                && Math.abs(video.bottomLeftRadius - (detail.island ? Theme.cornerExtraLarge : 0)) < 0.5)
                    // Across the video's bottom edge, everything is the colour under the hero.
                    // In the side margins, where nothing but the scrim lies (the poster and the
                    // title stand between them).
                    const xs = [detail.side / 2, hero.width - detail.side / 2]
                    const ys = [video.height - 1.5, video.height + 0.5, hero.height - 0.5, hero.height + 0.5]
                    let seams = []
                    for (const x of xs) {
                        for (const y of ys) {
                            const p = hero.mapToItem(null, x, y)
                            const px = smoke.backend.smokePixel(p.x, p.y)
                            if (!smoke.near(px, detail.containerColor))
                                seams.push(smoke.hex(px) + " at " + Math.round(y))
                        }
                    }
                    smoke.check("hero: no edge at the scrim's bottom with the video playing (pixels "
                                + (seams.length ? seams.join(", ") : "all " + detail.containerColor) + ")", seams.length === 0)
                    smoke.check("hero: the player has no audio output", video.silent)
                    smoke.shot("-trailer-hero")
                    smoke.whileMinimized(() => {
                        smoke.check("hero: minimising releases the decoder without a fade",
                                    !video.wanted && !video.loaded)
                    })
                },
                () => waitFor(() => smoke.shell.gamePage.heroVideo.playing, 6000),
                () => {
                    smoke.check("hero: the muted preview may play again when restored",
                                ok && !Theme.videoSuspended && smoke.shell.gamePage.heroVideo.silent)
                    smoke.shell.closeDetail()
                },
                () => waitFor(() => !smoke.shell.gamePage.heroVideo.loaded && smoke.shell.flyingId === "", 4000),
                () => smoke.check("hero: Back fades the trailer out and destroys its player", ok),
                () => { Theme.feather = true; smoke.shell.openDetail(card) },
                1600,
                () => {
                    const video = smoke.shell.gamePage.heroVideo
                    smoke.check("hero: in the Feather mode the page plays no trailer", !video.loaded && video.shown === 0)
                    smoke.shell.closeDetail()
                },
                1200,
                () => {
                    Theme.feather = false
                    if (!smoke.ordinary)
                        return
                    // Download on the page of a game that is not installed (Moss and Iron).
                    const row = smoke.backend.indexOf("steam-900003")
                    const other = row >= 0 ? grid.itemAtIndex(row) : null
                    smoke.check("download: the game that is not installed is on screen", other !== null)
                    if (other)
                        smoke.shell.openDetail(other)
                },
                1600,
                () => {
                    if (!smoke.ordinary)
                        return
                    const detail = smoke.shell.gamePage
                    smoke.check("download: a game that is not installed has Download instead of Play ("
                                + detail.playButton.label + ")",
                                detail.playButton.icon === "download" && detail.playButton.label === qsTrId("game.download"))
                    // A game that is not installed has no folder to show: the button is not offered.
                    smoke.check("folder: a game that is not installed does not offer its folder",
                                !detail.folderButton.visible && !smoke.shell.installedNow(smoke.shell.selected))
                    // The fake daemon only counts the call: nothing is opened, no store starts.
                    if (smoke.shell.selected && smoke.shell.selected.gameId === "steam-900003")
                        detail.playButton.clicked()
                    smoke.shell.closeDetail()
                },
                1200,
                // An Epic game the player owns and has not installed (protocol 1.15): Download
                // is off, a line under it says why, and a press asks the daemon nothing (the
                // snackbar says the same line).
                () => {
                    if (!smoke.ordinary)
                        return
                    const id = "epic-zephyrvale-0d4e2c1b9a8f7e65"
                    const row = smoke.backend.indexOf(id)
                    if (row >= 0)
                        grid.positionViewAtIndex(row, GridView.Contain)
                    const owned = smoke.shell.cardOf(id)
                    smoke.check("no download: the owned Epic game is on screen", owned !== null)
                    if (owned)
                        smoke.shell.openDetail(owned)
                },
                1600,
                () => {
                    if (!smoke.ordinary)
                        return
                    const detail = smoke.shell.gamePage
                    smoke.check("no download: the owned Epic game's Download is off (" + detail.installBlock + ")",
                                detail.installBlock === "later" && !detail.playButton.enabled
                                && detail.playButton.icon === "download")
                    smoke.check("no download: a line under it says why",
                                detail.installNote.visible && detail.installNote.text === qsTrId("game.install_later"))
                    smoke.shot("-page-no-download")
                    smoke.shell.install(smoke.shell.selected)
                    smoke.check("no download: a press says the same line",
                                smoke.shell.snackbar.shown && smoke.shell.snackbar.message === qsTrId("game.install_later")
                                && smoke.backend.installBlockOf("epic-zephyrvale-0d4e2c1b9a8f7e65") === "later")
                    // Enter on the page takes the same way (Keys.onReturnPressed).
                    detail.forceActiveFocus()
                    smoke.backend.smokeKey(Qt.Key_Return, 0)
                },
                // Long enough for an ask of the daemon to arrive, if one was sent.
                1000,
                () => {
                    if (!smoke.ordinary)
                        return
                    const asked = smoke.backend.smokeInstallCalls()
                    smoke.check("no download: neither the press nor Enter asked the daemon (" + asked + ")",
                                asked.split(",").indexOf("epic-zephyrvale-0d4e2c1b9a8f7e65") < 0)
                    // The page follows the library's row, not the copy of the game it opened
                    // with: a stale copy that says installed still gets no Play and no Download.
                    const detail = smoke.shell.gamePage
                    const opened = smoke.shell.selected
                    smoke.shell.selected = Object.assign({}, opened, { installed: true })
                    smoke.check("no download: the page follows the library, not what it opened with ("
                                + detail.installed + ", " + detail.installBlock + ")",
                                !detail.installed && detail.installBlock === "later" && !detail.playButton.enabled)
                    smoke.shell.selected = opened
                    smoke.shell.closeDetail()
                },
                1200,
                // The folder button on the page of an installed game (Lantern Tide): one press,
                // one ask of the daemon, for that game (the fake records it and opens nothing).
                () => {
                    if (!smoke.ordinary)
                        return
                    const row = smoke.backend.indexOf("steam-900001")
                    const lantern = row >= 0 ? grid.itemAtIndex(row) : null
                    smoke.check("folder: the installed game is on screen", lantern !== null)
                    if (lantern)
                        smoke.shell.openDetail(lantern)
                },
                1600,
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    const button = smoke.shell.gamePage.folderButton
                    smoke.check("folder: an installed game offers its folder",
                                smoke.backend.canOpenFolder && button.visible && smoke.shell.installedNow(smoke.shell.selected))
                    smoke.check("folder: the library's load count is known (" + smoke.backend.libraryRevision + ")",
                                smoke.backend.libraryRevision >= 1)
                    smoke.check("folder: nothing is asked before the press", smoke.backend.smokeFolderCalls() === "")
                    button.clicked()
                    return waitFor(() => smoke.backend.smokeFolderCalls() !== "", 5000)
                },
                () => {
                    if (!smoke.ordinary)
                        return
                    const calls = smoke.backend.smokeFolderCalls()
                    smoke.check("folder: a press asks the daemon once, for that game (" + calls + ")",
                                ok && calls === "steam-900001")
                    smoke.shell.closeDetail()
                },
                1200,
                // ---- Play through the fake daemon (src/fake_launch.rs; nothing is started).
                // Quiet Orbit: nobody knows where its saves are, so the window asks first.
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    launchBefore = smoke.shell.playtimeOf("local-0193a5e2-0001", playtimeRow("local-0193a5e2-0001"))
                    smoke.shell.play({ gameId: "local-0193a5e2-0001", name: "Quiet Orbit" })
                    return waitFor(() => smoke.shell.launchSheet.open && smoke.shell.launchSheet.settled, 5000)
                },
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    const sheet = smoke.shell.launchSheet
                    smoke.check("launch: unknown save paths ask first (" + sheet.title + ": " + sheet.body() + ")",
                                ok && sheet.mode === "no_saves" && sheet.body().indexOf("Quiet Orbit") >= 0
                                && sheet.title === qsTrId("launch.no_saves.title"))
                    smoke.check("launch: the question offers Launch and Cancel (" + sheet.goButton.label + ", "
                                + sheet.cancelButton.label + ")",
                                sheet.goButton.label === qsTrId("launch.go") && sheet.cancelButton.visible
                                && sheet.cancelButton.label === qsTrId("launch.cancel"))
                    smoke.check("launch: nothing starts before the answer",
                                smoke.shell.playStateOf("local-0193a5e2-0001") === "idle")
                    smoke.shot("-launch-no-saves")
                    return undefined
                },
                // The picture is taken on the next frame: the answer waits for it (clicked at
                // once, the picture caught the dialog closing, its buttons greyed out).
                300,
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    const sheet = smoke.shell.launchSheet
                    sawStarting = false
                    sheet.goButton.clicked()
                    // On its way out the dialog takes no clicks, but its buttons keep their
                    // colours (greyed out, Launch looked unavailable: the design review).
                    smoke.check("launch: the closing question's buttons are off but keep their look",
                                !sheet.open && !sheet.goButton.enabled && sheet.goButton.looksEnabled
                                && sheet.cancelButton.looksEnabled)
                    return waitFor(() => {
                        sawStarting = sawStarting || smoke.shell.playStateOf("local-0193a5e2-0001") === "launching"
                        return smoke.shell.playStateOf("local-0193a5e2-0001") === "running"
                    }, 6000)
                },
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    const card = smoke.shell.cardOf("local-0193a5e2-0001")
                    smoke.check("launch: Launch goes on without a copy: starting, then the game runs (card: "
                                + (card ? card.playState : "not on screen") + ")",
                                ok && sawStarting && !smoke.shell.launchSheet.open
                                && smoke.backend.playStateOf("local-0193a5e2-0001") === "running"
                                && (card === null || card.playState === "running"))
                    smoke.check("launch: an active game suspends videos across the window",
                                smoke.backend.gameBusy && Theme.videoSuspended)
                    sawFinishing = false
                    sawCopying = false
                    return waitFor(() => {
                        const state = smoke.shell.playStateOf("local-0193a5e2-0001")
                        sawFinishing = sawFinishing || state === "finishing"
                        sawCopying = sawCopying || state === "exiting"
                        return state === "idle"
                    }, 8000)
                },
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    const card = smoke.shell.cardOf("local-0193a5e2-0001")
                    const after = playtimeRow("local-0193a5e2-0001")
                    smoke.check("launch: a launch without a copy never says it saves one (finishing "
                                + sawFinishing + ", saving a copy " + sawCopying + ")",
                                sawFinishing && !sawCopying
                                && Format.playLabel("finishing", true) === qsTrId("game.play_finishing")
                                && Format.playLabel("finishing", true) !== qsTrId("game.play_exiting"))
                    smoke.check("launch: after the session the card says Play again and its play time grew ("
                                + launchBefore + " -> " + after + " s)",
                                ok && after === launchBefore + 25 * 60 && smoke.shell.playtimeOf("local-0193a5e2-0001", -1) === after
                                && (card === null || (card.playState === "idle" && card.playtime === after)))
                    smoke.check("launch: videos released after the game returned to idle",
                                !smoke.backend.gameBusy && !Theme.videoSuspended)
                    // Saltwind Harbor: its copy would miss files; the window says so and asks.
                    smoke.shell.play({ gameId: "steam-900005", name: "Saltwind Harbor" })
                    return waitFor(() => smoke.shell.launchSheet.open && smoke.shell.launchSheet.settled, 6000)
                },
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    const sheet = smoke.shell.launchSheet
                    smoke.check("launch: an incomplete copy says what it misses and asks (" + sheet.body() + ")",
                                ok && sheet.mode === "incomplete" && sheet.missing === 2
                                && sheet.body().indexOf("2") >= 0 && sheet.body().indexOf("Saltwind Harbor") >= 0
                                && sheet.goButton.label === qsTrId("launch.go"))
                    smoke.shot("-launch-incomplete")
                    return undefined
                },
                300,
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    const sheet = smoke.shell.launchSheet
                    // The keyboard's way out: Esc keeps everything as it was.
                    Theme.keyboard = true
                    sheet.focusFirst()
                    smoke.backend.smokeKey(Qt.Key_Escape, 0)
                    return waitFor(() => !sheet.open, 3000)
                },
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    Theme.keyboard = false
                    smoke.check("launch: Esc closes the question and launches nothing",
                                ok && smoke.shell.playStateOf("steam-900005") === "idle")
                    // A failure of an earlier launch never takes the place of the question about
                    // the game just pressed (27.11.2026: after one game's launch failed, Play on
                    // another showed the first one's failure). Saltwind Harbor's job fails half a
                    // second after it starts; Quiet Orbit's question comes at once.
                    smoke.shell.play({ gameId: "steam-900005", name: "Saltwind Harbor" })
                    smoke.shell.play({ gameId: "local-0193a5e2-0001", name: "Quiet Orbit" })
                    return waitFor(() => smoke.shell.launchSheet.waiting.length > 0, 6000)
                },
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    const sheet = smoke.shell.launchSheet
                    smoke.check("launch: another game's failure waits while the sheet asks about the game just pressed ("
                                + sheet.title + ")",
                                ok && sheet.open && sheet.mode === "no_saves" && sheet.game.gameId === "local-0193a5e2-0001"
                                && sheet.title === qsTrId("launch.no_saves.title") && sheet.body().indexOf("Quiet Orbit") >= 0
                                && sheet.body().indexOf("Saltwind") < 0 && sheet.waiting.length === 1)
                    sheet.cancelButton.clicked()
                    return waitFor(() => sheet.open && sheet.game && sheet.game.gameId === "steam-900005", 4000)
                },
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    const sheet = smoke.shell.launchSheet
                    smoke.check("launch: the failure that waited comes once the sheet closed, with its own game ("
                                + sheet.body() + ")",
                                ok && sheet.mode === "incomplete" && sheet.body().indexOf("Saltwind Harbor") >= 0
                                && sheet.waiting.length === 0 && smoke.shell.playStateOf("local-0193a5e2-0001") === "idle")
                    sheet.cancelButton.clicked()
                    return waitFor(() => !sheet.open && sheet.settled, 4000)
                },
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    smoke.check("launch: closing it launches nothing and leaves nothing waiting",
                                ok && !smoke.shell.launchSheet.open && smoke.shell.launchSheet.waiting.length === 0
                                && smoke.shell.playStateOf("steam-900005") === "idle")
                    // The page's Play: Hollow Bell Station, never played.
                    const row = smoke.backend.indexOf("steam-900004")
                    const bell = row >= 0 ? grid.itemAtIndex(row) : null
                    smoke.check("launch: the never played game is on screen", bell !== null)
                    if (bell)
                        smoke.shell.openDetail(bell)
                },
                1600,
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    const detail = smoke.shell.gamePage
                    smoke.check("game page: Play before a launch (" + detail.playButton.label + ")",
                                detail.playButton.label === qsTrId("game.play") && detail.playtime === 0)
                    sawStarting = false
                    detail.playButton.clicked()
                    return waitFor(() => {
                        sawStarting = sawStarting || detail.playButton.label === qsTrId("game.play_launching")
                        return detail.playButton.label === qsTrId("game.play_running")
                    }, 6000)
                },
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    const detail = smoke.shell.gamePage
                    smoke.check("game page: the button says Starting, then Playing (" + detail.playButton.label + ", "
                                + detail.playButton.icon + ")",
                                ok && sawStarting && detail.playButton.icon === "stadia_controller")
                    smoke.shot("-launch-playing")
                    return waitFor(() => detail.playButton.label === qsTrId("game.play"), 8000)
                },
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    const detail = smoke.shell.gamePage
                    smoke.check("game page: after the session Play again, and the time played shows ("
                                + detail.playtime + " s)", ok && detail.playtime === 25 * 60 && detail.lastPlayed > 0)
                    smoke.shell.closeDetail()
                },
                1200,
                () => {
                    if (!smoke.ordinary)
                        return
                    // A trailer only the online lookup gives (Saltwind Harbor).
                    const row = smoke.backend.indexOf("steam-900005")
                    const online = row >= 0 ? grid.itemAtIndex(row) : null
                    smoke.check("online trailer: the game is on screen without a listed trailer",
                                online !== null && online.trailer === "")
                    onlineSawIndicator = false
                    onlinePillPlaced = false
                    onlineSawPartial = false
                    onlineStateAtFrame = ""
                    onlineOpenedAt = Date.now()
                    if (online)
                        smoke.shell.openDetail(online)
                },
                // The fake daemon downloads it as it grows (src/fake_stream.rs): the loading
                // indicator shows while it is pending, the first frame comes before the
                // download is complete, and it plays to the end once the end is there.
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    return waitFor(() => {
                        const detail = smoke.shell.gamePage
                        onlineSawIndicator = onlineSawIndicator
                            || (detail.trailerLoading && detail.trailerIndicator.visible)
                        if (detail.trailerIndicator.visible && !onlinePillPlaced) {
                            const pill = detail.trailerIndicator, ledger = detail.ledgerItem
                            onlinePillPlaced = true
                            smoke.check("online trailer: the loading pill stands in the art's bottom-right corner, above the ledger ("
                                        + Math.round(pill.x) + ", " + Math.round(pill.y) + ")",
                                        pill.x > detail.width / 2 && pill.y + pill.height <= ledger.y
                                        && pill.y + pill.height <= detail.heroItem.height - detail.side + 0.5
                                        && Math.abs(pill.x + pill.width - (ledger.x + ledger.width)) <= 1
                                        && Math.abs(pill.width - (pill.children.find(c => c.spacing !== undefined).implicitWidth + pill.padStart + pill.padEnd)) <= 1
                                        && pill.text.indexOf("%") < 0)
                        }
                        onlineSawPartial = onlineSawPartial || detail.onlineState === "partial"
                        const met = detail.heroVideo.playing && detail.heroVideo.shown > 0.99
                        if (detail.heroVideo.playing && onlineStateAtFrame === "")
                            onlineStateAtFrame = detail.onlineState
                        return met
                    }, smoke.backend.env("ASOBIA_FAKE_ONLINE_TRAILER") !== "" ? 30000 : 15000)
                },
                () => {
                    if (!smoke.ordinary)
                        return undefined
                    const detail = smoke.shell.gamePage
                    smoke.backend.log("online trailer: first frame " + detail.heroVideo.firstFrameMs
                                      + " ms after the page covered, " + Math.round(Date.now() - onlineOpenedAt)
                                      + " ms after it opened; the download was " + onlineStateAtFrame + " then")
                    smoke.check("online trailer: game.trailer's clip plays behind the title ("
                                + (detail.onlineTrailer !== "" ? "url given" : "none") + (detail.heroVideo.error !== "" ? ", player error " + detail.heroVideo.error : "")
                                + ", first frame " + detail.heroVideo.firstFrameMs + " ms)",
                                ok && detail.onlineTrailer !== "")
                    smoke.check("online trailer: the loading indicator shows while it is on its way", onlineSawIndicator)
                    // Saltwind Harbor has a logo and no hero art, and Steam's place for its logo at
                    // the bottom centre (src/fake_daemon.rs), which the page does not use: above
                    // Play by the logo's gap, at its leading edge, over the game's colours.
                    const lb = detail.logoBoxItem, play = detail.playButton
                    const r = lb.mapToItem(detail, 0, 0, lb.width, lb.height)
                    const playAt = play.mapToItem(detail, 0, 0)
                    smoke.check("page without hero art: the logo stands above Play, not where the store sets it ("
                                + Math.round(r.x) + ", " + Math.round(r.y) + ", " + Math.round(r.width) + " x "
                                + Math.round(r.height) + "; Play at " + Math.round(playAt.x) + ", " + Math.round(playAt.y) + ")",
                                detail.hero === "" && detail.logoImage.visible
                                && Math.abs(r.x - playAt.x) <= 1
                                && Math.abs(r.y + r.height - (playAt.y - Theme.gameLogoGap)) <= 1)
                    if (smoke.backend.env("ASOBIA_FAKE_ONLINE_TRAILER") !== "")
                        return undefined
                    smoke.check("online trailer: it plays before the download is complete (the download was "
                                + onlineStateAtFrame + " at the first frame)",
                                onlineSawPartial && onlineStateAtFrame === "partial")
                    return waitFor(() => !detail.trailerIndicator.visible, 3000)
                },
                () => {
                    if (!smoke.ordinary || smoke.backend.env("ASOBIA_FAKE_ONLINE_TRAILER") !== "")
                        return undefined
                    smoke.check("online trailer: the indicator is gone once the trailer plays", ok)
                    const video = smoke.shell.gamePage.heroVideo
                    return waitFor(() => video.ends >= 1 && video.playing
                                   && smoke.shell.gamePage.onlineState === "complete", 15000)
                },
                () => {
                    if (!smoke.ordinary)
                        return
                    const detail = smoke.shell.gamePage
                    if (smoke.backend.env("ASOBIA_FAKE_ONLINE_TRAILER") === "")
                        smoke.check("online trailer: the grown trailer plays to its end and starts again ("
                                    + detail.heroVideo.ends + " ends, download " + detail.onlineState
                                    + (detail.heroVideo.error !== "" ? ", player error " + detail.heroVideo.error : "") + ")", ok)
                    smoke.shell.closeDetail()
                },
                1200,
                // Opened again: asked anew; "stalled" hides the indicator; closing the page
                // stops following (red team I2 to I4).
                () => {
                    if (!smoke.ordinary)
                        return
                    const row = smoke.backend.indexOf("steam-900005")
                    const online = row >= 0 ? grid.itemAtIndex(row) : null
                    if (online)
                        smoke.shell.openDetail(online)
                },
                1600,
                () => {
                    if (!smoke.ordinary)
                        return
                    const detail = smoke.shell.gamePage
                    smoke.check("online trailer: an opening asks the daemon again (" + detail.onlineState + ")",
                                detail.onlineState === "complete" && detail.onlineTrailer !== "")
                    const was = detail.onlineState
                    detail.onlineState = "pending"
                    const waits = detail.trailerLoading
                    detail.onlineState = "stalled"
                    smoke.check("online trailer: \"stalled\" stops the loading indicator",
                                waits && !detail.trailerLoading)
                    detail.onlineState = was
                    smoke.backend.requestTrailer("steam-900005")
                    smoke.shell.closeDetail()
                    smoke.check("online trailer: closing the page stops following its trailer ("
                                + smoke.backend.trailersFollowed() + " left)", smoke.backend.trailersFollowed() === 0)
                },
                1200,
                () => extra.start()
            ]
            next()
        }
        function next() {
            while (steps.length > 0) {
                const s = steps.shift()
                if (typeof s === "number") {
                    trailerPause.interval = s
                    trailerPause.restart()
                    return
                }
                if (s() === "wait")
                    return
            }
        }
        Timer {
            id: trailerPause
            onTriggered: trailers.next()
        }
        FrameAnimation {
            id: waiter
            running: false
            onTriggered: {
                const t = trailers
                const now = Date.now()
                const met = t.until()
                if (!met && now < t.deadline)
                    return
                stop()
                t.ok = met
                t.waitedMs = now - t.waitStart
                Qt.callLater(t.next)
            }
        }
        // Play and stop the preview directly (no hover delay): `warmup` cycles, then `cycles`
        // measured ones. The private memory is sampled after every measured cycle; what counts
        // is the mean of the last ten samples against the mean of the first ten (a single
        // sample swings by 10 to 20 MB as the heap is trimmed). Over 150 and 250 cycles
        // (18.11.2026) it rose for the first 80 or so (the allocator, FFmpeg and the driver fill
        // their pools) and then stayed level.
        FrameAnimation {
            id: cycler
            running: false
            onTriggered: {
                const t = trailers
                const v = t.card.previewItem
                const now = Date.now()
                if (t.cyclePhase === "on") {
                    if (!v.playing && now - t.phaseStart < 4000)
                        return
                    if (!v.playing)
                        t.stuck += 1
                    t.card.previewing = false
                    t.cyclePhase = "off"
                    t.phaseStart = now
                    return
                }
                if (v.loaded && now - t.phaseStart < 4000)
                    return
                if (v.loaded)
                    t.stuck += 1
                t.cycle += 1
                // Collect the destroyed players' JavaScript garbage every cycle, so memory shows
                // what is really kept.
                gc()
                const measured = t.cycle - t.warmup
                if (measured > 0) {
                    t.samples.push(smoke.backend.smokeMemoryMb())
                    t.threadSamples.push(smoke.backend.smokeThreads())
                    if (measured % 10 === 0)
                        smoke.backend.log("trailers: cycle " + measured + ", private memory "
                                          + t.samples[t.samples.length - 1].toFixed(1) + " MB, threads "
                                          + smoke.backend.smokeThreads())
                }
                if (measured >= t.cycles) {
                    stop()
                    const mean = list => list.reduce((a, b) => a + b, 0) / Math.max(1, list.length)
                    t.memBefore = mean(t.samples.slice(0, 10))
                    t.memAfter = mean(t.samples.slice(-10))
                    // Threads: the most of the first and of the last ten cycles. Thread pools
                    // (Qt's, FFmpeg's, the driver's) start and retire threads on their own, so
                    // one sample swings between 17 and 31 here.
                    t.threadsBefore = Math.max.apply(null, t.threadSamples.slice(0, 10))
                    t.threadsAfter = Math.max.apply(null, t.threadSamples.slice(-10))
                    Qt.callLater(t.next)
                    return
                }
                t.card.previewing = true
                t.cyclePhase = "on"
                t.phaseStart = now
            }
        }
    }

    // ---- scrolling, the game page's flight there and back, a live resize
    //
    // Runs after the mouse walk. Steps are functions and pauses (ms), as in `pointer`; a
    // function that returns "wait" holds the walk until a frame watcher below calls next().
    Item {
        id: extra

        property var steps: []
        property var card: null
        property var under: null
        property real h0: 0
        property real w0: 0
        property string firstStore: ""
        // The wheel and scrollbar checks: where the grid was, where the thumb was.
        property real scrollFrom: 0
        property real thumbFrom: 0
        // The page walk: the theme's switches as they were.
        property var pageWas: ({})

        // At width `w`: the first row of cards starts below the header's controls (the sort
        // buttons and the Filters button), however many lines they take.
        function headerClear(w, mustWrap) {
            const page = smoke.page
            const grid = smoke.shell.grid
            page.scrollToTop()
            const controls = page.headerControls
            const bottom = controls.mapToItem(page, 0, controls.height).y
            const lines = Math.round((controls.height + controls.spacing) / (40 + controls.spacing))
            let top = 1e9
            for (let i = 0; i < Math.min(grid.columns, grid.count); i++) {
                const c = grid.itemAtIndex(i)
                if (c)
                    top = Math.min(top, c.body.mapToItem(page, 0, 0).y)
            }
            smoke.check("width " + w + " px: the first row of cards starts below the sort and filter controls ("
                        + lines + " line" + (lines === 1 ? "" : "s") + ", " + Math.round(top - bottom) + " px clear)",
                        top < 1e9 && top >= bottom + 12 && (!mustWrap || lines >= 2))
            smoke.shot("-width-" + w)
        }

        // The navigation rail at the window's height now: its parts (kit/qml/NavRail.qml,
        // shownParts) stand one under the other without touching, inside the rail, with room
        // between the destinations and the buttons at the bottom that still drags the window.
        // `fits`: every destination is in view and nothing scrolls (from the window's minimum
        // height up). Otherwise the destinations must scroll, and the keyboard's focus must
        // bring the last and the first of them into view.
        function railClear(label, fits) {
            const rail = smoke.shell.navRail
            const frame = smoke.shell.windowFrame
            const measure = () => rail.shownParts().map(p => (
                { name: p.name, top: p.rect.y, bottom: p.rect.y + p.rect.height, mid: p.rect.x + p.rect.width / 2,
                  left: p.rect.x, right: p.rect.x + p.rect.width,
                  whole: Math.abs(p.rect.height - p.item.height) < 0.5 }))
            const parts = measure()
            const clashes = []
            for (let i = 1; i < parts.length; i++) {
                const a = parts[i - 1], b = parts[i]
                // Side by side (the expanded rail's settings and theme) is no clash either.
                const beside = b.left >= a.right + 3.5 || a.left >= b.right + 3.5
                if (b.top < a.bottom + 3.5 && !beside)
                    clashes.push(a.name + " / " + b.name + " (" + Math.round(b.top - a.bottom) + " px)")
            }
            const last = parts[parts.length - 1]
            if (parts[0].top < 0 || last.bottom > rail.height - 8)
                clashes.push("outside the rail")
            const names = parts.map(p => p.name)
            const lastDest = parts.filter(p => p.name.indexOf("destination") === 0).pop()
            const firstFoot = parts.find(p => p.name === "theme" || p.name === "settings")
            const gap = lastDest && firstFoot ? firstFoot.top - lastDest.bottom : -1
            const missing = ["menu", "continue", "theme", "settings"].filter(n => names.indexOf(n) < 0)
            if (fits) {
                for (let i = 0; i < rail.destinations.length; i++)
                    if (names.indexOf("destination " + (i + 1)) < 0)
                        missing.push("destination " + (i + 1))
            }
            let drags = true
            let buttonsOurs = true
            if (frame.custom) {
                const hit = (x, y) => { const p = rail.mapToItem(null, x, y); return frame.hitAt(p.x, p.y) }
                drags = gap >= 11.5 && hit(rail.width / 2, lastDest.bottom + gap / 2) === "caption"
                buttonsOurs = parts.filter(p => p.name !== "brand")
                    .every(p => hit(p.mid, (p.top + p.bottom) / 2) === "client")
            }
            smoke.check("rail, " + label + " at " + Math.round(rail.height) + " px: its parts do not overlap ("
                        + (clashes.length ? clashes.join(", ") : Math.round(gap) + " px above the bottom buttons")
                        + (missing.length ? "; hidden: " + missing.join(", ") : "")
                        + (rail.destinationsScroll ? "; the destinations scroll" : "") + ")",
                        !rail.moving && clashes.length === 0 && missing.length === 0 && gap >= 11.5
                        && rail.destinationsScroll === !fits)
            if (frame.custom)
                smoke.check("rail, " + label + ": the gap above the bottom buttons drags the window, the buttons stay the app's",
                            drags && buttonsOurs)
            smoke.shot("-rail-" + label.replace(/ /g, "-") + "-" + Math.round(rail.height))
            if (!rail.expanded) {
                // Every label under its icon fits its line, in its bold (selected) form too,
                // and the line lies inside the rail.
                const cut = []
                for (let i = 0; i < rail.destinations.length; i++) {
                    const t = rail.destinationItem(i).label
                    const p = t.mapToItem(rail, 0, 0)
                    if (t.implicitWidth > t.width + 0.5 || p.x < 0 || p.x + t.width > rail.width + 0.5)
                        cut.push(t.text)
                }
                smoke.check("rail, " + label + ": no label is cut (rail " + Math.round(rail.width) + " px"
                            + (cut.length ? "; cut: " + cut.join(", ") : "") + ")", cut.length === 0)
            }
            if (!fits) {
                const shows = index => measure().some(p => p.name === "destination " + (index + 1) && p.whole)
                const lastIndex = rail.destinations.length - 1
                rail.destinationItem(lastIndex).forceActiveFocus(Qt.TabFocusReason)
                const lastShown = shows(lastIndex)
                rail.destinationItem(0).forceActiveFocus(Qt.BacktabFocusReason)
                smoke.check("rail, " + label + ": the focus scrolls the last and the first destination into view",
                            lastShown && shows(0))
                smoke.page.focusCards()
            }
        }

        // The cards the grid holds now (in view and in its cache), by game id.
        function cardsNow() {
            const grid = smoke.shell.grid
            const found = {}
            for (const c of grid.contentItem.children)
                if (c.gameId !== undefined && c.gameId !== "" && c.visible && c.body.visible)
                    found[c.gameId] = c
            return found
        }
        readonly property var sortNames: ["by name", "recent", "most played"]
        property string sortCurrent: ""
        property int sortResets: 0
        // A sort change, checked on the spot: before any frame, every card that was there and
        // still is shows where it was (slot plus the spring's offset).
        function sortTo(s) {
            const shell = smoke.shell
            const grid = shell.grid
            const name = sortNames[s]
            const before = cardsNow()
            const was = {}
            for (const id in before) {
                const c = before[id]
                was[id] = { x: c.x + c.body.x, y: c.y + c.body.y, slotX: c.x, slotY: c.y }
            }
            sortCurrent = grid.currentItem ? grid.currentItem.gameId : ""
            sortResets = smoke.resets
            const focusWas = shell.activeFocusItem
            const onCard = grid.currentItem !== null && grid.currentItem.activeFocus
            sortWatch.watch(name, before)
            const t0 = Date.now()
            shell.setSort(s)
            const ms = Date.now() - t0
            const after = cardsNow()
            let stayed = 0, off = 0, moved = 0, worst = 0
            for (const id in after) {
                if (!was[id])
                    continue
                const c = after[id]
                stayed += 1
                const d = Math.hypot(c.x + c.body.x - was[id].x, c.y + c.body.y - was[id].y)
                worst = Math.max(worst, d)
                if (d > 1) {
                    off += 1
                    smoke.backend.log("sort " + name + ": " + id + " starts " + Math.round(d) + " px away from where it was")
                }
                if (Math.abs(c.x - was[id].slotX) > 0.5 || Math.abs(c.y - was[id].slotY) > 0.5)
                    moved += 1
            }
            const resets = smoke.resets - sortResets
            smoke.backend.log("sort " + name + ": setSort took " + ms + " ms, " + resets + " reset(s), "
                              + stayed + " cards stayed, " + moved + " of them move")
            if (smoke.fake === "big") {
                // As quick as the reset before row moves (80 to 150 ms here, software
                // rendering); with the focus on a card the grid also builds the cards around
                // it, far down.
                smoke.check("sort " + name + " (big library): a reset, in " + ms + " ms (at most 300)",
                            resets === 1 && ms <= 300)
            } else {
                smoke.check("sort " + name + ": rows move, no reset (" + resets + "), in " + ms + " ms (at most 100)",
                            resets === 0 && ms <= 100)
                smoke.check("sort " + name + ": every card in view starts from its old place (" + off + " of " + stayed
                            + " off, worst " + worst.toFixed(1) + " px; " + moved + " move)",
                            stayed > 0 && off === 0 && moved > 0)
            }
            const cur = grid.currentItem
            const focusNow = shell.activeFocusItem
            smoke.check("sort " + name + ": the current card keeps its game (" + (cur ? cur.gameId : "none")
                        + "), the focus stays " + (onCard ? "on it" : "on the sort buttons")
                        + (focusNow === focusWas ? "" : " (was " + focusWas + ", now " + focusNow + ")"),
                        cur !== null && cur.gameId === sortCurrent
                        && (onCard ? cur.activeFocus : focusNow === focusWas && focusNow !== null))
        }
        // A sort changed by a click (the mouse: no keyboard mode, the focus stays on the card it
        // was on, the sort buttons take none): the grid stays at the top and its first card is
        // the current one, wherever the card that was current lands in the new order.
        function sortByClick(s) {
            const shell = smoke.shell
            const grid = shell.grid
            const page = smoke.page
            // A press of the mouse ends keyboard mode (the shell's PointHandler).
            Theme.keyboard = false
            shell.setSort(s)
            smoke.check("sort " + sortNames[s] + " by a click: the grid stays at the top (" + Math.round(grid.contentY)
                        + ", top " + Math.round(page.scrollTop) + "), the first card is current (" + grid.currentIndex + "), the focus on it ("
                        + (grid.currentItem !== null && grid.currentItem.activeFocus) + ", " + shell.activeFocusItem + ")",
                        Math.abs(grid.contentY - page.scrollTop) < 0.5 && grid.currentIndex === 0
                        && grid.currentItem !== null && grid.currentItem.activeFocus)
        }
        function sortByClickSettled(s) {
            const grid = smoke.shell.grid
            smoke.check("sort " + sortNames[s] + " by a click: still at the top once the cards have landed",
                        Math.abs(grid.contentY - smoke.page.scrollTop) < 0.5 && grid.currentIndex === 0)
        }
        // A moment later: the cards have landed in their slots, and the grid is in the new order.
        function sortSettled(s) {
            const shell = smoke.shell
            const grid = shell.grid
            const b = smoke.backend
            let flying = 0
            const now = cardsNow()
            for (const id in now) {
                const c = now[id]
                if (Math.abs(c.body.x) > 0.5 || Math.abs(c.body.y) > 0.5 || c.body.opacity < 0.99)
                    flying += 1
            }
            const first = grid.itemAtIndex(0)
            let ordered = true
            for (let i = 1; i < Math.min(grid.count, 40); i++) {
                const p = grid.itemAtIndex(i - 1), q = grid.itemAtIndex(i)
                if (!p || !q)
                    continue
                if (s === 1 && p.lastPlayed < q.lastPlayed)
                    ordered = false
                if (s === 2 && p.playtime < q.playtime)
                    ordered = false
            }
            smoke.check("sort " + sortNames[s] + ": settled, in the new order (" + flying + " cards still moving)",
                        flying === 0 && ordered && grid.count === b.count && grid.currentItem !== null
                        && grid.currentItem.gameId === sortCurrent)
        }

        function start() {
            const shell = smoke.shell
            const page = smoke.page
            const grid = shell.grid
            const detail = shell.gamePage
            // The pointer leaves the grid, so no card is lit meanwhile.
            smoke.backend.smokePointer(0, 40, shell.height - 140)
            steps = [
                () => {
                    page.scrollToTop()
                    const header = grid.headerItem.mapToItem(page, 0, 0).y
                    smoke.check("the grid fills the page, its top starts below the top bar (header at "
                                + Math.round(header) + " px)",
                                grid.y === 0 && grid.topMargin === Theme.topBarHeight
                                && Math.abs(header - Theme.topBarHeight) < 0.5)
                    w0 = shell.width
                },
                // The header's height follows its controls at every width: no card of the
                // first row may reach into the sort buttons or the Filters button, also when
                // they wrap (600 px is below the window's minimum width, but there they must
                // wrap, so the case is checked even where a real window never gets). A pause
                // after each, so its screenshot shows that width.
                () => { shell.width = shell.minimumWidth }, 700, () => headerClear(shell.minimumWidth, false), 200,
                () => { shell.width = 1100 }, 700, () => headerClear(1100, false), 200,
                () => { shell.width = 1280 }, 700, () => headerClear(1280, false), 200,
                () => { shell.width = 1920 }, 700, () => headerClear(1920, false), 200,
                () => { shell.width = 600 }, 700, () => headerClear(600, true), 200,
                // The rail at the window's minimum height, collapsed and expanded (by its menu
                // button: a wide window leaves it collapsed), where everything fits; below the
                // minimum (a maximised window on a small screen), where the destinations scroll;
                // and back at the start height.
                () => { shell.width = 1600; h0 = shell.height; shell.height = shell.minimumHeight }, 900,
                () => railClear("collapsed", true), 200,
                () => { shell.width = 2560 }, 900,
                () => smoke.check("rail: a wide window leaves it collapsed", !shell.navRail.expanded),
                () => { shell.navRail.expanded = true }, 900, () => railClear("expanded", true), 200,
                () => { shell.navRail.expanded = false; shell.width = 1600; shell.height = 420 }, 900,
                () => railClear("below the minimum", false), 200,
                () => { shell.height = h0 }, 400,
                () => railClear("collapsed", true), 200,
                () => { shell.width = w0 }, 700,
                // The filter sheet, by keyboard: open, toggle, the live count, apply, the badge,
                // clear, Esc, focus back on the button, Tab kept inside.
                () => {
                    const button = page.filtersButton
                    Theme.keyboard = true
                    button.forceActiveFocus()
                    smoke.backend.smokeKey(Qt.Key_Return, 0)
                },
                800,
                () => {
                    const sheet = shell.filterSheet
                    const b = smoke.backend
                    smoke.check("filters: Enter on the Filters button opens the sheet", sheet.open && sheet.visible)
                    const box = sheet.box.mapToItem(sheet, 0, 0)
                    smoke.check("filters: the dialog stands in the middle, at most 640 px wide ("
                                + Math.round(sheet.box.width) + " x " + Math.round(sheet.box.height) + ")",
                                Math.abs(box.y + sheet.box.height / 2 - sheet.height / 2) < 2
                                && sheet.box.width <= 640)
                    smoke.check("filters: the focus is in the sheet", sheet.holds(shell.activeFocusItem))
                    const ids = b.stores
                    const missing = []
                    for (let i = 0; i < ids.length; i++)
                        if (!sheet.chip("store:" + ids[i]))
                            missing.push(ids[i])
                    smoke.check("filters: a store option per store in the library (" + Array.from(ids).join(", ") + ")",
                                ids.length > 0 && missing.length === 0)
                    smoke.check("filters: sections with headings, data-driven (" + sheet.sections.map(s => s.title).join(" | ") + ")",
                                sheet.sections.length === (b.accounts.length > 0 ? 4 : 3)
                                && sheet.sections.every(s => s.title !== "" && s.title.indexOf("filters.") !== 0))
                    const keys = b.accounts
                    let noChip = 0
                    for (let i = 0; i < keys.length; i++)
                        if (!sheet.chip("account:" + keys[i]))
                            noChip += 1
                    smoke.check("filters: an account option per account (" + keys.length + ")", noChip === 0)
                    smoke.check("filters: Show counts every game with no filters (" + sheet.showButton.label + ")",
                                sheet.matching === b.total && sheet.showButton.label.indexOf(String(b.total)) >= 0)
                    smoke.check("filters: Clear all is off with nothing chosen", !sheet.clearButton.enabled)
                    if (shell.windowFrame.custom)
                        smoke.check("hit test: the scrim over the top strip is the app's",
                                    shell.windowFrame.hitAt(shell.width / 2, 6) === "client")
                    smoke.shot("-filters")
                    // A mouse click on a chip: it toggles the chip and nothing behind the sheet.
                    const p = sheet.chip("installed").mapToItem(null, sheet.chip("installed").width / 2,
                                                                sheet.chip("installed").height / 2)
                    smoke.backend.smokePointer(0, p.x, p.y)
                    smoke.backend.smokePointer(1, p.x, p.y)
                    smoke.backend.smokePointer(2, p.x, p.y)
                },
                400,
                () => {
                    const sheet = shell.filterSheet
                    smoke.check("filters: a click on a chip toggles it (" + sheet.chip("installed").selected + ")",
                                sheet.chip("installed").selected)
                    smoke.check("filters: no card behind the sheet lights up under the pointer ("
                                + (shell.activeCard ? shell.activeCard.name : "none") + ")",
                                shell.activeCard === null)
                    smoke.check("filters: a click on a chip reaches nothing behind the sheet (sheet open "
                                + sheet.open + ", game page " + shell.detailOpen + ", snackbar "
                                + shell.snackbar.shown + ")",
                                sheet.open && !shell.detailOpen && !shell.snackbar.shown)
                    const p = sheet.chip("installed").mapToItem(null, sheet.chip("installed").width / 2,
                                                                sheet.chip("installed").height / 2)
                    // Clicked again at once: Qt makes the second press a double click.
                    smoke.backend.smokePointer(1, p.x, p.y)
                    smoke.backend.smokePointer(2, p.x, p.y)
                    smoke.backend.smokePointer(4, p.x, p.y)
                    smoke.backend.smokePointer(2, p.x, p.y)
                },
                400,
                () => {
                    const sheet = shell.filterSheet
                    smoke.check("filters: a double click reaches nothing behind the sheet (game page "
                                + shell.detailOpen + ", snackbar " + shell.snackbar.shown + ")",
                                sheet.open && !shell.detailOpen && !shell.snackbar.shown)
                    smoke.check("filters: a second click turns the chip off", !sheet.chip("installed").selected
                                && sheet.open && !shell.detailOpen)
                    // A click on the sheet's own background, left of its title.
                    const p = sheet.box.mapToItem(null, 8, 36)
                    smoke.backend.smokePointer(0, p.x, p.y)
                    smoke.backend.smokePointer(1, p.x, p.y)
                    smoke.backend.smokePointer(2, p.x, p.y)
                },
                400,
                () => {
                    const sheet = shell.filterSheet
                    smoke.check("filters: a click on the sheet's background keeps it open and reaches nothing behind",
                                sheet.open && !shell.detailOpen && !shell.snackbar.shown)
                },
                200,
                () => {
                    // Space on the Installed chip.
                    const sheet = shell.filterSheet
                    const b = smoke.backend
                    sheet.chip("installed").forceActiveFocus()
                    b.smokeKey(Qt.Key_Space, 0)
                },
                300,
                () => {
                    const sheet = shell.filterSheet
                    const b = smoke.backend
                    const want = b.countMatching(page.search.query, 1, [], [])
                    smoke.check("filters: Space toggles a chip, the count follows live (Show " + sheet.matching + ", "
                                + sheet.showButton.label + ")",
                                sheet.chip("installed").selected && sheet.matching === want && want < b.total
                                && sheet.showButton.label.indexOf(String(want)) >= 0)
                    smoke.check("filters: nothing applies before Show (" + b.count + " of " + b.total + " shown)",
                                b.count === b.total && shell.filters.length === 0)
                    firstStore = b.stores[0]
                    sheet.chip("store:" + firstStore).toggled()
                },
                300,
                () => {
                    const sheet = shell.filterSheet
                    const b = smoke.backend
                    const want = b.countMatching(page.search.query, 1, [firstStore], [])
                    smoke.check("filters: a store narrows the count (" + firstStore + ": " + sheet.matching + ")",
                                sheet.matching === want && sheet.draft.length === 2)
                    // Tab and Shift+Tab stay in the sheet: through the window's Tab shortcut and
                    // through a Tab key that reaches the sheet itself.
                    let inside = true
                    for (let i = 0; i < 12; i++) {
                        shell.tabFocus(i % 3 !== 2)
                        inside = inside && sheet.holds(shell.activeFocusItem)
                    }
                    b.smokeKey(Qt.Key_Tab, 0)
                    inside = inside && sheet.holds(shell.activeFocusItem)
                    b.smokeKey(Qt.Key_Backtab, 0)
                    inside = inside && sheet.holds(shell.activeFocusItem)
                    smoke.check("filters: Tab and Shift+Tab keep the focus in the sheet", inside)
                    // Two at once: the language choice comes over the open filters (as a launch
                    // failure or a dropped file can). Only the topmost keeps the focus.
                    shell.chooseLanguage(sheet.showButton)
                },
                500,
                () => {
                    const sheet = shell.filterSheet
                    const lang = shell.languageSheet
                    const b = smoke.backend
                    let onTop = lang.holds(shell.activeFocusItem)
                    for (let i = 0; i < 4; i++) {
                        shell.tabFocus(i % 2 === 0)
                        onTop = onTop && lang.holds(shell.activeFocusItem)
                    }
                    b.smokeKey(Qt.Key_Backtab, 0)
                    onTop = onTop && lang.holds(shell.activeFocusItem)
                    smoke.shot("-language-over-filters")
                    smoke.check("modals: two open at once, the topmost keeps the focus ("
                                + shell.activeFocusItem + ")", onTop && sheet.open && lang.open)
                    lang.open = false
                },
                400,
                () => {
                    const sheet = shell.filterSheet
                    const b = smoke.backend
                    smoke.check("modals: the topmost closed, the focus is back in the one under it ("
                                + shell.activeFocusItem + ")",
                                sheet.open && sheet.holds(shell.activeFocusItem))
                    sheet.showButton.forceActiveFocus()
                    b.smokeKey(Qt.Key_Return, 0)
                },
                800,
                () => {
                    const sheet = shell.filterSheet
                    const b = smoke.backend
                    const button = page.filtersButton
                    const want = b.countMatching(page.search.query, 1, [firstStore], [])
                    smoke.check("filters: Show applies and closes (" + b.count + " shown, " + want + " counted)",
                                !sheet.open && !sheet.visible && b.count === want && shell.filters.length === 2)
                    smoke.check("filters: the badge counts 2 (" + button.badge + ", \"" + button.Accessible.name + "\")",
                                button.badge === "2" && button.badgeItem.visible && button.Accessible.name.indexOf("2") >= 0)
                    smoke.check("filters: the focus is back on the Filters button", button.activeFocus)
                    smoke.shot("-filters-applied")
                },
                200,
                () => shell.openFilters(),
                700,
                () => {
                    const sheet = shell.filterSheet
                    smoke.check("filters: reopened with the filters in force", sheet.open && sheet.draft.length === 2
                                && sheet.chip("installed").selected && sheet.chip("store:" + firstStore).selected)
                    sheet.clearButton.forceActiveFocus()
                    smoke.backend.smokeKey(Qt.Key_Return, 0)
                },
                300,
                () => {
                    const sheet = shell.filterSheet
                    const b = smoke.backend
                    smoke.check("filters: Clear all clears the draft (Show " + sheet.matching + "), not yet the grid",
                                sheet.draft.length === 0 && sheet.matching === b.total && shell.filters.length === 2)
                    smoke.backend.smokeKey(Qt.Key_Escape, 0)
                },
                800,
                () => {
                    const sheet = shell.filterSheet
                    smoke.check("filters: Esc closes and drops the draft (filters in force: " + shell.filters.length + ")",
                                !sheet.open && shell.filters.length === 2)
                    smoke.check("filters: after Esc the focus is back on the Filters button", page.filtersButton.activeFocus)
                    shell.openFilters()
                },
                700,
                () => {
                    // A click on the scrim, away from the sheet, closes it too.
                    const sheet = shell.filterSheet
                    smoke.backend.smokePointer(1, 40, 40)
                    smoke.backend.smokePointer(2, 40, 40)
                },
                700,
                () => {
                    const sheet = shell.filterSheet
                    smoke.check("filters: a click on the scrim closes the sheet", !sheet.open)
                    shell.openFilters()
                },
                500,
                () => {
                    const sheet = shell.filterSheet
                    sheet.clearButton.clicked()
                    sheet.showButton.clicked()
                },
                700,
                () => {
                    const b = smoke.backend
                    const button = page.filtersButton
                    smoke.check("filters: cleared and shown, every game is back and the badge is gone",
                                b.count === b.total && shell.filters.length === 0 && button.badge === "" && !button.badgeItem.visible)
                    // Rows coming back before the current card move its index, not the card:
                    // the grid must not follow that index and build every card on the way
                    // (it did, 3750 cards and a 10 s frame in the big library).
                    const built = grid.contentItem.children.length
                    smoke.check("filters: the grid stays put and builds only the cards in view (" + built + " items)",
                                built < 300 && Math.abs(grid.contentY - page.scrollTop) < 1)
                    Theme.keyboard = false
                    smoke.page.focusCards()
                    smoke.backend.smokePointer(0, 40, shell.height - 140)
                },
                // Scrolled: the cards go on under the top bar, which floats over them. A short
                // window, so even the small library scrolls far enough.
                () => { h0 = shell.height; shell.height = shell.minimumHeight }, 400,
                () => {
                    // A card of the first row between the search bar and the window buttons, with
                    // the middle of its cover scrolled up to the middle of the top bar.
                    const from = page.search.mapToItem(page, page.search.width, 0).x + 30
                    const to = page.width - page.trailingInset - 30
                    under = null
                    for (let i = 0; i < grid.columns && under === null; i++) {
                        const c = grid.itemAtIndex(i)
                        const x = c ? c.mapToItem(page, c.width / 2, 0).x : -1
                        if (x > from && x < to)
                            under = c
                    }
                    if (under !== null)
                        grid.contentY += under.coverItem.mapToItem(page, 0, under.coverHeight / 2).y - Theme.topBarHeight / 2
                },
                600,
                () => {
                    const frame = shell.windowFrame
                    smoke.check("scrolled: a card found between the search bar and the buttons", under !== null)
                    if (under === null)
                        return
                    const p = under.coverItem.mapToItem(null, under.cardWidth / 2, under.coverHeight / 2)
                    const top = page.mapToItem(null, 0, 0).y
                    smoke.check("scrolled: the card's cover is under the top bar ("
                                + Math.round(p.y - top) + " px from the pane's top)", Math.abs(p.y - top - Theme.topBarHeight / 2) < 2)
                    const px = smoke.backend.smokePixel(p.x, p.y)
                    smoke.check("scrolled: the cover shows under the top bar, no band or clip (pixel " + smoke.hex(px)
                                + ", pane " + Theme.surface + ")", px >= 0 && !smoke.near(px, Theme.surface))
                    const s = page.search.mapToItem(null, page.search.width * 0.6, page.search.height / 2)
                    const spx = smoke.backend.smokePixel(s.x, s.y)
                    smoke.check("scrolled: the search bar stays opaque over the cards (pixel " + smoke.hex(spx) + ")",
                                smoke.near(spx, Theme.surfaceContainerHigh))
                    smoke.check("scrolled: the top bar's pills stand out (shadow, the buttons' pill)", page.underBar)
                    if (frame.custom)
                        smoke.check("hit test: the top bar over a card still drags the window", frame.hitAt(p.x, p.y) === "caption")
                    smoke.shot("-scrolled")
                    // The pointer on the part of the card under the bar: the card stays dark.
                    shell.pointerTest = true
                    smoke.backend.smokePointer(0, p.x, p.y)
                },
                500,
                () => {
                    if (under !== null)
                        smoke.check("a card under the top bar does not light up through it", !under.active)
                    smoke.backend.smokePointer(0, 40, shell.height - 140)
                    shell.pointerTest = false
                    grid.contentY = page.scrollTop
                },
                400,
                // The wheel and the scrollbar (parts/GridScrollBar.qml), still in the short
                // window, so even the small library scrolls: a notch glides one wheelStep
                // without a flick of Qt's, quick notches add up, a touchpad's pixels move the
                // grid 1:1 at once, Ctrl+wheel is left to Qt; on the strip the thumb shows and
                // widens, follows a drag 1:1 and reaches the end, and a press on the track
                // pages towards it.
                () => {
                    const bar = page.scrollBar
                    smoke.check("scrollbar: there, as a scroll bar named " + bar.Accessible.name,
                                bar.visible && bar.Accessible.role === Accessible.ScrollBar && bar.Accessible.name !== "")
                    let right = 0
                    for (let i = 0; i < Math.min(grid.columns, grid.count); i++) {
                        const c = grid.itemAtIndex(i)
                        if (c)
                            right = Math.max(right, c.mapToItem(page, c.cardWidth, 0).x)
                    }
                    smoke.check("scrollbar: its strip lies right of the cards (" + Math.round(bar.x - right) + " px clear)",
                                right > 0 && bar.x >= right)
                    page.scrollToTop()
                    scrollFrom = grid.contentY
                    const mid = page.mapToItem(null, page.width / 2, page.height / 2)
                    smoke.backend.smokeWheel(mid.x, mid.y, -120, 0, 0)
                },
                150,
                () => smoke.check("scrollbar: the thumb shows while the grid glides (opacity "
                                  + page.scrollBar.thumb.opacity.toFixed(2) + ")", page.gliding && page.scrollBar.thumb.opacity > 0.3),
                350,
                () => {
                    const moved = grid.contentY - scrollFrom
                    smoke.check("wheel: a notch glides " + page.wheelStep + " px (moved " + moved.toFixed(1) + ", no flick)",
                                Math.abs(moved - page.wheelStep) < 1 && !page.scrolling && !grid.flicking)
                    scrollFrom = grid.contentY
                    const mid = page.mapToItem(null, page.width / 2, page.height / 2)
                    for (let i = 0; i < 4; i++)
                        smoke.backend.smokeWheel(mid.x, mid.y, -120, 0, 0)
                },
                500,
                () => {
                    const moved = grid.contentY - scrollFrom
                    const want = Math.min(4 * page.wheelStep, page.scrollEnd - scrollFrom)
                    smoke.check("wheel: four quick notches add up (" + moved.toFixed(1) + " of " + want.toFixed(1) + " px)",
                                Math.abs(moved - want) < 1 && !page.scrolling)
                    scrollFrom = grid.contentY
                    const mid = page.mapToItem(null, page.width / 2, page.height / 2)
                    smoke.backend.smokeWheel(mid.x, mid.y, 0, 37, 0)
                    const back = scrollFrom - grid.contentY
                    smoke.check("wheel: a touchpad's 37 px move the grid 37 px at once (" + back.toFixed(1) + ")",
                                Math.abs(back - 37) < 0.5 && !page.gliding)
                    smoke.backend.smokeWheel(mid.x, mid.y, -120, 0, Qt.ControlModifier)
                    smoke.check("wheel: Ctrl+wheel is left alone (no glide)", !page.gliding)
                    page.scrollToTop()
                    const bar = page.scrollBar
                    const p = bar.mapToItem(null, bar.width / 2, bar.thumbY + bar.thumbLength / 2)
                    smoke.backend.smokePointer(0, p.x, p.y)
                },
                300,
                () => {
                    const bar = page.scrollBar
                    smoke.check("scrollbar: the pointer on the strip shows the thumb and widens it ("
                                + bar.thumb.width.toFixed(1) + " px)",
                                bar.hovered && bar.thumb.opacity > 0.5 && bar.thumb.width > bar.thumbRest + 2)
                    const p = bar.mapToItem(null, bar.width / 2, bar.thumbY + bar.thumbLength / 2)
                    thumbFrom = bar.thumbY
                    smoke.backend.smokePointer(1, p.x, p.y)
                    const drag = Math.min(60, bar.travel / 2)
                    smoke.backend.smokePointer(3, p.x, p.y + drag)
                    smoke.check("scrollbar: the thumb follows a drag 1:1 (" + drag.toFixed(1) + " px, the thumb "
                                + (bar.thumbY - thumbFrom).toFixed(1) + ")",
                                bar.dragging && Math.abs(bar.thumbY - thumbFrom - drag) < 0.5
                                && Math.abs(grid.contentY - bar.contentYFor(thumbFrom + drag)) < 1)
                    smoke.backend.smokePointer(3, p.x, p.y + bar.height + 200)
                    smoke.backend.smokePointer(2, p.x, p.y + bar.height + 200)
                },
                200,
                () => {
                    const bar = page.scrollBar
                    smoke.check("scrollbar: dragged to the bottom, the grid is at its end ("
                                + Math.round(grid.contentY) + " of " + Math.round(page.scrollEnd) + ")",
                                !bar.dragging && Math.abs(grid.contentY - page.scrollEnd) < 1 && grid.atYEnd
                                && Math.abs(bar.thumbY - bar.travel) < 0.5)
                    // At the end the thumb stops before the pane's rounded corners (the pane
                    // clips as a rectangle, so a thumb there drew over the corner, 04.12.2026).
                    const thumbEnd = bar.thumb.mapToItem(page, 0, bar.thumb.height).y
                    const thumbTop = bar.mapToItem(page, 0, 0).y
                    smoke.check("scrollbar: the thumb stays clear of the pane's corners (from " + Math.round(thumbTop)
                                + " to " + Math.round(thumbEnd) + " of " + Math.round(page.height) + ")",
                                thumbEnd <= page.height - Theme.cornerExtraLarge + 0.5 && thumbTop >= Theme.cornerExtraLarge)
                    scrollFrom = grid.contentY
                    thumbFrom = bar.contentYFor(10 - bar.thumbLength / 2)
                    const p = bar.mapToItem(null, bar.width / 2, 10)
                    smoke.backend.smokePointer(1, p.x, p.y)
                    smoke.backend.smokePointer(2, p.x, p.y)
                },
                500,
                () => {
                    const moved = scrollFrom - grid.contentY
                    const pageStep = grid.height - grid.topMargin - Theme.wheelLine
                    const want = Math.min(pageStep, scrollFrom - thumbFrom)
                    smoke.check("scrollbar: a press on the track pages towards it (" + moved.toFixed(1) + " of "
                                + want.toFixed(1) + " px, a page is " + Math.round(pageStep) + ")",
                                moved > 0 && Math.abs(moved - want) < 1 && !page.scrolling)
                    smoke.backend.smokePointer(0, 40, shell.height - 140)
                    page.scrollToTop()
                    smoke.check("scrolled back to the top: the grid is at its beginning", grid.atYBeginning)
                    shell.height = h0
                },
                400,
                // Sort changes, the first two with the keyboard focus on the third card, the
                // last from the sort buttons (as a person does it): the rows move (no reset),
                // every card in view starts its flight from where it was, the ones that move
                // glide to their new places, the current card keeps its game and the focus
                // stays where it was. The big library (30000 games in a scattered order) is
                // reset instead, and must stay quick. Each change is logged frame by frame
                // (sort frame lines). Video is off meanwhile (the Feather mode): the lit third
                // card would start its trailer, and decoding must not blur the timing checks
                // (the trailers have their own walk, `trailers`). Back on after the settle drags.
                () => {
                    Theme.feather = true
                    page.scrollToTop()
                    Theme.keyboard = true
                    page.focusCards()
                    grid.currentIndex = Math.min(2, grid.count - 1)
                },
                700,
                () => sortTo(1), 1400, () => sortSettled(1),
                () => sortTo(2), 1400, () => sortSettled(2),
                () => page.headerControls.children[0].forceActiveFocus(), 100,
                () => sortTo(0), 1400, () => sortSettled(0),
                // By a click, with the last card current (it moves away in the new order).
                () => {
                    Theme.keyboard = false
                    page.scrollToTop()
                    page.focusCards()
                    grid.currentIndex = grid.count - 1
                    page.scrollToTop()
                },
                100,
                () => sortByClick(2), 1400, () => sortByClickSettled(2),
                () => sortByClick(0), 1400, () => sortByClickSettled(0),
                () => {
                    Theme.keyboard = false
                    grid.currentIndex = 0
                    page.scrollToTop()
                    page.focusCards()
                },
                300,
                // The flight to the game page and back: at every frame either the page's window or
                // the card's cover is on screen, and the cover is back on the frame the window lands.
                () => {
                    card = grid.itemAtIndex(1)
                    flight.watch(card, "opening")
                    shell.openDetail(card)
                },
                80, () => smoke.shot("-opening-1"),
                80,
                () => {
                    smoke.shot("-opening-2")
                    smoke.check("opening: the scrim ends in the colour under it (no edge at the hero's bottom)",
                                Qt.colorEqual(detail.scrimEnd, detail.containerColor))
                },
                80, () => smoke.shot("-opening-3"),
                120, () => smoke.shot("-opening-4"),
                160, () => smoke.shot("-opening-5"),
                1300,
                () => {
                    flight.stop()
                    smoke.check("opening: the card's cover or the growing page on screen at every frame (gaps: "
                                + flight.gaps + " of " + flight.frames + ")", flight.gaps === 0)
                    flight.checkContainer()
                    flight.watch(card, "closing")
                    shell.closeDetail()
                    flight.target = detail.coverRect
                    return "wait" // flight calls next() once the page has closed
                },
                () => {
                    smoke.check("closing: the card's cover or the shrinking page on screen at every frame (gaps: "
                                + flight.gaps + " of " + flight.frames + ")", flight.gaps === 0)
                    smoke.check("closing: the card's cover is back on the frame the page lands ("
                                + flight.lateFrames + " frames late)", flight.lateFrames === 0)
                    flight.checkContainer()
                    smoke.backend.log("closing: card back " + flight.backMs + " ms after Back")
                    const now = card.coverItem.mapToItem(detail, 0, 0)
                    smoke.check("closing: the cover lands on the card's slot (off by "
                                + Math.round(Math.hypot(now.x - flight.target.x, now.y - flight.target.y)) + " px)",
                                Math.hypot(now.x - flight.target.x, now.y - flight.target.y) < 1)
                },
                300,
                // A card scrolled away while the page was open: the cover shrinks to the middle
                // and fades instead of landing on nothing.
                () => {
                    if (grid.count < 60)
                        return
                    card = grid.itemAtIndex(0)
                    shell.openDetail(card)
                },
                1300,
                () => {
                    if (grid.count < 60)
                        return
                    grid.contentY = page.scrollTop + 3 * grid.height
                    flight.watch(null, "closing off-screen")
                    shell.closeDetail()
                    return "wait"
                },
                () => {
                    if (grid.count < 60)
                        return
                    smoke.check("closing to a card scrolled away: the cover fades out (last opacity "
                                + flight.lastOpacity.toFixed(2) + ")", flight.lastOpacity < 0.2)
                    grid.contentY = page.scrollTop
                },
                400,
                // The game page of the v6 mockup and its opening, "Растущая 2.0", with every
                // effect on (the Feather mode is off for it) and no trailer, so the header shows
                // the art (the trailers have their own walk). The ordinary library only: it
                // knows which made-up game has which pictures (src/fake_daemon.rs).
                () => {
                    if (!smoke.ordinary)
                        return
                    pageWas = { feather: Theme.feather, trailers: Theme.trailersOn, reduced: Theme.reducedMotion, dark: Theme.dark }
                    Theme.feather = false
                    Theme.trailersOn = false
                    Theme.reducedMotion = false
                    page.scrollToTop()
                },
                400,
                () => {
                    if (!smoke.ordinary)
                        return
                    card = shell.cardOf("steam-900001")
                    flight.watch(card, "opening the page")
                    flight.shotMarks = [0.2, 0.45, 0.7, 0.93]
                    shell.openDetail(card)
                },
                1700,
                () => {
                    if (!smoke.ordinary)
                        return
                    flight.stop()
                    const d = detail
                    const off = Math.hypot(flight.firstBox.x - flight.firstCover.x, flight.firstBox.y - flight.firstCover.y)
                                + Math.abs(flight.firstBox.width - flight.firstCover.width)
                    smoke.check("opening: the pressed cover sinks first (to " + flight.minCover.toFixed(3) + ")",
                                flight.minCover < 0.99 && flight.minCover > Theme.openPressScale - 0.01)
                    smoke.check("opening: the window starts on the cover's rectangle (off by " + off.toFixed(2) + " px)",
                                flight.boxSeen && off < 1.5)
                    smoke.check("opening: the spring swings past by less than 1 % (" + ((flight.maxP - 1) * 100).toFixed(2) + " %)",
                                flight.maxP >= 1 && flight.maxP < 1.01)
                    flight.checkContainer()
                    smoke.check("opening: the card's cover or the growing page on screen at every frame (gaps: "
                                + flight.gaps + " of " + flight.frames + ")", flight.gaps === 0)
                    smoke.check("opening: the hero art eases in from its zoom (largest " + flight.maxZoom.toFixed(3)
                                + ", now " + d.heroZoomNow.toFixed(3) + ")",
                                flight.maxZoom > 1.15 && d.heroZoomNow < 1.01)
                    smoke.check("opening: the library recedes and blurs while the page grows (deepest "
                                + flight.maxRecede.toFixed(2) + ", blurred in " + flight.blurFrames + " frames)",
                                flight.maxRecede > 0.95 && flight.blurFrames > 0)
                    smoke.check("opening: once the page covers the pane the library draws nothing, its blur is off",
                                !page.blurred && !page.visible && d.covering)
                    smoke.check("opening: the window casts a shadow while it flies (strongest " + flight.maxShadow.toFixed(2) + ")",
                                flight.maxShadow > 0.3)
                    const at = flight.riseAt
                    smoke.check("opening: the logo, the actions and the ledger rise in that order (half risen at "
                                + at.join(", ") + " ms; " + flight.riseOutOfOrder + " frames out of order)",
                                at[0] > 0 && at[0] < at[2] && at[1] > 0 && flight.riseOutOfOrder === 0)
                    smoke.check("opening: at rest the page is drawn as it is, without the window's layer",
                                !d.clipWindow.layered)
                    smoke.check("page: the hero art and the logo from game.get load and show (no title in words)",
                                d.detailsKnown && d.heroArt.status === Image.Ready && d.logoImage.status === Image.Ready
                                && d.logoImage.visible && !d.titleText.visible)
                    smoke.check("page: the art stands still at rest (zoom " + d.heroZoomNow.toFixed(3) + ")",
                                Math.abs(d.heroZoomNow - 1) < 0.002)
                    // The spot under the logo and buttons (src/hero_shade.rs): numbers within 0..1;
                    // no blur without shaders (the smoke test's software renderer).
                    smoke.check("page: the spot's veil and blur are worked out for the art (veil "
                                + d.spotVeil.toFixed(3) + ", blur " + d.spotBlur.toFixed(3) + ")",
                                d.spotVeil >= 0 && d.spotVeil <= 1 && d.spotBlur >= 0 && d.spotBlur <= 1
                                && (d.heroFades.shaders || d.spotBlur === 0))
                    // The logo by its area: within its limits, its bottom on the line above Play.
                    const lb = d.logoBoxItem
                    smoke.check("page: the logo is sized by its area (" + Math.round(lb.width) + " x " + Math.round(lb.height) + ")",
                                lb.width <= Math.min(Theme.gameLogoMaxWidth, d.width * 0.45) + 1
                                && lb.height <= Theme.gameLogoMaxHeight + 1
                                && Math.abs(lb.width * lb.height - Theme.gameLogoArea) < Theme.gameLogoArea * 0.05
                                   || lb.width >= Math.min(Theme.gameLogoMaxWidth, d.width * 0.45) - 1
                                   || lb.height >= Theme.gameLogoMaxHeight - 1)
                    checkLogoPlaces(d, false)
                    smoke.check("page: Play is the 56 px pill (" + d.playButton.height + " px, " + d.playButton.icon + ")",
                                d.playButton.height === 56 && d.playButton.icon === "play_arrow")
                    smoke.check("page: the ledger has the accounts and the snapshots of a played game ("
                                + d.accounts.length + " accounts, " + d.snapshots + " snapshots)",
                                d.accountsShown && d.accounts.length === 2 && d.snapshots === 2 && d.lastSnapshot > 0)
                    // The header ends in exactly the page's colour: right of the ledger and
                    // below the art.
                    const hero = d.heroItem
                    const seams = []
                    for (const y of [hero.height - 0.5, hero.height + 0.5]) {
                        const q = hero.mapToItem(null, hero.width - d.width * 0.01, y)
                        const px = smoke.backend.smokePixel(q.x, q.y)
                        if (!smoke.near(px, d.containerColor))
                            seams.push(smoke.hex(px) + " at " + Math.round(y))
                    }
                    smoke.check("page: the art fades into the page's colour at its bottom ("
                                + (seams.length ? seams.join(", ") : "all " + d.containerColor) + ")", seams.length === 0)
                    Theme.setDark(true, false)
                },
                // The logo's places once more in the window at its least height (a low hero).
                () => {
                    if (!smoke.ordinary)
                        return
                    pageWas.height = shell.height
                    shell.height = shell.minimumHeight
                },
                600,
                () => {
                    if (!smoke.ordinary)
                        return
                    checkLogoPlaces(detail, true)
                    shell.height = pageWas.height
                },
                600,
                400, () => smoke.shot("-page-dark"), 300,
                () => { if (smoke.ordinary) Theme.setDark(false, false) },
                400, () => smoke.shot("-page-light"), 300,
                () => {
                    if (!smoke.ordinary)
                        return
                    Theme.setDark(pageWas.dark, false)
                    flight.watch(card, "closing the page")
                    shell.closeDetail()
                    flight.target = detail.coverRect
                    return "wait" // flight calls next() once the page has closed
                },
                () => {
                    if (!smoke.ordinary)
                        return
                    smoke.check("closing the page: the window or the card's cover on screen at every frame (gaps: "
                                + flight.gaps + " of " + flight.frames + ")", flight.gaps === 0)
                    smoke.check("closing the page: the cover is back on the frame the window lands ("
                                + flight.lateFrames + " frames late)", flight.lateFrames === 0)
                    flight.checkContainer()
                    smoke.check("closing the page: the content fades out fast, before the window shrinks much (left at 80 %: "
                                + flight.contentAtShrink.toFixed(2) + ")", flight.contentAtShrink < 0.35)
                    const now = card.coverItem.mapToItem(detail, 0, 0)
                    smoke.check("closing the page: the window lands on the cover's slot (off by "
                                + Math.round(Math.hypot(now.x - flight.target.x, now.y - flight.target.y)) + " px)",
                                Math.hypot(now.x - flight.target.x, now.y - flight.target.y) < 1)
                    smoke.check("closing the page: the library stands as it was, unblurred",
                                !page.blurred && page.visible && detail.recede === 0)
                    // A game with a cover but neither hero nor logo (Quiet Orbit).
                    shell.openDetail(shell.cardOf("local-0193a5e2-0001"))
                },
                1500,
                () => {
                    if (!smoke.ordinary)
                        return
                    const d = detail
                    smoke.check("page without a hero or a logo: its cover, blurred, stands in for the art and the title is in words",
                                d.detailsKnown && d.hero === "" && d.logo === "" && d.coverFieldShown
                                && d.titleText.visible && !d.logoImage.visible)
                    smoke.shot("-page-fallback-cover")
                    shell.closeDetail()
                },
                1200,
                () => { if (smoke.ordinary) shell.openDetail(shell.cardOf("steam-900004")) },
                1500,
                () => {
                    if (!smoke.ordinary)
                        return
                    const d = detail
                    // Hollow Bell Station: no cover, no hero, no logo, never played.
                    smoke.check("page without a hero, a logo or a cover: the game's colours and the title in words",
                                d.detailsKnown && !d.coverFieldShown && d.titleText.visible && !d.logoImage.visible)
                    // The title in words keeps to the logo's box: its drawn top stays a spacer
                    // below the back button (it ran under it, the design review 06.12.2026).
                    const t = d.titleText, b = d.backButton
                    const titleTop = t.mapToItem(d, 0, t.height - t.contentHeight).y
                    const backBottom = b.mapToItem(d, 0, b.height).y
                    smoke.check("page: the title in words stays clear of the back button (top " + Math.round(titleTop)
                                + ", button " + Math.round(backBottom) + ")",
                                titleTop >= backBottom + Theme.space200 - 1 && t.contentHeight <= t.height + 1)
                    smoke.check("page: a game nobody played lists no accounts and no snapshots ("
                                + d.accounts.length + ", " + d.snapshots + ")",
                                !d.accountsShown && d.snapshots === 0)
                    smoke.shot("-page-fallback-colour")
                    shell.closeDetail()
                },
                1200,
                () => { if (smoke.ordinary) shell.openDetail(shell.cardOf("steam-900003")) },
                1500,
                () => {
                    if (!smoke.ordinary)
                        return
                    const d = detail
                    // Moss and Iron: not installed, a hero, no logo.
                    smoke.check("page of a game that is not installed: Download, the hero art, the title in words ("
                                + d.playButton.label + ")",
                                d.playButton.icon === "download" && d.heroArt.status === Image.Ready
                                && d.titleText.visible && !d.logoImage.visible)
                    smoke.shot("-page-not-installed")
                    shell.closeDetail()
                },
                1200,
                // An Epic game: its tall cover and its wide hero come as local files the daemon
                // downloaded from the store's pictures, and its logo from the Epic store page
                // (the window never goes to the network).
                () => { if (smoke.ordinary) shell.openDetail(shell.cardOf("epic-willowpass-5c0f3a9d1e2b4c67")) },
                1500,
                () => {
                    if (!smoke.ordinary)
                        return
                    const d = detail
                    const cover = smoke.backend.gameCover("epic-willowpass-5c0f3a9d1e2b4c67")
                    smoke.check("page of an Epic game: its cover is a local file, the hero art and the logo load ("
                                + d.playButton.label + ")",
                                cover.indexOf("file:") === 0 && cover.indexOf("epic-tall.png") > 0
                                && d.detailsKnown && d.heroArt.status === Image.Ready
                                && d.logoImage.status === Image.Ready && d.logoImage.visible && !d.titleText.visible)
                    smoke.shot("-page-epic")
                    shell.closeDetail()
                },
                1200,
                // Less motion: a short crossfade; nothing grows, scales or blurs.
                () => {
                    if (!smoke.ordinary)
                        return
                    Theme.reducedMotion = true
                    card = shell.cardOf("steam-900002")
                    flight.watch(card, "less motion")
                    shell.openDetail(card)
                },
                50, () => smoke.shot("-less-motion-1"),
                50, () => smoke.shot("-less-motion-2"),
                900,
                () => {
                    if (!smoke.ordinary)
                        return
                    flight.stop()
                    const d = detail
                    smoke.check("less motion: the page fades in at the pane's size (smallest window "
                                + (flight.minScale * 100).toFixed(1) + " %)", d.plain && flight.measured > 0 && flight.minScale > 0.999)
                    smoke.check("less motion: the library neither recedes nor blurs, the cover does not sink (deepest "
                                + flight.maxRecede.toFixed(2) + ", " + flight.blurFrames + " blurred frames, cover "
                                + flight.minCover.toFixed(3) + ")",
                                flight.maxRecede === 0 && flight.blurFrames === 0 && flight.minCover > 0.999)
                    smoke.check("less motion: the hero art is not zoomed",
                                flight.maxZoom <= 1.0001)
                    smoke.check("less motion: the card keeps its cover (no window flies)", shell.flyingId === "")
                    // Paper Comet's store says the middle of the art, 40 x 60 % (src/fake_daemon.rs):
                    // the page keeps its logo above Play all the same.
                    const pcPlay = d.playButton.mapToItem(d, 0, 0)
                    const pcLogo = d.logoBoxItem.mapToItem(d, 0, 0, d.logoBoxItem.width, d.logoBoxItem.height)
                    smoke.check("page: the store's place for the logo is not used, it stands above Play (Paper Comet: "
                                + Math.round(pcLogo.x) + ", " + Math.round(pcLogo.y + pcLogo.height) + "; Play at "
                                + Math.round(pcPlay.x) + ", " + Math.round(pcPlay.y) + ")",
                                d.logoBoxItem.visible && Math.abs(pcLogo.x - pcPlay.x) <= 1
                                && Math.abs(pcLogo.y + pcLogo.height - (pcPlay.y - Theme.gameLogoGap)) <= 1)
                    smoke.shot("-less-motion-open")
                    shell.closeDetail()
                },
                700,
                () => {
                    if (!smoke.ordinary)
                        return
                    smoke.check("less motion: the page is gone after its crossfade", !detail.visible)
                    Theme.reducedMotion = pageWas.reduced
                    Theme.trailersOn = pageWas.trailers
                    Theme.feather = pageWas.feather
                },
                300,
                // A live resize, one step per frame: the cards on screen follow the window every
                // frame (their shown width is the width the row has room for), the grid is laid
                // out again at most once per Theme.layoutStep, a new column count makes the
                // cards glide and scale on springs, and at rest the layout fits the width.
                () => { resize.begin(); return "wait" },
                600,
                () => {
                    const c = grid.itemAtIndex(0)
                    const want = page.layoutFor(page.layoutWidth, page.side)
                    const allowed = Math.ceil(resize.elapsed / Theme.layoutStep) + 1
                    smoke.backend.log("resize: " + resize.frames + " frames in " + resize.elapsed + " ms, frame time mean "
                                      + resize.mean().toFixed(1) + " ms, max " + resize.max() + " ms")
                    smoke.check("live resize: the grid is laid out in steps (" + resize.steps + " in "
                                + resize.elapsed + " ms, at most " + allowed + "; " + resize.jumps + " new column counts)",
                                resize.steps >= 2 && resize.steps <= allowed)
                    smoke.check("live resize: the cards follow the window every frame (" + resize.fluidFrames
                                + " frames, shown width at most " + resize.maxFluidOff.toFixed(2) + " px off)",
                                resize.fluidFrames > 40 && resize.maxFluidOff < 0.5)
                    smoke.check("live resize: a new column count makes the cards glide and scale on springs (largest scale "
                                + resize.maxScaleOff.toFixed(3) + " off, largest offset " + Math.round(resize.maxShift) + " px)",
                                resize.jumps > 0 && resize.maxScaleOff > 0.005 && resize.maxShift > 1)
                    smoke.check("live resize: at rest the layout fits the width (" + grid.columns + " x " + grid.cardW + " px)",
                                c !== null && grid.columns === want.columns && grid.cardW === want.cardW
                                && c.cardWidth === grid.cardW && Math.abs(c.shownScale - 1) < 0.002 && Math.abs(c.body.x) < 0.5)
                    smoke.check("live resize: the row fits between the side margins",
                                grid.columns * grid.cardW + (grid.columns - 1) * Theme.gridGap <= page.width - 2 * page.side + 0.5)
                    shell.width = resize.w0
                },
                600,
                // Random drags that stop anywhere, at any time inside a layout step: once at
                // rest, the grid shows the layout computed fresh for the final width.
                () => { settle.begin(); return "wait" },
                () => { shell.width = resize.w0; Theme.feather = false },
                600,
                // The card's menu (parts/GameMenu.qml): hide, "no saves", remove, and the
                // launch question's new button. The ordinary library only; it gives one of
                // its games away for the removal (nothing after this needs the game).
                () => { return menuWalk.begin() },
                // The game page's tabs (SmokeTabs.qml).
                () => { tabsWalk.begin(() => extra.next()); return "wait" },
                // Adding a game of one's own (SmokeAddGame.qml), then the settings page last
                // (SmokeSettings.qml): it finishes the test.
                () => { addGameWalk.begin(() => extra.next()); return "wait" },
                // Asobia's own downloads with the fake engine (SmokeInstalls.qml).
                () => { installsWalk.begin(() => extra.next()); return "wait" },
                // The kit's parts for downloads, before the surfaces use them (SmokeInstallKit.qml).
                () => { installKit.begin(() => extra.next()); return "wait" },
                // The Saves page (SmokeSaves.qml).
                () => { savesWalk.begin(() => extra.next()); return "wait" },
                // The settings over the screen and the rail around a game page (SmokeOverlay.qml).
                () => { overlayWalk.begin(() => extra.next()); return "wait" },
                () => { settingsWalk.begin(); return "wait" }
            ]
            next()
        }
        function next() {
            while (steps.length > 0) {
                const s = steps.shift()
                if (typeof s === "number") {
                    extraPause.interval = s
                    extraPause.restart()
                    return
                }
                if (s() === "wait")
                    return
            }
        }
        Timer {
            id: extraPause
            onTriggered: extra.next()
        }

        // Frame by frame during a flight of the game page: is the card or the flying cover on
        // screen? When closing, it continues the walk once the page has closed.
        FrameAnimation {
            id: flight
            property var card: null
            property string phase: ""
            property int frames: 0
            property int gaps: 0
            property int lateFrames: 0
            property real lastOpacity: 1
            property real started: 0
            property real backMs: -1
            property rect target
            property bool flyerWasShown: false
            // The game page's window against the pane (pages/Game.qml): how far it reached
            // past the pane's edges, and how far its corner fell short of concentric with the
            // pane's corner (the pane's radius minus the window's distance to its edge).
            property real maxOutside: 0
            property real maxCornerShort: 0
            property int measured: 0
            // The opening ("Растущая 2.0"): the window on its first frame and the cover it
            // should start on; how far the spring swung past; the hero art's largest zoom; how
            // far the library receded and in how many frames it was blurred; the strongest
            // shadow; the smallest window (against the pane); how far the pressed cover sank;
            // when the logo, the actions and the ledger were half risen (ms after the watch
            // began); the most content left once a closing window was below 80 %.
            property rect firstBox
            property rect firstCover
            property bool boxSeen: false
            property real maxP: 0
            property real maxZoom: 0
            property real maxRecede: 0
            property int blurFrames: 0
            property real maxShadow: 0
            property real minScale: 1
            property real minCover: 1
            property var riseAt: [-1, -1, -1]
            // Frames where a later group had risen further than an earlier one (opening).
            property int riseOutOfOrder: 0
            property real contentAtShrink: 0
            // Screenshots ("-motion-N") once the window has grown past each of these.
            property var shotMarks: []
            property int shotsTaken: 0
            running: false

            function watch(c, name) {
                card = c
                phase = name
                frames = 0
                gaps = 0
                lateFrames = 0
                lastOpacity = 1
                backMs = -1
                flyerWasShown = false
                maxOutside = 0
                maxCornerShort = 0
                measured = 0
                boxSeen = false
                maxP = 0
                maxZoom = 0
                maxRecede = 0
                blurFrames = 0
                maxShadow = 0
                minScale = 1
                minCover = 1
                riseAt = [-1, -1, -1]
                riseOutOfOrder = 0
                contentAtShrink = 0
                shotMarks = []
                shotsTaken = 0
                started = Date.now()
                start()
            }
            // "opening: ..." / "closing: ..." checks of the container's frames so far.
            function checkContainer() {
                smoke.check(phase + ": the page never grows past the pane (largest overreach "
                            + maxOutside.toFixed(2) + " px in " + measured + " frames)", measured > 0 && maxOutside <= 0.01)
                smoke.check(phase + ": the page's corners stay concentric with the pane's (largest shortfall "
                            + maxCornerShort.toFixed(2) + " px)", measured > 0 && maxCornerShort <= 0.01)
            }
            onTriggered: {
                const detail = smoke.shell.gamePage
                frames += 1
                const box = detail.containerItem
                if (detail.visible && box.width > 1) {
                    const gap = Math.min(box.x, box.y, detail.width - box.x - box.width, detail.height - box.y - box.height)
                    maxOutside = Math.max(maxOutside, -gap)
                    maxCornerShort = Math.max(maxCornerShort, Theme.cornerExtraLarge - Math.max(0, gap) - box.radius)
                    measured += 1
                    if (!boxSeen) {
                        boxSeen = true
                        firstBox = Qt.rect(box.x, box.y, box.width, box.height)
                        firstCover = detail.coverRect
                    }
                    minScale = Math.min(minScale, box.width / Math.max(1, detail.width))
                }
                maxP = Math.max(maxP, detail.p)
                maxZoom = Math.max(maxZoom, detail.heroZoomNow)
                maxRecede = Math.max(maxRecede, detail.recede)
                if (smoke.shell.libraryView.blurred)
                    blurFrames += 1
                maxShadow = Math.max(maxShadow, detail.shadowShown)
                if (card !== null)
                    minCover = Math.min(minCover, card.coverItem.scale)
                const rises = detail.rises
                if (phase.indexOf("opening") === 0 && (rises[1] > rises[0] + 0.001 || rises[2] > rises[1] + 0.001))
                    riseOutOfOrder += 1
                for (let i = 0; i < 3; i++) {
                    if (riseAt[i] < 0 && rises[i] >= 0.5) {
                        const at = riseAt.slice()
                        at[i] = Date.now() - started
                        riseAt = at
                    }
                }
                if (phase.indexOf("closing") === 0 && detail.visible && detail.g < 0.8)
                    contentAtShrink = Math.max(contentAtShrink, Math.max.apply(null, rises))
                if (shotMarks.length > 0 && detail.visible && detail.g >= shotMarks[0]) {
                    shotsTaken += 1
                    smoke.shot("-motion-" + shotsTaken)
                    shotMarks = shotMarks.slice(1)
                }
                // The page's window stands in for the card's cover, from the press until it has
                // shrunk back into it: one of them must be on screen at every frame.
                const flyer = detail.windowShown
                if (flyer)
                    lastOpacity = detail.flyerOpacity
                const cardShown = card !== null && card.body.visible && card.body.opacity > 0.99
                                  && card.coverItem.opacity > 0.99
                if (card !== null && !flyer && !cardShown)
                    gaps += 1
                if (flyer)
                    flyerWasShown = true
                if (phase.indexOf("closing") === 0 && !smoke.shell.detailOpen && smoke.shell.flyingId === "") {
                    // Closed. If the flyer went away on an earlier frame than the card came
                    // back, those frames were counted as gaps; count the delay too.
                    if (card !== null && !cardShown)
                        lateFrames += 1
                    backMs = Date.now() - started
                    stop()
                    extra.next()
                    return
                }
                if (frames > 600) {
                    smoke.check(phase + ": finished within 600 frames", false)
                    stop()
                    extra.next()
                }
            }
        }

        // The live resize: 80 frames, 8 px narrower each. Counts the grid's layout steps (and,
        // apart, the new column counts) and notes, over the first 30 cards, how far a card's
        // shown width was from the width the row has room for while it followed the window
        // (not gliding), and how far the cards were scaled and moved by their springs.
        FrameAnimation {
            id: resize
            property real w0: 0
            property int frames: 0
            property var times: []
            property real last: 0
            property real began: 0
            property real elapsed: 0
            property int steps: 0
            property int jumps: 0
            property var lastLayout: null
            property real maxFluidOff: 0
            property int fluidFrames: 0
            property real maxScaleOff: 0
            property real maxShift: 0
            running: false

            function begin() {
                w0 = smoke.shell.width
                frames = 0
                times = []
                steps = 0
                jumps = 0
                lastLayout = smoke.page.layout
                maxFluidOff = 0
                fluidFrames = 0
                maxScaleOff = 0
                maxShift = 0
                last = Date.now()
                began = last
                start()
            }
            function mean() { return times.length ? times.reduce((a, b) => a + b, 0) / times.length : 0 }
            function max() { return times.length ? Math.max.apply(null, times) : 0 }
            onTriggered: {
                const now = Date.now()
                if (frames > 0)
                    times.push(now - last)
                last = now
                const page = smoke.page
                if (page.layout !== lastLayout) {
                    if (page.layout.columns !== lastLayout.columns)
                        jumps += 1
                    else
                        steps += 1
                    lastLayout = page.layout
                }
                if (page.fluid)
                    fluidFrames += 1
                const grid = smoke.shell.grid
                for (let i = 0; i < Math.min(30, grid.count); i++) {
                    const c = grid.itemAtIndex(i)
                    if (!c)
                        continue
                    if (page.fluid && !c.gliding)
                        maxFluidOff = Math.max(maxFluidOff, Math.abs(c.cardWidth * c.shownScale - page.fluidW))
                    maxScaleOff = Math.max(maxScaleOff, Math.abs(c.shownScale - 1))
                    maxShift = Math.max(maxShift, Math.hypot(c.body.x, c.body.y))
                }
                if (frames % 8 === 0)
                    smoke.shot("-resize-" + String(frames).padStart(2, "0"))
                if (frames >= 80) {
                    elapsed = now - began
                    stop()
                    extra.next()
                    return
                }
                frames += 1
                smoke.shell.width = w0 - 8 * frames
            }
        }

        // A sort change frame by frame, for the log: where the first eight cards of the old
        // order are shown (x, y in the grid's content, opacity), 45 frames from the change.
        // "-" is a card the grid does not show (gone, or not built yet).
        FrameAnimation {
            id: sortWatch
            property var ids: []
            property string name: ""
            property int frames: 0
            property real last: 0
            running: false
            function watch(n, cards) {
                name = n
                const list = Object.keys(cards).map(id => cards[id])
                list.sort((a, b) => a.y - b.y || a.x - b.x)
                ids = list.slice(0, 8).map(c => c.gameId)
                smoke.backend.log("sort frame " + name + ": cards " + ids.join(", "))
                frames = 0
                last = Date.now()
                log()
                start()
            }
            function log() {
                const now = extra.cardsNow()
                const parts = ids.map(id => {
                    const c = now[id]
                    if (!c)
                        return "-"
                    return Math.round(c.x + c.body.x) + "," + Math.round(c.y + c.body.y) + "," + c.body.opacity.toFixed(2)
                })
                const t = Date.now()
                smoke.backend.log("sort frame " + name + " " + frames + " dt " + (t - last) + " | " + parts.join(" | "))
                last = t
            }
            onTriggered: {
                frames += 1
                log()
                if (frames >= 45)
                    stop()
            }
        }

        // Random drags (seeded: ASOBIA_SMOKE_SEED, or the clock; the seed is logged). Each of
        // `runs` drags goes through one to three widths between the window's minimum and
        // 2200 px (up to 700 px apart) at 3 to 40 px a frame, with pauses of 1 to 12 frames now and then, so the last
        // change lands anywhere inside a layout step. Then it rests and compares what the grid
        // shows with the layout computed fresh for the final width: the page's layout, the
        // columns the grid really lays out (cards of the first row, side by side) and every
        // card's slot. One line per drag goes to the log (the settled-layout table).
        FrameAnimation {
            id: settle
            readonly property int runs: 10
            property int run: 0
            property var legs: []
            property int hold: 0
            property real restUntil: 0
            property int frames: 0
            property int bad: 0
            property int seed: 0
            property real w: 0
            running: false

            function random() {
                // mulberry32
                seed = (seed + 0x6D2B79F5) | 0
                let t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
                t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
                return ((t ^ (t >>> 14)) >>> 0) / 4294967296
            }
            function between(a, b) { return a + Math.floor(random() * (b - a + 1)) }
            function begin() {
                const given = parseInt(smoke.backend.env("ASOBIA_SMOKE_SEED"))
                seed = isNaN(given) ? (Date.now() & 0x7fffffff) : given
                smoke.backend.log("settle: seed " + seed)
                smoke.backend.log("settle: run | final w | page w | side | want cols x card | layout cols x card | grid cols | slots off")
                run = 0
                bad = 0
                smoke.page.scrollToTop()
                plan()
                start()
            }
            function plan() {
                const lo = smoke.shell.minimumWidth
                const n = between(1, 3)
                const next = []
                let at = smoke.shell.width
                for (let i = 0; i < n; i++) {
                    at = Math.max(lo, Math.min(2200, at + between(-700, 700)))
                    next.push({ to: at, speed: between(3, 40) })
                }
                legs = next
                w = smoke.shell.width
                hold = 0
                restUntil = 0
                frames = 0
            }
            // The columns the grid really lays out: cards of the first row side by side.
            function gridColumns() {
                const grid = smoke.shell.grid
                const first = grid.itemAtIndex(0)
                if (!first)
                    return -1
                let n = 0
                for (let i = 0; i < Math.min(grid.count, 64); i++) {
                    const c = grid.itemAtIndex(i)
                    if (!c || Math.abs(c.y - first.y) > 0.5)
                        break
                    n += 1
                }
                return n
            }
            function compare() {
                const page = smoke.page
                const grid = smoke.shell.grid
                const want = page.layoutFor(page.layoutWidth, page.side)
                const shown = gridColumns()
                const wantShown = Math.min(want.columns, grid.count)
                let off = 0
                for (let i = 0; i < Math.min(grid.count, 3 * want.columns); i++) {
                    const c = grid.itemAtIndex(i)
                    if (!c)
                        continue
                    const x = page.side + (i % want.columns) * (want.cardW + Theme.gridGap)
                    if (Math.abs(c.mapToItem(page, 0, 0).x - x) > 0.5 || c.cardWidth !== want.cardW)
                        off += 1
                }
                const ok = page.layout.columns === want.columns && page.layout.cardW === want.cardW
                           && shown === wantShown && off === 0
                if (!ok)
                    bad += 1
                smoke.backend.log("settle: " + run + " | " + Math.round(smoke.shell.width) + " | " + page.width.toFixed(1)
                                  + " | " + page.side + " | " + want.columns + " x " + want.cardW + " | "
                                  + page.layout.columns + " x " + page.layout.cardW + " | " + shown + " | " + off
                                  + (ok ? "" : "  <- wrong"))
            }
            onTriggered: {
                if (restUntil > 0) {
                    if (Date.now() < restUntil)
                        return
                    compare()
                    run += 1
                    if (run >= runs) {
                        stop()
                        smoke.check("random drags: at rest the grid shows the layout for the final width ("
                                    + (runs - bad) + " of " + runs + " right)", bad === 0)
                        extra.next()
                        return
                    }
                    plan()
                    return
                }
                frames += 1
                if (hold > 0) {
                    hold -= 1
                    return
                }
                if (legs.length === 0) {
                    // Rest: two layout steps for the trailing step, then the springs.
                    restUntil = Date.now() + 2 * Theme.layoutStep + 120
                    return
                }
                const leg = legs[0]
                w = leg.to > w ? Math.min(leg.to, w + leg.speed) : Math.max(leg.to, w - leg.speed)
                smoke.shell.width = w
                if (w === leg.to)
                    legs = legs.slice(1)
                if (random() < 0.15)
                    hold = between(1, 12)
            }
        }

        // The card's menu (parts/GameMenu.qml, protocol 1.6). A right click and the keyboard
        // (Menu, Shift+F10) open it; Esc and the scrim close it and the focus comes back;
        // hiding a game and the "show hidden" filter bring each other's change back; "no
        // saves" turns the protection off and back; a removal asks first, and Cancel keeps
        // the game; the launch question's button sets the choice and starts the game. The
        // ordinary fake library only: the games and their ways are its own (src/fake_daemon.rs).
        // The removal gives Clockwork Garden away for the rest of the process (the fake
        // daemon keeps it removed; no walk after this needs the game).
        Item {
            id: menuWalk

            property var steps: []
            property bool ready: false
            property int total: 0
            property var focusBefore: null
            property int launchBefore: 0
            property bool sawStarting: false
            // waitFor(): a condition checked every frame until it holds, or the time is up.
            property var until: null
            property bool ok: false
            property real deadline: 0

            function begin() {
                if (!smoke.ordinary) {
                    smoke.backend.log("menu: not the ordinary fake library, skipped")
                    return
                }
                const shell = smoke.shell
                const b = smoke.backend
                const page = smoke.page
                steps = [
                    () => {
                        // The games this walk works on, all near the top of the library.
                        page.scrollToTop()
                        const lantern = shell.cardOf("steam-900001")
                        const orbit = shell.cardOf("local-0193a5e2-0001")
                        const garden = shell.cardOf("local-0193a5e2-0002")
                        ready = lantern !== null && orbit !== null && garden !== null
                        total = b.count
                        smoke.check("menu: the three games of the walk are on screen",
                                    ready && total === b.total)
                        if (!ready)
                            return
                        // A right click on a store's game: the menu opens where the pointer is.
                        focusBefore = shell.activeFocusItem
                        const p = lantern.coverItem.mapToItem(null, lantern.coverItem.width / 2,
                                                               lantern.coverItem.height / 3)
                        b.smokePointer(0, p.x, p.y)
                        b.smokePointer(5, p.x, p.y)
                        b.smokePointer(6, p.x, p.y)
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        const menu = shell.gameMenu
                        const row = menu.rowAt(0)
                        const corner = row !== null ? row.mapToItem(null, 0, 0) : null
                        smoke.check("menu: a right click opens the card's menu (" + menu.items.length
                                    + " items: " + menu.items.map(i => i.label).join(" | ") + ")",
                                    menu.open && menu.game !== null && menu.game.gameId === "steam-900001"
                                    && menu.items.length === 2 && !menu.items.some(i => i.danger)
                                    && menu.menuPanel.Accessible.name === qsTrId("game.menu"))
                        smoke.check("menu: the panel is inside the window and the focus inside it",
                                    corner !== null && corner.x >= 0 && corner.y >= 0
                                    && corner.x + row.width <= shell.width && corner.y + row.height <= shell.height
                                    && menu.holds(shell.activeFocusItem))
                        const lantern = shell.cardOf("steam-900001")
                        const head = menu.headerItem
                        smoke.check("menu: its header names the game (\""
                                    + (head ? head.Accessible.name : "") + "\")",
                                    head !== null && head.Accessible.name === "Lantern Tide, Steam")
                        smoke.check("menu: its card is lit and marked while it is open",
                                    lantern !== null && lantern.menuOpen && lantern.lit)
                        smoke.check("menu: the items carry icons",
                                    menu.items.every(i => i.icon !== undefined && i.icon !== ""))
                        smoke.shot("-menu")
                        b.smokeKey(Qt.Key_Escape, 0)
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        const lantern = shell.cardOf("steam-900001")
                        smoke.check("menu: Esc closes it and the focus goes back to where it was",
                                    !shell.gameMenu.open && shell.activeFocusItem === focusBefore)
                        smoke.check("menu: closed, its card loses the mark",
                                    lantern !== null && !lantern.menuOpen)
                        // The keyboard: the Menu key on the focused card (Clockwork Garden,
                        // a game added by hand: three items).
                        Theme.keyboard = true
                        page.scrollToTop()
                        shell.grid.currentIndex = b.indexOf("local-0193a5e2-0002")
                        page.focusCards()
                        b.smokeKey(Qt.Key_Menu, 0)
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        const menu = shell.gameMenu
                        const card = shell.cardOf("local-0193a5e2-0002")
                        const at = card !== null ? card.mapToItem(menu, 0, 0) : null
                        smoke.check("menu: the Menu key opens the menu of the focused card ("
                                    + menu.items.length + " items)",
                                    menu.open && menu.game !== null
                                    && menu.game.gameId === "local-0193a5e2-0002" && menu.items.length === 3
                                    && menu.items[2].danger === true)
                        smoke.check("menu: it opens at the card's corner (" + Math.round(menu.atX) + ", "
                                    + Math.round(menu.atY) + ")",
                                    at !== null && Math.abs(menu.atX - at.x) < 1
                                    && Math.abs(menu.atY - at.y) < 1)
                        smoke.check("menu: the first item has the focus",
                                    menu.rowAt(0) !== null && menu.rowAt(0).activeFocus)
                        smoke.shot("-menu-keys")
                    },
                    300,
                    // The same menu in the other scheme (a picture to look at).
                    () => { if (ready) Theme.setDark(!Theme.dark, false) },
                    300,
                    () => { if (ready) smoke.shot("-menu-keys-other") },
                    300,
                    () => {
                        if (!ready)
                            return
                        Theme.setDark(!Theme.dark, false)
                        b.smokeKey(Qt.Key_End, 0)
                    },
                    200,
                    () => {
                        if (!ready)
                            return
                        const menu = shell.gameMenu
                        smoke.check("menu: End goes to the last item",
                                    menu.rowAt(2) !== null && menu.rowAt(2).activeFocus)
                        b.smokeKey(Qt.Key_Home, 0)
                    },
                    200,
                    () => {
                        if (!ready)
                            return
                        b.smokeKey(Qt.Key_Down, 0)
                    },
                    200,
                    () => {
                        if (!ready)
                            return
                        const menu = shell.gameMenu
                        smoke.check("menu: Home goes back to the first item, Down moves to the next",
                                    menu.rowAt(1) !== null && menu.rowAt(1).activeFocus)
                        b.smokeKey(Qt.Key_Escape, 0)
                    },
                    300,
                    () => {
                        if (!ready)
                            return
                        const menu = shell.gameMenu
                        const card = shell.cardOf("local-0193a5e2-0002")
                        smoke.check("menu: Esc closes and the focus is back on the card",
                                    !menu.open && card !== null && card.activeFocus)
                        b.smokeKey(Qt.Key_F10, Qt.ShiftModifier)
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        const menu = shell.gameMenu
                        smoke.check("menu: Shift+F10 opens the menu too", menu.open)
                        // A click on the scrim closes it.
                        const p = menu.mapToItem(null, 12, 12)
                        b.smokePointer(1, p.x, p.y)
                        b.smokePointer(2, p.x, p.y)
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        smoke.check("menu: a click on the scrim closes it", !shell.gameMenu.open)
                        // Hiding a game: a right click, a click on the first item.
                        const orbit = shell.cardOf("local-0193a5e2-0001")
                        const p = orbit.coverItem.mapToItem(null, orbit.coverItem.width / 2,
                                                            orbit.coverItem.height / 3)
                        b.smokePointer(0, p.x, p.y)
                        b.smokePointer(5, p.x, p.y)
                        b.smokePointer(6, p.x, p.y)
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        const menu = shell.gameMenu
                        smoke.check("menu: the first item hides the game (\"" + menu.items[0].label + "\")",
                                    menu.open && menu.items[0].label === qsTrId("game.hide"))
                        // Quiet Orbit stands at the end of the row: with no room on the right
                        // the panel opens to the left of the pointer.
                        const panel = menu.menuPanel
                        const flipped = menu.atX + panel.width + menu.edge > menu.width
                        smoke.check("menu: near the right edge it stays in the window ("
                                    + (flipped ? "left of the pointer" : "room enough") + ")",
                                    panel.x >= 0 && panel.x + panel.width <= menu.width
                                    && (!flipped || panel.x + panel.width <= menu.atX + 0.5))
                        const row = menu.rowAt(0)
                        const p = row.mapToItem(null, row.width / 2, row.height / 2)
                        b.smokePointer(1, p.x, p.y)
                        b.smokePointer(2, p.x, p.y)
                        return waitFor(() => !shell.gameMenu.open
                                       && b.indexOf("local-0193a5e2-0001") < 0, 4000)
                    },
                    () => {
                        if (!ready)
                            return
                        smoke.check("menu: a hidden game leaves the library (" + b.count + " of " + total + ")",
                                    ok && b.count === total - 1 && shell.filters.length === 0)
                        shell.openFilters()
                    },
                    600,
                    () => {
                        if (!ready)
                            return
                        const sheet = shell.filterSheet
                        const chip = sheet.chip("hidden")
                        smoke.check("filters: the sheet offers to show hidden games",
                                    chip !== null && chip.label === qsTrId("filters.show_hidden"))
                        if (chip !== null)
                            chip.toggled()
                        sheet.showButton.clicked()
                    },
                    600,
                    () => {
                        if (!ready)
                            return
                        const orbit = shell.cardOf("local-0193a5e2-0001")
                        smoke.check("filters: \"show hidden\" brings the hidden game back (" + b.count
                                    + " of " + total + ")",
                                    shell.filters.length === 1 && shell.filters[0] === "hidden"
                                    && b.count === total && orbit !== null && orbit.hidden === true)
                        smoke.check("menu: its card says it is hidden (\"" + (orbit ? orbit.fact : "") + "\")",
                                    orbit !== null && orbit.fact === qsTrId("card.hidden"))
                        // The menu of a hidden game brings it back.
                        const p = orbit.coverItem.mapToItem(null, orbit.coverItem.width / 2,
                                                            orbit.coverItem.height / 3)
                        b.smokePointer(0, p.x, p.y)
                        b.smokePointer(5, p.x, p.y)
                        b.smokePointer(6, p.x, p.y)
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        const menu = shell.gameMenu
                        smoke.check("menu: the hidden game's menu brings it back (\"" + menu.items[0].label + "\")",
                                    menu.open && menu.game !== null && menu.game.hidden
                                    && menu.items[0].label === qsTrId("game.unhide"))
                        menu.trigger(0)
                        return waitFor(() => {
                            const c = shell.cardOf("local-0193a5e2-0001")
                            return c !== null && !c.hidden
                        }, 4000)
                    },
                    () => {
                        if (!ready)
                            return
                        const orbit = shell.cardOf("local-0193a5e2-0001")
                        smoke.check("menu: brought back, the card stops saying it is hidden",
                                    ok && orbit !== null && !orbit.hidden
                                    && orbit.fact !== qsTrId("card.hidden"))
                        shell.resetFilters()
                    },
                    600,
                    () => {
                        if (!ready)
                            return
                        smoke.check("menu: hide and unhide leave the library as it was (" + b.count + ")",
                                    shell.filters.length === 0 && b.count === total)
                        // "No saves" by the keyboard: Menu, Down, Enter (Lantern Tide).
                        Theme.keyboard = true
                        page.scrollToTop()
                        shell.grid.currentIndex = b.indexOf("steam-900001")
                        page.focusCards()
                        b.smokeKey(Qt.Key_Menu, 0)
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        const menu = shell.gameMenu
                        smoke.check("menu: the second item says the game has no saves (\""
                                    + menu.items[1].label + "\")",
                                    menu.open && menu.items[1].label === qsTrId("game.menu.skip_saves"))
                        b.smokeKey(Qt.Key_Down, 0)
                    },
                    200,
                    () => {
                        if (!ready)
                            return
                        b.smokeKey(Qt.Key_Return, 0)
                        return waitFor(() => {
                            const c = shell.cardOf("steam-900001")
                            return c !== null && c.protection === "off"
                        }, 4000)
                    },
                    () => {
                        if (!ready)
                            return
                        const menu = shell.gameMenu
                        const lantern = shell.cardOf("steam-900001")
                        smoke.check("menu: \"no saves\" turns the protection off (" + (lantern ? lantern.protection : "?") + ")",
                                    ok && !menu.open && lantern !== null && lantern.protection === "off"
                                    && lantern.Accessible.name.indexOf(Format.protection("off")) >= 0)
                        b.smokeKey(Qt.Key_Menu, 0)
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        const menu = shell.gameMenu
                        smoke.check("menu: taken, the item offers to give the saves back (\""
                                    + menu.items[1].label + "\")",
                                    menu.open && menu.items[1].label === qsTrId("game.menu.copy_saves"))
                        menu.trigger(1)
                        return waitFor(() => {
                            const c = shell.cardOf("steam-900001")
                            return c !== null && c.protection === "protected"
                        }, 4000)
                    },
                    () => {
                        if (!ready)
                            return
                        const lantern = shell.cardOf("steam-900001")
                        smoke.check("menu: given back, the daemon's own judgement rules again ("
                                    + (lantern ? lantern.protection : "?") + ")",
                                    ok && lantern !== null && lantern.protection === "protected")
                        // The launch question's button: play Quiet Orbit (nobody knows
                        // where its saves are, so the window asks first).
                        launchBefore = b.gamePlaytime("local-0193a5e2-0001")
                        shell.play({ gameId: "local-0193a5e2-0001", name: "Quiet Orbit" })
                        return waitFor(() => shell.launchSheet.open && shell.launchSheet.settled, 5000)
                    },
                    () => {
                        if (!ready)
                            return
                        const sheet = shell.launchSheet
                        smoke.check("launch: the question offers the no-saves way too (\""
                                    + sheet.noSavesButton.label + "\", \"" + sheet.goButton.label + "\")",
                                    ok && sheet.mode === "no_saves" && sheet.noSavesButton.visible
                                    && sheet.noSavesButton.label === qsTrId("game.no_saves"))
                        smoke.shot("-launch-no-saves-choice")
                    },
                    // The picture first (it is taken on the next frame), then the answer.
                    300,
                    () => {
                        if (!ready)
                            return
                        const sheet = shell.launchSheet
                        sawStarting = false
                        sheet.noSavesButton.clicked()
                        return waitFor(() => {
                            sawStarting = sawStarting
                                           || b.playStateOf("local-0193a5e2-0001") === "launching"
                            return !shell.launchSheet.open
                                   && b.playStateOf("local-0193a5e2-0001") === "running"
                        }, 6000)
                    },
                    () => {
                        if (!ready)
                            return
                        const orbit = shell.cardOf("local-0193a5e2-0001")
                        smoke.check("launch: the button sets the choice and the game starts without a copy ("
                                    + (orbit ? orbit.protection : "?") + ")",
                                    ok && sawStarting && orbit !== null && orbit.protection === "off"
                                    && b.playStateOf("local-0193a5e2-0001") === "running")
                        return waitFor(() => shell.playStateOf("local-0193a5e2-0001") === "idle", 8000)
                    },
                    () => {
                        if (!ready)
                            return
                        const after = b.gamePlaytime("local-0193a5e2-0001")
                        smoke.check("launch: the session ran and its play time grew (" + launchBefore
                                    + " -> " + after + " s)",
                                    ok && after === launchBefore + 25 * 60)
                        // The choice stands; take it back from the menu.
                        shell.openGameMenu(shell.cardOf("local-0193a5e2-0001"))
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        shell.gameMenu.trigger(1)
                        return waitFor(() => {
                            const c = shell.cardOf("local-0193a5e2-0001")
                            return c !== null && c.protection === "unknown_paths"
                        }, 4000)
                    },
                    () => {
                        if (!ready)
                            return
                        const orbit = shell.cardOf("local-0193a5e2-0001")
                        smoke.check("menu: the choice taken back, the game asks about its saves again ("
                                    + (orbit ? orbit.protection : "?") + ")",
                                    ok && orbit !== null && orbit.protection === "unknown_paths")
                        // Removing a game added by hand: the question first, Cancel keeps it.
                        page.scrollToTop()
                        shell.openGameMenu(shell.cardOf("local-0193a5e2-0002"))
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        shell.gameMenu.trigger(2)
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        const menu = shell.gameMenu
                        const dialog = menu.confirmDialog
                        smoke.check("remove: the removal asks first (\"" + dialog.title + "\")",
                                    dialog.open && !menu.open
                                    && dialog.title === qsTrId("game.remove_confirm.title").arg("Clockwork Garden"))
                        menu.confirmCancel.clicked()
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        smoke.check("remove: Cancel keeps the game (" + b.count + " of " + total + ")",
                                    !shell.gameMenu.confirmDialog.open && b.count === total
                                    && b.indexOf("local-0193a5e2-0002") >= 0)
                        shell.openGameMenu(shell.cardOf("local-0193a5e2-0002"))
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        shell.gameMenu.trigger(2)
                    },
                    400,
                    () => {
                        if (!ready)
                            return
                        shell.gameMenu.confirmRemove.clicked()
                        return waitFor(() => b.indexOf("local-0193a5e2-0002") < 0, 4000)
                    },
                    () => {
                        if (!ready)
                            return
                        smoke.check("remove: the game leaves the library (" + b.count + " of " + total + ")",
                                    ok && b.count === total - 1 && !shell.gameMenu.open
                                    && !shell.gameMenu.confirmDialog.open && !shell.launchSheet.open)
                        // Leave the walk as it was found.
                        Theme.keyboard = false
                        b.smokePointer(0, 40, shell.height - 140)
                    },
                    // The end: back to the extra walk.
                    () => extra.next()
                ]
                run()
                return "wait"
            }
            function waitFor(condition, ms) {
                until = condition
                ok = false
                deadline = Date.now() + ms
                return "wait"
            }
            function run() {
                while (steps.length > 0) {
                    const s = steps.shift()
                    if (typeof s === "number") {
                        menuPause.interval = s
                        menuPause.restart()
                        return
                    }
                    if (s() === "wait")
                        return
                }
            }
            Timer {
                id: menuPause
                onTriggered: menuWalk.run()
            }
            FrameAnimation {
                running: menuWalk.until !== null
                onTriggered: {
                    menuWalk.ok = menuWalk.until()
                    if (menuWalk.ok || Date.now() > menuWalk.deadline) {
                        menuWalk.until = null
                        menuWalk.run()
                    }
                }
            }
        }
    }
}
