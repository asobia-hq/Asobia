// WindowFrame (see window_frame.h). Window-system code of the window itself: it lives in the
// client, not in asobia-platform, because it works on Qt's own window and messages.
//
// How it works on Windows (the approach of Windows Terminal; Microsoft's guide "Support snap
// layouts for desktop apps on Windows 11"):
// - The window keeps its normal style (caption, thick frame, system menu, min and max boxes),
//   so Windows keeps Aero Snap, Win+arrows, Alt+Space, Alt+F4, the shadow, the rounded corners
//   and the animations.
// - WM_NCCALCSIZE: the system computes the frame as usual, then the top edge goes back to the
//   window's top, which removes the title bar but keeps the invisible resize borders on the
//   left, right and bottom. A maximised window hangs over the screen edges by the border
//   thickness, so its client area starts that much lower (and leaves room for a taskbar that
//   hides itself). Qt reads the frame size from the result of this message (qWindowsWndProc),
//   so its geometry stays right.
// - WM_NCHITTEST: the system's answer for the borders; then the top resize strip; then
//   HTMAXBUTTON over our maximise button (Snap Layouts), HTCAPTION over the empty background
//   of the drag areas, and HTCLIENT for everything else.
// - Over HTMAXBUTTON the pointer is in the "non-client" area: Qt sees no hover or clicks there,
//   so hover and press of that button are tracked here (WM_NCMOUSEMOVE, WM_NCMOUSELEAVE,
//   WM_NCLBUTTONDOWN/UP) and handed to QML through properties and maximizeClicked().
// - WM_ERASEBKGND (either frame): a live resize uncovers strips of the window before Qt has
//   drawn them, and Windows shows them in whatever the window's background holds, white by
//   default (Qt answers the message without painting). They are painted in `background`, the
//   window's own colour, instead. A fallback now, not the fix: the app asks Qt for the
//   swapchain without the flip model before it starts (QT_D3D_NO_FLIP=1, main.rs), which
//   takes a new window size at once, so the strips that wait for a frame are rare - but a
//   frame Qt has not drawn yet still shows this background.
// - A new size at rest (either frame): the window's title is given to it again, which makes
//   the compositor take the new shape for the pictures of the window that others keep (Alt+Tab,
//   the taskbar's preview). See refreshPicture().
// - WM_ENTERSIZEMOVE / WM_EXITSIZEMOVE (either frame): the system's modal move/size loop
//   begins and ends (a real drag of the caption or an edge). Between the two `liveResize` is
//   true: QML keeps the cards from gliding through every step (Library.qml, GameCard.qml).
//   The loop can also run one step of it as one presented frame (ASOBIA_SYNC_RESIZE=1,
//   syncFrame) and log every frame of it (ASOBIA_RESIZE_TRACE=1, traceFrame); both are
//   opt-in, both measured on a real machine first.
#include "window_frame.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QEventLoop>
#include <QtCore/QTimer>
#include <QtGui/QGuiApplication>

#include <algorithm>
#include <string>

#ifdef Q_OS_WIN
#include <windows.h>
#include <windowsx.h>
#include <dwmapi.h>
#include <shellapi.h>
#endif

