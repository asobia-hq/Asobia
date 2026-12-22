import QtQuick

// One row of a settings list (M3 Expressive "segmented" list): a tonal container with a
// leading icon in a circle, a title, a line of supporting text and a trailing control.
//
// Rows of one group stand 2 px apart; the group's first row has large top corners and its last
// row large bottom corners, the corners between them are small (`first`, `last`). Hovered and
// pressed, the small corners spring open a little, so the row under the pointer reads as one
// piece.
//
// - `toggle: true`: the trailing control is a kit Switch and the whole row is one control (a
//   tab stop with the role of a check box; a click anywhere, Space or Enter toggles; emits
//   `toggled`).
// - `splitToggle`: a second action before the switch. Each takes its own focus and
//   presses; the title and avatar still toggle the switch.
// - otherwise the trailing control is whatever the row's children are (`trailing`, default
//   property); the row itself takes no focus and no clicks, the control does.
// - `stacked: true` puts the trailing control under the text (narrow pages, wide controls).
// - `match`: text of a search; its first occurrence in the title is marked (no rich text).
// - `monogram` instead of `icon`: a few letters in the circle (a language, an account).
// - `below`: more content under the row (an in-row confirmation), shown on a spring as it
//   comes and goes (`belowShown`).
// - `clickable: true`: the whole row is one control that opens something (an item of a list
//   whose detail stands beside it): a tab stop with the role of a list item; a click, Space or
//   Enter emits `clicked`. `selected` fills it with the secondary container, as M3's
//   list-detail marks the item whose detail is shown.
// - `thumbnail`: a picture standing up in the leading place (2:3, as a game's cover) instead of
//   the circle; without one (`thumbnailShown` alone) the place shows two tones of
//   `thumbnailHue` with the monogram, or `thumbnailIcon`.
Item {
    id: row

    property string icon: ""
    property string monogram: ""
    // A round picture in the leading circle (an account's avatar, a `file:` URL); the icon or
    // the monogram stays under it until it is decoded, and if it cannot be.
    property string avatar: ""
    // The circle's colour role pair: "secondary" (default), "primary" or "tertiary" containers.
    property string tone: "secondary"
    property string title: ""
    property string supporting: ""
    // Shorter forms of `supporting`, best first: given, the line stays one line and shows the
    // first form that fits (Qt's multi-length text), the last one cut with "…". For a line of
    // facts whose last ones may go (a copy's: when, files, size); wrapped, its last word fell
    // on a line of its own and rows stood at different heights (the design review, 06.12.2026).
    property var supportingFits: []
    property string match: ""
    property bool first: true
    property bool last: true
    property bool toggle: false
    property bool splitToggle: false
    property string toggleName: title
    property bool checked: false
    property bool stacked: false
    property bool belowShown: false
    property bool clickable: false
    property bool selected: false
    property string thumbnail: ""
    property string thumbnailIcon: ""
    property real thumbnailHue: 0.6
    property bool thumbnailShown: thumbnail !== ""
    default property alias trailing: trailingSlot.data
    property alias below: belowSlot.data
    readonly property bool hovered: hover.hovered
    readonly property bool pressed: tap.pressed
    readonly property alias switchItem: sw
    readonly property alias titleItem: titleText
    readonly property bool avatarShown: face.shown
    readonly property real matchX: highlight.x
    signal toggled()
    signal clicked()
    // The whole row is one control (a switch, or something to open).
    readonly property bool control: (toggle && !splitToggle) || clickable

    readonly property real pad: 16
    readonly property real lead: icon !== "" || monogram !== "" || avatar !== "" || thumbnailShown ? Theme.listThumbnailWidth + 16 : 0
    readonly property real switchRoom: toggle ? sw.width + (splitToggle ? Theme.space150 : 0) : 0
    readonly property real trailingWidth: switchRoom + (toggle && !splitToggle ? 0 : trailingSlot.childrenRect.width)
    readonly property real textWidth: Math.max(0, width - 2 * pad - lead - (stacked ? 0 : trailingWidth + (trailingWidth > 0 ? 16 : 0)))
    readonly property real textHeight: titleText.height + (supporting !== "" ? supportingText.height : 0)
    readonly property real mainHeight: Math.max(supporting !== "" ? 72 : 56, textHeight + 24,
                                                thumbnailShown ? thumb.height + 16 : 0)
    readonly property real stackedRoom: stacked && trailingWidth > 0 ? trailingSlot.childrenRect.height + 16 : 0

    implicitHeight: mainHeight + stackedRoom + belowHeight.value
    clip: belowShown || belowHeight.value > 0.5

    activeFocusOnTab: control && enabled
    Accessible.role: toggle && !splitToggle ? Accessible.CheckBox : (clickable ? Accessible.ListItem : Accessible.Grouping)
    Accessible.name: toggle && !splitToggle ? toggleName : title
    Accessible.description: supporting
    Accessible.checkable: toggle && !splitToggle
    Accessible.checked: toggle && !splitToggle && checked
    Accessible.selectable: clickable
    Accessible.selected: clickable && selected
    Accessible.onToggleAction: if (row.toggle && !row.splitToggle && row.enabled) row.toggled()
    Accessible.onPressAction: if (row.control) row.activate()

    function activate() {
        if (!row.enabled)
            return
        if (row.toggle)
            row.toggled()
        else if (row.clickable)
            row.clicked()
    }

    // Small corners between rows, a little rounder under the pointer and when pressed.
    readonly property real outer: Theme.cornerLargeIncreased
    readonly property real innerRest: Theme.cornerExtraSmall
    Spring {
        id: inner
        motion: "spatialFast"
        epsilon: 0.05
        target: !row.control && !row.splitToggle ? row.innerRest
               : (row.pressed ? Theme.cornerLarge : (row.hovered ? Theme.cornerSmall : row.innerRest))
    }
    Spring {
        id: belowHeight
        motion: "spatialDefault"
        epsilon: 0.5
        target: row.belowShown ? belowSlot.childrenRect.height + 8 : 0
    }

    Surface {
        id: box
        anchors.fill: parent
        // Selected: the item of a list-detail whose detail is shown (M3: secondary container).
        role: row.selected ? "secondaryContainer" : "surfaceContainer"
        topLeftRadius: row.first ? row.outer : inner.value
        topRightRadius: row.first ? row.outer : inner.value
        bottomLeftRadius: row.last ? row.outer : inner.value
        bottomRightRadius: row.last ? row.outer : inner.value
    }
    StateLayer {
        topLeftRadius: box.topLeftRadius
        topRightRadius: box.topRightRadius
        bottomLeftRadius: box.bottomLeftRadius
        bottomRightRadius: box.bottomRightRadius
        hovered: (row.control || row.splitToggle) && row.enabled && row.hovered
        pressed: (row.control || row.splitToggle) && row.enabled && row.pressed
        pressX: tap.point.pressPosition.x
        pressY: tap.point.pressPosition.y
    }

    // The leading thumbnail: a picture standing up, or two tones with the monogram or an icon.
    Item {
        id: thumb
        visible: row.thumbnailShown
        x: row.pad
        y: (row.mainHeight - height) / 2
        width: Theme.listThumbnailWidth
        height: Math.round(width * 1.5)
        opacity: row.enabled ? 1 : 0.38
        Rectangle {
            anchors.fill: parent
            radius: Theme.cornerSmall
            antialiasing: true
            visible: !cover.shown
            gradient: Gradient {
                GradientStop { position: 0; color: Theme.fallbackTop(row.thumbnailHue) }
                GradientStop { position: 1; color: Theme.fallbackBottom(row.thumbnailHue) }
            }
        }
        Image {
            anchors.centerIn: parent
            width: Math.round(parent.width * 0.6)
            height: width
            visible: !cover.shown && row.thumbnailIcon !== ""
            source: visible ? row.thumbnailIcon : ""
            sourceSize: Qt.size(96, 96)
            fillMode: Image.PreserveAspectFit
            asynchronous: true
            smooth: true
            mipmap: true
        }
        M3Text {
            anchors.centerIn: parent
            visible: !cover.shown && row.thumbnailIcon === ""
            role: "titleMedium"
            weight: Theme.weightFallbackTitle
            text: row.monogram
            color: Theme.fallbackText
        }
        RoundedImage {
            id: cover
            readonly property bool shown: status === Image.Ready
            anchors.fill: parent
            visible: row.thumbnail !== ""
            source: row.thumbnail
            radius: Theme.cornerSmall
            decodeWidth: Math.ceil(Theme.listThumbnailWidth * 2 * Screen.devicePixelRatio)
            Accessible.ignored: true
        }
    }

    // The leading circle.
    Rectangle {
        id: badge
        visible: row.lead > 0 && !row.thumbnailShown
        x: row.pad
        y: (row.mainHeight - height) / 2
        width: 40
        height: 40
        radius: width / 2
        antialiasing: true
        color: row.tone === "primary" ? Theme.primaryContainer
             : row.tone === "tertiary" ? Theme.tertiaryContainer : Theme.secondaryContainer
        readonly property color content: row.tone === "primary" ? Theme.contentPrimaryContainer
             : row.tone === "tertiary" ? Theme.contentTertiaryContainer : Theme.contentSecondaryContainer
        opacity: row.enabled ? 1 : 0.38
        Icon {
            anchors.centerIn: parent
            visible: row.monogram === "" && !face.shown
            name: row.icon
            size: Theme.iconSmall
            filled: true
            color: badge.content
        }
        M3Text {
            anchors.centerIn: parent
            visible: row.monogram !== "" && !face.shown
            role: "titleSmall"
            emphasized: true
            text: row.monogram
            color: badge.content
        }
        RoundedImage {
            id: face
            readonly property bool shown: status === Image.Ready
            anchors.fill: parent
            visible: row.avatar !== ""
            radius: width / 2
            source: row.avatar
            decodeWidth: Math.ceil(40 * Screen.devicePixelRatio)
            Accessible.ignored: true
        }
    }

    Item {
        id: textBox
        x: row.pad + row.lead
        y: (row.mainHeight - row.textHeight) / 2
        width: row.textWidth
        height: row.textHeight
        opacity: row.enabled ? 1 : 0.38

        // The search match, behind the title's letters.
        TextMetrics {
            id: before
            font: titleText.font
            text: highlight.index > 0 ? row.title.substring(0, highlight.index) : ""
        }
        TextMetrics {
            id: matched
            font: titleText.font
            text: highlight.index >= 0 ? row.title.substring(highlight.index, highlight.index + row.match.length) : ""
        }
        Rectangle {
            id: highlight
            readonly property int index: row.match.length > 0
                                         ? row.title.toLocaleLowerCase().indexOf(row.match.toLocaleLowerCase()) : -1
            // The match is drawn on the first line only (a wrapped title has none).
            visible: index >= 0 && matched.advanceWidth > 0 && titleText.lineCount === 1
            x: Math.min(before.advanceWidth, titleText.width) - 2
            y: titleText.y + (titleText.height - height) / 2
            width: Math.min(matched.advanceWidth, titleText.width - x) + 4
            height: titleText.font.pixelSize + 6
            radius: Theme.cornerExtraSmall
            color: Theme.tertiaryContainer
        }
        M3Text {
            id: titleText
            width: parent.width
            role: "titleMedium"
            color: row.selected ? Theme.contentSecondaryContainer : Theme.contentSurface
            text: row.title
            // A longer language's title takes a second line before it is cut.
            wrapMode: Text.WordWrap
            maximumLineCount: 2
            elide: Text.ElideRight
        }
        M3Text {
            id: supportingText
            y: titleText.height
            width: parent.width
            visible: row.supporting !== ""
            role: "bodyMedium"
            text: row.supportingFits.length > 0 ? [row.supporting].concat(row.supportingFits).join("") : row.supporting
            color: row.selected ? Theme.contentSecondaryContainer : Theme.contentSurfaceVariant
            wrapMode: row.supportingFits.length > 0 ? Text.NoWrap : Text.WordWrap
            elide: row.supportingFits.length > 0 ? Text.ElideRight : Text.ElideNone
            lineHeightMode: Text.ProportionalHeight
            lineHeight: 1.15
        }
    }

    Item {
        id: trailingSlot
        visible: !row.toggle || row.splitToggle
        x: row.stacked ? row.pad + row.lead : row.width - row.pad - row.switchRoom - childrenRect.width
        y: row.stacked ? row.mainHeight - 8 : (row.mainHeight - childrenRect.height) / 2
        width: childrenRect.width
        height: childrenRect.height
    }
    Switch {
        id: sw
        visible: row.toggle
        standalone: row.splitToggle
        name: row.toggleName
        onToggled: row.toggled()
        enabled: row.enabled
        checked: row.checked
        x: row.width - row.pad - width
        y: (row.mainHeight - height) / 2
        hot: row.hovered
        held: row.pressed
    }

    Item {
        id: belowSlot
        x: row.pad + row.lead
        y: row.mainHeight + row.stackedRoom
        width: row.width - 2 * row.pad - row.lead
        height: childrenRect.height
        opacity: Math.max(0, Math.min(1, belowHeight.value / Math.max(1, belowSlot.childrenRect.height)))
        // Shown at once when asked for, so its controls can take the focus while it opens;
        // while it closes it stays until the row clips it away. (Not `opacity > 0.01`:
        // visible feeds childrenRect, which this item's own opacity is measured against.)
        visible: row.belowShown || belowHeight.value > 0.5
    }

    FocusRing {
        target: box
        targetRadius: row.outer
        shown: row.activeFocus && Theme.keyboard
    }
    // Leave both trailing controls entirely outside this hit area, even when one is disabled.
    Item {
        width: row.splitToggle ? Math.max(0, trailingSlot.x - Theme.space100) : row.width
        height: row.height
        enabled: (row.control || row.splitToggle) && row.enabled
        HoverHandler {
            id: hover
            cursorShape: Qt.PointingHandCursor
        }
        TapHandler {
            id: tap
            gesturePolicy: TapHandler.ReleaseWithinBounds
            onTapped: row.activate()
        }
    }
    Keys.onPressed: event => {
        if (row.control && (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter)) {
            row.activate()
            event.accepted = true
        }
    }
}
