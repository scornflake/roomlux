import QtQuick
import qs.Commons
import qs.Commons as Commons

// Text in the roomlux card. Always plain text: network and sensor names come from outside.
Text {
  textFormat: Text.PlainText
  color: Commons.Color.popups.text
  font.family: Style.font.family
  font.pixelSize: Style.font.body
  wrapMode: Text.WordWrap
}
