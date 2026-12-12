import QtQuick

// The adaptive layout of a page (Material 3, May 2026): from the window's width and the
// width the page lays out in, its breakpoint, its margins and its panes. Every page takes its
// side margin and its pane rectangles from here (Theme's adaptive layout tokens) instead of
// working out its own.
//
// - The breakpoint is the window's (M3: by window width), whatever the rail takes; the rail
//   takes its width out of the panes instead.
// - One flexible primary pane on the leading side. With `supporting`, a fixed supporting pane
//   (360 at expanded, 412 at large and extra-large) stands beside it, one spacer away, at the
//   trailing margin. When the primary pane would get narrower than Theme.panePrimaryMin, the
//   supporting pane goes below it and spans the content (reflow).
// - With `fixedFirst`, the fixed pane stands on the leading side and the flexible one after it
//   (list-detail: the list is the fixed pane, the detail the flexible one). It reflows the
//   same way; the page then shows one of the two (the Saves page: the list as an accordion).
// - With `divisible`, at extra-large the primary pane divides into two columns one spacer
//   apart, when each gets at least Theme.paneColumnMin (M3: extra width divides, it does not
//   stretch one column).
// - Running text stops at `readingWidth`, on its pane's (or column's) leading edge.
// - A side pane on the trailing edge (kit SidePane, the downloads) is as wide as a fixed
//   pane. It pushes the page aside only when the page keeps a primary pane of
//   Theme.panePrimaryMin beside it, with a spacer and both margins (`sidePanePushes`); a
//   narrower page gets it over its content, with a scrim. The threshold follows from the
//   tokens, it is no width of its own.
//
// Every value is in the page's coordinates and whole pixels. Positions only: what moves when
// the layout changes (a reflow) is the page's to animate.
QtObject {
    id: layout

    // The window's width (the breakpoint) and the page's (what is laid out).
    property real windowWidth: 0
    property real pageWidth: 0
    // A fixed supporting pane is wanted beside the primary one.
    property bool supporting: false
    // The primary pane may divide into two columns at extra-large.
    property bool divisible: false
    // The fixed pane comes first, on the leading side (list-detail).
    property bool fixedFirst: false

    readonly property string breakpoint: windowWidth >= Theme.breakpointExtraLarge ? "extraLarge"
                                       : windowWidth >= Theme.breakpointLarge ? "large"
                                       : windowWidth >= Theme.breakpointExpanded ? "expanded"
                                       : windowWidth >= 600 ? "medium" : "compact"
    // Expanded and up: two panes side by side are allowed at all.
    readonly property bool wide: breakpoint === "expanded" || breakpoint === "large" || breakpoint === "extraLarge"

    readonly property real margin: Theme.paneMargin
    readonly property real spacer: Theme.paneSpacer
    // Between the margins.
    readonly property real contentX: margin
    readonly property real contentWidth: Math.max(0, Math.round(pageWidth - 2 * margin))
    readonly property real contentRight: contentX + contentWidth

    readonly property real fixedWidth: breakpoint === "large" || breakpoint === "extraLarge"
                                       ? Theme.paneFixedLarge : Theme.paneFixedExpanded
    // The supporting pane beside the primary one; false when it is not wanted, or reflows.
    readonly property bool sideBySide: supporting && wide
                                       && contentWidth - spacer - fixedWidth >= Theme.panePrimaryMin
    // The supporting pane is wanted but stands below the primary one.
    readonly property bool reflowed: supporting && !sideBySide

    readonly property real primaryWidth: sideBySide ? contentWidth - spacer - fixedWidth : contentWidth
    readonly property real primaryX: sideBySide && fixedFirst ? contentX + fixedWidth + spacer : contentX
    readonly property real supportingX: !sideBySide || fixedFirst ? contentX : primaryX + primaryWidth + spacer
    readonly property real supportingWidth: sideBySide ? fixedWidth : contentWidth

    // Two columns in the primary pane, in the pane's own coordinates.
    readonly property bool divided: divisible && breakpoint === "extraLarge"
                                    && (primaryWidth - spacer) / 2 >= Theme.paneColumnMin
    readonly property real columnWidth: divided ? Math.floor((primaryWidth - spacer) / 2) : primaryWidth
    readonly property real secondColumnX: divided ? primaryWidth - columnWidth : 0
    // Running text: at most Theme.readingWidth, never wider than its column.
    readonly property real readingWidth: Math.min(columnWidth, Theme.readingWidth)

    // The side pane: its width (never wider than the page), the page width from which it
    // pushes, and whether it does.
    readonly property real sidePaneWidth: Math.max(0, Math.min(fixedWidth, Math.round(pageWidth)))
    readonly property real sidePanePushWidth: Theme.panePrimaryMin + spacer + sidePaneWidth + 2 * margin
    readonly property bool sidePanePushes: wide && pageWidth >= sidePanePushWidth
}
