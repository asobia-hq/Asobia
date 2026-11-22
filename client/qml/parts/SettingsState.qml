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
Item {
    id: prefs

    required property var backend
    required property var shell

    // key -> value, every key of the allowlist.
    property var values: JSON.parse(backend.settingDefaults())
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
        apply(key, true)
        backend.setSetting(key, JSON.stringify(v))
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
        return lang === "en" || lang === "ru" ? lang : envLanguage
    }
    readonly property bool brandColours: values["ui.color_source"] === "brand"
    readonly property bool showNotInstalled: values["library.show_not_installed"] !== false
    readonly property var hiddenAccounts: values["library.hidden_accounts"] || []

    function apply(key, animate) {
        switch (key) {
        case "ui.theme":
            Theme.setDark(wantsDark(), animate)
            break
        case "ui.color_source":
            shell.colourSourceChanged(animate)
            break
        case "ui.reduce_motion":
            Theme.reducedMotion = systemReducedMotion || values["ui.reduce_motion"] === true
            break
        case "ui.language": {
            const code = languageCode()
            if (code !== language) {
                if (backend.setLanguage(code))
                    language = code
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
            break
        }
    }
    function applyAll(animate) {
        for (const key of Object.keys(values))
            apply(key, animate)
    }

    // The language the window started in (main.rs: ASOBIA_LANG, else the system's).
    Component.onCompleted: language = envLanguage
    onSystemReducedMotionChanged: apply("ui.reduce_motion", false)

    Connections {
        target: prefs.backend
        // The daemon's values (once per load): they replace the defaults and apply, without
        // motion the first time (the window opens in them).
        function onSettingsJsonChanged() {
            prefs.values = JSON.parse(prefs.backend.settingsJson)
            prefs.applyAll(prefs.daemonSeen)
            prefs.daemonSeen = true
        }
        function onSettingSaved(key, value, errorKind) {
            prefs.lastError = errorKind
            if (errorKind === "") {
                prefs.saved(key, JSON.parse(value))
                return
            }
            prefs.backend.log("settings: " + key + " not kept: " + errorKind)
            // Without a daemon the page says so once; a daemon that refused tells it now.
            if (prefs.available)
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