namespace {

// Something in a drag area that keeps the pointer: a control (it takes the keyboard focus),
// anything that accepts mouse buttons (text fields, flickables, mouse areas) or an item with a
// tap, drag, pinch or wheel handler. Hover and point handlers only watch, so they do not count.
// Handlers are child objects of their item; they are told apart by class name, which needs no
// private Qt header. Any handler makes Qt set the item's acceptedMouseButtons, so for an item
// with handlers only the kind of handler tells.
bool takesInput(const QQuickItem *item)
{
    if (item->activeFocusOnTab())
        return true;
    bool hasHandlers = false;
    for (const QObject *child : item->children()) {
        if (!child->inherits("QQuickPointerHandler"))
            continue;
        if (child->inherits("QQuickTapHandler") || child->inherits("QQuickDragHandler")
            || child->inherits("QQuickPinchHandler") || child->inherits("QQuickWheelHandler"))
            return true;
        hasHandlers = true;
    }
    return !hasHandlers && item->acceptedMouseButtons() != Qt::NoButton;
}

bool showsAt(const QQuickItem *item, QPointF scenePos)
{
    return item && item->isVisible() && item->opacity() > 0.01
        && item->contains(item->mapFromScene(scenePos));
}

// The topmost child under a scene position, in stacking order (z, then declaration order).
// QQuickItem::childAt goes by declaration order only.
QQuickItem *topChildAt(const QQuickItem *parent, QPointF scenePos)
{
    QList<QQuickItem *> children = parent->childItems();
    std::stable_sort(children.begin(), children.end(),
                     [](const QQuickItem *a, const QQuickItem *b) { return a->z() < b->z(); });
    for (auto it = children.crbegin(); it != children.crend(); ++it) {
        if (showsAt(*it, scenePos))
            return *it;
    }
    return nullptr;
}

#ifdef Q_OS_WIN
// Windows 11 attribute and value (dwmapi.h of SDK 22000+), spelled out for older SDKs.
constexpr DWORD kWindowCornerPreference = 33; // DWMWA_WINDOW_CORNER_PREFERENCE
constexpr DWORD kCornerRound = 2;             // DWMWCP_ROUND
constexpr DWORD kImmersiveDarkMode = 20;      // DWMWA_USE_IMMERSIVE_DARK_MODE (Windows 10 20H1+)
constexpr DWORD kCloak = 13;                  // DWMWA_CLOAK (Windows 8+)
// A self-hiding taskbar shows itself when the pointer touches its screen edge; a maximised
// window covering that edge would block it, so the window leaves this many pixels free.
constexpr int kAutoHideTaskbarGap = 2;
// After a move, resize or restore, this much of the window's top (logical px) stays on its
// screen, and this much of its width.
constexpr int kReachableBand = 64;
constexpr int kReachableGrip = 96;
// syncFrame never waits longer than this for a frame: about one frame at 60 Hz, so a step of
// the drag never blocks the window procedure for more than one.
constexpr int kSyncFrameWaitMs = 16;
// refreshPicture waits this long after the last size change: a window coming back from the
// taskbar is still being shown when its WM_SIZE arrives, and a title set then did not help.
constexpr int kPictureRefreshDelayMs = 150;

// Thickness of the resize border at the window's DPI, in physical pixels.
int resizeBorder(HWND hwnd)
{
    const UINT dpi = GetDpiForWindow(hwnd);
    return GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
}

void leaveRoomForAutoHideTaskbar(HWND hwnd, RECT &client)
{
    APPBARDATA state{};
    state.cbSize = sizeof(state);
    if (!(SHAppBarMessage(ABM_GETSTATE, &state) & ABS_AUTOHIDE))
        return;
    MONITORINFO monitor{};
    monitor.cbSize = sizeof(monitor);
    if (!GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &monitor))
        return;
    const auto hasBar = [&monitor](UINT edge) {
        APPBARDATA bar{};
        bar.cbSize = sizeof(bar);
        bar.uEdge = edge;
        bar.rc = monitor.rcMonitor;
        return SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &bar) != 0;
    };
    if (hasBar(ABE_TOP))
        client.top += kAutoHideTaskbarGap;
    else if (hasBar(ABE_BOTTOM))
        client.bottom -= kAutoHideTaskbarGap;
    else if (hasBar(ABE_LEFT))
        client.left += kAutoHideTaskbarGap;
    else if (hasBar(ABE_RIGHT))
        client.right -= kAutoHideTaskbarGap;
}
#endif

} // namespace

WindowFrame::WindowFrame(QObject *parent)
    : QObject(parent)
{
#ifdef Q_OS_WIN
    m_custom = qEnvironmentVariable("ASOBIA_FRAME") != QLatin1String("system");
    BOOL animations = TRUE;
    if (SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &animations, 0))
        m_reducedMotion = !animations;
    // The opt-in live-resize flags (syncFrame, traceFrame below), decided once at start.
    m_syncResize = qEnvironmentVariable("ASOBIA_SYNC_RESIZE") == QLatin1String("1");
    m_resizeTrace = qEnvironmentVariable("ASOBIA_RESIZE_TRACE") == QLatin1String("1");
    m_traceClock.start();
#endif
}

