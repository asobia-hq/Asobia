pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// "Epic games without the Epic launcher": the settings' card for Epic (protocol 1.17,
// docs/spec/legendary.md), at the top of the library's Epic rows (pages/Settings.qml). Every
// state is the daemon's (`backend.epicState`, src/epic_link.rs); the card guesses nothing.
//
//   not connected  -> two lines and Connect Epic (the consent, parts/EpicAccounts.qml; the
//                     card then waits in place of a dialog)
//   waiting        -> a loading indicator, "Waiting for you to sign in...", Cancel; while
//                     Asobia's sign-in window is open also "Sign in with the browser"
//                     (protocol 1.18), which goes on in the dialog; while the browser way
//                     waits for the code, "Paste the code" (the dialog's field again, when
//                     the dialog went: the window came back, say)
//   connected      -> the first signed-in account's picture (its letter for now), its name,
//                     how many games I see; the picture pops in once on arrival (with less
//                     motion it is simply there)
//   sign-in gone   -> an errorContainer band in the card: "Epic sign-in expired", Sign in again
//   didn't work    -> "Couldn't sign in", why, Try again
//   unsupported    -> one line, no button
//
// The accounts themselves (each with Sign out, then Add an account) are the rows under it.
Surface {
    id: card

    required property var page
    required property var shell
    required property var backend
    property bool first: true
    property bool last: true

    readonly property var epic: page.epic
    readonly property var accounts: epic.accounts || []
    readonly property var signedIn: accounts.filter(a => a.signedIn === true)
    readonly property var expired: accounts.filter(a => a.signedIn !== true)
    readonly property var signIn: epic.signIn || null
    readonly property bool waiting: page.epicSigningIn
    readonly property bool failed: !waiting && signIn !== null && signIn.state === "failed" && signedIn.length === 0
    readonly property bool unsupported: epic.tool !== undefined && epic.tool.state === "unsupported"
    // "unsupported", "waiting", "connected", "failed", "none".
    readonly property string look: unsupported ? "unsupported"
                                    : waiting ? "waiting"
                                    : signedIn.length > 0 ? "connected"
                                    : failed ? "failed" : "none"
    readonly property var shown: signedIn.length > 0 ? signedIn[0] : null
    readonly property alias connectButton: connectButton
    readonly property alias cancelButton: cancelButton
    readonly property alias browserButton: browserButton
    readonly property alias pasteButton: pasteButton
    readonly property alias againButton: againButton

    role: "surfaceContainer"
    // The corners of its place in the group of rows (as SettingRow's).
    radius: Theme.cornerLargeIncreased
    topLeftRadius: first ? Theme.cornerLargeIncreased : Theme.cornerExtraSmall
    topRightRadius: topLeftRadius
    bottomLeftRadius: last ? Theme.cornerLargeIncreased : Theme.cornerExtraSmall
    bottomRightRadius: bottomLeftRadius
    implicitHeight: content.height + 2 * Theme.space300
    height: implicitHeight
    Accessible.role: Accessible.Grouping
    Accessible.name: title.text

    // The picture pops in when an account arrives (spatialFast), once.
    Spring {
        id: pop
        motion: "spatialFast"
        target: 1
    }
    onLookChanged: {
        if (look !== "connected")
            return
        if (Theme.reducedMotion || !card.visible)
            pop.snap()
        else
            pop.from(0)
    }

    Column {
        id: content
        x: Theme.space300
        y: Theme.space300
        width: parent.width - 2 * Theme.space300
        spacing: Theme.space200

        M3Text {
            id: title
            width: parent.width
            role: "titleMedium"
            emphasized: true
            wrapMode: Text.Wrap
            //% "Epic games without the Epic launcher"
            text: qsTrId("epic.card.title")
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }

        // ---- not connected, unsupported, didn't work: words and one button
        M3Text {
            width: parent.width
            visible: card.look === "none" || card.look === "unsupported" || card.look === "failed"
            role: "bodyMedium"
            color: card.look === "failed" ? Theme.error : Theme.contentSurfaceVariant
            wrapMode: Text.Wrap
            text: {
                switch (card.look) {
                case "unsupported": return qsTrId("settings.epic.unsupported")
                case "failed":
                    //% "Couldn't sign in"
                    return qsTrId("epic.card.failed") + ". " + Format.epicError(card.signIn ? card.signIn.error || "" : "")
                }
                //% "I download and start Epic games myself, without Epic's launcher. Sign in to your Epic account once."
                return qsTrId("epic.card.body")
            }
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        Button {
            id: connectButton
            visible: card.look === "none"
            variant: "filled"
            icon: "link"
            label: qsTrId("epic.connect")
            onClicked: card.shell.epicAccounts.add(connectButton, true, false)
        }
        Button {
            id: againButton
            visible: card.look === "failed"
            variant: "tonal"
            icon: "refresh"
            label: qsTrId("downloads.retry")
            onClicked: card.shell.epicAccounts.add(againButton, true, false)
        }

        // ---- waiting for the sign-in in Asobia's sign-in window (or for the browser's code)
        Item {
            width: parent.width
            visible: card.look === "waiting"
            height: Math.max(waitIndicator.height, waitText.height)
            LoadingIndicator {
                id: waitIndicator
                anchors.verticalCenter: parent.verticalCenter
                size: Theme.space600
                contained: true
                running: parent.visible && card.visible
                label: waitText.text
            }
            M3Text {
                id: waitText
                x: waitIndicator.width + Theme.space200
                width: parent.width - x
                anchors.verticalCenter: parent.verticalCenter
                role: "bodyLarge"
                wrapMode: Text.Wrap
                text: {
                    switch (card.signIn ? card.signIn.state : "") {
                    //% "Getting ready for the Epic sign-in"
                    case "downloading": return qsTrId("epic.card.tool")
                    case "reading": return qsTrId("epic.progress.reading.body")
                    //% "Waiting for the code from your browser"
                    case "waiting_code": return qsTrId("epic.card.waiting_code")
                    }
                    //% "Waiting for you to sign in to Epic in the Asobia window"
                    return qsTrId("epic.card.waiting")
                }
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
        }
        Row {
            visible: card.look === "waiting"
            spacing: Theme.space100
            Button {
                id: cancelButton
                visible: card.look === "waiting"
                variant: "text"
                label: qsTrId("epic.cancel")
                onClicked: card.backend.epicSignInCancel()
            }
            // The other way while the sign-in window waits: the dialog takes it over.
            Button {
                id: browserButton
                visible: card.look === "waiting" && card.signIn !== null && card.signIn.state === "waiting"
                         && card.backend.canEpicWays
                variant: "text"
                label: qsTrId("epic.browser")
                onClicked: card.shell.epicAccounts.useBrowser(browserButton)
            }
            // The browser way waits for the code: the field for it, in the dialog.
            Button {
                id: pasteButton
                visible: card.look === "waiting" && card.signIn !== null && card.signIn.state === "waiting_code"
                variant: "tonal"
                //% "Paste the code"
                label: qsTrId("epic.card.paste_code")
                onClicked: card.shell.epicAccounts.showCode(pasteButton)
            }
        }

        // ---- connected: the picture, the name, the games
        Item {
            width: parent.width
            visible: card.look === "connected"
            height: Theme.space800
            Rectangle {
                id: picture
                width: Theme.space800
                height: Theme.space800
                radius: width / 2
                antialiasing: true
                color: Theme.tertiaryContainer
                scale: 0.6 + 0.4 * pop.value
                Accessible.ignored: true
                M3Text {
                    anchors.centerIn: parent
                    role: "headlineSmall"
                    emphasized: true
                    color: Theme.contentTertiaryContainer
                    text: Format.firstLetter(card.shown && card.shown.name !== "" ? card.shown.name : "E")
                }
            }
            Column {
                x: picture.width + Theme.space200
                width: parent.width - x
                anchors.verticalCenter: parent.verticalCenter
                spacing: Theme.space50
                M3Text {
                    width: parent.width
                    role: "titleMedium"
                    elide: Text.ElideRight
                    text: card.shown && card.shown.name !== "" ? card.shown.name : qsTrId("settings.epic.unnamed")
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }
                M3Text {
                    width: parent.width
                    role: "bodyMedium"
                    color: Theme.contentSurfaceVariant
                    elide: Text.ElideRight
                    text: !card.shown || card.shown.games < 0 ? ""
                          //% "I see %n game(s)"
                          : qsTrId("epic.card.games", card.shown.games)
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }
            }
        }

        // ---- a sign-in that went: a band of its own, whatever else the card shows
        Repeater {
            model: card.look === "waiting" ? [] : card.expired.slice(0, 1)
            delegate: Surface {
                id: band
                required property var modelData
                width: content.width
                height: Math.max(bandText.height, bandButton.height) + 2 * Theme.space150
                role: "errorContainer"
                radius: Theme.cornerMedium
                Icon {
                    id: bandIcon
                    x: Theme.space200
                    anchors.verticalCenter: parent.verticalCenter
                    name: "info"
                    color: Theme.contentErrorContainer
                }
                M3Text {
                    id: bandText
                    x: bandIcon.x + bandIcon.width + Theme.space150
                    width: parent.width - x - bandButton.width - Theme.space300
                    anchors.verticalCenter: parent.verticalCenter
                    role: "bodyMedium"
                    color: Theme.contentErrorContainer
                    wrapMode: Text.Wrap
                    //% "Epic sign-in expired"
                    text: qsTrId("epic.card.expired") + (band.modelData.name !== "" ? " · " + band.modelData.name : "")
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }
                Button {
                    id: bandButton
                    anchors.right: parent.right
                    anchors.rightMargin: Theme.space150
                    anchors.verticalCenter: parent.verticalCenter
                    variant: "text"
                    //% "Sign in again"
                    label: qsTrId("epic.card.sign_in_again")
                    onClicked: card.shell.epicSignInAgain(band.modelData.account, band.modelData.name, bandButton)
                }
            }
        }
    }
}
