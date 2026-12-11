import QtQuick
import qs.Commons
import qs.Ui

// A labelled slider. The value is sent on release; valueText follows the drag.
Column {
  id: setting
  property QtObject bar: null
  property string label: ""
  property string valueText: ""
  property real value: 0
  property real minimum: 0
  property real maximum: 1
  property real step: 0.05
  property bool integer: false
  readonly property real liveValue: slider.liveValue
  signal released(real value)
  width: parent ? parent.width : 0
  spacing: Style.space(2)

  InfoRow { label: setting.label; value: setting.valueText }
  PanelSlider {
    id: slider
    bar: setting.bar
    width: parent.width
    minimum: setting.minimum
    maximum: setting.maximum
    step: setting.step
    integer: setting.integer
    value: setting.value
    onReleased: function(v) { setting.released(v) }
  }
}
