import QtQuick
import Asobia.Kit

// The smoke test's text audit, for the pseudo-language (ASOBIA_LANG=pseudo, see build.rs
// "pseudo"). Every translated string of that language is bracketed, accented and about a third
// longer ("[Ɖöẃñłöàđ ~~~]"), so a walk through the window can tell, from the text items alone:
//
//   unlocalised  a visible text with words in it and no bracket: a string that did not come
//                from qsTrId (a hard-coded one), or one whose translated part was dropped.
//                Names that come from the daemon (games, accounts, folders) are data and are
//                listed in `data`.
//   overflow     a text that does not wrap or elide yet is wider than its box, or taller than
//                its box when it wraps: the text spills or is cut by a parent's clip.
//   cut          a text whose box is inside a clipping parent or the window, and whose words
//                reach beyond that edge.
//   elided       a text that shows "…" where the translation is a third longer. Not always a
//                bug (a long title elides anyway), so it is reported and counted apart.
//
// `run(root, state)` walks the visible items below `root` (the window's content) and logs one
// line per new finding (the same text is logged once per run), then returns how many hard
// findings (everything but `elided`) the state had.
QtObject {
    id: audit

    // Texts that are data, not words of the window: the fake daemon's games and accounts, a
    // program's name. An entry matches a text that contains it.
    property var data: []
    // Regular expressions for data as well: dates and day names (the locale's, which the
    // pseudo-language leaves English), and the like.
    property var dataPatterns: []
    property var seen: ({})
    property int elidedTotal: 0
    property var log: s => console.log(s)

    // Words of two or more letters, no bracket: what a pseudo text never is.
    function hasWords(text) {
        return /[A-Za-z]{3}/.test(text)
    }
    function isData(text) {
        // A glyph of the icon font is written as its name ("play_arrow"): not words.
        return /^[a-z][a-z0-9_]*$/.test(text) || data.some(d => text.indexOf(d) >= 0)
               || dataPatterns.some(p => p.test(text))
    }
    function isText(item) {
        return item.truncated !== undefined && item.contentWidth !== undefined && item.wrapMode !== undefined
    }
    // A text under a ticker (kit Marquee: the cards' titles) runs on purpose.
    function inTicker(item) {
        for (let p = item.parent; p; p = p.parent) {
            if (p.overflows !== undefined && p.textWidth !== undefined)
                return true
        }
        return false
    }

    function report(kind, state, item, extra, rect) {
        const key = kind + "|" + item.text
        if (seen[key] !== undefined)
            return false
        seen[key] = true
        log("I18N " + kind + " [" + state + "] \"" + item.text.replace(/\n/g, "\\n") + "\" " + extra
            + " (box " + Math.round(rect.width) + "x" + Math.round(rect.height) + " at "
            + Math.round(rect.x) + "," + Math.round(rect.y) + ")")
        return true
    }

    // `clip` is the visible rectangle so far, in window coordinates; `alpha` the opacity of
    // everything above.
    function walk(item, root, state, clip, alpha, found) {
        if (!item.visible)
            return
        const a = alpha * item.opacity
        if (a < 0.05 || item.width < 0 || item.height < 0)
            return
        const at = item.mapToItem(root, 0, 0)
        let area = clip
        if (item.clip) {
            const l = Math.max(clip.x, at.x), t = Math.max(clip.y, at.y)
            const r = Math.min(clip.x + clip.width, at.x + item.width)
            const b = Math.min(clip.y + clip.height, at.y + item.height)
            if (r <= l || b <= t)
                return
            area = Qt.rect(l, t, r - l, b - t)
        }
        if (isText(item) && item.text !== "" && item.width > 0 && !inTicker(item)) {
            const text = String(item.text)
            const box = Qt.rect(at.x, at.y, item.width, item.height)
            // Out of the visible area altogether: not seen, not judged.
            const seenBox = box.x < area.x + area.width && box.x + box.width > area.x
                            && box.y < area.y + area.height && box.y + box.height > area.y
            if (seenBox && !isData(text)) {
                if (text.indexOf("[") < 0 && hasWords(text)) {
                    if (report("unlocalised", state, item, "", box))
                        found.hard += 1
                } else if (item.truncated) {
                    if (report("elided", state, item, "", box))
                        found.elided += 1
                } else if (item.wrapMode === Text.NoWrap && item.contentWidth > item.width + 1) {
                    if (report("overflow", state, item, "content " + Math.round(item.contentWidth) + " wide", box))
                        found.hard += 1
                } else if (item.wrapMode !== Text.NoWrap && item.contentHeight > item.height + 1) {
                    if (report("overflow", state, item, "content " + Math.round(item.contentHeight) + " tall", box))
                        found.hard += 1
                } else {
                    const right = at.x + Math.min(item.contentWidth, item.width)
                    if (right > area.x + area.width + 1 && box.x < area.x + area.width) {
                        if (report("cut", state, item, "reaches " + Math.round(right - area.x - area.width) + " px beyond its clip", box))
                            found.hard += 1
                    }
                }
            }
        }
        for (let i = 0; i < item.children.length; i++)
            walk(item.children[i], root, state, area, a, found)
    }

    function run(root, state) {
        const found = { hard: 0, elided: 0 }
        walk(root, root, state, Qt.rect(0, 0, root.width, root.height), 1, found)
        elidedTotal += found.elided
        return found.hard
    }
}
