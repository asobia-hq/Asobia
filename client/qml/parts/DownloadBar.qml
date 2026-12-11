import QtQuick
import Asobia.Kit

// A thin line that fills as a download goes: the card's cover, the game page and the
// downloads list show one (Asobia's own downloads, protocol 1.15). The fill follows the
// progress on a spring. With an unknown size (`progress` below 0) only the track shows.
Item {
    id: bar

    // How far along, 0..1; below 0: not known yet.
    property real progress: -1
    // A job that waits (queued, paused, held): the fill is quieter.
    property bool waiting: false
    // What it is the progress of, for screen readers.
    property string label: ""

    implicitHeight: Theme.downloadBarHeight
    Accessible.role: Accessible.ProgressBar
    Accessible.name: label
    Accessible.ignored: label === ""

    Spring {
        id: fill
        motion: "effectsDefault"
        target: Math.max(0, bar.progress)
    }

    Surface {
        anchors.fill: parent
        role: "secondaryContainer"
        radius: height / 2
    }
    Surface {
        visible: bar.progress >= 0
        width: Math.max(height, bar.width * Math.max(0, Math.min(1, fill.value)))
        height: parent.height
        role: bar.waiting ? "outline" : "primary"
        radius: height / 2
    }
}
