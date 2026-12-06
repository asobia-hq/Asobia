import QtQuick

// Keeps a scrolling view at its end when room is added at its bottom, or taken away: the
// window's snackbar asks for room while it shows, and a list scrolled to its end moves its last
// rows up above the message instead of leaving them under it, then back down when it goes. A
// view anywhere else is left where it is (only kept within its new end). The room itself comes
// on a spring (the shell's), so the rows glide.
//
// `view` is a Flickable, or anything with `contentY` and `height`; `body` is the length of its
// content without the room (its contentHeight is body + room).
QtObject {
    id: follower

    property var view: null
    property real body: 0
    property real room: 0
    property real _was: 0

    onRoomChanged: {
        const was = _was
        _was = room
        if (!view)
            return
        const oldEnd = body + was - view.height
        const newEnd = Math.max(0, body + room - view.height)
        // A view whose content fits is at its end too: its last rows may stand where the
        // message comes.
        if (view.contentY >= oldEnd - 1)
            view.contentY = newEnd
        else if (view.contentY > newEnd)
            view.contentY = newEnd
    }
}
