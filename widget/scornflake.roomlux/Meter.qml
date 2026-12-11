import QtQuick
import qs.Commons
import qs.Commons as Commons

// Where a reading sits on a scale: a track, a shaded band, optional tick marks, and a
// marker that turns the accent colour inside the band.
Item {
  id: meter

  property real from: 0
  property real to: 100
  property bool logScale: false
  property real value: NaN
  property real bandFrom: NaN
  property real bandTo: NaN
  property var ticks: []
  property color foreground: Commons.Color.popups.text
  property color accent: Commons.Color.accent

  readonly property bool hasValue: !isNaN(value)
  readonly property bool inBand: hasValue && !isNaN(bandFrom) && value >= bandFrom && (isNaN(bandTo) || value <= bandTo)

  implicitHeight: Style.space(16)
  // A scale reads left to right in every language
  LayoutMirroring.enabled: false
  LayoutMirroring.childrenInherit: true

  function fraction(v) {
    var t
    if (logScale) {
      var lo = Math.log(Math.max(from, 0.001)), hi = Math.log(Math.max(to, from * 1.01, 0.002))
      t = (Math.log(Math.max(v, 0.001)) - lo) / (hi - lo)
    } else {
      t = (v - from) / Math.max(0.0001, to - from)
    }
    return Math.max(0, Math.min(1, t))
  }

  Rectangle {
    id: track
    anchors.verticalCenter: parent.verticalCenter
    width: parent.width
    height: Style.space(6)
    radius: height / 2
    color: Qt.rgba(meter.foreground.r, meter.foreground.g, meter.foreground.b, 0.15)
  }

  Rectangle {
    visible: !isNaN(meter.bandFrom)
    anchors.verticalCenter: parent.verticalCenter
    x: meter.fraction(meter.bandFrom) * meter.width
    width: Math.max(0, (meter.fraction(isNaN(meter.bandTo) ? meter.to : meter.bandTo) - meter.fraction(meter.bandFrom)) * meter.width)
    height: track.height
    radius: track.radius
    color: Qt.rgba(meter.accent.r, meter.accent.g, meter.accent.b, 0.4)
  }

  Repeater {
    model: meter.ticks
    Rectangle {
      required property var modelData
      anchors.verticalCenter: parent.verticalCenter
      x: meter.fraction(Number(modelData)) * meter.width - width / 2
      width: Math.max(1, Style.space(2))
      height: Style.space(12)
      color: Qt.rgba(meter.foreground.r, meter.foreground.g, meter.foreground.b, 0.55)
    }
  }

  Rectangle {
    visible: meter.hasValue
    anchors.verticalCenter: parent.verticalCenter
    width: Style.space(12)
    height: width
    radius: width / 2
    x: meter.fraction(meter.hasValue ? meter.value : meter.from) * meter.width - width / 2
    color: meter.inBand ? meter.accent : meter.foreground
    border.width: Math.max(1, Style.space(2))
    border.color: Commons.Color.popups.background
    Behavior on x { NumberAnimation { duration: Style.duration(250); easing.type: Easing.OutCubic } }
  }
}
