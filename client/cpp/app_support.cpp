// Small pieces of Qt that cxx-qt-lib does not expose, called from main.rs and backend.rs.
#include <QtCore/QCoreApplication>
#include <QtGui/QGuiApplication>
#include <QtGui/QIcon>
#include <QtGui/QImage>
#include <QtGui/QKeyEvent>
#include <QtGui/QMouseEvent>
#include <QtGui/QWheelEvent>
#include <QtGui/QWindow>
#include <QtQuick/QQuickWindow>
#include <QtCore/QtMath>
#include <QtCore/QByteArray>
#include <cstring>

// Sets an environment variable where Qt reads it: Qt reads the C runtime's own copy of the
// environment (qgetenv), which Rust's std::env::set_var (SetEnvironmentVariableW on Windows)
// does not change (red team 22.11.2026). `value` is UTF-8.
extern "C" bool asobia_set_qt_env(const char *name, const char *value)
{
    return qputenv(name, QByteArray(value));
}

// Copies the variable as Qt sees it into `out` (at most `size` bytes, NUL-terminated): its
// length, or -1 when it is not set or does not fit. Used to check `asobia_set_qt_env`.
extern "C" int asobia_qt_env(const char *name, char *out, int size)
{
    if (!qEnvironmentVariableIsSet(name))
        return -1;
    const QByteArray value = qgetenv(name);
    if (size <= 0 || value.size() >= size)
        return -1;
    memcpy(out, value.constData(), static_cast<size_t>(value.size()));
    out[value.size()] = '\0';
    return static_cast<int>(value.size());
}

// How many top-level windows exist. Zero after loading Main.qml means it failed to load.
extern "C" int asobia_window_count()
{
    return static_cast<int>(QGuiApplication::topLevelWindows().size());
}

// Sends one key press and release to the first top-level window, as if typed. Used only by
// the smoke test (Backend.smokeKey), which cannot type otherwise: the window runs headless.
extern "C" void asobia_send_key(int key, int modifiers)
{
    const auto windows = QGuiApplication::topLevelWindows();
    if (windows.isEmpty())
        return;
    QWindow *window = windows.first();
    const auto mods = Qt::KeyboardModifiers(modifiers);
    QKeyEvent press(QEvent::KeyPress, key, mods);
    QKeyEvent release(QEvent::KeyRelease, key, mods);
    QCoreApplication::sendEvent(window, &press);
    QCoreApplication::sendEvent(window, &release);
}

// Sends one mouse event to the first top-level window at `x`, `y` (window coordinates), as a
// real mouse would: `kind` 0 moves with no button held, 1 presses the left button, 2 releases
// it, 3 moves with the left button held (a drag), 4 is the second press of a double click (Qt
// sends it instead of a press), 5 presses the right button, 6 releases it (a context menu), 7
// presses the side button "back" and 8 releases it (the viewer takes it as Esc).
// Used only by the smoke test (Backend.smokePointer) to check hover, clicks, drags and the
// card menu: Qt Quick keeps the last position and checks hover again every frame while
// things under it move, the same as for a real pointer that stands still.
extern "C" void asobia_send_pointer(int kind, double x, double y)
{
    const auto windows = QGuiApplication::topLevelWindows();
    if (windows.isEmpty())
        return;
    QWindow *window = windows.first();
    const QPointF local(x, y);
    const QEvent::Type type = kind == 1 || kind == 5 || kind == 7   ? QEvent::MouseButtonPress
                              : kind == 2 || kind == 6 || kind == 8 ? QEvent::MouseButtonRelease
                              : kind == 4                           ? QEvent::MouseButtonDblClick
                                                                    : QEvent::MouseMove;
    const bool right = kind == 5 || kind == 6;
    const bool back = kind == 7 || kind == 8;
    // A move reports no button of its own, only the buttons held.
    const Qt::MouseButton button = kind == 1 || kind == 2 || kind == 4 ? Qt::LeftButton
                              : right                                  ? Qt::RightButton
                              : back                                   ? Qt::BackButton
                                                                       : Qt::NoButton;
    const Qt::MouseButtons held = kind == 1 || kind == 3 || kind == 4 ? Qt::MouseButtons(Qt::LeftButton)
                              : kind == 5                            ? Qt::MouseButtons(Qt::RightButton)
                              : kind == 7                            ? Qt::MouseButtons(Qt::BackButton)
                                                                     : Qt::MouseButtons();
    QMouseEvent event(type, local, local, window->mapToGlobal(local), button, held, Qt::NoModifier);
    QCoreApplication::sendEvent(window, &event);
}

// Sends one wheel event to the first top-level window at `x`, `y` (window coordinates):
// `angle` in eighths of a degree (a mouse notch is 120), `pixels` as a precision touchpad
// gives them (0 for a mouse), with Qt modifier codes. Used only by the smoke test
// (Backend.smokeWheel) to check how the library grid scrolls.
extern "C" void asobia_send_wheel(double x, double y, int angle, int pixels, int modifiers)
{
    const auto windows = QGuiApplication::topLevelWindows();
    if (windows.isEmpty())
        return;
    QWindow *window = windows.first();
    const QPointF local(x, y);
    QWheelEvent event(local, window->mapToGlobal(local), QPoint(0, pixels), QPoint(0, angle),
                      Qt::NoButton, Qt::KeyboardModifiers(modifiers),
                      pixels != 0 ? Qt::ScrollUpdate : Qt::NoScrollPhase, false);
    QCoreApplication::sendEvent(window, &event);
}

