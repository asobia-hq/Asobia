import QtQuick

// A colour that moves to its new value on an effects spring when its owner's state changes.
// The owner names its state in `key` ("waiting", "failed", "active"...) and gives the colour
// of a state in `colourOf(key)`. A new key blends from the colour on screen at that moment to
// the new state's; the new end is read live, so the window re-tinting to another game (which
// blends on its own) is followed straight away and the two blends never fight. A state
// change in the middle of a blend starts from where the blend stood, so a quick flip back and
// forth (the network coming and going) never jumps. With less motion the colour still blends
// (less motion drops shape morphs, not colour changes).
//
// `still` (a hidden or minimised window, an owner that is not shown or frozen): the colour
// lands at once, without a frame.
//
// Used by the progress parts (ProgressLine, CircularProgress, PlayPill) and ChoiceCard.
QtObject {
    id: c

    property string key: ""
    // key => color; reads whatever it needs (Theme roles, the owner's tone).
    property var colourOf: null
    property string motion: "effectsDefault"
    property bool still: false
    readonly property color value: {
        if (!colourOf)
            return "transparent"
        const now = colourOf(key)
        const t = blend.value
        if (t >= 0.999)
            return now
        return mix(_fromColour, now, Math.max(0, t))
    }

    // Where the running blend started: the colour on screen when the key changed.
    property color _fromColour: "transparent"
    property bool _ready: false

    function mix(a, b, t) {
        return Qt.rgba(a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t,
                       a.b + (b.b - a.b) * t, a.a + (b.a - a.a) * t)
    }

    property string _lastKey: ""
    onKeyChanged: {
        if (!_ready || !colourOf) {
            _lastKey = key
            return
        }
        // What was on screen a moment ago: the old state's colour, or the blend toward it.
        const before = colourOf(_lastKey)
        const t = blend.value
        _fromColour = t >= 0.999 ? before : mix(_fromColour, before, Math.max(0, t))
        _lastKey = key
        blend.value = 0
        blend.velocity = 0
        if (still)
            blend.snap()
        else
            blend.kick()
    }
    onStillChanged: if (still) blend.snap()
    Component.onCompleted: {
        _lastKey = key
        _ready = true
    }

    property Spring blend: Spring {
        motion: c.motion
        epsilon: 0.002
        target: 1
    }
}
