import QtQuick
import qs.Commons
import qs.Commons as Commons
import qs.Ui

// The card that opens from the bar widget. Day to day it shows what roomlux sees, with
// the controls you reach for often; the gear opens the settings set up once
// (SettingsView.qml). State and commands live in BarWidget.qml, passed in as `w`.
Column {
  id: root

  property var w: null
  property QtObject bar: null
  property string view: "main"        // "main" or "settings"
  property alias settingsTab: settings.tab
  readonly property var info: w ? w.info : null
  readonly property bool running: info !== null
  readonly property bool editing: view === "settings" && settings.editing
  signal editingCancelled()

  spacing: Style.space(12)

  readonly property color fg: Commons.Color.popups.text

  function val(key, fallback) { return w ? w.val(key, fallback) : fallback }
  function set(key, value) { if (w) w.set(key, value) }
  function pct(v) { return strings.t("pct").arg(Commons.I18n.formatNumber(Math.round(v), 0)) }
  function fmtLux(v) {
    if (v === null || v === undefined || isNaN(v)) return "–"
    return strings.t("lux").arg(Commons.I18n.formatNumber(v, v < 10 ? 1 : 0))
  }
  function sentence(text) {
    text = String(text || "")
    return text.length ? text.charAt(0).toUpperCase() + text.slice(1) : text
  }

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  // ---- header: title, and the way into or out of the settings ----
  Item {
    width: parent.width
    implicitHeight: Math.max(titleRow.implicitHeight, gearButton.implicitHeight)

    Row {
      id: titleRow
      anchors.left: parent.left
      anchors.verticalCenter: parent.verticalCenter
      spacing: Style.space(8)

      Button {
        visible: root.view === "settings"
        anchors.verticalCenter: parent.verticalCenter
        iconText: Commons.I18n.rightToLeft ? "󰅂" : "󰅁"
        foreground: root.fg
        tooltipText: strings.t("back")
        onClicked: root.view = "main"
      }
      CardText {
        visible: root.view === "main"
        anchors.verticalCenter: parent.verticalCenter
        text: "󱠂"
        font.pixelSize: Style.font.display
        opacity: root.w && root.w.lightOn && root.w.here ? 1 : 0.5
      }
      CardText {
        anchors.verticalCenter: parent.verticalCenter
        text: root.view === "settings" ? strings.t("settings") : strings.t("title")
        font.pixelSize: Style.font.subtitle
        font.bold: true
        wrapMode: Text.NoWrap
      }
    }

    Button {
      id: gearButton
      visible: root.view === "main" && root.running
      anchors.right: parent.right
      anchors.verticalCenter: parent.verticalCenter
      iconText: "󰒓"
      foreground: root.fg
      tooltipText: strings.t("settings")
      onClicked: root.view = "settings"
    }
  }

  CardText {
    visible: !root.running
    width: parent.width
    text: strings.t("notRunning")
  }

  // ---- day to day ----
  Column {
    visible: root.running && root.view === "main"
    width: parent.width
    spacing: Style.space(12)

    Toggle {
      width: parent.width
      label: strings.t("toggle.label")
      description: !root.running ? ""
        : !root.w.lightOn ? strings.t("toggle.desc.off")
        : !root.w.here ? strings.t("toggle.desc.away")
        : !root.info.lux_ok ? strings.t("toggle.desc.noLight")
        : root.w.applying ? strings.t("toggle.desc.active").arg(root.w.dimming)
        : strings.t("toggle.desc.idle")
      checked: root.w ? root.w.lightOn : false
      foreground: root.fg
      onClicked: root.set("enabled", !root.w.lightOn)
    }

    Column {
      width: parent.width
      spacing: Style.space(4)

      InfoRow {
        label: strings.t("row.light")
        value: !root.running ? "" : root.info.lux_ok ? root.fmtLux(root.info.lux) : (root.sentence(root.info.lux_error) || strings.t("row.noLight"))
        valueColor: root.running && !root.info.lux_ok && root.info.lux_error !== "" ? Commons.Color.urgent : root.fg
      }
      // Where today's light sits between dark and bright
      Meter {
        visible: root.running && root.info.lux_ok
        width: parent.width
        logScale: true
        from: 0.5
        to: 20000
        value: root.running && root.info.lux_ok ? root.info.lux : NaN
        bandFrom: root.running ? root.info.dark_lux : NaN
        bandTo: root.running ? root.info.bright_lux : NaN
        ticks: root.running ? [root.info.dark_lux, root.info.bright_lux] : []
      }
      InfoRow {
        visible: root.running && root.info.room_only
        label: strings.t("row.room")
        value: !root.running ? ""
          : root.info.room_ap === "" ? strings.t("room.notSet")
          : root.info.signal === null ? strings.t("room.noSignal")
          : strings.t(root.info.in_room ? "row.room.in" : "row.room.out").arg(Math.round(root.info.signal))
        valueColor: root.running && root.info.in_room ? Commons.Color.accent : root.fg
      }
      InfoRow {
        label: strings.t("row.limit")
        value: !root.running || root.info.ceiling === null ? strings.t("none")
          : root.info.override ? strings.t("override").arg(Math.round(root.info.ceiling))
          : root.pct(root.info.ceiling)
      }
      InfoRow {
        label: strings.t("row.level")
        value: root.running ? root.pct(root.info.your_level) : ""
      }
    }

    SettingSlider {
      id: strengthSlider
      bar: root.bar
      label: strings.t("strength")
      valueText: root.pct(strengthSlider.liveValue * 100)
      minimum: 0
      maximum: 2
      step: 0.05
      value: root.val("strength", 1)
      onReleased: function(v) { root.set("strength", Math.round(v * 100) / 100) }
    }
    SettingSlider {
      id: darkestSlider
      bar: root.bar
      label: strings.t("darkest")
      valueText: root.pct(darkestSlider.liveValue)
      minimum: 1
      maximum: 60
      step: 1
      integer: true
      value: root.val("min_brightness", 10)
      onReleased: function(v) { root.set("min_brightness", Math.round(v)) }
    }
  }

  // ---- set up once ----
  SettingsView {
    id: settings
    visible: root.running && root.view === "settings"
    width: parent.width
    w: root.w
    bar: root.bar
    onEditingCancelled: root.editingCancelled()
  }
}
