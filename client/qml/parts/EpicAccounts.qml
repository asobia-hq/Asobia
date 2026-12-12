pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The Epic accounts' dialogs (protocol 1.17, docs/spec/legendary.md), hosted by the shell over
// the whole window and opened from the settings' Epic card (parts/EpicCard.qml) and its
// "Epic accounts" rows (parts/SettingsEntry.qml), or from a game's "Connect Epic":
//
//   Connect or Add             -> "ask", the consent: "Connect Epic?", Epic's own sign-in
//        window, the password never seen, only the sign-in kept, "How it works" (About,
//        Other people's programs); with legendary not here yet also what it is (version,
//        licence, the source of exactly that version) and that Epic sees it as its own
//        launcher; Open Epic sign-in / Cancel
//   from the settings' card    -> the card waits and greets itself (`inline`): the dialog
//        closes once the sign-in started
//   Open Epic sign-in          -> "progress": downloading legendary, then waiting while
//        legendary's own sign-in window is open (Epic's page in it), then reading; Cancel or
//        Esc (a click on the scrim does nothing here: it may only bring this window forward
//        from Epic's)
//   done                       -> "connected": the account's picture (its letter for now),
//        its name, how many games it has and how many are installed; Done
//   failed                     -> "failed": why, in the window's words; Try again / Close
//   Sign out                   -> "sign_out": the question first; Sign out / Cancel
//
// The steps come from the daemon's state (`backend.epicState`), never guessed here. No code
// and no token pass through the window: the sign-in happens in legendary's window.
ModalDialog {
    id: dialog

    required property var shell
    required property var backend

    // "ask", "progress", "connected", "failed", "sign_out".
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
    // The settings' card shows the waiting and the greeting itself: the dialog closes once
    // the sign-in started.
    property bool inline: false
    // A sign-in this dialog started is on its way (also after an inline close).
    property bool connecting: false
    // Opened from a game's "Connect Epic": once connected the dialog closes at once and the
    // shell asks the game's Download question (`connected`).
    property bool forGame: false
    // A sign-in this dialog started ended with an account.
    signal connected()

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
    function begin(getTool) {
        errorKind = ""
        starting = true
        cancelLater = false
        connecting = true
        if (inline) {
            open = false
            //% "Waiting for you to sign in to Epic in its window"
            Accessible.announce(qsTrId("epic.card.waiting"))
        } else {
            show("progress")
        }
        backend.epicSignIn(getTool, account)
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
    // Closing while a sign-in is on its way cancels it (legendary's window closes too).
    function close() {
        if (mode === "progress") {
            if (starting)
                cancelLater = true
            else if (["downloading", "waiting", "reading"].indexOf(phase) >= 0)
                backend.epicSignInCancel()
        }
        open = false
    }
    onDismissed: close()
    // While legendary's window is open the user works there: a click that brings this window
    // forward lands on the scrim and must not cancel the sign-in.
    scrimDismisses: mode !== "progress"

    // The daemon's steps move the dialog on.
    onPhaseChanged: {
        if (connecting && ["done", "failed", "cancelled"].indexOf(phase) >= 0) {
            connecting = false
            if (phase === "done")
                connected()
            if (phase === "done" && forGame) {
                open = false
                return
            }
        }
        if (!open || mode !== "progress")
            return
        if (phase === "done") {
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
            mode = errorKind === "epic.tool_missing" ? "ask" : "failed"
            Qt.callLater(focusFirst)
        } else if (phase === "cancelled") {
            open = false
        }
    }
    Connections {
        target: dialog.backend
        function onEpicActed(action, kind) {
            if (action === "sign_in") {
                dialog.starting = false
                const cancel = dialog.cancelLater && kind === ""
                dialog.cancelLater = false
                if (cancel)
                    dialog.backend.epicSignInCancel()
            }
            if (kind === "")
                return
            if (action === "sign_in" && dialog.open && dialog.mode === "progress") {
                // legendary went missing since the state was read: ask first.
                if (kind === "epic.tool_missing") {
                    dialog.mode = "ask"
                } else {
                    dialog.errorKind = kind
                    dialog.mode = "failed"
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
            //% "I'll open Epic's sign-in page in a window of its own. You sign in there, I never see the password. I keep only the sign-in."
            text: qsTrId("epic.consent.body")
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        M3Text {
            width: parent.width
            visible: dialog.toolMissing
            role: "bodyMedium"
            wrapMode: Text.Wrap
            //% "To download Epic games, I'll download legendary (%1) from GitHub. It's a separate open program; I run it as it is, without changes. Then Epic's own sign-in window opens."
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
                //% "Epic's sign-in window is open. Sign in there, and I'll take it from here."
                return qsTrId("epic.progress.waiting.body")
            }
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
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
                return qsTrId("epic.connected.games", a.games) + " · "
                       + qsTrId("settings.epic.installed", a.installed)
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
                icon: ""
                label: {
                    switch (dialog.mode) {
                    //% "Open Epic sign-in"
                    case "ask": return qsTrId("epic.consent.open")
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
                        dialog.begin(dialog.toolMissing)
                        break
                    case "failed":
                        dialog.begin(dialog.tool.state === "missing" || dialog.tool.state === "bad")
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
}
