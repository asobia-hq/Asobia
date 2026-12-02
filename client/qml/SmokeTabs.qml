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
// sessions and lists the newest 30 by day; Saves lists the copies, and Put back asks first
// (Esc closes the question, nothing is restored); an answer for another game is ignored;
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
                            && h.daysRepeater.count === h.byDay.length && h.weeksShown)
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
                            h.count === 1 && h.byDay.length === 1 && h.longestS === 9 * 3600 && !h.weeksShown)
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
