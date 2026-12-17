import QtQuick
import qs.island

// A luminosity slider laid out like SliderRow. Its ends are `minimum` and
// 100%, the range the backend allows, so no part of the track snaps back.
// A double click, or a click on the icon, goes back to 100%.
Rectangle {
    id: root

    property string icon: "light_mode"
    property int luminosity: 100
    property int minimum: 20
    signal moved(int luminosity)

    readonly property real span: Math.max(1, 100 - minimum)

    function toValue(luminosity) {
        return (luminosity - minimum) / span;
    }

    function toLuminosity(value) {
        return Math.round(minimum + value * span);
    }

    implicitWidth: 280
    implicitHeight: Theme.rowHeight
    radius: Theme.radiusField
    color: Theme.surface

    Row {
        anchors.fill: parent
        anchors.leftMargin: Theme.spaceSmall
        anchors.rightMargin: Theme.spaceSmall
        spacing: Theme.spaceSmall

        IconButton {
            id: button

            anchors.verticalCenter: parent.verticalCenter
            icon: root.icon
            // Back to the screen's own luminosity.
            onClicked: root.moved(100)
        }

        Slider {
            id: slider

            anchors.verticalCenter: parent.verticalCenter
            width: parent.width - button.width - label.width - Theme.spaceSmall * 2
            thickness: 6
            value: root.toValue(root.luminosity)
            reset: 1
            onMoved: value => root.moved(root.toLuminosity(value))
            // A double click resets with only a release.
            onReleased: value => root.moved(root.toLuminosity(value))
        }

        RollingText {
            id: label

            anchors.verticalCenter: parent.verticalCenter
            width: Math.max(implicitWidth, widest.advanceWidth)
            text: `${root.toLuminosity(slider.shown)}%`
            color: Theme.muted
            pixelSize: Theme.textCaption
            weight: Theme.weightLabel

            TextMetrics {
                id: widest

                font: label.font
                text: "100%"
            }
        }
    }
}
