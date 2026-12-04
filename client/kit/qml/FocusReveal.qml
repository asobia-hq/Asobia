import QtQuick

// Tells a page which control to scroll into view when the keyboard focus moves (`moved`).
// Only the keyboard's moves count (Theme.keyboard: Tab, the arrows): a click that focuses a
// control never scrolls the page. And the focus coming back to the control it was on before
// the window lost it (Alt+Tab away and back) is no move at all: the page stays where it was
// read (the author's page scrolled by itself after Alt+Tab, 04.12.2026).
//
// Followed through the window's signal, not a binding to the focus: a page's answer may move
// the focus again while the change is being told.
Item {
    id: follow

    // Moves are told only while this is on (the page shows, say).
    property bool active: true
    signal moved(Item item)

    // The control the focus was on last, and the one it was on when the window lost it.
    property Item _last: null
    property Item _away: null

    visible: false
    width: 0
    height: 0

    Connections {
        target: follow.Window.window
        function onActiveFocusItemChanged() {
            follow.consider(follow.Window.window ? follow.Window.window.activeFocusItem : null)
        }
    }

    // One change of the focus (`item` null: the window lost it).
    function consider(item) {
        if (!item) {
            if (_last)
                _away = _last
            return
        }
        const back = item === _away
        _away = null
        _last = item
        if (!back && active && Theme.keyboard)
            moved(item)
    }
}