WindowFrame::~WindowFrame()
{
    if (m_hwnd)
        QCoreApplication::instance()->removeNativeEventFilter(this);
#ifdef Q_OS_WIN
    if (m_brush)
        DeleteObject(static_cast<HBRUSH>(m_brush));
#endif
}

void WindowFrame::setWindow(QQuickWindow *window)
{
    if (m_window || !window)
        return; // set once
    m_window = window;
    emit windowChanged();
#ifdef Q_OS_WIN
    // The offscreen platform (smoke test) has no real window: the buttons are drawn, the
    // frame stays a plain Qt window.
    if (QGuiApplication::platformName() != QLatin1String("windows"))
        return;
    const QSize size = window->size();
    const HWND hwnd = reinterpret_cast<HWND>(window->winId()); // creates the native window
    m_hwnd = hwnd;
    if (qEnvironmentVariable("ASOBIA_WINDOW_AWAY") == QLatin1String("1")) {
        // The frame probe's window (Main.qml, `away`): shown without being activated (Qt's
        // window property for that), and cloaked, so the compositor keeps drawing it (its
        // picture in Alt+Tab, what the probe reads) while the screen never shows it, even
        // maximised. Before the window is first shown.
        window->setProperty("_q_showWithoutActivating", true);
        const BOOL cloak = TRUE;
        DwmSetWindowAttribute(hwnd, kCloak, &cloak, sizeof(cloak));
    }
    QCoreApplication::instance()->installNativeEventFilter(this);
    // The resize trace: frameSwapped is emitted on Qt's render thread, so traceFrame runs
    // queued, on this (GUI) thread. Connected only while the trace is on, so a frame without
    // the flag costs nothing.
    if (m_resizeTrace)
        connect(window, &QQuickWindow::frameSwapped, this, &WindowFrame::traceFrame);
    applyBackground();
    if (!m_custom)
        return; // the system frame: only the background (WM_ERASEBKGND) is ours
    // Windows 11 rounds the corners of normal windows anyway; asked for explicitly so a frame
    // without a title bar never comes out square. Older Windows ignore the attribute.
    DwmSetWindowAttribute(hwnd, kWindowCornerPreference, &kCornerRound, sizeof(kCornerRound));
    // Recompute the frame now (WM_NCCALCSIZE above), before the window is first shown.
    SetWindowPos(hwnd, nullptr, 0, 0, 0, 0,
                 SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE);
    // The title bar's height went to the client area: give back the size QML asked for.
    window->resize(size);
    emit nativeChanged();
#endif
}

QList<QObject *> WindowFrame::dragAreas() const
{
    QList<QObject *> areas;
    for (const auto &area : m_dragAreas) {
        if (area)
            areas.append(area);
    }
    return areas;
}

void WindowFrame::setDragAreas(const QList<QObject *> &areas)
{
    m_dragAreas.clear();
    for (QObject *area : areas) {
        if (auto *item = qobject_cast<QQuickItem *>(area))
            m_dragAreas.append(item);
    }
    emit dragAreasChanged();
}

QList<QObject *> WindowFrame::doubleClickAreas() const
{
    QList<QObject *> areas;
    for (const auto &area : m_doubleClickAreas) {
        if (area)
            areas.append(area);
    }
    return areas;
}

void WindowFrame::setDoubleClickAreas(const QList<QObject *> &areas)
{
    m_doubleClickAreas.clear();
    for (QObject *area : areas) {
        if (auto *item = qobject_cast<QQuickItem *>(area))
            m_doubleClickAreas.append(item);
    }
    emit doubleClickAreasChanged();
}

bool WindowFrame::togglesOnDoubleClick(QPointF scenePos) const
{
    if (hitTest(scenePos) != Hit::Caption)
        return false;
    return std::any_of(m_doubleClickAreas.cbegin(), m_doubleClickAreas.cend(),
                       [scenePos](const QPointer<QQuickItem> &area) { return showsAt(area, scenePos); });
}

QString WindowFrame::doubleClickAt(qreal x, qreal y) const
{
    return togglesOnDoubleClick(QPointF(x, y)) ? QStringLiteral("toggle") : QStringLiteral("nothing");
}

