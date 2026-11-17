// Small pieces of Qt that cxx-qt-lib does not expose, called from main.rs and backend.rs.
#include <QtCore/QCoreApplication>
#include <QtGui/QGuiApplication>
#include <QtGui/QKeyEvent>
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
