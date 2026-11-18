import QtQuick

// Text in an M3 type role, set in Roboto Flex. The optical-size axis follows the pixel size
// (as CSS `font-optical-sizing: auto` does); emphasized roles use the heavier M3 weight;
// `weight` / `width` let the few expressive headlines push the variable axes further.
Text {
    id: t

    property string role: "bodyMedium"
    property bool emphasized: false
    property int weight: -1         // overrides the role weight (wght axis, 100..1000)
    property real widthAxis: 100     // wdth axis, 25..151
    property real sizeOverride: 0
    readonly property var spec: Theme.typeScale[role]
    readonly property real size: sizeOverride > 0 ? sizeOverride : spec[0]
    readonly property int resolvedWeight: weight > 0 ? weight : (emphasized ? spec[4] : spec[3])

    color: Theme.contentSurface
    // Plain text, always: titles come from the daemon, and rich text would render markup
    // and even fetch <img> URLs.
    textFormat: Text.PlainText
    // Distance-field text for every role; why: Theme.textRenderType.
    renderType: Theme.textRenderType
    font.family: Theme.flex
    // Vertical-only hinting keeps glyph spacing even (without it the software renderer and
    // Linux draw gaps inside words).
    font.hintingPreference: Font.PreferVerticalHinting
    font.pixelSize: size
    font.letterSpacing: spec[2]
    font.weight: Math.min(900, Math.max(100, Math.round(resolvedWeight / 100) * 100))
    font.variableAxes: ({ "wght": resolvedWeight, "opsz": Math.min(144, Math.max(8, size)), "wdth": widthAxis })
    lineHeightMode: Text.FixedHeight
    lineHeight: sizeOverride > 0 ? Math.round(size * spec[1] / spec[0]) : spec[1]
    verticalAlignment: Text.AlignVCenter
}