void WindowFrame::settle(bool restored)
{
#ifdef Q_OS_WIN
    const HWND hwnd = static_cast<HWND>(m_hwnd);
    if (!hwnd || !m_window || IsIconic(hwnd))
        return;
    RECT outer{};
    GetWindowRect(hwnd, &outer);
    // What shows of the window (without the invisible resize borders), where it may be.
    RECT shown = outer;
    DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &shown, sizeof(shown));
    const UINT dpi = GetDpiForWindow(hwnd);
    // The top band (the window's own title area) stays on a screen, and enough of the window
    // beside it to take hold of. A window whose band is on some screen (also one above or
    // beside this one) is left where the user put it, unless it was just restored.
    const int band = MulDiv(kReachableBand, static_cast<int>(dpi), 96);
    const int grip = MulDiv(kReachableGrip, static_cast<int>(dpi), 96);
    const POINT bandMiddle{(shown.left + shown.right) / 2, shown.top + band / 2};
    const bool bandOnScreen = MonitorFromPoint(bandMiddle, MONITOR_DEFAULTTONULL) != nullptr;
    MONITORINFO monitor{};
    monitor.cbSize = sizeof(monitor);
    if (!IsZoomed(hwnd) && (restored || !bandOnScreen)
        && GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &monitor)) {
        const RECT &work = monitor.rcWork;
        int dx = 0;
        int dy = 0;
        if (restored) {
            // Restored from maximised: the whole window on its screen, as far as it fits (its
            // top left corner wins over its bottom right one).
            if (shown.right > work.right)
                dx = work.right - shown.right;
            if (shown.left + dx < work.left)
                dx = work.left - shown.left;
            if (shown.bottom > work.bottom)
                dy = work.bottom - shown.bottom;
        } else if (shown.right < work.left + grip) {
            dx = work.left + grip - shown.right;
        } else if (shown.left > work.right - grip) {
            dx = work.right - grip - shown.left;
        }
        if (shown.top + dy < work.top)
            dy = work.top - shown.top;
        else if (shown.top + dy > work.bottom - band)
            dy = work.bottom - band - shown.top;
        if (dx != 0 || dy != 0) {
            SetWindowPos(hwnd, nullptr, outer.left + dx, outer.top + dy, 0, 0,
                         SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE);
            OffsetRect(&shown, dx, dy);
        }
    }
    // A frame at the final size, so what the compositor keeps of the window (its picture in
    // Alt+Tab) is of this size.
    m_window->requestUpdate();
    RECT client{};
    GetClientRect(hwnd, &client);
    const qreal ratio = m_window->devicePixelRatio();
    emit settled(QStringLiteral("%1, client %2x%3, Qt %4x%5 at %6, shown %7x%8")
                     .arg(IsZoomed(hwnd) ? QStringLiteral("maximised") : QStringLiteral("normal"))
                     .arg(client.right - client.left)
                     .arg(client.bottom - client.top)
                     .arg(qRound(m_window->width() * ratio))
                     .arg(qRound(m_window->height() * ratio))
                     .arg(ratio)
                     .arg(shown.right - shown.left)
                     .arg(shown.bottom - shown.top));
#else
    Q_UNUSED(restored);
#endif
}

void WindowFrame::logPlacement(const char *why)
{
#ifdef Q_OS_WIN
    if (!m_hwnd || m_liveResize)
        return;
    const HWND hwnd = static_cast<HWND>(m_hwnd);
    WINDOWPLACEMENT place{};
    place.length = sizeof(place);
    RECT now{};
    if (!GetWindowPlacement(hwnd, &place) || !GetWindowRect(hwnd, &now))
        return;
    const RECT &normal = place.rcNormalPosition;
    const QString state = QStringLiteral("show %1, normal %2,%3 %4x%5, now %6,%7 %8x%9")
                              .arg(place.showCmd)
                              .arg(normal.left)
                              .arg(normal.top)
                              .arg(normal.right - normal.left)
                              .arg(normal.bottom - normal.top)
                              .arg(now.left)
                              .arg(now.top)
                              .arg(now.right - now.left)
                              .arg(now.bottom - now.top);
    if (state == m_lastPlacement)
        return;
    m_lastPlacement = state;
    emit settled(QStringLiteral("%1: %2").arg(QLatin1String(why), state));
#else
    Q_UNUSED(why);
#endif
}

