import QtQuick
import Asobia.Kit
import Asobia.App

// The smoke test's walk through the settings page (pages/Settings.qml), run by Smoke.qml at
// the end of its walk; `begin` holds the walk and finishes the test at the end.
//
// It opens the page with a click on the rail's settings button and checks: the page, its
// sections and the rail's lit button; nothing under the page reacts to a click on it; the
// search filters the rows (data-driven), marks the match in the title and says when nothing
// matches; a switch toggles with a click, reaches the daemon and is still set after a reload
// (the backend loads again and reads the daemon's values); the theme applies (light, then back
// to the system's); the window's colour follows the colour source, and the colour picker of
// "My colour" (a quick pick by click and by the keyboard, a typed code of six or three digits,
// a code that is no colour refused, the square and the hue bar by the arrows, a drag worn live
// and kept on letting go, "before", the light theme, narrow); the language row opens its dialog (the
// search filters, Down reaches the list, Enter picks, Esc closes, the focus returns to the
// row) and switches the words live and back; the keyboard: the list of sections moves with
// the arrows and scrolls the page, Tab reaches a switch and Space toggles it; the trailer
// cache: its size, Clear asks first, Esc keeps it, Delete clears it; Epic: the card's Connect,
// the consent, the card's wait and greeting, Sign out, Cancel and Esc, and the two ways to sign
// in (Asobia's window, or the browser and a pasted code; a window that cannot open offers the
// browser way); the narrow layout (one
// column); Esc and the rail leave the page (the sheet over the screen: SmokeOverlay.qml);
// twenty openings leave memory flat and the open page renders nothing while it rests.
//
// Scenarios: `fail` has no settings in the daemon (the defaults, the calm note, a change that
// still applies but is not kept); `hostile` sends values of the wrong types (read as the
// defaults); Epic accounts: `fail` fails the first sign-in (Try again works), `hostile` has an
// account with a name full of markup. Screenshots (ASOBIA_SMOKE_SHOT): "-settings",
// "-epic-ask", "-epic-waiting", "-epic-failed", "-epic-connected", "-epic-hidden",
// "-epic-sign-out", "-epic-code",
// "-epic-code-bad", "-epic-unavailable", "-settings-search",
// "-settings-light", "-colour-invalid", "-colour-picker", "-colour-picker-light",
// "-colour-picker-narrow", "-settings-confirm", "-settings-narrow".
Item {
    id: s

    required property var smoke
    readonly property var shell: smoke.shell
    readonly property var backend: smoke.backend
    readonly property var page: shell.settingsPage
    readonly property var prefs: shell.prefs
    readonly property bool daemonSettings: smoke.fake !== "fail"
    property var steps: []
    property real memBefore: 0
    property int frames: 0
    property int savedCount: 0
    property var lastSaved: null
    property bool reloaded: false
    property real startWidth: 0
    property string startLanguage: ""
    // A binding that names a month and translates no words, like the History calendar's: it
    // must follow a language switch too (Qt.locale(Format.localeName)).
    readonly property string monthWitness: Qt.locale(Format.localeName).standaloneMonthName(8, Locale.ShortFormat)
    property string monthBefore: ""
    // Epic accounts before the walk's own (the hostile daemon has one already).
    property int epicBefore: 0
    property int epicGameCount: 0
    property int steamGameCount: 0
    property var beforeSignOut: null
    // The only code the fake daemon takes (src/fake_epic.rs, FAKE_CODE).
    readonly property string fakeCode: "fa4ec0defa4ec0defa4ec0defa4ec0de"
    // The page the dialog asked to open (its opener is replaced: no browser ever opens), the
    // opener kept meanwhile, and the account the browser way signed in.
    property string openedUrl: ""
    property var keptOpener: null
    property string browserAccount: ""

    Connections {
        target: s.prefs
        function onSaved(key, value) {
            s.savedCount += 1
            s.lastSaved = { key: key, value: value }
        }
    }
    Connections {
        target: s.backend
        function onSettingsLoaded() {
            s.reloaded = true
        }
    }
    Connections {
        target: s.shell
        function onFrameSwapped() {
            s.frames += 1
        }
    }

    // ---- helpers
    function click(item, dx, dy) {
        const p = item.mapToItem(null, dx === undefined ? item.width / 2 : dx, dy === undefined ? item.height / 2 : dy)
        backend.smokePointer(0, p.x, p.y)
        backend.smokePointer(1, p.x, p.y)
        backend.smokePointer(2, p.x, p.y)
    }
    // Every SettingsEntry of the page now, in order.
    function entries() {
        const out = []
        const walk = item => {
            for (let i = 0; i < item.children.length; i++) {
                const c = item.children[i]
                if (c.entry !== undefined && c.row !== undefined && c.kind !== undefined)
                    out.push(c)
                walk(c)
            }
        }
        walk(page.view.contentItem)
        return out
    }
    function entryOf(key) {
        return entries().find(e => e.row.key === key) || null
    }
    // The settings' Epic card (parts/EpicCard.qml), or null.
    function epicCard() {
        const walk = item => {
            for (let i = 0; i < item.children.length; i++) {
                const c = item.children[i]
                if (c.connectButton !== undefined && c.look !== undefined)
                    return c
                const found = walk(c)
                if (found)
                    return found
            }
            return null
        }
        return walk(page.view.contentItem)
    }
    function entryOfKind(kind) {
        return entries().find(e => e.kind === kind) || null
    }
    // Scrolls the page so `item` (a row's control) is in view: a click lands where it shows.
    function reveal(item) {
        const view = page.view
        const y = item.mapToItem(view.contentItem, 0, 0).y
        if (y >= view.contentY + 80 && y + item.height <= view.contentY + view.height - 80)
            return
        view.contentY = Math.max(0, Math.min(y - view.height / 2, view.contentHeight - view.height))
    }
    // Presses Tab until `reached()` holds, at most `most` times (the keys are sent at once).
    function tabTo(reached, most) {
        for (let i = 0; i < most && !reached(); i++)
            backend.smokeKey(Qt.Key_Tab, 0)
    }
    function epicRows() {
        return entries().filter(e => e.kind === "epic_account").length
    }
    function connectedProfile() {
        return entries().find(e => e.kind === "epic_account" && e.title === "Fake Player")
    }
    function storeCount(id) {
        return backend.countMatching("", 0, [id], [])
    }
    function railButton(name) {
        const part = shell.navRail.shownParts().find(p => p.name === name)
        return part ? part.item : null
    }

    function begin() {
        // A guard of its own: the walk before took what it took on a busy machine.
        smoke.hangGuard.interval = 90000
        smoke.hangGuard.restart()
        startWidth = shell.width
        startLanguage = prefs.language
        steps = [
            // ---- open it from the rail, with a real click
            () => {
                smoke.check("settings: closed at first", !shell.settingsOpen && !page.visible)
                click(railButton("settings"))
            },
            200,
            () => {
                smoke.check("settings: the rail's settings button opens the page and is lit",
                            shell.settingsOpen && page.visible && railButton("settings").selected)
                // A click on the page's empty part while it fades in: nothing under it reacts.
                const lit = shell.activeCard
                click(page, page.width - 24, page.height - 24)
                smoke.check("settings: a click on the page reaches nothing under it",
                            !shell.detailOpen && shell.activeCard === lit && shell.settingsOpen)
            },
            600,
            // The sheet slides in over the library (Main.qml); once it rests over the whole pane
            // the library stops drawing.
            () => waitUntil(() => !shell.settingsSheet.moving, 3000),
            () => {
                smoke.check("settings: the library keeps drawing only beside the sheet",
                            shell.libraryView.visible === shell.settingsSheet.beside)
                // The top bar's empty part moves the window, as the library's does; the search
                // and the rows stay the page's.
                const frame = shell.windowFrame
                if (frame.custom) {
                    const searchEnd = page.search.mapToItem(null, page.search.width, 0).x
                    const bar = page.mapToItem(null, 0, 0)
                    // The focused search extends beyond the midpoint of a narrow window.
                    const controlsStart = shell.windowControls.mapToItem(null, 0, 0).x
                    const gapX = (searchEnd + controlsStart) / 2
                    smoke.check("settings: the empty top bar drags the window ("
                                + frame.hitAt(gapX, bar.y + Theme.topBarHeight / 2) + ")",
                                searchEnd < controlsStart && frame.hitAt(gapX, bar.y + Theme.topBarHeight / 2) === "caption"
                                && smoke.hitOver(page.search) === "client"
                                && frame.hitAt(gapX, bar.y + Theme.topBarHeight + 200) === "client")
                }
                const sections = page.shown.length
                smoke.check("settings: five sections, " + page.rowCount + " rows, and the list of sections ("
                            + page.nav.sections.length + ")",
                            sections === 5 && page.rowCount >= 18 && (!page.wide || page.nav.sections.length === 5))
                smoke.check("settings: every row is a control with a name or words",
                            entries().every(e => e.title !== "" && (!e.toggle
                                || (e.splitToggle ? e.switchItem : e).activeFocusOnTab === e.enabled)))
                if (daemonSettings) {
                    smoke.check("settings: the daemon's values (" + backend.settingsState + ")",
                                prefs.available && !page.prefs.lastError)
                } else {
                    smoke.check("settings: no daemon values, the defaults and the calm note",
                                !prefs.available && prefs.values["ui.theme"] === "system")
                }
                if (smoke.fake === "hostile")
                    smoke.check("settings: values of the wrong type read as the defaults",
                                prefs.values["ui.theme"] === "system" && Array.isArray(prefs.values["library.hidden_accounts"])
                                && prefs.values["ui.language"] === "system"
                                && prefs.values["ui.color_seed"] === backend.seedScheme("").split(",")[0])
                smoke.check("settings: the trailer cache's size is known (" + page.cacheBytes + ")",
                            page.cacheBytes > 0)
                smoke.shot("-settings")
                // The store accounts' rows: the fake daemon gives Kitsune an avatar
                // (src/fake_daemon.rs avatar_for), the other account none.
                const kitsune = "steam-4b1d7c0a9e"
                if (smoke.backend.accounts.indexOf(kitsune) >= 0) {
                    const accounts = entries().filter(e => e.kind === "account")
                    smoke.check("accounts: only Steam rows under the Steam heading",
                                accounts.every(e => e.row.key.startsWith("steam-"))
                                && page.sections.find(section => section.id === "library").rows
                                      .some(row => row.kind === "caption" && row.title === qsTrId("settings.accounts")))
                    const face = accounts.find(e => e.row.key === kitsune)
                    smoke.check("accounts: Kitsune's row wears its avatar", face !== undefined && face.avatarShown)
                    smoke.check("accounts: a row without an avatar keeps its monogram",
                                accounts.some(e => e.row.key !== kitsune && !e.avatarShown && e.monogram !== ""))
                }
            },
            400,
            // ---- Epic (protocol 1.17; the card parts/EpicCard.qml, the dialogs
            // parts/EpicAccounts.qml; the fake daemon's legendary, src/fake_epic.rs): the card's
            // Connect asks first (the consent, with legendary's version, licence and source
            // while it is not here), then the card waits in place of a dialog and gives way
            // to a single account row that signs out after a question. A connection from
            // elsewhere (a game's Connect Epic, the Add row) waits in the dialog: a click beside
            // it leaves the sign-in on, Cancel and Esc end it; the card's Cancel ends its own.
            () => {
                const card = epicCard()
                const add = entryOfKind("epic_add")
                s.epicBefore = epicRows()
                smoke.check("epic: Connect before the first account, Add after it",
                            s.epicBefore === 0
                            ? card !== null && card.look === "none" && card.connectButton.visible && !add
                            : card === null && add !== null && add.epicButton.enabled)
                if (smoke.fake === "hostile") {
                    const evil = entries().find(e => e.kind === "epic_account")
                    smoke.check("epic: a hostile account name is cut down and shows no control character",
                                evil !== undefined && evil.title.length <= 64 && !/[\u0000-\u001f]/.test(evil.title))
                    smoke.check("epic: a hostile account name turns no text around",
                                evil !== undefined && !/[\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/.test(evil.title))
                    smoke.check("epic: the expired account keeps its own sign-in button",
                                evil !== undefined && !evil.row.signedIn && evil.epicButton.enabled
                                && evil.epicButton.label === qsTrId("settings.epic.sign_in"))
                    smoke.check("epic: oversized totals leave no unresolved plural placeholder",
                                !!evil && evil.supporting === qsTrId("settings.epic.signed_out")
                                && Format.epicAccountLine(true, -1, -1) === qsTrId("epic.connected.later"))
                }
                if (card)
                    reveal(card.connectButton)
                else if (add)
                    reveal(add.epicButton)
            },
            100,
            () => {
                const card = epicCard()
                const add = entryOfKind("epic_add")
                if (card && card.connectButton.visible)
                    click(card.connectButton)
                else if (add)
                    click(add.epicButton)
            },
            300,
            () => {
                const d = shell.epicAccounts
                // The hostile daemon names another site as the source: the window shows none.
                const sourceOk = smoke.fake === "hostile"
                                 ? d.tool.source === ""
                                 : d.tool.source.indexOf("github.com/legendary-gl/legendary/tree/0.21.1") >= 0
                smoke.check("epic: the consent comes first, with legendary's version, licence and source ("
                            + d.mode + ")",
                            d.open && d.mode === "ask" && d.toolMissing && d.tool.version === "0.21.1"
                            && d.tool.license === "GPL-3.0-or-later" && sourceOk && d.howButton.visible)
                smoke.check("epic: nothing was asked of the daemon before the yes", d.phase === "")
                smoke.shot("-epic-ask")
                click(d.mainButton)
            },
            () => waitUntil(() => shell.epicAccounts.phase === "waiting", 6000),
            300,
            () => {
                const d = shell.epicAccounts
                const card = epicCard()
                smoke.check("epic: the card waits with Cancel, Add also keeps the dialog open",
                            d.open === (s.epicBefore > 0) && d.phase === "waiting" && d.tool.state === "ready"
                            && card !== null && card.look === "waiting" && card.cancelButton.visible)
                smoke.shot("-epic-waiting")
            },
            () => waitUntil(() => {
                const card = epicCard()
                return card ? card.look === "failed" : epicRows() === s.epicBefore + 1
            }, 15000),
            () => {
                const card = epicCard()
                if (smoke.fake !== "fail")
                    return
                smoke.check("epic: a sign-in that did not work says so in the card, with Try again",
                            card.look === "failed" && card.againButton.visible)
                smoke.shot("-epic-failed")
                reveal(card.againButton)
            },
            200,
            () => {
                if (smoke.fake !== "fail")
                    return
                click(epicCard().againButton)
                return waitUntil(() => shell.epicAccounts.open && shell.epicAccounts.mode === "ask", 3000)
            },
            300,
            () => {
                if (smoke.fake !== "fail")
                    return
                smoke.check("epic: Try again asks first again", shell.epicAccounts.open && shell.epicAccounts.mode === "ask")
                click(shell.epicAccounts.mainButton)
                return waitUntil(() => epicCard() === null && epicRows() === s.epicBefore + 1, 15000)
            },
            600,
            () => {
                const d = shell.epicAccounts
                if (s.epicBefore > 0) {
                    smoke.check("epic: Add finishes in the dialog", d.open && d.mode === "connected")
                    click(d.mainButton)
                }
                page.goToSection(page.sections.findIndex(section => section.id === "library"))
            },
            700,
            () => {
                const mine = connectedProfile()
                if (mine && mine.epicSignOut)
                    reveal(mine.epicSignOut)
            },
            200,
            () => {
                smoke.shot("-epic-connected")
                const rows = entries().filter(e => e.kind === "epic_account")
                const mine = connectedProfile()
                smoke.check("epic: each profile has one row, without a second profile on the card",
                            epicCard() === null && rows.length === s.epicBefore + 1
                            && rows.every((e, i) => rows.findIndex(r => r.row.account === e.row.account) === i))
                smoke.check("epic: a red sign-out icon with a tooltip and the profile name for readers",
                            mine !== undefined && mine.supporting === Format.epicAccountLine(true, 12, 0)
                            && !mine.epicButton.visible && !!mine.epicSignOut && mine.epicSignOut.visible
                            && mine.epicSignOut.icon === "logout" && mine.epicSignOut.contentColor === Theme.error
                            && mine.epicSignOut.tip === qsTrId("settings.epic.sign_out")
                            && mine.epicSignOut.Accessible.name.indexOf(mine.title) >= 0)
                const steam = entryOfKind("account")
                smoke.check("accounts: the check stays legible against the active thumb",
                            rows.concat(steam ? [steam] : []).every(e => {
                                const sw = e.switchItem
                                return sw.checked && Theme.inkIsLight(sw.iconColor) !== Theme.inkIsLight(sw.thumbColor)
                            }))
                smoke.check("epic: named switch aligned with Steam, separate from Sign out",
                            mine !== undefined && !!mine.epicSignOut && mine.switchItem.visible && mine.switchItem.checked
                            && mine.switchItem.Accessible.name === qsTrId("settings.account.show").arg(mine.title)
                            && mine.epicSignOut.mapToItem(mine, mine.epicSignOut.width, 0).x < mine.switchItem.x
                            && (!steam || steam.switchItem.x === mine.switchItem.x))
                s.epicGameCount = storeCount("epic")
                s.steamGameCount = storeCount("steam")
            },
            200,
            () => {
                const mine = connectedProfile()
                if (mine)
                    click(mine.switchItem)
            },
            () => waitUntil(() => !prefs.pending["library.hidden_accounts"], 3000),
            250,
            () => {
                const mine = connectedProfile()
                smoke.check("epic: turning off keeps the login and uses the library key",
                            mine !== undefined && !mine.checked && mine.row.signedIn && !shell.epicAccounts.open
                            && prefs.hiddenAccounts.indexOf(mine.row.key) >= 0 && mine.row.key !== mine.row.account
                            && (!daemonSettings || (s.lastSaved && s.lastSaved.key === "library.hidden_accounts"
                                && s.lastSaved.value.indexOf(mine.row.key) >= 0)))
                smoke.check("epic: only the last switch hides games without a known owner, Steam stays",
                            storeCount("epic") === (s.epicBefore === 0 ? 0 : s.epicGameCount)
                            && storeCount("steam") === s.steamGameCount)
                smoke.shot("-epic-hidden")
            },
            200,
            () => {
                const mine = connectedProfile()
                if (!mine || !mine.epicSignOut)
                    return
                mine.epicSignOut.forceActiveFocus()
                backend.smokeKey(Qt.Key_Tab, 0)
                smoke.check("epic: Tab from Sign out reaches its own switch", mine.switchItem.activeFocus)
                backend.smokeKey(Qt.Key_Space, 0)
            },
            () => waitUntil(() => !prefs.pending["library.hidden_accounts"], 3000),
            300,
            () => {
                const mine = connectedProfile()
                smoke.check("epic: Space brings games back without signing in",
                            mine !== undefined && mine.checked && storeCount("epic") === s.epicGameCount
                            && mine.row.signedIn && !shell.epicAccounts.open)
                if (mine)
                    click(mine, mine.pad + 20)
            },
            () => waitUntil(() => !prefs.pending["library.hidden_accounts"], 3000),
            () => {
                const mine = connectedProfile()
                smoke.check("epic: the avatar toggles visibility without opening a dialog",
                            !!mine && !mine.checked && !shell.epicAccounts.open)
                if (mine)
                    click(mine.titleItem)
            },
            () => waitUntil(() => !prefs.pending["library.hidden_accounts"], 3000),
            () => {
                const mine = connectedProfile()
                smoke.check("epic: the title restores visibility", !!mine && mine.checked)
                if (mine && mine.epicSignOut) {
                    reveal(mine.epicSignOut)
                    click(mine.epicSignOut)
                }
            },
            300,
            () => {
                const d = shell.epicAccounts
                const mine = connectedProfile()
                smoke.check("epic: Sign out asks first and leaves visibility alone",
                            d.open && d.mode === "sign_out" && d.title.indexOf("Fake Player") >= 0
                            && !!mine && mine.checked && prefs.hiddenAccounts.indexOf(mine.row.key) < 0)
                smoke.shot("-epic-sign-out")
            },
            200,
            () => backend.smokeKey(Qt.Key_Escape, 0),
            () => waitUntil(() => !shell.epicAccounts.open && shell.epicAccounts.settled, 2500),
            () => {
                const mine = connectedProfile()
                smoke.check("epic: Esc keeps the account and returns focus to the door",
                            !shell.epicAccounts.open && !!mine && mine.row.signedIn && mine.checked
                            && !!mine.epicSignOut && mine.epicSignOut.activeFocus)
                backend.smokeKey(Qt.Key_Return, 0)
            },
            () => waitUntil(() => shell.epicAccounts.open && shell.epicAccounts.settled, 2500),
            () => {
                smoke.check("epic: Enter on the door also asks first",
                            shell.epicAccounts.open && shell.epicAccounts.mode === "sign_out")
                // The fake library has no owners for Epic. Give the profile the same
                // filter keys a game it owned would offer, including an uncommitted draft.
                const key = connectedProfile().row.key
                const steam = "steam-4b1d7c0a9e"
                s.beforeSignOut = { filters: shell.filters, draft: shell.filterSheet.draft,
                                    hidden: prefs.hiddenAccounts, key: key, steam: steam }
                shell.applyFilters(["account:" + key, "store:epic"])
                shell.filterSheet.begin(["recent", "account:" + steam, "account:" + key])
                prefs.set("library.hidden_accounts", [key, steam].sort())
            },
            () => waitUntil(() => !prefs.pending["library.hidden_accounts"], 3000),
            () => {
                const chip = "account:" + s.beforeSignOut.key
                smoke.check("epic: hiding the profile keeps both filter selections",
                            shell.filters.indexOf(chip) >= 0 && shell.filterSheet.draft.indexOf(chip) >= 0
                            && prefs.hiddenAccounts.indexOf(s.beforeSignOut.key) >= 0)
            },
            () => click(shell.epicAccounts.mainButton),
            () => waitUntil(() => entries().filter(e => e.kind === "epic_account").length === s.epicBefore, 4000),
            () => waitUntil(() => !prefs.pending["library.hidden_accounts"], 3000),
            () => {
                const before = s.beforeSignOut
                smoke.check("epic: only the removed profile leaves the filters, draft and hidden accounts",
                            shell.filters.join() === "store:epic"
                            && shell.filterSheet.draft.join() === "recent,account:" + before.steam
                            && prefs.hiddenAccounts.join() === before.steam
                            && (!daemonSettings || (s.lastSaved.key === "library.hidden_accounts"
                                && s.lastSaved.value.join() === before.steam)))
                shell.applyFilters(before.filters)
                shell.filterSheet.begin(before.draft)
                prefs.set("library.hidden_accounts", before.hidden)
            },
            () => waitUntil(() => !prefs.pending["library.hidden_accounts"], 3000),
            () => {
                smoke.check("epic: signed out, Connect comes back only when the last account goes",
                            epicRows() === s.epicBefore && (epicCard() !== null) === (s.epicBefore === 0))
                if (smoke.probe === "accounts") {
                    smoke.finish()
                    return "wait"
                }
                // A connection from elsewhere (a game's Connect Epic): the consent, then the
                // wait in the dialog.
                shell.epicAccounts.add(null, false, false)
            },
            300,
            () => {
                const d = shell.epicAccounts
                smoke.check("epic: with legendary here, the consent asks only about the sign-in",
                            d.open && d.mode === "ask" && !d.toolMissing)
                click(d.mainButton)
            },
            () => waitUntil(() => shell.epicAccounts.phase === "waiting", 4000),
            () => {
                const d = shell.epicAccounts
                smoke.check("epic: from elsewhere, the dialog waits for the sign-in",
                            d.open && d.mode === "progress" && d.phase === "waiting" && d.secondButton.visible)
                // A click beside the dialog, as one that only brings the window forward from
                // Epic's own window: it lands on the scrim.
                click(shell.contentItem, 6, 6)
            },
            150,
            () => {
                const d = shell.epicAccounts
                smoke.check("epic: a click beside the dialog while Epic's window is open leaves the sign-in on ("
                            + d.phase + ")",
                            d.open && d.mode === "progress" && d.phase === "waiting")
                click(d.secondButton)
            },
            () => waitUntil(() => !shell.epicAccounts.open && shell.epicAccounts.phase === "cancelled", 4000),
            () => {
                smoke.check("epic: Cancel ends the sign-in and adds no account",
                            !shell.epicAccounts.open && shell.epicAccounts.phase === "cancelled"
                            && entries().filter(e => e.kind === "epic_account").length === s.epicBefore)
                shell.epicAccounts.add(null, false, false)
            },
            300,
            () => click(shell.epicAccounts.mainButton),
            () => waitUntil(() => shell.epicAccounts.open && shell.epicAccounts.phase === "waiting", 4000),
            // The keyboard's way out: Esc, once the dialog took the focus.
            300,
            () => backend.smokeKey(Qt.Key_Escape, 0),
            () => waitUntil(() => !shell.epicAccounts.open && shell.epicAccounts.phase === "cancelled", 4000),
            () => {
                smoke.check("epic: Esc ends the sign-in too, the page stays",
                            !shell.epicAccounts.open && shell.epicAccounts.phase === "cancelled"
                            && shell.settingsOpen)
                // The card's own wait: its Cancel ends it.
                shell.epicAccounts.add(null, true, false)
            },
            300,
            () => click(shell.epicAccounts.mainButton),
            () => waitUntil(() => epicCard() !== null && epicCard().look === "waiting", 4000),
            150,
            () => {
                const card = epicCard()
                if (card) {
                    reveal(card.cancelButton)
                    click(card.cancelButton)
                }
            },
            () => waitUntil(() => shell.epicAccounts.phase === "cancelled", 4000),
            () => {
                const card = epicCard()
                smoke.check("epic: the card's Cancel ends its sign-in and adds no account",
                            shell.epicAccounts.phase === "cancelled" && (s.epicBefore > 0 ? !card : card && card.look === "none")
                            && entries().filter(e => e.kind === "epic_account").length === s.epicBefore)
                smoke.check("epic: the daemon has both ways to sign in", backend.canEpicWays)
                shell.epicAccounts.add(null, false, false)
            },
            // ---- the two ways to sign in (protocol 1.18; the fake daemon's, src/fake_epic.rs):
            // the window way's words name Asobia's window, never Epic's or legendary's; "Sign in
            // with the browser" (by the keyboard) cancels it and starts the browser way; the page
            // button opens the daemon's page (recorded: no browser opens); a paste without the
            // code is said under the field, the field is cleared and the sign-in waits on; Epic's
            // whole page with the code signs in. A window that cannot open offers the browser way,
            // from the dialog and from the card; the card's own "Sign in with the browser" goes
            // on in the dialog.
            300,
            () => click(shell.epicAccounts.mainButton),
            () => waitUntil(() => shell.epicAccounts.phase === "waiting", 4000),
            150,
            () => {
                const d = shell.epicAccounts
                const words = d.progressText.text
                smoke.check("epic: the window way says to sign in in Asobia's window (" + words + ")",
                            d.mode === "progress" && words === qsTrId("epic.progress.waiting.body")
                            && words.indexOf("legendary") < 0)
                smoke.check("epic: while the window waits, the browser way is offered, with a name",
                            d.browserButton.visible && d.browserButton.activeFocusOnTab
                            && d.browserButton.Accessible.name === qsTrId("epic.browser"))
                // The keyboard's way to it: Tab until it has the focus, then Space.
                tabTo(() => d.browserButton.activeFocus, 6)
                smoke.check("epic: Tab reaches Sign in with the browser", d.browserButton.activeFocus)
                backend.smokeKey(Qt.Key_Space, 0)
            },
            () => waitUntil(() => shell.epicAccounts.phase === "waiting_code" && shell.epicAccounts.mode === "code", 6000),
            150,
            () => {
                const d = shell.epicAccounts
                smoke.check("epic: the browser way waits for the code, with the page to open ("
                            + d.phase + ", " + d.mode + ")",
                            d.open && d.mode === "code" && d.phase === "waiting_code"
                            && d.browserUrl === "https://example.invalid/sign-in")
                smoke.check("epic: the page button is on and named, the field is named and on the Tab path",
                            d.pageButton.visible && d.pageButton.enabled
                            && d.pageButton.Accessible.name === qsTrId("epic.code.open_page")
                            && d.codeInput.activeFocusOnTab && d.codeInput.Accessible.name === qsTrId("epic.code.label"))
                smoke.check("epic: Sign in waits for a paste", d.mainButton.visible && !d.mainButton.enabled)
                tabTo(() => d.codeInput.activeFocus, 6)
                smoke.check("epic: Tab reaches the field", d.codeInput.activeFocus)
                smoke.shot("-epic-code")
                s.openedUrl = ""
                s.keptOpener = d.openExternally
                d.openExternally = url => { s.openedUrl = url; return true }
                click(d.pageButton)
            },
            100,
            () => {
                const d = shell.epicAccounts
                d.openExternally = s.keptOpener
                smoke.check("epic: the page button opens the daemon's page (" + s.openedUrl + ")",
                            s.openedUrl === "https://example.invalid/sign-in")
                // A paste without the code, sent by Enter in the field.
                d.codeInput.forceActiveFocus(Qt.TabFocusReason)
                d.codeInput.insert(0, "hello, this is not a code")
                smoke.check("epic: Sign in is on once something is pasted", d.mainButton.enabled)
                backend.smokeKey(Qt.Key_Return, 0)
            },
            () => waitUntil(() => shell.epicAccounts.codeError !== "", 3000),
            100,
            () => {
                const d = shell.epicAccounts
                smoke.check("epic: a paste without the code is said under the field in the error colour, the sign-in waits on ("
                            + d.codeError + ")",
                            d.codeError === "epic.code_bad" && d.codeErrorText.visible
                            && Qt.colorEqual(d.codeErrorText.color, Theme.error)
                            && d.codeErrorText.text === qsTrId("epic.error.code_bad")
                            && d.phase === "waiting_code" && d.mode === "code" && d.open)
                smoke.check("epic: the field is cleared once sent, its undo history too",
                            d.codeInput.text === "" && !d.codeInput.canUndo)
                smoke.check("epic: the page button's description is only where it leads ("
                            + d.pageButton.Accessible.description + ")",
                            d.pageButton.Accessible.description === "example.invalid")
                smoke.shot("-epic-code-bad")
            },
            // The picture is taken at the next frame: the next paste waits for it.
            200,
            () => {
                const d = shell.epicAccounts
                // Epic's whole page, with the fake daemon's code in it.
                d.codeInput.insert(0, '{"warning":"Do not share this code","authorizationCode":"' + s.fakeCode + '","sid":null}')
                click(d.mainButton)
            },
            () => waitUntil(() => shell.epicAccounts.mode === "connected", 6000),
            () => {
                const d = shell.epicAccounts
                smoke.check("epic: the pasted page signs in (" + d.mode + ")",
                            d.mode === "connected" && d.codeInput.text === "" && !d.codeInput.canUndo
                            && d.codeError === "" && epicRows() === s.epicBefore + 1)
                s.browserAccount = d.signIn ? d.signIn.account : ""
                click(d.mainButton)
            },
            200,
            // Back to the accounts before (the dialogs of a sign-out were walked above).
            () => {
                if (s.browserAccount !== "")
                    backend.epicSignOut(s.browserAccount)
            },
            () => waitUntil(() => epicRows() === s.epicBefore, 4000),
            // The window that cannot open: from the dialog...
            () => {
                backend.smokeEpicWindow(false)
                shell.epicAccounts.add(null, false, false)
            },
            300,
            () => click(shell.epicAccounts.mainButton),
            () => waitUntil(() => shell.epicAccounts.mode === "unavailable", 3000),
            150,
            () => {
                const d = shell.epicAccounts
                smoke.check("epic: a window that cannot open says so and offers the browser way (" + d.mode + ")",
                            d.open && d.mode === "unavailable" && d.title === qsTrId("epic.unavailable.title")
                            && d.mainButton.visible && d.mainButton.enabled
                            && d.mainButton.Accessible.name === qsTrId("epic.browser"))
                smoke.shot("-epic-unavailable")
            },
            200,
            () => {
                const d = shell.epicAccounts
                tabTo(() => d.mainButton.activeFocus, 6)
                smoke.check("epic: Tab reaches it", d.mainButton.activeFocus)
                backend.smokeKey(Qt.Key_Return, 0)
            },
            () => waitUntil(() => shell.epicAccounts.mode === "code", 4000),
            () => {
                smoke.check("epic: the browser way starts from there",
                            shell.epicAccounts.mode === "code" && shell.epicAccounts.phase === "waiting_code")
                backend.smokeKey(Qt.Key_Escape, 0)
            },
            () => waitUntil(() => !shell.epicAccounts.open && shell.epicAccounts.phase === "cancelled", 4000),
            () => {
                smoke.check("epic: Esc ends the wait for the code",
                            !shell.epicAccounts.open && shell.epicAccounts.phase === "cancelled")
                // ...and from the card, which waits in place of the dialog.
                shell.epicAccounts.add(null, true, false)
            },
            300,
            () => click(shell.epicAccounts.mainButton),
            () => waitUntil(() => shell.epicAccounts.open && shell.epicAccounts.mode === "unavailable", 3000),
            150,
            () => {
                const d = shell.epicAccounts
                smoke.check("epic: from the card, a window that cannot open brings the dialog back with the browser way",
                            d.open && d.mode === "unavailable")
                backend.smokeEpicWindow(true)
                click(d.secondButton)
            },
            300,
            // The card's own "Sign in with the browser".
            () => {
                smoke.check("epic: Close leaves it", !shell.epicAccounts.open)
                shell.epicAccounts.add(null, true, false)
            },
            300,
            () => click(shell.epicAccounts.mainButton),
            () => waitUntil(() => epicCard() !== null && epicCard().look === "waiting"
                                  && shell.epicAccounts.phase === "waiting", 4000),
            150,
            () => {
                const card = epicCard()
                smoke.check("epic: the card offers the browser way while the window waits",
                            card !== null && card.browserButton.visible
                            && card.browserButton.Accessible.name === qsTrId("epic.browser"))
                if (card)
                    reveal(card.browserButton)
            },
            150,
            () => {
                const card = epicCard()
                if (card)
                    click(card.browserButton)
            },
            () => waitUntil(() => shell.epicAccounts.open && shell.epicAccounts.mode === "code", 6000),
            () => {
                smoke.check("epic: the card's browser way goes on in the dialog",
                            shell.epicAccounts.open && shell.epicAccounts.mode === "code")
                // The dialog goes while the sign-in waits on (as after the window came back
                // to a daemon that waits): the card brings the field back.
                shell.epicAccounts.open = false
            },
            300,
            () => {
                const card = epicCard()
                smoke.check("epic: while the browser way waits, the card offers the field again, with a name",
                            card !== null && card.look === "waiting" && shell.epicAccounts.phase === "waiting_code"
                            && card.pasteButton.visible && !card.browserButton.visible
                            && card.pasteButton.Accessible.name === qsTrId("epic.card.paste_code"))
                if (card)
                    reveal(card.pasteButton)
            },
            150,
            () => {
                const card = epicCard()
                if (card)
                    click(card.pasteButton)
            },
            () => waitUntil(() => shell.epicAccounts.open && shell.epicAccounts.mode === "code", 3000),
            () => {
                smoke.check("epic: Paste the code opens the field for the same sign-in",
                            shell.epicAccounts.open && shell.epicAccounts.mode === "code"
                            && shell.epicAccounts.phase === "waiting_code")
                click(shell.epicAccounts.secondButton)
            },
            () => waitUntil(() => !shell.epicAccounts.open && shell.epicAccounts.phase === "cancelled", 4000),
            () => {
                smoke.check("epic: its Cancel ends it and adds no account",
                            !shell.epicAccounts.open && shell.epicAccounts.phase === "cancelled"
                            && epicRows() === s.epicBefore)
                page.view.contentY = 0
            },
            300,
            // ---- the rail opens while the sheet stands beside the screen: a window just wide
            // enough for it beside the collapsed rail but not beside the expanded one. The sheet
            // grows to the whole pane on a spring, not in one frame (the author, 06.12.2026).
            () => {
                const rail = shell.navRail
                shell.width = shell.settingsSheet.fullWidth + Theme.paneFixedLarge + rail.collapsedWidth + 12
                              + (rail.expandedWidth - rail.collapsedWidth) / 2
            },
            () => waitUntil(() => !shell.settingsSheet.moving && !shell.navRail.moving, 3000),
            () => {
                const layer = shell.settingsSheet
                smoke.check("rail: the sheet stands beside the screen (" + Math.round(layer.sheet.width) + ")",
                            layer.beside && Math.abs(layer.sheet.width - layer.fullWidth) < 1)
                shell.navRail.expanded = true
            },
            40,
            () => {
                const layer = shell.settingsSheet
                smoke.check("rail: opening it, the sheet grows instead of jumping (" + Math.round(layer.sheet.width)
                            + " of " + Math.round(layer.width) + ")",
                            !layer.beside && (Theme.reducedMotion || layer.sheet.width < layer.width - 24))
            },
            () => waitUntil(() => !shell.settingsSheet.moving && !shell.navRail.moving, 3000),
            () => {
                const layer = shell.settingsSheet
                smoke.check("rail: then it takes the whole pane and covers it (" + Math.round(layer.sheet.width) + ")",
                            Math.abs(layer.sheet.width - layer.width) < 1 && layer.covers)
                shell.navRail.expanded = false
            },
            () => waitUntil(() => !shell.settingsSheet.moving && !shell.navRail.moving, 3000),
            () => {
                const layer = shell.settingsSheet
                smoke.check("rail: closing it, the sheet is beside the screen again",
                            layer.beside && Math.abs(layer.sheet.width - layer.fullWidth) < 1)
                shell.width = s.startWidth
            },
            400,
            // ---- the search
            () => { page.search.typeIntoSearch(qsTrId("settings.cache")) },
            300,
            () => {
                const cache = entryOfKind("cache")
                smoke.check("search: the cache row is found (" + page.rowCount + " rows shown)",
                            cache !== null && page.rowCount >= 1 && page.rowCount < 8)
                smoke.check("search: the match is marked in its title",
                            cache !== null && cache.match !== "" && cache.matchX <= 0)
                smoke.shot("-settings-search")
            },
            400,
            () => {
                page.search.clearSearch()
                page.search.typeIntoSearch("zzqxw")
            },
            300,
            () => {
                smoke.check("search: nothing matches, and it says so", page.nothingFound && page.rowCount === 0)
                page.search.clearSearch()
            },
            300,
            () => {
                smoke.check("search: cleared, every row is back (" + page.rowCount + ")", page.rowCount >= 18)
                // ---- a switch: a click, the daemon, a reload
                const row = entryOf("library.show_not_installed")
                s.savedCount = 0
                const total = backend.total
                smoke.check("switch: games that are not installed are shown at first",
                            row !== null && row.checked && backend.count === total)
                click(row)
            },
            400,
            () => {
                const row = entryOf("library.show_not_installed")
                smoke.check("switch: a click turns it off and the library hides those games ("
                            + backend.count + " of " + backend.total + ")",
                            row !== null && !row.checked && prefs.values["library.show_not_installed"] === false
                            && backend.count < backend.total && row.switchItem.checked === false)
                if (daemonSettings) {
                    smoke.check("switch: the daemon kept it", s.savedCount === 1 && s.lastSaved.key === "library.show_not_installed"
                                && s.lastSaved.value === false)
                    // Show the old value here without telling the daemon, then read the
                    // daemon's again: its value must come back.
                    const next = Object.assign({}, prefs.values)
                    next["library.show_not_installed"] = true
                    prefs.values = next
                    s.reloaded = false
                    backend.reloadSettings()
                    return s.waitUntil(() => s.reloaded, 5000)
                } else {
                    smoke.check("switch: without a daemon it applies but is not kept (" + prefs.lastError + ")",
                                s.savedCount === 0 && prefs.lastError !== "")
                }
            },
            300,
            () => {
                if (daemonSettings) {
                    const kept = JSON.parse(backend.settingsJson)["library.show_not_installed"]
                    smoke.check("switch: still off after a reload (the daemon's value)",
                                s.reloaded && kept === false && prefs.values["library.show_not_installed"] === false
                                && backend.count < backend.total)
                    // A change on its way wins over daemon values that arrive meanwhile (a
                    // Ctrl+T before the first load, say).
                    const before = Object.assign({}, prefs.values)
                    prefs.pending["ui.theme"] = 1
                    prefs.takeDaemonValues(Object.assign({}, before, { "ui.theme": "light" }), false)
                    smoke.check("settings: a late load does not undo a change on its way",
                                prefs.values["ui.theme"] === before["ui.theme"] && Theme.dark)
                    prefs.pending["ui.theme"] = 0
                    prefs.confirmed = JSON.parse(backend.settingsJson)
                }
                prefs.set("library.show_not_installed", true)
            },
            300,
            () => {
                smoke.check("switch: on again, every game back", backend.count === backend.total)
                // ---- the theme, by a click on its choice
                const theme = entryOf("ui.theme")
                smoke.check("theme: system at first, dark here", prefs.values["ui.theme"] === "system" && Theme.dark)
                const light = theme.choiceItem.segmentAt(1)
                click(light)
            },
            700,
            () => {
                smoke.check("theme: Light applies at once", prefs.values["ui.theme"] === "light" && !Theme.dark
                            && Qt.colorEqual(shell.windowFrame.background, Theme.surfaceContainer))
                smoke.shot("-settings-light")
            },
            400,
            () => { prefs.set("ui.theme", "system") },
            700,
            // ---- the trailer quality (protocol 1.10), in the trailers' section
            () => page.goToSection(2),
            900,
            () => {
                const row = entryOf("trailers.quality")
                if (!backend.canTrailerQuality) {
                    smoke.check("quality: no quality row without a daemon that takes one", row === null)
                    return
                }
                smoke.check("quality: the trailers' section has its quality row, 480p, 720p and 1080p, 720p at first, "
                            + "its words say 1080p takes more space",
                            row !== null && row.kind === "choice" && row.choiceItem.options.length === 3
                            && row.choiceItem.current === 1 && row.choiceItem.segmentAt(2).Accessible.name === "1080p"
                            && row.supporting === qsTrId("settings.trailers.quality.body")
                            && row.choiceItem.Accessible.name === qsTrId("settings.trailers.quality"))
                smoke.shot("-settings-quality")
                s.savedCount = 0
                click(row.choiceItem.segmentAt(2))
            },
            500,
            () => {
                const row = entryOf("trailers.quality")
                if (!backend.canTrailerQuality)
                    return
                smoke.check("quality: a click picks 1080p" + (daemonSettings ? ", and the daemon keeps it" : ""),
                            prefs.values["trailers.quality"] === "1080" && row.choiceItem.current === 2
                            && (!daemonSettings || (s.savedCount === 1 && s.lastSaved.key === "trailers.quality"
                                                    && s.lastSaved.value === "1080")))
                prefs.set("trailers.quality", "720")
            },
            300,
            // ---- the trailers' volume: one for every trailer, kept by the daemon
            () => {
                const viewer = shell.mediaViewer
                smoke.check("volume: the viewer starts at the setting's volume, sound on",
                            prefs.values["trailers.volume"] === 100 && prefs.values["trailers.muted"] === false
                            && viewer.volume === 1 && !viewer.muted)
                s.savedCount = 0
                // A drag of the volume bar, as a trailer's controls say it: many steps, one save
                // once the hand rests (a change sent would be on its way at once: `pending`).
                for (const v of [0.9, 0.7, 0.5, 0.35])
                    viewer.pickSound(false, v)
                viewer.pickSound(true, 0.35)
                smoke.check("volume: nothing is sent while the hand moves",
                            !(prefs.pending["trailers.volume"] > 0) && !(prefs.pending["trailers.muted"] > 0)
                            && prefs.values["trailers.volume"] === 100)
                // A settings value that arrives meanwhile does not undo the hand's.
                prefs.takeDaemonValues(Object.assign({}, prefs.values, { "trailers.volume": 70 }), false)
                smoke.check("volume: a settings value that arrives meanwhile does not undo the hand",
                            viewer.volume === 0.35 && viewer.muted)
            },
            Theme.soundKeepDelay + 400,
            () => {
                const viewer = shell.mediaViewer
                smoke.check("volume: kept once the hand rests (" + prefs.values["trailers.volume"] + ", "
                            + s.savedCount + " saved)"
                            + (daemonSettings ? ", and the daemon keeps it" : ""),
                            prefs.values["trailers.volume"] === 35 && prefs.values["trailers.muted"] === true
                            && viewer.volume === 0.35 && viewer.muted
                            && (!daemonSettings || (s.savedCount === 2
                                                      && prefs.confirmed["trailers.volume"] === 35
                                                      && prefs.confirmed["trailers.muted"] === true)))
                // A value from the settings (a reload, say) reaches the viewer.
                prefs.set("trailers.volume", 80)
                prefs.set("trailers.muted", false)
            },
            300,
            () => {
                const viewer = shell.mediaViewer
                smoke.check("volume: the settings' value reaches the viewer",
                            viewer.volume === 0.8 && !viewer.muted)
                prefs.set("trailers.volume", 100)
            },
            300,
            // Back to the top for what follows.
            () => page.goToSection(0),
            900,
            () => {
                smoke.check("theme: back to the system's (dark)", Theme.dark)
                // ---- the colour source: the game's, or a colour of one's own
                const row = entryOf("ui.color_source")
                smoke.check("colour: the picker offers the game or one's own, cover at first",
                            row !== null && row.kind === "color" && prefs.values["ui.color_source"] === "cover"
                            && !row.belowShown
                            && prefs.values["ui.color_seed"] === backend.seedScheme("").split(",")[0])
                click(row.choiceItem.segmentAt(1))
            },
            500,
            () => {
                const row = entryOf("ui.color_source")
                const idle = backend.seedScheme("").split(",")[0]
                s.checkColourMath()
                if (smoke.fake === "hostile") {
                    // This daemon refuses the change: it is taken back on screen.
                    smoke.check("colour: a change the daemon refuses is taken back ("
                                + prefs.values["ui.color_source"] + ", " + prefs.lastError + ")",
                                prefs.values["ui.color_source"] === "cover" && prefs.lastError === "settings.not_saved"
                                && !row.belowShown)
                } else {
                    const picker = row.colourPicker
                    smoke.check("colour: My colour opens the picker on the idle colour (" + Theme.sourceColor
                                + ", " + picker.hex + ")",
                                prefs.values["ui.color_source"] === "custom" && row.belowShown
                                && Theme.sourceColor === idle && picker.hex === idle && picker.code.text === idle)
                    smoke.check("colour: the square, the hue bar and the code are tab stops with names",
                                picker.square.activeFocusOnTab && picker.hueBar.activeFocusOnTab
                                && picker.code.activeFocusOnTab
                                && picker.square.Accessible.name.indexOf(idle) >= 0
                                && picker.hueBar.Accessible.name.indexOf(idle) >= 0)
                    s.measureSchemes()
                    const strip = picker.swatches
                    smoke.check("colour: twelve quick picks, each named for its colour",
                                strip.count === 12 && strip.itemAt(0) !== null
                                && strip.itemAt(0).modelData.name !== "" && strip.itemAt(2).chosen === false)
                    // A click on a quick pick: the seed goes to the daemon and the window wears it.
                    s.pickedSeed = strip.seeds[2].value
                    click(strip.itemAt(2))
                }
            },
            500,
            () => {
                if (s.pickedSeed === "")
                    return
                const picker = entryOf("ui.color_source").colourPicker
                const strip = picker.swatches
                smoke.check("colour: a quick pick sets the seed (" + prefs.values["ui.color_seed"] + ")",
                            prefs.values["ui.color_seed"] === s.pickedSeed && Theme.sourceColor === s.pickedSeed
                            && strip.itemAt(2).chosen && picker.hex === s.pickedSeed && picker.code.text === s.pickedSeed)
                smoke.check("colour: the quick picks are one tab stop, the chosen one",
                            strip.itemAt(2).activeFocusOnTab && !strip.itemAt(0).activeFocusOnTab)
                // The keyboard: the arrows walk the quick picks, Enter picks.
                strip.itemAt(0).forceActiveFocus()
                backend.smokeKey(Qt.Key_Right, 0)
            },
            300,
            () => {
                if (s.pickedSeed === "")
                    return
                const strip = entryOf("ui.color_source").colourPicker.swatches
                smoke.shot("-colour-swatches")
                smoke.check("colour: the arrows walk the quick picks", strip.itemAt(1).activeFocus)
                backend.smokeKey(Qt.Key_Enter, 0)
            },
            400,
            () => {
                if (s.pickedSeed === "")
                    return
                const next = page.seedColours[1].value
                smoke.check("colour: Enter picks the quick pick it is on (" + prefs.values["ui.color_seed"] + ")",
                            prefs.values["ui.color_seed"] === next && Theme.sourceColor === next)
                // ---- the code: typed (any case, with or without "#"), then Enter
                const code = entryOf("ui.color_source").colourPicker.code
                code.forceActiveFocus()
                code.text = "7A2FA0"
                backend.smokeKey(Qt.Key_Return, 0)
            },
            400,
            () => {
                if (s.pickedSeed === "")
                    return
                const picker = entryOf("ui.color_source").colourPicker
                smoke.check("colour: a typed code sets the seed (" + prefs.values["ui.color_seed"] + ", "
                            + picker.code.text + ")",
                            prefs.values["ui.color_seed"] === "#7a2fa0" && Theme.sourceColor === "#7a2fa0"
                            && picker.hex === "#7a2fa0" && picker.code.text === "#7a2fa0" && !picker.invalid)
                picker.code.text = "#F80"
                backend.smokeKey(Qt.Key_Return, 0)
            },
            400,
            () => {
                if (s.pickedSeed === "")
                    return
                const picker = entryOf("ui.color_source").colourPicker
                smoke.check("colour: a three-digit code is read too (" + prefs.values["ui.color_seed"] + ")",
                            prefs.values["ui.color_seed"] === "#ff8800" && Theme.sourceColor === "#ff8800"
                            && picker.code.text === "#ff8800")
                picker.code.text = "zz12"
                backend.smokeKey(Qt.Key_Return, 0)
            },
            300,
            () => {
                if (s.pickedSeed === "")
                    return
                const picker = entryOf("ui.color_source").colourPicker
                smoke.check("colour: a code that is not a colour is refused, calmly (" + prefs.values["ui.color_seed"] + ")",
                            picker.invalid && prefs.values["ui.color_seed"] === "#ff8800" && Theme.sourceColor === "#ff8800"
                            && picker.hex === "#ff8800" && picker.code.text === "zz12")
                smoke.shot("-colour-invalid")
            },
            400,
            () => {
                if (s.pickedSeed === "")
                    return
                const picker = entryOf("ui.color_source").colourPicker
                // ---- the square by the keys: Left, Shift+Left (ten times as far), Down
                s.colourBefore = { sat: picker.sat, val: picker.val, hue: picker.hue, x: picker.squareHandle.x }
                picker.square.forceActiveFocus()
                backend.smokeKey(Qt.Key_Left, 0)
                backend.smokeKey(Qt.Key_Left, Qt.ShiftModifier)
                backend.smokeKey(Qt.Key_Down, 0)
            },
            900,
            () => {
                if (s.pickedSeed === "")
                    return
                const picker = entryOf("ui.color_source").colourPicker
                const b = s.colourBefore
                smoke.check("colour: the arrows move the square's handle (" + b.sat.toFixed(3) + " to "
                            + picker.sat.toFixed(3) + ", " + Math.round(b.x) + " to "
                            + Math.round(picker.squareHandle.x) + " px)",
                            Math.abs(b.sat - 0.11 - picker.sat) < 0.002 && Math.abs(b.val - 0.01 - picker.val) < 0.002
                            && picker.squareHandle.x < b.x - 10 && !picker.invalid && picker.code.text === picker.hex)
                smoke.check("colour: and the colour they stepped to is kept (" + prefs.values["ui.color_seed"] + ")",
                            prefs.values["ui.color_seed"] === picker.hex && Theme.sourceColor === picker.hex
                            && picker.hex !== "#ff8800")
                // ---- the hue bar by the keys
                s.colourBefore = { sat: picker.sat, val: picker.val, hue: picker.hue, x: 0 }
                picker.hueBar.forceActiveFocus()
                backend.smokeKey(Qt.Key_Right, Qt.ShiftModifier)
            },
            900,
            () => {
                if (s.pickedSeed === "")
                    return
                const picker = entryOf("ui.color_source").colourPicker
                const b = s.colourBefore
                smoke.check("colour: Shift+Right turns the hue 15 degrees (" + Math.round(b.hue * 360) + " to "
                            + Math.round(picker.hue * 360) + "), and it is kept",
                            Math.abs(picker.hue - b.hue - 15 / 360) < 0.001
                            && picker.hueBar.value === Math.round(picker.hue * 360)
                            && prefs.values["ui.color_seed"] === picker.hex && Theme.sourceColor === picker.hex)
                // ---- the pointer: a press in the square and a drag across it
                const sq = picker.square
                const from = sq.mapToItem(null, sq.width * 0.25, sq.height * 0.25)
                const to = sq.mapToItem(null, sq.width * 0.75, sq.height * 0.5)
                s.savedCount = 0
                backend.smokePointer(0, from.x, from.y)
                backend.smokePointer(1, from.x, from.y)
                for (let i = 1; i <= 8; i++)
                    backend.smokePointer(3, from.x + (to.x - from.x) * i / 8, from.y + (to.y - from.y) * i / 8)
            },
            200,
            () => {
                if (s.pickedSeed === "")
                    return
                const picker = entryOf("ui.color_source").colourPicker
                s.dragHex = picker.hex
                // The hand has rested longer than Theme.pickerRestDelay: the window wears it.
                smoke.check("colour: a drag in the square moves the colour and the window wears it once the hand rests, "
                            + "kept only on letting go (" + picker.hex + ", " + Theme.sourceColor + ", "
                            + s.savedCount + " kept)",
                            Math.abs(picker.sat - 0.75) < 0.02 && Math.abs(picker.val - 0.5) < 0.02 && picker.dragging
                            && Theme.sourceColor === picker.hex && prefs.values["ui.color_seed"] !== picker.hex
                            && s.savedCount === 0)
                const sq = picker.square
                const to = sq.mapToItem(null, sq.width * 0.75, sq.height * 0.5)
                backend.smokePointer(2, to.x, to.y)
            },
            500,
            () => {
                if (s.pickedSeed === "")
                    return
                const picker = entryOf("ui.color_source").colourPicker
                smoke.check("colour: letting go keeps it (" + prefs.values["ui.color_seed"] + ")",
                            !picker.dragging && prefs.values["ui.color_seed"] === s.dragHex
                            && Theme.sourceColor === s.dragHex && picker.code.text === s.dragHex)
                smoke.shot("-colour-picker")
            },
            400,
            () => {
                if (s.pickedSeed === "")
                    return
                // ---- "before": back to the colour the picker opened on
                click(entryOf("ui.color_source").colourPicker.beforeSwatch)
            },
            500,
            () => {
                if (s.pickedSeed === "")
                    return
                const picker = entryOf("ui.color_source").colourPicker
                smoke.check("colour: Before takes the colour back (" + picker.before + ")",
                            picker.hex === picker.before && prefs.values["ui.color_seed"] === picker.before
                            && Theme.sourceColor === picker.before && !picker.beforeSwatch.activeFocusOnTab)
                // The light theme, with a colour of its own, for the eyes.
                prefs.set("ui.theme", "light")
                picker.code.forceActiveFocus()
                picker.code.text = "#2f9e8f"
                backend.smokeKey(Qt.Key_Return, 0)
                picker.square.forceActiveFocus()
            },
            1200,
            () => {
                if (s.pickedSeed === "")
                    return
                smoke.check("colour: the light theme wears it too (" + Theme.sourceColor + ")",
                            !Theme.dark && Theme.sourceColor === "#2f9e8f")
                smoke.shot("-colour-picker-light")
            },
            400,
            () => {
                if (s.pickedSeed === "")
                    return
                prefs.set("ui.theme", "system")
            },
            700,
            () => {
                if (s.pickedSeed === "")
                    return
                // Narrow: the picker stacks.
                shell.width = 1000
            },
            600,
            () => {
                if (s.pickedSeed === "")
                    return
                const picker = entryOf("ui.color_source").colourPicker
                smoke.check("colour: at the narrowest window the picker still stands beside itself and fits ("
                            + Math.round(picker.width) + " px)",
                            picker.wide && picker.square.width + picker.gap + picker.swatches.width <= picker.width + 0.5)
                // Narrower than any window today (a wider rail, a larger text later): it stacks.
                picker.width = 420
            },
            700,
            () => {
                if (s.pickedSeed === "")
                    return
                const picker = entryOf("ui.color_source").colourPicker
                smoke.check("colour: a narrow picker stacks: the square, the bar, then the rest under them",
                            !picker.wide && picker.square.width === 420 && picker.swatches.width <= 420
                            && picker.beforeSwatch.mapToItem(picker, 0, 0).y > picker.hueBar.y + picker.hueBar.height)
                smoke.shot("-colour-picker-narrow")
            },
            400,
            () => {
                if (s.pickedSeed === "")
                    return
                const picker = entryOf("ui.color_source").colourPicker
                picker.width = Qt.binding(() => picker.parent.width)
                shell.width = s.startWidth
            },
            500,
            () => { prefs.set("ui.color_source", "cover") },
            500,
            () => {
                const idle = backend.seedScheme("").split(",")[0]
                smoke.check("colour: the game's colours again (" + Theme.sourceColor + ")",
                            shell.tintId === "" ? Theme.sourceColor === idle : Theme.sourceColor !== s.pickedSeed)
                prefs.set("ui.color_seed", idle)
                // Monograms of names that start with more than one code unit.
                const flag = "\ud83c\uddef\ud83c\uddf5", family = "\ud83d\udc69\u200d\ud83d\udc67"
                const letters = [page.firstLetter("kitsune"), page.firstLetter(flag + " jp"),
                                 page.firstLetter(family + " fam"), page.firstLetter("e\u0301mile"),
                                 page.firstLetter("\ud83d\ude00x")]
                smoke.check("monogram: whole letters, flags and emoji (" + letters.map(l => l.length).join(" ") + ")",
                            letters[0] === "K" && letters[1] === flag && letters[2] === family
                            && letters[3] === "E\u0301" && letters[4] === "\ud83d\ude00")
                // ---- the language: the row opens a dialog with every language
                s.titleBefore = qsTrId("nav.settings")
                s.monthBefore = s.monthWitness
                const lang = entryOf("ui.language")
                smoke.check("language: the row shows the current one (" + lang.languageButton.label + ")",
                            lang !== null && lang.kind === "language"
                            && lang.languageButton.label === page.languages[0].label)
                click(lang.languageButton)
            },
            500,
            () => {
                const sheet = shell.languageSheet
                smoke.shot("-language")
                smoke.check("language: the dialog opens with the search and System first",
                            sheet.open && sheet.search.searching && page.languages[0].value === "system")
                sheet.search.typeIntoSearch("zzz")
            },
            300,
            () => {
                const sheet = shell.languageSheet
                smoke.check("language: a search nothing fits leaves none (" + sheet.shownLanguages.length + ")",
                            sheet.shownLanguages.length === 0)
                sheet.search.clearSearch()
                sheet.search.typeIntoSearch(startLanguage === "ru" ? "eng" : "рус")
            },
            300,
            () => {
                const sheet = shell.languageSheet
                smoke.check("language: the search finds the one language (" + sheet.shownLanguages.length + ")",
                            sheet.shownLanguages.length === 1)
                sheet.search.clearSearch()
                sheet.search.focusSearch()
                backend.smokeKey(Qt.Key_Down, 0)
            },
            300,
            () => {
                const sheet = shell.languageSheet
                smoke.check("language: Down leaves the search for the list",
                            sheet.list.activeFocus && sheet.list.cursor === 0)
                for (let i = 0; i < (startLanguage === "ru" ? 1 : 2); i++)
                    backend.smokeKey(Qt.Key_Down, 0)
                backend.smokeKey(Qt.Key_Enter, 0)
            },
            400,
            () => {
                const sheet = shell.languageSheet
                const picked = startLanguage === "ru" ? "en" : "ru"
                const lang = entryOf("ui.language")
                smoke.check("language: Enter picks it, the dialog closes and the words change live",
                            !sheet.open && prefs.values["ui.language"] === picked
                            && qsTrId("nav.settings") !== s.titleBefore)
                smoke.check("language: month names in bindings follow the switch (" + s.monthBefore + " -> "
                            + s.monthWitness + ")",
                            s.monthWitness === Qt.locale(picked).standaloneMonthName(8, Locale.ShortFormat)
                            && s.monthWitness !== s.monthBefore)
                smoke.check("language: the focus is back on the row, showing the choice",
                            lang !== null && lang.languageButton.activeFocus
                            && lang.languageButton.label === (picked === "ru" ? "Русский" : "English"))
                prefs.set("ui.language", "system")
            },
            400,
            () => {
                smoke.check("language: back to the start language", qsTrId("nav.settings") === s.titleBefore
                            && s.monthWitness === s.monthBefore)
                click(entryOf("ui.language").languageButton)
            },
            400,
            () => { backend.smokeKey(Qt.Key_Escape, 0) },
            300,
            () => {
                smoke.check("language: Esc closes the dialog without a choice, the page stays",
                            !shell.languageSheet.open && shell.settingsOpen && prefs.values["ui.language"] === "system")
                // ---- the keyboard
                page.view.contentY = 0
                if (page.wide) {
                    page.nav.forceActiveFocus()
                    backend.smokeKey(Qt.Key_Down, 0)
                }
            },
            700,
            () => {
                if (page.wide)
                    smoke.check("keyboard: Down in the list goes to the next section and scrolls there ("
                                + Math.round(page.view.contentY) + " px)",
                                page.current === 1 && page.view.contentY > 40 && Theme.keyboard)
                page.view.contentY = 0
                page.focusStart()
                let found = null
                for (let i = 0; i < 40 && !found; i++) {
                    backend.smokeKey(Qt.Key_Tab, 0)
                    const f = shell.activeFocusItem
                    if (f && f.toggle === true && f.row && f.row.key)
                        found = f
                }
                s.keyRow = found
                smoke.check("keyboard: Tab reaches a switch (" + (found ? found.row.key : "none") + ")", found !== null)
                if (found) {
                    s.keyBefore = found.checked
                    backend.smokeKey(Qt.Key_Space, 0)
                }
            },
            300,
            () => {
                const row = s.keyRow
                smoke.check("keyboard: Space toggles it", row !== null && row.checked !== s.keyBefore)
                if (row)
                    backend.smokeKey(Qt.Key_Space, 0)
            },
            300,
            () => {
                const row = s.keyRow
                smoke.check("keyboard: and back", row !== null && row.checked === s.keyBefore)
                // ---- the trailer cache: Clear asks first
                page.goToSection(2)
            },
            900,
            () => { click(entryOfKind("cache").clearButtonItem) },
            600,
            () => {
                const cache = entryOfKind("cache")
                smoke.check("cache: Clear asks first, inside the row", page.confirmClear && cache.belowShown
                            && cache.keepButtonItem.activeFocus && page.cacheBytes > 0)
                smoke.shot("-settings-confirm")
                backend.smokeKey(Qt.Key_Escape, 0)
            },
            500,
            () => {
                smoke.check("cache: Esc keeps it, the page stays", !page.confirmClear && shell.settingsOpen && page.cacheBytes > 0)
                click(entryOfKind("cache").clearButtonItem)
            },
            600,
            () => { click(entryOfKind("cache").deleteButtonItem) },
            700,
            () => {
                smoke.check("cache: Delete clears it (" + page.cacheBytes + " bytes left)",
                            page.cacheBytes === 0 && !page.confirmClear && !entryOfKind("cache").clearButtonItem.enabled)
                // ---- narrow: one column
                shell.width = 1000
            },
            600,
            () => {
                smoke.check("narrow: one column, no list of sections (pane " + Math.round(page.width) + " px)",
                            !page.wide && page.contentX === page.side && page.contentWidth <= page.width - 2 * page.side + 0.5)
                const lang = entryOf("ui.language")
                smoke.check("narrow: every row fits the column",
                            entries().every(e => e.width <= page.contentWidth + 0.5)
                            && lang !== null && lang.languageButton.x + lang.languageButton.width <= lang.width + 0.5)
                smoke.shot("-settings-narrow")
            },
            400,
            () => {
                shell.width = s.startWidth
                page.goToSection(4)
            },
            1000,
            () => { smoke.shot("-settings-about") },
            400,
            // ---- leaving: Esc, the rail
            () => { backend.smokeKey(Qt.Key_Escape, 0) },
            500,
            () => {
                smoke.check("leave: Esc goes back to the library", !shell.settingsOpen && shell.destination === 0)
                click(railButton("settings"))
            },
            400,
            () => {
                smoke.check("leave: open again", shell.settingsOpen)
                click(shell.navRail.destinationItem(0))
            },
            500,
            () => {
                smoke.check("leave: the rail's library button goes back", !shell.settingsOpen && shell.destination === 0
                            && shell.libraryView.visible)
                s.cycles = 0
                gc()
                s.memBefore = backend.smokeMemoryMb()
                cycler.start()
                return "wait"
            },
            () => {
                gc()
                const after = backend.smokeMemoryMb()
                smoke.check("memory: twenty openings of the page, " + s.memBefore.toFixed(1) + " to "
                            + after.toFixed(1) + " MB", after - s.memBefore < 12)
                shell.openSettings()
            },
            1500,
            () => { s.frames = 0 },
            1500,
            () => {
                smoke.check("idle: the open page renders nothing while it rests (" + s.frames + " frames in 1.5 s)",
                            s.frames <= 3)
                shell.closeSettings()
            },
            400,
            () => smoke.finish()
        ]
        next()
    }
    // The colour picker's walk: where the handles stood before a step, the colour a drag left.
    property var colourBefore: null
    property string dragHex: ""
    // The colour helper (Colours.qml): codes read, written and read back the same.
    function checkColourMath() {
        const codes = page.seedColours.map(c => c.value).concat(["#000000", "#ffffff", "#808080", "#ff0000",
                                                                  "#00ff00", "#0000ff", "#7a2fa0", "#010203"])
        const back = codes.filter(c => {
            const hsv = Colours.hexToHsv(c)
            return Colours.hsvToHex(hsv.h, hsv.s, hsv.v) !== c
        })
        smoke.check("colour math: every code survives the handles (" + (back.join(" ") || "all " + codes.length) + ")",
                    back.length === 0)
        smoke.check("colour math: HSV to a code",
                    Colours.hsvToHex(0, 1, 1) === "#ff0000" && Colours.hsvToHex(1 / 3, 1, 1) === "#00ff00"
                    && Colours.hsvToHex(2 / 3, 1, 0.5) === "#000080" && Colours.hsvToHex(1, 1, 1) === "#ff0000"
                    && Colours.hsvToHex(0.5, 0, 1) === "#ffffff")
        const read = ["#ABC", "abc123", " #F80 ", "#12345", "zz", "#ff88001", "", "#gg0000", "##ff8800"]
                     .map(t => Colours.normalise(t))
        smoke.check("colour math: codes with or without #, three or six digits, the rest refused ("
                    + read.join(",") + ")",
                    read.join(",") === "#aabbcc,#abc123,#ff8800,,,,,,")
    }
    // What a new scheme costs: the scheme from Rust, and with the start of the blend the
    // window makes towards it (the whole re-tint of the window costs more: ASOBIA_BENCH=picker).
    function measureSchemes() {
        const n = 40
        let t = Date.now()
        for (let i = 0; i < n; i++)
            backend.seedScheme(Colours.hsvToHex(i / n, 0.7, 0.6))
        const build = (Date.now() - t) / n
        t = Date.now()
        for (let i = 0; i < n; i++)
            Theme.setScheme(backend.seedScheme(Colours.hsvToHex(i / n, 0.7, 0.6)), true)
        const wear = (Date.now() - t) / n
        Theme.setScheme(backend.seedScheme(prefs.colourSeed), false)
        smoke.check("colour: a scheme takes " + build.toFixed(2) + " ms, with the blend's start "
                    + wear.toFixed(2) + " ms (a frame at 165 Hz is 6 ms)", wear < 6)
    }
    property string titleBefore: ""
    property var keyRow: null
    property bool keyBefore: false
    // The seed colour a quick pick click picked ("" in the hostile scenario, which refuses the
    // colour source and so never shows the picker).
    property string pickedSeed: ""
    property int cycles: 0

    // Twenty openings and closings, one every few frames.
    Timer {
        id: cycler
        interval: 160
        repeat: true
        onTriggered: {
            if (s.shell.settingsOpen) {
                s.shell.closeSettings()
                s.cycles += 1
                if (s.cycles >= 20) {
                    stop()
                    Qt.callLater(s.next)
                }
            } else {
                s.shell.openSettings()
            }
        }
    }

    // Holds the walk until `condition` holds (checked every 50 ms), at most `ms`.
    function waitUntil(condition, ms) {
        poll.condition = condition
        poll.deadline = Date.now() + ms
        poll.start()
        return "wait"
    }
    Timer {
        id: poll
        property var condition: null
        property real deadline: 0
        interval: 50
        repeat: true
        onTriggered: {
            if (condition() || Date.now() > deadline) {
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
            if (step() === "wait")
                return
        }
    }
    Timer {
        id: pause
        onTriggered: s.next()
    }
}
