import QtQuick
import QtQuick.Window
import Asobia.Kit
import Asobia.App

// Minimise, maximise or restore, and close: the window's own buttons in place of the system
// title bar (see WindowFrame in cpp/window_frame.h). On the right, in the Windows order.
Row {
    id: controls

    required property Window window
    required property WindowFrame frame
    readonly property bool maximized: window.visibility === Window.Maximized
    readonly property Item minimizeButton: minimizeBtn
    readonly property Item maximizeButton: maximizeBtn
    readonly property Item closeButton: closeBtn

    spacing: 8

    function toggleMaximized() {
        if (maximized)
            window.showNormal()
        else
            window.showMaximized()
    }

    WindowButton {
        id: minimizeBtn
        kind: "minimize"
        //% "Minimise"
        tip: qsTrId("window.minimize")
        onClicked: controls.window.showMinimized()
    }
    WindowButton {
        id: maximizeBtn
        kind: controls.maximized ? "restore" : "maximize"
        tip: controls.maximized
             //% "Restore"
             ? qsTrId("window.restore")
             //% "Maximise"
             : qsTrId("window.maximize")
        systemHovered: controls.frame.maximizeHovered
        systemPressed: controls.frame.maximizePressed
        onClicked: controls.toggleMaximized()
    }
    WindowButton {
        id: closeBtn
        kind: "close"
        //% "Close"
        tip: qsTrId("window.close")
        onClicked: controls.window.close()
    }

    // A click on maximise that Windows delivered (the pointer is the system's there).
    Connections {
        target: controls.frame
        function onMaximizeClicked() {
            controls.toggleMaximized()
        }
    }
}
