import QtQuick

// A colour that moves to its new value on an effects spring when its owner's state changes.
// The owner names its state in `key` ("waiting", "failed", "active"...) and gives the colour
// of a state in `colourOf(key)`. A new key blends from the old state's colour to the new
// one's; both ends are read live, so the window re-tinting to another game (which blends on
// its own) is followed straight away and the two blends never fight. A state change in the
// middle of a blend starts again from the previous state's colour. With less motion the
// colour still blends (less motion drops shape morphs, not colour changes).
//
// Used by the progress parts (ProgressLine, CircularProgress, PlayPill).
QtObject {
    id: c

    property string key: ""
    // key => color; reads whatever it needs (Theme roles, the owner's tone).
    property var colourOf: null
    property string motion: "effectsDefault"
    readonly property color value: {
        if (!colourOf)
            return "transparent"
        const now = colourOf(key)
        const t = blend.value
        if (t >= 0.999 || _fromKey === key)
            return now
        return mix(colourOf(_fromKey), now, Math.max(0, t))
    }

    property string _fromKey: key
    property string _lastKey: key
    property bool _ready: false

    function mix(a, b, t) {
        return Qt.rgba(a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t,
                       a.b + (b.b - a.b) * t, a.a + (b.a - a.a) * t)
    }

    onKeyChanged: {
        if (!_ready) {
            _fromKey = key
            _lastKey = key
            return
        }
        _fromKey = _lastKey
        _lastKey = key
        blend.value = 0
        blend.velocity = 0
        blend.kick()
    }
    Component.onCompleted: {
        _fromKey = key
        _lastKey = key
        _ready = true
    }

    property Spring blend: Spring {
        motion: c.motion
        epsilon: 0.002
        target: 1
    }
}