// Asked for on every new size at rest: WM_SIZE outside a live drag (maximised, restored,
// back from the taskbar, snapped, set by a program) and the end of a drag. The refresh runs
// kPictureRefreshDelayMs after the last of them (ASOBIA_PICTURE_DELAY=<ms> overrides it, for
// the frame probe: a delay longer than the probe's steps turns the refresh off, and the probe
// then fails).
void WindowFrame::queuePictureRefresh()
{
#ifdef Q_OS_WIN
    if (!m_hwnd)
        return;
    if (!m_pictureTimer) {
        m_pictureTimer = new QTimer(this);
        m_pictureTimer->setSingleShot(true);
        bool ok = false;
        const int delay = qEnvironmentVariableIntValue("ASOBIA_PICTURE_DELAY", &ok);
        m_pictureTimer->setInterval(ok ? delay : kPictureRefreshDelayMs);
        connect(m_pictureTimer, &QTimer::timeout, this, &WindowFrame::refreshPicture);
    }
    m_pictureTimer->start(); // again from zero: once the size has rested
#endif
}

// The Alt+Tab picture (27.11.2026, "squeezed into the window's old size"). Measured with
// crates/asobia-platform/examples/window_probe.rs on 06.12.2026: a picture of the window that
// someone registered before a size change (the shell keeps such pictures for Alt+Tab and the
// taskbar) went on drawing the new content into the box of the old size after the window was
// maximised (our frame; the system frame not) or came back from the taskbar at another size
// (either frame), and stayed so: a freshly registered picture was right, and so were the sizes
// the compositor reports (DWMWA_EXTENDED_FRAME_BOUNDS, the thumbnail's source size). A redraw
// of the frame, SWP_FRAMECHANGED, WM_NCPAINT, a move, DwmFlush, extending the frame into the
// client area or a top border of 1 px did not bring the old picture back in shape (a 1 px
// resize did only after the taskbar); the window's title set again did, at once, for our frame
// and the system's, with Direct3D and with plain GDI content alike (a test window of a few
// lines with our WM_NCCALCSIZE showed the same). So the title, unchanged, is set again:
// WM_SETTEXT goes through the system's default handling, which tells the compositor and the
// shell that the window changed. Nothing shows: the text is the same, and our frame draws no
// caption. Not seen by eye in the real Alt+Tab: the probe may not take the screen.
void WindowFrame::refreshPicture()
{
#ifdef Q_OS_WIN
    const HWND hwnd = static_cast<HWND>(m_hwnd);
    if (!hwnd || IsIconic(hwnd))
        return;
    const int length = GetWindowTextLengthW(hwnd);
    std::wstring title(static_cast<size_t>(length) + 1, L'\0');
    const int copied = GetWindowTextW(hwnd, title.data(), length + 1);
    title.resize(static_cast<size_t>(copied));
    SetWindowTextW(hwnd, title.c_str());
#endif
}

void WindowFrame::setMaximizeButton(QQuickItem *item)
{
    if (m_maximizeButton == item)
        return;
    m_maximizeButton = item;
    emit maximizeButtonChanged();
}

WindowFrame::Hit WindowFrame::hitTest(QPointF scenePos) const
{
    if (!m_window)
        return Hit::Client;
    if (showsAt(m_maximizeButton, scenePos))
        return Hit::Maximize;
    const bool inDragArea = std::any_of(m_dragAreas.cbegin(), m_dragAreas.cend(),
                                        [scenePos](const QPointer<QQuickItem> &area) { return showsAt(area, scenePos); });
    if (!inDragArea)
        return Hit::Client;
    // Walk down the topmost items under the pointer: a control anywhere on the way keeps it.
    for (QQuickItem *item = topChildAt(m_window->contentItem(), scenePos); item;
         item = topChildAt(item, scenePos)) {
        if (takesInput(item))
            return Hit::Client;
    }
    return Hit::Caption;
}

QString WindowFrame::hitAt(qreal x, qreal y) const
{
    switch (hitTest(QPointF(x, y))) {
    case Hit::Maximize:
        return QStringLiteral("maximize");
    case Hit::Caption:
        return QStringLiteral("caption");
    case Hit::Client:
        break;
    }
    return QStringLiteral("client");
}

