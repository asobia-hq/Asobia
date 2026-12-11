import QtQuick
import Asobia.Kit
import Asobia.App

// The smoke test's walk through adding a game of one's own (parts/AddGame.qml), run by
// Smoke.qml before the settings page; `begin(done)` holds the walk and calls `done` at the end.
// Only against the fake daemon's ordinary library (src/fake_add.rs answers by the path's text;
// no file is read, nothing is started).
//
// No real drag can be made headless, so the walk calls what the window's DropArea calls:
// `dragOver` (the overlay: a game, a file that is not one, two files), `dragLeft`, then
// `dropFiles`. It checks: "Is it X?" asks about the best guess (No keeps the user's title; Yes,
// after picking another guess and back, takes its title and Steam's cover); the library's Add
// button is there with a name and a keyboard path;
// the overlay shows while a file is over the window and says the right thing; a drop opens the
// sheet with the suggested title in the field (focused), the icon and the program's name; the
// title can be changed, and Add puts a new card into the grid (no reset), current, with the
// icon on its drawn card, and says so; the same file again says it is in the library and
// Open opens its page; a Steam link says it comes from Steam; refusals come in words; Esc
// closes the sheet; the Add button with no file picked opens nothing.
//
// Screenshots: ASOBIA_SMOKE_ADD_SHOTS=<folder> saves `overlay-`, `refusal-`, `sheet-` and
// `added-` with `dark.png` and `light.png`, and `already-dark.png`, `steam-dark.png` there;
// ASOBIA_SMOKE_SHOT adds the same with "-add-" in its own name.
Item {
    id: s

    required property var smoke
    readonly property var shell: smoke.shell
    readonly property var backend: smoke.backend
    readonly property var adder: shell.addGame
    property var steps: []
    property var done: null
    property int countBefore: 0
    property int resets: 0
    property string addedId: ""
    property string previewed: ""
    property string theme: ""

    // Made-up files the fake daemon pretends to see. The drive letter is put on at run time:
    // this file ships inside the program, and a whole drive path in it would look like a path
    // from the build machine to check-binary.ps1.
    function fakeFile(drive, path) {
        return "file:///" + drive + ":/" + path
    }
    readonly property string exeUrl: fakeFile("C", "Games/Starfall/Binaries/Win64/Starfall-Win64-Shipping.exe")

    Connections {
        target: s.backend
        function onModelAboutToBeReset() {
            s.resets += 1
        }
    }

    function shot(name) {
        const dir = backend.env("ASOBIA_SMOKE_ADD_SHOTS").replace(/\\/g, "/")
        const file = name + "-" + (Theme.dark ? "dark" : "light")
        if (dir !== "")
            shell.contentItem.grabToImage(r => r.saveToFile(dir + "/" + file + ".png"))
        smoke.shot("-add-" + file)
    }
    function click(item) {
        const p = item.mapToItem(null, item.width / 2, item.height / 2)
        backend.smokePointer(0, p.x, p.y)
        backend.smokePointer(1, p.x, p.y)
        backend.smokePointer(2, p.x, p.y)
    }
    function setTheme(name) {
        shell.prefs.set("ui.theme", name)
    }

    function begin(done) {
        s.done = done
        if (!smoke.ordinary || !backend.canAddGames) {
            smoke.check("add game: the daemon adds games (" + backend.canAddGames + ")", !smoke.ordinary || backend.canAddGames)
            done()
            return
        }
        smoke.hangGuard.interval = smoke.hangGuard.interval + 60000
        smoke.hangGuard.restart()
        theme = shell.prefs.values["ui.theme"] || "system"
        steps = [
            () => {
                const button = shell.libraryView.addButton
                smoke.check("add game: the library's Add button is there, named, on the Tab path",
                            button !== null && button.visible && button.Accessible.name !== "" && button.activeFocusOnTab)
                smoke.check("add game: no overlay, no sheet at rest", !adder.overlay.visible && !adder.sheet.visible)
                // With nothing picked (the smoke test never opens the dialog), nothing opens.
                adder.pick()
            },
            300,
            () => {
                smoke.check("add game: a cancelled pick opens nothing", !adder.sheet.visible && adder.phase === "idle")
                setTheme("dark")
            },
            700,
            // ---- the overlay, while a file is dragged over the window
            () => {
                const taken = adder.dragOver([s.exeUrl])
                smoke.check("add game: a program over the window is taken", taken && adder.dragKind === "game")
            },
            700,
            () => {
                smoke.check("add game: the overlay says it can be dropped (" + adder.overlay.headline.text + ")",
                            adder.overlay.visible && adder.overlay.opacity > 0.9 && adder.overlay.welcome
                            && adder.overlay.headline.text !== "" && adder.overlay.body.text !== "")
                s.shot("overlay")
            },
            // The picture is taken on the next frame.
            300,
            () => adder.dragOver([s.fakeFile("C", "Games/notes.txt")]),
            700,
            () => {
                smoke.check("add game: a file that is not a game gets a gentle refusal",
                            adder.overlay.visible && !adder.overlay.welcome && adder.dragKind === "other")
                s.shot("refusal")
            },
            300,
            // The same two in the light theme.
            () => {
                setTheme("light")
                adder.dragOver([s.exeUrl])
            },
            900,
            () => s.shot("overlay"),
            300,
            () => adder.dragOver([s.fakeFile("C", "Games/notes.txt")]),
            700,
            () => s.shot("refusal"),
            300,
            () => {
                setTheme("dark")
                adder.dragOver([s.fakeFile("C", "a.exe"), s.fakeFile("C", "b.exe")])
                smoke.check("add game: two files at once are one too many", adder.dragKind === "many")
                adder.dragLeft()
            },
            700,
            () => {
                smoke.check("add game: the overlay goes when the drag leaves", !adder.overlay.visible)
                // A drop of a file that is not a game: words, no sheet.
                smoke.check("add game: dropping a text file is refused", !adder.dropFiles([s.fakeFile("C", "Games/notes.txt")]))
                adder.dropFiles([s.fakeFile("C", "Games/missing/gone.exe")])
            },
            500,
            () => {
                smoke.check("add game: a missing program is refused in words (" + shell.snackbar.message + ")",
                            !adder.sheet.visible && adder.phase === "idle" && shell.snackbar.shown && shell.snackbar.message !== "")
                s.countBefore = backend.count
                s.resets = 0
                smoke.check("add game: dropping a program is taken", adder.dropFiles([s.exeUrl]))
            },
            900,
            // ---- the sheet
            () => {
                smoke.check("add game: the sheet opens with the suggested title (" + adder.titleField.text + ")",
                            adder.sheet.visible && adder.phase === "program" && adder.titleField.text === "Starfall")
                smoke.check("add game: the title field has the focus", adder.titleField.activeFocus)
                smoke.check("add game: the sheet shows the program's name and icon",
                            (adder.found.fileName || "") === "Starfall-Win64-Shipping.exe"
                            && (backend.env("ASOBIA_FAKE_COVERS") === "" || (adder.found.icon || "") !== ""))
                smoke.check("add game: the sheet shows the card the game will get",
                            adder.preview.source.toString().startsWith("image://asobia-card/"))
                smoke.check("add game: Add is ready, Cancel is there",
                            adder.confirmButton.enabled && adder.cancelButton.visible)
                return waitUntil(() => adder.guesses.length > 0, 5000)
            },
            () => {
                // "Is it X?": the best guess first, the other one offered; nothing taken yet.
                smoke.check("add game: the sheet asks whether it is the best guess ("
                            + (adder.guess ? adder.guess.title : "none") + ")",
                            adder.guessCard.visible && adder.guess.title === "Starfall: Remastered"
                            && adder.guesses.length === 2 && adder.titleField.text === "Starfall")
                s.shot("sheet")
            },
            300,
            () => setTheme("light"),
            900,
            () => s.shot("sheet"),
            300,
            () => {
                // No: added as it is, the title the user types.
                click(adder.guessNo)
            },
            300,
            () => {
                smoke.check("add game: No hides the question and keeps the title",
                            !adder.guessCard.visible && adder.guessAnswer === "no" && adder.titleField.text === "Starfall")
                adder.titleField.text = "Starfall Odyssey"
            },
            Theme.previewTypingDelay + 100,
            () => {
                s.previewed = adder.preview.source.toString()
                click(adder.confirmButton)
            },
            900,
            () => {
                s.addedId = ""
                for (let i = 0; i < shell.grid.count; i++) {
                    const item = shell.grid.itemAtIndex(i)
                    if (item && item.name === "Starfall Odyssey")
                        s.addedId = item.gameId
                }
                if (s.addedId === "")
                    s.addedId = shell.grid.currentItem ? shell.grid.currentItem.gameId : ""
                const current = shell.grid.currentItem
                smoke.check("add game: Add closes the sheet and the game is one more in the library ("
                            + s.countBefore + " to " + backend.count + ")",
                            !adder.sheet.open && backend.count === s.countBefore + 1)
                smoke.check("add game: the new card came in without a reset of the grid (" + s.resets + ")", s.resets === 0)
                smoke.check("add game: the new game is the current card, with its icon on its cover",
                            current !== null && current.name === "Starfall Odyssey" && current.provider === "manual"
                            && (backend.env("ASOBIA_FAKE_COVERS") === "" || current.icon !== ""))
                smoke.check("add game: it wears the very card the sheet showed",
                            current !== null && s.previewed !== "" && current.cover === s.previewed)
                smoke.check("add game: the window says it was added", shell.snackbar.shown && shell.snackbar.message.indexOf("Starfall Odyssey") >= 0)
                s.shot("added")
            },
            300,
            () => setTheme("dark"),
            900,
            () => s.shot("added"),
            300,
            () => {
                // The same program again: it is in the library already.
                adder.dropFiles([s.exeUrl])
            },
            900,
            () => {
                smoke.check("add game: the same program again says it is in the library, with Open",
                            adder.sheet.visible && adder.inLibrary === s.addedId && adder.confirmButton.enabled
                            && !adder.titleField.enabled)
                s.shot("already")
            },
            300,
            () => click(adder.confirmButton),
            1200,
            () => {
                smoke.check("add game: Open opens the game's page",
                            !adder.sheet.open && shell.detailOpen && shell.selected && shell.selected.gameId === s.addedId)
                shell.closeDetail()
            },
            1200,
            // ---- a Steam link
            () => {
                adder.dropFiles([s.fakeFile("D", "Shortcuts/Lantern%20Tide.url")])
            },
            900,
            () => {
                smoke.check("add game: a Steam link says the game comes from Steam and is in the library",
                            adder.sheet.visible && adder.phase === "steam" && adder.inLibrary === "steam-900001"
                            && adder.inLibraryName === "Lantern Tide")
                s.shot("steam")
            },
            300,
            () => backend.smokeKey(Qt.Key_Escape, 0),
            900,
            () => {
                smoke.check("add game: Esc closes the sheet", !adder.sheet.open && adder.phase === "idle")
                // A shortcut: the sheet says the shortcut's settings come along.
                adder.dropFiles([s.fakeFile("D", "Shortcuts/Moss%20Garden.lnk")])
            },
            900,
            () => {
                smoke.check("add game: a shortcut opens the sheet and says it brings its settings",
                            adder.sheet.visible && adder.found.fromShortcut === true)
                click(adder.cancelButton)
            },
            700,
            () => {
                smoke.check("add game: Cancel closes the sheet and adds nothing",
                            !adder.sheet.open && backend.count === s.countBefore + 1)
                // ---- Play on the new game (the fake daemon's launch starts nothing): nobody
                // knows its saves yet, so the window asks first, then it plays.
                smoke.check("add game: the new game is installed: it has Play", backend.isInstalled(s.addedId) === 1)
                shell.play({ gameId: s.addedId, name: "Starfall Odyssey" })
                return waitUntil(() => shell.launchSheet.open && shell.launchSheet.settled, 5000)
            },
            () => {
                smoke.check("add game: Play on it asks to launch without a copy", shell.launchSheet.open)
                shell.launchSheet.goButton.clicked()
                return waitUntil(() => shell.playStateOf(s.addedId) === "running", 6000)
            },
            () => {
                smoke.check("add game: it plays (" + shell.playStateOf(s.addedId) + ")",
                            shell.playStateOf(s.addedId) === "running" && !shell.launchSheet.open)
                return waitUntil(() => shell.playStateOf(s.addedId) === "idle", 10000)
            },
            () => {
                smoke.check("add game: after the session it says Play again", shell.playStateOf(s.addedId) === "idle")
                // ---- "Is it X?" said yes to, after picking another guess
                s.countBefore = backend.count
                adder.dropFiles([s.fakeFile("C", "Games/Ember%20Tide/ember.exe")])
                return waitUntil(() => adder.sheet.visible && adder.guesses.length > 0, 5000)
            },
            300,
            () => {
                smoke.check("add game: three guesses, the best one asked about first",
                            adder.guesses.length === 3 && adder.guess.title === "Ember Tide" && adder.guessCard.visible)
                // Another guess: the question is about it now.
                adder.guessIndex = 1
            },
            300,
            () => {
                smoke.check("add game: picking another guess asks about it",
                            adder.guess.title === "Ember Tide: Director's Cut" && adder.titleField.text === "Ember Tide")
                adder.guessIndex = 0
                click(adder.guessYes)
            },
            300,
            () => {
                smoke.check("add game: Yes takes the guess's title, and says what it is",
                            adder.guessAnswer === "yes" && !adder.guessCard.visible && adder.titleField.text === "Ember Tide")
                s.shot("guess")
                click(adder.confirmButton)
            },
            900,
            () => {
                const current = shell.grid.currentItem
                smoke.check("add game: the game said yes to is added with its title and Steam's cover ("
                            + (current ? current.name : "none") + ")",
                            !adder.sheet.open && backend.count === s.countBefore + 1 && current !== null
                            && current.name === "Ember Tide"
                            && (backend.env("ASOBIA_FAKE_COVERS") === "" || current.cover !== ""))
                setTheme(s.theme)
            },
            700,
            () => s.done()
        ]
        next()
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
