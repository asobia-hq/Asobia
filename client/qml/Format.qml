pragma Singleton
import QtQuick

// Numbers and dates as people read them. Every word goes through qsTrId (translations in
// i18n/), plural forms through %n; numbers and dates follow the locale.
QtObject {
    id: format

    // The window's locale's name ("ru_RU"), for everything that names months and days or
    // groups digits: Qt.locale(Format.localeName), never Qt.locale() alone. Qt.locale() is no
    // binding's dependency, and a language switch (QQmlEngine::retranslate) evaluates again
    // only the bindings that translate words, so a calendar's month names stayed in the old
    // language (the author, 06.12.2026). Settings calls languageSwitched() after the switch,
    // and every binding that read the name follows. (A name, not the locale itself: a locale
    // kept in a `var` property read as undefined in the compiled window.)
    property string localeName: Qt.locale().name
    function languageSwitched() {
        localeName = Qt.locale().name
    }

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
        const text = hours < 10 ? Number(hours).toLocaleString(Qt.locale(format.localeName), "f", 1)
                                : Number(Math.round(hours)).toLocaleString(Qt.locale(format.localeName), "f", 0)
        //% "%1 h"
        return qsTrId("format.hours").arg(text)
    }

    // The Play button's word for what the daemon does with a game (protocol 1.4): Play, then
    // starting, playing and saving a copy, then Play again. Download for a game that is not
    // installed. "finishing" is the end of a launch that takes no copy of the saves (the
    // daemon said so, protocol 1.6): never "saving a copy" then.
    function playLabel(state, installed) {
        switch (state) {
        //% "Starting…"
        case "launching": return qsTrId("game.play_launching")
        //% "Playing"
        case "running": return qsTrId("game.play_running")
        //% "Saving a copy…"
        case "exiting": return qsTrId("game.play_exiting")
        //% "Finishing…"
        case "finishing": return qsTrId("game.play_finishing")
        }
        return installed
               //% "Play"
               ? qsTrId("game.play")
               //% "Download"
               : qsTrId("game.download")
    }
    // The icon that goes with playLabel.
    function playIcon(state, installed) {
        switch (state) {
        case "launching": return "timer"
        case "running": return "stadia_controller"
        case "exiting": return "cloud_sync"
        case "finishing": return "timer"
        }
        return installed ? "play_arrow" : "download"
    }

    // Why a game that is not installed has no Download (protocol 1.15), as the line under its
    // button says it; "" for none.
    function installBlockText(block) {
        switch (block) {
        //% "I can't download Epic games yet. I'm learning, it's coming soon."
        case "later": return qsTrId("game.install_later")
        //% "I can't find this game's folder. If it's on another drive, plug it in."
        case "folder_missing": return qsTrId("game.install_folder_missing")
        //% "This game didn't finish downloading. I can't finish it myself yet."
        case "unfinished": return qsTrId("game.install_unfinished")
        //% "I can't find Epic on this computer right now, so I can't start this game."
        case "store_missing": return qsTrId("game.install_store_missing")
        //% "Sign in to Epic in the settings, and I'll download this game."
        case "sign_in": return qsTrId("game.install_sign_in")
        //% "I downloaded this game, but I can't start it myself yet. That's coming soon."
        case "start_later": return qsTrId("game.install_start_later")
        case "": return ""
        }
        //% "I can't download this game from here yet."
        return qsTrId("game.install_other")
    }

    // ---- Asobia's own downloads (protocol 1.16, docs/spec/install.md, "The window"). A job is
    // the window's JSON row: { job, game, verb, state, stage, done, total, rate, eta, error }.

    // How far a job is, 0..1; -1 while the size is not known.
    function jobProgress(job) {
        if (!job || !(job.total > 0))
            return -1
        return Math.max(0, Math.min(1, job.done / job.total))
    }
    // "34%"
    function percent(fraction) {
        //% "%1%"
        return qsTrId("format.percent").arg(Math.floor(Math.max(0, Math.min(1, fraction)) * 100))
    }
    // Seconds left of a job as "about 24 min", "about 2.5 h"; under a minute "almost done".
    function timeAbout(seconds) {
        if (seconds < 0)
            return ""
        if (seconds < 60)
            //% "almost done"
            return qsTrId("install.almost_done")
        //% "about %1"
        return qsTrId("install.about").arg(playtime(seconds))
    }
    // A game that is not on the disk, with its size when the daemon knows it ("Not on disk ·
    // 45.2 GB"; `size` in bytes, 0 or less for not known).
    function notOnDisk(size) {
        if (size > 0)
            //% "Not on disk · %1"
            return qsTrId("card.not_on_disk_size").arg(bytes(size))
        //% "Not on disk"
        return qsTrId("card.not_on_disk")
    }
    // What a job does now, short (the card's line, the queue's pill): "Downloading · 34%",
    // "Waiting my turn", "Paused while you play".
    function jobState(job) {
        if (!job)
            return ""
        switch (job.state) {
        //% "Waiting my turn"
        case "queued": return qsTrId("install.waiting_turn")
        //% "Paused"
        case "paused": return qsTrId("install.state.paused")
        //% "Paused while you play"
        case "held": return qsTrId("install.state.held")
        case "failed": return failedState(job)
        case "running": break
        default: return ""
        }
        if (job.stage === "saves")
            //% "Copying the saves first"
            return qsTrId("install.state.saves")
        const p = jobProgress(job)
        const along = p >= 0 ? " · " + percent(p) : ""
        switch (job.verb) {
        //% "Updating"
        case "update": return qsTrId("install.state.updating") + along
        //% "Checking files"
        case "repair": return qsTrId("install.state.repairing") + along
        //% "Deleting from the disk"
        case "uninstall": return qsTrId("install.state.removing")
        }
        //% "Downloading"
        return qsTrId("install.state.downloading") + along
    }
    // The longer line of a running job: "1.2 GB of 3.4 GB · 18 MB/s · about 12 min", at the
    // very end "almost done"; with a size not known yet, the bytes so far ("312 MB · 18 MB/s"),
    // so it never reads as stuck. `withTime` false leaves the time out (the game page's first
    // seconds, while the estimate still jumps: Theme.etaSettle).
    function jobDetail(job, withTime) {
        if (!job || job.stage === "saves" || job.verb === "uninstall")
            return ""
        // Paused, waiting its turn, held while you play, or waiting for the player's fix: how
        // far it got ("12.9 GB of 38.1 GB"), nothing about speed.
        if (job.state !== "running") {
            const resting = job.state === "paused" || job.state === "queued" || job.state === "held" || jobWaitsForFix(job)
            return resting && job.total > 0 ? qsTrId("install.of").arg(bytes(job.done)).arg(bytes(job.total)) : ""
        }
        const parts = []
        if (job.total > 0)
            //% "%1 of %2"
            parts.push(qsTrId("install.of").arg(bytes(job.done)).arg(bytes(job.total)))
        else if (job.done > 0)
            parts.push(bytes(job.done))
        if (job.rate > 0)
            //% "%1/s"
            parts.push(qsTrId("format.per_second").arg(bytes(job.rate)))
        if (job.eta >= 0 && withTime !== false)
            parts.push(timeAbout(job.eta))
        return parts.join(" · ")
    }
    // ---- Waiting and failures (docs/spec/install.md, the plan's "Конец дела и ошибки"): a job
    // that failed for a reason the user can fix says so in the words of waiting, with the one
    // thing that fixes it (`jobFix`).

    // The short word of a failed job: "Didn't work", or the waiting a reason means.
    function failedState(job) {
        switch (job ? job.error : "") {
        //% "Waiting: game downloads are off"
        case "install.network_off": return qsTrId("install.state.downloads_off")
        //% "The store is quiet"
        case "install.unreachable": return qsTrId("install.state.store_quiet")
        case "install.no_space":
            if (job.done > 0)
                //% "Paused: the disk is full"
                return qsTrId("install.state.disk_full")
            break
        }
        //% "Didn't work"
        return qsTrId("install.state.failed")
    }
    // A job that waits for the user rather than failed for good (its line stays in the
    // waiting colour): the switch is off, or the disk filled up midway (what is downloaded
    // stays).
    function jobWaitsForFix(job) {
        return job !== null && job !== undefined && job.state === "failed"
               && (job.error === "install.network_off" || (job.error === "install.no_space" && job.done > 0))
    }
    // The one thing that fixes a failed job: { action, label, icon }, or null. Actions (Main.qml
    // `fixJob`): "downloads_on" (turns the games' switch on; waiting jobs go on), "pick_drive"
    // (the Download dialog again; what is downloaded stays), "pick_folder", "sign_in",
    // "retry". `canChoose`: the daemon plans downloads (the Download dialog's drives and
    // folder); without it, and for an update or a check of the files, which stay where the
    // game is, a full disk or a folder that cannot be written to is "Try again": no choice is
    // offered that cannot be kept.
    function jobFix(job, canChoose) {
        if (!job || job.state !== "failed")
            return null
        const choose = canChoose === true && job.verb === "install"
        switch (job.error) {
        //% "Turn on"
        case "install.network_off": return { action: "downloads_on", label: qsTrId("install.fix.turn_on"), icon: "download" }
        case "install.no_space":
            if (choose)
                return { action: "pick_drive", label: qsTrId("install.pick_drive"), icon: "hard_drive" }
            break
        case "install.cannot_write":
            if (choose)
                //% "Pick a folder"
                return { action: "pick_folder", label: qsTrId("install.fix.pick_folder"), icon: "folder_open" }
            break
        //% "Sign in again"
        case "install.signed_out": return { action: "sign_in", label: qsTrId("install.fix.sign_in"), icon: "link" }
        //% "Try now"
        case "install.unreachable": return { action: "retry", label: qsTrId("install.fix.try_now"), icon: "refresh" }
        case "install.not_owned":
        case "install.not_ours":
        case "install.files_left": return null
        }
        //% "Try again"
        return { action: "retry", label: qsTrId("downloads.retry"), icon: "refresh" }
    }
    // The card's short word of a job (a cover is narrow): as jobState, but the games' switch
    // off says only that ("Downloads are off"; the pane and the page say "Waiting: ...").
    function cardJobState(job) {
        if (job && job.state === "failed" && job.error === "install.network_off")
            //% "Downloads are off"
            return qsTrId("card.downloads_off")
        return jobState(job)
    }
    // The Download dialog's size line: "I'll download 38.1 GB, it takes 45.2 GB on disk";
    // "Takes 45.2 GB" when the two read the same; bytes -1 when not known.
    function installSize(download, onDisk) {
        if (download >= 0 && onDisk >= 0 && bytes(download) !== bytes(onDisk))
            //% "I'll download %1, it takes %2 on disk"
            return qsTrId("install.size").arg(bytes(download)).arg(bytes(onDisk))
        if (onDisk >= 0)
            //% "Takes %1"
            return qsTrId("install.size_same").arg(bytes(onDisk))
        if (download >= 0)
            //% "I'll download %1"
            return qsTrId("install.size_download").arg(bytes(download))
        return ""
    }
    // Why the daemon will not install into a folder (the plan's `refused` word).
    function folderRefused(word) {
        let why
        switch (word) {
        //% "it's a folder of Windows"
        case "system": why = qsTrId("install.refused.system"); break
        //% "another store keeps its games here"
        case "store": why = qsTrId("install.refused.store"); break
        //% "my own data lives here"
        case "asobia": why = qsTrId("install.refused.asobia"); break
        //% "nothing can be written here"
        case "not_writable": why = qsTrId("install.refused.not_writable"); break
        case "": return ""
        //% "this folder doesn't suit a game"
        default: why = qsTrId("install.refused.other")
        }
        //% "I can't put games here: %1. Pick another folder."
        return qsTrId("install.refused").arg(why)
    }

    // A job that ended, said in the snackbar: done, cancelled, or why it failed. `name` is the
    // game's title.
    function jobEnded(job, name) {
        if (!job)
            return ""
        if (job.state === "cancelled" && job.verb === "uninstall")
            //% "I won't delete “%1”, it stays on the disk."
            return qsTrId("install.cancelled_uninstall").arg(name)
        // Half an update or half a check is on the disk: the game waits for a check of its
        // files (the daemon refuses to start it until then). Only the daemon can tell
        // (`unfinished`): an update stopped before it touched a file left the game whole.
        if (job.state === "cancelled" && job.unfinished && job.verb === "update")
            //% "I stopped updating “%1”. Its files are half done: check them before you play."
            return qsTrId("install.cancelled_update").arg(name)
        if (job.state === "cancelled" && job.unfinished && job.verb === "repair")
            //% "I stopped checking the files of “%1”. Check them again before you play."
            return qsTrId("install.cancelled_repair").arg(name)
        // Files stayed in a folder the daemon names: the folder is said too.
        if (job.state === "failed" && job.error === "install.files_left" && (job.folder || "") !== "")
            //% "Some of the files of “%1” stayed in “%2”. Delete them by hand."
            return fill(qsTrId("install.error.files_left_in"), name, job.folder)
        if (job.state === "cancelled")
            //% "I've stopped “%1”. I'll keep what's downloaded for next time."
            return qsTrId("install.cancelled").arg(name)
        if (job.state === "failed" && job.error === "install.no_space" && job.done > 0)
            return qsTrId("install.state.disk_full")
        if (job.state === "failed")
            return installError(job.error, name)
        if (job.state !== "done")
            return ""
        switch (job.verb) {
        //% "“%1” is up to date."
        case "update": return qsTrId("install.done.update").arg(name)
        //% "The files of “%1” are in order."
        case "repair": return qsTrId("install.done.repair").arg(name)
        //% "“%1” is off the disk."
        case "uninstall": return qsTrId("install.done.uninstall").arg(name)
        }
        // Asobia cannot start a game legendary downloaded yet: no "have fun".
        if (job.startLater)
            //% "“%1” is downloaded. I can't start it myself yet: that's coming soon."
            return qsTrId("install.done.start_later").arg(name)
        //% "“%1” is ready. Have fun!"
        return qsTrId("install.done.install").arg(name)
    }
    // A text with two values, `%1` and `%2`, put in one pass: neither value is read again,
    // so a name holding "%2" never takes the other value's place.
    function fill(text, first, second) {
        return text.split("%1").map(part => part.split("%2").join(second)).join(first)
    }
    // Why a job (or the call that asked for it) did not work. The copy of the saves before an
    // uninstall says it kept the game.
    function installError(kind, name) {
        switch (kind) {
        //% "There isn't enough room on the disk for “%1”."
        case "install.no_space": return qsTrId("install.error.no_space").arg(name)
        //% "I can't write to this folder. Pick another."
        case "install.cannot_write": return qsTrId("install.error.cannot_write_folder")
        //% "The store doesn't answer. Try again a bit later."
        case "install.unreachable": return qsTrId("install.error.unreachable")
        //% "Something went wrong with “%1”. Try again."
        case "install.failed": return qsTrId("install.error.failed").arg(name)
        //% "This game was installed by its store's own app, so remove or fix it there."
        case "install.not_ours": return qsTrId("install.error.not_ours")
        //% "I'm already busy with this game. Wait until I finish."
        case "install.game_busy": return qsTrId("install.error.game_busy")
        //% "The game is running. Close it first, then try again."
        case "saves.game_running": return qsTrId("install.error.game_running")
        //% "I don't know where this game keeps its saves, so I didn't delete it. Delete it again to go without a copy."
        case "saves.unknown_paths": return qsTrId("install.error.unknown_paths")
        //% "Something else is using this game right now, so I left it as it is. Try again in a bit."
        case "saves.game_busy": return qsTrId("install.error.saves_busy")
        //% "I can't reach the place where I keep copies of saves, so I left the game on the disk."
        case "saves.vault_unavailable": return qsTrId("install.error.vault")
        //% "I'm already deleting the game's files, so I can't stop now. It won't take long."
        case "install.files_going": return qsTrId("install.error.files_going")
        //% "I can't read my list of downloads right now, so I'm not taking new ones. Restart Asobia, or update it if you went back to an older version."
        case "install.queue_unavailable": return qsTrId("install.error.queue_unavailable")
        //% "The Epic sign-in doesn't work any more. Sign in again in the settings."
        case "install.signed_out": return qsTrId("install.error.signed_out")
        //% "None of your Epic accounts has “%1”."
        case "install.not_owned": return qsTrId("install.error.not_owned").arg(name)
        case "install.network_off": return qsTrId("install.state.downloads_off")
        //% "Some of the files of “%1” stayed on the disk. Delete them from its folder by hand."
        case "install.files_left": return qsTrId("install.error.files_left").arg(name)
        //% "I can't find “%1” among the games I downloaded any more, so there's nothing to update. Download it again."
        case "install.not_installed": return qsTrId("install.error.not_installed").arg(name)
        //% "An update or a check of this game's files stopped half way. Check its files first, then play."
        case "install.files_unfinished": return qsTrId("install.error.files_unfinished")
        }
        if (kind.startsWith("saves.") || kind === "launch.pre_snapshot_incomplete")
            //% "I couldn't copy all the saves, so I left the game on the disk. Delete it again to go without a copy."
            return qsTrId("install.error.saves")
        return errorKind(kind)
    }
    // A deletion that stopped at the copy of the saves: the next "Delete from disk" offers
    // to go without one (parts/GameMenu.qml). Not when the game was busy or running.
    function uninstallCopyFailed(kind) {
        return kind === "launch.pre_snapshot_incomplete" || kind === "saves.unknown_paths"
               || kind === "saves.vault_unavailable" || kind === "saves.scan_incomplete"
    }

    // A size in bytes as "0 MB", "312 MB", "1.4 GB" (the trailer cache).
    function bytes(n) {
        if (!n || n <= 0)
            //% "%1 MB"
            return qsTrId("format.megabytes").arg(0)
        const mb = n / (1024 * 1024)
        if (mb < 1)
            //% "%1 KB"
            return qsTrId("format.kilobytes").arg(Math.max(1, Math.round(n / 1024)))
        if (mb < 1024)
            return qsTrId("format.megabytes").arg(Math.round(mb))
        //% "%1 GB"
        return qsTrId("format.gigabytes").arg(Number(mb / 1024).toLocaleString(Qt.locale(format.localeName), "f", 1))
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
        return date(d, "none", d.getFullYear() !== now.getFullYear())
    }

    // A date as the language writes it: "6 June" (and "6 June 2025" when `withYear`), with the
    // weekday before it when `weekday` is "long" ("Friday, 6 June") or "short" ("Fri, 6 June").
    // The month and day names come from the locale (`localeName` above), but Qt has no "day and month
    // without the year" for a locale, and the order and the little words differ ("6. Juni",
    // "6 de junio", "6月6日"), so the patterns are translated strings in Qt's date format
    // (`d` day, `M` or `MMMM` month, `yyyy` year, `dddd` or `ddd` weekday, 'quoted' literals).
    // The patterns are the translation's, and the pseudo-language leaves them alone.
    function date(d, weekday, withYear) {
        return d.toLocaleDateString(Qt.locale(format.localeName), datePattern(weekday, withYear))
    }
    function datePattern(weekday, withYear) {
        if (weekday === "long") {
            if (withYear)
                //% "dddd, d MMMM yyyy"
                return qsTrId("format.pattern.weekday_date_year")
            //% "dddd, d MMMM"
            return qsTrId("format.pattern.weekday_date")
        }
        if (weekday === "short") {
            if (withYear)
                //% "ddd, d MMMM yyyy"
                return qsTrId("format.pattern.weekday_short_date_year")
            //% "ddd, d MMMM"
            return qsTrId("format.pattern.weekday_short_date")
        }
        if (withYear)
            //% "d MMMM yyyy"
            return qsTrId("format.pattern.date_year")
        //% "d MMMM"
        return qsTrId("format.pattern.date")
    }
    // The hero's line about the last launch: "Last played today", "Last played 3 days ago",
    // "Last played 11 December 2025". A bare date there was a riddle (the design review
    // 10.12.2026: a launch? a purchase?). The relative words start small inside the sentence.
    function lastPlayedLine(seconds) {
        let when = lastPlayed(seconds)
        if (when === "")
            return ""
        const d = new Date(seconds * 1000)
        if (when !== date(d, "none", d.getFullYear() !== new Date().getFullYear()))
            when = when.charAt(0).toLocaleLowerCase() + when.slice(1)
        //% "Last played %1"
        return qsTrId("game.last_played").arg(when)
    }

    // A store's release date written as the window writes its own dates ("16 November 2004").
    // Steam sends it as text in its own short style ("16 ноя. 2004 г.", "Nov 16, 2004",
    // "2004年11月16日"), and beside the window's dates that was two formats on one page (the
    // design review 10.12.2026). The day, the month (a word in the window's language or in
    // English, or a number after a leading year) and the year are read out of it; anything
    // else ("Coming soon", a quarter, a year alone) stays as the store wrote it.
    // `lang`: the locale the store wrote in, when it is not the window's (a test).
    function storeDate(text, lang) {
        const s = String(text || "").trim()
        const year = s.match(/(^|\D)(\d{4})(?=\D|$)/)
        if (!year || s.length > 40)
            return s
        const y = Number(year[2])
        const rest = s.slice(0, year.index + year[1].length) + " " + s.slice(year.index + year[0].length)
        const nums = (rest.match(/\d+/g) || []).map(Number)
        let month = -1
        let day = -1
        if (/^\s*\d{4}/.test(s)) {
            // Year first (Chinese, Japanese, Korean, ISO): the month, then the day.
            if (nums.length !== 2)
                return s
            month = nums[0] - 1
            day = nums[1]
        } else {
            if (nums.length !== 1)
                return s
            day = nums[0]
            const words = rest.toLocaleLowerCase().split(/[\d\s.,\/\-'’]+/).filter(w => w.length >= 3)
            for (const w of words) {
                month = monthOf(w, lang)
                if (month >= 0)
                    break
            }
        }
        const d = new Date(y, month, day)
        if (month < 0 || month > 11 || day < 1 || d.getMonth() !== month || d.getDate() !== day)
            return s
        return date(d, "none", true)
    }
    // The month (0-11) a word names in the window's language or in English, -1 for none: the
    // word starts a month's name ("ноя" of "ноября", "nov" of "November"), long or short, as
    // a date writes it or standing alone.
    function monthOf(word, lang) {
        for (const name of [lang || format.localeName, "en_US"]) {
            const l = Qt.locale(name)
            for (let m = 0; m < 12; ++m) {
                const names = [l.monthName(m, Locale.LongFormat), l.monthName(m, Locale.ShortFormat),
                               l.standaloneMonthName(m, Locale.LongFormat), l.standaloneMonthName(m, Locale.ShortFormat)]
                for (const n of names) {
                    const full = String(n).toLocaleLowerCase().replace(/\./g, "")
                    if (full.length >= 3 && full.startsWith(word))
                        return m
                }
            }
        }
        return -1
    }

    // A store's genre in the window's words. Steam's Russian store says "Экшены", which reads
    // clumsy (the design review 10.12.2026): the few names that do are renamed here, the rest
    // stay as the store wrote them.
    function genre(name) {
        //% "Action"
        return name === "Экшены" ? qsTrId("game.about.genre_action") : name
    }

    // A date and a time of day joined: "Today, 14:05".
    function dateTime(date, time) {
        //% "%1, %2"
        return qsTrId("format.pattern.date_time").arg(date).arg(time)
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
        //% "I'll copy the saves before you play"
        case "known": return qsTrId("protection.known")
        //% "An online game: nothing to copy"
        case "online": return qsTrId("protection.online")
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

    // Where a game comes from: words for the providers the window knows, else the daemon's
    // own name for it (plain text), else its id.
    function provider(id, name) {
        if (id === "manual")
            //% "Added by hand"
            return qsTrId("provider.manual")
        // Store names are brands: the same in every language.
        if (id === "steam")
            return "Steam"
        if (id === "epic")
            return "Epic Games"
        return name || id
    }

    // An error kind (a machine key from the daemon or the link) in words. Never shows the
    // key itself: unknown kinds get a general sentence.
    function errorKind(kind) {
        switch (kind) {
        //% "The Asobia service is not running."
        case "link.connect_failed": return qsTrId("error.connect_failed")
        //% "The Asobia service did not answer in time."
        case "link.timeout": return qsTrId("error.timeout")
        //% "The connection to the Asobia service was lost."
        case "link.disconnected": return qsTrId("error.disconnected")
        //% "The Asobia service and this window are different versions. Restart Asobia."
        case "protocol.version_mismatch": return qsTrId("error.version_mismatch")
        //% "The Asobia service is busy. Try again in a moment."
        case "protocol.busy": return qsTrId("error.busy")
        //% "Something went wrong inside the Asobia service."
        case "rpc.internal": return qsTrId("error.internal")
        //% "The Asobia service sent something this window does not understand."
        case "link.protocol": return qsTrId("error.protocol")
        //% "Another program is in Asobia's way. Close it, or restart the computer."
        case "link.channel_taken": return qsTrId("error.channel_taken")
        //% "The library is larger than this window can show."
        case "link.library_too_large": return qsTrId("error.library_too_large")
        //% "This game cannot be downloaded from here."
        case "library.not_installable": return qsTrId("error.not_installable")
        //% "The store's app could not be opened."
        case "library.store_unavailable": return qsTrId("error.store_unavailable")
        //% "This Asobia service cannot start downloads."
        case "link.unsupported": return qsTrId("error.unsupported")
        //% "The setting could not be kept. Try again in a moment."
        case "settings.not_saved": return qsTrId("error.setting_not_saved")
        //% "The Asobia service is not reachable, so the setting applies to this window only."
        case "link.no_settings": return qsTrId("error.no_settings")
        //% "The Asobia service does not answer, so the downloaded trailers can't be counted or cleared now."
        case "link.no_cache": return qsTrId("error.no_cache")
        //% "This value does not fit the setting."
        case "settings.invalid_value": return qsTrId("error.setting_invalid")
        //% "I can't reach the store right now. Check the internet, then try again."
        case "net.unavailable": return qsTrId("error.net_unavailable")
        //% "I asked the store a lot just now. Try again in a minute."
        case "net.rate_limited": return qsTrId("error.net_rate_limited")
        //% "This game isn't installed, so it has no folder yet."
        case "library.not_installed": return qsTrId("error.not_installed")
        //% "I can't find the game's folder. Was it moved?"
        case "library.folder_missing": return qsTrId("error.folder_missing")
        //% "I won't open that folder: it only points somewhere else."
        case "library.folder_refused": return qsTrId("error.folder_refused")
        //% "I couldn't open the folder. Try again in a moment."
        case "library.folder_not_opened": return qsTrId("error.folder_not_opened")
        //% "Something went wrong."
        default: return qsTrId("error.unknown")
        }
    }

    // An Epic account's line in the settings (protocol 1.17): "12 games · 2 installed", or
    // "Signed out · 2 installed". A count of -1 is unavailable.
    function epicAccountLine(signedIn, games, installed) {
        const parts = []
        if (!signedIn)
            //% "Signed out"
            parts.push(qsTrId("settings.epic.signed_out"))
        else if (games >= 0)
            //% "%n game(s)"
            parts.push(qsTrId("settings.epic.games", games))
        if (installed >= 0)
            //% "%n installed"
            parts.push(qsTrId("settings.epic.installed", installed))
        return parts.length > 0 ? parts.join(" · ") : qsTrId("epic.connected.later")
    }

    // Why an Epic sign-in did not work, in the window's words (parts/EpicAccounts.qml).
    function epicError(kind) {
        switch (kind) {
        //% "The sign-in didn't finish. Try again."
        case "epic.sign_in_failed": return qsTrId("epic.error.sign_in_failed")
        //% "Epic doesn't answer. Try again a bit later."
        case "epic.unreachable": return qsTrId("epic.error.unreachable")
        //% "The legendary I downloaded is not the one it should be, so I won't run it. Try again."
        case "epic.tool_bad": return qsTrId("epic.error.tool_bad")
        //% "I couldn't download legendary. Check the internet and try again."
        case "epic.tool_download_failed": return qsTrId("epic.error.tool_download_failed")
        //% "Downloads from stores are off in the settings (“Pictures and trailers from stores”). Turn them on to sign in."
        case "epic.network_off": return qsTrId("epic.error.network_off")
        //% "I'm already waiting for an Epic sign-in."
        case "epic.busy": return qsTrId("epic.error.busy")
        //% "That's as many Epic accounts as I can keep. Sign out of one first."
        case "epic.too_many": return qsTrId("epic.error.too_many")
        case "epic.unsupported": return qsTrId("settings.epic.unsupported")
        //% "I can't find this account any more."
        case "epic.unknown_account": return qsTrId("epic.error.unknown_account")
        //% "I'm downloading or updating a game of this account. Sign out when I'm done."
        case "epic.account_busy": return qsTrId("epic.error.account_busy")
        //% "That's another Epic account. Sign in with this row's account, or add the other one with Add."
        case "epic.other_account": return qsTrId("epic.error.other_account")
        //% "This account is signed in already. To sign in again, sign it out first."
        case "epic.already_signed_in": return qsTrId("epic.error.already_signed_in")
        //% "I can't find a code in this. Copy the code Epic shows after you sign in, or the whole page, and paste it again."
        case "epic.code_bad": return qsTrId("epic.error.code_bad")
        //% "I couldn't open my sign-in window on this computer. Try signing in with the browser."
        case "epic.window_unavailable": return qsTrId("epic.error.window_unavailable")
        //% "The sign-in isn't waiting for a code any more. Start it again."
        case "epic.not_waiting": return qsTrId("epic.error.not_waiting")
        }
        return errorKind(kind)
    }

    // A store account on the game page: "Kitsune · 61 h", "Mori · not played yet". The name is
    // the daemon's (plain text) and is joined, never passed through arg(): a name holding "%1"
    // must not take another value's place.
    function account(name, played, seconds) {
        //% "Unnamed account"
        const who = name !== "" ? name : qsTrId("game.account_unnamed")
        if (!played)
            //% "not played yet"
            return who + " · " + qsTrId("game.account_not_played")
        const time = playtime(seconds)
        return time !== "" ? who + " · " + time : who
    }

    // A trailer's time in milliseconds as "1:05" (minutes and seconds; "1:02:05" past an hour).
    function clock(ms) {
        const all = Math.max(0, Math.floor((Number(ms) || 0) / 1000))
        const h = Math.floor(all / 3600), m = Math.floor(all / 60) % 60, sec = all % 60
        const two = n => (n < 10 ? "0" : "") + n
        return h > 0 ? h + ":" + two(m) + ":" + two(sec) : m + ":" + two(sec)
    }

    // One of the store's trailers of a game by its name ("Trailer: Launch trailer"), or just
    // "Trailer" when the store gives none. The name is the daemon's plain text, joined, never
    // passed through arg().
    function trailerName(name) {
        //% "Trailer"
        const word = qsTrId("game.media.trailer")
        return name ? word + ": " + name : word
    }

    // A local file's path as the daemon gives it (with backslashes on Windows) as a file URL
    // an Image reads: each part of the path escaped, a drive letter kept.
    function fileUrl(path) {
        if (!path)
            return ""
        let p = String(path).replace(/\\/g, "/")
        const share = p.indexOf("//") === 0
        p = p.replace(/^\/+/, "")
        const encoded = p.split("/").map(encodeURIComponent).join("/").replace(/^([A-Za-z])%3A/, "$1:")
        return (share ? "file://" : "file:///") + encoded
    }

    // Where a game keeps its saves (the Saves page, the game page's Saves tab).
    // A rule as people read it: the folder's name for the placeholder, then the rest.
    function placeName(rule) {
        const parts = rule.split("/")
        const names = {
            //% "Documents"
            "<winDocuments>": qsTrId("saves.place.documents"),
            //% "AppData › Roaming"
            "<winAppData>": qsTrId("saves.place.appdata_roaming"),
            //% "AppData › Local"
            "<winLocalAppData>": qsTrId("saves.place.appdata_local"),
            //% "AppData › LocalLow"
            "<winLocalAppDataLow>": qsTrId("saves.place.appdata_locallow"),
            //% "Your user folder"
            "<home>": qsTrId("saves.place.home"),
            //% "The game's folder"
            "<base>": qsTrId("saves.place.base"),
            //% "Steam's folder"
            "<root>": qsTrId("saves.place.root"),
            //% "Public folder"
            "<winPublic>": qsTrId("saves.place.public"),
            //% "ProgramData"
            "<winProgramData>": qsTrId("saves.place.programdata")
        }
        //% "your account"
        const account = "‹" + qsTrId("saves.place.account") + "›"
        const shown = parts.map((p, i) => i === 0 ? (names[p] || p)
                                         : p.replace(/<storeUserId>/g, account)
                                            //% "game id"
                                            .replace(/<storeGameId>/g, "‹" + qsTrId("saves.place.game_id") + "›")
                                            //% "game"
                                            .replace(/<game>/g, "‹" + qsTrId("saves.place.game") + "›"))
        return shown.join(" › ")
    }
    function sourceName(source) {
        switch (source) {
        //% "from Steam Cloud"
        case "steam_cloud": return qsTrId("saves.source.steam_cloud")
        //% "from the ludusavi list"
        case "ludusavi": return qsTrId("saves.source.ludusavi")
        //% "set by you"
        case "user": return qsTrId("saves.source.user")
        }
        return ""
    }

    // The first letter of a name for its monogram: a whole code point (an emoji is not cut
    // in half) with the marks, selectors and joined characters that follow it (é, a skin
    // tone, a family emoji), or a pair of regional indicators (a flag).
    function firstLetter(name) {
        // Code points with their place in the UTF-16 text (no Array.from or regular
        // expressions with the u flag: plain character codes work in every engine).
        const points = []
        for (let i = 0; i < name.length && points.length < 16; ) {
            const hi = name.charCodeAt(i)
            const lo = i + 1 < name.length ? name.charCodeAt(i + 1) : 0
            const pair = hi >= 0xd800 && hi <= 0xdbff && lo >= 0xdc00 && lo <= 0xdfff
            points.push({ cp: pair ? (hi - 0xd800) * 0x400 + (lo - 0xdc00) + 0x10000 : hi, end: i + (pair ? 2 : 1) })
            i += pair ? 2 : 1
        }
        if (points.length === 0)
            return ""
        const regional = cp => cp >= 0x1f1e6 && cp <= 0x1f1ff
        const follows = cp => (cp >= 0x300 && cp <= 0x36f) || cp === 0x200d || (cp >= 0xfe00 && cp <= 0xfe0f)
                              || (cp >= 0x1f3fb && cp <= 0x1f3ff) || (cp >= 0xe0020 && cp <= 0xe007f)
        let n = 1
        if (regional(points[0].cp) && points.length > 1 && regional(points[1].cp)) {
            n = 2
        } else {
            while (n < points.length && follows(points[n].cp)) {
                // A joiner glues the next character on too.
                n += points[n].cp === 0x200d && n + 1 < points.length ? 2 : 1
            }
        }
        return name.substring(0, points[n - 1].end).toLocaleUpperCase()
    }
}
