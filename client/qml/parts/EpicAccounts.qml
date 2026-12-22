pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The Epic accounts' dialogs (protocol 1.17, docs/spec/legendary.md), hosted by the shell over
// the whole window and opened from the settings' Epic card (parts/EpicCard.qml) and its
// "Epic accounts" rows (parts/SettingsEntry.qml), or from a game's "Connect Epic":
//
//   Connect or Add             -> "ask", the consent: "Connect Epic?", Epic's page in a
//        window of Asobia's, the password never seen, only the sign-in kept, "How it works"
//        (About, Other people's programs); with legendary not here yet also what it is
//        (version, licence, the source of exactly that version) and that Epic sees it as its
//        own launcher; Open Epic sign-in / Cancel
//   from the settings' card    -> the card waits, then gives way to the account row: the dialog
//        closes once the sign-in started
//   Open Epic sign-in          -> "progress": downloading legendary, then waiting while
//        Asobia's sign-in window is open (Epic's page in it; the window is not Epic's and is
//        named after no store), then reading; Cancel or Esc (a click on the scrim does
//        nothing here: it may only bring this window forward from the sign-in window)
//   Sign in with the browser   -> (protocol 1.18, `backend.canEpicWays`) the window way is
//        cancelled and the browser way starts: "code", 1) Open the sign-in page (the system
//        browser, `browserUrl`), 2) paste the code Epic shows (or its whole page), Sign in;
//        a paste with no code says so under the field and the sign-in keeps waiting
//   window unavailable         -> "unavailable": the sign-in window could not open (no
//        WebView2, say); why, and the browser way at once
//   done                       -> "connected": the account's picture (its letter for now),
//        its name, how many games it has and how many are installed; Done
//   failed                     -> "failed": why, in the window's words; Try again / Close;
//        a window way that ended without a code also offers the browser way
//   the card's "Paste the code" -> "code" again for the browser way that waits (after the
//        window came back, say), without a new sign-in
//   Sign out                   -> "sign_out": the question first; Sign out / Cancel
//
// The steps come from the daemon's state (`backend.epicState`), never guessed here. No token
// passes through the window. The browser way's paste is a secret for a few minutes: it lives
// only in the field, goes to the daemon on Sign in (`backend.epicSignInCode`) and the field
// is cleared at once, its undo history too (`forgetCode`); it is never kept in a property or
// logged.
ModalDialog {
    id: dialog

    required property var shell
    required property var backend

    // What the dialog shows:
    //   "ask"          the consent before a sign-in (and what legendary is, while it is not here)
    //   "progress"     downloading legendary, Asobia's sign-in window open, or reading
    //   "code"         the browser way: the page to open and the field for the code
    //   "unavailable"  the sign-in window cannot open here; the browser way instead
    //   "connected"    the account that signed in
    //   "failed"       why the sign-in did not work
    //   "sign_out"     the question before a sign-out
    property string mode: "ask"
    // The account signed in again, or signed out ("" for a new one).
    property string account: ""
    // The account's name, for the question before a sign-out and the title of a sign-in again.
    property string accountName: ""
    // The error of a failed sign-in (`epic.*`).
    property string errorKind: ""
    // The sign-in was asked for and the daemon did not answer yet; a Cancel meanwhile is sent
    // once it answered (sent before, it would reach a daemon with no sign-in to cancel).
    property bool starting: false
    property bool cancelLater: false
    // The settings' card shows the wait itself: the dialog closes once the sign-in started.
    property bool inline: false
    // A sign-in this dialog started is on its way (also after an inline close).
    property bool connecting: false
    // Opened from a game's "Connect Epic": once connected the dialog closes at once and the
    // shell asks the game's Download question (`connected`).
    property bool forGame: false
    // A sign-in this dialog started ended with an account.
    signal connected()

    // How the sign-in this dialog follows gets its code: "window" (Asobia's sign-in window)
    // or "browser" (the system browser and a pasted code; protocol 1.18).
    property string way: "window"
    // The window way was cancelled to start the browser way, which starts once the daemon
    // says the window way ended.
    property bool switching: false
    // A paste was sent and the daemon did not answer yet.
    property bool codeSending: false
    // Why the last paste was refused (`epic.code_bad`, ...), "" when it was not.
    property string codeError: ""
    // The daemon has the browser way.
    readonly property bool canBrowser: backend.canEpicWays
    // The page the browser way opens: only a plain https address the daemon sent.
    readonly property string browserUrl: {
        const url = signIn && phase === "waiting_code" ? signIn.browserUrl || "" : ""
        return url.indexOf("https://") === 0 ? url : ""
    }
    // How a page opens in the system browser (the smoke test puts a recorder in its place:
    // it never opens a browser).
    property var openExternally: url => Qt.openUrlExternally(url)

    readonly property var epic: {
        try {
            return JSON.parse(backend.epicState)
        } catch (e) {
            return {}
        }
    }
    readonly property var tool: epic.tool || ({})
    readonly property var signIn: epic.signIn || null
    readonly property string phase: signIn ? signIn.state : ""
    // The account the last sign-in ended with.
    readonly property var signedAccount: {
        if (!signIn || signIn.account === "")
            return null
        return (dialog.epic.accounts || []).find(a => a.account === signIn.account) || null
    }
    readonly property real downloaded: tool.size > 0 && signIn ? Math.min(1, signIn.done / tool.size) : -1

    // ---- what the shell calls
    // A new account: the consent first, always. `from` gets the focus back; `inlineCard` when
    // the settings' card waits in place of the dialog; `game` when a game's "Connect Epic".
    function add(from, inlineCard, game) {
        account = ""
        accountName = ""
        returnFocus = from
        inline = inlineCard === true
        forGame = game === true
        show("ask")
    }
    readonly property bool toolMissing: tool.state === "missing" || tool.state === "bad"

    function signInAgain(key, name, from) {
        account = key
        accountName = name
        returnFocus = from
        inline = false
        forGame = false
        if (toolMissing)
            show("ask")
        else
            begin(false)
    }
    function signOut(key, name, from) {
        account = key
        accountName = name
        returnFocus = from
        show("sign_out")
    }

    function show(next) {
        mode = next
        open = true
    }
    // Starts a sign-in the way asked for ("window" when not given). The browser way always
    // shows in the dialog: the card has no field for the code.
    function begin(getTool, wayAsked) {
        errorKind = ""
        codeError = ""
        codeSending = false
        switching = false
        way = wayAsked === "browser" ? "browser" : "window"
        starting = true
        cancelLater = false
        connecting = true
        if (way === "browser")
            inline = false
        if (inline) {
            open = false
            //% "Waiting for you to sign in to Epic in the Asobia window"
            Accessible.announce(qsTrId("epic.card.waiting"))
        } else {
            show("progress")
        }
        backend.epicSignIn(getTool, account, way)
    }
    // "Sign in with the browser": a window way on its way is cancelled first (the daemon
    // runs one sign-in at a time), and the browser way starts once it ended (onPhaseChanged).
    // `from` gets the focus back when the dialog closes (the card's button).
    function useBrowser(from) {
        if (from)
            returnFocus = from
        inline = false
        const running = ["downloading", "waiting"].indexOf(phase) >= 0
        if (!running && !starting) {
            begin(toolMissing, "browser")
            return
        }
        way = "browser"
        codeError = ""
        switching = true
        connecting = true
        show("progress")
        if (starting)
            cancelLater = true
        else
            backend.epicSignInCancel()
    }
    // Sends the field's text as the code and clears the field at once: the text is in no
    // property of the dialog and goes nowhere else.
    function sendCode() {
        if (codeSending || phase !== "waiting_code" || codeInput.text.trim() === "")
            return
        codeSending = true
        codeError = ""
        const text = codeInput.text
        forgetCode()
        backend.epicSignInCode(text)
    }
    // Empties the field and its undo history. `clear()` is an edit Ctrl+Z takes back (the
    // code would come back), and setting the text it already has does nothing; a new text
    // drops the history, so an empty field gets a space first.
    function forgetCode() {
        if (codeInput.text === "")
            codeInput.text = " "
        codeInput.text = ""
    }
    // The card's "Paste the code": the field again for the browser way that waits for a code
    // (the dialog went, the window came back); no new sign-in starts. `from` gets the focus
    // back when the dialog closes.
    function showCode(from) {
        if (phase !== "waiting_code")
            return
        returnFocus = from
        inline = false
        way = "browser"
        switching = false
        connecting = true
        codeError = ""
        codeSending = false
        show("code")
        Qt.callLater(focusFirst)
    }
    function openPage() {
        if (browserUrl !== "")
            openExternally(browserUrl)
    }
    // "How it works": the settings at About, where the programs Asobia runs are listed.
    function showHow() {
        open = false
        shell.openSettings()
        Qt.callLater(() => {
            const page = shell.settingsPage
            const index = page.sections.findIndex(s => s.id === "about")
            if (index >= 0)
                page.goToSection(index)
        })
    }
    // Closing while a sign-in is on its way cancels it (Asobia's sign-in window closes too,
    // or the wait for a code ends).
    function close() {
        if (mode === "progress" || mode === "code") {
            switching = false
            if (starting)
                cancelLater = true
            else if (["downloading", "waiting", "waiting_code", "reading"].indexOf(phase) >= 0)
                backend.epicSignInCancel()
        }
        forgetCode()
        open = false
    }
    onDismissed: close()
    // While the sign-in window or the browser is open the user works there: a click that
    // brings this window forward lands on the scrim and must not cancel the sign-in.
    scrimDismisses: mode !== "progress" && mode !== "code"

    // The daemon's steps move the dialog on.
    onPhaseChanged: {
        const ended = ["done", "failed", "cancelled"].indexOf(phase) >= 0
        // The window way ended after "Sign in with the browser": the browser way starts now.
        if (switching && ended) {
            switching = false
            if (phase !== "done") {
                connecting = false
                if (open)
                    begin(toolMissing, "browser")
                return
            }
        }
        if (connecting && ended) {
            connecting = false
            if (phase === "done")
                connected()
            if (phase === "done" && forGame) {
                open = false
                return
            }
            // The sign-in window could not open while the card waited: the dialog comes back
            // with the browser way.
            if (!open && phase === "failed" && signIn.error === "epic.window_unavailable" && canBrowser) {
                errorKind = signIn.error
                inline = false
                show("unavailable")
                return
            }
        }
        if (!open || (mode !== "progress" && mode !== "code"))
            return
        if (phase === "waiting_code") {
            if (mode !== "code") {
                mode = "code"
                Qt.callLater(focusFirst)
            }
        } else if (["downloading", "waiting", "reading"].indexOf(phase) >= 0) {
            mode = "progress"
        } else if (phase === "done") {
            mode = "connected"
            // The picture grows from small (with less motion it is simply there).
            if (Theme.reducedMotion)
                arrive.snap()
            else
                arrive.from(0)
            Qt.callLater(focusFirst)
        } else if (phase === "failed") {
            errorKind = signIn.error || ""
            // legendary went (or cannot be read) since the state was read: ask first.
            mode = errorKind === "epic.tool_missing" ? "ask"
                 : errorKind === "epic.window_unavailable" && canBrowser ? "unavailable" : "failed"
            Qt.callLater(focusFirst)
        } else if (phase === "cancelled") {
            open = false
        }
    }
    Connections {
        target: dialog.backend
        function onEpicActed(action, kind) {
            let closedMeanwhile = false
            if (action === "sign_in") {
                dialog.starting = false
                closedMeanwhile = dialog.cancelLater
                const cancel = dialog.cancelLater && kind === ""
                dialog.cancelLater = false
                if (cancel)
                    dialog.backend.epicSignInCancel()
            }
            if (action === "sign_in_code") {
                dialog.codeSending = false
                if (kind === "")
                    return
                if (kind === "epic.not_waiting" && dialog.open && dialog.mode === "code") {
                    // The sign-in that waited is gone (it ran out of time, say).
                    dialog.errorKind = kind
                    dialog.mode = "failed"
                    Qt.callLater(dialog.focusFirst)
                } else {
                    // A wrong paste: said under the field, the sign-in keeps waiting.
                    dialog.codeError = kind
                    Qt.callLater(() => codeInput.forceActiveFocus(Qt.OtherFocusReason))
                }
                return
            }
            if (kind === "")
                return
            if (action === "sign_in") {
                // Refused at once: no sign-in started. A window way refused while it was being
                // switched for the browser way: the browser way starts now all the same.
                dialog.connecting = false
                if (dialog.switching) {
                    dialog.switching = false
                    if (dialog.open)
                        dialog.begin(dialog.toolMissing, "browser")
                    return
                }
                // The card waited in place of the dialog: the refusal comes in the dialog.
                const shown = dialog.open && (dialog.mode === "progress" || dialog.mode === "code")
                const fromCard = !dialog.open && dialog.inline && !closedMeanwhile
                if (!shown && !fromCard)
                    return
                // legendary went missing since the state was read: ask first.
                if (kind === "epic.tool_missing") {
                    dialog.show("ask")
                } else {
                    dialog.errorKind = kind
                    if (kind === "epic.window_unavailable" && dialog.canBrowser)
                        dialog.inline = false
                    dialog.show(kind === "epic.window_unavailable" && dialog.canBrowser ? "unavailable" : "failed")
                }
                Qt.callLater(dialog.focusFirst)
            } else if (action === "sign_out") {
                dialog.shell.notify(Format.epicError(kind), "info")
            }
        }
    }

    // The spring the "connected" screen comes in on: the picture grows, the words rise.
    Spring {
        id: arrive
        motion: "spatialDefault"
        target: 1
    }
    Spring {
        id: fadeIn
        motion: "effectsDefault"
        target: dialog.mode === "connected" && dialog.open ? 1 : 0
    }

    title: {
        switch (mode) {
        //% "Connect Epic?"
        case "ask": return qsTrId("epic.consent.title")
        case "progress":
            //% "Downloading legendary"
            if (phase === "downloading") return qsTrId("epic.progress.downloading")
            //% "Getting your Epic games"
            if (phase === "reading") return qsTrId("epic.progress.reading")
            //% "Sign in to Epic as “%1”"
            if (account !== "" && accountName !== "") return qsTrId("epic.progress.waiting.as").arg(accountName)
            //% "Sign in to Epic"
            return qsTrId("epic.progress.waiting")
        case "code":
            if (account !== "" && accountName !== "") return qsTrId("epic.progress.waiting.as").arg(accountName)
            return qsTrId("epic.progress.waiting")
        //% "Sign in through the browser?"
        case "unavailable": return qsTrId("epic.unavailable.title")
        //% "Epic connected"
        case "connected": return qsTrId("epic.connected.title")
        //% "Epic isn't connected"
        case "failed": return qsTrId("epic.failed.title")
        //% "Sign out of “%1”?"
        case "sign_out": return qsTrId("epic.sign_out.title").arg(accountName)
        }
        return ""
    }

    // ---- "ask": the consent, and what legendary is while it is not here yet
    Column {
        width: parent ? parent.width : 0
        spacing: Theme.space150
        visible: dialog.mode === "ask"
        M3Text {
            width: parent.width
            role: "bodyLarge"
            wrapMode: Text.Wrap
            //% "I'll open Epic's sign-in page in a window of mine. You sign in right on Epic's page, I never see the password. I keep only the sign-in."
            text: qsTrId("epic.consent.body")
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        M3Text {
            width: parent.width
            visible: dialog.toolMissing
            role: "bodyMedium"
            wrapMode: Text.Wrap
            //% "To download Epic games, I'll download legendary (%1) from GitHub. It's a separate open program; I run it as it is, without changes. Then I'll open Epic's sign-in page."
            text: qsTrId("epic.ask.body").arg(Format.bytes(dialog.tool.size || 0))
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        M3Text {
            width: parent.width
            role: "bodyMedium"
            wrapMode: Text.Wrap
            color: Theme.contentSurfaceVariant
            //% "Epic will see it as its own launcher. Heroic and others work this way, but Epic never officially allowed it."
            text: qsTrId("epic.ask.honest")
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        Surface {
            visible: dialog.toolMissing
            width: parent.width
            height: facts.height + 24
            role: "surfaceContainerHigh"
            radius: Theme.cornerLarge
            Column {
                id: facts
                x: 16
                y: 12
                width: parent.width - 32
                spacing: 4
                M3Text {
                    width: parent.width
                    role: "labelLarge"
                    emphasized: true
                    wrapMode: Text.Wrap
                    text: "legendary " + (dialog.tool.version || "") + " · " + (dialog.tool.license || "")
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }
                M3Text {
                    width: parent.width
                    role: "bodySmall"
                    wrapMode: Text.WrapAnywhere
                    color: Theme.contentSurfaceVariant
                    //% "The source of this version: %1"
                    text: qsTrId("epic.ask.source").arg(dialog.tool.source || "")
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }
            }
        }
    }

    // ---- "progress"
    Column {
        width: parent ? parent.width : 0
        spacing: 16
        visible: dialog.mode === "progress"
        Item {
            width: parent.width
            height: 96
            LoadingIndicator {
                anchors.centerIn: parent
                size: 72
                running: dialog.mode === "progress" && dialog.open
                progress: dialog.phase === "downloading" ? Math.max(0, dialog.downloaded) : -1
                label: dialog.title
            }
        }
        M3Text {
            id: progressText
            width: parent.width
            role: "bodyLarge"
            wrapMode: Text.Wrap
            horizontalAlignment: Text.AlignHCenter
            text: {
                switch (dialog.phase) {
                case "downloading":
                    //% "%1 of %2"
                    return qsTrId("epic.progress.bytes").arg(Format.bytes(dialog.signIn ? dialog.signIn.done : 0))
                           .arg(Format.bytes(dialog.tool.size || 0))
                //% "I'm looking at which games your account has."
                case "reading": return qsTrId("epic.progress.reading.body")
                }
                if (dialog.way === "browser")
                    //% "Getting Epic's sign-in page ready…"
                    return qsTrId("epic.progress.browser.body")
                //% "Sign in to Epic in the Asobia window that opened. I'll take it from here."
                return qsTrId("epic.progress.waiting.body")
            }
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
    }

    // ---- "code": the browser way. 1) the page, 2) the code pasted back.
    Column {
        width: parent ? parent.width : 0
        spacing: Theme.space200
        visible: dialog.mode === "code"
        M3Text {
            width: parent.width
            role: "bodyLarge"
            wrapMode: Text.Wrap
            //% "1. Open Epic's sign-in page in your browser and sign in there."
            text: qsTrId("epic.code.step_page")
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        Button {
            id: pageButton
            variant: "tonal"
            icon: "link"
            enabled: dialog.browserUrl !== "" && dialog.mode === "code"
            //% "Open the sign-in page"
            label: qsTrId("epic.code.open_page")
            // Only where it leads (the whole address is long and percent-encoded).
            Accessible.description: dialog.browserUrl.split("/")[2] || ""
            onClicked: dialog.openPage()
        }
        M3Text {
            width: parent.width
            role: "bodyLarge"
            wrapMode: Text.Wrap
            //% "2. After you sign in, Epic shows a page with a code. Copy the code (or the whole page) and paste it here."
            text: qsTrId("epic.code.step_paste")
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        // The field for the code: M3's filled text field, in the error colour while a paste
        // was refused.
        Item {
            id: codeField
            width: parent.width
            height: Theme.space700
            readonly property bool focused: codeInput.activeFocus
            readonly property bool wrong: dialog.codeError !== ""
            readonly property color accent: wrong ? Theme.error : focused ? Theme.primary : Theme.contentSurfaceVariant
            Surface {
                anchors.fill: parent
                role: "surfaceContainerHighest"
                topLeftRadius: Theme.cornerExtraSmall
                topRightRadius: Theme.cornerExtraSmall
                bottomLeftRadius: 0
                bottomRightRadius: 0
                radius: 0
            }
            StateLayer {
                topLeftRadius: Theme.cornerExtraSmall
                topRightRadius: Theme.cornerExtraSmall
                bottomLeftRadius: 0
                bottomRightRadius: 0
                hovered: codeHover.hovered && !codeField.focused
            }
            HoverHandler {
                id: codeHover
                cursorShape: Qt.IBeamCursor
            }
            TapHandler {
                onTapped: codeInput.forceActiveFocus(Qt.MouseFocusReason)
            }
            M3Text {
                id: codeLabel
                x: Theme.space200
                y: Theme.space100
                role: "bodySmall"
                color: codeField.accent
                //% "Code from Epic"
                text: qsTrId("epic.code.label")
            }
            TextInput {
                id: codeInput
                x: Theme.space200
                y: Theme.space300 + Theme.space25
                width: codeField.width - 2 * Theme.space200
                color: Theme.contentSurface
                selectionColor: Theme.alpha(Theme.primary, 0.4)
                selectedTextColor: Theme.contentSurface
                font.family: Theme.flex
                font.pixelSize: Theme.typeScale.bodyLarge[0]
                font.letterSpacing: Theme.typeScale.bodyLarge[2]
                font.variableAxes: ({ "wght": Theme.typeScale.bodyLarge[3], "opsz": Theme.typeScale.bodyLarge[0] })
                // As M3Text: even glyph spacing in the software renderer too.
                font.hintingPreference: Font.PreferVerticalHinting
                renderType: Theme.textRenderType
                clip: true
                selectByMouse: true
                // Above what the daemon reads (4 KiB), so a longer paste is refused in words
                // rather than cut to a size that may lose the code.
                maximumLength: 8192
                inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase | Qt.ImhSensitiveData
                activeFocusOnTab: dialog.mode === "code"
                enabled: dialog.mode === "code"
                Accessible.role: Accessible.EditableText
                Accessible.name: codeLabel.text
                Accessible.description: codeField.wrong ? codeErrorText.text : ""
                // A new paste puts the refusal of the last one away.
                onTextEdited: dialog.codeError = ""
                Keys.onReturnPressed: dialog.sendCode()
                Keys.onEnterPressed: dialog.sendCode()
            }
            // The active indicator: thicker while typing, in the error colour after a refusal.
            Surface {
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                height: codeField.focused || codeField.wrong ? 2 : 1
                role: codeField.wrong ? "error" : codeField.focused ? "primary" : "contentSurfaceVariant"
                antialiasing: false
            }
        }
        M3Text {
            id: codeErrorText
            width: parent.width
            visible: codeField.wrong
            leftPadding: Theme.space200
            role: "bodySmall"
            color: Theme.error
            wrapMode: Text.Wrap
            text: Format.epicError(dialog.codeError)
            Accessible.role: Accessible.AlertMessage
            Accessible.name: text
        }
    }

    // ---- "unavailable": the sign-in window could not open; the browser way instead
    M3Text {
        width: parent ? parent.width : 0
        visible: dialog.mode === "unavailable"
        role: "bodyLarge"
        wrapMode: Text.Wrap
        //% "I couldn't open my sign-in window on this computer. Let's go through your browser instead: I'll open Epic's sign-in page there, and you bring me the code Epic shows."
        text: qsTrId("epic.unavailable.body")
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    // ---- "connected": the picture, the name, the games
    Column {
        width: parent ? parent.width : 0
        spacing: 12
        visible: dialog.mode === "connected"
        Item {
            width: parent.width
            height: 104
            Rectangle {
                id: picture
                anchors.centerIn: parent
                width: 88
                height: 88
                radius: width / 2
                antialiasing: true
                color: Theme.tertiaryContainer
                scale: 0.6 + 0.4 * arrive.value
                opacity: fadeIn.value
                Accessible.ignored: true
                M3Text {
                    anchors.centerIn: parent
                    role: "headlineMedium"
                    emphasized: true
                    color: Theme.contentTertiaryContainer
                    text: Format.firstLetter(dialog.signedAccount && dialog.signedAccount.name !== ""
                                             ? dialog.signedAccount.name : "E")
                }
            }
        }
        M3Text {
            width: parent.width
            role: "titleLarge"
            emphasized: true
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
            opacity: fadeIn.value
            transform: Translate { y: 12 * (1 - arrive.value) }
            text: dialog.signedAccount && dialog.signedAccount.name !== "" ? dialog.signedAccount.name
                                                                             : qsTrId("settings.epic.unnamed")
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        M3Text {
            width: parent.width
            role: "bodyLarge"
            wrapMode: Text.Wrap
            horizontalAlignment: Text.AlignHCenter
            color: Theme.contentSurfaceVariant
            opacity: fadeIn.value
            transform: Translate { y: 16 * (1 - arrive.value) }
            text: {
                const a = dialog.signedAccount
                if (!a)
                    return ""
                if (dialog.signIn && dialog.signIn.already)
                    //% "This account was here already."
                    return qsTrId("epic.connected.already")
                if (a.games < 0)
                    //% "I couldn't count its games this time."
                    return qsTrId("epic.connected.later")
                //% "I found %n game(s)"
                return qsTrId("epic.connected.games", a.games)
                       + (a.installed >= 0 ? " · " + qsTrId("settings.epic.installed", a.installed) : "")
            }
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
    }

    // ---- "failed"
    M3Text {
        width: parent ? parent.width : 0
        visible: dialog.mode === "failed"
        role: "bodyLarge"
        wrapMode: Text.Wrap
        text: Format.epicError(dialog.errorKind)
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    // ---- "sign_out"
    M3Text {
        width: parent ? parent.width : 0
        visible: dialog.mode === "sign_out"
        role: "bodyLarge"
        wrapMode: Text.Wrap
        //% "I'll forget the sign-in of this account. Games already installed stay on the disk."
        text: qsTrId("epic.sign_out.body")
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    footer: Item {
        width: parent ? parent.width : 0
        height: 40
        // "How it works" (the consent): what Asobia runs for Epic, in About.
        Button {
            id: howButton
            anchors.left: parent.left
            anchors.verticalCenter: parent.verticalCenter
            visible: dialog.mode === "ask"
            variant: "text"
            //% "How it works"
            label: qsTrId("epic.consent.how")
            onClicked: dialog.showHow()
        }
        // While Asobia's sign-in window waits, or after it ended without a code: the other
        // way, through the browser.
        Button {
            id: browserButton
            anchors.left: parent.left
            anchors.verticalCenter: parent.verticalCenter
            visible: dialog.canBrowser && dialog.way === "window"
                     && (dialog.mode === "progress" && dialog.phase === "waiting" && !dialog.switching
                         || dialog.mode === "failed" && dialog.errorKind === "epic.sign_in_failed")
            variant: "text"
            //% "Sign in with the browser"
            label: qsTrId("epic.browser")
            onClicked: dialog.useBrowser(null)
        }
        Row {
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: 8
            Button {
                id: secondButton
                variant: "text"
                visible: dialog.mode !== "connected"
                label: {
                    switch (dialog.mode) {
                    case "ask": return qsTrId("epic.cancel")
                    //% "Close"
                    case "failed": return qsTrId("epic.failed.close")
                    case "unavailable": return qsTrId("epic.failed.close")
                    }
                    //% "Cancel"
                    return qsTrId("epic.cancel")
                }
                onClicked: dialog.close()
            }
            Button {
                id: mainButton
                variant: "filled"
                visible: dialog.mode !== "progress"
                enabled: dialog.mode !== "code"
                         || (codeInput.text.trim() !== "" && !dialog.codeSending && dialog.phase === "waiting_code")
                icon: ""
                label: {
                    switch (dialog.mode) {
                    //% "Open Epic sign-in"
                    case "ask": return qsTrId("epic.consent.open")
                    case "code": return qsTrId("settings.epic.sign_in")
                    case "unavailable": return qsTrId("epic.browser")
                    //% "Done"
                    case "connected": return qsTrId("epic.connected.done")
                    //% "Try again"
                    case "failed": return qsTrId("epic.failed.again")
                    case "sign_out": return qsTrId("settings.epic.sign_out")
                    }
                    return ""
                }
                onClicked: {
                    switch (dialog.mode) {
                    case "ask":
                        dialog.begin(dialog.toolMissing, "window")
                        break
                    case "failed":
                        // Again the way that failed (a browser way that ran out of time, say).
                        dialog.begin(dialog.tool.state === "missing" || dialog.tool.state === "bad",
                                     dialog.way === "browser" && dialog.canBrowser ? "browser" : "window")
                        break
                    case "code":
                        dialog.sendCode()
                        break
                    case "unavailable":
                        dialog.begin(dialog.toolMissing, "browser")
                        break
                    case "sign_out":
                        dialog.open = false
                        dialog.backend.epicSignOut(dialog.account)
                        break
                    default:
                        dialog.open = false
                    }
                }
            }
        }
    }

    readonly property alias mainButton: mainButton
    readonly property alias secondButton: secondButton
    readonly property alias howButton: howButton
    readonly property alias browserButton: browserButton
    readonly property alias progressText: progressText
    readonly property alias pageButton: pageButton
    readonly property alias codeInput: codeInput
    readonly property alias codeErrorText: codeErrorText
}
