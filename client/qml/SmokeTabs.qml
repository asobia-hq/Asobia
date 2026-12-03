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
// The hostile library checks that the markup game's odd sessions and text stay plain text and
// inside the page's width.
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
                smoke.check("tabs: the row is under the hero, beside the ledger, with three tabs",
                            tabs.visible && tabs.tabAt(0) !== null && tabs.tabAt(2) !== null
                            && detail.tabsLoader.y >= detail.heroItem.height * 0.9
                            && detail.tabsLoader.x + detail.tabsLoader.width < detail.ledgerItem.x)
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
                s.asksBefore = detail.tabAsks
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
                smoke.check("calendar: Enter scrolled the list to that day", headingShown(h, s.pickKey))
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
                return close()
            },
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
                shell.width = shell.width - 120
            },
            200,
            () => { shell.width = shell.width + 120 },
            400,
            () => {
                smoke.check("tabs: a closed page asks nothing on resize",
                            detail.tabAsks === s.asksBefore && detail.tabsLoader.item === null)
                s.walked()
            }
        ]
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
