pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Shapes
import Asobia.Kit
import Asobia.App

// Adding the user's own games (a program, or a shortcut to one), however they come: dropped
// anywhere on the window, or picked with the library's Add button (the system's file dialog,
// opened by the backend through asobia-platform).
//
//   drag over the window ── dragOver ──> the overlay: "let go and I add it", or a gentle
//                                        "this is not a game" (judged by the names only)
//   drop ── dropFiles ─┐
//   Add ── pick ───────┴─ inspect (the daemon reads the file) ──> the sheet
//        a program: the card it will be (its icon, its colour), the title to keep or type,
//                   Add / Cancel; already in the library: Open
//                   "Is it X?" (backend.identifyFile, protocol 1.6): the daemon's best guess
//                   and up to two others, Yes / No. Nothing of a guess is taken without the
//                   Yes; then Add takes its title, and the daemon its pictures and save rules
//        a Steam game: it comes from Steam; Open when the library has it
//        refused: the reason in words (the snackbar), nothing opens
//   Add ── backend.addGame ──> the new card in the grid, current and in view
//
// The DropArea calls only `dragOver`, `dragLeft` and `dropFiles`; the smoke test calls the
// same three (no real drag can be made headless, SmokeAddGame.qml).
Item {
    id: root

    required property var shell
    required property var backend

    // "idle", "inspecting" (the daemon reads the file), "program" or "steam" (the sheet is
    // open for one), "adding" (Add was pressed).
    property string phase: "idle"
    // What the sheet shows: "program" or "steam". Set when it opens and kept while it slides
    // away, so its content does not change under the motion.
    property string view: "program"
    // The file the sheet is about, as the backend gave it back.
    property string path: ""
    // What the daemon said: { kind, title, fileName, icon, seedColor, inLibrary, fromShortcut }.
    property var found: ({})
    // What is dragged over the window now: "game", "other", "many" or "none".
    property string dragKind: "none"
    readonly property bool dragging: dragKind !== "none"
    readonly property bool sheetOpen: sheet.open
    readonly property alias sheet: sheet
    readonly property alias overlay: overlay
    readonly property alias titleField: titleInput
    readonly property alias preview: preview
    readonly property alias confirmButton: confirm
    readonly property alias cancelButton: cancel
    readonly property alias guessCard: guessCard
    readonly property alias guessYes: guessYes
    readonly property alias guessNo: guessNo
    // "Is it X?": the daemon's guesses of the program (best first, at most three), the one
    // asked about, and the answer: "" (not yet), "yes" or "no".
    property var guesses: []
    property int guessIndex: 0
    property string guessAnswer: ""
    readonly property var guess: guesses.length > guessIndex ? guesses[guessIndex] : null
    // The game of the library the file already is (or "").
    readonly property string inLibrary: found.inLibrary || ""
    readonly property string inLibraryName: inLibrary !== "" ? backend.gameName(inLibrary) : ""

    // Shown only while the overlay or the sheet is: at rest nothing of it covers the window,
    // so the window frame's hit test (cpp/window_frame.cpp) finds the controls under it.
    visible: overlay.showing || sheet.open || !sheet.settled

    // ---- the three doors of the DropArea (and of the smoke test)
    function dragOver(urls) {
        dragKind = backend.dropKind(urls)
        return dragKind !== "none"
    }
    function dragLeft() {
        dragKind = "none"
    }
    function dropFiles(urls) {
        const kind = backend.dropKind(urls)
        dragKind = "none"
        if (kind === "game")
            inspect(urls[0])
        else if (kind === "many")
            //% "One game at a time: drag a single .exe or shortcut"
            shell.notify(qsTrId("add.one_at_a_time"), "info")
        else if (kind === "other")
            //% "That doesn't look like a game. I add .exe files, shortcuts and Steam links"
            shell.notify(qsTrId("add.not_a_game"), "info")
        return kind === "game"
    }

    // The + button: the system's file dialog (the backend answers with filePicked).
    function pick() {
        //% "Add a game"
        backend.pickGameFile(qsTrId("add.dialog_title"),
                             //% "Games and shortcuts"
                             qsTrId("add.dialog_filter"))
    }
    function inspect(url) {
        phase = "inspecting"
        path = ""
        backend.inspectFile(url)
    }
    function confirmed() {
        if (phase === "steam" || inLibrary !== "") {
            const id = inLibrary
            close()
            if (id !== "")
                showGame(id, true)
            return
        }
        if (phase !== "program" || titleInput.text.trim() === "")
            return
        phase = "adding"
        // Only a guess the user said yes to goes along.
        backend.addGame(path, titleInput.text.trim(), guessAnswer === "yes" && guess ? JSON.stringify(guess) : "")
    }
    // "Is it X?" answered.
    function acceptGuess() {
        if (!guess)
            return
        guessAnswer = "yes"
        titleInput.text = guess.title
    }
    function declineGuess() {
        guessAnswer = "no"
    }
    // What a yes to `g` brings, in words.
    function guessBrings(g) {
        if (!g)
            return ""
        const pictures = (g.steam_app || "") !== ""
        const saves = (g.save_rules || 0) > 0
        if (pictures && saves)
            //% "If so, I'll take its title, its pictures from Steam (if Steam has them) and where it keeps its saves."
            return qsTrId("add.guess.brings_all")
        if (pictures)
            //% "If so, I'll take its title and its pictures from Steam (if Steam has them)."
            return qsTrId("add.guess.brings_pictures")
        if (saves)
            //% "If so, I'll take its title and where it keeps its saves."
            return qsTrId("add.guess.brings_saves")
        //% "If so, I'll take its title."
        return qsTrId("add.guess.brings_title")
    }
    function close() {
        sheet.open = false
        phase = "idle"
    }

    // Brings a game of the library into view as the current card; `open` opens its page too.
    function showGame(id, open) {
        if (shell.settingsOpen)
            shell.closeSettings()
        if (shell.detailOpen)
            shell.closeDetail()
        shell.navRail.current = 0
        if (backend.indexOf(id) < 0)
            shell.resetFilters()
        const row = backend.indexOf(id)
        if (row < 0)
            return
        shell.grid.currentIndex = row
        shell.grid.ensureVisible(row, true)
        shell.grid.forceLayout()
        shell.tintTo(id)
        if (open) {
            const card = shell.cardOf(id)
            if (card)
                shell.openDetail(card)
        } else {
            shell.libraryView.focusCards()
        }
    }

    // A refusal in words: what it is, and what to do instead.
    function refusal(kind, ext) {
        switch (kind) {
        case "add.unsupported_file":
            return ext !== ""
                   //% "A .%1 file isn't a game. I add .exe files and their shortcuts"
                   ? qsTrId("add.refused.unsupported_ext").arg(ext)
                   : qsTrId("add.not_a_game")
        //% "I can't find this file. Maybe it was moved?"
        case "add.not_found": return qsTrId("add.refused.not_found")
        //% "I can't tell where this shortcut leads. Drag the game's .exe instead"
        case "add.broken_shortcut": return qsTrId("add.refused.broken_shortcut")
        //% "This file isn't a Windows program, even though it ends in .exe"
        case "add.not_a_program": return qsTrId("add.refused.not_a_program")
        //% "This is a link, not a game. Of links I only understand Steam's"
        case "add.other_link": return qsTrId("add.refused.other_link")
        //% "I only add games from this computer's own drives"
        case "add.not_local": return qsTrId("add.refused.not_local")
        //% "I couldn't read this file. Try again in a moment"
        case "add.unreadable": return qsTrId("add.refused.unreadable")
        //% "I couldn't save the game. Try again in a moment"
        case "add.not_saved": return qsTrId("add.refused.not_saved")
        //% "This one comes from Steam, so I don't add it by hand"
        case "add.steam_game": return qsTrId("add.refused.steam_game")
        //% "I can't open the file dialog here"
        case "add.no_dialog": return qsTrId("add.refused.no_dialog")
        //% "This Asobia service can't add games yet"
        case "link.unsupported": return qsTrId("add.refused.unsupported_service")
        default: return Format.errorKind(kind)
        }
    }

    Connections {
        target: root.backend
        function onFileInspected(path, found, errorKind, errorExt) {
            if (root.phase !== "inspecting")
                return
            if (errorKind !== "") {
                root.phase = "idle"
                root.shell.notify(root.refusal(errorKind, errorExt), "info")
                return
            }
            // The backend's JSON: { kind, title, fileName, icon, seedColor, inLibrary, fromShortcut }.
            const f = JSON.parse(found)
            root.path = path
            root.found = f
            root.phase = f.kind
            root.view = f.kind
            root.guesses = []
            root.guessIndex = 0
            root.guessAnswer = ""
            titleInput.text = f.title
            sheet.open = true
            // A program not in the library yet: ask the daemon what it may be.
            if (f.kind === "program" && (f.inLibrary || "") === "")
                root.backend.identifyFile(path)
            // After the sheet's own first focus (ModalDialog): the title is what one edits.
            Qt.callLater(root.focusTitle)
        }
        function onFileIdentified(path, guesses, errorKind) {
            if (path !== root.path || root.phase !== "program" || root.inLibrary !== "")
                return
            root.guesses = JSON.parse(guesses).slice(0, 3)
            root.guessIndex = 0
        }
        function onGameAdded(path, id, errorKind, errorGame) {
            if (root.phase !== "adding" || path !== root.path)
                return
            if (errorKind === "add.already_added") {
                root.found = Object.assign({}, root.found, { inLibrary: errorGame })
                root.phase = "program"
                return
            }
            if (errorKind !== "") {
                root.phase = "program"
                root.shell.notify(root.refusal(errorKind, ""), "info")
                return
            }
            const name = root.backend.gameName(id)
            root.close()
            //% "“%1” is in your library"
            root.shell.notify(qsTrId("add.added").arg(name), "check")
            root.showGame(id, false)
        }
        function onFilePicked(path, errorKind) {
            if (errorKind !== "")
                root.shell.notify(root.refusal(errorKind, ""), "info")
            else if (path !== "")
                root.inspect(path)
        }
    }
    function focusTitle() {
        if (sheet.open && phase === "program" && inLibrary === "") {
            titleInput.forceActiveFocus(Qt.TabFocusReason)
            titleInput.selectAll()
        }
    }

    // ================================================================ drop anywhere
    //
    // On the window's content item, under everything (drags go to the topmost item that takes
    // drops, whatever lies above it), so it listens while the rest of this part is hidden.
    DropArea {
        id: drop
        parent: root.shell.contentItem
        anchors.fill: parent
        z: -1
        enabled: root.backend.canAddGames
        onEntered: drag => {
            drag.accepted = root.dragOver(Array.from(drag.urls, u => String(u)))
            if (drag.accepted && root.dragKind === "game")
                drag.accept(Qt.CopyAction)
        }
        onExited: root.dragLeft()
        onDropped: event => {
            if (root.dropFiles(Array.from(event.urls, u => String(u))))
                event.accept(Qt.CopyAction)
            else
                event.accept(Qt.IgnoreAction)
        }
    }

    // ================================================================ the overlay
    //
    // While a file is dragged over the window (and while the daemon looks at a dropped one):
    // the window steps back under a veil, a dashed frame shows where it can go, and a large
    // Material shape says what will happen. A file that is not a game gets a calmer shape in
    // the secondary colours and says what Asobia takes instead: a refusal, not an alarm.
    Item {
        id: overlay
        anchors.fill: parent
        readonly property bool shown: root.dragging || root.phase === "inspecting"
        readonly property bool welcome: root.dragKind === "game" || root.phase === "inspecting"
        readonly property alias headline: headline
        readonly property alias body: body
        // Not `visible`: that also follows the part's own visibility, which follows this.
        readonly property bool showing: shown || veil.value > 0.002
        visible: showing
        Accessible.role: Accessible.AlertMessage
        Accessible.name: headline.text

        Spring {
            id: veil
            motion: "effectsDefault"
            target: overlay.shown ? 1 : 0
        }
        // The shape grows in on a spatial spring; with less motion it is simply there.
        Spring {
            id: grow
            motion: "spatialDefault"
            epsilon: 0.001
            target: overlay.shown || Theme.reducedMotion ? 1 : 0.86
        }
        Spring {
            id: morph
            motion: "spatialDefault"
            epsilon: 0.002
            target: overlay.welcome ? 0 : 1
        }
        Spring {
            id: swing
            motion: "spatialSlow"
            epsilon: 0.1
            target: Theme.reducedMotion ? 0 : (overlay.welcome ? 0 : 30)
        }

        Surface {
            anchors.fill: parent
            role: "surface"
            opacity: 0.95 * veil.value
        }
        // Where it can go: the window's whole content, in a dashed frame. The curve renderer
        // smooths the dashes' edges itself; the geometry renderer drew them without any
        // antialiasing (jagged corners and dash ends, 27.11.2026), and a multisampled layer
        // the size of the window would cost far more.
        Shape {
            id: frame
            x: 16
            y: 16
            width: overlay.width - 32
            height: overlay.height - 32
            opacity: veil.value
            preferredRendererType: Shape.CurveRenderer
            ShapePath {
                strokeWidth: 2
                strokeColor: overlay.welcome ? Theme.primary : Theme.outline
                fillColor: Theme.alpha(overlay.welcome ? Theme.primary : Theme.outline, 0.04)
                strokeStyle: ShapePath.DashLine
                dashPattern: [6, 5]
                PathRectangle {
                    width: frame.width
                    height: frame.height
                    radius: Theme.cornerExtraLarge
                }
            }
        }

        Column {
            anchors.centerIn: parent
            width: Math.min(560, overlay.width - 96)
            spacing: 24
            opacity: veil.value
            Item {
                anchors.horizontalCenter: parent.horizontalCenter
                width: 200
                height: 200
                scale: grow.value
                MorphShape {
                    anchors.fill: parent
                    from: "cookie12"
                    to: "clover4"
                    progress: Math.max(0, Math.min(1.1, morph.value))
                    rotationDeg: swing.value
                    color: Theme.over(Theme.primaryContainer, Theme.secondaryContainer, Math.max(0, Math.min(1, morph.value)))
                }
                Icon {
                    anchors.centerIn: parent
                    visible: root.phase !== "inspecting"
                    name: overlay.welcome ? "download" : "close"
                    size: Theme.iconDisplay
                    filled: true
                    color: overlay.welcome ? Theme.contentPrimaryContainer : Theme.contentSecondaryContainer
                }
                LoadingIndicator {
                    anchors.centerIn: parent
                    visible: root.phase === "inspecting"
                    size: 72
                    //% "Looking at the file"
                    label: qsTrId("add.looking")
                }
            }
            M3Text {
                id: headline
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                role: "headlineMedium"
                weight: Theme.weightEmptyTitle
                widthAxis: 108
                wrapMode: Text.WordWrap
                text: root.phase === "inspecting"
                      //% "Looking at the file…"
                      ? qsTrId("add.overlay.looking")
                      : root.dragKind === "game"
                        //% "Let go, and I'll add the game"
                        ? qsTrId("add.overlay.drop")
                        : root.dragKind === "many"
                          //% "One game at a time"
                          ? qsTrId("add.overlay.many")
                          //% "That doesn't look like a game"
                          : qsTrId("add.overlay.other")
            }
            M3Text {
                id: body
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                role: "bodyLarge"
                color: Theme.contentSurfaceVariant
                wrapMode: Text.WordWrap
                visible: root.phase !== "inspecting"
                text: root.dragKind === "many"
                      //% "Drag a single .exe or shortcut"
                      ? qsTrId("add.overlay.many_body")
                      : overlay.welcome
                        //% "A program, its shortcut or a Steam link"
                        ? qsTrId("add.overlay.drop_body")
                        //% "I add .exe files, shortcuts and Steam links"
                        : qsTrId("add.overlay.other_body")
            }
        }
    }

    // ================================================================ the sheet
    // A question (what to call the game, add it?), so a dialog in the middle of the window
    // (kit ModalDialog), not a bottom sheet. The name `sheet` stays: the smoke test and the
    // shell know it by it.
    ModalDialog {
        id: sheet
        anchors.fill: parent
        maxWidth: 600
        title: root.view === "steam"
               //% "A game from Steam"
               ? qsTrId("add.sheet.steam_title")
               : qsTrId("add.dialog_title")
        //% "Close"
        closeTip: qsTrId("add.sheet.close")
        returnFocus: root.shell.libraryView.addButton
        onDismissed: root.close()

        Item {
            width: 1
            height: 4
        }
        Row {
            width: parent ? parent.width : 0
            spacing: 24
            // The card it will be in the grid: the drawn card it gets with the program's icon (it
            // follows the title as it is typed, a moment later), or the one it has there already.
            RoundedImage {
                id: preview
                width: 136
                height: 204
                decodeWidth: 220
                radius: Theme.cornerLarge
                readonly property string typed: root.view === "steam" ? "Steam"
                                                : titleInput.text.trim() || root.found.title || ""
                function draw() {
                    source = !sheet.open ? ""
                           : root.inLibrary !== "" ? root.backend.gameCover(root.inLibrary)
                           : root.backend.previewCard(root.path, typed, root.found.icon || "",
                                                      root.found.seedColor || "")
                }
                onTypedChanged: redraw.restart()
                Timer {
                    id: redraw
                    interval: Theme.previewTypingDelay
                    onTriggered: preview.draw()
                }
                Connections {
                    target: root
                    function onFoundChanged() { preview.draw() }
                }
                Connections {
                    target: sheet
                    function onOpenChanged() { preview.draw() }
                }
                Accessible.ignored: true
            }
            Column {
                id: details
                width: parent.width - preview.width - parent.spacing
                spacing: 12

                // ---- a program: the title to keep or type
                Item {
                    id: field
                    visible: root.view !== "steam" && root.inLibrary === ""
                    width: parent.width
                    height: 56
                    readonly property bool focused: titleInput.activeFocus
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
                        hovered: fieldHover.hovered && !field.focused
                    }
                    HoverHandler {
                        id: fieldHover
                        cursorShape: Qt.IBeamCursor
                    }
                    TapHandler {
                        onTapped: titleInput.forceActiveFocus()
                    }
                    M3Text {
                        id: fieldLabel
                        x: 16
                        y: 8
                        role: "bodySmall"
                        color: field.focused ? Theme.primary : Theme.contentSurfaceVariant
                        //% "Title"
                        text: qsTrId("add.sheet.title_label")
                    }
                    TextInput {
                        id: titleInput
                        x: 16
                        y: 26
                        width: field.width - 32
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
                        maximumLength: 200
                        activeFocusOnTab: field.visible && root.inLibrary === ""
                        enabled: root.view === "program" && root.inLibrary === ""
                        Accessible.role: Accessible.EditableText
                        Accessible.name: fieldLabel.text
                        Keys.onReturnPressed: root.confirmed()
                        Keys.onEnterPressed: root.confirmed()
                    }
                    // The active indicator: thicker and in the primary colour while typing.
                    Surface {
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        height: field.focused ? 2 : 1
                        role: field.focused ? "primary" : "contentSurfaceVariant"
                        antialiasing: false
                    }
                }
                // What will start: the program's own name, and that a shortcut brought it.
                M3Text {
                    width: parent.width
                    visible: root.view !== "steam" && (root.found.fileName || "") !== ""
                    role: "bodyMedium"
                    color: Theme.contentSurfaceVariant
                    wrapMode: Text.WrapAnywhere
                    text: root.found.fromShortcut
                          //% "Starts %1, with the shortcut's settings"
                          ? qsTrId("add.sheet.starts_shortcut").arg(root.found.fileName || "")
                          //% "Starts %1"
                          : qsTrId("add.sheet.starts").arg(root.found.fileName || "")
                }
                // ---- "Is it X?": asked until answered; nothing of it is taken without Yes.
                Surface {
                    id: guessCard
                    readonly property bool asking: root.view === "program" && root.inLibrary === ""
                                                   && root.guess !== null && root.guessAnswer === ""
                    visible: asking
                    width: parent.width
                    height: visible ? guessColumn.implicitHeight + 32 : 0
                    role: "secondaryContainer"
                    radius: Theme.cornerLarge
                    Accessible.role: Accessible.Grouping
                    Accessible.name: guessQuestion.text
                    Column {
                        id: guessColumn
                        x: 16
                        y: 16
                        width: parent.width - 32
                        spacing: 8
                        M3Text {
                            id: guessQuestion
                            width: parent.width
                            role: "titleMedium"
                            color: Theme.contentSecondaryContainer
                            wrapMode: Text.WordWrap
                            //% "Is it “%1”?"
                            text: root.guess ? qsTrId("add.guess.question").arg(root.guess.title) : ""
                        }
                        M3Text {
                            width: parent.width
                            role: "bodyMedium"
                            color: Theme.contentSecondaryContainer
                            wrapMode: Text.WordWrap
                            text: root.guessBrings(root.guess)
                        }
                        // The other guesses: one tap asks about it instead.
                        Flow {
                            width: parent.width
                            spacing: 8
                            visible: root.guesses.length > 1
                            Repeater {
                                model: root.guesses.length
                                delegate: Button {
                                    required property int index
                                    visible: index !== root.guessIndex
                                    variant: "text"
                                    //% "Or “%1”?"
                                    label: root.guesses[index]
                                           ? qsTrId("add.guess.other").arg(root.guesses[index].title) : ""
                                    Accessible.name: label
                                    onClicked: root.guessIndex = index
                                }
                            }
                        }
                        Row {
                            spacing: 8
                            Button {
                                id: guessYes
                                variant: "filled"
                                icon: "check"
                                //% "Yes, it is"
                                label: qsTrId("add.guess.yes")
                                Accessible.name: label
                                onClicked: root.acceptGuess()
                            }
                            Button {
                                id: guessNo
                                variant: "text"
                                //% "No"
                                label: qsTrId("add.guess.no")
                                Accessible.name: label
                                onClicked: root.declineGuess()
                            }
                        }
                    }
                }
                // Said yes: what it is now, and a way back.
                Row {
                    width: parent.width
                    spacing: 12
                    visible: root.view === "program" && root.inLibrary === "" && root.guessAnswer === "yes"
                             && root.guess !== null
                    Icon {
                        anchors.verticalCenter: parent.verticalCenter
                        name: "check"
                        color: Theme.primary
                        size: Theme.iconMedium
                    }
                    M3Text {
                        anchors.verticalCenter: parent.verticalCenter
                        width: parent.width - Theme.iconMedium - 12 - again.width - 12
                        role: "bodyMedium"
                        wrapMode: Text.WordWrap
                        //% "It's “%1”."
                        text: root.guess ? qsTrId("add.guess.taken").arg(root.guess.title) : ""
                        Accessible.role: Accessible.StaticText
                        Accessible.name: text
                    }
                    Button {
                        id: again
                        anchors.verticalCenter: parent.verticalCenter
                        variant: "text"
                        //% "Not it"
                        label: qsTrId("add.guess.not_it")
                        Accessible.name: label
                        onClicked: {
                            root.guessAnswer = ""
                            titleInput.text = root.found.title || ""
                        }
                    }
                }
                // Already there (the same program, or a Steam game's own), or a Steam game.
                Row {
                    width: parent.width
                    spacing: 12
                    visible: root.inLibrary !== "" || root.view === "steam"
                    Icon {
                        name: root.inLibrary !== "" ? "check" : "storefront"
                        color: Theme.primary
                        size: Theme.iconMedium
                    }
                    M3Text {
                        width: parent.width - Theme.iconMedium - 12
                        role: "bodyLarge"
                        wrapMode: Text.WordWrap
                        Accessible.role: Accessible.StaticText
                        Accessible.name: text
                        text: {
                            if (root.view === "steam")
                                return root.inLibrary !== ""
                                       //% "“%1” is already in your library: Steam's games come to it by themselves."
                                       ? qsTrId("add.sheet.steam_in_library").arg(root.inLibraryName)
                                       //% "Steam's games show up here by themselves once Steam has them. Install it in Steam, and I'll show it."
                                       : qsTrId("add.sheet.steam_elsewhere")
                            return root.backend.gameProvider(root.inLibrary) === "steam"
                                   //% "This is “%1” from Steam: it's in your library already."
                                   ? qsTrId("add.sheet.part_of_steam").arg(root.inLibraryName)
                                   //% "Already in your library as “%1”."
                                   : qsTrId("add.sheet.already").arg(root.inLibraryName)
                        }
                    }
                }
            }
        }

        footer: Item {
            width: parent ? parent.width : 0
            height: 40
            Row {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                spacing: 8
                Button {
                    id: cancel
                    variant: "text"
                    visible: !(root.view === "steam" && root.inLibrary === "")
                    //% "Cancel"
                    label: qsTrId("add.sheet.cancel")
                    onClicked: root.close()
                }
                Button {
                    id: confirm
                    variant: "filled"
                    icon: root.inLibrary !== "" || root.view === "steam" ? "" : "add"
                    enabled: root.phase !== "adding" && (root.view === "steam" || root.inLibrary !== ""
                             || titleInput.text.trim() !== "")
                    label: root.inLibrary !== ""
                           //% "Open"
                           ? qsTrId("add.sheet.open")
                           : root.view === "steam"
                             //% "Got it"
                             ? qsTrId("add.sheet.ok")
                             //% "Add"
                             : qsTrId("add.sheet.add")
                    onClicked: root.confirmed()
                }
            }
        }
    }
}
