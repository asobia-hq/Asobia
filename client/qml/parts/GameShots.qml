pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// The About tab's screenshots and trailers (protocol 1.8: `game.about` lists them, `game.media`
// gives each picture as a local file, parts/MediaPictures.qml asks for them; protocol 1.9: the
// store's trailers come first): an M3 Expressive multi-browse carousel. A heading row (the
// title, "3 of 12", previous and next) over a ribbon of items that bleeds to the page's right
// edge: one large item (Theme.carouselLarge of the ribbon, 16:9, as tall as the page allows),
// one medium and small ones, the last of them cut in half by the edge, so the ribbon reads as
// going on. The author's concept (04.12.2026), the idea of it and not its code.
//
// The position is a number (the item in the large slot, with fractions while it moves); each
// item's width, place and corners follow it between the keylines (large, medium, small...;
// the one leaving goes small to the left, under the ribbon's edge). On the way to the last
// item the keylines turn around (M3's end keylines): the last one large against the content's
// right edge, the medium one and whole small ones before it, so the end has no hole. The
// picture inside an item
// keeps the large size and is seen through it (kit ImageWindow), so a small item shows the
// middle of its picture, moving a little against it (parallax). A veil of the page's colour
// dims the items away from the large one. A spring (spatialDefault: quick, a touch of
// overshoot) drives the position; with less motion it jumps, and the picture does not move.
//
// Moving: previous and next, a drag with a throw, a sideways wheel (or a tilted one, or Shift
// with the wheel: a notch per item; a touchpad's swipe follows the fingers and settles on the
// nearest item), and the arrows (Home, End) while the ribbon holds the keyboard. A wheel up or
// down over the ribbon is the page's: it scrolls the page, never the ribbon. A click on the
// large item opens the viewer there (Main.qml, parts/MediaViewer.qml); on any other, that item
// glides to the large slot. While the viewer pages, the ribbon follows it unseen under the
// viewer (follow()), so on closing the picture flies back into the large slot, and the keyboard
// goes back to the ribbon.
//
// A trailer shows its still with a play badge. In the large slot, once the ribbon rests there
// for Theme.trailerDelay, its trailer plays in the item, muted, while `previews` allows
// (trailers play by themselves, no less motion, the viewer closed) and the ribbon is on screen.
//
// Pictures: an item asks for its thumbnail when it is made, and the one in the large slot for
// the full picture, which takes over once decoded. Only the items in view and one beyond either
// side are made (a Loader each); the others are an empty Item. A picture that could not be had
// is a quiet tile with a crossed-out picture, says so in words, and a click on it asks again
// (as the user's own try again); it is not opened.
Item {
    id: shots

    required property var backend
    property string gameId: ""
    property string lang: "en"
    // [{ kind, id, pic, w?, h?, name? }]: the trailers, then the screenshots (GameAbout.qml).
    property var list: []
    // A trailer in the large slot may play its muted preview.
    property bool previews: false
    // How far the ribbon reaches past this item's right edge (to the page's edge).
    property real bleed: 0
    // The height of the page the ribbon stands in: the large item is sized by it.
    property real viewHeight: 800
    signal openShot(int index, Item tile)
    // An item to scroll into view (the page's scroller does it).
    signal reveal(Item item)

    readonly property alias pictures: pictures
    readonly property alias ribbon: ribbon
    readonly property alias header: header
    readonly property alias prevButton: prevButton
    readonly property alias nextButton: nextButton
    readonly property alias counter: counter
    readonly property alias glide: glide
    readonly property int count: list.length
    readonly property int movieCount: list.filter(x => x.kind === "movie").length
    readonly property int shotCount: count - movieCount

    implicitHeight: count > 0 ? ribbonClip.y + ribbonClip.height - ribbonPad : 0

    MediaPictures {
        id: pictures
        backend: shots.backend
        gameId: shots.gameId
        lang: shots.lang
    }

    // ---- geometry
    readonly property real gap: Theme.mediaGap
    readonly property real ribbonWidth: Math.max(1, Math.round(width + bleed))
    readonly property real heightCap: Math.max(Theme.carouselMinHeight,
                                               Math.min(Theme.carouselMaxHeight, viewHeight * Theme.carouselHeightShare))
    readonly property real largeW: Math.max(1, Math.round(Math.min(ribbonWidth * Theme.carouselLarge, heightCap * 16 / 9)))
    readonly property real itemH: Math.round(largeW * 9 / 16)
    // The keylines, left to right: the one leaving (small, past the ribbon's left edge), the
    // large one, the medium one, the small ones (the last of those in view cut in half by the
    // ribbon's right edge) and one more past the edge, where the next items come from.
    // { w: [...], x: [...] }; keyline k stands for the item `k - 1` places after the large one.
    readonly property var keys: {
        const L = largeW, g = gap, edge = ribbonWidth
        // The medium and the small ones grow together when the ribbon has room to spare (a
        // wide, short window), the medium up to Theme.carouselMediumMost of the large one;
        // "room to spare" is more than the medium and three and a half small ones take.
        const base = L * (Theme.carouselMedium + 3.5 * Theme.carouselSmall)
        const k = Math.max(1, Math.min(Theme.carouselMediumMost / Theme.carouselMedium, (edge - L - 2 * g) / base))
        const M = Math.round(L * Theme.carouselMedium * k)
        const small = L * Theme.carouselSmall * k
        // The small ones: `n` whole ones and half of one more reach the edge exactly.
        const room = edge - L - M - 2 * g
        let n = 0, S = small
        if (room >= small) {
            n = Math.max(1, Math.round((room + g) / (small + g) - 0.5))
            S = (room - n * g) / (n + 0.5)
        }
        S = Math.max(1, S)
        const w = [S, L, M]
        for (let i = 0; i < n + 2; ++i)
            w.push(S)
        const x = [-(S + g), 0]
        for (let i = 2; i < w.length; ++i)
            x.push(x[i - 1] + w[i - 1] + g)
        // At the end the keylines turn around, as M3's carousel does: the last item large
        // against the content's right edge (not the page's: the end shows as the end), the
        // medium one before it and whole small ones filling the rest from the content's left
        // edge, so the last page has no hole. `ew`/`ex`: keyline j for the item j places
        // before the last one.
        const left = Math.max(0, width) - L - M - 2 * g
        const ns = left >= small / 2 ? Math.max(1, Math.round((left + g) / (small + g))) : 0
        const es = ns > 0 ? Math.max(1, (left + g) / ns - g) : S
        const ew = [L, M], ex = [Math.max(0, width) - L]
        ex.push(ex[0] - g - M)
        for (let i = 0; i < ns + 1; ++i) {
            ew.push(es)
            ex.push(ex[ex.length - 1] - g - es)
        }
        return { w: w, x: x, ew: ew, ex: ex }
    }
    // The last place (in items after the large one) where an item is still in view.
    readonly property int reach: keys.w.length - 2
    // A value of the keylines `arr` for an item `d` places after the large one, in between
    // two keylines a straight line.
    function keyAt(arr, d) {
        const t = Math.max(-1, Math.min(arr.length - 2, d)) + 1
        const k = Math.floor(t), f = t - k
        const a = arr[k], b = arr[Math.min(k + 1, arr.length - 1)]
        return a + (b - a) * f
    }
    // How far the ribbon has turned to its end keylines: 0 up to the last but one item, 1 on
    // the last one (a straight line between).
    readonly property real endTurn: count < 2 ? 0 : Math.max(0, Math.min(1, position - (maxIndex - 1)))
    // Item `i`'s place in the ribbon now: { x, w, d } (`d`: places after the large one).
    function rectAt(i) {
        const d = i - position
        const sx = keyAt(keys.x, d), sw = keyAt(keys.w, d)
        const t = endTurn
        if (t <= 0)
            return { x: sx, w: sw, d: d }
        // The end keylines; past the last item (a drag or the spring's overshoot) the whole
        // ribbon goes on to the left.
        const j = maxIndex - i, n = keys.ew.length
        const ew = j < n ? keys.ew[Math.max(0, j)] : keys.ew[n - 1]
        const ex = (j < n ? keys.ex[Math.max(0, j)] : keys.ex[n - 1] - (j - n + 1) * (keys.ew[n - 1] + gap))
                   - Math.max(0, position - maxIndex) * unit
        return { x: sx + (ex - sx) * t, w: sw + (ew - sw) * t, d: d }
    }
    // Whether a place is in the ribbon (some of it inside its edges).
    function inView(r) {
        return r.x + r.w > 0.5 && r.x < ribbonWidth - 0.5
    }
    // The item under `x` (ribbon coordinates), or -1.
    function indexAt(x) {
        for (let i = Math.max(0, first); i <= Math.min(count - 1, last); ++i) {
            const r = rectAt(i)
            if (inView(r) && x >= r.x && x < r.x + r.w)
                return i
        }
        return -1
    }

    // ---- the position
    // The item the ribbon rests on, or goes to.
    property int current: 0
    readonly property int maxIndex: Math.max(0, count - 1)
    // Dragged (or swiped on a touchpad): the position follows the pointer.
    property bool dragging: false
    property real dragPos: 0
    readonly property real position: dragging ? dragPos : glide.value
    // At rest on `current`.
    readonly property bool settled: !dragging && !glide.running
    // The items made: in view, and one beyond on either side.
    // (Near the end, also those the end keylines show before the last one.)
    readonly property int first: Math.min(Math.floor(position) - 1, endTurn > 0 ? maxIndex - keys.ew.length : count)
    readonly property int last: Math.floor(position) + reach + 1
    // Each move by the user (the smoke test counts them).
    property int moves: 0

    Spring {
        id: glide
        motion: "spatialDefault"
        epsilon: 0.0005
    }
    function go(i) {
        if (count === 0)
            return
        const to = Math.max(0, Math.min(maxIndex, Math.round(i)))
        if (to !== current)
            moves += 1
        current = to
        glide.target = to
        if (Theme.reducedMotion)
            glide.snap()
        else
            glide.kick()
    }
    // The viewer moved to `i`: the ribbon is there at once (it is under the viewer).
    function follow(i) {
        if (count === 0)
            return
        dragging = false
        current = Math.max(0, Math.min(maxIndex, i))
        glide.target = current
        glide.snap()
    }
    // A drag or a swipe let go at `speed` (items per second): the throw, then the spring.
    function release(speed) {
        if (!dragging)
            return
        const from = dragPos
        dragging = false
        glide.value = from
        glide.velocity = Theme.reducedMotion ? 0 : speed
        const to = Math.max(0, Math.min(maxIndex, Math.round(from + speed * Theme.carouselThrow)))
        if (to !== current)
            moves += 1
        current = to
        glide.target = to
        if (Theme.reducedMotion)
            glide.snap()
        else
            glide.kick()
    }
    // A position a drag asks for, held back past the first and the last item.
    function resist(p) {
        if (p < 0)
            return p * Theme.carouselEdgeResist
        if (p > maxIndex)
            return maxIndex + (p - maxIndex) * Theme.carouselEdgeResist
        return p
    }
    // One step of the ribbon by the user: the large item and its neighbours.
    readonly property real unit: largeW + gap

    // Another game, or other items: back at the start.
    onGameIdChanged: follow(0)
    onCountChanged: if (current > maxIndex) follow(maxIndex)

    // ---- the wheel: sideways (a sideways or tilted wheel, Shift with the wheel, a touchpad's
    // swipe) pages the ribbon; up and down is the page's. True when the ribbon took it.
    property real wheelSum: 0
    function wheel(e) {
        const pixels = e.pixelDelta.x !== 0 || e.pixelDelta.y !== 0
        let dx = pixels ? e.pixelDelta.x : e.angleDelta.x
        let dy = pixels ? e.pixelDelta.y : e.angleDelta.y
        if ((e.modifiers & Qt.ShiftModifier) && dx === 0) {
            dx = dy
            dy = 0
        }
        if (dx === 0 || Math.abs(dy) > Math.abs(dx) || count < 2)
            return false
        if (pixels) {
            // A touchpad: the ribbon follows the fingers, and settles once they rest.
            if (!dragging) {
                dragPos = position
                dragging = true
            }
            glide.stop()
            dragPos = resist(dragPos - dx / unit)
            swipeRest.restart()
            return true
        }
        // A wheel: an item per notch (a fine wheel adds its steps up to a notch).
        wheelSum += dx
        if (Math.abs(wheelSum) >= 120) {
            go(current + (wheelSum < 0 ? 1 : -1))
            wheelSum = 0
        }
        wheelRest.restart()
        return true
    }
    Timer {
        id: swipeRest
        interval: Theme.carouselSwipeRest
        onTriggered: shots.release(0)
    }
    Timer {
        id: wheelRest
        interval: Theme.viewerSwipeRest
        onTriggered: shots.wheelSum = 0
    }

    // ---- what a click (or Enter) does to item `i`
    function picOf(i) {
        const item = i >= 0 && i < count ? list[i] : null
        return item ? String(item.pic !== undefined ? item.pic : item.id) : ""
    }
    function failedAt(i) {
        const pic = picOf(i)
        return pic !== "" && pictures.state(pic, "thumb") === "failed"
    }
    function activate(i) {
        if (i < 0 || i >= count)
            return
        const isMovie = list[i].kind === "movie"
        const failed = failedAt(i)
        // A picture that could not be had is asked for again, as the user's own try again.
        if (failed)
            pictures.retry(picOf(i), "thumb")
        if (i !== current) {
            go(i)
            return
        }
        if (!failed || isMovie)
            openShot(i, itemAt(i))
    }

    // ---- for the viewer and the smoke test
    // The made item of `i` (null when it is not made).
    function itemAt(i) {
        const cell = cells.itemAt(i)
        return cell ? cell.item : null
    }
    // Item `i` in window coordinates with its corner radius, or null when it is not in view
    // (the viewer then fades instead of flying back to it).
    function tileRect(i) {
        const t = itemAt(i)
        if (!t || !t.shown || t.x < -0.5 || t.x + t.width > ribbon.width + 0.5)
            return null
        const p = t.mapToItem(null, 0, 0)
        const win = shots.Window.window
        if (!win || p.y + t.height < 0 || p.y > win.height || p.x + t.width < 0 || p.x > win.width)
            return null
        return { x: p.x, y: p.y, w: t.width, h: t.height, radius: t.radius }
    }
    // The viewer closed: the keyboard goes back to the ribbon (it rests where the viewer was).
    function focusTile(i) {
        ribbon.forceActiveFocus(Qt.OtherFocusReason)
        // Again once the viewer has turned disabled (that can drop the focus on the window).
        Qt.callLater(refocus)
    }
    function refocus() {
        if (!ribbon.activeFocus && visible)
            ribbon.forceActiveFocus(Qt.OtherFocusReason)
    }
    function nameOf(i) {
        const item = list[i]
        if (item && item.kind === "movie")
            return Format.trailerName(item.name)
        //% "Screenshot %1 of %2"
        return qsTrId("game.media.shot").arg(i + 1 - movieCount).arg(shotCount)
    }
    // The ribbon stands inside the window (its middle line at least).
    function onScreen() {
        const win = shots.Window.window
        if (!win || !shots.visible)
            return false
        const p = ribbon.mapToItem(null, 0, ribbon.height / 2)
        return p.y >= 0 && p.y <= win.height
    }

    // ---- the heading: the title, where the ribbon is, previous and next
    Item {
        id: header
        width: shots.width
        height: 48
        M3Text {
            id: title
            anchors.verticalCenter: parent.verticalCenter
            role: "titleLarge"
            text: shots.movieCount > 0
                  //% "Screenshots and trailers"
                  ? qsTrId("game.media.shots_trailers")
                  //% "Screenshots"
                  : qsTrId("game.media.shots")
            elide: Text.ElideRight
            width: Math.min(implicitWidth, Math.max(0, nav.x - x - counter.implicitWidth - 2 * Theme.space200))
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }
        M3Text {
            id: counter
            x: title.x + title.width + Theme.space200
            anchors.verticalCenter: parent.verticalCenter
            role: "bodyLarge"
            color: Theme.contentSurfaceVariant
            // How many there are, not where the strip stands: "9 of 22" read as "on the ninth"
            // while the first ones showed (the design review 10.12.2026). The viewer says where.
            visible: shots.count > 1
            text: Number(shots.count).toLocaleString(Qt.locale(Format.localeName), "f", 0)
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        Row {
            id: nav
            x: parent.width - width
            anchors.verticalCenter: parent.verticalCenter
            spacing: Theme.space100
            visible: shots.count > 1
            IconButton {
                id: prevButton
                variant: "tonal"
                icon: "chevron_left"
                //% "Previous"
                tip: qsTrId("game.viewer.previous")
                enabled: shots.current > 0
                opacity: enabled ? 1 : Theme.disabledOpacity
                onClicked: shots.go(shots.current - 1)
            }
            IconButton {
                id: nextButton
                variant: "tonal"
                icon: "chevron_right"
                //% "Next"
                tip: qsTrId("game.viewer.next")
                enabled: shots.current < shots.maxIndex
                opacity: enabled ? 1 : Theme.disabledOpacity
                onClicked: shots.go(shots.current + 1)
            }
        }
    }

    // ---- the ribbon: clipped at the page's edge (and a little outside the items, so the focus
    // ring around the large one shows whole)
    readonly property real ribbonPad: 6
    Item {
        id: ribbonClip
        x: -shots.ribbonPad
        y: header.height + Theme.space200 - shots.ribbonPad
        width: shots.ribbonWidth + shots.ribbonPad
        height: shots.itemH + 2 * shots.ribbonPad
        clip: true
        visible: shots.count > 0

        Item {
            id: ribbon
            x: shots.ribbonPad
            y: shots.ribbonPad
            width: shots.ribbonWidth
            height: shots.itemH
            activeFocusOnTab: shots.count > 0
            Accessible.role: Accessible.List
            Accessible.name: title.text + (shots.count > 0 ? ": " + shots.nameOf(shots.current) : "")
            Accessible.description: shots.count > 1 ? counter.text : ""

            Keys.onPressed: event => {
                let to = shots.current
                switch (event.key) {
                case Qt.Key_Left: to = shots.current - 1; break
                case Qt.Key_Right: to = shots.current + 1; break
                case Qt.Key_Home: to = 0; break
                case Qt.Key_End: to = shots.maxIndex; break
                case Qt.Key_Return:
                case Qt.Key_Enter:
                case Qt.Key_Space:
                    shots.activate(shots.current)
                    event.accepted = true
                    return
                default:
                    return
                }
                Theme.keyboard = true
                shots.go(to)
                event.accepted = true
            }

            Repeater {
                id: cells
                model: shots.count
                delegate: Item {
                    id: cell
                    required property int index
                    readonly property bool near: index >= shots.first && index <= shots.last
                    readonly property Item item: loader.item
                    Loader {
                        id: loader
                        active: cell.near
                        sourceComponent: itemComponent
                    }
                }
            }

            // Presses, drags, clicks and the wheel, over the items (they take none themselves).
            MouseArea {
                id: pointer
                anchors.fill: parent
                hoverEnabled: true
                acceptedButtons: Qt.LeftButton
                preventStealing: true
                cursorShape: shots.dragging && pressed ? Qt.ClosedHandCursor
                                                       : (hoverIndex >= 0 ? Qt.PointingHandCursor : Qt.ArrowCursor)
                readonly property int hoverIndex: containsMouse ? shots.indexAt(mouseX) : -1
                property int pressIndex: -1
                property real startX: 0
                property real startPos: 0
                property real lastX: 0
                property real lastT: 0
                property real speed: 0
                property bool moved: false
                onWheel: wheel => {
                    wheel.accepted = shots.wheel(wheel)
                }
                onPressed: mouse => {
                    startX = mouse.x
                    lastX = mouse.x
                    lastT = Date.now()
                    speed = 0
                    moved = false
                    startPos = shots.position
                    pressIndex = shots.indexAt(mouse.x)
                }
                onPositionChanged: mouse => {
                    if (!pressed || shots.count < 2)
                        return
                    if (!moved && Math.abs(mouse.x - startX) < Qt.styleHints.startDragDistance)
                        return
                    if (!moved) {
                        moved = true
                        pressIndex = -1
                        glide.stop()
                        shots.dragPos = shots.position
                        startPos = shots.position
                        shots.dragging = true
                    }
                    const now = Date.now()
                    if (now > lastT)
                        speed = -(mouse.x - lastX) / shots.unit * 1000 / (now - lastT)
                    lastX = mouse.x
                    lastT = now
                    shots.dragPos = shots.resist(startPos - (mouse.x - startX) / shots.unit)
                }
                onReleased: mouse => {
                    pressIndex = -1
                    if (moved) {
                        // A pointer that rested before it was let go has no speed left.
                        const still = Date.now() - lastT > 100
                        shots.release(still ? 0 : speed)
                    }
                }
                onCanceled: {
                    pressIndex = -1
                    if (moved)
                        shots.release(0)
                }
                onClicked: mouse => {
                    if (!moved)
                        shots.activate(shots.indexAt(mouse.x))
                }
            }
        }
    }

    // One item of the ribbon, made while it is near the view (by its cell's Loader).
    Component {
        id: itemComponent
        Item {
            id: card

            readonly property int at: parent && parent.parent ? parent.parent.index : -1
            readonly property var shot: shots.list[at] || null
            readonly property bool isMovie: shot !== null && shot.kind === "movie"
            readonly property string picId: shots.picOf(at)
            // "", "waiting", "ready" or "failed": where its thumbnail stands.
            readonly property string phase: picId !== "" ? shots.pictures.state(picId, "thumb") : ""
            readonly property bool failed: phase === "failed"
            // Places after the large one (fractions while the ribbon moves).
            readonly property real d: at - shots.position
            readonly property bool isCurrent: at === shots.current
            // 1 in the large slot, 0 a place away or more.
            readonly property real big: Math.max(0, 1 - Math.abs(d))
            readonly property real radius: Theme.cornerLarge + (Theme.cornerExtraLarge - Theme.cornerLarge) * big
            readonly property bool shown: visible
            readonly property bool pictureShown: picture.ready && appear.value > 0.99
            readonly property bool placeholderShown: placeholder.visible
            readonly property alias picture: picture
            readonly property alias badge: badge
            readonly property alias preview: preview
            readonly property alias previewFollower: follower
            readonly property string name: shots.nameOf(at)
            //% "I couldn't load it. Press to try again"
            readonly property string failedText: qsTrId("game.media.failed")
            // The ribbon has rested on this trailer long enough: its preview is wanted.
            property bool previewing: false

            // Its place on the keylines now.
            readonly property var place: shots.rectAt(at)
            x: place.x
            width: place.w
            height: shots.itemH
            visible: shots.inView(place)
            Accessible.role: Accessible.Button
            Accessible.name: failed && !isMovie ? name + ". " + failedText : name
            Accessible.focusable: true
            Accessible.focused: ribbon.activeFocus && isCurrent
            Accessible.onPressAction: shots.activate(at)

            // Its thumbnail, once made; the full picture in the large slot (a screenshot only: a
            // trailer's still has one size).
            function ask() {
                if (picId === "")
                    return
                shots.pictures.want(picId, "thumb", false)
                if (wantsFull)
                    shots.pictures.want(picId, "full", false)
            }
            // Once its thumbnail is in (a failed one asks only for that again).
            readonly property bool wantsFull: !isMovie && isCurrent && shots.settled && phase === "ready"
            // Later, not inside the change that set it off (asking changes `phase` again).
            Component.onCompleted: ask()
            onPicIdChanged: askLater.restart()
            onWantsFullChanged: askLater.restart()
            Timer {
                id: askLater
                interval: 0
                onTriggered: card.ask()
            }

            Surface {
                id: placeholder
                anchors.fill: parent
                role: "surfaceContainerHigh"
                radius: card.radius
                visible: appear.value < 0.999
            }
            ImageWindow {
                id: picture
                anchors.fill: parent
                radius: card.radius
                frameWidth: shots.largeW
                frameHeight: shots.itemH
                // The middle of the picture, moving a little against the item as it goes.
                frameX: Math.max(0, Math.min(shots.largeW - card.width,
                                             (shots.largeW - card.width) / 2
                                             + (Theme.reducedMotion ? 0 : card.d * Theme.carouselParallax)))
                decodeWidth: Math.min(1920, Math.ceil(shots.largeW * Screen.devicePixelRatio / 128) * 128)
                source: card.picId !== "" ? shots.pictures.path(card.picId, "thumb") : ""
                detailSource: card.picId !== "" && !card.isMovie ? shots.pictures.path(card.picId, "full") : ""
                opacity: appear.value
                visible: opacity > 0.001
                Spring {
                    id: appear
                    motion: "effectsSlow"
                    epsilon: 0.002
                    target: picture.ready ? 1 : 0
                    onTargetChanged: if (Theme.reducedMotion) snap()
                }
            }
            Icon {
                anchors.centerIn: parent
                visible: card.failed && !card.isMovie && card.width >= Theme.iconMedium + 16
                name: "hide_image"
                size: Theme.iconMedium
                color: Theme.contentSurfaceVariant
            }

            // ---- a trailer: its muted preview in the large slot, and the play badge
            MovieFollower {
                id: follower
                backend: shots.backend
                gameId: shots.gameId
                lang: shots.lang
                movieId: card.isMovie && card.shot ? String(card.shot.id) : ""
                active: card.isMovie && card.previewing
            }
            readonly property bool mayPreview: isMovie && isCurrent && shots.settled && shots.previews && Theme.videoAllowed
            onMayPreviewChanged: if (!mayPreview) previewing = false
            Timer {
                id: dwell
                interval: Theme.trailerDelay
                repeat: true
                running: card.mayPreview && !card.previewing
                onTriggered: if (shots.onScreen()) card.previewing = true
            }
            // Scrolled out of view: the preview stops (it starts again when the ribbon is back).
            Timer {
                interval: Theme.trailerDelay
                repeat: true
                running: card.previewing
                onTriggered: if (!shots.onScreen()) card.previewing = false
            }
            // The large item's size (it plays only there), hidden as soon as the ribbon moves.
            Item {
                anchors.fill: parent
                visible: Math.abs(card.d) < 0.01
                VideoSurface {
                    id: preview
                    anchors.fill: parent
                    radius: card.radius
                    fill: "crop"
                    source: follower.url
                    active: card.previewing && follower.playable
                }
            }
            Item {
                id: badge
                readonly property real size: Math.round(Math.min(Theme.mediaPlayBadge, Math.max(Theme.mediaPlayBadgeSmall, card.height * 0.3)))
                anchors.centerIn: parent
                width: size
                height: size
                visible: card.isMovie && card.width >= size + 16
                opacity: 1 - preview.shown
                Surface {
                    anchors.fill: parent
                    role: "surfaceContainerHighest"
                    radius: width / 2
                    opacity: Theme.mediaPlayBadgeOpacity
                }
                Icon {
                    anchors.centerIn: parent
                    name: "play_arrow"
                    filled: true
                    size: badge.size >= Theme.mediaPlayBadge ? Theme.iconLarge : Theme.iconMedium
                    color: Theme.contentSurface
                }
            }

            // Away from the large slot, a veil of the page's colour.
            Surface {
                anchors.fill: parent
                role: "surface"
                radius: card.radius
                opacity: Math.min(Theme.dark ? Theme.carouselVeil : Theme.carouselVeilLight,
                                  Math.max(0, Math.abs(card.d) - 0.15) * 0.45)
                visible: opacity > 0.005
            }
            StateLayer {
                radius: card.radius
                color: Theme.contentSurface
                hovered: pointer.hoverIndex === card.at && !shots.dragging
                pressed: pointer.pressIndex === card.at && pointer.pressed
                pressX: pointer.mouseX - card.x
                pressY: pointer.mouseY
            }
            FocusRing {
                targetRadius: card.radius
                shown: ribbon.activeFocus && Theme.keyboard && card.isCurrent
            }
            Tooltip {
                text: card.failed && !card.isMovie ? card.failedText : card.name
                shown: (card.failed || card.isMovie) && pointer.hoverIndex === card.at && !shots.dragging
            }
        }
    }
}
