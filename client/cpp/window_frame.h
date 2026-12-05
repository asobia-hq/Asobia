// WindowFrame: the window without the system title bar, keeping the system's window behaviour.
//
// QML element of Asobia.App. On Windows it removes the title bar from a normal framed window
// (WM_NCCALCSIZE) and answers WM_NCHITTEST itself, so Windows still does the moving, snapping,
// resizing, the shadow, the rounded corners and the Snap Layouts flyout; the minimise,
// maximise and close buttons are drawn in QML. Why this way and not another: client/README.md,
// "Window frame". Elsewhere (and with ASOBIA_FRAME=system) the system frame stays.
#pragma once

#include <QtCore/QAbstractNativeEventFilter>
#include <QtCore/QElapsedTimer>
#include <QtCore/QList>
#include <QtCore/QObject>
#include <QtCore/QPointer>
#include <QtCore/QTimer>
#include <QtGui/QColor>
#include <QtQml/qqmlregistration.h>
#include <QtQuick/QQuickItem>
#include <QtQuick/QQuickWindow>

class WindowFrame : public QObject, public QAbstractNativeEventFilter
{
    Q_OBJECT
    QML_ELEMENT

    // True when the window draws its own title area and buttons (Windows, unless
    // ASOBIA_FRAME=system). Decided once at start.
    Q_PROPERTY(bool custom READ custom CONSTANT)
    // True when the system really runs the frame as described above: a real Windows window
    // (not the offscreen platform of the smoke test).
    Q_PROPERTY(bool native READ isNative NOTIFY nativeChanged)
    // The window to manage. Set once.
    Q_PROPERTY(QQuickWindow *window READ window WRITE setWindow NOTIFY windowChanged)
    // Areas where the empty background moves the window like a title bar (drag, double-click,
    // right-click menu, Aero Snap). Interactive items inside them keep their input: anything
    // with activeFocusOnTab, that accepts mouse buttons, or with a tap, drag, pinch or wheel
    // handler.
    Q_PROPERTY(QList<QObject *> dragAreas READ dragAreas WRITE setDragAreas NOTIFY dragAreasChanged)
    // The drag areas where a double-click maximises or restores the window, as on a title
    // bar: those along the window's top. In the others (the rail down the side) a double-click
    // does nothing. Windows places a window it restores or unsnaps as if the point under the
    // pointer were in a title bar at its top, so a double-click low on the rail threw the
    // window down past the screen's edge (27.11.2026).
    Q_PROPERTY(QList<QObject *> doubleClickAreas READ doubleClickAreas WRITE setDoubleClickAreas NOTIFY doubleClickAreasChanged)
    // The maximise button: Windows 11 shows Snap Layouts while the pointer rests on it, so over
    // it the pointer belongs to the system, and its hover and press arrive here instead.
    Q_PROPERTY(QQuickItem *maximizeButton READ maximizeButton WRITE setMaximizeButton NOTIFY maximizeButtonChanged)
    Q_PROPERTY(bool maximizeHovered READ maximizeHovered NOTIFY maximizeHoveredChanged)
    Q_PROPERTY(bool maximizePressed READ maximizePressed NOTIFY maximizePressedChanged)
    // The system asks for less motion (Windows: "Animation effects" off).
    Q_PROPERTY(bool reducedMotion READ reducedMotion CONSTANT)
    // True while the system runs its modal move/size loop: between WM_ENTERSIZEMOVE and
    // WM_EXITSIZEMOVE, a real drag of the window or one of its edges. QML then keeps the cards
    // from gliding through every step (Library.qml, GameCard.qml): they jump instead, so
    // nothing is mid-flight while the window follows the mouse.
    Q_PROPERTY(bool liveResize READ liveResize NOTIFY liveResizeChanged)
    // The colour the system paints parts of the window with before Qt has drawn them: the
    // strips a live resize uncovers, and the window before its first frame (Windows, both
    // frames). Bind it to the window's own colour, so those strips never flash white.
    Q_PROPERTY(QColor background READ background WRITE setBackground NOTIFY backgroundChanged)

public:
    explicit WindowFrame(QObject *parent = nullptr);
    ~WindowFrame() override;

    bool custom() const { return m_custom; }
    bool isNative() const { return m_hwnd != nullptr && m_custom; }
    QQuickWindow *window() const { return m_window; }
    void setWindow(QQuickWindow *window);
    QList<QObject *> dragAreas() const;
    void setDragAreas(const QList<QObject *> &areas);
    QList<QObject *> doubleClickAreas() const;
    void setDoubleClickAreas(const QList<QObject *> &areas);
    QQuickItem *maximizeButton() const { return m_maximizeButton; }
    void setMaximizeButton(QQuickItem *item);
    bool maximizeHovered() const { return m_maximizeHovered; }
    bool maximizePressed() const { return m_maximizePressed; }
    bool liveResize() const { return m_liveResize; }
    bool reducedMotion() const { return m_reducedMotion; }
    QColor background() const { return m_background; }
    void setBackground(const QColor &color);

