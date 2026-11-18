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
//   window's own colour, instead. The swapchain Qt renders with (D3D11, flip model, no
//   scaling) covers only the size of its last frame, so during a resize the strips beyond
//   it show this background until the next frame.
#include "window_frame.h"

#include <QtCore/QCoreApplication>
#include <QtGui/QGuiApplication>

#include <algorithm>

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
// A self-hiding taskbar shows itself when the pointer touches its screen edge; a maximised
// window covering that edge would block it, so the window leaves this many pixels free.
constexpr int kAutoHideTaskbarGap = 2;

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
    QCoreApplication::instance()->installNativeEventFilter(this);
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
    case WM_NCLBUTTONDOWN:
    case WM_NCLBUTTONDBLCLK:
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
