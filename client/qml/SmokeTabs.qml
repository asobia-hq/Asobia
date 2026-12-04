import QtQuick
import Asobia.Kit
import Asobia.App

// The smoke test's walk through the game page's tabs (parts/GameTabs.qml), run by Smoke.qml
// after the page's own checks; `begin(done)` holds the walk and calls `done` at the end. The
// fake daemon's data: src/fake_tabs.rs (History and About) and src/fake_saves.rs (Saves).
//
// The ordinary library checks: a store's game opens on About; the tabs switch by a click and
// by the arrows, and the page remembers the choice; About shows the store's text in the
// window's language, with genres and both requirements; History sums up Lantern Tide's 40
// sessions and lists the newest 30 by day, and its calendar shows the played days of 3 months,
// then of 6 months by a chip (the tiles follow, the page remembers it), a day's words on
// pointing, a click and Enter on a day scrolling the list to it, the arrows moving between
// days, and back to the calendar on the next arrow; time shared over midnight, the periods,
// the months and today on made-up dates; the oldest of a thousand sessions in one jump; Saves
// lists the copies, and Put back asks first (Esc closes the question, nothing is restored); an
// answer for another game is ignored;
// Paper Comet's one long session, Moss and Iron's empty History and About, a session that
// still runs, Saltwind Harbor's About failing with Try again; a game added by hand opens on
// History; with less motion a switch is instant; the page scrolls when History is long; and
// a closed page keeps no tabs and asks nothing while the window is resized.
//
// About's trailers and screenshots (parts/GameShots.qml, parts/MediaViewer.qml): Lantern Tide's
// mosaic of five tiles, its two trailers first, with "All 8" on the fifth, a slow picture
// waiting on a quiet tile, answers for
// another game, id or size ignored; unfolding shows all six (one after another, at once with
// less motion) and folding brings the mosaic back into view; the viewer opened from the
// keyboard, moved by the arrows and the wheel with "N of 6" right, the full picture asked for
// only around the one shown, "All at once" and its grid, Esc from a picture of the grid back
// to the grid and then closed, the keyboard back on its tile; a click on a tile and one on the
// scrim; the mouse's back button as Esc; a tilted wheel and a drag of the picture paging, a
// short drag springing back; the first trailer playing in the viewer (muted here) with its
// controls, Space pausing it, the page's trailer paused under it, its player let go when the
// viewer leaves it; the second one's failure in words (and "downloads are off" with the setting
// off); a trailer's muted preview under a resting pointer and none with trailers off; ten
// openings of a playing trailer and twenty of the viewer leave memory flat and no follower, and
// the open viewer renders nothing at rest. Paper Comet's failing pictures say so in words and
// are asked again on a click, as the user's own try again; a game without screenshots shows
// none.
//
// The hostile library checks that the markup game's odd sessions and text stay plain text and
// inside the page's width, and that its ten trailers and thirty screenshots unfold inside it
// and fill the viewer's strip and grid, and that a trailer location it must not play is none.
//
// Screenshots: ASOBIA_SMOKE_SHOT adds "-tabs-about", "-tabs-history", "-tabs-saves".
// A stress run: ASOBIA_TABS_REPEAT=25 walks the ordinary steps 25 times; ASOBIA_TABS_TRACE=1
// logs each ask and answer of the tabs and the window's stalls longer than 250 ms.
Item {
    id: s

    required property var smoke
    readonly property var shell: smoke.shell
    readonly property var backend: smoke.backend
    readonly property var detail: shell.gamePage
    readonly property var tabs: detail.tabsLoader.item
    property var steps: []
    property var done: null
    property int asksBefore: 0
    // The History calendar's checks: the 3 months' total, and the day picked.
    property real weeksTotal: 0
    property int pick: -1
    property string pickKey: ""
    property real jumpStarted: 0
    property real jumpSync: 0
    // Walks still to go (ASOBIA_TABS_REPEAT).
    property int rounds: 1
    // The screenshots' checks: the viewer, what was seen while waiting, memory and frames.
    readonly property var viewer: shell.mediaViewer
    property bool slowSeen: false
    property bool thumbFirst: false
    property real memBefore: 0
    property int cycles: 0
    property int frames: 0
    property int mediaAsks: 0
    property int retriesBefore: 0
    property bool trailersWere: true
    // The viewer's trailer: it began on a growing file, and the length it showed then.
    property bool sawGrowing: false
    property real lengthSeen: 0
    Connections {
        target: s.shell
        function onFrameSwapped() {
            s.frames += 1
        }
    }
    // The end of one walk: the next one, or back to the smoke test after the last.
    function walked() {
        rounds -= 1
        if (rounds === 0) {
            watch.running = false
            s.done()
        }
    }

    function click(item) {
        const p = item.mapToItem(null, item.width / 2, item.height / 2)
        backend.smokePointer(0, p.x, p.y)
        backend.smokePointer(1, p.x, p.y)
        backend.smokePointer(2, p.x, p.y)
    }
    function open(id) {
        smoke.page.scrollToTop()
        const card = shell.cardOf(id)
        smoke.check("tabs: the card of " + id + " is on screen", card !== null)
        if (card)
            shell.openDetail(card)
        return waitUntil(() => detail.settledOpen && detail.stage >= 3 && s.tabs !== null
                         && detail.tabsLoader.status === Loader.Ready, 6000)
    }
    function close() {
        shell.closeDetail()
        return waitUntil(() => !detail.visible, 4000)
    }
    function pane(key) {
        return key === "about" ? tabs.aboutPane : (key === "history" ? tabs.historyPane : tabs.savesPane)
    }
    function content(key) {
        const p = pane(key)
        return p ? p.item : null
    }
    // Waits for a tab's content to have its answer.
    function settle(key) {
        return waitUntil(() => {
            const c = content(key)
            return c !== null && c.phase !== "loading"
        }, 5000)
    }
    // Every text under `root` is plain text and, where it wraps or elides, inside its own width
    // and inside the tabs' width.
    function textsBehave(root) {
        const bad = []
        const walk = item => {
            if (!item || !item.visible)
                return
            if (item.textFormat !== undefined && item.text !== undefined && item.text !== "") {
                if (item.textFormat !== Text.PlainText)
                    bad.push("rich: " + item.text.substring(0, 20))
                const bounded = item.wrapMode !== Text.NoWrap || item.elide !== Text.ElideNone
                if (bounded && item.contentWidth > item.width + 1)
                    bad.push("wider than itself: " + Math.round(item.contentWidth) + " > " + Math.round(item.width))
                const right = item.mapToItem(tabs, Math.min(item.width, item.contentWidth), 0).x
                if (right > tabs.width + 1)
                    bad.push("past the tabs: " + Math.round(right) + " > " + Math.round(tabs.width))
            }
            for (let i = 0; i < item.children.length; i++)
                walk(item.children[i])
        }
        walk(root)
        return bad
    }

    // The About tab's mosaic.
    function media() {
        const a = content("about")
        return a ? a.mediaItem : null
    }
    // Scrolls the page so `item` stands near the top of its view.
    function bringIntoView(item) {
        const y = item.mapToItem(detail.scroller.contentItem, 0, 0).y - 120
        detail.scroller.contentY = Math.max(0, Math.min(detail.scroller.contentHeight - detail.scroller.height, y))
    }
    // The mosaic's tiles on screen (laid out and fully in).
    function tilesShown(m) {
        let n = 0
        for (let i = 0; i < m.count; ++i) {
            const t = m.tileAt(i)
            if (t && t.visible && t.opacity > 0.99)
                n += 1
        }
        return n
    }
    // The viewer is open and at rest.
    function viewerOpen() {
        return viewer.open && viewer.settled && viewer.stage !== null
    }
    function viewerGone() {
        return !viewer.open && !viewer.loader.active
    }
    // `item` holds the window's keyboard focus or is an ancestor of the item that does.
    function hasFocus(item) {
        for (let p = shell.activeFocusItem; p; p = p.parent)
            if (p === item)
                return true
        return false
    }

    // `item` stands inside the page's view.
    function shown(item) {
        const y = item.mapToItem(detail.scroller, 0, 0).y
        return y >= 0 && y + item.height <= detail.scroller.height
    }
    // History's sums by day and its periods, on made-up dates (pure functions: whatever today is).
    function pureChecks(h) {
        const d = (y, m, day, hh, mm) => new Date(y, m, day, hh || 0, mm || 0)
        const iso = t => t.toISOString()
        const dec7 = d(2026, 11, 7)
        // A session from 23:50 to 00:20, 20 minutes played (sleep left out): shared 1 to 2.
        const night = { started_at: iso(d(2026, 11, 5, 23, 50)), ended_at: iso(d(2026, 11, 6, 0, 20)), played_s: 1200 }
        const split = h.perDayOf([night], d(2026, 10, 1), dec7, dec7.getTime())
        const d5 = split[h.dayKey(d(2026, 11, 5))], d6 = split[h.dayKey(d(2026, 11, 6))]
        smoke.check("history sums: a session over midnight shares its time by the clock, its launch on the first day",
                    d5 && d6 && Math.abs(d5.s - 400) < 1 && Math.abs(d6.s - 800) < 1 && d5.n === 1 && d6.n === 0
                    && d6.jump === h.dayKey(d(2026, 11, 5)))
        const clipped = h.perDayOf([night], d(2026, 11, 6), dec7, dec7.getTime())
        smoke.check("history sums: clipped at the period's start, the day before is not counted",
                    clipped[h.dayKey(d(2026, 11, 5))] === undefined && Math.abs(clipped[h.dayKey(d(2026, 11, 6))].s - 800) < 1
                    && clipped[h.dayKey(d(2026, 11, 6))].n === 0)
        // Monday 7 December: 3 months from 7 September, 6 months from 7 June, a year from 7 December 2025.
        const sep15 = { started_at: iso(d(2026, 8, 15, 20)), ended_at: iso(d(2026, 8, 15, 21)), played_s: 3600 }
        const jun10 = { started_at: iso(d(2026, 5, 10, 20)), ended_at: iso(d(2026, 5, 10, 21)), played_s: 3600 }
        const days = h.perDayOf([sep15, jun10], h.cutoffOf("year", dec7), dec7, dec7.getTime())
        const weeks = h.calendarOf("quarter", dec7, days, 1, 3600)
        const half = h.calendarOf("half", dec7, days, 1, 3600)
        const year = h.calendarOf("year", dec7, days, 0, 3600)
        smoke.check("history periods: from today back by the date, the grid from the week holding the first day",
                    h.dayKey(new Date(weeks.start)) === h.dayKey(d(2026, 8, 7)) && weeks.offset === 0
                    && h.dayKey(new Date(half.start)) === h.dayKey(d(2026, 5, 7)) && half.offset === 6
                    && h.dayKey(new Date(year.start)) === h.dayKey(d(2025, 11, 7)) && year.offset === 0
                    && weeks.days[weeks.days.length - 1].key === h.dayKey(dec7))
        smoke.check("history periods: the launch of 15 September counts in 3 months, 10 June in 6 months",
                    h.statsOf([sep15], weeks).count === 1 && h.statsOf([sep15, jun10], half).count === 2
                    && h.statsOf([sep15, jun10], weeks).count === 1 && weeks.days.some(x => x.n === 1 && x.level > 0))
        const thu3 = h.calendarOf("quarter", d(2026, 11, 3), {}, 1, 1)
        const december = thu3.months.find(m => m.month === 11)
        smoke.check("history months: a month's name stands over the column holding its 1st",
                    december !== undefined && december.col === thu3.cols - 1
                    && thu3.months.every(m => m.col === 0 || thu3.days.some(x => x.col === m.col && new Date(x.t).getDate() === 1
                                                                             && new Date(x.t).getMonth() === m.month)))
        // The clocks moved (29 March 2026 in much of Europe): yesterday is still yesterday.
        smoke.check("history titles: today and yesterday by the date",
                    h.dayTitle(d(2026, 2, 29, 0, 30), d(2026, 2, 30)) === qsTrId("format.yesterday")
                    && h.dayTitle(d(2026, 2, 30, 23, 59), d(2026, 2, 30)) === qsTrId("format.today")
                    && h.dayTitle(d(2026, 2, 28, 23, 59), d(2026, 2, 30)) !== qsTrId("format.yesterday"))
        const nowMs = Date.now()
        const odd = [{ started_at: "not a date" }, { started_at: iso(new Date(nowMs + 3600 * 1000)) },
                     { started_at: iso(new Date(nowMs - 3600 * 1000)), played_s: 60 }, null]
        smoke.check("history sessions: an unreadable or future start is left out", h.validOf(odd, nowMs).length === 1)
        // Midnight while the tab is open: one `today` moves everything.
        const before = h.today
        const titleBefore = h.byDay[0].title
        h.today = h.addDays(before, 1)
        const moved = h.cal.days[h.cal.days.length - 1].key === h.dayKey(h.today) && h.byDay[0].title !== titleBefore
        h.today = before
        smoke.check("history: a new day moves the calendar and the list's headings",
                    moved && h.byDay[0].title === titleBefore && h.cal.days[h.cal.days.length - 1].today)
    }
    // The heading of History's day `key` is listed and stands inside the page's view.
    function headingShown(h, key) {
        const heading = h.headingOf(key)
        if (!heading)
            return false
        const y = heading.mapToItem(detail.scroller, 0, 0).y
        return y >= 0 && y + heading.height <= detail.scroller.height
    }
    // The indicator stands under the chosen tab's label, as wide as it.
    function indicatorUnder(index) {
        const label = tabs.tabAt(index).labelItem
        const at = label.mapToItem(tabs.bar, 0, 0)
        const ind = tabs.indicator
        backend.log("tabs: indicator " + ind.x.toFixed(1) + " + " + ind.width.toFixed(1) + ", label " + at.x.toFixed(1)
                    + " + " + label.width.toFixed(1))
        return ind.visible && Math.abs(ind.x - at.x) < 1 && Math.abs(ind.width - label.width) < 1
    }
    function begin(done) {
        s.done = done
        if (!(smoke.ordinary || smoke.fake === "hostile") || !backend.canHistory || !backend.canAbout) {
            smoke.check("tabs: the daemon offers history and about (" + backend.canHistory + ", " + backend.canAbout + ")",
                        !smoke.ordinary || (backend.canHistory && backend.canAbout))
            done()
            return
        }
        // ASOBIA_TABS_REPEAT walks the ordinary library's steps that many times: an ask lost
        // while a tab is being made showed in about one walk of four (02.12.2026), so a stress
        // run of 25 walks finds such a race where one walk mostly passes.
        rounds = smoke.fake === "hostile" ? 1 : Math.max(1, parseInt(backend.env("ASOBIA_TABS_REPEAT")) || 1)
        smoke.hangGuard.interval = smoke.hangGuard.interval + 60000 * rounds
        smoke.hangGuard.restart()
        if (smoke.fake !== "hostile")
            cardOfAtOnce()
        steps = []
        for (let i = 0; i < rounds; ++i)
            steps = steps.concat(smoke.fake === "hostile" ? hostileSteps() : ordinarySteps())
        watch.running = backend.env("ASOBIA_TABS_TRACE") === "1"
        next()
    }

    // The grid takes a change of its rows only when it next lays out, so right after a change
    // the card standing at a row can be another game's. A card asked for at once is still the
    // game's own: the walk opened another game than the one it named when a removal came just
    // before it (02.12.2026). The second card's game, searched for, moves to the first row.
    function cardOfAtOnce() {
        smoke.page.scrollToTop()
        shell.grid.forceLayout()
        const second = shell.grid.itemAtIndex(1)
        if (!second) {
            smoke.check("tabs: a second card to search for", false)
            return
        }
        const id = second.gameId
        backend.setFilter(second.name, shell.flagsOf(shell.filters), shell.storesOf(shell.filters),
                          shell.accountsOf(shell.filters), shell.sort)
        const moved = backend.indexOf(id) === 0
        const raw = shell.grid.itemAtIndex(0)
        backend.log("tabs: right after the change the grid's first card is the game's: " + (raw !== null && raw.gameId === id))
        const card = shell.cardOf(id)
        smoke.check("tabs: a card asked for right after the rows changed is the game's (moved " + moved + ")",
                    moved && card !== null && card.gameId === id)
        shell.applyFilter()
        shell.grid.forceLayout()
    }

    function ordinarySteps() {
        return [
            () => {
                detail.tab = ""
                detail.historyPeriod = ""
                return open("steam-900001")
            },
            () => {
                // The ledger is the supporting pane: one spacer beside the tabs, or below them.
                const tl = detail.tabsLoader, lg = detail.ledgerItem, pn = detail.panes
                smoke.check("tabs: the row is under the hero, " + (pn.sideBySide ? "beside" : "above")
                            + " the ledger, with three tabs",
                            tabs.visible && tabs.tabAt(0) !== null && tabs.tabAt(2) !== null
                            && tl.y >= detail.heroItem.height * 0.9
                            && (pn.sideBySide ? Math.abs(tl.x + tl.width + pn.spacer - lg.x) < 0.5
                                              : lg.y >= tl.y + tl.height))
                smoke.check("tabs: a store's game opens on About", tabs.current === "about")
                smoke.check("tabs: the tab row is one tab stop with the tab list role",
                            tabs.bar.activeFocusOnTab && tabs.bar.Accessible.role === Accessible.PageTabList
                            && tabs.tabAt(1).Accessible.role === Accessible.PageTab)
                return settle("about")
            },
            () => {
                const a = content("about")
                const ru = detail.tabLang === "ru"
                smoke.check("tabs: the indicator stands under About", indicatorUnder(0))
                smoke.check("about: the store's text in the window's language (" + detail.tabLang + ")",
                            a.phase === "ready" && a.descriptionItem.text.indexOf(ru ? "выдуманная" : "made-up") >= 0)
                smoke.check("about: genres, makers and both requirements are shown",
                            a.info.genres.length === 3 && a.facts.length === 3 && a.requirementsItem.visible
                            && a.minLines.length === 5 && a.recLines.length === 5)
                smoke.check("about: requirements stand side by side when wide, else stacked ("
                            + Math.round(a.requirementsItem.width) + " px)",
                            a.requirementsItem.sideBySide === (a.requirementsItem.width >= 2 * 260 + 16))
                smoke.check("about: the text stays inside the tabs", textsBehave(a).length === 0)
                // Developer, publisher, release: the same gap between each two on a line, none
                // wider than the row (the author, 02.12.2026).
                const facts = []
                for (let i = 0; i < a.factsItem.children.length; ++i) {
                    const f = a.factsItem.children[i]
                    if (f.visible && f.width > 0 && f.modelData !== undefined)
                        facts.push(f)
                }
                let gapsEven = facts.length === 3
                for (let i = 1; i < facts.length; ++i) {
                    const p = facts[i - 1], f = facts[i]
                    if (f.width > a.factsItem.width + 0.5)
                        gapsEven = false
                    if (Math.abs(f.y - p.y) < 0.5 && Math.abs(f.x - (p.x + p.width) - Theme.aboutFactGap) > 0.5)
                        gapsEven = false
                }
                smoke.check("about: makers and release stand an even gap apart", gapsEven)
                smoke.shot("-tabs-about")
                // An answer for another game is not this page's.
                backend.aboutReady("steam-900005", a.lang, "{\"error\":\"net.unavailable\"}")
                // Nor one in a language the page does not show.
                backend.aboutReady(a.gameId, a.lang === "ru" ? "en" : "ru", "{\"error\":\"net.unavailable\"}")
                backend.historyReady("steam-900005", "{\"sessions\":[],\"count\":0,\"total_s\":0,\"longest_s\":0}")
                smoke.check("tabs: an answer for another game or language is ignored",
                            a.phase === "ready" && a.info !== null)
                s.slowSeen = false
                const m = a.mediaItem
                // The slow picture (s4, 1.5 s) waits on a quiet tile: seen while the tiles come in.
                return waitUntil(() => {
                    const slow = m.tileAt(4)
                    if (slow && slow.phase === "waiting" && slow.placeholderShown && !slow.pictureShown)
                        s.slowSeen = true
                    return m.tileAt(0) !== null && m.tileAt(0).pictureShown && slow !== null && slow.pictureShown
                }, 6000)
            },
        ].concat(mediaSteps()).concat([
            () => {
                s.asksBefore = detail.tabAsks
                detail.scroller.contentY = 0
                click(tabs.tabAt(1))
                return settle("history")
            },
            // The indicator's slide.
            500,
            () => {
                const h = content("history")
                smoke.check("tabs: a click chooses History, and the page remembers it",
                            tabs.current === "history" && detail.tab === "history")
                smoke.check("tabs: History was asked for only when first shown",
                            detail.tabAsks === s.asksBefore + 1)
                smoke.check("tabs: the indicator slid under History", indicatorUnder(1))
                smoke.check("history: 40 sessions summed up, the newest 30 listed by day (" + h.count + ")",
                            h.phase === "ready" && h.count === 40 && h.byDay.reduce((n, d) => n + d.items.length, 0) === 30
                            && h.daysRepeater.count === h.byDay.length)
                smoke.check("history: the longest session and the total are the daemon's",
                            h.longestS > 0 && h.totalS >= h.longestS)
                smoke.check("history: the text stays inside the tabs", textsBehave(h).length === 0)
                smoke.check("history: a long history makes the page scroll",
                            detail.scroller.interactive && detail.scroller.contentHeight > detail.scroller.height)
                detail.scroller.contentY = 240
                smoke.check("scroll: scrolled, the page is clipped to its round corners",
                            detail.clipWindow.layered)
                detail.scroller.contentY = 0
                smoke.shot("-tabs-history")
                const c = h.cal
                // The sessions within the calendar, counted here on their own.
                const within = h.sessions.filter(x => new Date(x.started_at).getTime() >= c.start)
                const keys = {}
                within.forEach(x => keys[h.dayKey(new Date(x.started_at))] = true)
                const launched = c.days.filter(d => d.n > 0)
                // 3 calendar months back from today, whole days, from the column holding the first.
                const first = h.cutoffOf("quarter", h.today)
                const span = Math.round((h.today.getTime() - first.getTime()) / 86400000) + 1
                smoke.check("calendar: 3 months at first, from the week holding their first day, today last and outlined ("
                            + c.cols + " columns, " + c.days.length + " days)",
                            h.shownPeriod === "quarter" && c.days.length === span && span >= 90 && span <= 93
                            && c.cols === Math.floor((c.offset + span - 1) / 7) + 1
                            && c.days[0].key === h.dayKey(first)
                            && c.days[c.days.length - 1].today && c.days.filter(d => d.today).length === 1)
                smoke.check("calendar: the game's launches are on their days, every day with play coloured ("
                            + launched.length + " of " + Object.keys(keys).length + ")",
                            launched.length > 0 && launched.length === Object.keys(keys).length
                            && launched.every(d => keys[d.key] === true)
                            && c.days.every(d => (d.level > 0) === (d.n > 0 || d.s > 0) && d.level <= 4))
                const withinPlayed = within.reduce((t, x) => t + x.played_s, 0)
                const daysPlayed = c.days.reduce((t, d) => t + d.s, 0)
                smoke.check("calendar: the tiles count the 3 months (" + h.periodStats.count + " of " + h.count + ")",
                            h.periodStats.count === within.length && within.length < h.count
                            && Math.abs(h.periodStats.total - daysPlayed) < 0.5 && h.periodStats.total >= withinPlayed - 0.5
                            && h.periodStats.longest === Math.max(...within.map(x => x.played_s)))
                pureChecks(h)
                smoke.check("calendar: one tab stop with a role and a name",
                            h.calendarItem.activeFocusOnTab && h.calendarItem.Accessible.role === Accessible.Table
                            && h.calendarItem.Accessible.name !== "")
                s.weeksTotal = h.periodStats.total
                // The calendar on screen, then 6 months.
                detail.scroller.contentY = h.calendarItem.mapToItem(detail.scroller.contentItem, 0, 0).y - 160
                click(h.chipRepeater.itemAt(1))
                return waitUntil(() => h.shownPeriod === "half", 2000)
            },
            () => {
                const h = content("history")
                const half = h.addDays(h.today, 0)
                half.setMonth(half.getMonth() - 6)
                smoke.check("calendar: a click on 6 months shows them, and the page remembers it ("
                            + h.cal.cols + " columns)",
                            h.shownPeriod === "half" && h.cal.cols >= 26 && h.cal.cols <= 28 && detail.historyPeriod === "half"
                            && (half.getDate() !== h.today.getDate() || h.cal.days[0].key === h.dayKey(half))
                            && h.chipRepeater.itemAt(1).selected && !h.chipRepeater.itemAt(0).selected)
                smoke.check("calendar: the tiles follow the period (" + h.periodStats.count + ")",
                            h.periodStats.count === 40 && h.periodStats.total > s.weeksTotal)
                const bad = textsBehave(h)
                smoke.check("calendar: the text stays inside the tabs" + (bad.length ? " (" + bad[0] + ")" : ""), bad.length === 0)
                const played = h.cal.days.find(d => d.n > 0)
                const none = h.cal.days.find(d => d.n === 0 && d.s <= 0)
                const playedText = h.dayText(played)
                const noneText = h.dayText(none)
                smoke.check("calendar: a played day's words (" + playedText + ")",
                            playedText.indexOf(h.shortTime(played.s)) > 0
                            && playedText.indexOf(qsTrId("game.history.day_launches", played.n)) > 0)
                smoke.check("calendar: an empty day's words (" + noneText + ")",
                            noneText.endsWith(qsTrId("game.history.day_none").arg("")) && noneText.length > 6)
                // Pointed at, a day says what was played.
                s.pick = h.cal.days.indexOf(played)
                const at = h.calendarItem.centreOf(s.pick)
                const p = h.calendarItem.mapToItem(null, at.x, at.y)
                backend.smokePointer(0, p.x, p.y)
                return waitUntil(() => h.tipItem.opacity > 0.9, 4000)
            },
            () => {
                const h = content("history")
                smoke.check("calendar: pointed at, a day says what was played (" + h.tipItem.text + ")",
                            h.calendarItem.hoverIndex === s.pick && h.tipItem.visible
                            && h.tipItem.text === h.dayText(h.cal.days[s.pick]))
                // A click on the oldest played day: its sessions are past the first 30 listed.
                const oldest = h.sessions[h.sessions.length - 1]
                s.pickKey = h.dayKey(new Date(oldest.started_at))
                const i = h.cal.days.findIndex(d => d.key === s.pickKey)
                const at = h.calendarItem.centreOf(i)
                const p = h.calendarItem.mapToItem(null, at.x, at.y)
                backend.smokePointer(0, p.x, p.y)
                backend.smokePointer(1, p.x, p.y)
                backend.smokePointer(2, p.x, p.y)
                smoke.check("calendar: a click on a day past the list lists it and lights it (" + h.shownCount + ")",
                            i >= 0 && h.litKey === s.pickKey && h.shownCount >= h.sessions.length)
                return waitUntil(() => headingShown(h, s.pickKey), 5000)
            },
            () => {
                const h = content("history")
                smoke.check("calendar: the list scrolled to the clicked day's heading", headingShown(h, s.pickKey))
                // The keyboard: from a week after a played day, Left, Down, Up, then Enter.
                const days = h.cal.days
                s.pick = days.findIndex((d, i) => d.n > 0 && i + 7 < days.length - 1
                                        && d.key !== s.pickKey && i > days.length / 2)
                h.calendarItem.forceActiveFocus()
                h.calendarItem.moveTo(s.pick + 7)
                backend.smokeKey(Qt.Key_Left, 0)
                const left = h.calendarItem.focusIndex
                backend.smokeKey(Qt.Key_Down, 0)
                const down = h.calendarItem.focusIndex
                backend.smokeKey(Qt.Key_Up, 0)
                smoke.check("calendar: Left goes a week back, Down and Up a day (" + left + ", " + down + ")",
                            s.pick >= 0 && left === s.pick && down === s.pick + 1 && h.calendarItem.focusIndex === s.pick)
                smoke.check("calendar: the focused day has its ring and its name",
                            h.calendarItem.activeFocus && Theme.keyboard
                            && h.calendarItem.Accessible.name.indexOf(h.dayText(days[s.pick])) > 0)
                s.pickKey = days[s.pick].key
                backend.smokeKey(Qt.Key_Return, 0)
                smoke.check("calendar: Enter on a played day lights it in the list", h.litKey === s.pickKey)
                return waitUntil(() => headingShown(h, s.pickKey), 5000)
            },
            () => {
                const h = content("history")
                const hd = h.headingOf(s.pickKey)
                smoke.check("calendar: Enter scrolled the list to that day ("
                            + (hd ? Math.round(hd.mapToItem(detail.scroller, 0, 0).y) + " in " + Math.round(detail.scroller.height)
                                    + ", scrolled " + Math.round(detail.scroller.contentY) + " of "
                                    + Math.round(detail.scroller.contentHeight - detail.scroller.height) : "not listed") + ")",
                            headingShown(h, s.pickKey))
                // The next arrow brings the calendar back into view.
                backend.smokeKey(Qt.Key_Right, 0)
                return waitUntil(() => shown(h.calendarItem), 5000)
            },
            () => {
                const h = content("history")
                smoke.check("calendar: an arrow after a jump brings the calendar back", shown(h.calendarItem))
                // A thousand sessions over a year: the oldest day is listed at once, in one step.
                const now = Date.now()
                const many = []
                for (let i = 0; i < 1000; ++i) {
                    const start = now - (i * 8.7 + 1) * 3600 * 1000
                    many.push({ started_at: new Date(start).toISOString(), ended_at: new Date(start + 1800 * 1000).toISOString(),
                                played_s: 1800 })
                }
                backend.historyReady(h.gameId, JSON.stringify({ sessions: many, count: 1000, total_s: 1800000, longest_s: 1800 }))
                smoke.check("history: a thousand sessions are taken (" + h.valid.length + ")",
                            h.phase === "ready" && h.valid.length === 1000)
                s.pickKey = h.dayKey(new Date(many[999].started_at))
                s.jumpStarted = Date.now()
                h.showDay(s.pickKey)
                s.jumpSync = Date.now() - s.jumpStarted
                smoke.check("history: the oldest of a thousand is listed in one step (" + h.shownCount + ")",
                            h.shownCount === Math.ceil(1000 / h.pageSize) * h.pageSize)
                return waitUntil(() => headingShown(h, s.pickKey), 15000)
            },
            () => {
                const h = content("history")
                const took = Date.now() - s.jumpStarted
                backend.log("history: the jump to the oldest of 1000 sessions took " + s.jumpSync + " ms at once, "
                            + took + " ms until shown")
                smoke.check("history: the jump to the oldest of a thousand shows it (" + took + " ms)",
                            headingShown(h, s.pickKey) && took < 10000)
                h.request()
                return waitUntil(() => h.phase === "ready" && h.sessions.length === 40, 5000)
            },
            () => {
                const h = content("history")
                smoke.check("history: asked again, the game's own sessions are back", h.sessions.length === 40)
                backend.smokePointer(0, 2, 2)
                detail.scroller.contentY = 0
                tabs.bar.forceActiveFocus()
                backend.smokeKey(Qt.Key_Right, 0)
                return settle("saves")
            },
            () => {
                const v = content("saves")
                smoke.check("tabs: Right chooses the next tab", tabs.current === "saves" && detail.tab === "saves")
                smoke.check("saves: the game's copies are listed, newest first (" + v.copies.copies.length + ")",
                            v.phase === "copies" && v.list.rowsRepeater.count === v.copies.copies.length
                            && v.copies.copies.length > 0
                            && v.copies.copies.every((c, i) => i === 0
                                                     || new Date(c.created_at) <= new Date(v.copies.copies[i - 1].created_at)))
                smoke.shot("-tabs-saves")
                v.copies.askPutBack(v.copies.copies[v.copies.copies.length - 1])
                return waitUntil(() => v.copies.plan !== null, 5000)
            },
            () => {
                const v = content("saves")
                smoke.check("saves: Put back asks first with what would change, nothing restored yet",
                            v.copies.askingId !== "" && v.copies.plan.totals.replace > 0 && !v.copies.restoring)
                backend.smokeKey(Qt.Key_Escape, 0)
            },
            200,
            () => {
                const v = content("saves")
                smoke.check("saves: Esc closes the question, the page stays open",
                            v.copies.askingId === "" && detail.open)
                tabs.bar.forceActiveFocus()
                backend.smokeKey(Qt.Key_Left, 0)
            },
            100,
            () => {
                smoke.check("tabs: Left chooses the previous tab", tabs.current === "history")
                backend.smokeKey(Qt.Key_Home, 0)
            },
            100,
            () => {
                smoke.check("tabs: Home chooses the first tab", tabs.current === "about")
                // Less motion: the content changes at once.
                Theme.reducedMotion = true
                tabs.go(1)
                smoke.check("tabs: with less motion the content changes at once",
                            tabs.historyPane.opacity === 1 && !tabs.aboutPane.visible)
                Theme.reducedMotion = false
                return close()
            },
            // Paper Comet: one long session.
            () => open("steam-900002"),
            () => {
                smoke.check("tabs: another game opens on the remembered tab", tabs.current === "history")
                return settle("history")
            },
            () => {
                const h = content("history")
                smoke.check("history: Paper Comet's one long session (9 h)",
                            h.count === 1 && h.byDay.length === 1 && h.longestS === 9 * 3600)
                smoke.check("calendar: the remembered 6 months, one day coloured, one launch counted",
                            h.shownPeriod === "half" && h.cal.days.filter(d => d.n > 0).length === 1
                            && h.periodStats.count === 1 && h.periodStats.longest === 9 * 3600)
                tabs.go(0)
                return settle("about")
            },
            // Paper Comet's pictures: one answers, one cannot be had, one is turned away.
            () => {
                const m = media()
                return waitUntil(() => m.tileAt(2) !== null && m.tileAt(1).failed && m.tileAt(2).failed
                                 && m.tileAt(0).pictureShown, 5000)
            },
            () => {
                const m = media(), t1 = m.tileAt(1), t2 = m.tileAt(2)
                smoke.check("media: three pictures are a big one and two stacked beside it, no All pill",
                            m.count === 3 && m.allPill === null && tilesShown(m) === 3 && Math.abs(t1.x - t2.x) < 0.5
                            && t2.y > t1.y && m.tileAt(0).height > t1.height && t1.x + t1.width <= m.width + 0.5)
                smoke.check("media: a picture that could not be had says so in words (" + t1.Accessible.name + ")",
                            t1.failed && t2.failed && m.pictures.error("s1", "thumb") === "net.unavailable"
                            && m.pictures.error("s2", "thumb") === "net.rate_limited"
                            && t1.Accessible.name.indexOf(t1.failedText) > 0 && t1.tipItem.text === t1.failedText
                            && !t1.pictureShown && t1.placeholderShown)
                s.mediaAsks = m.pictures.asks
                s.retriesBefore = m.pictures.retries
                bringIntoView(m)
                click(t1)
                return waitUntil(() => m.pictures.asks > s.mediaAsks && m.tileAt(1).failed, 3000)
            },
            () => {
                const m = media()
                smoke.check("media: a click on a failed picture asks for it again as the user's try again, nothing opens ("
                            + (m.pictures.asks - s.mediaAsks) + " ask)",
                            m.pictures.asks === s.mediaAsks + 1 && m.pictures.retries === s.retriesBefore + 1
                            && m.tileAt(1).failed && !viewer.open)
                backend.smokePointer(0, 2, 2)
                detail.scroller.contentY = 0
                // The walk goes on with History remembered.
                tabs.go(1)
                return close()
            },
        ]).concat(layoutSteps()).concat([
            // Moss and Iron: nothing played, nothing known.
            () => open("steam-900003"),
            () => settle("history"),
            () => {
                const h = content("history")
                smoke.check("history: no sessions, said calmly", h.phase === "empty")
                tabs.go(0)
                return settle("about")
            },
            () => {
                const a = content("about")
                smoke.check("about: nothing known, said calmly", a.phase === "empty")
                return close()
            },
            // A session that still runs.
            () => { detail.tab = "history"; return open("steam-900004") },
            () => settle("history"),
            () => {
                const h = content("history")
                smoke.check("history: a session that still runs says so",
                            h.phase === "ready" && !h.sessions[0].ended_at
                            && h.byDay[0].items[0] === h.sessions[0])
                tabs.go(0)
                return settle("about")
            },
            () => {
                const a = content("about")
                smoke.check("media: a game the store has no screenshots of shows no mosaic",
                            a.phase === "ready" && a.shots.length === 0 && !a.mediaItem.visible)
                return close()
            },
            // Saltwind Harbor: the store cannot be reached.
            () => { detail.tab = "about"; return open("steam-900005") },
            () => settle("about"),
            () => {
                const a = content("about")
                smoke.check("about: a failure is said in words, with Try again",
                            a.phase === "error" && a.errorKind === "net.unavailable"
                            && Format.errorKind("net.unavailable") !== Format.errorKind("")
                            && a.noteItem.visible && a.noteItem.button.visible)
                return close()
            },
            // A game added by hand, nothing chosen yet: History.
            () => { detail.tab = ""; return open("local-0193a5e2-0001") },
            () => {
                smoke.check("tabs: a game added by hand opens on History", tabs.current === "history")
                return close()
            },
            // Closed: no tabs kept, nothing asked while the window changes size.
            () => {
                smoke.check("tabs: a closed page keeps no tabs", detail.tabsLoader.item === null)
                s.asksBefore = detail.tabAsks
                // Moved by hand, then resized: the window stays where it was put (its place is
                // set once, at the start, never worked out from its size again).
                shell.x = shell.x + 7
                s.placeWas = [shell.x, shell.y]
                shell.width = shell.width - 120
            },
            200,
            () => { shell.width = shell.width + 120 },
            400,
            () => {
                smoke.check("tabs: a closed page asks nothing on resize",
                            detail.tabAsks === s.asksBefore && detail.tabsLoader.item === null)
                smoke.check("window: a resize leaves the window where it was (" + shell.x + ", " + shell.y + ")",
                            shell.x === s.placeWas[0] && shell.y === s.placeWas[1])
                shell.x = shell.x - 7
                s.walked()
            }
        ])
    }

    // ---- the page's layout (kit PaneLayout, kit TopBar) at the window sizes the author uses:
    // the blocks of one pane share its edges (only running text stops short, on the leading
    // edge), the ledger stands one spacer beside the tabs (or below them), and at no scroll
    // position does anything of the page show under the back button, the bar's Play or the
    // window's buttons without the top bar's surface over it.
    readonly property var layoutSizes: [[960, 600], [1280, 800], [1600, 900], [2560, 1440], [3440, 1440], [5120, 1440]]
    function rectIn(item) {
        return item.mapToItem(detail, 0, 0, item.width, item.height)
    }
    function overlaps(a, b) {
        return a.width > 0 && a.height > 0 && b.width > 0 && b.height > 0
            && a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
    }
    // The tab's blocks: [item, prose].
    function blocksOf(key, c) {
        if (key === "about")
            return [[c.descriptionItem, true], [c.factsItem, false], [c.requirementsItem, false], [c.mediaItem, false]]
        if (key === "history")
            return [[c.overviewItem, false], [c.calendarItem, false], [c.sessionsItem, false]]
        return [[c.placesItem, false], [c.list, false]]
    }
    function edgesBad(key) {
        const c = content(key), pn = detail.panes, bad = []
        const x0 = pn.primaryX, x1 = pn.primaryX + pn.primaryWidth
        const cols = c.divided ? [[x0, x0 + c.columnWidth], [x1 - c.columnWidth, x1]] : [[x0, x1]]
        if (Math.abs(tabs.width - pn.primaryWidth) > 0.5 || Math.abs(detail.tabsLoader.x - x0) > 0.5)
            bad.push("tabs " + Math.round(detail.tabsLoader.x) + "+" + Math.round(tabs.width))
        for (const [item, prose] of blocksOf(key, c)) {
            if (!item || !item.visible || item.width <= 0)
                continue
            const r = rectIn(item)
            const fits = cols.some(col => Math.abs(r.x - col[0]) < 0.5
                                   && (prose ? r.x + r.width <= col[1] + 0.5 : Math.abs(r.x + r.width - col[1]) < 0.5))
            if (!fits)
                bad.push(String(item).replace(/_QMLTYPE_\d+|\(0x[0-9a-f]+\)/g, "") + " " + Math.round(r.x) + ".." + Math.round(r.x + r.width))
        }
        return bad
    }
    // What of the page stands under a floating control at this scroll position and shows
    // there: not hidden by the page's top edge (shown while the page is scrolled, solid down
    // to just below the back button; the content fades out under it).
    function overlapsAt(key) {
        const edge = detail.topEdge
        const controls = [["back", detail.backButton]]
        if (shell.windowControls.visible)
            controls.push(["window buttons", shell.windowControls])
        const items = [["logo", detail.logoBoxItem], ["Play", detail.playButton], ["tab row", tabs.bar],
                       ["ledger", detail.ledgerItem], [key, tabs.currentPane]]
        const found = []
        for (const [cn, ci] of controls) {
            const cr = rectIn(ci)
            const hidden = edge.visible && cr.y + cr.height <= edge.mapToItem(detail, 0, edge.solid).y + 0.5
            for (const [n, it] of items) {
                if (!hidden && it && it.visible && it.opacity > 0.01 && overlaps(cr, rectIn(it)))
                    found.push(n + " under " + cn)
            }
        }
        return found
    }
    function layoutSteps() {
        const steps = [
            () => { s.tabWas = detail.tab; detail.tab = "about"; return open("steam-900001") },
            () => settle("about"),
            () => { s.sizeWas = [shell.width, shell.height] }
        ]
        for (const size of layoutSizes) {
            for (const key of ["about", "history", "saves"]) {
                steps.push(() => {
                    shell.width = size[0]
                    shell.height = size[1]
                    detail.scroller.contentY = 0
                    detail.tab = key
                    return settle(key)
                }, 500, () => {
                    layoutAll(detail.tabsLoader.item)
                    const pn = detail.panes, lg = detail.ledgerItem, tl = detail.tabsLoader
                    const tag = size[0] + "x" + size[1] + " " + key
                    const bad = edgesBad(key)
                    smoke.check("layout " + tag + ": the blocks of the primary pane share its edges"
                                + (content(key).divided ? " (two columns)" : "") + (bad.length ? " (" + bad.join(", ") + ")" : ""),
                                bad.length === 0)
                    smoke.check("layout " + tag + ": the ledger is the supporting pane, "
                                + (pn.sideBySide ? "one spacer beside the tabs" : "below them") + " ("
                                + Math.round(lg.x) + "+" + Math.round(lg.width) + ")",
                                pn.sideBySide ? Math.abs(lg.x - (tl.x + tl.width) - pn.spacer) < 0.5
                                                && Math.abs(lg.x + lg.width - pn.contentRight) < 0.5
                                                && Math.abs(lg.width - pn.fixedWidth) < 0.5
                                              : lg.y >= tl.y + tl.height && Math.abs(lg.x - pn.contentX) < 0.5
                                                && Math.abs(lg.width - pn.contentWidth) < 0.5)
                    // Every scroll position from the top to the end, and the first pixels of a
                    // scroll (where the top edge comes in).
                    const end = Math.max(0, detail.scroller.contentHeight - detail.scroller.height)
                    const ys = [Math.min(end, 1), Math.min(end, 2)]
                    for (let i = 0; i <= 24; ++i)
                        ys.push(end * i / 24)
                    let under = []
                    for (const y of ys) {
                        detail.scroller.contentY = y
                        const o = overlapsAt(key)
                        if (o.length > 0 && under.length === 0)
                            under = [o[0] + " at " + Math.round(y)]
                    }
                    detail.scroller.contentY = 0
                    smoke.check("layout " + tag + ": nothing shows under the back button or the window's buttons"
                                + (under.length ? " (" + under[0] + ")" : ""), under.length === 0)
                })
            }
        }
        steps.push(() => {
            shell.width = s.sizeWas[0]
            shell.height = s.sizeWas[1]
            detail.tab = "history"
            return settle("history")
        }, 500, () => {
            // The focus moving by a click, or coming back after Alt+Tab, never scrolls the
            // page; the keyboard's move does (kit FocusReveal).
            layoutAll(detail.tabsLoader.item)
            const sc = detail.scroller, fr = detail.focusReveal
            sc.contentY = Math.max(0, sc.contentHeight - sc.height)
            s.scrollWas = sc.contentY
            Theme.keyboard = false
            shell.navRail.forceActiveFocus()
            tabs.bar.forceActiveFocus()
        }, 600, () => {
            const sc = detail.scroller, fr = detail.focusReveal
            smoke.check("focus: a click's focus does not scroll the page (" + Math.round(sc.contentY) + ")",
                        s.scrollWas > 0 && sc.contentY === s.scrollWas)
            Theme.keyboard = true
            fr.consider(null)
            fr.consider(tabs.bar)
        }, 600, () => {
            const sc = detail.scroller, fr = detail.focusReveal
            smoke.check("focus: the focus coming back after Alt+Tab does not scroll the page (" + Math.round(sc.contentY) + ")",
                        sc.contentY === s.scrollWas)
            fr.consider(shell.navRail)
            fr.consider(tabs.bar)
        }, 900, () => {
            const y = tabs.bar.mapToItem(detail.scroller, 0, 0).y
            smoke.check("focus: the keyboard's move to the tabs scrolls them into view (" + Math.round(y) + ")",
                        y >= 0 && y + tabs.bar.height <= detail.scroller.height)
            Theme.keyboard = false
            detail.scroller.contentY = 0
            // The walk goes on with the tab it had chosen.
            detail.tab = s.tabWas
            return close()
        })
        return steps
    }
    property var sizeWas: [1600, 900]
    property string tabWas: ""
    property real scrollWas: 0
    property var placeWas: [0, 0]
    // Columns place their children only when they next lay out: now, deepest first.
    function layoutAll(item) {
        if (!item)
            return
        for (let i = 0; i < item.children.length; i++)
            layoutAll(item.children[i])
        if (typeof item.forceLayout === "function")
            item.forceLayout()
    }

    // Lantern Tide's trailers and screenshots: the mosaic, unfolding, the viewer (About is
    // shown). Its two trailers (protocol 1.9) come first: m1 plays the fake daemon's growing
    // stream, m2 cannot be had; then its six screenshots.
    function mediaSteps() {
        return [
            () => {
                const a = content("about"), m = a.mediaItem
                const t = i => m.tileAt(i)
                let laid = 0
                for (let i = 0; i < m.count; ++i)
                    laid += t(i).visible ? 1 : 0
                // Under the description, across the tab; divided (extra-large), the right column.
                const mp = m.mapToItem(a, 0, 0), dp = a.descriptionItem.mapToItem(a, 0, 0)
                const placed = a.divided ? mp.x >= dp.x + a.descriptionItem.width && Math.abs(mp.x + m.width - a.width) < 0.5
                                         : mp.y > dp.y && Math.abs(m.width - a.width) < 0.5
                smoke.check("media: Lantern Tide's About shows a mosaic of five tiles "
                            + (a.divided ? "beside" : "under") + " the description (" + laid + " of " + m.count + ")",
                            m.visible && m.count === 8 && laid === 5 && placed && Math.abs(m.width - a.columnWidth) < 0.5)
                const big = t(0), small = t(1), g = Theme.mediaGap
                smoke.check("media: the big tile spans two by two cells, the cells are 16:9, the big one is rounder",
                            Math.abs(big.width - (2 * small.width + g)) <= 1.5 && Math.abs(big.height - (2 * small.height + g)) <= 1.5
                            && Math.abs(small.width / small.height - 16 / 9) < 0.06 && big.radius > small.radius
                            && t(4).x + t(4).width <= m.width + 0.5)
                smoke.check("media: the trailers come first, the first on the big tile, each with a play badge and its name ("
                            + big.Accessible.name + ")",
                            big.isMovie && t(1).isMovie && !t(2).isMovie && big.badge.visible && !t(2).badge.visible
                            && big.Accessible.name === Format.trailerName("Launch trailer")
                            && t(1).Accessible.name === Format.trailerName("Gameplay: the lantern festival"))
                smoke.check("media: the fifth tile says " + (m.allPill ? m.allPill.label : "nothing"),
                            m.allPill !== null && m.allPill.visible && m.allPill.label === qsTrId("game.media.all").arg(8)
                            && m.allPill.Accessible.name === qsTrId("game.media.all_items_name").arg(8))
                smoke.check("media: the tiles are one tab stop, each named, the screenshots counted apart",
                            m.tileSet.activeFocusOnTab && !t(2).activeFocusOnTab
                            && t(2).Accessible.name === qsTrId("game.media.shot").arg(1).arg(6)
                            && m.tileSet.Accessible.name.indexOf(qsTrId("game.media.shots_trailers")) === 0)
                smoke.check("media: only the five laid out asked for their pictures (the trailers' stills)",
                            m.pictures.state("s3", "thumb") === "" && m.pictures.state("s5", "thumb") === ""
                            && ["t1", "t2", "s0", "s1", "s2"].every(id => m.pictures.state(id, "thumb") === "ready")
                            && m.pictures.state("s0", "full") === "")
                smoke.check("media: the slow picture waited on a quiet tile, then showed ("
                            + m.pictures.took["s2|thumb"] + " ms)",
                            s.slowSeen && m.pictures.took["s2|thumb"] >= 1400 && t(4).pictureShown)
                smoke.check("media: nothing plays in a tile that nobody points at",
                            !big.preview.loaded && backend.moviesFollowed() === 0)
                // Answers for another game, a picture not asked for, a size not asked for.
                const revision = m.pictures.revision
                backend.mediaReady("steam-900005", "s0", "thumb", "C:/elsewhere.png", "")
                backend.mediaReady(m.gameId, "s5", "thumb", "C:/elsewhere.png", "")
                backend.mediaReady(m.gameId, "s0", "full", "C:/elsewhere.png", "")
                smoke.check("media: answers for another game, id or size are ignored",
                            m.pictures.revision === revision && m.pictures.path("s5", "thumb") === ""
                            && m.pictures.path("s0", "full") === "")
                // The slow one asked again: it waits on a quiet tile.
                m.pictures.reload("s2", "thumb")
            },
            150,
            () => {
                const m = media(), slow = m.tileAt(4)
                smoke.check("media: asked again, the slow picture waits on a quiet tile",
                            slow.phase === "waiting" && slow.placeholderShown)
                return waitUntil(() => m.tileAt(4).pictureShown, 4000)
            },
            () => {
                const m = media()
                smoke.check("media: then its picture shows", m.tileAt(4).pictureShown)
                bringIntoView(m)
                click(m.allPill)
                // Right after the click the sixth is still on its way in.
                smoke.check("media: All unfolds the mosaic, the new tile comes in after the others",
                            m.unfolded && m.laidOut === 8 && m.tileAt(5).opacity < 0.5)
                return waitUntil(() => tilesShown(m) === 8 && !m.growing && m.tileAt(7).pictureShown, 4000)
            },
            () => {
                const m = media(), t5 = m.tileAt(5)
                smoke.check("media: unfolded, all eight show, the sixth under the mosaic, Show fewer after them",
                            tilesShown(m) === 8 && t5.y >= m.mosaicH + Theme.mediaGap - 1 && m.foldButton.visible
                            && m.foldButton.y >= m.tileAt(7).y + m.tileAt(7).height
                            && m.height >= m.foldButton.y + m.foldButton.height - 0.5
                            && m.allPill.opacity < 0.5)
                smoke.shot("-tabs-media-unfolded")
                // Scrolled down to "Show fewer", then folded: the mosaic comes back into view.
                detail.scroller.contentY = Math.max(0, Math.min(detail.scroller.contentHeight - detail.scroller.height,
                                                                m.foldButton.mapToItem(detail.scroller.contentItem, 0, 0).y
                                                                - detail.scroller.height + 80))
                click(m.foldButton)
                return waitUntil(() => !m.unfolded && !m.growing && tilesShown(m) === 5 && shown(m.tileSet), 4000)
            },
            () => {
                const m = media()
                smoke.check("media: Show fewer folds back to five, the pill back, the mosaic in view",
                            !m.unfolded && tilesShown(m) === 5 && m.allPill.visible && Math.abs(m.height - m.mosaicH) < 0.5
                            && shown(m.tileSet))
                // Less motion: all at once.
                Theme.reducedMotion = true
                m.unfold()
                const atOnce = tilesShown(m) === 8 && !m.growing
                m.fold()
                Theme.reducedMotion = false
                smoke.check("media: with less motion the tiles unfold at once", atOnce && tilesShown(m) === 5)
                // The viewer, from the keyboard: the second screenshot (the fourth tile).
                bringIntoView(m)
                m.tileSet.focusIndex = 2
                m.tileSet.forceActiveFocus()
                backend.smokeKey(Qt.Key_Right, 0)
                smoke.check("media: Right moves the keyboard to the next tile, ringed",
                            m.tileSet.focusIndex === 3 && m.tileAt(3).focused && Theme.keyboard
                            && m.tileSet.Accessible.name.indexOf(qsTrId("game.media.shot").arg(2).arg(6)) > 0)
                backend.smokeKey(Qt.Key_Return, 0)
                smoke.check("viewer: Enter on a tile opens it, the page stays", viewer.open && detail.open)
                s.thumbFirst = false
                return waitUntil(() => {
                    const slot = viewer.stage ? viewer.stage.slotOf(3) : null
                    if (slot && slot.thumbShown && !slot.fullShown)
                        s.thumbFirst = true
                    return viewerOpen() && slot !== null && slot.fullShown
                }, 5000)
            },
            () => {
                const v = viewer.stage
                backend.log("viewer: the thumbnail showed before the full picture: " + s.thumbFirst)
                smoke.check("viewer: a dialog over the window on the second screenshot (" + v.counter.text + ")",
                            v.index === 3 && v.counter.text === qsTrId("game.viewer.counter").arg(4).arg(8)
                            && v.Accessible.role === Accessible.Dialog && Modals.top === viewer && hasFocus(v)
                            && v.closeButton.Accessible.name === qsTrId("game.viewer.close")
                            && v.prevButton.Accessible.name !== "" && v.allButton.Accessible.name === qsTrId("game.viewer.all"))
                const slot = v.slotOf(3)
smoke.check("viewer: its full picture is in, laid inside the window",
                            slot.fullShown && slot.box.x >= 0 && slot.box.y >= 0
                            && slot.box.x + slot.box.width <= v.width && slot.box.y + slot.box.height <= v.strip.y)
                backend.smokeKey(Qt.Key_Right, 0)
                const right = v.index
                backend.smokeKey(Qt.Key_Left, 0)
                const left = v.index
                const c = v.mapToItem(null, v.width / 2, v.height / 2)
                backend.smokeWheel(c.x, c.y, -120, 0, 0)
                const wheel = v.index
                // A wheel tilted (or a sideways wheel): one step each, then it waits for it to rest.
                v.wheel({ angleDelta: Qt.point(-120, 0), pixelDelta: Qt.point(0, 0) })
                smoke.check("viewer: Right, Left, a wheel notch and a tilted wheel move between pictures ("
                            + right + ", " + left + ", " + wheel + ", " + v.index + ")",
                            right === 4 && left === 3 && wheel === 4 && v.index === 5
                            && v.counter.text === qsTrId("game.viewer.counter").arg(6).arg(8))
                smoke.check("viewer: the full picture is asked for only around the ones shown",
                            ["s0", "s1", "s2", "s3", "s4"].every(id => v.pictures.state(id, "full") !== "")
                            && v.pictures.state("s5", "full") === "")
                v.go(7)
                smoke.check("viewer: at the last picture the next arrow is gone", !v.nextButton.visible && v.prevButton.visible)
                v.go(4)
                click(v.allButton)
                return waitUntil(() => v.gridValue > 0.99 && v.gridTileAt(7) !== null, 4000)
            },
            () => {
                const v = viewer.stage
                const counted = qsTrId("game.viewer.count_trailers", 2) + " · " + qsTrId("game.viewer.count", 6)
                smoke.check("viewer: All at once shows the grid of eight, the keyboard on the picture shown ("
                            + v.counter.text + ")",
                            v.mode === "grid" && v.gridTileAt(7) !== null && v.gridSet.activeFocus
                            && v.gridSet.focusIndex === 4 && !v.strip.visible && v.counter.text === counted
                            && v.gridTileAt(0).isMovie && v.gridTileAt(0).badge.visible)
                backend.smokeKey(Qt.Key_Right, 0)
                backend.smokeKey(Qt.Key_Return, 0)
                smoke.check("viewer: Enter in the grid shows that picture large",
                            v.mode === "picture" && v.index === 5 && v.fromGrid)
                // The mouse's back button: from a picture of the grid back to the grid.
                const p = v.mapToItem(null, v.scrimPoint().x, v.scrimPoint().y)
                backend.smokePointer(0, p.x, p.y)
                backend.smokePointer(7, p.x, p.y)
                backend.smokePointer(8, p.x, p.y)
                smoke.check("viewer: the mouse's back button goes from a picture of the grid back to the grid",
                            viewer.open && v.mode === "grid" && detail.open)
                v.showPicture(5, true)
                backend.smokeKey(Qt.Key_Escape, 0)
                smoke.check("viewer: Esc from a picture of the grid goes back to the grid",
                            viewer.open && v.mode === "grid" && detail.open)
                backend.smokeKey(Qt.Key_Escape, 0)
                smoke.check("viewer: Esc in the grid closes the viewer, the page stays (" + viewer.open + ", " + detail.open + ", "
                            + shell.activeFocusItem + ")", !viewer.open && detail.open)
                return waitUntil(viewerGone, 4000)
            },
            () => {
                const m = media()
                smoke.check("viewer: closed, it keeps nothing and the keyboard is back on its tile ("
                            + shell.activeFocusItem + ", " + m.tileSet.focusIndex + ")",
                            viewer.stage === null && viewer.args === null && m.tileSet.activeFocus && m.tileSet.focusIndex === 3)
                Theme.keyboard = false
                content("about").openViewer(4)
                return waitUntil(viewerOpen, 4000)
            },
            () => {
                // The back button on a picture that was not opened from the grid closes the viewer;
                // the page under it stays (it used to take the button and go back).
                const v = viewer.stage
                const c = v.mapToItem(null, v.width / 2, v.height / 2)
                backend.smokePointer(0, c.x, c.y)
                backend.smokePointer(7, c.x, c.y)
                backend.smokePointer(8, c.x, c.y)
                smoke.check("viewer: the mouse's back button closes the viewer, the page stays",
                            !viewer.open && detail.open && detail.settledOpen)
                return waitUntil(viewerGone, 4000)
            },
            () => {
                const m = media()
                click(m.tileAt(0))
                return waitUntil(viewerOpen, 4000)
            },
            // The first trailer: it plays in the viewer, muted in this test, with its controls.
            () => {
                const v = viewer.stage
                smoke.check("viewer: a click on the big tile opens the first trailer, no previous arrow ("
                            + v.counter.text + ")",
                            v.index === 0 && !v.prevButton.visible && v.nextButton.visible && v.trailer !== null
                            && v.counter.text === qsTrId("game.viewer.counter").arg(1).arg(8))
                return waitUntil(() => v.trailer && v.trailer.player && v.trailer.player.playing && v.trailer.player.shown, 8000)
            },
            () => {
                const v = viewer.stage, tv = v.trailer, pl = tv ? tv.player : null
                smoke.check("trailer: it plays in the viewer, the page's own trailer paused under it",
                            pl !== null && pl.playing && pl.shown && detail.covered && !detail.heroVideo.wanted)
                smoke.check("trailer: the test hears nothing (forced mute, " + (pl ? pl.silent : "-") + ")",
                            viewer.forceMute && pl !== null && pl.silent && pl.forceMute)
                smoke.check("trailer: shown plainly, its corners Theme.viewerVideoCorner (" + v.slotOf(0).frame.radius + ")",
                            Math.abs(v.slotOf(0).frame.radius - Theme.viewerVideoCorner) < 0.01)
                smoke.check("trailer: its controls show, each named",
                            tv.controls.visible && tv.playButton.Accessible.name !== "" && tv.muteButton.Accessible.name !== ""
                            && tv.seekBar.Accessible.role === Accessible.Slider)
                smoke.check("trailer: one follower, the viewer's (" + backend.moviesFollowed() + ")",
                            backend.moviesFollowed() <= 1)
                // The fake daemon's growing stream (Lantern Tide m1): a live stream to the player,
                // which knows no length; the daemon's length shows from the first frame.
                s.sawGrowing = tv.growing
                s.lengthSeen = tv.duration
                smoke.check("trailer: while it downloads, its length is the daemon's from the first frame ("
                            + Math.round(tv.duration) + " ms, the player says " + Math.round(pl.duration)
                            + ", " + tv.timeText + ")",
                            tv.growing && tv.duration > 0 && tv.duration === tv.follower.lengthMs
                            && tv.timeText.indexOf(" / ") > 0 && tv.timeText.indexOf(" / 0:00") < 0)
                backend.smokeKey(Qt.Key_Space, 0)
                return waitUntil(() => !pl.playing, 2000)
            },
            () => {
                const tv = viewer.stage.trailer, pl = tv.player
                smoke.check("trailer: Space pauses it", !pl.playing && tv.userPaused)
                backend.smokeKey(Qt.Key_Space, 0)
                return waitUntil(() => pl.playing, 2000)
            },
            // The download completes: the player moves over to the whole file where it was,
            // still playing, and it can be seeked.
            () => {
                const tv = viewer.stage.trailer
                return waitUntil(() => tv.useWhole && tv.player && !tv.player.holding && tv.player.seekable
                                 && tv.player.playing, 12000)
            },
            () => {
                const tv = viewer.stage.trailer, pl = tv.player
                smoke.check("trailer: once downloaded, the player moves over to the whole file where it was ("
                            + Math.round(pl.carriedFrom) + " to " + Math.round(pl.position) + " of "
                            + Math.round(pl.duration) + " ms, " + tv.timeText + ")",
                            // A seek lands on the key frame before the place (the fake's pieces are 1 s).
                            s.sawGrowing && tv.useWhole && pl.carriedFrom > 0 && pl.position >= pl.carriedFrom - 1100
                            && pl.playing && pl.shown && pl.error === "")
                smoke.check("trailer: the whole file can be seeked and its length agrees with the daemon's ("
                            + Math.round(pl.duration) + " against " + Math.round(s.lengthSeen) + " ms)",
                            pl.seekable && tv.seekBar.usable && Math.abs(pl.duration - s.lengthSeen) < 1000)
                // The chrome over a playing trailer: the pointer rests on the video.
                const b = viewer.stage.fitOf(viewer.stage.index)
                const p = viewer.stage.mapToItem(null, b.x + b.width * 0.5, b.y + b.height * 0.4)
                backend.smokePointer(0, p.x, p.y)
                return waitUntil(() => viewer.stage.chromeHidden && viewer.stage.chromeValue < 0.01, Theme.viewerChromeIdle + 3000)
            },
            () => {
                const v = viewer.stage, tv = v.trailer
                backend.log("viewer chrome: stage " + v.width + "x" + v.height + ", viewer " + viewer.width + "x" + viewer.height
                              + ", open " + viewer.open + ", pointer " + v.lastPointer + ", index " + v.index)
                smoke.check("viewer chrome: a playing trailer under a resting pointer hides its controls, the top row, "
                            + "the arrows, the strip and the window's buttons, and the pointer ("
                            + v.chrome.opacity.toFixed(2) + ", " + shell.windowControls.opacity.toFixed(2) + ")",
                            v.chromeHidden && !v.chrome.visible && !tv.controls.visible && shell.windowControls.opacity < 0.01
                            && v.pointerOnVideo)
                smoke.check("viewer chrome: a trailer takes nearly the whole window ("
                            + Math.round(v.slotOf(v.index).box.width) + " of " + Math.round(v.width) + " wide, "
                            + Math.round(v.slotOf(v.index).box.height) + " of " + Math.round(v.height) + " high)",
                            Math.abs(v.slotOf(v.index).box.width - (v.width - 2 * Theme.viewerVideoMargin)) <= 1
                            || Math.abs(v.slotOf(v.index).box.height - (v.height - 2 * Theme.viewerVideoMargin)) <= 1)
                // Any move brings it back at once.
                const b = v.fitOf(v.index)
                const p = v.mapToItem(null, b.x + b.width * 0.5 + 30, b.y + b.height * 0.4)
                backend.smokePointer(0, p.x, p.y)
                return waitUntil(() => !v.chromeHidden && v.chromeValue > 0.99 && shell.windowControls.opacity > 0.99, 2000)
            },
            () => {
                const v = viewer.stage
                smoke.check("viewer chrome: a move of the pointer brings it back", !v.chromeHidden && v.chrome.visible
                            && v.trailer.controls.visible)
                // Paused, it stays.
                backend.smokeKey(Qt.Key_Space, 0)
            },
            Theme.viewerChromeIdle + 800,
            () => {
                const v = viewer.stage
                smoke.check("viewer chrome: paused, it stays", !v.trailer.playing && !v.chromeHidden && v.chrome.visible)
                backend.smokeKey(Qt.Key_Space, 0)
                // The keyboard in the chrome keeps it.
                Theme.keyboard = true
                v.closeButton.forceActiveFocus(Qt.TabFocusReason)
            },
            Theme.viewerChromeIdle + 800,
            () => {
                const v = viewer.stage
                smoke.check("viewer chrome: the keyboard in it keeps it", v.trailer.playing && v.closeButton.activeFocus
                            && !v.chromeHidden)
                v.forceActiveFocus(Qt.OtherFocusReason)
                Theme.keyboard = false
                // The window's close button (its row has no size while hidden: the offscreen
                // smoke test has the system frame).
                const wc = shell.windowControls.closeButton
                const wcMid = wc.mapToItem(null, 0, wc.height / 2).y
                const wcRight = shell.width - wc.mapToItem(null, wc.width, 0).x
                const vc = v.closeButton.mapToItem(null, 0, 0)
                smoke.check("viewer: its top row is the window buttons' family, on their line ("
                            + Math.round(vc.y + v.closeButton.height / 2) + " against " + Math.round(wcMid) + ", "
                            + Math.round(vc.x) + " from the left against " + Math.round(wcRight) + " from the right)",
                            v.closeButton.height === wc.height && v.allButton.height === wc.height
                            && Math.abs(vc.y + v.closeButton.height / 2 - wcMid) < 0.5 && Math.abs(vc.x - wcRight) < 0.5)
                return waitUntil(() => v.trailer.playing, 2000)
            },
            // The quality (protocol 1.10): the button says the file's, a pick of 1080p is fetched
            // while the trailer plays on and then played from where it was.
            () => {
                viewer.stage.wake()
                const tv = viewer.stage.trailer, b = tv.qualityButton
                smoke.check("quality: the button says the file's quality, named (" + b.label + ")",
                            backend.canTrailerQuality && b.visible && b.label === "720p" && b.activeFocusOnTab
                            && b.Accessible.name === qsTrId("game.trailer.quality").arg("720p"))
                // From its start: the fake's other qualities are clips of 4 s.
                tv.player.seek(0)
                Theme.keyboard = true
                b.forceActiveFocus(Qt.TabFocusReason)
                backend.smokeKey(Qt.Key_Return, 0)
                return waitUntil(() => tv.qualityMenu.open && tv.qualityMenu.rowAt(0) !== null, 2000)
            },
            300,
            () => {
                const tv = viewer.stage.trailer, menu = tv.qualityMenu
                smoke.check("quality: Enter opens its menu, 1080p, 720p and 480p, the file's checked, the keyboard in it",
                            menu.open && menu.items.length === 3 && menu.items[1].checked === true && menu.items[0].checked === false
                            && menu.rowAt(0).Accessible.name === "1080p" && menu.rowAt(1).Accessible.checked && hasFocus(menu))
                s.positionWas = tv.player.position
                s.playerWas = tv.player
                backend.log("quality: picked at " + Math.round(s.positionWas) + " ms")
                backend.smokeKey(Qt.Key_Home, 0)
                backend.smokeKey(Qt.Key_Return, 0)
                smoke.check("quality: a pick of 1080p is fetched while the trailer plays on, the button says so",
                            !menu.open && viewer.trailerQuality === "1080" && tv.switching && tv.player === s.playerWas
                            && tv.player.playing && tv.qualityButton.Accessible.description
                               === qsTrId("game.trailer.quality_getting").arg("1080p"))
                return waitUntil(() => !tv.switching && tv.shownQuality === "1080" && tv.player && tv.player.playing
                                 && !tv.player.holding, 10000)
            },
            () => {
                const tv = viewer.stage.trailer, pl = tv.player
                smoke.check("quality: once whole, the player moves over to it where it was (" + Math.round(pl.carriedFrom)
                            + " ms from " + Math.round(s.positionWas) + "), the button says 1080p",
                            tv.switchedUrl !== "" && pl.source.toString() === tv.switchedUrl && pl === s.playerWas
                            && pl.carriedFrom > 0 && pl.carriedFrom >= s.positionWas - 100 && tv.qualityButton.label === "1080p"
                            && pl.error === "")
                Theme.keyboard = false
                // Later openings start from the setting again.
                viewer.trailerQuality = ""
                viewer.stage.forceActiveFocus(Qt.OtherFocusReason)
                return waitUntil(() => viewer.stage.trailer.player.playing, 2000)
            },
            () => {
                const v = viewer.stage
                smoke.check("trailer: Space plays it again", v.trailer.player.playing)
                s.mediaAsks = v.drags
                // Dragged to the left with the left button, past the share that goes on.
                const y = v.height / 2, x0 = v.width * 0.7
                const at = x => v.mapToItem(null, x, y)
                backend.smokePointer(0, at(x0).x, at(x0).y)
                backend.smokePointer(1, at(x0).x, at(x0).y)
                for (let k = 1; k <= 8; ++k)
                    backend.smokePointer(3, at(x0 - k * v.width * 0.05).x, at(x0).y)
                s.dragFollowed = v.dragging && v.dragX < -v.width * 0.3
                backend.smokePointer(2, at(x0 - v.width * 0.4).x, at(x0).y)
                return waitUntil(() => v.index === 1 && !v.dragging, 2000)
            },
            () => {
                const v = viewer.stage
                smoke.check("viewer: a drag to the left follows the pointer and goes on to the next item ("
                            + v.index + ")", s.dragFollowed && v.index === 1 && v.drags === s.mediaAsks + 1)
                return waitUntil(() => v.trailer !== null && v.trailer.problem !== "" && v.slotOf(0) !== null
                                 && (v.slotOf(0).trailerItem === null || v.slotOf(0).trailerItem.player === null), 4000)
            },
            () => {
                const v = viewer.stage, tv = v.trailer
                const old = v.slotOf(0)
                smoke.check("trailer: leaving it lets its player go (one video at a time)",
                            old === null || old.trailerItem === null || old.trailerItem.player === null)
                smoke.check("trailer: one that could not be had says so in words, with Try again (" + tv.problem + ")",
                            tv.problem === qsTrId("game.trailer.failed") && tv.errorItem.visible && tv.canRetry
                            && tv.player === null && backend.moviesFollowed() === 0)
                viewer.downloadsOn = false
                smoke.check("trailer: with trailer downloads off it says they are off in Settings",
                            tv.problem === qsTrId("game.trailer.downloads_off") && !tv.canRetry)
                viewer.downloadsOn = true
                // A short slow drag springs back.
                const y = v.height / 2, x0 = v.width * 0.5
                const at = x => v.mapToItem(null, x, y)
                backend.smokePointer(0, at(x0).x, at(x0).y)
                backend.smokePointer(1, at(x0).x, at(x0).y)
                backend.smokePointer(3, at(x0 - 20).x, at(x0).y)
                backend.smokePointer(3, at(x0 - 40).x, at(x0).y)
            },
            300,
            () => {
                const v = viewer.stage
                const at = x => v.mapToItem(null, x, v.height / 2)
                backend.smokePointer(2, at(v.width * 0.5 - 40).x, at(0).y)
                return waitUntil(() => !v.dragging && Math.abs(v.shownPos - v.index) < 0.002, 3000)
            },
            () => {
                const v = viewer.stage
                smoke.check("viewer: a short slow drag springs back (" + v.index + ")", v.index === 1)
                viewer.close()
                return waitUntil(viewerGone, 4000)
            },
            () => {
                smoke.check("trailer: a closed viewer follows no trailer (" + backend.moviesFollowed() + ")",
                            backend.moviesFollowed() === 0)
                // The trailer's muted preview under a resting pointer, while trailers play by themselves.
                s.trailersWere = Theme.trailersOn
                Theme.trailersOn = true
                const m = media(), t = m.tileAt(0)
                bringIntoView(m)
                const p = t.mapToItem(null, t.width * 0.6, t.height * 0.6)
                backend.smokePointer(0, p.x, p.y)
                return waitUntil(() => t.preview.playing, 8000)
            },
            () => {
                const t = media().tileAt(0)
                smoke.check("media: a trailer's tile under a resting pointer plays its preview, silent",
                            t.previewing && t.preview.playing && t.preview.silent && !viewer.open)
                backend.smokePointer(0, 2, 2)
                return waitUntil(() => !t.preview.loaded, 4000)
            },
            () => {
                const t = media().tileAt(0)
                smoke.check("media: the pointer gone, the preview stops and its player goes (" + backend.moviesFollowed() + ")",
                            !t.previewing && !t.preview.loaded && backend.moviesFollowed() === 0)
                // Trailers off: no preview, the still stays.
                Theme.trailersOn = false
                const p = t.mapToItem(null, t.width * 0.6, t.height * 0.6)
                backend.smokePointer(0, p.x, p.y)
            },
            1200,
            () => {
                const t = media().tileAt(0)
                smoke.check("media: with trailers off, no preview under the pointer",
                            t.hovered && !t.previewing && !t.preview.loaded && backend.moviesFollowed() === 0)
                backend.smokePointer(0, 2, 2)
                Theme.trailersOn = s.trailersWere
            },
            // Ten openings of the playing trailer: memory stays where it was, and a closed
            // viewer keeps no player.
            () => {
                s.cycles = 0
                Theme.trailersOn = false
                trailerCycle()
                return "wait"
            },
            () => {
                gc()
                const after = backend.smokeMemoryMb()
                smoke.check("memory: ten openings of a playing trailer, " + s.memBefore.toFixed(1) + " to "
                            + after.toFixed(1) + " MB, no follower left (" + backend.moviesFollowed() + ")",
                            after - s.memBefore < 16 && backend.moviesFollowed() === 0)
                // One opening to warm up (the stage's first making), then the trailer's player is gone.
                backend.smokePointer(0, 2, 2)
                content("about").openViewer(2)
            },
            600,
            () => {
                viewer.close()
                return waitUntil(viewerGone, 4000)
            },
            1500,
            () => {
                s.cycles = 0
                viewerCycler.start()
                return "wait"
            },
            () => waitUntil(viewerGone, 4000),
            () => {
                gc()
                const after = backend.smokeMemoryMb()
                smoke.check("memory: twenty openings of the viewer, trailers among them, " + s.memBefore.toFixed(1) + " to "
                            + after.toFixed(1) + " MB", after - s.memBefore < 12)
                Theme.trailersOn = s.trailersWere
                content("about").openViewer(2)
                return waitUntil(() => viewerOpen() && viewer.stage.slotOf(2).fullShown, 4000)
            },
            1000,
            () => { s.frames = 0 },
            1500,
            () => {
                smoke.check("idle: the open viewer renders nothing while it rests (" + s.frames + " frames in 1.5 s)",
                            s.frames <= 3)
                viewer.close()
                return waitUntil(viewerGone, 4000)
            }
        ]
    }
    property bool dragFollowed: false
    property real positionWas: 0
    property var playerWas: null
    // One opening of the playing trailer: open on it, wait until it plays, close, wait until
    // the viewer is gone; memory is read after the first and the tenth.
    function trailerCycle() {
        content("about").openViewer(0)
        cyclePoll.phase = "playing"
        cyclePoll.deadline = Date.now() + 8000
        cyclePoll.start()
    }
    Timer {
        id: cyclePoll
        property string phase: ""
        property real deadline: 0
        interval: 50
        repeat: true
        onTriggered: {
            const v = s.viewer
            if (phase === "playing") {
                const tv = v.stage ? v.stage.trailer : null
                const playing = tv !== null && tv.player !== null && tv.player.playing
                if (playing || Date.now() > deadline) {
                    if (!playing)
                        s.backend.log("tabs: a trailer did not play in time")
                    v.close()
                    phase = "gone"
                    deadline = Date.now() + 4000
                }
                return
            }
            if (v.loader.active && Date.now() < deadline)
                return
            stop()
            s.cycles += 1
            if (s.cycles === 1) {
                gc()
                s.memBefore = s.backend.smokeMemoryMb()
            }
            if (s.cycles >= 10)
                Qt.callLater(s.next)
            else
                s.trailerCycle()
        }
    }
    // Forty openings and closings of the viewer, one every few frames, on each of the eight
    // items, trailers too: memory is read after the first twenty (by then what the page let go
    // of under the viewer, its trailer's player, is gone) and after the last twenty.
    Timer {
        id: viewerCycler
        interval: 160
        repeat: true
        onTriggered: {
            if (s.viewer.open) {
                s.viewer.close()
                s.cycles += 1
                if (s.cycles === 20) {
                    gc()
                    s.memBefore = s.backend.smokeMemoryMb()
                }
                if (s.cycles >= 40) {
                    stop()
                    Qt.callLater(s.next)
                }
            } else {
                s.content("about").openViewer(s.cycles % 8)
            }
        }
    }

    function hostileSteps() {
        return [
            () => {
                detail.tab = "history"
                return open("local-hostile-markup")
            },
            () => settle("history"),
            () => {
                const h = content("history")
                smoke.check("hostile history: odd sessions are listed (" + h.count + ")",
                            h.phase === "ready" && h.count === 6 && h.byDay.length > 0)
                smoke.check("hostile history: the text stays inside the tabs", textsBehave(h).length === 0)
                const now = Date.now()
                smoke.check("hostile calendar: no day after today, the future and the old sessions not counted ("
                            + h.periodStats.count + ")",
                            h.cal.days.every(d => d.t <= now) && h.shownPeriod === "quarter" && h.periodStats.count === 2)
                const listed = h.byDay.reduce((all, d) => all.concat(d.items), [])
                smoke.check("hostile history: a start in the future is left out of the list too ("
                            + h.valid.length + " of " + h.sessions.length + ")",
                            h.valid.length === h.sessions.length - 1
                            && listed.every(x => new Date(x.started_at).getTime() <= now))
                tabs.go(0)
                return settle("about")
            },
            () => {
                const a = content("about")
                smoke.check("hostile about: markup stays plain text", a.phase === "ready"
                            && a.descriptionItem.text.indexOf("<b>") >= 0
                            && a.descriptionItem.textFormat === Text.PlainText)
                a.expanded = true
            },
            100,
            () => {
                const a = content("about")
                const bad = textsBehave(a)
                smoke.check("hostile about: long words and bidi text stay inside the page" + (bad.length ? " (" + bad[0] + ")" : ""),
                            bad.length === 0 && tabs.width <= detail.width
                            && detail.scroller.contentWidth === detail.scroller.width)
                smoke.shot("-tabs-hostile")
                const m = a.mediaItem
                smoke.check("hostile media: ten trailers and thirty screenshots, five laid out (" + m.count + ")",
                            m.count === 40 && m.movieCount === 10 && m.laidOut === 5 && m.allPill !== null)
                m.unfold()
                return waitUntil(() => tilesShown(m) === 40 && !m.growing, 8000)
            },
            () => {
                const a = content("about"), m = a.mediaItem
                let inside = true
                for (let i = 0; i < m.count; ++i) {
                    const t = m.tileAt(i)
                    if (t.mapToItem(tabs, t.width, 0).x > tabs.width + 0.5 || t.x < -0.5)
                        inside = false
                }
                const bad = textsBehave(a)
                smoke.check("hostile media: forty tiles unfold inside the tabs" + (bad.length ? " (" + bad[0] + ")" : ""),
                            tilesShown(m) === 40 && inside && bad.length === 0 && m.foldButton.visible
                            && m.height >= m.foldButton.y + m.foldButton.height - 0.5)
                a.openViewer(0)
                return waitUntil(() => viewerOpen() && viewer.stage.trailer !== null && viewer.stage.trailer.problem !== "", 6000)
            },
            () => {
                const tv = viewer.stage.trailer
                smoke.check("hostile trailer: a location the window must not play is no trailer, said in words ("
                            + tv.problem + ")", tv.player === null && tv.problem === qsTrId("game.trailer.failed"))
                viewer.close()
                return waitUntil(viewerGone, 4000)
            },
            () => {
                content("about").openViewer(39)
                return waitUntil(viewerOpen, 4000)
            },
            () => {
                const v = viewer.stage
                const strip = v.strip
                const last = strip.itemAt(39)
                smoke.check("hostile viewer: the last of forty, its small picture in the strip's view ("
                            + v.counter.text + ")",
                            v.index === 39 && v.counter.text === qsTrId("game.viewer.counter").arg(40).arg(40)
                            && strip.overflows && last.x >= 0 && last.x + last.width <= strip.width + 0.5)
                v.showGrid()
                return waitUntil(() => v.gridValue > 0.99 && v.gridTileAt(39) !== null, 4000)
            },
            () => {
                const v = viewer.stage
                smoke.check("hostile viewer: the grid holds all forty, the last in view",
                            v.mode === "grid" && v.gridTileAt(39) !== null && v.gridSet.focusIndex === 39
                            && v.gridView.contentY > 0)
                viewer.close()
                return waitUntil(viewerGone, 4000)
            },
            () => {
                content("about").mediaItem.fold()
                return close()
            },
            () => s.walked()
        ]
    }

    // Holds the walk until `condition` holds (checked every 50 ms), at most `ms`.
    function waitUntil(condition, ms) {
        poll.condition = condition
        poll.deadline = Date.now() + ms
        poll.start()
        return "wait"
    }
    // With ASOBIA_TABS_TRACE=1: how long the GUI thread was away, when it is more than 250 ms
    // (the window's own log says when each tab asked and was answered, src/backend.rs).
    Timer {
        id: watch
        property real last: 0
        interval: 20
        repeat: true
        onRunningChanged: last = 0
        onTriggered: {
            const now = Date.now()
            if (last > 0 && now - last > 250)
                s.backend.log("tabs: the window did not run for " + (now - last) + " ms")
            last = now
        }
    }
    Timer {
        id: poll
        property var condition: null
        property real deadline: 0
        interval: 50
        repeat: true
        onTriggered: {
            const met = condition()
            if (met || Date.now() > deadline) {
                if (!met)
                    s.backend.log("tabs: a wait ran out")
                stop()
                s.next()
            }
        }
    }

    function next() {
        while (steps.length > 0) {
            const step = steps.shift()
            if (typeof step === "number") {
                pause.interval = step
                pause.restart()
                return
            }
            // A step that throws (a check's data missing after a failed wait) ends the walk as
            // a failure, so the run goes on and reports instead of waiting for its guard.
            let result
            try {
                result = step()
            } catch (e) {
                smoke.check("tabs: the walk ran to its end (" + e + ")", false)
                steps = []
                rounds = 1
                s.walked()
                return
            }
            if (result === "wait")
                return
        }
    }
    Timer {
        id: pause
        onTriggered: s.next()
    }
}
