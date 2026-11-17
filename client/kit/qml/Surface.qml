import QtQuick

// A surface: every pane, card container and panel of a screen is a Surface, never a bare
// Rectangle with a colour of its own.
//
// Today a Surface is a tonal fill with rounded corners (the "material" style). The glass theme
// (after v0.1) will draw the same Surface with its refraction shader instead, so screens do not
// change when the style does. See the client plan, section "Glass as a theme".
Rectangle {
    id: surface

    // The colour role it is filled with: "surface", "surfaceContainer", "secondaryContainer"...
    // A screen that blends two roles (a card turning into a page) sets `color` itself, with
    // Theme.over(), and the role is then only a hint for the glass theme.
    property string role: "surface"
    // M3 elevation level: 0, 1, 3, 6, 8 or 12. In M3 depth shows first as the tone of the role;
    // the level is kept for shadows and for the glass theme.
    property int elevation: 0

    color: Theme[role]
    antialiasing: true
}
