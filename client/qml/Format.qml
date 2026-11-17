pragma Singleton
import QtQuick

// Numbers and dates as people read them. Every word goes through qsTrId (translations in
// i18n/), plural forms through %n; numbers and dates follow the locale.
QtObject {
    // "1 game", "3 games" (the count next to the Library headline).
    function games(n) {
        //% "%n game(s)"
        return qsTrId("library.count", n)
    }

    // Seconds played as "45 min", "2.5 h", "61 h"; "" for never.
    function playtime(seconds) {
        if (!seconds || seconds <= 0)
            return ""
        const minutes = Math.round(seconds / 60)
        if (minutes < 60)
            //% "%1 min"
            return qsTrId("format.minutes").arg(minutes)
        const hours = seconds / 3600
        const text = hours < 10 ? Number(hours).toLocaleString(Qt.locale(), "f", 1)
                                : Number(Math.round(hours)).toLocaleString(Qt.locale(), "f", 0)
        //% "%1 h"
        return qsTrId("format.hours").arg(text)
    }

    // Unix seconds as "Today", "Yesterday", "3 days ago" or a date; "" for never.
    function lastPlayed(seconds) {
        if (!seconds || seconds <= 0)
            return ""
        const d = new Date(seconds * 1000)
        const now = new Date()
        const day = 24 * 3600 * 1000
        const start = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime()
        if (d.getTime() >= start)
            //% "Today"
            return qsTrId("format.today")
        if (d.getTime() >= start - day)
            //% "Yesterday"
            return qsTrId("format.yesterday")
        const days = Math.floor((start - d.getTime()) / day) + 1
        if (days < 7)
            //% "%n day(s) ago"
            return qsTrId("format.days_ago", days)
        return d.getFullYear() === now.getFullYear()
               ? d.toLocaleDateString(Qt.locale(), "d MMMM")
               : d.toLocaleDateString(Qt.locale(), "d MMMM yyyy")
    }

    // The protection state of a game's saves, in words (the state is never colour only).
    function protection(state) {
        switch (state) {
        //% "Saves protected"
        case "protected": return qsTrId("protection.protected")
        //% "Unsaved changes"
        case "stale": return qsTrId("protection.stale")
        //% "Partly protected"
        case "partial": return qsTrId("protection.partial")
        //% "Save location unknown"
        case "unknown_paths": return qsTrId("protection.unknown_paths")
        //% "No saves yet"
        case "no_saves": return qsTrId("protection.no_saves")
        //% "Needs confirmation"
        case "needs_confirm": return qsTrId("protection.needs_confirm")
        //% "Protection error"
        case "error": return qsTrId("protection.error")
        //% "Protection off"
        case "off": return qsTrId("protection.off")
        //% "Protection state unknown"
        default: return qsTrId("protection.unknown")
        }
    }

    // Where a game comes from.
    function provider(id) {
        if (id === "steam")
            return "Steam"
        //% "Added by hand"
        return qsTrId("provider.manual")
    }
}