// The colour the first top-level window shows at `x`, `y` (window coordinates) as 0xRRGGBB,
// or -1 outside it. Renders the window into an image first (QQuickWindow::grabWindow), so it
// is slow: only for the smoke test (Backend.smokePixel), a few calls per run.
extern "C" int asobia_pixel_at(double x, double y)
{
    const auto windows = QGuiApplication::topLevelWindows();
    auto *window = windows.isEmpty() ? nullptr : qobject_cast<QQuickWindow *>(windows.first());
    if (!window)
        return -1;
    const QImage image = window->grabWindow();
    const qreal ratio = image.devicePixelRatio();
    const QPoint at(qFloor(x * ratio), qFloor(y * ratio));
    if (!image.rect().contains(at))
        return -1;
    return static_cast<int>(image.pixel(at) & 0xffffff);
}

// Saves the part `x`, `y`, `w`, `h` (window coordinates) of the first top-level window to the
// PNG file `path` (UTF-8), each pixel blown up `zoom` times without smoothing. Only for the
// smoke test (Backend.smokeGrab). A hidden window is rendered offscreen with the graphics API
// in use (QQuickWindow::grabWindow), so with QT_QUICK_BACKEND=rhi it shows what the GPU
// renderers (the curve renderer of Shapes, distance-field text) draw, without any window on
// a screen.
extern "C" bool asobia_grab(const char *path, double x, double y, double w, double h, int zoom)
{
    const auto windows = QGuiApplication::topLevelWindows();
    auto *window = windows.isEmpty() ? nullptr : qobject_cast<QQuickWindow *>(windows.first());
    if (!window || !path)
        return false;
    if (!window->isVisible() && !window->handle())
        window->create();
    const QImage image = window->grabWindow();
    if (image.isNull())
        return false;
    const qreal ratio = image.devicePixelRatio();
    const QRect part = QRect(qFloor(x * ratio), qFloor(y * ratio), qCeil(w * ratio), qCeil(h * ratio))
                           .intersected(image.rect());
    if (part.isEmpty())
        return false;
    QImage cut = image.copy(part);
    cut.setDevicePixelRatio(1);
    const int z = qBound(1, zoom, 16);
    if (z > 1)
        cut = cut.scaled(cut.size() * z, Qt::IgnoreAspectRatio, Qt::FastTransformation);
    return cut.save(QString::fromUtf8(path), "PNG");
}

// The logo as the icon of every window (title, taskbar, Alt+Tab). On Windows the exe also
// carries it as a resource (asobia-ui.rc) for Explorer; this one is for the running window,
// on every system. The PNGs are rendered by assets/logo/build-ico.py and compiled in by build.rs.
extern "C" void asobia_set_window_icon()
{
    QIcon icon;
    for (const int size : {16, 20, 24, 32, 40, 48, 64, 96, 128, 256})
        icon.addFile(QStringLiteral(":/icons/asobia-%1.png").arg(size), QSize(size, size));
    QGuiApplication::setWindowIcon(icon);
}

#ifdef Q_OS_WIN
#ifndef PSAPI_VERSION
#define PSAPI_VERSION 2
#endif
#include <windows.h>
#include <psapi.h>
#include <tlhelp32.h>
#endif

// The process's private memory in MB (committed and not shared), or -1 where unknown. Only for
// the smoke test (Backend.smokeMemoryMb): a leak shows as growth over repeated cycles.
extern "C" double asobia_private_mb()
{
#ifdef Q_OS_WIN
    PROCESS_MEMORY_COUNTERS_EX counters{};
    counters.cb = sizeof(counters);
    if (GetProcessMemoryInfo(GetCurrentProcess(), reinterpret_cast<PROCESS_MEMORY_COUNTERS *>(&counters),
                             sizeof(counters)))
        return double(counters.PrivateUsage) / (1024.0 * 1024.0);
#endif
    return -1;
}

// How many threads the process has, or -1 where unknown. Only for the smoke test
// (Backend.smokeThreads): a video decoder that is not freed keeps its threads.
extern "C" int asobia_thread_count()
{
#ifdef Q_OS_WIN
    const DWORD self = GetCurrentProcessId();
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
    if (snap == INVALID_HANDLE_VALUE)
        return -1;
    THREADENTRY32 entry{};
    entry.dwSize = sizeof(entry);
    int count = 0;
    for (BOOL ok = Thread32First(snap, &entry); ok; ok = Thread32Next(snap, &entry)) {
        if (entry.th32OwnerProcessID == self)
            count += 1;
    }
    CloseHandle(snap);
    return count;
#else
    return -1;
#endif
}
