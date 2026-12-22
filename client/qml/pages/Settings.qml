pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Effects
import Asobia.Kit
import Asobia.App

// The settings page: every setting on one scrolling page, in sections, with the search on top.
//
// - Wide (the content beside a list of sections): the list on the left jumps to a section and
//   follows the one in view. Narrow: one column, the list goes.
// - The settings are data (`sections` below): a row says what it is (`kind`), which setting it
//   shows (`key`), its words and its search words. The search filters the rows (every word
//   typed must be in the row's title, text, search words or section) and marks the match in
//   the title; sections without a match go.
// - A change applies at once (parts/SettingsState.qml); nothing to save. Clearing the trailer
//   cache, which cannot be taken back, asks inside its row first.
// - The window's colour ("color") is the game's or a colour of one's own, chosen in a colour
//   picker under the row (parts/ColourPicker.qml; the hand-picked `seedColours` are its quick
//   picks); the language ("language") opens a centred dialog with every language
//   (`languages`, one list: adding one is one entry).
// - Without a daemon the page shows the defaults and says calmly that changes last only until
//   the window closes.
//
// The look is the kit's (SettingRow, SectionHeader, Switch, ButtonGroup); the design session can
// restyle it there without touching this page.
Item {
    id: page

    required property var shell
    required property var backend
    required property var prefs
    required property real side
    property string findHint: ""
    property real trailingInset: 0
    // Room the shell keeps free at the bottom for its snackbar (Main.qml): the page at its end
    // glides its last rows up above it.
    property real bottomInset: 0

    readonly property alias search: search
    readonly property alias view: view
    readonly property alias nav: nav
    readonly property bool wide: width >= 1080
    readonly property real navWidth: 248
    // The rows grow with the window up to a reading width, and the whole block (the list of
    // sections and the rows) stands in the middle of what is left, so a wide window has no
    // empty field on the right (the author, 01.12.2026). The search lines up with the block.
    readonly property real rowsMaxWidth: 1000
    readonly property real navRoom: wide ? navWidth + 48 : 0
    readonly property real contentWidth: Math.max(0, Math.min(rowsMaxWidth, width - 2 * side - navRoom))
    readonly property real blockX: side + Math.max(0, Math.round((width - 2 * side - navRoom - contentWidth) / 2))
    readonly property real contentX: blockX + navRoom
    // The width the whole block takes at its widest: the list of sections and the rows at
    // their reading width, with the side margins. The window gives the settings this much
    // when it has room for it beside what they come over (Main.qml, the settings sheet).
    readonly property real fullWidth: navWidth + 48 + rowsMaxWidth + 2 * side
    // The section in view (or chosen in the list).
    property int current: 0
    readonly property string query: search.query.trim()
    readonly property var tokens: query === "" ? [] : query.toLocaleLowerCase().split(/\s+/)

    // ---- the trailer cache (trailers.cache.*), asked whenever the page opens
    property real cacheBytes: -1
    property int cacheTrailers: 0
    property real cacheLimit: 0
    property bool confirmClear: false
    property bool clearing: false
    function refreshCache() {
        if (backend.canTrailerCache)
            backend.requestTrailerCache()
        else
            cacheBytes = -1
    }
    Connections {
        target: page.backend
        function onTrailerCacheReady(bytes, trailers, limit, errorKind) {
            page.cacheBytes = errorKind === "" ? bytes : -1
            page.cacheTrailers = trailers
            page.cacheLimit = limit
        }
        function onTrailerCacheCleared(freed, left, errorKind) {
            // The size first: the row decides where the focus goes when the question closes.
            if (errorKind === "") {
                page.cacheBytes = left
                if (left <= 0)
                    page.cacheTrailers = 0
            }
            page.clearing = false
            page.confirmClear = false
            if (errorKind !== "") {
                page.shell.notify(Format.errorKind(errorKind), "info")
                return
            }
            if (left > 0)
                //% "Freed %1. %2 is in use and stays."
                page.shell.notify(qsTrId("settings.cache.freed_some").arg(Format.bytes(freed)).arg(Format.bytes(left)), "hard_drive")
            else
                //% "Freed %1"
                page.shell.notify(qsTrId("settings.cache.freed").arg(Format.bytes(freed)), "hard_drive")
            page.refreshCache()
        }
    }

    // Opened: start at the top, with a fresh cache size.
    function opened() {
        refreshCache()
        confirmClear = false
    }
    // The keyboard's way in.
    function focusStart() {
        if (wide)
            nav.forceActiveFocus()
        else
            search.focusSearch()
    }
    // The row of a setting (SettingsEntry), or null.
    function entryFor(key) {
        const walk = item => {
            for (let i = 0; i < item.children.length; i++) {
                const c = item.children[i]
                if (c.row !== undefined && c.kind !== undefined && c.row.key === key)
                    return c
                const found = walk(c)
                if (found)
                    return found
            }
            return null
        }
        return walk(column)
    }
    // Where the keyboard goes when the cache's controls cannot keep it (Clear turned
    // disabled after Delete): the row above, the trailer download switch.
    function focusAfterCache() {
        const row = entryFor("trailers.download")
        if (row)
            row.forceActiveFocus()
        else
            focusStart()
    }

    // Esc on the page: closes the confirmation, else clears the search. False when there was
    // nothing to close (the window then leaves the page).
    function dismiss() {
        if (confirmClear) {
            confirmClear = false
            return true
        }
        if (search.query !== "") {
            search.clearSearch()
            return true
        }
        return false
    }

    // The languages the window speaks, in one list the language row and its dialog are built
    // from (parts/LanguageSheet.qml): "System" first, each language then in its own words.
    // Adding a language is one entry here, one value in the daemon's allowlist, one in `LANGUAGES` of
    // src/main.rs and of build.rs, and its i18n/asobia_<code>.ts.
    readonly property var languages: [
        { value: "system", label: qsTrId("settings.theme.system") },
        { value: "en", label: "English" },
        { value: "ru", label: "Русский" },
        // The rest are machine drafts that wait for a native speaker's review (README.md,
        // "Translations"). The codes are Qt locale names, the daemon's allowlist's too.
        { value: "zh_CN", label: "简体中文" },
        { value: "es", label: "Español" },
        { value: "pt_BR", label: "Português (Brasil)" },
        { value: "de", label: "Deutsch" },
        { value: "fr", label: "Français" },
        { value: "ja", label: "日本語" },
        { value: "ko", label: "한국어" }
    ]
    // The quick picks of "My colour" (the row of kind "color"): hand-picked, well apart on
    // the hue wheel and mid in tone, so the Material 3 scheme each seeds stays calm and
    // readable (the window wears the seed at once). The blue one is the seed the daemon
    // defaults to, the old brand colour.
    readonly property var seedColours: [
        //% "Red"
        { value: "#c03a2b", name: qsTrId("settings.color.red") },
        //% "Orange"
        { value: "#d96a1e", name: qsTrId("settings.color.orange") },
        //% "Amber"
        { value: "#c99117", name: qsTrId("settings.color.amber") },
        //% "Yellow"
        { value: "#b8a51c", name: qsTrId("settings.color.yellow") },
        //% "Green"
        { value: "#4c8c2b", name: qsTrId("settings.color.green") },
        //% "Teal"
        { value: "#00876c", name: qsTrId("settings.color.teal") },
        //% "Sky blue"
        { value: "#1c87b5", name: qsTrId("settings.color.sky") },
        //% "Blue"
        { value: "#1e50a2", name: qsTrId("settings.color.blue") },
        //% "Indigo"
        { value: "#4a3fa8", name: qsTrId("settings.color.indigo") },
        //% "Violet"
        { value: "#7a2fa0", name: qsTrId("settings.color.violet") },
        //% "Purple"
        { value: "#a02a8c", name: qsTrId("settings.color.purple") },
        //% "Pink"
        { value: "#cc3d76", name: qsTrId("settings.color.pink") }
    ]
    // The language row (kind "language"): its choice is a centred dialog over the whole
    // window, hosted by the shell (parts/LanguageSheet.qml). The row's button is handed over,
    // so the focus comes back to it.
    function chooseLanguage() {
        const entry = entryFor("ui.language")
        shell.chooseLanguage(entry ? entry.languageButton : null)
    }

    // ================================================================ the settings, as data
    //
    // kind: "switch" (a setting that is on or off), "choice" (one of `options`), "color" (the
    // window's colour: one of `options` and, for "My colour", the colour picker under the row
    // with the `seeds` as its quick picks),
    // "language" (a row that opens the dialog of `languages`), "account" (a store account
    // shown or hidden), "epic_card" (Epic's card, parts/EpicCard.qml), "epic_account" (an Epic
    // account: Sign out, or Sign in again), "epic_add" (Add an Epic account), "cache", "note"
    // (words only), "licence", "caption" (a label that
    // starts a new group), "soon", "about".
    // Epic's accounts through legendary (protocol 1.17): the daemon's state as JSON
    // (src/epic_link.rs), {} without them.
    readonly property var epic: {
        try {
            return JSON.parse(page.backend.epicState)
        } catch (e) {
            return {}
        }
    }
    readonly property bool epicShown: page.backend.canEpic && page.epic.tool !== undefined
    readonly property string epicSignInState: page.epic.signIn ? page.epic.signIn.state : ""
    readonly property bool epicSigningIn: ["downloading", "waiting", "waiting_code", "reading"].indexOf(epicSignInState) >= 0
    // The card is for the sign-in flow. Each profile, even an expired one, has just one
    // account row of its own. Two accounts can have the same display name.
    function epicRows() {
        if (!page.epicShown)
            return []
        const card = {
            kind: "epic_card", key: "epic:card",
            title: qsTrId("epic.card.title"), supporting: qsTrId("epic.card.body"),
            keywords: "epic account legendary connect sign in аккаунт эпик подключить войти"
        }
        const accounts = page.epic.accounts || []
        const unsupported = page.epic.tool.state === "unsupported"
        //% "Epic accounts"
        const rows = [{ kind: "caption", title: qsTrId("settings.epic"), keywords: "epic account legendary аккаунт эпик" }]
        if (accounts.length === 0)
            return rows.concat(card)
        if (page.epicSigningIn || page.epicSignInState === "failed" || unsupported)
            rows.push(card)
        for (const a of accounts) {
            if (rows.some(row => row.account === a.account))
                continue
            //% "Epic account"
            const name = a.name !== "" ? a.name : qsTrId("settings.epic.unnamed")
            rows.push({
                kind: "epic_account", key: a.libraryKey, account: a.account,
                signedIn: a.signedIn === true, title: name, accountName: a.name,
                monogram: page.firstLetter(name), tone: "tertiary",
                supporting: Format.epicAccountLine(a.signedIn === true, a.games, a.installed),
                keywords: "epic account legendary аккаунт эпик"
            })
        }
        rows.push({
            kind: "epic_add", icon: "person_add", tone: "tertiary",
            //% "Add an Epic account"
            title: qsTrId("settings.epic.add"),
            supporting: unsupported
                        //% "I can download Epic games only on Windows for now."
                        ? qsTrId("settings.epic.unsupported")
                        : page.epicSigningIn
                          //% "Waiting for you to sign in to Epic…"
                          ? qsTrId("settings.epic.signing_in")
                          //% "You sign in on Epic's own page. I'll download Epic games through legendary."
                          : qsTrId("settings.epic.add.body"),
            unsupported: unsupported,
            keywords: "epic account legendary add sign in аккаунт эпик добавить войти"
        })
        return rows
    }

    readonly property var sections: {
        const accounts = page.backend.accounts
        const accountRows = []
        for (const key of accounts) {
            // Epic has its own rows, even for profiles with no games in the library.
            if (!key.startsWith("steam-"))
                continue
            const name = page.backend.accountName(key)
            //% "Unnamed account"
            const shown = name !== "" ? name : qsTrId("settings.account.unnamed")
            accountRows.push({
                kind: "account", key: key, title: shown,
                monogram: page.firstLetter(shown),
                avatar: page.backend.accountAvatar(key),
                supporting: "Steam",
                keywords: "account steam аккаунт"
            })
        }
        if (accountRows.length === 0 && !(page.epicShown && (page.epic.accounts || []).length > 0))
            accountRows.push({
                kind: "note", icon: "storefront",
                //% "No Steam accounts yet"
                title: qsTrId("settings.accounts.none"),
                //% "Accounts of Steam on this computer show up here once the library has them."
                supporting: qsTrId("settings.accounts.none.body"),
                keywords: "account steam аккаунт"
            })
        return [
            {
                id: "appearance", icon: "palette", shape: "cookie9",
                //% "Appearance"
                title: qsTrId("settings.appearance"),
                //% "How the window looks and moves"
                supporting: qsTrId("settings.appearance.body"),
                rows: [
                    {
                        kind: "choice", key: "ui.theme", icon: "dark_mode",
                        //% "Theme"
                        title: qsTrId("settings.theme"),
                        //% "Light, dark, or as the system has it"
                        supporting: qsTrId("settings.theme.body"),
                        keywords: "dark light night тёмная светлая ночь",
                        options: [
                            //% "System"
                            { value: "system", icon: "", label: qsTrId("settings.theme.system") },
                            //% "Light"
                            { value: "light", icon: "light_mode", label: qsTrId("settings.theme.light") },
                            //% "Dark"
                            { value: "dark", icon: "dark_mode", label: qsTrId("settings.theme.dark") }
                        ]
                    },
                    {
                        kind: "color", key: "ui.color_source", icon: "color_lens",
                        //% "Window colour"
                        title: qsTrId("settings.color"),
                        //% "From the game you look at, or a colour of your own"
                        supporting: qsTrId("settings.color.body"),
                        keywords: "color colour cover tint palette seed swatch picker hex code цвет обложка палитра свой оттенок код",
                        seeds: page.seedColours,
                        options: [
                            //% "From the game"
                            { value: "cover", icon: "photo_library", label: qsTrId("settings.color.cover") },
                            //% "My colour"
                            { value: "custom", icon: "palette", label: qsTrId("settings.color.custom") }
                        ]
                    },
                    {
                        kind: "switch", key: "ui.reduce_motion", icon: "bolt",
                        //% "Less motion"
                        title: qsTrId("settings.motion"),
                        //% "Shorter, calmer movement, and no trailers"
                        supporting: qsTrId("settings.motion.body"),
                        keywords: "motion animation reduce accessibility анимация движение"
                    },
                    {
                        kind: "language", key: "ui.language", monogram: "Aя",
                        //% "Language"
                        title: qsTrId("settings.language"),
                        //% "Changes at once, no restart"
                        supporting: qsTrId("settings.language.body"),
                        keywords: "language english russian язык английский русский",
                        languages: page.languages
                    }
                ]
            },
            {
                id: "library", icon: "stadia_controller", shape: "cookie12",
                //% "Library"
                title: qsTrId("settings.library"),
                //% "Which games the library shows"
                supporting: qsTrId("settings.library.body"),
                rows: [
                    {
                        kind: "switch", key: "library.show_not_installed", icon: "inventory_2",
                        //% "Games that are not installed"
                        title: qsTrId("settings.not_installed"),
                        //% "Games your accounts own or played, ready to download"
                        supporting: qsTrId("settings.not_installed.body"),
                        keywords: "installed download owned установлена скачать"
                    },
                    {
                        kind: "caption",
                        //% "Steam accounts"
                        title: qsTrId("settings.accounts"),
                        keywords: "account steam аккаунт"
                    }
                ].concat(accountRows).concat(page.epicRows())
            },
            {
                id: "trailers", icon: "movie", shape: "clover4",
                //% "Trailers and network"
                title: qsTrId("settings.trailers"),
                //% "What plays, and what Asobia may fetch"
                supporting: qsTrId("settings.trailers.body"),
                rows: [
                    {
                        kind: "switch", key: "trailers.play", icon: "movie",
                        //% "Trailers"
                        title: qsTrId("settings.trailers.play"),
                        //% "On a card you rest on, and behind the game page"
                        supporting: qsTrId("settings.trailers.play.body"),
                        keywords: "video trailer видео трейлер"
                    },
                    {
                        kind: "switch", key: "trailers.sound", icon: "volume_off", soon: true,
                        //% "Trailer sound"
                        title: qsTrId("settings.trailers.sound"),
                        //% "Trailers are silent for now. Sound comes later."
                        supporting: qsTrId("settings.trailers.sound.soon"),
                        keywords: "sound audio volume mute звук громкость"
                    },
                    {
                        kind: "switch", key: "trailers.download", icon: "photo_library",
                        //% "Pictures and trailers from stores"
                        title: qsTrId("settings.trailers.download"),
                        //% "I ask the stores (Steam, Epic) for covers, pictures and trailers and keep them on this computer. Off: I fetch none of them."
                        supporting: qsTrId("settings.trailers.download.pictures"),
                        keywords: "network internet online offline pictures covers images сеть интернет картинки обложки steam epic"
                    },
                    {
                        // D11: the games' own switch (the daemon's `installs.download`).
                        kind: "switch", key: "installs.download", icon: "download",
                        //% "Download games"
                        title: qsTrId("settings.installs.download"),
                        //% "I download Epic games myself, without their launcher. Off: I download no game, and the downloads wait until you turn it back on."
                        supporting: qsTrId("settings.installs.download.body"),
                        keywords: "network internet online offline download games epic install сеть интернет скачивать игры загрузки эпик"
                    }
                ].concat(page.backend.canTrailerQuality ? [
                    // The quality the service takes (protocol 1.10): for the cards, the game
                    // page and the previews, and where the viewer starts.
                    {
                        kind: "choice", key: "trailers.quality", icon: "tune",
                        //% "Trailer quality"
                        title: qsTrId("settings.trailers.quality"),
                        //% "1080p is sharper, but takes more space on disk"
                        supporting: qsTrId("settings.trailers.quality.body"),
                        keywords: "quality resolution hd full 1080 720 480 качество разрешение чёткость",
                        options: [
                            { value: "480", icon: "", label: "480p" },
                            { value: "720", icon: "", label: "720p" },
                            { value: "1080", icon: "", label: "1080p" }
                        ]
                    }
                ] : []).concat([
                    {
                        kind: "cache", icon: "hard_drive",
                        //% "Downloaded trailers"
                        title: qsTrId("settings.cache"),
                        keywords: "cache downloaded disk space clear delete кэш скачанные место очистить удалить"
                    }
                ])
            },
            {
                id: "saves", icon: "cloud_sync", shape: "softBurst",
                //% "Saves"
                title: qsTrId("settings.saves"),
                //% "Copies and putting them back"
                supporting: qsTrId("settings.saves.body"),
                rows: [
                    {
                        kind: "soon", icon: "cloud_sync",
                        //% "Coming soon"
                        title: qsTrId("settings.saves.soon"),
                        //% "A copy before every launch, putting one back in one click and how long copies are kept will be set here. Nothing to set yet."
                        supporting: qsTrId("settings.saves.soon.body"),
                        keywords: "saves snapshot backup rollback restore сейвы сохранения снимки копии бэкап откат возврат"
                    }
                ]
            },
            {
                id: "about", icon: "info", shape: "flower",
                //% "About"
                title: qsTrId("settings.about"),
                //% "Version, licences, how Asobia is made"
                supporting: qsTrId("settings.about.body"),
                rows: [
                    {
                        kind: "about",
                        //% "Asobia %1"
                        title: qsTrId("settings.about.product").arg(page.backend.releaseName()),
                        keywords: "version about asobia версия " + page.backend.appVersion()
                    },
                    {
                        kind: "note", icon: "auto_awesome", tone: "tertiary",
                        //% "Made with AI assistants, openly"
                        title: qsTrId("settings.ai"),
                        //% "Most of the code is written by AI coding assistants, directed by the project's author, who decides what gets built and what ships. Every change passes the same tests and checks."
                        supporting: qsTrId("settings.ai.body"),
                        keywords: "ai assistant ии ассистент"
                    },
                    {
                        kind: "caption",
                        //% "Made with"
                        title: qsTrId("settings.licences"),
                        keywords: "licence license open source лицензия"
                    },
                    {
                        kind: "licence", icon: "deployed_code", licence: "LGPL-3.0",
                        title: "Qt 6",
                        //% "The window's toolkit, as separate libraries you can replace"
                        supporting: qsTrId("settings.licence.qt"),
                        keywords: "licence license qt lgpl лицензия"
                    },
                    {
                        kind: "licence", icon: "movie_creation", licence: "LGPL-2.1+",
                        title: "FFmpeg",
                        //% "Plays the trailers, through Qt Multimedia, as separate libraries"
                        supporting: qsTrId("settings.licence.ffmpeg"),
                        keywords: "licence license ffmpeg lgpl video лицензия"
                    },
                    {
                        kind: "licence", icon: "keyboard", licence: "OFL-1.1",
                        title: "Roboto Flex",
                        //% "The typeface"
                        supporting: qsTrId("settings.licence.font"),
                        keywords: "licence license font typeface шрифт лицензия"
                    },
                    {
                        kind: "licence", icon: "apps", licence: "Apache-2.0",
                        title: "Material Symbols, Material shapes",
                        //% "The icons, and the shapes of buttons and badges"
                        supporting: qsTrId("settings.licence.material"),
                        keywords: "licence license icons material apache иконки лицензия"
                    },
                    {
                        kind: "licence", icon: "extension", licence: "MIT · Apache-2.0",
                        //% "Rust libraries"
                        title: qsTrId("settings.licence.crates"),
                        //% "cxx-qt, material-colors, serde, rusqlite and others, under MIT, Apache-2.0 and similar licences"
                        supporting: qsTrId("settings.licence.crates.body"),
                        keywords: "licence license crates rust mit apache лицензия"
                    },
                    {
                        kind: "note", icon: "info",
                        //% "Licence texts"
                        title: qsTrId("settings.licence.texts"),
                        //% "The full texts come with the release package, which is not built yet."
                        supporting: qsTrId("settings.licence.texts.body"),
                        keywords: "licence license text лицензия"
                    },
                    {
                        // Programs Asobia runs but does not contain (the Epic consent's "How
                        // it works" leads here).
                        kind: "caption",
                        //% "Other people's programs"
                        title: qsTrId("settings.other_programs"),
                        keywords: "programs legendary epic gpl программы чужие"
                    },
                    {
                        // legendary is not in Asobia's package: it is downloaded only when an
                        // Epic account is added (docs/spec/legendary.md). Its version and its
                        // source link at that version are the daemon's (it pins them); without a
                        // daemon that tells, no version and the project's own page (nothing here
                        // to keep in step with the pin by hand).
                        kind: "licence", icon: "download", licence: "GPL-3.0-or-later",
                        title: ["legendary", (page.epic.tool && page.epic.tool.version) || ""].filter(t => t !== "").join(" "),
                        //% "Downloads Epic games. A program of its own, downloaded only when you add an Epic account, never changed. Its source: %1"
                        supporting: qsTrId("settings.licence.legendary")
                                    .arg((page.epic.tool && page.epic.tool.source) || "https://github.com/legendary-gl/legendary"),
                        keywords: "licence license legendary epic gpl лицензия"
                    }
                ]
            }
        ]
    }

    // The first letter of a name for its monogram (Format.firstLetter: one rule for every
    // account's monogram in the window).
    function firstLetter(name) {
        return Format.firstLetter(name)
    }

    // Every word of the search is in the row (its words, its search words, its section).
    function matches(row, section) {
        if (tokens.length === 0)
            return true
        const text = [row.title, row.supporting || "", row.keywords || "", section.title]
                     .join(" ").toLocaleLowerCase()
        return tokens.every(t => text.indexOf(t) >= 0)
    }
    // The sections with the rows that match, each row with its place in its group (the group's
    // corners): [{ section, index, items: [{ row, first, last }] }].
    readonly property var shown: {
        const out = []
        for (let s = 0; s < sections.length; s++) {
            const section = sections[s]
            const groups = [[]]
            for (const row of section.rows) {
                if (row.kind === "caption")
                    groups.push([row])
                else if (matches(row, section))
                    groups[groups.length - 1].push(row)
            }
            const items = []
            for (const group of groups) {
                const rows = group.filter(r => r.kind !== "caption")
                if (rows.length === 0)
                    continue
                if (group[0].kind === "caption")
                    items.push({ row: group[0], first: true, last: true })
                rows.forEach((r, i) => items.push({ row: r, first: i === 0, last: i === rows.length - 1 }))
            }
            if (items.length > 0)
                out.push({ section: section, index: s, items: items })
        }
        return out
    }
    readonly property int rowCount: {
        let n = 0
        for (const s of shown)
            n += s.items.filter(i => i.row.kind !== "caption").length
        return n
    }
    readonly property bool nothingFound: query !== "" && shown.length === 0

    // ================================================================ scrolling
    readonly property int wheelLines: Qt.styleHints.wheelScrollLines
    readonly property real wheelStep: wheelLines > 0 && wheelLines <= 20 ? wheelLines * Theme.wheelLine
                                                                         : Math.max(Theme.wheelLine, view.height - Theme.wheelLine)
    function clampScroll(y) {
        return Math.max(0, Math.min(Math.max(0, view.contentHeight - view.height), y))
    }
    function glideTo(y) {
        view.cancelFlick()
        if (!glide.running) {
            glide.value = view.contentY
            glide.velocity = 0
        }
        glide.target = clampScroll(y)
        glide.kick()
    }
    Spring {
        id: glide
        motion: "scroll"
        epsilon: 0.5
        onValueChanged: if (running) view.contentY = page.clampScroll(value)
        onSettled: view.contentY = page.clampScroll(target)
    }
    // The list on the left: jump to a section.
    property bool jumping: false
    function goToSection(index) {
        current = index
        const item = sectionItem(index)
        if (!item)
            return
        jumping = true
        jumpEnd.restart()
        glideTo(item.y - 8)
    }
    Timer {
        id: jumpEnd
        interval: Theme.reflowWindow
        onTriggered: page.jumping = false
    }
    function sectionItem(index) {
        for (let i = 0; i < sectionRepeater.count; i++) {
            const item = sectionRepeater.itemAt(i)
            if (item && item.sectionIndex === index)
                return item
        }
        return null
    }
    // The section in view follows the scrolling (not while a jump glides there).
    function followScroll() {
        if (jumping)
            return
        let best = shown.length > 0 ? shown[0].index : 0
        for (let i = 0; i < sectionRepeater.count; i++) {
            const item = sectionRepeater.itemAt(i)
            if (item && item.y - 120 <= view.contentY)
                best = item.sectionIndex
        }
        // Scrolled to the very end: the last section is the one in view.
        if (view.contentY > 0 && view.contentY >= view.contentHeight - view.height - 2 && sectionRepeater.count > 0) {
            const last = sectionRepeater.itemAt(sectionRepeater.count - 1)
            if (last)
                best = last.sectionIndex
        }
        current = best
    }
    onQueryChanged: {
        glide.stop()
        view.contentY = 0
        Qt.callLater(followScroll)
    }

    // A control that takes the keyboard focus scrolls into view: only the keyboard's moves,
    // never a click's focus or the focus coming back after Alt+Tab (kit FocusReveal).
    FocusReveal {
        active: page.visible
        onMoved: item => page.revealFocused(item)
    }
    function revealFocused(item) {
        let inside = false
        for (let p = item; p && !inside; p = p.parent)
            inside = p === column
        if (!inside)
            return
        const top = item.mapToItem(column, 0, 0).y
        if (top - 24 < view.contentY)
            glideTo(top - 24)
        else if (top + item.height + 24 > view.contentY + view.height)
            glideTo(top + item.height + 24 - view.height)
    }

    // ================================================================ layout
    // The page takes every press and hover from what lies under it (the screen the settings
    // came over, a card under the pointer): presses on its empty parts go to a handler that
    // grabs them.
    // Below the top bar only: the bar's empty parts move the window, as the library's do
    // (WindowFrame counts an item with a tap handler as a control; the author, 01.12.2026).
    Item {
        y: Theme.topBarHeight
        width: page.width
        height: Math.max(0, page.height - y)
        TapHandler {
            acceptedButtons: Qt.AllButtons
            gesturePolicy: TapHandler.WithinBounds
        }
    }
    HoverHandler {
        blocking: true
    }

    // The tab order follows the tree: the search, the list of sections, then the rows. The
    // search and the list float over the scrolling rows (z).
    // ---- the top bar: the search, floating over the page like the library's
    Item {
        id: topBar
        z: 2
        width: page.width
        height: Theme.topBarHeight
        HoverHandler {
            blocking: true
        }
        Spring {
            id: barLift
            motion: "effectsDefault"
            target: view.contentY > 1 ? 1 : 0
        }
        RectangularShadow {
            x: search.x
            y: search.y
            width: search.width
            height: search.height
            radius: search.height / 2
            offset.y: 2
            blur: 10
            color: Theme.alpha(Theme.shadow, 0.3 * barLift.value)
            visible: barLift.value > 0.01
        }
        SearchBar {
            id: search
            x: page.blockX - 8
            y: 16
            restWidth: Math.min(520, page.width * 0.42)
            focusWidth: Math.min(720, page.width * 0.6)
            //% "Search the settings"
            placeholder: qsTrId("settings.search")
            clearTip: qsTrId("library.search.clear")
            shortcutHint: page.findHint
            leaveHint: qsTrId("library.search.leave_hint")
            onLeaveDown: page.focusStart()
        }
    }
    // ---- the list of sections (wide), under the headline
    Item {
        id: navColumn
        visible: page.wide && !page.nothingFound
        z: 1
        x: page.blockX
        y: Theme.topBarHeight + 8
        width: page.navWidth
        height: page.height - y
        M3Text {
            id: headline
            role: "displaySmall"
            sizeOverride: Theme.pageTitleSize
            weight: Theme.weightPageTitle
            widthAxis: 112
            font.letterSpacing: Theme.pageTitleTracking
            width: parent.width
            // A longer word ("Einstellungen") gets smaller type before it is cut.
            fontSizeMode: Text.HorizontalFit
            minimumPixelSize: Theme.pageTitleSize * 0.6
            elide: Text.ElideRight
            text: qsTrId("nav.settings")
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }
        SettingsNav {
            id: nav
            y: headline.height + 28
            width: parent.width
            sections: page.shown.map(s => ({ icon: s.section.icon, title: s.section.title }))
            current: Math.max(0, page.shown.findIndex(s => s.index === page.current))
            onActivated: index => {
                if (index >= 0 && index < page.shown.length)
                    page.goToSection(page.shown[index].index)
            }
        }
    }

    ScrollEnd {
        view: page.view
        body: page.view.body
        room: page.bottomInset
    }

    Flickable {
        id: view
        anchors.fill: parent
        anchors.topMargin: Theme.topBarHeight
        contentWidth: width
        readonly property real body: column.y + column.height + 64
        contentHeight: body + page.bottomInset
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        flickDeceleration: 2600
        maximumFlickVelocity: 5200
        onContentYChanged: page.followScroll()
        onContentHeightChanged: Qt.callLater(page.followScroll)
        WheelHandler {
            target: null
            orientation: Qt.Vertical
            acceptedModifiers: Qt.NoModifier
            onWheel: event => {
                if (event.pixelDelta.y !== 0) {
                    glide.stop()
                    view.contentY = page.clampScroll(view.contentY - event.pixelDelta.y)
                } else if (event.angleDelta.y !== 0) {
                    const from = glide.running ? glide.target : view.contentY
                    page.glideTo(from - event.angleDelta.y / 120 * page.wheelStep)
                }
            }
        }

        Column {
            id: column
            x: page.contentX
            y: 8
            width: page.contentWidth
            spacing: 40

            // The page's headline sits here when the list of sections is not shown.
            M3Text {
                visible: !page.wide
                role: "displaySmall"
                sizeOverride: Theme.pageTitleSize
                weight: Theme.weightPageTitle
                widthAxis: 112
                font.letterSpacing: Theme.pageTitleTracking
                text: qsTrId("nav.settings")
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }

            // No daemon: the defaults, said calmly.
            Surface {
                id: offline
                visible: page.prefs.loaded && !page.prefs.available
                width: parent.width
                height: offlineText.height + 32
                role: "surfaceContainerHigh"
                radius: Theme.cornerLargeIncreased
                Accessible.role: Accessible.StaticText
                Accessible.name: offlineText.text
                Icon {
                    x: 20
                    y: 16
                    name: "info"
                    color: Theme.primary
                }
                M3Text {
                    id: offlineText
                    x: 20 + Theme.iconMedium + 16
                    y: 16
                    width: parent.width - x - 20
                    role: "bodyLarge"
                    wrapMode: Text.WordWrap
                    //% "The Asobia service is not reachable, so these are the defaults. Changes apply to this window until it closes."
                    text: qsTrId("settings.offline")
                }
            }

            EmptyState {
                visible: page.nothingFound
                width: parent.width
                height: 420
                shape: "softBurst"
                icon: "search"
                //% "No setting matches “%1”"
                title: qsTrId("settings.nothing").arg(page.query)
                //% "Try another word, or clear the search"
                body: qsTrId("settings.nothing.body")
                //% "Clear the search"
                action: qsTrId("settings.nothing.clear")
                onActionTriggered: page.search.clearSearch()
            }

            Repeater {
                id: sectionRepeater
                model: page.shown
                delegate: Column {
                    id: sectionBox
                    required property var modelData
                    readonly property int sectionIndex: modelData.index
                    readonly property var section: modelData.section
                    width: column.width
                    spacing: 2

                    SectionHeader {
                        width: parent.width
                        icon: sectionBox.section.icon
                        shape: sectionBox.section.shape
                        title: sectionBox.section.title
                        supporting: sectionBox.section.supporting
                        active: page.current === sectionBox.sectionIndex
                    }
                    Item {
                        width: 1
                        height: 10
                    }
                    Repeater {
                        model: sectionBox.modelData.items
                        delegate: Loader {
                            id: entry
                            required property var modelData
                            readonly property var row: modelData.row
                            width: sectionBox.width
                            sourceComponent: row.kind === "caption" ? captionRow
                                           : row.kind === "soon" ? soonRow
                                           : row.kind === "epic_card" ? epicCardRow
                                           : row.kind === "about" ? aboutRow : settingRow

                            Component {
                                id: epicCardRow
                                EpicCard {
                                    page: page
                                    shell: page.shell
                                    backend: page.backend
                                    first: entry.modelData.first
                                    last: entry.modelData.last
                                }
                            }

                            Component {
                                id: captionRow
                                Item {
                                    height: caption.height + 22
                                    M3Text {
                                        id: caption
                                        x: 4
                                        y: 14
                                        role: "titleSmall"
                                        emphasized: true
                                        text: entry.row.title
                                        color: Theme.primary
                                        Accessible.role: Accessible.Heading
                                        Accessible.name: text
                                    }
                                }
                            }
                            Component {
                                id: settingRow
                                SettingsEntry {
                                    page: page
                                    prefs: page.prefs
                                    entry: entry.modelData
                                }
                            }
                            Component {
                                id: soonRow
                                Surface {
                                    height: soonTexts.height + 48
                                    role: "surfaceContainer"
                                    radius: Theme.cornerLargeIncreased
                                    Accessible.role: Accessible.StaticText
                                    Accessible.name: entry.row.title + ". " + entry.row.supporting
                                    MorphShape {
                                        id: soonShape
                                        x: 24
                                        y: 24
                                        width: 64
                                        height: 64
                                        from: "cookie12"
                                        to: "cookie12"
                                        color: Theme.tertiaryContainer
                                    }
                                    Icon {
                                        anchors.centerIn: soonShape
                                        name: entry.row.icon
                                        size: Theme.iconLarge
                                        filled: true
                                        color: Theme.contentTertiaryContainer
                                    }
                                    Column {
                                        id: soonTexts
                                        x: soonShape.x + soonShape.width + 20
                                        y: 24
                                        width: parent.width - x - 24
                                        spacing: 4
                                        M3Text {
                                            role: "titleLarge"
                                            emphasized: true
                                            text: entry.row.title
                                        }
                                        M3Text {
                                            width: parent.width
                                            role: "bodyMedium"
                                            text: entry.row.supporting
                                            color: Theme.contentSurfaceVariant
                                            wrapMode: Text.WordWrap
                                        }
                                    }
                                }
                            }
                            Component {
                                id: aboutRow
                                Surface {
                                    height: 112
                                    role: "surfaceContainer"
                                    radius: Theme.cornerLargeIncreased
                                    bottomLeftRadius: entry.modelData.last ? Theme.cornerLargeIncreased : Theme.cornerExtraSmall
                                    bottomRightRadius: bottomLeftRadius
                                    Accessible.role: Accessible.StaticText
                                    Accessible.name: releaseTitle.text + " " + versionText.text
                                    BrandMark {
                                        id: brand
                                        x: 24
                                        anchors.verticalCenter: parent.verticalCenter
                                        width: 64
                                        height: 64
                                        lift: brandLift.value
                                        Spring {
                                            id: brandLift
                                            motion: "spatialFast"
                                            target: brandHover.hovered ? 1 : 0
                                        }
                                        HoverHandler {
                                            id: brandHover
                                        }
                                    }
                                    Column {
                                        x: brand.x + brand.width + 20
                                        anchors.verticalCenter: parent.verticalCenter
                                        width: parent.width - x - 24
                                        spacing: 2
                                        M3Text {
                                            id: releaseTitle
                                            role: "headlineSmall"
                                            weight: Theme.weightBrand
                                            widthAxis: 112
                                            text: entry.row.title
                                        }
                                        M3Text {
                                            id: versionText
                                            width: parent.width
                                            role: "bodyMedium"
                                            color: Theme.contentSurfaceVariant
                                            elide: Text.ElideRight
                                            readonly property string app: page.backend.appVersion()
                                            readonly property string service: page.backend.serverVersion()
                                            text: service !== "" && service !== app
                                                  //% "Window %1 · service %2"
                                                  ? qsTrId("settings.about.versions").arg(app).arg(service)
                                                  //% "Version %1"
                                                  : qsTrId("settings.about.version").arg(app)
                                        }
                                        M3Text {
                                            width: parent.width
                                            role: "bodyMedium"
                                            color: Theme.contentSurfaceVariant
                                            elide: Text.ElideRight
                                            //% "Open source, MIT OR Apache-2.0. No ads, no telemetry."
                                            text: qsTrId("settings.about.licence")
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

}