void WindowFrame::setMaximizeHovered(bool hovered)
{
    if (m_maximizeHovered == hovered)
        return;
    m_maximizeHovered = hovered;
    emit maximizeHoveredChanged();
}

void WindowFrame::setBackground(const QColor &color)
{
    if (m_background == color)
        return;
    m_background = color;
    applyBackground();
    emit backgroundChanged();
}

// Runs on every colour step of a re-tint, so it stays cheap: no repaint, and the brush is
// made only when the system next asks for it (WM_ERASEBKGND).
void WindowFrame::applyBackground()
{
#ifdef Q_OS_WIN
    if (m_brush) {
        DeleteObject(static_cast<HBRUSH>(m_brush));
        m_brush = nullptr;
    }
    if (!m_hwnd || !m_background.isValid())
        return;
    // The system's own parts of the frame (the 1 px top border on Windows 10, the whole title
    // bar with ASOBIA_FRAME=system) go dark with a dark background.
    const BOOL dark = m_background.lightnessF() < 0.5;
    if (dark != m_darkFrame) {
        m_darkFrame = dark;
        DwmSetWindowAttribute(static_cast<HWND>(m_hwnd), kImmersiveDarkMode, &dark, sizeof(dark));
    }
#endif
}

void WindowFrame::setMaximizePressed(bool pressed)
{
    if (m_maximizePressed == pressed)
        return;
    m_maximizePressed = pressed;
    emit maximizePressedChanged();
}

// Between WM_ENTERSIZEMOVE and WM_EXITSIZEMOVE (the property above). QML reads it the moment
// the drag begins: the cards stop gliding at once (GameCard.qml), and the end of a resize
// that changed the column count lets them glide once to the final layout (Library.qml).
void WindowFrame::setLiveResize(bool live)
{
    if (m_liveResize == live)
        return;
    m_liveResize = live;
    emit liveResizeChanged();
}

// ASOBIA_SYNC_RESIZE=1: one mouse step, one presented frame. During the modal move/size loop
// the sizes arrive with the mouse, but Qt presents on its own schedule, so the frame the
// compositor keeps shows the size of one to three steps ago and the drag moves in big uneven
// steps (measured: 77 % of the steps lagged with the flip-model swapchain, 12 % after
// QT_D3D_NO_FLIP, which main.rs asks for; this closes what is left). The size the modal loop
// just set is rendered and presented here, before the window procedure returns.
//
// How: Qt's threaded render loop renders on its own thread, but polish and sync run on this
// one, so the wait below pumps events (a nested QEventLoop) - without that, the render thread
// would wait forever for a sync that cannot happen. The pump also brings the size change
// itself to the scene: Windows sent WM_WINDOWPOSCHANGED before this WM_SIZE, so the wake-up
// the resize posts arrives in the loop before the render thread's request for the scene.
// Whatever presents first ends the wait: a frame that was already in flight may be it, and
// it then shows the size of the step before, once. Bounded: never longer than
// kSyncFrameWaitMs, never forever.
//
// Opt-in because pumping events inside the window procedure re-enters it (a further mouse
// step, paint, posted events), which Qt's own code does not expect everywhere; off by
// default, on together with ASOBIA_RESIZE_TRACE to see what it does.
void WindowFrame::syncFrame()
{
    if (m_waitingFrame || !m_window)
        return;
    m_waitingFrame = true;
    m_window->update();
    QEventLoop wait;
    QTimer::singleShot(kSyncFrameWaitMs, &wait, &QEventLoop::quit);
    const QMetaObject::Connection swapped =
        connect(m_window, &QQuickWindow::frameSwapped, &wait, &QEventLoop::quit);
    wait.exec();
    disconnect(swapped);
    m_waitingFrame = false;
}

// ASOBIA_RESIZE_TRACE=1: one line per presented frame while the modal move/size loop runs -
// the milliseconds since the previous line (the drag's start for the first) and the window's
// size in device pixels, what the swapchain shows. Connected to QQuickWindow::frameSwapped
// (see setWindow), so the spacing of the lines measures a real mouse drag, frame by frame.
void WindowFrame::traceFrame()
{
    if (!m_liveResize || !m_window)
        return;
    const qint64 now = m_traceClock.elapsed();
    const qreal ratio = m_window->devicePixelRatio();
    emit resizeTrace(QStringLiteral("resize frame: %1 ms since the last, window %2x%3")
                         .arg(now - m_traceLastMs)
                         .arg(qRound(m_window->width() * ratio))
                         .arg(qRound(m_window->height() * ratio)));
    m_traceLastMs = now;
}

