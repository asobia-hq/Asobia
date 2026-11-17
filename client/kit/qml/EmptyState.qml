import QtQuick

// A destination that is not built yet (or a search with no results): one large Material shape
// with the section's icon, a headline and one sentence. Switching sections morphs the shape
// from the previous one on a spatial spring, so the change of place is felt, not just seen.
Item {
    id: es

    property string shape: "cookie12"
    property string icon: "cloud_sync"
    property string title: ""
    property string body: ""
    property string action: ""
    signal actionTriggered()

    property string _from: shape
    property string _to: shape

    onShapeChanged: {
        // Restart from wherever the current blend is (good enough: shapes are similar in size).
        _from = morph.value >= 0.5 ? _to : _from
        _to = shape
        morph.value = 0
        morph.velocity = 0
        morph.kick()
        swing.value = swing.value - 45
        swing.kick()
    }

    Spring {
        id: morph
        motion: "spatialDefault"
        epsilon: 0.002
        target: 1
    }
    Spring {
        id: swing
        motion: "spatialSlow"
        epsilon: 0.1
        target: 0
    }

    Column {
        anchors.centerIn: parent
        width: Math.min(520, es.width - 48)
        spacing: 24

        Item {
            anchors.horizontalCenter: parent.horizontalCenter
            width: 200
            height: 200
            MorphShape {
                anchors.fill: parent
                from: es._from
                to: es._to
                progress: Math.max(0, Math.min(1.1, morph.value))
                rotationDeg: swing.value
                color: Theme.primaryContainer
            }
            Icon {
                anchors.centerIn: parent
                name: es.icon
                size: Theme.iconDisplay
                weight: 500
                filled: true
                color: Theme.contentPrimaryContainer
            }
        }
        M3Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            role: "headlineMedium"
            weight: Theme.weightEmptyTitle
            widthAxis: 108
            text: es.title
            wrapMode: Text.WordWrap
        }
        M3Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            role: "bodyLarge"
            color: Theme.contentSurfaceVariant
            text: es.body
            wrapMode: Text.WordWrap
            lineHeightMode: Text.ProportionalHeight
            lineHeight: 1.2
        }
        TonalButton {
            anchors.horizontalCenter: parent.horizontalCenter
            visible: es.action !== ""
            label: es.action
            onClicked: es.actionTriggered()
        }
    }
}
