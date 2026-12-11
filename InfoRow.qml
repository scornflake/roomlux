import QtQuick
import qs.Commons
import qs.Commons as Commons

// A label on the left and its value on the right.
Item {
  id: row
  property string label: ""
  property string value: ""
  property color valueColor: Commons.Color.popups.text
  width: parent ? parent.width : 0
  implicitHeight: Math.max(rowLabel.implicitHeight, rowValue.implicitHeight)

  CardText {
    id: rowLabel
    text: row.label
    opacity: 0.7
    wrapMode: Text.NoWrap
    anchors.left: parent.left
  }
  CardText {
    id: rowValue
    text: row.value
    color: row.valueColor
    wrapMode: Text.NoWrap
    elide: Text.ElideRight
    horizontalAlignment: Text.AlignRight
    width: Math.min(implicitWidth, row.width - rowLabel.implicitWidth - Style.space(12))
    anchors.right: parent.right
  }
}
