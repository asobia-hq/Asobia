// Small pieces of Qt that cxx-qt-lib does not expose, called from main.rs and backend.rs.
#include <QtCore/QCoreApplication>
#include <QtGui/QGuiApplication>
#include <QtGui/QIcon>
#include <QtGui/QKeyEvent>
#include <QtGui/QMouseEvent>
#include <QtGui/QWindow>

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

// Moves the mouse pointer (no buttons held) to a point of the first top-level window, in
// window coordinates, so hover handlers see it. Smoke test only (Backend.smokePointer).
extern "C" void asobia_send_pointer_move(double x, double y)
{
    const auto windows = QGuiApplication::topLevelWindows();
    if (windows.isEmpty())
        return;
    QWindow *window = windows.first();
    const QPointF local(x, y);
    QMouseEvent move(QEvent::MouseMove, local, local, window->mapToGlobal(local), Qt::NoButton,
                     Qt::NoButton, Qt::NoModifier);
    QCoreApplication::sendEvent(window, &move);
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
