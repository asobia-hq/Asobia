pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The game page's History tab: the sessions Asobia saw (protocol 1.7, `game.sessions`, asked
// through `backend.requestHistory`). On top, one calm line that only launches through Asobia
// count, then how many, how long in all and the longest one within the chosen period, and a
// calendar of that period (a column a week, a cell a day, as deep in colour as the time played
// that day), with the period's choice on its right (under it when narrow). Pointing at a day
// says what was played; a click on a played day, or Enter on it, scrolls the list below to that
// day and lights its heading. Then the sessions newest first, by day: when each started and
// ended, and how long it ran. A session that still runs says so. Thirty at a time, "Show
// earlier" for more.
//
// Asked when the tab is first shown for a game, and again when a session of it ends. No
// sessions: said calmly. A failure: said in words, with Try again. An answer for another game
// is not ours.
//
// Keyboard: the calendar is one tab stop; the arrows move between days (Left and Right a week,
// Up and Down a day; Home, End), Enter or Space acts as a click; the period chips follow it.
Item {
    id: history

    required property var backend
    property string gameId: ""
    // The daemon's play state of the game: a session that ends is asked about again.
    property string playState: "idle"
    // The calendar's period as the page remembers it for the window's session ("" until one
    // is chosen: then the shortest one that holds the newest session).
    property string period: ""
    // Each ask of the daemon (the smoke test counts them).
    signal asked()
    // A chip chose a period (the page remembers it).
    signal periodChosen(string key)
    // An item of this tab to scroll into view (the page's scroller does it, Game.qml).
    signal reveal(Item item)

    // "loading", "ready", "empty" or "error" (errorKind says why).
    property string phase: "loading"
    property string errorKind: ""
    property var sessions: []
    property int count: 0
    property real totalS: 0
    property real longestS: 0
    // How many sessions are listed (more on "Show earlier").
    property int shownCount: pageSize
    readonly property int pageSize: 30
    readonly property alias daysRepeater: days
    readonly property alias calendarItem: calendar
    readonly property alias chipRepeater: chipRepeater
    readonly property alias tipItem: tip
    // The day lit in the list after a pick on the calendar (its key, "" for none).
    property string litKey: ""

    implicitHeight: phase === "ready" ? content.height : (phase === "loading" ? loading.height : note.height)

    property string askedFor: ""
    // Asks only once made in full. The tab is made a little per frame (the page's Loader is
    // asynchronous), and the game can arrive while it is still being made: an ask then could
    // be answered before the Connections below listen, and the answer would be lost, the tab
    // loading for good (the smoke test's stall, 02.12.2026).
    property bool complete: false
    function ensure() {
        if (complete && gameId !== askedFor)
            request()
    }
    function request() {
        if (gameId === "")
            return
        // The same game asked again (a session just ended): what is shown stays until the
        // answer replaces it, no loading in between. Another game: nothing of the one before
        // stays while its answer is on its way.
        const again = gameId === askedFor && phase === "ready"
        askedFor = gameId
        if (!again) {
            phase = "loading"
            sessions = []
            count = 0
            totalS = 0
            longestS = 0
            shownCount = pageSize
            litKey = ""
        }
        asked()
        backend.requestHistory(gameId)
    }
    Component.onCompleted: {
        complete = true
        ensure()
    }
    onGameIdChanged: ensure()
    onPlayStateChanged: if (playState === "idle" && phase === "ready") request()

    Connections {
        target: history.backend
        function onHistoryReady(id, json) {
            if (id !== history.gameId)
                return
            let answer = null
            try {
                answer = JSON.parse(json)
            } catch (e) {
                answer = { error: "link.protocol" }
            }
            if (answer.error !== undefined) {
                history.errorKind = String(answer.error)
                history.phase = "error"
                return
            }
            history.sessions = Array.isArray(answer.sessions) ? answer.sessions : []
            history.count = Math.max(answer.count || 0, history.sessions.length)
            history.totalS = answer.total_s || 0
            history.longestS = answer.longest_s || 0
            history.phase = history.sessions.length > 0 ? "ready" : "empty"
        }
    }

    // ---- words

    function seconds(time) {
        const t = new Date(time).getTime()
        return isNaN(t) ? 0 : t / 1000
    }
    function duration(s) {
        //% "Under a minute"
        return s >= 60 ? Format.playtime(s) : qsTrId("game.history.under_minute")
    }
    // A short time for a tile or a day: "<1 min" for less than a minute, "0 min" for none.
    function shortTime(s) {
        return s >= 60 ? Format.playtime(s) : qsTrId("format.minutes").arg(s > 0 ? "<1" : "0")
    }
    function clock(time) {
        return new Date(time).toLocaleTimeString(Qt.locale(), Locale.ShortFormat)
    }
    function capital(text) {
        return text.charAt(0).toLocaleUpperCase() + text.substring(1)
    }
    // A day's key: the same for every moment of that day, here.
    function dayKey(d) {
        return d.getFullYear() + "-" + d.getMonth() + "-" + d.getDate()
    }
    // A day's heading: "Today", "Yesterday", else the weekday and the date.
    function dayTitle(d) {
        const now = new Date()
        const start = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime()
        const day = 24 * 3600 * 1000
        if (d.getTime() >= start && d.getTime() < start + day)
            return qsTrId("format.today")
        if (d.getTime() >= start - day && d.getTime() < start)
            return qsTrId("format.yesterday")
        return capital(d.toLocaleDateString(Qt.locale(), d.getFullYear() === now.getFullYear() ? "dddd, d MMMM" : "dddd, d MMMM yyyy"))
    }
    // One session's line: when it ran, or since when it runs.
    function span(s) {
        if (!s.ended_at)
            //% "Since %1"
            return qsTrId("game.history.since").arg(clock(s.started_at))
        // An end before the start (a clock set back): the start alone.
        if (seconds(s.ended_at) < seconds(s.started_at))
            return clock(s.started_at)
        //% "%1 to %2"
        return qsTrId("game.history.span").arg(clock(s.started_at)).arg(clock(s.ended_at))
    }
    // A calendar day in words (its tooltip, and its name for a screen reader):
    // "Fri, 27 November: 11 min, 4 launches", or that nothing was played.
    function dayText(day) {
        if (!day)
            return ""
        const d = new Date(day.t)
        const date = capital(d.toLocaleDateString(Qt.locale(), d.getFullYear() === new Date().getFullYear()
                                                  ? "ddd, d MMMM" : "ddd, d MMMM yyyy"))
        if (day.n === 0)
            //% "%1: no play"
            return qsTrId("game.history.day_none").arg(date)
        //% "%1: %2, %3"
        return qsTrId("game.history.day_played").arg(date).arg(shortTime(day.s))
            //% "%n launch(es)"
            .arg(qsTrId("game.history.day_launches", day.n))
    }

    // The listed sessions by the day they started on: [{ key, title, items }].
    readonly property var byDay: {
        const groups = []
        let key = ""
        for (const s of sessions.slice(0, shownCount)) {
            const d = new Date(s.started_at)
            const k = dayKey(d)
            if (k !== key) {
                groups.push({ key: k, title: dayTitle(d), items: [] })
                key = k
            }
            groups[groups.length - 1].items.push(s)
        }
        return groups
    }

    // ---- the calendar's numbers

    readonly property var periods: ["weeks", "half", "year"]
    readonly property var periodWeeks: ({ weeks: 12, half: 26, year: 53 })
    function periodTitle(key) {
        switch (key) {
        //% "12 weeks"
        case "weeks": return qsTrId("game.history.period_weeks")
        //% "6 months"
        case "half": return qsTrId("game.history.period_half")
        }
        //% "Year"
        return qsTrId("game.history.period_year")
    }
    // The first day of a calendar of `weeks` columns, the last of which holds today; weeks
    // start on the locale's day.
    function startOf(weeks) {
        const now = new Date()
        const back = (now.getDay() - Qt.locale().firstDayOfWeek + 7) % 7
        return new Date(now.getFullYear(), now.getMonth(), now.getDate() - back - 7 * (weeks - 1))
    }
    // Play by day, over every loaded session that started by now: { key: { s, n } }.
    readonly property var perDay: {
        const out = {}
        const now = Date.now()
        for (const s of sessions) {
            const d = new Date(s.started_at)
            const t = d.getTime()
            if (isNaN(t) || t > now)
                continue
            const k = dayKey(d)
            if (out[k] === undefined)
                out[k] = { s: 0, n: 0 }
            out[k].s += s.played_s || 0
            out[k].n += 1
        }
        return out
    }
    // The shortest period that holds the newest session (the year when none does).
    readonly property string autoPeriod: {
        const now = Date.now()
        let newest = -1
        for (const s of sessions) {
            const t = new Date(s.started_at).getTime()
            if (!isNaN(t) && t <= now && t > newest)
                newest = t
        }
        for (const p of ["weeks", "half"]) {
            if (newest >= startOf(periodWeeks[p]).getTime())
                return p
        }
        return "year"
    }
    readonly property string shownPeriod: periods.indexOf(period) >= 0 ? period : autoPeriod
    function choosePeriod(key) {
        if (key !== shownPeriod)
            periodChosen(key)
    }
    // The chosen period's days, oldest first, column by column: { days: [{ t, key, col, row,
    // s, n, level, today }], cols, months: [{ col, name, nextCol }], start }. A day's level (0
    // to 4) weighs its play against the longest day of the last year, so a day keeps its
    // colour whatever the period.
    readonly property var cal: {
        const cols = periodWeeks[shownPeriod]
        const start = startOf(cols)
        const now = new Date()
        const todayKey = dayKey(now)
        const yearStart = startOf(periodWeeks.year)
        let most = 0
        for (let i = 0; ; ++i) {
            const d = new Date(yearStart.getFullYear(), yearStart.getMonth(), yearStart.getDate() + i)
            if (d > now)
                break
            const p = perDay[dayKey(d)]
            if (p)
                most = Math.max(most, p.s)
        }
        const out = []
        const months = []
        for (let i = 0; ; ++i) {
            const d = new Date(start.getFullYear(), start.getMonth(), start.getDate() + i)
            if (d > now)
                break
            const key = dayKey(d)
            const p = perDay[key]
            const s = p ? p.s : 0
            const n = p ? p.n : 0
            const col = Math.floor(i / 7)
            const row = i % 7
            if (row === 0 && (col === 0 || d.getMonth() !== months[months.length - 1].month)) {
                if (months.length > 0)
                    months[months.length - 1].nextCol = col
                months.push({ col: col, month: d.getMonth(), nextCol: -1,
                              name: Qt.locale().standaloneMonthName(d.getMonth(), Locale.ShortFormat) })
            }
            const level = n === 0 ? 0 : Math.max(1, Math.min(4, Math.ceil(4 * s / Math.max(1, most))))
            out.push({ t: d.getTime(), key: key, col: col, row: row, s: s, n: n, level: level, today: key === todayKey })
        }
        return { days: out, cols: cols, months: months, start: start.getTime() }
    }
    // The tiles' numbers: the sessions that started within the period.
    readonly property var periodStats: {
        const from = cal.start
        const now = Date.now()
        let n = 0, total = 0, longest = 0
        for (const s of sessions) {
            const t = new Date(s.started_at).getTime()
            if (isNaN(t) || t < from || t > now)
                continue
            n += 1
            total += s.played_s || 0
            longest = Math.max(longest, s.played_s || 0)
        }
        return { count: n, total: total, longest: longest }
    }

    // ---- a picked day: shown in the list (more of it listed when needed), lit and scrolled to
    function showDay(key) {
        let last = -1
        for (let i = 0; i < sessions.length; ++i) {
            if (dayKey(new Date(sessions[i].started_at)) === key)
                last = i
        }
        if (last < 0)
            return
        while (shownCount <= last)
            shownCount += pageSize
        litKey = key
        litTimer.restart()
        Qt.callLater(revealDay, key)
    }
    function revealDay(key) {
        // The columns place what was just listed only when they next lay out: now, deepest
        // first, so the page knows where the day stands.
        layoutAll(content)
        for (let i = 0; i < days.count; ++i) {
            const group = days.itemAt(i)
            if (group && group.modelData.key === key) {
                reveal(group)
                return
            }
        }
    }
    function layoutAll(item) {
        for (let i = 0; i < item.children.length; i++)
            layoutAll(item.children[i])
        if (typeof item.forceLayout === "function")
            item.forceLayout()
    }
    // The heading of a listed day (null when it is not listed).
    function headingOf(key) {
        for (let i = 0; i < days.count; ++i) {
            const group = days.itemAt(i)
            if (group && group.modelData.key === key)
                return group.heading
        }
        return null
    }
    Timer {
        id: litTimer
        interval: Theme.historyLitHold
        onTriggered: history.litKey = ""
    }

    // ---- waiting: a small indicator, only once the wait is long enough to notice
    Row {
        id: loading
        visible: history.phase === "loading" && grace.passed
        spacing: 16
        height: 56
        LoadingIndicator {
            anchors.verticalCenter: parent.verticalCenter
            size: 40
            running: loading.visible
            label: loadingText.text
        }
        M3Text {
            id: loadingText
            anchors.verticalCenter: parent.verticalCenter
            role: "bodyLarge"
            color: Theme.contentSurfaceVariant
            //% "Looking through the sessions…"
            text: qsTrId("game.history.loading")
        }
        Timer {
            id: grace
            property bool passed: false
            interval: Theme.loadingGrace
            running: history.phase === "loading"
            onRunningChanged: if (running) passed = false
            onTriggered: passed = true
        }
    }

    // ---- no sessions, or they could not be had
    TabNote {
        id: note
        width: Math.min(history.width, 640)
        visible: history.phase === "empty" || history.phase === "error"
        icon: history.phase === "error" ? "info" : "history"
        shape: "sunny"
        title: history.phase === "error"
               //% "I couldn't read the history"
               ? qsTrId("game.history.error")
               //% "I haven't seen you play this yet"
               : qsTrId("game.history.empty")
        body: history.phase === "error"
              ? (history.errorKind === "link.unsupported"
                 //% "This Asobia service doesn't keep play history yet. Update Asobia."
                 ? qsTrId("game.history.unsupported")
                 : Format.errorKind(history.errorKind))
              //% "When you play it through Asobia, each session shows up here."
              : qsTrId("game.history.empty_body")
        action: history.phase === "error" && history.errorKind !== "link.unsupported" ? qsTrId("game.tab.retry") : ""
        actionIcon: "history"
        onActionTriggered: history.request()
    }

    // ---- the sessions
    Column {
        id: content
        width: history.width
        visible: history.phase === "ready"
        spacing: 28

        Column {
            width: Math.min(parent.width, 760)
            spacing: 12

            // What is counted, once, in the window's voice (the tiles' words stay short).
            M3Text {
                width: parent.width
                role: "bodyMedium"
                color: Theme.contentSurfaceVariant
                //% "I count only the games you start through me"
                text: qsTrId("game.history.note")
                wrapMode: Text.Wrap
            }

            // How many, how long in all, the longest: within the calendar's period.
            Flow {
                id: stats
                readonly property real cell: width >= 3 * 150 + 2 * spacing ? Math.floor((width - 2 * spacing) / 3) : width
                width: parent.width
                spacing: 12
                Stat {
                    width: stats.cell
                    value: Number(history.periodStats.count).toLocaleString(Qt.locale(), "f", 0)
                    //% "launch(es)"
                    label: qsTrId("game.history.launches", history.periodStats.count)
                }
                Stat {
                    width: stats.cell
                    value: history.shortTime(history.periodStats.total)
                    //% "in total"
                    label: qsTrId("game.history.total")
                }
                Stat {
                    width: stats.cell
                    value: history.shortTime(history.periodStats.longest)
                    //% "longest"
                    label: qsTrId("game.history.longest")
                }
            }
        }

        // The calendar, the period's chips on its right (under it when narrow).
        Item {
            id: calendarBlock
            width: Math.min(parent.width, 760)
            readonly property bool beside: width >= 600
            // Room for the widest chip with its check mark, so the calendar's width does not
            // follow the chips' spring.
            readonly property real chipsW: Math.max(probeWeeks.implicitWidth, probeHalf.implicitWidth, probeYear.implicitWidth) + 50
            height: beside ? Math.max(calendar.height, calendar.monthsH + chips.height)
                           : calendar.height + 16 + chips.height

            Item {
                opacity: 0
                Accessible.ignored: true
                M3Text { id: probeWeeks; role: "labelLarge"; text: history.periodTitle("weeks") }
                M3Text { id: probeHalf; role: "labelLarge"; text: history.periodTitle("half") }
                M3Text { id: probeYear; role: "labelLarge"; text: history.periodTitle("year") }
            }

            Item {
                id: calendar
                readonly property int cols: history.cal.cols
                readonly property var calDays: history.cal.days
                readonly property int lastIndex: calDays.length - 1
                readonly property real labelW: dayLabels.width + 8
                readonly property real pitch: Math.max(Theme.historyPitchMin,
                                                       Math.min(Theme.historyPitchMax, Math.floor((width - labelW) / cols)))
                readonly property real gap: pitch >= 14 ? 4 : (pitch >= 9 ? 3 : 2)
                readonly property real cell: pitch - gap
                readonly property real cellRadius: Math.min(Theme.cornerExtraSmall, cell / 3)
                readonly property real monthsH: 20
                // The day under the pointer, and the day the keyboard is on.
                readonly property int hoverIndex: hover.hovered ? indexAt(hover.point.position) : -1
                property int focusIndex: lastIndex
                property string focusKey: ""
                property point pressAt: Qt.point(0, 0)
                readonly property var focusDay: focusIndex >= 0 && focusIndex <= lastIndex ? calDays[focusIndex] : null

                width: calendarBlock.beside ? calendarBlock.width - calendarBlock.chipsW - 24 : calendarBlock.width
                height: monthsH + 7 * pitch - gap
                // Its tooltip stands over the chips.
                z: 1
                activeFocusOnTab: true
                Accessible.role: Accessible.Table
                //% "Days of play"
                Accessible.name: qsTrId("game.history.calendar") + ", " + history.periodTitle(history.shownPeriod)
                                 + (activeFocus && focusDay ? ": " + history.dayText(focusDay) : "")

                function indexAt(p) {
                    const col = Math.floor((p.x - labelW) / pitch)
                    const row = Math.floor((p.y - monthsH) / pitch)
                    if (col < 0 || col >= cols || row < 0 || row > 6)
                        return -1
                    const i = col * 7 + row
                    return i <= lastIndex ? i : -1
                }
                // The centre of day `i`, in the calendar's coordinates (the smoke test points there).
                function centreOf(i) {
                    const d = calDays[i]
                    return Qt.point(labelW + d.col * pitch + cell / 2, monthsH + d.row * pitch + cell / 2)
                }
                function act(i) {
                    if (i >= 0 && i <= lastIndex && calDays[i].n > 0)
                        history.showDay(calDays[i].key)
                }
                function moveTo(i) {
                    focusIndex = Math.max(0, Math.min(lastIndex, i))
                    focusKey = calDays[focusIndex].key
                }
                // Another period: the keyboard stays on its day when the new one shows it.
                onCalDaysChanged: {
                    // lastIndex may not follow yet: the new days' own length.
                    let at = calDays.length - 1
                    for (let i = 0; i < calDays.length; ++i) {
                        if (calDays[i].key === focusKey)
                            at = i
                    }
                    focusIndex = at
                }

                Keys.onPressed: event => {
                    let to = focusIndex
                    switch (event.key) {
                    case Qt.Key_Left: to -= 7; break
                    case Qt.Key_Right: to += 7; break
                    case Qt.Key_Up: to -= 1; break
                    case Qt.Key_Down: to += 1; break
                    case Qt.Key_Home: to = 0; break
                    case Qt.Key_End: to = lastIndex; break
                    case Qt.Key_Return:
                    case Qt.Key_Enter:
                    case Qt.Key_Space:
                        act(focusIndex)
                        event.accepted = true
                        return
                    default:
                        return
                    }
                    Theme.keyboard = true
                    // A week back from the first column stays put; a week on past today lands on today.
                    if (to >= 0)
                        moveTo(to)
                    event.accepted = true
                }

                // The months, over the column where each begins (one that would crowd the next
                // is left out).
                Repeater {
                    model: history.cal.months
                    delegate: M3Text {
                        required property var modelData
                        readonly property real end: modelData.nextCol >= 0 ? calendar.labelW + modelData.nextCol * calendar.pitch
                                                                           : calendar.width + (calendarBlock.beside ? 20 : 0)
                        x: calendar.labelW + modelData.col * calendar.pitch
                        role: "labelSmall"
                        color: Theme.contentSurfaceVariant
                        text: modelData.name
                        visible: x + implicitWidth + 4 <= end
                        Accessible.ignored: true
                    }
                }
                // The weekdays, on the left: every one when there is room, else every other.
                Column {
                    id: dayLabels
                    y: calendar.monthsH
                    Repeater {
                        model: 7
                        delegate: M3Text {
                            required property int index
                            height: calendar.pitch
                            verticalAlignment: Text.AlignVCenter
                            role: "labelSmall"
                            color: Theme.contentSurfaceVariant
                            text: Qt.locale().dayName((Qt.locale().firstDayOfWeek + index) % 7, Locale.ShortFormat)
                            opacity: calendar.pitch >= 16 || index % 2 === 1 ? 1 : 0
                            Accessible.ignored: true
                        }
                    }
                }
                // The days.
                Repeater {
                    id: cells
                    model: calendar.calDays
                    delegate: Rectangle {
                        required property var modelData
                        x: calendar.labelW + modelData.col * calendar.pitch
                        y: calendar.monthsH + modelData.row * calendar.pitch
                        width: calendar.cell
                        height: calendar.cell
                        radius: calendar.cellRadius
                        color: modelData.level === 0 ? Theme.surfaceContainerHighest
                                                     : Theme.over(Theme.surfaceContainerHighest, Theme.primary,
                                                                  Theme.historyLevels[modelData.level - 1])
                        // Today, outlined.
                        border.width: modelData.today ? Math.max(1, Math.round(calendar.cell / 8)) : 0
                        border.color: Theme.contentSurface
                    }
                }
                // The keyboard's day: the focus ring, and its name for a screen reader.
                Item {
                    id: focusCell
                    x: calendar.focusDay ? calendar.labelW + calendar.focusDay.col * calendar.pitch : 0
                    y: calendar.focusDay ? calendar.monthsH + calendar.focusDay.row * calendar.pitch : 0
                    width: calendar.cell
                    height: calendar.cell
                    Accessible.role: Accessible.Cell
                    Accessible.name: history.dayText(calendar.focusDay)
                    Accessible.focusable: true
                    Accessible.focused: calendar.activeFocus
                    FocusRing {
                        targetRadius: calendar.cellRadius
                        shown: calendar.activeFocus && Theme.keyboard
                    }
                }
                // The day under the pointer (else the keyboard's) says what was played.
                Item {
                    id: tipAnchor
                    readonly property int index: calendar.hoverIndex >= 0 ? calendar.hoverIndex
                                                                         : (calendar.activeFocus && Theme.keyboard ? calendar.focusIndex : -1)
                    readonly property var day: index >= 0 && index <= calendar.lastIndex ? calendar.calDays[index] : null
                    property string text: ""
                    onDayChanged: if (day) text = history.dayText(day)
                    x: day ? calendar.labelW + day.col * calendar.pitch : 0
                    y: day ? calendar.monthsH + day.row * calendar.pitch : 0
                    width: calendar.cell
                    height: calendar.cell
                    Tooltip {
                        id: tip
                        text: tipAnchor.text
                        shown: tipAnchor.day !== null
                        above: true
                        // Kept within the calendar's block.
                        x: Math.max(-tipAnchor.x, Math.min(calendarBlock.width - tipAnchor.x - width,
                                                           Math.round((tipAnchor.width - width) / 2)))
                    }
                }
                HoverHandler {
                    id: hover
                    cursorShape: calendar.hoverIndex >= 0 && calendar.calDays[calendar.hoverIndex].n > 0
                                 ? Qt.PointingHandCursor : Qt.ArrowCursor
                }
                TapHandler {
                    gesturePolicy: TapHandler.ReleaseWithinBounds
                    onPressedChanged: if (pressed) calendar.pressAt = point.position
                    onTapped: {
                        const i = calendar.indexAt(calendar.pressAt)
                        if (i < 0)
                            return
                        calendar.focusIndex = i
                        calendar.focusKey = calendar.calDays[i].key
                        calendar.act(i)
                    }
                }
            }

            // The period: a column of chips on the right, a row under the calendar when narrow.
            Grid {
                id: chips
                x: calendarBlock.beside ? calendarBlock.width - calendarBlock.chipsW : 0
                y: calendarBlock.beside ? calendar.monthsH : calendar.height + 16
                columns: calendarBlock.beside ? 1 : history.periods.length
                spacing: 8
                Repeater {
                    id: chipRepeater
                    model: history.periods
                    delegate: FilterChip {
                        required property string modelData
                        label: history.periodTitle(modelData)
                        selected: history.shownPeriod === modelData
                        Accessible.role: Accessible.RadioButton
                        onToggled: history.choosePeriod(modelData)
                    }
                }
            }
        }

        // The sessions by day, newest first.
        Column {
            width: Math.min(parent.width, 760)
            spacing: 20
            Repeater {
                id: days
                model: history.byDay
                delegate: Column {
                    id: dayGroup
                    required property var modelData
                    readonly property alias heading: heading
                    readonly property bool lit: history.litKey === modelData.key
                    width: parent.width
                    spacing: 8
                    Item {
                        id: heading
                        width: parent.width
                        height: headingText.height
                        Spring {
                            id: litUp
                            motion: "effectsDefault"
                            target: dayGroup.lit ? 1 : 0
                            onTargetChanged: if (Theme.reducedMotion) snap()
                        }
                        // Lit for a moment after a pick on the calendar.
                        Surface {
                            x: -12
                            y: -4
                            width: Math.min(headingText.contentWidth, heading.width) + 24
                            height: parent.height + 8
                            role: "secondaryContainer"
                            radius: Theme.cornerLarge
                            opacity: litUp.value
                            visible: opacity > 0.01
                        }
                        M3Text {
                            id: headingText
                            width: parent.width
                            role: "titleSmall"
                            color: Theme.over(Theme.contentSurfaceVariant, Theme.contentSecondaryContainer, litUp.value)
                            text: dayGroup.modelData.title
                            elide: Text.ElideRight
                            Accessible.role: Accessible.Heading
                            Accessible.name: text
                        }
                    }
                    Column {
                        width: parent.width
                        spacing: 2
                        Repeater {
                            model: dayGroup.modelData.items
                            delegate: SessionRow {
                                required property var modelData
                                required property int index
                                width: parent.width
                                running: !modelData.ended_at
                                spanLine: history.span(modelData)
                                //% "Playing now"
                                lengthLine: running ? qsTrId("game.history.running") : history.duration(modelData.played_s || 0)
                                first: index === 0
                                last: index === dayGroup.modelData.items.length - 1
                            }
                        }
                    }
                }
            }
        }

        Button {
            visible: history.shownCount < history.sessions.length
            variant: "tonal"
            icon: "expand_more"
            //% "Show earlier sessions"
            label: qsTrId("game.history.more")
            Accessible.name: label
            onClicked: history.shownCount += history.pageSize
        }
    }

    // A number with what it counts, on a soft tile: both on one line each.
    component Stat: Item {
        id: stat
        property string value: ""
        property string label: ""
        implicitHeight: statColumn.height + 32
        height: implicitHeight
        Accessible.role: Accessible.StaticText
        Accessible.name: value + " " + label
        Surface {
            anchors.fill: parent
            role: "surfaceContainerLow"
            radius: Theme.cornerLarge
        }
        Column {
            id: statColumn
            x: 20
            y: 16
            width: stat.width - 40
            spacing: 2
            M3Text {
                width: parent.width
                role: "headlineMedium"
                weight: Theme.weightEmptyTitle
                widthAxis: 108
                color: Theme.primary
                text: stat.value
                elide: Text.ElideRight
                Accessible.ignored: true
            }
            M3Text {
                width: parent.width
                role: "bodyMedium"
                color: Theme.contentSurfaceVariant
                text: stat.label
                elide: Text.ElideRight
                Accessible.ignored: true
            }
        }
    }

    // One session: when it ran on the left, how long on the right; one that still runs says
    // so. Rows of a day stand together, round at the group's ends (as the settings' rows).
    component SessionRow: Item {
        id: row
        property bool running: false
        property string spanLine: ""
        property string lengthLine: ""
        property bool first: true
        property bool last: true
        height: 52
        Accessible.role: Accessible.StaticText
        Accessible.name: spanText.text + ", " + lengthText.text

        Surface {
            anchors.fill: parent
            role: "surfaceContainerLow"
            topLeftRadius: row.first ? Theme.cornerLarge : Theme.cornerExtraSmall
            topRightRadius: row.first ? Theme.cornerLarge : Theme.cornerExtraSmall
            bottomLeftRadius: row.last ? Theme.cornerLarge : Theme.cornerExtraSmall
            bottomRightRadius: row.last ? Theme.cornerLarge : Theme.cornerExtraSmall
        }
        Icon {
            id: rowIcon
            x: 16
            anchors.verticalCenter: parent.verticalCenter
            name: row.running ? "stadia_controller" : "timer"
            filled: row.running
            size: Theme.iconSmall
            color: row.running ? Theme.primary : Theme.contentSurfaceVariant
        }
        M3Text {
            id: spanText
            anchors.left: rowIcon.right
            anchors.leftMargin: 14
            anchors.right: lengthText.left
            anchors.rightMargin: 16
            anchors.verticalCenter: parent.verticalCenter
            role: "bodyLarge"
            text: row.spanLine
            elide: Text.ElideRight
            Accessible.ignored: true
        }
        M3Text {
            id: lengthText
            anchors.right: parent.right
            anchors.rightMargin: 20
            anchors.verticalCenter: parent.verticalCenter
            role: row.running ? "labelLarge" : "bodyLarge"
            color: row.running ? Theme.primary : Theme.contentSurfaceVariant
            text: row.lengthLine
            Accessible.ignored: true
        }
    }
}
