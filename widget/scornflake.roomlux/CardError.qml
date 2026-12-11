import QtQuick
import qs.Commons
import qs.Commons as Commons

CardText {
  font.pixelSize: Style.font.caption
  color: Commons.Color.urgent
  visible: text !== ""
}
