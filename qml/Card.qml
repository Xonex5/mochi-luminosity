import QtQuick
import qs.island

// The control center's card: a switch to pick a screen, then that screen's
// luminosity and gamma, set apart from the other screens. A card is at most
// two rows tall, so one screen shows at a time. Without night light to
// apply the levels, it steps aside.
Item {
    id: root

    property var payload: null
    readonly property var screens: payload?.screens ?? []
    readonly property bool hidden: !(payload?.available ?? false) || screens.length === 0

    // The screen picked, or the first one.
    property string picked: ""
    readonly property var screen: screens.find(screen => screen.name === picked) ?? screens[0] ?? null
    readonly property string name: screen?.name ?? ""
    // Why the screen can't change: Hyprland refused it, or night light's problem.
    readonly property string note: screen?.refused ? "The compositor refuses this screen's gamma: restart Hyprland" : (payload?.problem ?? "")

    implicitHeight: column.implicitHeight

    Column {
        id: column

        anchors.left: parent.left
        anchors.right: parent.right
        spacing: 6

        Segmented {
            visible: root.screens.length > 1
            width: column.width
            height: 30
            options: root.screens.map(screen => ({
                        "value": screen.name,
                        "label": screen.name
                    }))
            current: root.name
            onPicked: value => root.picked = value
        }

        Text {
            visible: root.note !== ""
            width: column.width
            text: root.note
            elide: Text.ElideRight
            color: Theme.muted
            font.pixelSize: Theme.textCaption
            font.family: Theme.fontFamily
        }

        SliderRow {
            width: column.width
            icon: "light_mode"
            value: (root.screen?.luminosity ?? 100) / 100
            reset: 1
            onMoved: value => Daemon.command("gamma", "luminosity", [`${Math.round(value * 100)}`, root.name])
            // A double click resets with only a release.
            onReleased: value => Daemon.command("gamma", "luminosity", [`${Math.round(value * 100)}`, root.name])
            // Back to its own luminosity.
            onIconClicked: Daemon.command("gamma", "luminosity", ["100", root.name])
        }

        GammaRow {
            width: column.width
            gamma: root.screen?.gamma ?? 1
            minimum: root.payload?.gamma_min ?? 0.5
            maximum: root.payload?.gamma_max ?? 5
            onMoved: gamma => Daemon.command("gamma", "gamma", [`${gamma}`, root.name])
        }
    }
}