// Sent messages (WM_NCCALCSIZE, WM_NCHITTEST) come through Qt's window procedure; posted ones
// (the mouse messages) through Qt's event loop, where `result` may be null and returning true
// means the message is not dispatched at all.
bool WindowFrame::nativeEventFilter(const QByteArray &eventType, void *message, qintptr *result)
{
#ifdef Q_OS_WIN
    if (!m_hwnd || !m_window || eventType != "windows_generic_MSG")
        return false;
    const MSG *msg = static_cast<const MSG *>(message);
    const HWND hwnd = static_cast<HWND>(m_hwnd);
    if (msg->hwnd != hwnd)
        return false;
    const auto answer = [result](LRESULT value) {
        if (result)
            *result = value;
        return true;
    };

    // Where the window is and why it moved, for the log (the author saw it come back from
    // Alt+Tab in another shape, 04.12.2026, not reproduced yet); and a fresh frame once it is
    // shown again, so the compositor's picture of it (Alt+Tab) is not an old one.
    switch (msg->message) {
    case WM_ACTIVATE:
        if (LOWORD(msg->wParam) == WA_INACTIVE) {
            logPlacement("deactivated");
        } else {
            logPlacement("activated");
            m_window->requestUpdate();
        }
        break;
    case WM_DISPLAYCHANGE:
        logPlacement("display changed");
        break;
    case WM_DPICHANGED:
        logPlacement("dpi changed");
        break;
    case WM_WINDOWPOSCHANGED:
        logPlacement("placed");
        break;
    case WM_SIZE:
        if (msg->wParam == SIZE_MINIMIZED) {
            m_minimized = true;
            logPlacement("minimised");
        } else if (m_minimized) {
            m_minimized = false;
            logPlacement("back from minimised");
            m_window->requestUpdate();
        }
        break;
    default:
        break;
    }

    if (msg->message == WM_ERASEBKGND) {
        if (!m_background.isValid())
            return false;
        if (!m_brush)
            m_brush = CreateSolidBrush(RGB(m_background.red(), m_background.green(), m_background.blue()));
        RECT client{};
        GetClientRect(hwnd, &client);
        FillRect(reinterpret_cast<HDC>(msg->wParam), &client, static_cast<HBRUSH>(m_brush));
        return answer(1); // erased
    }
    if (msg->message == WM_ENTERSIZEMOVE || msg->message == WM_EXITSIZEMOVE) {
        // The system's modal move/size loop begins or ends (a real drag of the caption or an
        // edge, snapping included). Both frames: a live resize with the system frame shows
        // the same lag and the same strips.
        const bool live = msg->message == WM_ENTERSIZEMOVE;
        setLiveResize(live);
        if (!live)
            queuePictureRefresh(); // the size the drag ended at
        if (m_resizeTrace)
            m_traceLastMs = m_traceClock.elapsed(); // the first line counts from the drag's start
        if (!live && m_custom)
            QTimer::singleShot(0, this, [this] { settle(false); });
        return false;
    }
    if (msg->message == WM_SIZE && msg->wParam != SIZE_MINIMIZED && !m_liveResize)
        queuePictureRefresh();
    if (msg->message == WM_SIZE) {
        // One mouse step, one presented frame (ASOBIA_SYNC_RESIZE=1): a window going to the
        // taskbar shows no frame to wait for, and a step re-entered while the wait below
        // pumps is already on its way to the screen.
        if (m_liveResize && m_syncResize && !m_waitingFrame && msg->wParam != SIZE_MINIMIZED)
            syncFrame();
        if (m_custom && (msg->wParam == SIZE_MAXIMIZED || msg->wParam == SIZE_RESTORED)) {
            // Maximised, or back from it: once Qt has taken the new size, settle (above).
            const bool zoomed = msg->wParam == SIZE_MAXIMIZED;
            const bool restored = m_zoomed && msg->wParam == SIZE_RESTORED;
            if (zoomed != m_zoomed)
                QTimer::singleShot(0, this, [this, restored] { settle(restored); });
            m_zoomed = zoomed;
        }
        return false;
    }
    if (!m_custom)
        return false;

    switch (msg->message) {
    case WM_NCCALCSIZE: {
        if (!msg->wParam)
            return false;
        auto *params = reinterpret_cast<NCCALCSIZE_PARAMS *>(msg->lParam);
        const LONG windowTop = params->rgrc[0].top;
        const LRESULT standard = DefWindowProcW(hwnd, WM_NCCALCSIZE, msg->wParam, msg->lParam);
        if (standard != 0)
            return answer(standard);
        params->rgrc[0].top = windowTop;
        if (IsZoomed(hwnd)) {
            params->rgrc[0].top += resizeBorder(hwnd);
            leaveRoomForAutoHideTaskbar(hwnd, params->rgrc[0]);
        }
        return answer(0);
    }
    case WM_NCHITTEST: {
        // The left, right and bottom borders are still the system's.
        const LRESULT standard = DefWindowProcW(hwnd, WM_NCHITTEST, msg->wParam, msg->lParam);
        if (standard != HTCLIENT)
            return answer(standard);
        POINT point{GET_X_LPARAM(msg->lParam), GET_Y_LPARAM(msg->lParam)};
        ScreenToClient(hwnd, &point);
        if (!IsZoomed(hwnd)) {
            // The top border is inside the client area now.
            const int border = resizeBorder(hwnd);
            RECT client{};
            GetClientRect(hwnd, &client);
            if (point.y < border) {
                if (point.x < 2 * border)
                    return answer(HTTOPLEFT);
                if (point.x >= client.right - 2 * border)
                    return answer(HTTOPRIGHT);
                return answer(HTTOP);
            }
        }
        const qreal ratio = m_window->devicePixelRatio();
        switch (hitTest(QPointF(point.x / ratio, point.y / ratio))) {
        case Hit::Maximize:
            return answer(HTMAXBUTTON);
        case Hit::Caption:
            return answer(HTCAPTION);
        case Hit::Client:
            break;
        }
        return answer(HTCLIENT);
    }
    case WM_NCMOUSEMOVE:
        if (msg->wParam == HTMAXBUTTON) {
            if (!m_maximizeHovered) {
                // Ask for WM_NCMOUSELEAVE when the pointer leaves the button.
                TRACKMOUSEEVENT track{sizeof(track), TME_LEAVE | TME_NONCLIENT, hwnd, 0};
                TrackMouseEvent(&track);
            }
            setMaximizeHovered(true);
        } else {
            setMaximizeHovered(false);
            setMaximizePressed(false);
        }
        return false; // the system shows Snap Layouts from here on
    case WM_NCMOUSELEAVE:
    case WM_MOUSEMOVE:
        if (m_maximizeHovered || m_maximizePressed) {
            setMaximizeHovered(false);
            setMaximizePressed(false);
        }
        return false;
    case WM_NCLBUTTONDBLCLK:
        if (msg->wParam == HTCAPTION) {
            // Only the drag areas along the top maximise and restore like a title bar; a
            // double-click elsewhere (the rail) does nothing and is not passed on.
            POINT point{GET_X_LPARAM(msg->lParam), GET_Y_LPARAM(msg->lParam)};
            ScreenToClient(hwnd, &point);
            const qreal ratio = m_window->devicePixelRatio();
            if (togglesOnDoubleClick(QPointF(point.x / ratio, point.y / ratio)))
                return false;
            return answer(0);
        }
        if (msg->wParam != HTMAXBUTTON)
            return false;
        setMaximizePressed(true);
        return answer(0);
    case WM_NCLBUTTONDOWN:
        if (msg->wParam != HTMAXBUTTON)
            return false;
        // Not to the system: it would draw an old-style caption button and track it itself.
        setMaximizePressed(true);
        return answer(0);
    case WM_NCLBUTTONUP:
        if (msg->wParam != HTMAXBUTTON)
            return false;
        if (m_maximizePressed) {
            setMaximizePressed(false);
            emit maximizeClicked();
        }
        return answer(0);
    default:
        break;
    }
#else
    Q_UNUSED(eventType);
    Q_UNUSED(message);
    Q_UNUSED(result);
#endif
    return false;
}
