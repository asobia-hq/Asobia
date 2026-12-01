pragma Singleton
import QtQuick

// Colours as the colour picker (parts/ColourPicker.qml) reads and writes them: hue,
// saturation and value (HSV, each 0..1) for its square and hue bar, and the "#rrggbb" text the
// setting `ui.color_seed` keeps. The smoke test checks these (SmokeSettings.qml, "colour
// math").
QtObject {
    // "#rrggbb" of a hue, saturation and value (each 0..1; the hue wraps around).
    function hsvToHex(h, s, v) {
        const rgb = hsvToRgb(((h % 1) + 1) % 1, clamp(s), clamp(v))
        return "#" + byteHex(rgb[0]) + byteHex(rgb[1]) + byteHex(rgb[2])
    }
    // [r, g, b] (each 0..1). Worked out here rather than with Qt.hsva, whose colours keep 16
    // bits a channel: a code read into the handles and written back must stay the same code.
    function hsvToRgb(h, s, v) {
        const sector = Math.floor(h * 6)
        const f = h * 6 - sector
        const p = v * (1 - s), q = v * (1 - f * s), t = v * (1 - (1 - f) * s)
        switch (sector % 6) {
        case 0: return [v, t, p]
        case 1: return [q, v, p]
        case 2: return [p, v, t]
        case 3: return [p, q, v]
        case 4: return [t, p, v]
        default: return [v, p, q]
        }
    }

    // { h, s, v } (each 0..1) of "#rrggbb", or null when the text is not one. A grey has no
    // hue of its own: `h` is 0 there, and the picker keeps the hue it had.
    function hexToHsv(hex) {
        const clean = normalise(hex)
        if (clean === "")
            return null
        const n = parseInt(clean.substring(1), 16)
        const r = ((n >> 16) & 255) / 255, g = ((n >> 8) & 255) / 255, b = (n & 255) / 255
        const max = Math.max(r, g, b), min = Math.min(r, g, b), d = max - min
        let h = 0
        if (d > 0) {
            if (max === r)
                h = ((g - b) / d) % 6
            else if (max === g)
                h = (b - r) / d + 2
            else
                h = (r - g) / d + 4
            h = ((h / 6) % 1 + 1) % 1
        }
        return { h: h, s: max === 0 ? 0 : d / max, v: max }
    }

    // What a person typed as a colour, as "#rrggbb" (lower case), or "" when it is not one:
    // with or without "#", three or six hex digits ("f80" is "#ff8800"), spaces around ignored.
    function normalise(text) {
        let t = String(text === undefined || text === null ? "" : text).trim().toLowerCase()
        if (t.startsWith("#"))
            t = t.substring(1)
        if (!/^([0-9a-f]{3}|[0-9a-f]{6})$/.test(t))
            return ""
        if (t.length === 3)
            t = t[0] + t[0] + t[1] + t[1] + t[2] + t[2]
        return "#" + t
    }

    function clamp(x) {
        return Math.max(0, Math.min(1, x))
    }
    function byteHex(x) {
        return Math.round(clamp(x) * 255).toString(16).padStart(2, "0")
    }
}
