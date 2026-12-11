import QtQuick
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui

// Bar widget for roomlux (~/development/roomlux). The service writes its state to
// $XDG_RUNTIME_DIR/roomlux.json; this widget shows it and changes settings through
// the roomlux command, which the service picks up within a second.
BarWidget {
  id: root
  moduleName: "scornflake.roomlux"
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  readonly property string binary: Quickshell.env("HOME") + "/.local/bin/roomlux"
  property var info: null
  property bool popupOpen: false
  function close() { popupOpen = false }

  // What the user just chose, shown until the service reports it back. Without this
  // a slider snaps back to the old value on release and jumps again a moment later.
  property real pendingStrength: NaN
  property real pendingFade: NaN
  property int pendingEnabled: -1          // -1 none, 0 off, 1 on
  property string pendingLocation: ""
  readonly property bool hasPending: !isNaN(pendingStrength) || !isNaN(pendingFade)
    || pendingEnabled >= 0 || pendingLocation !== ""
  function clearPending() {
    pendingStrength = NaN; pendingFade = NaN; pendingEnabled = -1; pendingLocation = ""
  }

  readonly property bool running: info !== null
  readonly property bool lightOn: running && (pendingEnabled >= 0 ? pendingEnabled === 1 : info.enabled)
  readonly property real strengthValue: !isNaN(pendingStrength) ? pendingStrength : (running ? info.strength : 1)
  readonly property real fadeValue: !isNaN(pendingFade) ? pendingFade : (running ? info.fade_seconds : 5)
  readonly property string locationValue: pendingLocation !== "" ? pendingLocation : (running ? info.location : "auto")
  readonly property bool inRoom: running && info.in_office
  readonly property int dimming: running ? info.dimming : 0
  readonly property bool applying: lightOn && inRoom && dimming > 0
  readonly property string luxText: running && info.lux !== null
    ? strings.t("lux.value").arg(Commons.I18n.formatNumber(Math.round(info.lux), 0)) : ""

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  // ---- status from the service ----
  function num(v, fallback) { var n = Number(v); return isFinite(n) ? n : fallback }
  function parse(text) {
    var d
    try { d = JSON.parse(String(text || "")) } catch (e) { return }   // mid-write: keep the last state
    if (!d || typeof d !== "object") return
    var loc = ["auto", "office", "away"].indexOf(d.location) >= 0 ? d.location : "auto"
    root.info = {
      enabled: d.enabled === true,
      in_office: d.in_office === true,
      location: loc,
      ha_ok: d.ha_ok === true,
      lux: d.lux === null || d.lux === undefined ? null : num(d.lux, null),
      ceiling: d.ceiling === null || d.ceiling === undefined ? null : Math.round(num(d.ceiling, 0)),
      your_level: Math.round(num(d.your_level, 0)),
      brightness: Math.round(num(d.brightness, 0)),
      dimming: Math.max(0, Math.round(num(d.dimming, 0))),
      strength: Math.max(0, Math.min(2, num(d.strength, 1))),
      fade_seconds: Math.max(0, Math.min(30, num(d.fade_seconds, 5))),
      override: d.override === true,
      idle: d.idle === true
    }
    var i = root.info
    if (!isNaN(root.pendingStrength) && Math.abs(i.strength - root.pendingStrength) < 0.006) root.pendingStrength = NaN
    if (!isNaN(root.pendingFade) && Math.abs(i.fade_seconds - root.pendingFade) < 0.06) root.pendingFade = NaN
    if (root.pendingEnabled >= 0 && i.enabled === (root.pendingEnabled === 1)) root.pendingEnabled = -1
    if (root.pendingLocation !== "" && i.location === root.pendingLocation) root.pendingLocation = ""
  }

  FileView {
    id: statusFile
    path: Quickshell.env("XDG_RUNTIME_DIR") + "/roomlux.json"
    watchChanges: true
    printErrors: false
    onFileChanged: reload()
    onLoaded: root.parse(text())
    onLoadFailed: root.info = null
  }

  // Only while the service is down: notice when it comes back and recreates the file.
  Timer {
    interval: 10000
    repeat: true
    running: !root.running
    onTriggered: statusFile.reload()
  }

  // If the service never confirms (it's down), stop showing the unconfirmed choice.
  Timer {
    id: pendingTimer
    interval: 3000
    onTriggered: root.clearPending()
  }

  function setting(key, value) {
    // Keys are fixed here and values are numbers or one of a fixed list, so nothing untrusted reaches the shell.
    pendingTimer.restart()
    root.bar.run(root.binary + " set " + key + " " + value)
  }
  function setStrength(v) {
    v = Math.round(Math.max(0, Math.min(2, Number(v))) * 100) / 100
    root.pendingStrength = v
    root.setting("strength", v.toFixed(2))
  }
  function setFade(v) {
    v = Math.round(Math.max(0, Math.min(10, Number(v))) * 10) / 10
    root.pendingFade = v
    root.setting("fade_seconds", v.toFixed(1))
  }
  function setEnabled(on) {
    if (!root.running) return
    root.pendingEnabled = on ? 1 : 0
    root.setting("enabled", on ? "true" : "false")
  }
  function setLocation(v) {
    if (["auto", "office", "away"].indexOf(v) < 0) return
    root.pendingLocation = v
    root.setting("location", v)
  }

  // ---- bar ----
  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: root.applying ? "󰃡 " + strings.t("pct").arg("−" + root.dimming) : "󰃡"
    dimmed: !root.lightOn || !root.inRoom
    tooltipText: !root.running ? strings.t("tooltip.notRunning")
      : !root.lightOn ? strings.t("tooltip.off")
      : !root.inRoom ? strings.t("tooltip.away")
      : root.applying ? strings.t("tooltip.active").arg(Commons.I18n.formatNumber(Math.round(root.info.lux || 0), 0)).arg(root.dimming)
      : strings.t("tooltip.inRoom").arg(Commons.I18n.formatNumber(Math.round(root.info.lux || 0), 0))
    onPressed: function(mouseButton) {
      if (mouseButton === Qt.RightButton) {
        root.setEnabled(!root.lightOn)
      } else {
        root.popupOpen = !root.popupOpen
      }
    }
  }

  // ---- popup ----
  component Line: Text {
    textFormat: Text.PlainText
    color: Commons.Color.popups.text
    font.family: Style.font.family
    font.pixelSize: Style.font.body
  }

  component InfoRow: Item {
    property string label: ""
    property string value: ""
    width: parent ? parent.width : 0
    implicitHeight: valueText.implicitHeight
    Line { text: parent.label; opacity: 0.7; anchors.left: parent.left }
    Line { id: valueText; text: parent.value; anchors.right: parent.right }
  }

  PopupCard {
    id: popup
    anchorItem: root
    bar: root.bar
    owner: root
    open: root.popupOpen
    contentWidth: popup.fittedContentWidth(Style.space(300))
    contentHeight: popup.fittedContentHeight(column.implicitHeight)

    Column {
      id: column
      width: parent.width
      spacing: Style.space(10)

      Line {
        text: strings.t("title")
        font.pixelSize: Style.font.subtitle
        font.bold: true
      }

      Line {
        visible: !root.running
        width: parent.width
        wrapMode: Text.WordWrap
        text: strings.t("notRunning")
      }

      Toggle {
        visible: root.running
        width: parent.width
        label: strings.t("toggle.label")
        description: !root.lightOn ? strings.t("toggle.desc.off")
          : !root.inRoom ? strings.t("toggle.desc.away")
          : root.applying ? strings.t("toggle.desc.active").arg(root.dimming)
          : strings.t("toggle.desc.idle")
        checked: root.lightOn
        foreground: Commons.Color.popups.text
        onClicked: root.setEnabled(!root.lightOn)
      }

      Column {
        visible: root.running
        width: parent.width
        spacing: Style.space(4)

        InfoRow {
          label: strings.t("row.location")
          value: !root.running ? "" : root.info.location === "auto"
            ? strings.t(root.inRoom ? "loc.in" : "loc.out")
            : strings.t("loc.forced").arg(strings.t(root.inRoom ? "loc.in" : "loc.out"))
        }
        InfoRow {
          label: strings.t("row.lux")
          value: !root.running ? "" : root.info.lux !== null ? root.luxText : strings.t("lux.unavailable")
        }
        InfoRow {
          label: strings.t("row.ceiling")
          value: root.running && root.info.ceiling !== null ? strings.t("pct").arg(root.info.ceiling) : strings.t("none")
        }
        InfoRow {
          label: strings.t("row.level")
          value: root.running ? strings.t("pct").arg(root.info.your_level) : ""
        }
        InfoRow {
          label: strings.t("row.dimming")
          value: !root.running ? "" : root.info.override ? strings.t("override").arg(0)
            : root.dimming > 0 ? strings.t("pct").arg("−" + root.dimming) : strings.t("none")
        }
        InfoRow {
          label: strings.t("row.now")
          value: root.running ? strings.t("pct").arg(root.info.brightness) : ""
        }
      }

      // Strength: 0 = no dimming, 100% = the curve, 200% = twice as much
      Column {
        visible: root.running
        width: parent.width
        spacing: Style.space(2)
        InfoRow {
          label: strings.t("strength")
          value: strings.t("pct").arg(Math.round(strengthSlider.liveValue * 100))
        }
        PanelSlider {
          id: strengthSlider
          bar: root.bar
          width: parent.width
          minimum: 0
          maximum: 2
          step: 0.05
          value: root.strengthValue
          onReleased: function(v) { root.setStrength(v) }
        }
      }

      Column {
        visible: root.running
        width: parent.width
        spacing: Style.space(2)
        InfoRow {
          label: strings.t("fade")
          value: strings.t("fade.value").arg(Commons.I18n.formatNumber(fadeSlider.liveValue, 1))
        }
        PanelSlider {
          id: fadeSlider
          bar: root.bar
          width: parent.width
          minimum: 0
          maximum: 10
          step: 0.5
          value: root.fadeValue
          onReleased: function(v) { root.setFade(v) }
        }
      }

      Column {
        visible: root.running
        width: parent.width
        spacing: Style.space(4)
        Line { text: strings.t("where"); opacity: 0.7 }
        ButtonGroup {
          width: parent.width
          options: [
            { value: "auto", label: strings.t("where.auto") },
            { value: "office", label: strings.t("where.office") },
            { value: "away", label: strings.t("where.away") }
          ]
          value: root.locationValue
          foreground: Commons.Color.popups.text
          focusable: false
          onChanged: function(v) { root.setLocation(v) }
        }
      }
    }
  }
}
