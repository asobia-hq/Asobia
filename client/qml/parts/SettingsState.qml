import QtQuick
import Asobia.Kit
import Asobia.App

// The user's settings in the window: their values, and what each one changes. The daemon owns
// them (`settings.get` / `settings.set`, docs/spec/ipc.md, "Settings"); the backend hands over
// every key of the protocol's allowlist with a value that fits it, the daemon's or the default
// (also when there is no daemon: `available` is false then, and changes apply to this window
// only). A change applies at once and goes to the daemon in the background; nothing waits for
// it.
//
// "system" means the environment's choice for the theme and the language: ASOBIA_THEME and
// ASOBIA_LANG when set (development and the smoke test), else the operating system's.
//
// Order and ownership:
// - The window opens in the appearance it kept from its last run (Backend.keptLook, theme,
//   colour source, less motion, language; src/look_cache.rs), so the first frame is not the
//   defaults; the daemon's values replace them when they arrive.
// - Changes go to the daemon one after another in the order they were made (the backend's
//   settings worker). A change the user made wins over daemon values that arrive while it is
//   on its way (`pending`): a late load never undoes it.
// - A change the daemon refuses is taken back on screen to the daemon's last value. Without a
//   daemon nothing is taken back: changes then last for this window (the page says so).
Item {
    id: prefs

    required property var backend
    required property var shell

    // key -> value, every key of the allowlist: the defaults, with the kept appearance over
    // them, until the daemon's values arrive.
    property var values: Object.assign(JSON.parse(backend.settingDefaults()), JSON.parse(backend.keptLook()))
    // The values the daemon has confirmed (read or stored), to take a refused change back to.
    property var confirmed: ({})
    // key -> how many changes of it are on their way to the daemon.
    property var pending: ({})
    readonly property var lookKeys: ["ui.theme", "ui.color_source", "ui.color_seed", "ui.reduce_motion", "ui.language"]
    readonly property bool available: backend.settingsState === "ready"
    readonly property bool loaded: backend.settingsState !== "idle"
    // The system's own "less motion" (Windows: "Animation effects" off), from the window frame.
    property bool systemReducedMotion: false
    // The language the window shows now ("" for the system's).
    property string language: ""
    // The daemon's values arrived once (later ones, after a reload, apply with motion).
    property bool daemonSeen: false
    // The last failure of a change ("" for none), for the page and the smoke test.
    property string lastError: ""
    readonly property string envTheme: backend.env("ASOBIA_THEME")
    readonly property string envLanguage: backend.env("ASOBIA_LANG")

    signal saved(string key, var value)

    function value(key) {
        return values[key]
    }
    // Changes one setting: applies it now, keeps it in the daemon.
    function set(key, v) {
        if (JSON.stringify(values[key]) === JSON.stringify(v))
            return
        const next = Object.assign({}, values)
        next[key] = v
        values = next
        pending[key] = (pending[key] || 0) + 1
        apply(key, true)
        keepLook()
        backend.setSetting(key, JSON.stringify(v))
    }
    // The appearance for the next start.
    function keepLook() {
        const look = {}
        for (const key of lookKeys)
            look[key] = values[key]
        backend.keepLook(JSON.stringify(look))
    }
    // The daemon's values: each replaces the shown one, but for a key the user changed and
    // whose change is still on its way.
    function takeDaemonValues(daemon, animate) {
        confirmed = Object.assign({}, daemon)
        const next = Object.assign({}, values)
        const changed = []
        for (const key of Object.keys(daemon)) {
            if ((pending[key] || 0) > 0)
                continue
            if (JSON.stringify(next[key]) !== JSON.stringify(daemon[key])) {
                next[key] = daemon[key]
                changed.push(key)
            }
        }
        values = next
        for (const key of changed)
            apply(key, animate)
        keepLook()
    }

    // ---- what each setting does
    function systemDark() {
        if (envTheme === "light")
            return false
        if (envTheme === "dark")
            return true
        // Unknown (no system preference, the offscreen smoke test): the dark look, as always.
        return Qt.styleHints.colorScheme !== Qt.ColorScheme.Light
    }
    function wantsDark() {
        const theme = values["ui.theme"]
        return theme === "light" ? false : (theme === "dark" ? true : systemDark())
    }
    function languageCode() {
        const lang = values["ui.language"]
        // The daemon keeps only codes of the window's languages (or "system"), so any other
        // value is "system": the start language, which is the system's unless the environment
        // names one.
        return lang !== undefined && lang !== "system" && lang !== "" ? lang : envLanguage
    }
    // "My colour" is chosen: the window wears `ui.color_seed` (also when a game is tinted).
    readonly property bool customColours: values["ui.color_source"] === "custom"
    // The seed whose scheme the window wears when nothing is tinted ("" for the default one,
    // the window's idle colour).
    readonly property string colourSeed: customColours ? (values["ui.color_seed"] || "") : ""
    readonly property bool showNotInstalled: values["library.show_not_installed"] !== false
    readonly property var hiddenAccounts: values["library.hidden_accounts"] || []

    function apply(key, animate) {
        switch (key) {
        case "ui.theme":
            Theme.setDark(wantsDark(), animate)
            break
        case "ui.color_source":
        case "ui.color_seed":
            shell.colourSourceChanged(animate)
            break
        case "ui.reduce_motion":
            Theme.reducedMotion = systemReducedMotion || values["ui.reduce_motion"] === true
            break
        case "ui.language": {
            const code = languageCode()
            if (code !== language) {
                if (backend.setLanguage(code)) {
                    language = code
                    Format.languageSwitched()
                }
                else
                    backend.log("settings: the language could not be switched")
            }
            break
        }
        case "library.show_not_installed":
        case "library.hidden_accounts":
            backend.setLibraryBase(showNotInstalled, hiddenAccounts)
            break
        case "trailers.play":
            Theme.trailersOn = values["trailers.play"] !== false
            // Off: no page keeps following a trailer download (as when a page closes).
            if (!Theme.trailersOn)
                shell.stopTrailers()
            break
        case "trailers.download":
            // Off: the daemon fetches nothing more; the window stops asking how downloads stand.
            if (values["trailers.download"] === false)
                shell.stopTrailers()
            break
        }
    }
    function applyAll(animate) {
        for (const key of Object.keys(values))
            apply(key, animate)
    }

    // The language the window started in (main.rs: ASOBIA_LANG, else the kept one, else the
    // system's).
    Component.onCompleted: language = backend.startLanguage()
    onSystemReducedMotionChanged: apply("ui.reduce_motion", false)

    Connections {
        target: prefs.backend
        // After every reading of the settings (a failed one keeps what the window has).
        function onSettingsLoaded() {
            if (!prefs.available)
                return
            prefs.takeDaemonValues(JSON.parse(prefs.backend.settingsJson), prefs.daemonSeen)
            prefs.daemonSeen = true
        }
        function onSettingSaved(key, value, errorKind) {
            prefs.pending[key] = Math.max(0, (prefs.pending[key] || 0) - 1)
            prefs.lastError = errorKind
            if (errorKind === "") {
                const stored = JSON.parse(value)
                prefs.confirmed[key] = stored
                prefs.saved(key, stored)
                return
            }
            prefs.backend.log("settings: " + key + " not kept: " + errorKind)
            // Without a daemon the change stays for this window (the page says so); a daemon
            // that refused it: back to its last value once no newer change is on its way.
            if (!prefs.available)
                return
            if (prefs.pending[key] === 0 && prefs.confirmed[key] !== undefined) {
                const next = Object.assign({}, prefs.values)
                next[key] = prefs.confirmed[key]
                prefs.values = next
                prefs.apply(key, true)
                prefs.keepLook()
            }
            prefs.shell.notify(Format.errorKind(errorKind), "info")
        }
    }
    // "system" follows the system's light or dark while the window runs.
    Connections {
        target: Qt.styleHints
        function onColorSchemeChanged() {
            if (prefs.values["ui.theme"] === "system")
                prefs.apply("ui.theme", true)
        }
    }
}
