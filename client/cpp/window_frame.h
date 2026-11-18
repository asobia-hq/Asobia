// WindowFrame: the window without the system title bar, keeping the system's window behaviour.
//
// QML element of Asobia.App. On Windows it removes the title bar from a normal framed window
// (WM_NCCALCSIZE) and answers WM_NCHITTEST itself, so Windows still does the moving, snapping,
// resizing, the shadow, the rounded corners and the Snap Layouts flyout; the minimise,
// maximise and close buttons are drawn in QML. Why this way and not another: client/README.md,
// "Window frame". Elsewhere (and with ASOBIA_FRAME=system) the system frame stays.
#pragma once

#include <QtCore/QAbstractNativeEventFilter>
#include <QtCore/QList>
#include <QtCore/QObject>
#include <QtCore/QPointer>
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
    // The maximise button: Windows 11 shows Snap Layouts while the pointer rests on it, so over
    // it the pointer belongs to the system, and its hover and press arrive here instead.
    Q_PROPERTY(QQuickItem *maximizeButton READ maximizeButton WRITE setMaximizeButton NOTIFY maximizeButtonChanged)
    Q_PROPERTY(bool maximizeHovered READ maximizeHovered NOTIFY maximizeHoveredChanged)
    Q_PROPERTY(bool maximizePressed READ maximizePressed NOTIFY maximizePressedChanged)
    // The system asks for less motion (Windows: "Animation effects" off).
    Q_PROPERTY(bool reducedMotion READ reducedMotion CONSTANT)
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
    QQuickItem *maximizeButton() const { return m_maximizeButton; }
    void setMaximizeButton(QQuickItem *item);
    bool maximizeHovered() const { return m_maximizeHovered; }
    bool maximizePressed() const { return m_maximizePressed; }
    bool reducedMotion() const { return m_reducedMotion; }
    QColor background() const { return m_background; }
    void setBackground(const QColor &color);

    // What the pointer at a scene position is over: "maximize", "caption" or "client".
    // The hit test of the system uses the same answer; the smoke test asks it directly.
    Q_INVOKABLE QString hitAt(qreal x, qreal y) const;

    bool nativeEventFilter(const QByteArray &eventType, void *message, qintptr *result) override;

signals:
    void nativeChanged();
    void windowChanged();
    void dragAreasChanged();
    void maximizeButtonChanged();
    void maximizeHoveredChanged();
    void maximizePressedChanged();
    void backgroundChanged();
    // A click on the maximise button that the system delivered (see maximizeButton).
    void maximizeClicked();

private:
    enum class Hit { Client, Caption, Maximize };
    Hit hitTest(QPointF scenePos) const;
    void setMaximizeHovered(bool hovered);
    void setMaximizePressed(bool pressed);
    void applyBackground();

    bool m_custom = false;
    bool m_reducedMotion = false;
    QPointer<QQuickWindow> m_window;
    QList<QPointer<QQuickItem>> m_dragAreas;
    QPointer<QQuickItem> m_maximizeButton;
    bool m_maximizeHovered = false;
    bool m_maximizePressed = false;
    QColor m_background;
    void *m_brush = nullptr; // HBRUSH in m_background, made on the first WM_ERASEBKGND after a change
    int m_darkFrame = -1;    // the dark mode last asked of the system frame (-1: not yet)
    void *m_hwnd = nullptr;  // HWND of the managed window (Windows platform, either frame)
};
