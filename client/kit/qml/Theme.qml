pragma Singleton
import QtQuick

// Material 3 Expressive tokens for a desktop launcher.
//
// Colour: every role comes from a dynamic scheme that Rust computes from a game's cover
// (material-color-utilities, see the client's src/scheme.rs). Switching game or light/dark never jumps:
// the old and the new scheme are blended in Oklab on an M3 "effects" spring (critically damped,
// no overshoot), so the whole UI re-tints in about a third of a second and can be interrupted
// at any moment (the blend restarts from the colours currently on screen).
QtObject {
    id: theme

    // ------------------------------------------------------------------ colour roles
    // Same order as ROLES in the client's src/scheme.rs. M3 calls the content colours "onPrimary",
    // "onSurface" and so on; QML reads a property named on<Upper>... as a signal handler (the
    // values silently came out black), so here they are "contentPrimary", "contentSurface", ...
    readonly property var roleNames: [
        "primary", "contentPrimary", "primaryContainer", "contentPrimaryContainer",
        "secondary", "contentSecondary", "secondaryContainer", "contentSecondaryContainer",
        "tertiary", "contentTertiary", "tertiaryContainer", "contentTertiaryContainer",
        "error", "contentError", "errorContainer", "contentErrorContainer",
        "surface", "contentSurface", "surfaceVariant", "contentSurfaceVariant",
        "surfaceDim", "surfaceBright", "surfaceContainerLowest", "surfaceContainerLow",
        "surfaceContainer", "surfaceContainerHigh", "surfaceContainerHighest",
        "outline", "outlineVariant", "inverseSurface", "inverseOnSurface", "inversePrimary",
        "scrim", "shadow", "primaryFixed", "primaryFixedDim", "surfaceTint"
    ]
    readonly property int roleCount: 37

    property bool dark: true
    property string sourceColor: "#1e50a2"
    // True while the user drives the UI with the keyboard: focus rings are shown only then
    // (the shell sets it on key presses and clears it on pointer movement).
    property bool keyboard: false
    // The packed scheme currently targeted (dark + light), see setScheme().
    property var _schemeDark: []
    property var _schemeLight: []
    // The running blend, ONE value so that a change of it re-colours the window once: the
    // endpoints as Oklab triples (`from`, `to`), the target as hex strings (`hex`), the
    // blend's step `t` (0..1) and `ready`. Kept as three properties plus the spring's value,
    // a new target re-evaluated every colour binding of the window four times in a row (the
    // smoke test's "blend's start" was 4 to 10 ms); every change here costs one pass.
    property var _state: ({ ready: false, from: [], to: [], hex: [], t: 1 })
    // True while retarget() sets the spring's value by hand: the state is then written once,
    // by retarget(), and not by the spring's change signal as well.
    property bool _holding: false

    // Effects-slow token, written out: a Spring's own default would look the tokens up here.
    property Spring tint: Spring {
        stiffness: 800
        dampingRatio: 1.0
        epsilon: 0.002
        target: 1
    }
    // The blend moves the colours in `blendSteps` even steps, not on every frame: each step
    // re-colours every item of the window, and doing it on every frame of the blend took a
    // frame of 8.5 ms on average (p95 17) at 165 Hz; in 16 steps 6.6 (p95 11), and the steps
    // are too small to see (measured on the GPU with ASOBIA_BENCH=tint, 01.12.2026). 0: every
    // frame (the bench's ASOBIA_BLEND_STEPS sets it, to compare).
    property int blendSteps: 16
    function _stepOf(v) {
        return blendSteps > 0 && v < 0.9995 ? Math.round(v * blendSteps) / blendSteps : v
    }
    // The spring moves every frame; the window's colours only when the step changes.
    property Connections _follow: Connections {
        target: theme.tint
        function onValueChanged() {
            if (theme._holding)
                return
            const t = theme._stepOf(theme.tint.value)
            if (t !== theme._state.t) {
                const st = theme._state
                theme._state = { ready: st.ready, from: st.from, to: st.to, hex: st.hex, t: t }
            }
        }
    }

    function _role(i) {
        const st = _state
        if (!st.ready)
            return "#000000"
        if (st.t >= 0.9995 || st.from.length === 0)
            return st.hex[i]
        const a = st.from[i], b = st.to[i], t = st.t
        return _fromOklab(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t)
    }

    readonly property color primary: _role(0)
    readonly property color contentPrimary: _role(1)
    readonly property color primaryContainer: _role(2)
    readonly property color contentPrimaryContainer: _role(3)
    readonly property color secondary: _role(4)
    readonly property color contentSecondary: _role(5)
    readonly property color secondaryContainer: _role(6)
    readonly property color contentSecondaryContainer: _role(7)
    readonly property color tertiary: _role(8)
    readonly property color contentTertiary: _role(9)
    readonly property color tertiaryContainer: _role(10)
    readonly property color contentTertiaryContainer: _role(11)
    readonly property color error: _role(12)
    readonly property color contentError: _role(13)
    readonly property color errorContainer: _role(14)
    readonly property color contentErrorContainer: _role(15)
    readonly property color surface: _role(16)
    readonly property color contentSurface: _role(17)
    readonly property color surfaceVariant: _role(18)
    readonly property color contentSurfaceVariant: _role(19)
    readonly property color surfaceDim: _role(20)
    readonly property color surfaceBright: _role(21)
    readonly property color surfaceContainerLowest: _role(22)
    readonly property color surfaceContainerLow: _role(23)
    readonly property color surfaceContainer: _role(24)
    readonly property color surfaceContainerHigh: _role(25)
    readonly property color surfaceContainerHighest: _role(26)
    readonly property color outline: _role(27)
    readonly property color outlineVariant: _role(28)
    readonly property color inverseSurface: _role(29)
    readonly property color inverseOnSurface: _role(30)
    readonly property color inversePrimary: _role(31)
    readonly property color scrim: _role(32)
    readonly property color shadow: _role(33)
    readonly property color primaryFixed: _role(34)
    readonly property color primaryFixedDim: _role(35)
    readonly property color surfaceTint: _role(36)
    // A few of the dark scheme's roles, in either theme: what stands on a game's art keeps the
    // dark theme's colours on the light theme's dark island too, so switching the theme does
    // not swap them through a flash (blended like the rest).
    readonly property var _darkExtras: [16, 17, 19, 12]
    readonly property color darkSurface: _role(roleCount)
    readonly property color darkContentSurface: _role(roleCount + 1)
    readonly property color darkContentSurfaceVariant: _role(roleCount + 2)
    // And one of the light scheme's, in either theme (after the dark extras).
    readonly property var _lightExtras: [12]
    // A failure on a game's art (kit ProgressLine, CircularProgress): the error that reads on
    // it whatever the theme: the dark scheme's (light) on dark art, the light scheme's (dark)
    // on the light island.
    readonly property color darkError: _role(roleCount + 3)
    readonly property color lightError: _role(roleCount + 4)

    // What stands on a game's art, worked out from the colour the page gives for it
    // (`contentArt`: light on dark art, the light theme's dark ink on a light island):
    // - the surface that colour stands on, for what is drawn on a fill of it;
    // - the error colour that reads there.
    function inkIsLight(c) { return 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b > 0.5 }
    function artSurfaceFor(contentArt) {
        return inkIsLight(contentArt) ? darkSurface : (dark ? contentSurface : surface)
    }
    function artErrorFor(contentArt) {
        return inkIsLight(contentArt) ? darkError : lightError
    }

    // packed: "#source,<37 dark roles>,<37 light roles>" from Backend.requestScheme().
    function setScheme(packed, animate) {
        if (!packed)
            return false
        const parts = packed.split(",")
        if (parts.length < 1 + 2 * roleCount)
            return false
        sourceColor = parts[0]
        _schemeDark = parts.slice(1, 1 + roleCount)
        _schemeLight = parts.slice(1 + roleCount, 1 + 2 * roleCount)
        _retarget(animate)
        return true
    }
    // A role of the scheme a switch is heading to, as it will be when the blend is over
    // (`darkScheme`: the dark or the light one): for sums that must not follow the blend
    // frame by frame (the game page's veil, worked out once for where it lands).
    function settled(name, darkScheme) {
        const hex = darkScheme ? _schemeDark : _schemeLight
        const i = roleNames.indexOf(name)
        return hex.length === roleCount && i >= 0 ? hex[i] : "#000000"
    }
    function setDark(d, animate) {
        if (d === dark)
            return
        dark = d
        _retarget(animate)
    }
    function _retarget(animate) {
        const scheme = dark ? _schemeDark : _schemeLight
        if (scheme.length !== roleCount || _schemeDark.length !== roleCount || _schemeLight.length !== roleCount)
            return
        const hex = scheme.concat(_darkExtras.map(i => _schemeDark[i]), _lightExtras.map(i => _schemeLight[i]))
        const now = _state
        if (now.hex.length === hex.length && now.hex.every((h, i) => h === hex[i]))
            return
        const to = hex.map(h => _toOklab(h))
        _holding = true
        if (animate && now.ready) {
            // Restart from what is on screen right now: an interrupted blend never jumps.
            const t = now.t
            const from = []
            for (let i = 0; i < hex.length; i++) {
                const a = now.from.length ? now.from[i] : now.to[i]
                const b = now.to[i]
                from.push(t >= 0.9995 ? b : [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t])
            }
            tint.value = 0
            tint.velocity = 0
            _holding = false
            _state = { ready: true, from: from, to: to, hex: hex, t: 0 }
            tint.kick()
        } else {
            tint.snap()
            _holding = false
            _state = { ready: true, from: [], to: to, hex: hex, t: 1 }
        }
    }

    // Oklab (Björn Ottosson): perceptually even blends, hue shifts without a grey middle.
    function _lin(c) { return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4) }
    function _gam(c) {
        const v = c <= 0.0031308 ? 12.92 * c : 1.055 * Math.pow(c, 1 / 2.4) - 0.055
        return Math.min(1, Math.max(0, v))
    }
    function _toOklab(hex) {
        const n = parseInt(hex.substring(1), 16)
        const r = _lin(((n >> 16) & 255) / 255), g = _lin(((n >> 8) & 255) / 255), b = _lin((n & 255) / 255)
        const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
        const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
        const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
        return [0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
                1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
                0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s]
    }
    function _fromOklab(L, A, B) {
        const l = Math.pow(L + 0.3963377774 * A + 0.2158037573 * B, 3)
        const m = Math.pow(L - 0.1055613458 * A - 0.0638541728 * B, 3)
        const s = Math.pow(L - 0.0894841775 * A - 1.2914855480 * B, 3)
        return Qt.rgba(_gam(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
                       _gam(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
                       _gam(-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s), 1)
    }

    function alpha(c, a) { return Qt.rgba(c.r, c.g, c.b, a) }
    // A state layer composited over a container (for places where a separate layer item is overkill).
    function over(base, layer, a) {
        return Qt.rgba(base.r + (layer.r - base.r) * a, base.g + (layer.g - base.g) * a, base.b + (layer.b - base.b) * a, 1)
    }

    // ------------------------------------------------------------------ state layers
    readonly property real stateHover: 0.08
    readonly property real stateFocus: 0.10
    readonly property real statePressed: 0.10
    readonly property real stateDragged: 0.16

    // ------------------------------------------------------------------ shape scale (dp = px)
    readonly property real cornerNone: 0
    readonly property real cornerExtraSmall: 4
    readonly property real cornerSmall: 8
    readonly property real cornerMedium: 12
    readonly property real cornerLarge: 16
    readonly property real cornerLargeIncreased: 20
    readonly property real cornerExtraLarge: 28
    readonly property real cornerExtraLargeIncreased: 32
    readonly property real cornerExtraExtraLarge: 48

    // ------------------------------------------------------------------ motion
    // Jetpack Compose MotionScheme.expressive() tokens: [stiffness, damping ratio].
    // Spatial springs move and resize things (may overshoot); effects springs drive colour and
    // opacity (critically damped).
    readonly property var springs: ({
        spatialFast: [800, 0.6],
        spatialDefault: [380, 0.8],
        spatialSlow: [200, 0.8],
        effectsFast: [3800, 1.0],
        effectsDefault: [1600, 1.0],
        effectsSlow: [800, 1.0],
        // Loading indicator morph (Compose LoadingIndicator).
        loadingMorph: [200, 0.6],
        // Scrolling by the wheel and by the scrollbar's track: critically damped (no swing
        // past the bounds), close to the target in about 170 ms.
        scroll: [800, 1.0],
        // Opening a game ("Растущая 2.0", the prototype OpenGameMotion): the window grows
        // from the cover into the pane with a swing past of 0.6 % (damping 0.85), settled in
        // about 300 ms; the hero art eases from its zoom in about 0.7 s; the page's content
        // rises in about 0.45 s.
        openGrow: [262, 0.85],
        heroSettle: [60, 1.0],
        contentRise: [190, 1.0],
        // A download's fill and ring glide to the daemon's newest number (it sends one about
        // every second): critically damped, there in about a second, never past it.
        progressGlide: [120, 1.0]
    })

    // ------------------------------------------------------------------ type
    // Roboto Flex (variable, OFL) for everything; Material Symbols Rounded (static outline and
    // filled instances) for icons.
    readonly property string flex: "Roboto Flex"
    readonly property string symbols: "Material Symbols Rounded"
    readonly property string symbolsFilled: "Material Symbols Rounded Filled"
    // The fonts are compiled into the kit and load with the theme, so every screen that uses
    // the kit has them.
    readonly property FontLoader _flexFont: FontLoader {
        source: "qrc:/qt/qml/Asobia/Kit/assets/fonts/RobotoFlex.ttf"
    }
    readonly property FontLoader _symbolsFont: FontLoader {
        source: "qrc:/qt/qml/Asobia/Kit/assets/fonts/MaterialSymbolsRounded.ttf"
    }
    readonly property FontLoader _symbolsFilledFont: FontLoader {
        source: "qrc:/qt/qml/Asobia/Kit/assets/fonts/MaterialSymbolsRoundedFilled.ttf"
    }
    readonly property bool fontsReady: _flexFont.status === FontLoader.Ready
                                       && _symbolsFont.status === FontLoader.Ready
                                       && _symbolsFilledFont.status === FontLoader.Ready
    // How text is drawn, every role alike: Qt's distance-field text. Compared on the GPU
    // (D3D11) at 100, 125 and 150 % on 18.11.2026, Roboto Flex at the type roles:
    // - curve rendering (Text.CurveRendering) leaves thin seams inside big glyphs at fractional
    //   scales and positions: Roboto Flex is variable, its letters are overlapping contours
    //   (the bar and stem of a "t", the bowl of an "a"), and the curve renderer smooths the
    //   edge of each contour, also where it lies inside another one. That was the striped game
    //   page title;
    // - native rendering with vertical hinting moves overlapping contours apart at display
    //   sizes (a broken "t" at 76 px), and full hinting spaces small text unevenly;
    // - distance fields draw every size clean, and they scale without a new rasterisation,
    //   which the page transitions and the card resize do all the time. Small text looks the
    //   same as native.
    // The software renderer (QT_QUICK_BACKEND=software, the headless smoke test) ignores this
    // and rasterises every glyph itself.
    readonly property int textRenderType: Text.QtRendering
    // [size, line height, tracking, weight, emphasized weight]
    readonly property var typeScale: ({
        displayLarge: [57, 64, -0.25, 400, 500],
        displayMedium: [45, 52, 0, 400, 500],
        displaySmall: [36, 44, 0, 400, 500],
        headlineLarge: [32, 40, 0, 400, 500],
        headlineMedium: [28, 36, 0, 400, 500],
        headlineSmall: [24, 32, 0, 400, 500],
        titleLarge: [22, 28, 0, 400, 500],
        titleMedium: [16, 24, 0.15, 500, 700],
        titleSmall: [14, 20, 0.1, 500, 700],
        bodyLarge: [16, 24, 0.5, 400, 500],
        bodyMedium: [14, 20, 0.25, 400, 500],
        bodySmall: [12, 16, 0.4, 400, 500],
        labelLarge: [14, 20, 0.1, 500, 700],
        labelMedium: [12, 16, 0.5, 500, 700],
        labelSmall: [11, 16, 0.5, 500, 700]
    })
    // Expressive sizes outside the M3 scale (the prototype's approved look).
    readonly property real pageTitleSize: 44           // "Library" headline
    readonly property real gameTitleMinSize: 40        // game page title, small windows
    readonly property real gameTitleMaxSize: 76        // game page title, large windows
    readonly property real gameTitleFitMinSize: 28     // game page title squeezed into a low hero
    // The game page's logo is sized by its area, its transparent margins cut off: as big as
    // the reference logo (286 x 145, the author's pick, 25.11.2026), within these limits (and
    // never wider than 45 % of the page).
    readonly property real gameLogoArea: 286 * 145
    readonly property real gameLogoMaxWidth: 560
    readonly property real gameLogoMaxHeight: 180
    // The room between the logo and Play under it.
    readonly property real gameLogoGap: 28
    // The room between Play and the meta line under it.
    readonly property real gameMetaGap: 22
    // Where the column of the logo, Play and the meta line ends: this share of the hero's
    // height down from its top.
    readonly property real gameInfoBottom: 0.92
    // The spot under the game page's logo, buttons and meta line (kit/shaders/herofade.frag), a
    // shade out of the hero's leading bottom corner: how far past their box it is full (the
    // padding, then the core's radii as a share of the padded box's reach from the corner),
    // where its soft edge ends (in the core's radii: a long edge, a short one drew a box on
    // light art, the author, 25.11.2026), and the mip level its blur samples (one level
    // doubles the blur's width).
    readonly property real heroSpotPad: 20
    readonly property real heroSpotReach: 1.2
    readonly property real heroSpotEdge: 1.7
    readonly property real heroSpotBlurLod: 3.5
    readonly property real pageTitleTracking: -0.4
    readonly property real gameTitleTracking: -0.5
    // Weights (wght axis of Roboto Flex) of the expressive headlines.
    readonly property int weightPageTitle: 760
    readonly property int weightGameTitle: 780
    readonly property int weightBrand: 680
    readonly property int weightFallbackTitle: 760
    readonly property int weightEmptyTitle: 700

    // ------------------------------------------------------------------ adaptive layout (px)
    // Material 3's layout rules as published in May 2026 (breakpoints, panes, margins, the
    // spacing scale). Pages take their margins and pane sizes from the kit's PaneLayout, which
    // reads these; no page keeps a side margin or a width cap of its own.
    //
    // The spacing scale: space100 is the 8 px base unit; 2, 4, 6 and 10 only inside components.
    readonly property real space0: 0
    readonly property real space25: 2
    readonly property real space50: 4
    readonly property real space75: 6
    readonly property real space100: 8
    readonly property real space125: 10
    readonly property real space150: 12
    readonly property real space175: 14
    readonly property real space200: 16
    readonly property real space250: 20
    readonly property real space300: 24
    readonly property real space400: 32
    readonly property real space450: 36
    readonly property real space500: 40
    readonly property real space600: 48
    readonly property real space700: 56
    readonly property real space800: 64
    readonly property real space900: 72
    // Breakpoints, by the window's width (not the pane's): expanded from 840, large from
    // 1200, extra-large from 1600. The window is never narrower than 960, so compact and
    // medium do not happen.
    readonly property real breakpointExpanded: 840
    readonly property real breakpointLarge: 1200
    readonly property real breakpointExtraLarge: 1600
    // The margin between the content pane's edges and what stands in it, the same on every
    // page. M3 gives 24 from expanded up and lets a product pick its own value if it keeps
    // one everywhere; this is the one closest to the look before (side margins of 28 to 64
    // that grew with the window). The window's buttons line up with it too (Main.qml).
    readonly property real paneMargin: space500
    // Between two panes side by side, and between the two columns of a divided pane.
    readonly property real paneSpacer: space300
    // A fixed pane (the game page's ledger): 360 at expanded, 412 at large and extra-large.
    readonly property real paneFixedExpanded: 360
    readonly property real paneFixedLarge: 412
    // A flexible pane narrower than this does not keep a fixed pane beside it: the fixed one
    // goes below it instead (reflow).
    readonly property real panePrimaryMin: 560
    // A pane is divided into two columns at extra-large only when each column gets this much.
    readonly property real paneColumnMin: 440
    // Running text (a description, a note) stops at this width: about 60 characters of body
    // text in a line (M3: 40 to 60; the layout probe logs the count, 04.12.2026: 7.4 px a
    // character of an English description); it still starts on its pane's leading edge.
    readonly property real readingWidth: 448
    // A game's description on its About tab is wider (about 85 characters a line): it is
    // the page's main text, and at 448 a short one was already cut (the author, 11.12.2026).
    readonly property real descriptionWidth: 640
    // How many lines of it show before "Show more": fewer on a lower page, so the
    // carousel's top still shows on the first screen (below 850 and 1000 px of page), and
    // how many more lines may show instead of the button: a text that ends within them is
    // shown whole, never cut a line or two before its end (one on the lowest page).
    readonly property int descriptionLines: 5
    readonly property int descriptionLinesMedium: 3
    readonly property int descriptionLinesShort: 2
    readonly property int descriptionSlack: 2
    // The game page's hero never grows taller than this, so on a tall window the tabs and
    // the start of their content show on the first screen.
    readonly property real heroMaxHeight: 760
    // What the game page keeps under its hero on the first screen: the tabs, About's first lines,
    // its facts and the top of its carousel (the author, 05.12.2026: the page looked finished
    // with the carousel below the fold). Below about 800 px of page the hero's own minimum wins.
    readonly property real heroBelowRoom: 500

    // ------------------------------------------------------------------ layout (px)
    readonly property real cardTextHeight: 54          // title and fact under a cover
    readonly property real cardCaptionGap: 8           // from a cover down to its title
    // A download's line (M3's linear progress indicator: a 4 px track), on a cover, on the
    // game page and in the downloads pane (kit ProgressLine).
    readonly property real downloadBarHeight: 4
    // M3 Expressive progress (kit ProgressLine, CircularProgress, PlayPill): the gap between
    // the fill and the rest of the track, and the stop dot at the track's end (both 4).
    readonly property real progressGap: space50
    readonly property real progressStopDot: space50
    // The track of a download on a game's art (tone "art"): the content colour on the art,
    // this faint.
    readonly property real artTrackOpacity: 0.24
    // A download that waits, on a game's art: the content colour this strong (between the
    // track and an active fill, so waiting does not rest on a hue nobody can see there).
    readonly property real artWaitingOpacity: 0.56
    // The shade under a download's line on a cover: this tall, from `scrim` at this much at
    // the cover's bottom edge to nothing.
    readonly property real jobScrimHeight: space600
    readonly property real jobScrimOpacity: 0.5
    // The game page's Play while it is a download (kit PlayPill): never narrower, so the
    // percentages do not make it twitch.
    // A snackbar is never wider than this; a longer message wraps to two lines.
    readonly property real snackbarMaxWidth: 560
    readonly property real playPillMinWidth: 240
    // ... and never wider: a longer label ends in an ellipsis.
    readonly property real playPillMaxWidth: paneFixedLarge
    // From a download to Play it squeezes once: this far in (twice the open press).
    readonly property real playPillSqueeze: 1 - 2 * (1 - openPressScale)
    // The rail's Downloads: the ring around its icon (kit NavRail).
    readonly property real railJobRing: space600
    // ... in the expanded rail's pill, centred on the icon column, so the label keeps its air.
    readonly property real railJobRingExpanded: space500
    // A small cover (2:3) in the downloads panel and the Download dialog.
    readonly property real jobCoverWidth: 48
    readonly property real jobCoverHeight: space900
    // A drive to choose in the Download dialog (kit ChoiceCard): at least this tall.
    readonly property real driveCardMinHeight: space900
    // A lit (hovered or focused) game card: its tonal container pads the cover by
    // cardActivePad, and its corner is the cover's corner plus that padding (concentric,
    // cornerCardActive + 8 = 32). The caption moves in by cardCaptionInset, so the text keeps
    // cardActivePad + cardCaptionInset (10) from the container's edge at the side and at the
    // bottom alike, clear of the corner's curve, and lines up with the cover's left edge.
    // Variant B of four the author compared on 18.11.2026 (12/6/10 looked too puffy).
    readonly property real cardActivePad: 8
    readonly property real cardCaptionInset: 2
    readonly property real topBarHeight: 88            // search bar strip of the library
    readonly property real gridGap: 24                 // between cards
    readonly property real aboutFactGap: 48            // between developer, publisher and release
    readonly property real aboutFactMaxWidth: 360      // a longer one of them wraps
    // The History tab's calendar: a day's cell and the gap after it, at most and at least
    // (the cells fill the width the period leaves them, between the two).
    readonly property real historyPitchMax: 26
    readonly property real historyPitchMin: 6
    // How much of `primary` a day of play takes, by how long it was against the longest day
    // of the last year (four steps; a day without play is surfaceContainerHighest).
    readonly property var historyLevels: [0.3, 0.55, 0.8, 1]
    // The About tab's screenshots (the app's parts/GameShots.qml): the gap between the
    // mosaic's tiles; a tile under the pointer grows a little and sinks while pressed; a tile
    // unfolding grows from mediaEnterScale and rises mediaEnterRise px.
    readonly property real mediaGap: 8
    readonly property real mediaHoverScale: 1.02
    readonly property real mediaPressScale: 0.98
    readonly property real mediaEnterScale: 0.92
    readonly property real mediaEnterRise: 16
    // About's carousel of screenshots and trailers (M3 Expressive multi-browse, the app's
    // parts/GameShots.qml): the large item takes this share of the ribbon's width, 16:9, and
    // its height is at most this share of the page's height (between the two limits); the
    // medium item is this share of the large one, and the small ones at least this share
    // (they grow so that the last one is cut in half by the page's edge). A small item is
    // cornerLarge, the large one cornerExtraLarge. The picture inside moves this many px
    // against the item per step (parallax), and a veil of `surface` dims the items away from
    // the large one, at most this much (less on the light theme: a light veil washes out).
    readonly property real carouselLarge: 0.62
    readonly property real carouselMedium: 0.4
    readonly property real carouselMediumMost: 0.7
    readonly property real carouselSmall: 0.14
    readonly property real carouselHeightShare: 0.42
    readonly property real carouselMinHeight: 180
    readonly property real carouselMaxHeight: 560
    readonly property real carouselParallax: 24
    readonly property real carouselVeil: 0.55
    readonly property real carouselVeilLight: 0.4
    // A throw: the ribbon goes on this many seconds of the pointer's speed when let go.
    readonly property real carouselThrow: 0.16
    // How far past the first and the last item a drag still follows the pointer.
    readonly property real carouselEdgeResist: 0.3
    // The picture viewer over the window (parts/MediaViewer.qml): how dark its backdrop is (of
    // `scrim`), its strip of small pictures (16:9) and how faint the ones not shown are, and
    // the widest cell of its grid of all pictures.
    readonly property real viewerScrim: 0.95
    readonly property real viewerThumbWidth: 64
    readonly property real viewerThumbGap: 6
    readonly property real viewerThumbDim: 0.5
    readonly property real viewerGridCell: 260
    // A trailer's tile in the mosaic (protocol 1.9): its play badge, at most and at least this
    // wide, and how much of the tile shows through it.
    readonly property real mediaPlayBadge: 56
    readonly property real mediaPlayBadgeSmall: 36
    readonly property real mediaPlayBadgeOpacity: 0.88
    // A trailer in the viewer: shown plainly, with square corners (the author, 04.12.2026); this
    // one token is its corner radius. Its controls' pill lets a little of the video through.
    readonly property real viewerVideoCorner: 0
    // A trailer in the viewer takes the whole window but this margin: its controls, the
    // arrows, the top row and the strip stand over it and hide while it plays.
    readonly property real viewerVideoMargin: 16
    readonly property real viewerControlsOpacity: 0.92
    // How far the viewer's controls slide as they hide over a playing trailer (the bar down,
    // the top row up); with less motion they only fade.
    readonly property real viewerChromeSlide: 12
    // How much of `primary` marks the part of a downloading trailer that is there, on its bar.
    readonly property real trailerLoadedOpacity: 0.38
    // A control that cannot be used now (M3's disabled content).
    readonly property real disabledOpacity: 0.38
    // A container that cannot be used now (M3's disabled container: on-surface this faint).
    readonly property real disabledContainerOpacity: 0.10
    // How much of `scrim` darkens a trailer's still while it says in words why it cannot play.
    readonly property real viewerVideoDim: 0.62
    // Paging the viewer by dragging the picture: a drag over this share of the window's width,
    // or one let go faster than this (px/s), goes on to the next item, any other springs back;
    // past the first or the last one the picture follows the pointer only this much.
    readonly property real viewerDragCommit: 0.18
    readonly property real viewerDragFling: 500
    readonly property real viewerEdgeResist: 0.3

    // ------------------------------------------------------------------ icons (glyph px)
    readonly property real iconExtraSmall: 18
    readonly property real iconSmall: 20
    readonly property real iconMedium: 24
    readonly property real iconLarge: 28
    readonly property real iconExtraLarge: 32
    readonly property real iconDisplay: 64
    readonly property real iconPlay: 26                // quick play on a game card
    readonly property real iconSwitch: 16              // the check or cross on a switch's thumb
    readonly property real iconBadge: 14               // a play badge in the corner of a small cover

    // ------------------------------------------------------------------ extra corners
    readonly property real cornerCardActive: 24        // a hovered or focused game card
    readonly property real cornerHairline: 2           // the scroll indicator
    // M3's divider: a line this thick (a scrolling dialog's edges while its body scrolls).
    readonly property real dividerThickness: 1

    // ------------------------------------------------------------------ timing (ms)
    // Waits and dwells, not motion: motion is always a Spring.
    readonly property int tooltipDelay: 600
    readonly property int snackbarDuration: 3200
    // A download that is done keeps its full line on the card this long, then it fades.
    readonly property int jobDoneHold: 1600
    // How long a new download shows no time left: the first guesses jump about.
    readonly property int etaSettle: 8000
    // After the game page's Play changes what it does (Download, a download, Play), it takes
    // no press this long: a double click on Download must not start the game.
    readonly property int pillTapGuard: 400
    // One step of a fan of small covers appearing one after another (a wait, not motion).
    readonly property int staggerShort: 40
    // After an Epic sign-in for a game, its Download waits for the library listed again (the
    // daemon lists it after the sign-in's end) this long at most.
    readonly property int signInListingWait: 8000
    readonly property int historyLitHold: 1400         // a day picked on the calendar stays lit in the list
    readonly property int mediaStagger: 35             // screenshot tiles unfolding one after another
    readonly property int viewerSwipeRest: 220         // a touchpad swipe in the viewer ends after this quiet
    readonly property int carouselSwipeRest: 140       // a touchpad swipe on the carousel settles on an item after this quiet
    readonly property int viewerChromeIdle: 2200       // a playing trailer's controls hide after the pointer rests this long
    // Moving a trailer over to another file in the viewer (its whole file, another quality):
    // a whole file opens this far ahead of where the trailer is (the time to open it and find
    // the place), a quality still downloading is asked for from this far ahead (the daemon
    // fetches that part first), and the new file takes over when the trailer gets there.
    readonly property int trailerSwitchLead: 700
    readonly property int trailerSwitchAhead: 3000
    readonly property int trailerSwitchSlack: 40       // a new file this close ahead takes over at once
    readonly property int trailerSwitchBehind: 250     // one further behind than this is asked again further on
    readonly property int trailerSwitchMost: 4000      // a new file that shows no frame for this long is asked again
    // The window re-tints to a card's game once the pointer (or the keyboard's current card)
    // has stayed on it this long; another card or a scroll starts the wait again.
    readonly property int tintDwell: 300
    readonly property real tintSlop: 4                 // px a resting pointer may still drift
    readonly property int tintSameMove: 100            // a card lit this soon after a move was pointed at
    readonly property int entranceWindow: 650          // cards entering in a wave
    readonly property int entranceRowDelay: 55         // the wave: delay per row ...
    readonly property int entranceColumnDelay: 22      // ... and per column
    readonly property int entranceMaxDelay: 420
    readonly property int reflowWindow: 900            // cards gliding after a filter change
    readonly property int loadingMorphInterval: 650
    readonly property int loadingSpinPeriod: 4666      // one full turn of the loading indicator
    readonly property int loadingGrace: 300            // before a loading indicator shows at all
    readonly property int previewTypingDelay: 250      // the add dialog's card follows a typed title this much later
    readonly property int trailerDelay: 500            // a card lit this long plays its trailer
    readonly property int videoRestartDelay: 300       // a stream that ended starts again after this, times the quick ends so far
    readonly property int videoQuickEnd: 2000          // a stream that ends this soon after it started ended "at once"
    readonly property int videoQuickEndsMost: 3        // that many ends at once in a row: the player gives up
    // A title too long for its line runs like a ticker while its card is lit (kit Marquee):
    // it waits this long first and at each lap's start, then moves at this speed (px/s),
    // with this much room between the end and its next start.
    readonly property int marqueeDelay: 900
    readonly property real marqueeFade: 20             // px a running ticker fades out over at its edges
    readonly property int sizeRestDelay: 150           // a size unchanged this long has stopped changing
    readonly property real marqueeSpeed: 44
    readonly property real marqueeGap: 40

    // ------------------------------------------------------------------ dialogs
    readonly property real dialogEnterScale: 0.92      // a dialog grows from this into place
    // M3's scrim: how much of `scrim` darkens what a modal surface stands over.
    readonly property real scrimOpacity: 0.32
    // A sheet that comes in from the pane's edge (the settings, Main.qml): its shadow on what
    // it slides over.
    readonly property real sheetShadowBlur: 24
    readonly property real sheetShadowAlpha: 0.3
    // The rail's Continue: the last game's cover, small, and how much it grows under the pointer.
    readonly property real railCoverWidth: 48
    readonly property real railCoverGrow: 1.06
    // A list row's leading place (SettingRow): the circle's width, and a cover standing up in
    // it (2:3), as the Saves page lists its games.
    readonly property real listThumbnailWidth: 40

    // ------------------------------------------------------------------ colour picker
    // A handle on the picker's square and hue bar (the app's parts/ColourPicker.qml) wears the
    // colour it points at inside a light ring with a thin dark edge, so it reads on white, on
    // black and on any hue in between, in either theme.
    readonly property color pickerRing: "#ffffff"
    readonly property color pickerEdge: Qt.rgba(0, 0, 0, 0.32)
    readonly property real pickerRingWidth: 3
    // The arrows step the colour live; it is kept this long after the last step (ms), so a
    // held key does not send every step to be saved.
    readonly property int pickerKeepDelay: 450
    readonly property int pickerRestDelay: 120
    // The trailers' volume and mute are kept this long after the last change (ms), so a drag of
    // the volume bar does not send every step to be saved.
    readonly property int soundKeepDelay: 450         // a drag in the colour picker this still: the window wears the colour

    // ------------------------------------------------------------------ opening a game
    // The game page grows out of the pressed cover ("Растущая 2.0"; Game.qml, Main.qml).
    readonly property int openPressDelay: 110          // ms the cover sinks under the press first
    readonly property real openPressScale: 0.965       // how far it sinks
    readonly property int openContentDelay: 270        // ms from the start of the growth to the logo
    readonly property int openContentStagger: 90       // ms between the logo, the actions and the ledger
    readonly property real openRiseLogo: 26            // px each group rises from
    readonly property real openRiseActions: 22
    readonly property real openRiseLedger: 30
    readonly property real openCoverZoom: 1.18         // the cover zooms in as it fades
    readonly property real openHeroZoom: 1.22          // the hero art starts this close
    readonly property real openRecedeScale: 0.92       // the library steps back ...
    readonly property real openRecedeOpacity: 0.25     // ... dims ...
    readonly property real openRecedeBlur: 0.35        // ... and blurs (MultiEffect blur, of openBlurMax)
    readonly property real openBlurMax: 32
    readonly property real openShadowBlur: 60          // the growing window's shadow
    readonly property real openShadowOffset: 24
    readonly property real openShadowAlpha: 0.45

    // ------------------------------------------------------------------ generated covers
    // A two-tone field in the game's own hue (0..1), for games without cover art.
    function fallbackTop(hue) { return Qt.hsla(hue, 0.38, dark ? 0.30 : 0.80, 1) }
    function fallbackBottom(hue) { return Qt.hsla((hue + 0.06) % 1, 0.45, dark ? 0.14 : 0.66, 1) }
    readonly property color fallbackText: dark ? "#f4f0ea" : "#1a1714"

    // ------------------------------------------------------------------ window frame
    // The window's own minimise, maximise and close buttons (kit/qml/WindowButton.qml), drawn
    // instead of the system title bar, and resizing. Kept in one block of their own.

    // Less motion: the app sets it from the system setting (later the Feather mode too).
    // Components that honour it keep their colour changes and drop the shape morphs.
    property bool reducedMotion: false
    // The Feather mode ("Пёрышко"): for modest hardware. Today it turns off video (trailers);
    // later it also swaps the heavy effects for light ones. The app sets it (ASOBIA_FEATHER=1
    // until settings exist).
    property bool feather: false
    // Trailers are on (the setting `trailers.play`; the app sets it).
    property bool trailersOn: true
    // Temporary, independent of the user's preferences. Includes the manual viewer.
    property bool videoSuspended: false
    // Trailers may play: turned on, not in the Feather mode, not with reduced motion
    // (VideoSurface).
    readonly property bool videoAllowed: trailersOn && !feather && !reducedMotion
    readonly property real windowGlyph: 10            // box of a window button's glyph (px)
    readonly property real windowGlyphStroke: 1.5      // its line width
    readonly property real windowGlyphCorner: 2        // corners of the maximise square
    // While the window is being resized, the library grid is laid out again at most this
    // often (the cards on screen follow every frame meanwhile), and this long after the last
    // change it takes its exact layout at rest (a wait between steps, not motion).
    readonly property int layoutStep: 120
    // A card width that changes by more than this (px) from one frame to the next is a jump
    // (maximise, snap), not a drag: the cards glide into it on springs instead of following.
    readonly property real layoutJump: 12
    // One line of a mouse wheel notch in the library grid (px); a notch scrolls the system's
    // lines per notch (3 by default) of these.
    readonly property real wheelLine: 40
}
