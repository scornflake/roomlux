import QtQuick
import qs.Commons
import qs.Ui

// The card that opens from the bar widget. Its contents are Card.qml; state and commands
// live in BarWidget.qml (hostWidget).
Panel {
  id: root
  moduleName: "scornflake.roomlux"
  manageIpc: false

  property var anchorItem: null
  property var hostWidget: null
  readonly property var barIdentity: hostWidget || root

  function switchPanel(direction) {
    if (root.bar && typeof root.bar.switchPanelFrom === "function")
      return root.bar.switchPanelFrom(root.barIdentity, direction)
    return false
  }

  KeyboardPanel {
    id: panel
    anchorItem: root.anchorItem
    owner: root.barIdentity
    bar: root.bar
    open: root.opened
    centerOnBar: false
    focusTarget: panel.loadedContent
    contentWidth: panel.fittedContentWidth(Style.space(400))
    contentHeight: panel.fittedContentHeight(panel.loadedContentHeight)

    content: PanelKeyCatcher {
      id: keys
      implicitHeight: card.implicitHeight
      anchors.fill: parent
      blocked: card.editing
      // Escape steps back out of the settings first
      onCloseRequested: {
        if (card.view === "settings") card.view = "main"
        else root.close()
      }
      onTabRequested: function(direction) { root.switchPanel(direction) }

      Flickable {
        id: scroll
        anchors.fill: parent
        contentWidth: width
        contentHeight: card.implicitHeight
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        interactive: contentHeight > height

        Card {
          id: card
          width: scroll.width
          w: root.hostWidget
          bar: root.bar
          onEditingCancelled: keys.forceActiveFocus()
          // Reopen on the day-to-day view
          Connections {
            target: root
            function onOpenedChanged() { if (!root.opened) card.view = "main" }
          }
        }
      }
    }
  }
}
