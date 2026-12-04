pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The About tab's screenshots, under the description (protocol 1.8: `game.about` lists them,
// `game.media` gives each picture as a local file; parts/MediaPictures.qml asks for them), with
// the store's trailers first (protocol 1.9): the first trailer is the big tile, a trailer's tile
// shows its still with a play badge and plays muted under a resting pointer (ShotTile.qml). A
// mosaic of a 4-column grid of 16:9 cells: one big tile over 2 x 2 cells on the left and four
// small ones beside it. Fewer pictures never leave a hole: one is a single wide tile, two stand
// side by side, three are a big one on a 3-column grid with two stacked beside it, four a big
// one over 3 x 3 cells with three stacked beside it. Every tile is ~16:9, the pictures fill
// them cropped; the big tile is rounder.
//
// More than five: the fifth carries an "All N" pill. It unfolds the mosaic in place: the rest
// come in rows of four under it, one after another on springs (all at once with less motion),
// and the grid's height grows on a spring, so what stands under it slides down rather than
// jumps. "Show fewer" after the grid folds it back and brings the mosaic into view.
//
// A tile asks for its thumbnail when it is laid out (folded, only the first five); while it
// waits it is a quiet tile of the surface's tone. A click on a tile, or Enter on it, opens the
// viewer over the window (Main.qml, parts/MediaViewer.qml); the viewer gives the keyboard back
// to that tile when it closes.
//
// Keyboard: the tiles are one tab stop (as the tabs and History's calendar); Left and Right go
// to the previous and next picture, Up and Down to the nearest one above or below, Home and End
// to the first and last; Enter or Space opens it (or asks again for a failed one). The pill and
// "Show fewer" are tab stops of their own.
Item {
    id: shots

    required property var backend
    property string gameId: ""
    property string lang: "en"
    // [{ kind, id, pic, w?, h?, name? }]: the trailers, then the screenshots (GameAbout.qml).
    property var list: []
    // A trailer's tile may play its muted preview (trailers play by themselves, no less motion,
    // the viewer is closed).
    property bool previews: false
    readonly property int movieCount: list.filter(x => x.kind === "movie").length
    readonly property int shotCount: count - movieCount
    // A tile was clicked (or Enter on it): the About tab opens the viewer.
    signal openShot(int index, Item tile)
    // An item to scroll into view (the page's scroller does it).
    signal reveal(Item item)

    readonly property alias pictures: pictures
    readonly property alias tileSet: tileSet
    readonly property alias foldButton: foldButton
    readonly property int count: list.length
    readonly property int foldedCount: Math.min(count, 5)
    property bool unfolded: false
    // The tiles laid out now.
    readonly property int laidOut: unfolded ? count : foldedCount
    // The pill on the fifth tile (null when there are five or fewer).
    readonly property Item allPill: count > 5 && tiles.count > 4 && tiles.itemAt(4) ? tiles.itemAt(4).pill : null

    implicitHeight: gridH

    function tileAt(i) {
        return tiles.itemAt(i)
    }

    MediaPictures {
        id: pictures
        backend: shots.backend
        gameId: shots.gameId
        lang: shots.lang
    }

    // Another game: folded, the keyboard back on the first tile.
    onGameIdChanged: {
        unfolded = false
        revealed = 5
        growing = false
        tileSet.focusIndex = 0
    }
    onCountChanged: {
        if (count <= 5)
            unfolded = false
        tileSet.focusIndex = Math.max(0, Math.min(tileSet.focusIndex, laidOut - 1))
    }

    // ---- layout
    readonly property real gap: Theme.mediaGap
    readonly property int cols: count >= 4 ? 4 : Math.max(1, count)
    readonly property real cellW: Math.max(0, (width - (cols - 1) * gap) / cols)
    readonly property real cellH: cellW * 9 / 16
    // One picture: as wide as the column, but never taller than this.
    readonly property real singleMaxH: 360
    readonly property real mosaicH: {
        if (count >= 5)
            return 2 * cellH + gap
        if (count === 4)
            return 3 * cellH + 2 * gap
        if (count === 3)
            return 2 * cellH + gap
        if (count === 2)
            return cellH
        return count === 1 ? Math.min(cellH, singleMaxH) : 0
    }
    readonly property int extraRows: count > 5 ? Math.ceil((count - 5) / 4) : 0
    // Unfolded: the rows under the mosaic, then "Show fewer".
    readonly property real foldTop: mosaicH + extraRows * (cellH + gap) + 12
    readonly property real fullH: foldTop + foldButton.height
    readonly property real gridTarget: unfolded ? fullH : mosaicH

    // Tile `i`'s place, whole pixels: { x, y, w, h }.
    function rectOf(i) {
        const g = gap, w = cellW, h = cellH
        const span = k => k * w + (k - 1) * g
        const spanH = k => k * h + (k - 1) * g
        let r
        if (count === 1)
            r = { x: 0, y: 0, w: width, h: mosaicH }
        else if (count === 2)
            r = { x: i * (w + g), y: 0, w: w, h: h }
        else if (count === 3)
            r = i === 0 ? { x: 0, y: 0, w: span(2), h: spanH(2) } : { x: 2 * (w + g), y: (i - 1) * (h + g), w: w, h: h }
        else if (count === 4)
            r = i === 0 ? { x: 0, y: 0, w: span(3), h: spanH(3) } : { x: 3 * (w + g), y: (i - 1) * (h + g), w: w, h: h }
        else if (i === 0)
            r = { x: 0, y: 0, w: span(2), h: spanH(2) }
        else if (i < 5)
            r = { x: (2 + (i - 1) % 2) * (w + g), y: Math.floor((i - 1) / 2) * (h + g), w: w, h: h }
        else
            r = { x: ((i - 5) % 4) * (w + g), y: (2 + Math.floor((i - 5) / 4)) * (h + g), w: w, h: h }
        const x0 = Math.round(r.x), y0 = Math.round(r.y)
        return { x: x0, y: y0, w: Math.round(r.x + r.w) - x0, h: Math.round(r.y + r.h) - y0 }
    }
    // The big ones are rounder; small tiles in a small window a little less round.
    function radiusOf(i) {
        const big = i === 0 || count <= 2
        const h = rectOf(i).h
        if (big)
            return h >= 120 ? Theme.cornerExtraLarge : Theme.cornerLarge
        return h >= 80 ? Theme.cornerLarge : Theme.cornerMedium
    }

    // ---- folding and unfolding
    // The grid's height follows a spring only while it folds or unfolds; any other change (a
    // window resize) is followed at once.
    property bool growing: false
    readonly property real gridH: growing ? heightSpring.value : gridTarget
    Spring {
        id: heightSpring
        motion: "spatialDefault"
        dampingRatio: 1
        epsilon: 0.5
        target: shots.growing ? shots.gridTarget : value
        onSettled: shots.growing = false
    }
    // Holds the height where it is before a fold or an unfold changes the target, so the page
    // never sees the new height at once (a shorter page would clamp its scroll with a jump).
    function holdHeight() {
        if (Theme.reducedMotion) {
            growing = false
            return
        }
        heightSpring.value = gridH
        heightSpring.velocity = 0
        growing = true
    }
    // The tiles past the fifth shown so far: they come one after another.
    property int revealed: 5
    Timer {
        id: stagger
        interval: Theme.mediaStagger
        repeat: true
        onTriggered: {
            shots.revealed += 1
            if (shots.revealed >= shots.count)
                stop()
        }
    }
    function unfold() {
        if (count <= 5 || unfolded)
            return
        const pillHadFocus = allPill !== null && allPill.activeFocus
        holdHeight()
        unfolded = true
        if (Theme.reducedMotion) {
            revealed = count
        } else {
            revealed = 5
            stagger.restart()
        }
        // The pill is gone: the keyboard goes on to the first new picture.
        if (pillHadFocus) {
            tileSet.focusIndex = 5
            tileSet.forceActiveFocus(Qt.TabFocusReason)
        }
    }
    function fold() {
        if (!unfolded)
            return
        const hadFocus = foldButton.activeFocus || (tileSet.activeFocus && tileSet.focusIndex >= 5)
        stagger.stop()
        holdHeight()
        unfolded = false
        revealed = 5
        tileSet.focusIndex = Math.min(tileSet.focusIndex, 4)
        // The page gets shorter: the mosaic is brought into view, so the reader does not lose it.
        reveal(shots)
        if (hadFocus && allPill)
            allPill.forceActiveFocus(Qt.TabFocusReason)
    }

    // ---- for the viewer
    // Tile `i` in window coordinates with its corner radius, or null when it is not laid out
    // or not on screen (the viewer then fades instead of flying back to it).
    function tileRect(i) {
        const t = tiles.itemAt(i)
        if (!t || i >= laidOut || !t.visible)
            return null
        const p = t.mapToItem(null, 0, 0)
        const win = shots.Window.window
        if (!win || p.y + t.height < 0 || p.y > win.height || p.x + t.width < 0 || p.x > win.width)
            return null
        return { x: p.x, y: p.y, w: t.width * t.scale, h: t.height * t.scale, radius: t.radius }
    }
    // The viewer closed: the keyboard goes back to the tile it opened from.
    function focusTile(i) {
        tileSet.focusIndex = Math.max(0, Math.min(i, laidOut - 1))
        tileSet.forceActiveFocus(Qt.OtherFocusReason)
    }
    function nameOf(i) {
        const item = list[i]
        if (item && item.kind === "movie")
            return Format.trailerName(item.name)
        //% "Screenshot %1 of %2"
        return qsTrId("game.media.shot").arg(i + 1 - movieCount).arg(shotCount)
    }
    // The nearest laid-out tile above (`dir` -1) or below (1) tile `i`, or -1.
    function beside(i, dir) {
        const a = rectOf(i)
        const ax = a.x + a.w / 2, ay = a.y + a.h / 2
        let best = -1, bestScore = Infinity
        for (let j = 0; j < laidOut; ++j) {
            const b = rectOf(j)
            const dy = (b.y + b.h / 2 - ay) * dir
            if (j === i || dy < 1)
                continue
            const score = dy + 2 * Math.abs(b.x + b.w / 2 - ax)
            if (score < bestScore) {
                best = j
                bestScore = score
            }
        }
        return best
    }

    // ---- the tiles: one tab stop
    Item {
        id: tileSet
        width: shots.width
        height: shots.gridH
        activeFocusOnTab: shots.count > 0
        property int focusIndex: 0
        Accessible.role: Accessible.List
        Accessible.name: (shots.movieCount > 0
                          //% "Screenshots and trailers"
                          ? qsTrId("game.media.shots_trailers")
                          //% "Screenshots"
                          : qsTrId("game.media.shots"))
                         + (activeFocus && shots.count > 0 ? ": " + shots.nameOf(focusIndex) : "")

        Keys.onPressed: event => {
            // The pill's keys pass by here on their way up: not the tiles'.
            if (!activeFocus)
                return
            let to = focusIndex
            switch (event.key) {
            case Qt.Key_Left: to = focusIndex - 1; break
            case Qt.Key_Right: to = focusIndex + 1; break
            case Qt.Key_Up: to = shots.beside(focusIndex, -1); break
            case Qt.Key_Down: to = shots.beside(focusIndex, 1); break
            case Qt.Key_Home: to = 0; break
            case Qt.Key_End: to = shots.laidOut - 1; break
            case Qt.Key_Return:
            case Qt.Key_Enter:
            case Qt.Key_Space: {
                const t = tiles.itemAt(focusIndex)
                if (t)
                    t.act()
                event.accepted = true
                return
            }
            default:
                return
            }
            Theme.keyboard = true
            if (to >= 0 && to < shots.laidOut) {
                focusIndex = to
                shots.reveal(tiles.itemAt(to))
            }
            event.accepted = true
        }

        Repeater {
            id: tiles
            model: shots.count
            delegate: ShotTile {
                id: tile
                required property int index
                readonly property var r: shots.rectOf(index)
                readonly property bool laid: index < shots.laidOut
                readonly property alias pill: pill
                // The ones past the fifth come in one after another, and go at once.
                readonly property real entered: enter.value
                x: r.x
                y: r.y
                width: r.w
                height: r.h
                pictures: shots.pictures
                shot: shots.list[index] || null
                backend: shots.backend
                gameId: shots.gameId
                lang: shots.lang
                previews: shots.previews && laid && entered > 0.99
                radius: shots.radiusOf(index)
                wanted: laid
                // Decoded at about the tile's size on screen, in steps (a resize does not decode
                // it again on every frame).
                decodeWidth: Math.min(1920, Math.ceil(width * Screen.devicePixelRatio / 128) * 128)
                focused: tileSet.activeFocus && tileSet.focusIndex === index
                name: shots.nameOf(index)
                opacity: Math.max(0, Math.min(1, enter.value))
                visible: opacity > 0.01
                extraScale: Theme.mediaEnterScale + (1 - Theme.mediaEnterScale) * Math.min(1, enter.value)
                transform: Translate { y: (1 - Math.min(1, tile.entered)) * Theme.mediaEnterRise }
                onActivated: {
                    tileSet.focusIndex = index
                    shots.openShot(index, tile)
                }

                Spring {
                    id: enter
                    motion: tile.index < shots.revealed ? "spatialDefault" : "effectsFast"
                    epsilon: 0.002
                    target: tile.laid && (tile.index < 5 || tile.index < shots.revealed) ? 1 : 0
                    onTargetChanged: if (Theme.reducedMotion) snap()
                }

                // "All N" on the fifth tile, at its bottom right: unfolds the mosaic.
                Item {
                    id: pill
                    readonly property bool wanted: tile.index === 4 && shots.count > 5 && !shots.unfolded
                    readonly property real shown: pillFade.value
                    //% "All %1"
                    readonly property string label: qsTrId("game.media.all").arg(shots.count)
                    x: tile.width - width - 8
                    y: tile.height - height - 8
                    width: pillRow.implicitWidth + 12 + 14
                    height: 32
                    opacity: shown
                    visible: tile.index === 4 && shots.count > 5 && shown > 0.01
                    activeFocusOnTab: visible && wanted
                    Accessible.role: Accessible.Button
                    Accessible.name: shots.movieCount > 0
                                     //% "Show all %1 screenshots and trailers"
                                     ? qsTrId("game.media.all_items_name").arg(shots.count)
                                     //% "Show all %1 screenshots"
                                     : qsTrId("game.media.all_name").arg(shots.count)
                    Accessible.onPressAction: shots.unfold()

                    Spring {
                        id: pillFade
                        motion: "effectsDefault"
                        epsilon: 0.005
                        target: pill.wanted ? 1 : 0
                        onTargetChanged: if (Theme.reducedMotion) snap()
                    }
                    Surface {
                        anchors.fill: parent
                        role: "secondaryContainer"
                        radius: height / 2
                    }
                    StateLayer {
                        radius: pill.height / 2
                        color: Theme.contentSecondaryContainer
                        hovered: pillHover.hovered
                        pressed: pillTap.pressed
                        pressX: pillTap.point.pressPosition.x
                        pressY: pillTap.point.pressPosition.y
                    }
                    Row {
                        id: pillRow
                        x: 12
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 6
                        Icon {
                            anchors.verticalCenter: parent.verticalCenter
                            name: "grid_view"
                            size: Theme.iconExtraSmall
                            color: Theme.contentSecondaryContainer
                        }
                        M3Text {
                            anchors.verticalCenter: parent.verticalCenter
                            role: "labelLarge"
                            text: pill.label
                            color: Theme.contentSecondaryContainer
                            Accessible.ignored: true
                        }
                    }
                    FocusRing {
                        targetRadius: pill.height / 2
                        shown: pill.activeFocus && Theme.keyboard
                    }
                    HoverHandler {
                        id: pillHover
                        cursorShape: Qt.PointingHandCursor
                    }
                    TapHandler {
                        id: pillTap
                        enabled: pill.wanted
                        gesturePolicy: TapHandler.ReleaseWithinBounds
                        onTapped: shots.unfold()
                    }
                    Keys.onPressed: event => {
                        if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                            shots.unfold()
                            event.accepted = true
                        }
                    }
                }
            }
        }
    }

    // ---- "Show fewer", after the unfolded grid
    Button {
        id: foldButton
        y: shots.foldTop
        variant: "text"
        //% "Show fewer"
        label: qsTrId("game.media.fold")
        opacity: foldFade.value
        visible: opacity > 0.01
        enabled: shots.unfolded
        Accessible.name: label
        onClicked: shots.fold()
        Spring {
            id: foldFade
            motion: "effectsDefault"
            epsilon: 0.005
            target: shots.unfolded ? 1 : 0
            onTargetChanged: if (Theme.reducedMotion) snap()
        }
    }
}
