import QtQuick
import QtQuick.Shapes

// M3 state layer: the content colour at 8 % on hover, 10 % on focus and press, plus a press
// ripple growing from the pointer. Both are fills of the container's own rounded rectangle
// (the ripple is a radial gradient), so it is clipped by geometry, without offscreen layers.
// Invisible (and not rendered) at rest.
Shape {
    id: sl

    property color color: Theme.contentSurface
    property real radius: 0
    property real topLeftRadius: radius
    property real topRightRadius: radius
    property real bottomLeftRadius: radius
    property real bottomRightRadius: radius
    property bool hovered: false
    property bool focused: false
    property bool pressed: false
    property real pressX: width / 2
    property real pressY: height / 2

    anchors.fill: parent
    visible: base.value > 0.002 || rippleAlpha.value > 0.002
    preferredRendererType: Shape.CurveRenderer

    onPressedChanged: {
        if (pressed) {
            rippleRadius.value = 0
            rippleRadius.velocity = 0
            rippleRadius.target = Math.hypot(Math.max(pressX, width - pressX), Math.max(pressY, height - pressY))
            rippleRadius.kick()
            rippleAlpha.value = 0.12
            rippleAlpha.target = 0.12
        } else {
            rippleAlpha.target = 0
        }
    }

    Spring {
        id: base
        motion: "effectsDefault"
        epsilon: 0.0005
        target: sl.pressed ? Theme.statePressed : (sl.focused ? Theme.stateFocus : (sl.hovered ? Theme.stateHover : 0))
    }
    Spring {
        id: rippleRadius
        motion: "effectsSlow"
        epsilon: 0.5
    }
    Spring {
        id: rippleAlpha
        motion: "effectsSlow"
        epsilon: 0.0005
    }

    ShapePath {
        strokeWidth: -1
        strokeColor: "transparent"
        fillColor: Theme.alpha(sl.color, base.value)
        PathRectangle {
            width: sl.width
            height: sl.height
            topLeftRadius: sl.topLeftRadius
            topRightRadius: sl.topRightRadius
            bottomLeftRadius: sl.bottomLeftRadius
            bottomRightRadius: sl.bottomRightRadius
        }
    }
    ShapePath {
        strokeWidth: -1
        strokeColor: "transparent"
        fillGradient: RadialGradient {
            centerX: sl.pressX
            centerY: sl.pressY
            centerRadius: Math.max(1, rippleRadius.value)
            focalX: sl.pressX
            focalY: sl.pressY
            focalRadius: 0
            GradientStop { position: 0.0; color: Theme.alpha(sl.color, rippleAlpha.value) }
            GradientStop { position: 0.92; color: Theme.alpha(sl.color, rippleAlpha.value) }
            GradientStop { position: 1.0; color: Theme.alpha(sl.color, 0) }
        }
        PathRectangle {
            width: sl.width
            height: sl.height
            topLeftRadius: sl.topLeftRadius
            topRightRadius: sl.topRightRadius
            bottomLeftRadius: sl.bottomLeftRadius
            bottomRightRadius: sl.bottomRightRadius
        }
    }
}
