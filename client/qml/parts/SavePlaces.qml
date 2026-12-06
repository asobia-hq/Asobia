pragma ComponentBehavior: Bound
import QtQuick
import Asobia.Kit
import Asobia.App

// Where one game keeps its saves, and who said so (protocol 1.6, `saves.locations` through
// SaveCopies.qml): a section head, each place in words with its sources as chips, and the
// notes that go with them (Steam Cloud names places Asobia cannot read; the ludusavi list's
// credit). Shared by the Saves page and the game page's Saves tab.
Column {
    id: where

    // { rules: [{ rule, sources }], steam_partial }, null until known.
    property var places: null
    // Its section head a step down (under a heading of its own: the Saves page's detail).
    property bool quiet: false
    readonly property bool fromLudusavi: places !== null
                                         && places.rules.some(r => r.sources.indexOf("ludusavi") >= 0)

    spacing: Theme.space150

    SectionHeader {
        width: parent.width
        quiet: where.quiet
        icon: "folder_open"
        //% "Where the saves are"
        title: qsTrId("saves.where")
    }
    M3Text {
        width: Math.min(parent.width, Theme.readingWidth)
        visible: where.places !== null && where.places.rules.length === 0
        role: "bodyLarge"
        wrapMode: Text.WordWrap
        //% "I don't know where this game keeps its saves yet, so I cannot make copies of them."
        text: qsTrId("saves.where_unknown")
    }
    Repeater {
        model: where.places ? where.places.rules : []
        delegate: Column {
            id: place
            required property var modelData
            width: where.width
            spacing: Theme.space75
            M3Text {
                width: parent.width
                role: "bodyLarge"
                wrapMode: Text.WrapAnywhere
                text: Format.placeName(place.modelData.rule)
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
            Row {
                spacing: Theme.space100
                Repeater {
                    model: place.modelData.sources
                    delegate: InfoChip {
                        required property string modelData
                        icon: modelData === "user" ? "tune" : (modelData === "steam_cloud" ? "cloud_sync" : "extension")
                        label: Format.sourceName(modelData)
                        visible: label !== ""
                    }
                }
            }
        }
    }
    M3Text {
        width: Math.min(parent.width, Theme.readingWidth)
        visible: where.places !== null && where.places.steam_partial
        role: "bodyMedium"
        color: Theme.contentSurfaceVariant
        wrapMode: Text.WordWrap
        //% "Steam Cloud names a few more places I cannot read, so a copy may miss some files."
        text: qsTrId("saves.steam_partial")
    }
    M3Text {
        width: Math.min(parent.width, Theme.readingWidth)
        visible: where.fromLudusavi
        role: "bodySmall"
        color: Theme.contentSurfaceVariant
        wrapMode: Text.WordWrap
        //% "The ludusavi list is made from PCGamingWiki data (CC BY-NC-SA)."
        text: qsTrId("saves.ludusavi_credit")
    }
}
