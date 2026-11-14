import QtQuick
import qs.island

// A gamma slider laid out like SliderRow, showing the gamma itself instead
// of a percentage. The slider runs on a log scale, so each step changes the
// gamma by the same ratio from 0.5 to 5; a double click goes back to 1.
Rectangle {
    id: root

    property string icon: "contrast"
    property real gamma: 1
    property real minimum: 0.5
    property real maximum: 5
    signal moved(real gamma)

    readonly property real span: Math.log(maximum / minimum)

    function toValue(gamma) {
        return Math.log(gamma / minimum) / span;
    }

    function toGamma(value) {
        return Math.round(minimum * Math.exp(value * span) * 100) / 100;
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
            // Back to the screen's own gamma.
            onClicked: root.moved(1)
        }

        Slider {
            id: slider

            anchors.verticalCenter: parent.verticalCenter
            width: parent.width - button.width - label.width - Theme.spaceSmall * 2
            thickness: 6
            value: root.toValue(root.gamma)
            reset: root.toValue(1)
            onMoved: value => root.moved(root.toGamma(value))
            // A double click resets with only a release.
            onReleased: value => root.moved(root.toGamma(value))
        }

        RollingText {
            id: label

            anchors.verticalCenter: parent.verticalCenter
            width: Math.max(implicitWidth, widest.advanceWidth)
            text: root.toGamma(slider.shown).toFixed(2)
            color: Theme.muted
            pixelSize: Theme.textCaption
            weight: Theme.weightLabel

            TextMetrics {
                id: widest

                font: label.font
                text: "5.00"
            }
        }
    }
}
