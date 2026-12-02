pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The game page's History tab: the sessions Asobia saw (protocol 1.7, `game.sessions`, asked
// through `backend.requestHistory`). On top, how many, how long in all and the longest one,
// and a strip of the last twelve weeks (one bar a week, as tall as the time played in it);
// then the sessions newest first, by day: when each started and ended, and how long it ran.
// A session that still runs says so. Thirty at a time, "Show earlier" for more.
//
// Asked when the tab is first shown for a game, and again when a session of it ends. No
// sessions: said calmly. A failure: said in words, with Try again. An answer for another game
// is not ours.
Item {
    id: history

    required property var backend
    property string gameId: ""
    // The daemon's play state of the game: a session that ends is asked about again.
    property string playState: "idle"
    // Each ask of the daemon (the smoke test counts them).
    signal asked()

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
    function clock(time) {
        return new Date(time).toLocaleTimeString(Qt.locale(), Locale.ShortFormat)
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
        const text = d.toLocaleDateString(Qt.locale(), d.getFullYear() === now.getFullYear() ? "dddd, d MMMM" : "dddd, d MMMM yyyy")
        return text.charAt(0).toLocaleUpperCase() + text.substring(1)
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
    // The listed sessions by the day they started on: [{ title, items }].
    readonly property var byDay: {
        const groups = []
        let key = ""
        for (const s of sessions.slice(0, shownCount)) {
            const d = new Date(s.started_at)
            const k = d.getFullYear() + "-" + d.getMonth() + "-" + d.getDate()
            if (k !== key) {
                groups.push({ title: dayTitle(d), items: [] })
                key = k
            }
            groups[groups.length - 1].items.push(s)
        }
        return groups
    }
    // The last twelve weeks' play, oldest first, in seconds; weeks start on the locale's day.
    readonly property var weeks: {
        const out = new Array(12).fill(0)
        const now = new Date()
        const first = Qt.locale().firstDayOfWeek
        const back = (now.getDay() - first + 7) % 7
        const thisWeek = new Date(now.getFullYear(), now.getMonth(), now.getDate() - back).getTime()
        const week = 7 * 24 * 3600 * 1000
        for (const s of sessions) {
            const t = new Date(s.started_at).getTime()
            if (isNaN(t) || t > now.getTime())
                continue
            const at = t >= thisWeek ? 11 : 11 - Math.ceil((thisWeek - t) / week)
            if (at >= 0)
                out[at] += s.played_s || 0
        }
        return out
    }
    readonly property real weekMax: Math.max(1, ...weeks)
    readonly property bool weeksShown: count > 1 && weeks.some(w => w > 0)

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

        // How many, how long in all, the longest.
        Flow {
            id: stats
            readonly property real cell: width >= 3 * 150 + 2 * spacing ? Math.floor((width - 2 * spacing) / 3) : width
            width: Math.min(parent.width, 760)
            spacing: 12
            Stat {
                width: stats.cell
                value: Number(history.count).toLocaleString(Qt.locale(), "f", 0)
                //% "session(s) through Asobia"
                label: qsTrId("game.history.sessions", history.count)
            }
            Stat {
                width: stats.cell
                value: history.duration(history.totalS)
                //% "played in all"
                label: qsTrId("game.history.total")
            }
            Stat {
                width: stats.cell
                value: history.duration(history.longestS)
                //% "the longest session"
                label: qsTrId("game.history.longest")
            }
        }

        // The last twelve weeks, a bar each.
        Column {
            id: strip
            width: Math.min(parent.width, 760)
            spacing: 10
            visible: history.weeksShown
            Accessible.role: Accessible.Graphic
            Accessible.name: stripTitle.text
            M3Text {
                id: stripTitle
                role: "labelMedium"
                color: Theme.contentSurfaceVariant
                //% "The last 12 weeks"
                text: qsTrId("game.history.weeks")
                Accessible.ignored: true
            }
            Row {
                id: bars
                readonly property real barH: 48
                readonly property real gap: 6
                width: parent.width
                height: barH
                spacing: gap
                Repeater {
                    model: history.weeks
                    delegate: Item {
                        id: bar
                        required property real modelData
                        required property int index
                        width: (bars.width - 11 * bars.gap) / 12
                        height: bars.barH
                        // A week without play is a short quiet mark, so the strip keeps its rhythm.
                        Rectangle {
                            anchors.bottom: parent.bottom
                            width: parent.width
                            height: bar.modelData > 0 ? Math.max(6, bars.barH * bar.modelData / history.weekMax) : 3
                            radius: Math.min(Theme.cornerExtraSmall, height / 2)
                            color: bar.modelData > 0 ? (bar.index === 11 ? Theme.tertiary : Theme.primary) : Theme.outlineVariant
                        }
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
                    width: parent.width
                    spacing: 8
                    M3Text {
                        width: parent.width
                        role: "titleSmall"
                        color: Theme.contentSurfaceVariant
                        text: dayGroup.modelData.title
                        elide: Text.ElideRight
                        Accessible.role: Accessible.Heading
                        Accessible.name: text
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

    // A number with what it counts, on a soft tile.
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
                wrapMode: Text.Wrap
                maximumLineCount: 2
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