    // What the pointer at a scene position is over: "maximize", "caption" or "client".
    // The hit test of the system uses the same answer; the smoke test asks it directly.
    Q_INVOKABLE QString hitAt(qreal x, qreal y) const;
    // What a double-click at a scene position does to the window: "toggle" (maximise or
    // restore, the system's) or "nothing". The same answer the window gives; for the smoke test.
    Q_INVOKABLE QString doubleClickAt(qreal x, qreal y) const;

    bool nativeEventFilter(const QByteArray &eventType, void *message, qintptr *result) override;

signals:
    void nativeChanged();
    void windowChanged();
    void dragAreasChanged();
    void doubleClickAreasChanged();
    // The window came to rest at a new size or place (the end of a drag or resize, maximised,
    // restored): the sizes the system, Qt and the compositor have for it, in words, for the log.
    void settled(const QString &report);
    void maximizeButtonChanged();
    void maximizeHoveredChanged();
    void maximizePressedChanged();
    void backgroundChanged();
    // A click on the maximise button that the system delivered (see maximizeButton).
    void maximizeClicked();
    void liveResizeChanged();
    // ASOBIA_RESIZE_TRACE=1: one line per presented frame while the modal move/size loop runs
    // (the milliseconds since the previous line, the window's size), for the log: Main.qml
    // hands it to Backend.log.
    void resizeTrace(const QString &line);

private:
    enum class Hit { Client, Caption, Maximize };
    Hit hitTest(QPointF scenePos) const;
    bool togglesOnDoubleClick(QPointF scenePos) const;
    // After the window came to rest: keeps its top band reachable on its screen (and, after a
    // restore, the whole window), redraws it at its final size and reports the sizes.
    void settle(bool restored);
    void setMaximizeHovered(bool hovered);
    void setMaximizePressed(bool pressed);
    void applyBackground();
    // Between WM_ENTERSIZEMOVE and WM_EXITSIZEMOVE (the property above).
    void setLiveResize(bool live);
    // ASOBIA_SYNC_RESIZE=1, a live resize: asks Qt to render and present the size the modal
    // loop just set before the window procedure returns (see window_frame.cpp).
    void syncFrame();
    // ASOBIA_RESIZE_TRACE=1: connected to QQuickWindow::frameSwapped, runs queued on this
    // (GUI) thread; one line per presented frame while a live resize runs.
    void traceFrame();
    // A line for the log (through `settled`) when the window's placement changed: why (`why`),
    // the system's show state and normal rectangle, and the rectangle now. One line per real
    // change; nothing while a live resize runs (its end is told by settle()).
    void logPlacement(const char *why);
    // After a new size at rest: the window's title set again, so the pictures of the window
    // that the shell keeps (Alt+Tab, the taskbar's preview) take its new shape (see
    // window_frame.cpp). Once the size has rested a moment (a timer, restarted by every
    // change).
    void queuePictureRefresh();
    void refreshPicture();

    bool m_custom = false;
    bool m_reducedMotion = false;
    QPointer<QQuickWindow> m_window;
    QList<QPointer<QQuickItem>> m_dragAreas;
    QList<QPointer<QQuickItem>> m_doubleClickAreas;
    bool m_zoomed = false;   // maximised at the last WM_SIZE
    bool m_minimized = false; // minimised at the last WM_SIZE
    QString m_lastPlacement;  // the last line logPlacement() told
    QTimer *m_pictureTimer = nullptr; // refreshPicture() after the size has rested (made on first use)
    QPointer<QQuickItem> m_maximizeButton;
    bool m_maximizeHovered = false;
    bool m_maximizePressed = false;
    QColor m_background;
    void *m_brush = nullptr; // HBRUSH in m_background, made on the first WM_ERASEBKGND after a change
    int m_darkFrame = -1;    // the dark mode last asked of the system frame (-1: not yet)
    void *m_hwnd = nullptr;  // HWND of the managed window (Windows platform, either frame)
    bool m_liveResize = false;   // the modal move/size loop runs (WM_ENTERSIZEMOVE/EXITSIZEMOVE)
    bool m_syncResize = false;   // ASOBIA_SYNC_RESIZE=1: one mouse step, one frame (syncFrame)
    bool m_resizeTrace = false;  // ASOBIA_RESIZE_TRACE=1: a line per frame (traceFrame)
    bool m_waitingFrame = false; // inside syncFrame's bounded wait (a re-entered step is left alone)
    QElapsedTimer m_traceClock;  // traceFrame's clock (a drag's start resets it)
    qint64 m_traceLastMs = 0;    // when the last trace line went out (ms on m_traceClock)
};
