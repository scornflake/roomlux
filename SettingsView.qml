import QtQuick
import qs.Commons
import qs.Commons as Commons
import qs.Ui

// roomlux's settings, behind the card's gear button: the things set up once. Four tabs
// (sensor, room, levels, idle), each with its finer timings at the end.
Column {
  id: root

  property var w: null
  property QtObject bar: null
  property string tab: "sensor"
  readonly property var info: w ? w.info : null
  readonly property bool running: info !== null
  // While a text field has the keyboard, the card's own keys (Escape, Tab) stay out of it
  readonly property bool editing: addressField.activeFocus || tokenField.activeFocus
  signal editingCancelled()

  spacing: Style.space(12)

  readonly property color fg: Commons.Color.popups.text
  readonly property color errorColor: Commons.Color.urgent

  function val(key, fallback) { return w ? w.val(key, fallback) : fallback }
  function set(key, value) { if (w) w.set(key, value) }
  function pct(v) { return strings.t("pct").arg(Commons.I18n.formatNumber(Math.round(v), 0)) }
  function fmtLux(v) {
    if (v === null || v === undefined || isNaN(v)) return "–"
    return strings.t("lux").arg(Commons.I18n.formatNumber(v, v < 10 ? 1 : 0))
  }
  function secs(v, decimals) { return strings.t("dur.s").arg(Commons.I18n.formatNumber(v, decimals || 0)) }
  function duration(v) {
    v = Math.round(v)
    if (v < 60) return secs(v)
    var m = Math.floor(v / 60), s = v % 60
    return s === 0 ? strings.t("dur.min").arg(m) : strings.t("dur.minS").arg(m).arg(s)
  }
  // The service's messages are written for the command line; start them with a capital here
  function sentence(text) {
    text = String(text || "")
    return text.length ? text.charAt(0).toUpperCase() + text.slice(1) : text
  }
  function feedback(tag) { return w && w.feedbackFor === tag ? sentence(w.feedback) : "" }

  function lookForSensors() {
    if (!visible || tab !== "sensor" || !running) return
    if (val("source", "") === "homeassistant") {
      if (w.haSensors.length === 0) w.findSensors()
    } else {
      w.findAls()
    }
  }
  onTabChanged: lookForSensors()
  onVisibleChanged: lookForSensors()
  onRunningChanged: lookForSensors()

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  ButtonGroup {
    width: parent.width
    focusable: false
    foreground: root.fg
    options: [
      { value: "sensor", label: strings.t("tab.sensor") },
      { value: "room", label: strings.t("tab.room") },
      { value: "levels", label: strings.t("tab.levels") },
      { value: "idle", label: strings.t("tab.idle") }
    ]
    value: root.tab
    onChanged: function(v) { root.tab = v }
  }

  // ---- sensor ----
  Column {
    visible: root.tab === "sensor"
    width: parent.width
    spacing: Style.space(10)

    CardCaption { text: strings.t("sensor.source") }
    ButtonGroup {
      width: parent.width
      focusable: false
      foreground: root.fg
      options: [
        { value: "sensor", label: strings.t("sensor.builtin") },
        { value: "homeassistant", label: strings.t("sensor.ha") }
      ]
      value: root.val("source", "sensor")
      onChanged: function(v) {
        root.set("source", v)
        if (v === "homeassistant") root.w.findSensors()
        else root.w.findAls()
      }
    }

    // The laptop's own sensor
    Column {
      visible: root.val("source", "sensor") === "sensor"
      width: parent.width
      spacing: Style.space(10)

      CardText {
        width: parent.width
        color: root.running && !root.info.lux_ok && root.info.lux_error !== "" ? root.errorColor : root.fg
        text: !root.running || root.info.source !== "sensor" ? ""
          : root.info.lux_ok ? strings.t("sensor.builtinOk").arg(root.info.lux_from).arg(root.fmtLux(root.info.lux))
          : root.info.lux_error !== "" ? strings.t("sensor.builtinMissing").arg(root.sentence(root.info.lux_error))
          : strings.t("row.noLight")
      }

      // Only worth asking when there's a choice
      Column {
        visible: root.w && root.w.alsSensors.length > 1
        width: parent.width
        spacing: Style.space(4)
        CardCaption { text: strings.t("sensor.which") }
        Dropdown {
          id: alsPicker
          width: parent.width
          showLabel: false
          foreground: root.fg
          value: root.val("sensor_name", "")
          function follow() { value = Qt.binding(function() { return root.val("sensor_name", "") }) }
          options: {
            var list = [{ value: "", label: strings.t("sensor.auto") }]
            if (root.w) root.w.alsSensors.forEach(function(s) {
              list.push({ value: s.name, label: s.lux === null ? s.name : strings.t("sensor.option").arg(s.name).arg(root.fmtLux(s.lux)) })
            })
            return list
          }
          onChanged: function(v) {
            root.set("sensor_name", v === "" ? "auto" : v)
            follow()
          }
        }
      }
    }

    // Home Assistant
    Column {
      visible: root.val("source", "sensor") === "homeassistant"
      width: parent.width
      spacing: Style.space(10)

      Column {
        width: parent.width
        spacing: Style.space(4)
        CardCaption { text: strings.t("sensor.address") }
        TextField {
          id: addressField
          width: parent.width
          placeholderText: "https://homeassistant.local:8123"
          foreground: root.fg
          inputMethodHints: Qt.ImhUrlCharactersOnly | Qt.ImhNoAutoUppercase
          readonly property string saved: root.running ? root.info.ha_url : ""
          Component.onCompleted: text = saved
          onSavedChanged: if (!activeFocus) text = saved
          Keys.onEscapePressed: { text = saved; root.editingCancelled() }
          onEditingFinished: {
            var v = text.trim()
            if (v !== "" && v !== root.val("ha_url", "")) root.w.runChecked("address", ["set", "ha_url", v])
          }
        }
        CardError { width: parent.width; text: root.feedback("address") }
      }

      // Only offered for a plain http address: https needs no say-so
      Toggle {
        width: parent.width
        visible: root.running && (String(root.info.ha_url).indexOf("http://") === 0 || root.val("allow_http", false) === true)
        label: strings.t("sensor.allowHttp")
        description: strings.t("sensor.allowHttp.desc")
        checked: root.val("allow_http", false) === true
        foreground: root.fg
        onClicked: root.set("allow_http", !(root.val("allow_http", false) === true))
      }

      Column {
        width: parent.width
        spacing: Style.space(4)
        CardCaption { text: strings.t("sensor.token") }
        Item {
          width: parent.width
          implicitHeight: tokenField.implicitHeight
          TextField {
            id: tokenField
            anchors.left: parent.left
            anchors.right: saveButton.left
            anchors.rightMargin: Style.space(8)
            password: true
            foreground: root.fg
            placeholderText: root.running && root.info.token_set ? strings.t("sensor.tokenSaved") : strings.t("sensor.tokenMissing")
            inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
            Keys.onEscapePressed: { text = ""; root.editingCancelled() }
            onAccepted: { root.w.saveToken(text); text = "" }
          }
          Button {
            id: saveButton
            anchors.right: parent.right
            anchors.verticalCenter: tokenField.verticalCenter
            text: strings.t("sensor.save")
            bordered: true
            foreground: root.fg
            enabled: tokenField.text.trim() !== "" && root.w && root.w.busy === ""
            onClicked: { root.w.saveToken(tokenField.text); tokenField.text = "" }
          }
        }
        CardError { width: parent.width; text: root.feedback("token") }
        CardCaption {
          width: parent.width
          visible: root.running && !root.info.token_set
          text: strings.t("sensor.tokenHint")
        }
      }

      Column {
        width: parent.width
        spacing: Style.space(4)
        CardCaption { text: strings.t("sensor.entity") }
        Item {
          width: parent.width
          implicitHeight: entityPicker.implicitHeight
          Dropdown {
            id: entityPicker
            anchors.left: parent.left
            anchors.right: findButton.left
            anchors.rightMargin: Style.space(8)
            showLabel: false
            foreground: root.fg
            value: root.val("lux_entity", "")
            // The kit assigns value on a pick, which would cut it off from the service's state
            function follow() { value = Qt.binding(function() { return root.val("lux_entity", "") }) }
            options: {
              var list = root.w ? root.w.haSensors.map(function(s) {
                return { value: s.entity_id, label: s.lux === null ? s.name : strings.t("sensor.option").arg(s.name).arg(root.fmtLux(s.lux)) }
              }) : []
              var current = root.val("lux_entity", "")
              if (current !== "" && !list.some(function(o) { return o.value === current }))
                list.unshift({ value: current, label: current })
              if (current === "") list.unshift({ value: "", label: strings.t("sensor.choose") })
              return list
            }
            onChanged: function(v) {
              if (v !== "") root.set("lux_entity", v)
              follow()
            }
          }
          Button {
            id: findButton
            anchors.right: parent.right
            anchors.verticalCenter: entityPicker.verticalCenter
            text: root.w && root.w.findingSensors ? strings.t("sensor.finding") : strings.t("sensor.find")
            bordered: true
            foreground: root.fg
            enabled: root.w && !root.w.findingSensors
            onClicked: root.w.findSensors()
          }
        }
        CardError { width: parent.width; text: root.w ? root.sentence(root.w.haSensorsError) : "" }
      }

      CardText {
        width: parent.width
        visible: root.running && root.info.source === "homeassistant"
        color: root.running && root.info.lux_ok ? root.fg : root.errorColor
        text: !root.running ? ""
          : root.info.lux_ok ? strings.t("sensor.connected").arg(root.fmtLux(root.info.lux))
          : (root.sentence(root.info.lux_error) || strings.t("row.noLight"))
      }
    }

    PanelSectionHeader { text: strings.t("sensor.timing"); foreground: root.fg }
    SettingSlider {
      id: pollSlider
      bar: root.bar
      label: strings.t("sensor.poll")
      valueText: root.secs(pollSlider.liveValue)
      minimum: 1
      maximum: 60
      step: 1
      integer: true
      value: root.val("poll_seconds", 5)
      onReleased: function(v) { root.set("poll_seconds", Math.round(v)) }
    }
    SettingSlider {
      id: idlePollSlider
      bar: root.bar
      label: strings.t("sensor.idlePoll")
      valueText: root.duration(idlePollSlider.liveValue)
      minimum: 10
      maximum: 600
      step: 10
      integer: true
      value: root.val("idle_poll_seconds", 60)
      onReleased: function(v) { root.set("idle_poll_seconds", Math.round(v)) }
    }
  }

  // ---- room ----
  Column {
    visible: root.tab === "room"
    width: parent.width
    spacing: Style.space(10)

    Toggle {
      width: parent.width
      label: strings.t("room.toggle")
      description: root.val("room_only", false) ? strings.t("room.desc.on") : strings.t("room.desc.off")
      checked: root.val("room_only", false) === true
      foreground: root.fg
      onClicked: root.set("room_only", !(root.val("room_only", false) === true))
    }

    Column {
      visible: root.val("room_only", false) === true
      width: parent.width
      spacing: Style.space(10)

      Column {
        width: parent.width
        spacing: Style.space(4)
        CardCaption { text: strings.t("room.ap") }
        Dropdown {
          id: apPicker
          width: parent.width
          showLabel: false
          foreground: root.fg
          value: root.val("room_ap", "")
          function follow() { value = Qt.binding(function() { return root.val("room_ap", "") }) }
          // One entry per radio. The chosen radio's entry carries the saved address, so
          // the choice holds steady while the strongest network on it changes.
          options: {
            if (!root.running) return []
            var saved = root.info.room_ap, group = root.info.room_group
            var list = root.info.aps.map(function(a) {
              var o = strings.t("room.option").arg(a.name || strings.t("room.hidden")).arg(a.band).arg(a.short).arg(a.signal)
              return { value: saved !== "" && a.bssid === group ? saved : a.bssid,
                       label: a.connected ? strings.t("room.connected").arg(o) : o }
            })
            var current = root.val("room_ap", "")
            if (current !== "" && !list.some(function(o) { return o.value === current }))
              list.unshift({ value: current, label: strings.t("room.notInRange").arg(root.info.room_ap_name || current) })
            if (current === "") list.unshift({ value: "", label: strings.t("room.choose") })
            return list
          }
          onChanged: function(v) {
            if (v !== "") root.set("room_ap", v)
            follow()
          }
        }
      }

      Item {
        width: parent.width
        implicitHeight: roomState.implicitHeight
        CardText {
          id: roomState
          anchors.left: parent.left
          wrapMode: Text.NoWrap
          font.bold: true
          color: root.running && root.info.in_room ? Commons.Color.accent : root.fg
          text: !root.running || root.info.room_ap === "" ? ""
            : root.info.in_room ? "● " + strings.t("room.in") : "○ " + strings.t("room.out")
        }
        CardCaption {
          anchors.right: parent.right
          anchors.verticalCenter: roomState.verticalCenter
          wrapMode: Text.NoWrap
          text: !root.running || root.info.room_ap === "" ? ""
            : root.info.signal === null ? strings.t("room.noSignal")
            : strings.t("room.signal").arg(Math.round(root.info.signal)).arg(Math.round(thresholdSlider.liveValue))
        }
      }

      Meter {
        width: parent.width
        from: 0
        to: 100
        value: root.running && root.info.signal !== null ? root.info.signal : NaN
        bandFrom: thresholdSlider.liveValue
      }

      SettingSlider {
        id: thresholdSlider
        bar: root.bar
        label: strings.t("room.threshold")
        valueText: root.pct(thresholdSlider.liveValue)
        minimum: 1
        maximum: 100
        step: 1
        integer: true
        value: root.val("room_signal", 60)
        onReleased: function(v) { root.set("room_signal", Math.round(v)) }
      }

      Button {
        text: strings.t("room.edge")
        bordered: true
        foreground: root.fg
        tooltipText: strings.t("room.edge.tip")
        enabled: root.running && root.info.signal !== null && root.info.signal > 0 && root.w.busy === ""
        onClicked: root.w.runChecked("room", ["calibrate", "room"])
      }
      CardError { width: parent.width; text: root.feedback("room") }
      CardError { width: parent.width; text: root.running ? root.sentence(root.info.wifi_error) : "" }

      CardCaption {
        width: parent.width
        text: strings.t("room.hint")
      }

      PanelSectionHeader { text: strings.t("room.timing"); foreground: root.fg }
      SettingSlider {
        id: wifiSlider
        bar: root.bar
        label: strings.t("room.every")
        valueText: root.duration(wifiSlider.liveValue)
        minimum: 10
        maximum: 300
        step: 10
        integer: true
        value: root.val("wifi_check_seconds", 60)
        onReleased: function(v) { root.set("wifi_check_seconds", Math.round(v)) }
      }
      SettingSlider {
        id: confirmSlider
        bar: root.bar
        label: strings.t("room.confirm")
        valueText: Commons.I18n.formatNumber(Math.round(confirmSlider.liveValue), 0)
        minimum: 1
        maximum: 5
        step: 1
        integer: true
        value: root.val("confirm_checks", 2)
        onReleased: function(v) { root.set("confirm_checks", Math.round(v)) }
      }
    }
  }

  // ---- light levels ----
  Column {
    visible: root.tab === "levels"
    width: parent.width
    spacing: Style.space(10)

    Meter {
      width: parent.width
      logScale: true
      from: 0.5
      to: 20000
      value: root.running && root.info.lux_ok ? root.info.lux : NaN
      bandFrom: root.running ? root.info.dark_lux : NaN
      bandTo: root.running ? root.info.bright_lux : NaN
      ticks: root.running ? [root.info.dark_lux, root.info.bright_lux] : []
    }

    Item {
      width: parent.width
      implicitHeight: darkLabel.implicitHeight
      CardCaption {
        id: darkLabel
        anchors.left: parent.left
        wrapMode: Text.NoWrap
        text: root.running ? strings.t("levels.dark").arg(root.fmtLux(root.info.dark_lux)) : ""
      }
      CardCaption {
        anchors.right: parent.right
        wrapMode: Text.NoWrap
        text: root.running ? strings.t("levels.bright").arg(root.fmtLux(root.info.bright_lux)) : ""
      }
    }

    Row {
      spacing: Style.space(8)
      Button {
        text: strings.t("levels.setDark")
        bordered: true
        foreground: root.fg
        enabled: root.running && root.info.lux_ok && root.w.busy === ""
        tooltipText: root.running && root.info.lux_ok ? strings.t("levels.setDark.tip").arg(root.fmtLux(root.info.lux)) : ""
        onClicked: root.w.runChecked("levels", ["calibrate", "dark"])
      }
      Button {
        text: strings.t("levels.setBright")
        bordered: true
        foreground: root.fg
        enabled: root.running && root.info.lux_ok && root.w.busy === ""
        tooltipText: root.running && root.info.lux_ok ? strings.t("levels.setBright.tip").arg(root.fmtLux(root.info.lux)) : ""
        onClicked: root.w.runChecked("levels", ["calibrate", "bright"])
      }
    }
    CardError { width: parent.width; text: root.feedback("levels") }

    CardCaption {
      width: parent.width
      text: !root.running || root.info.level_for_light === null ? strings.t("levels.noLight")
        : strings.t("levels.explain").arg(root.fmtLux(root.info.lux)).arg(root.pct(root.info.level_for_light))
    }

    PanelSectionHeader { text: strings.t("levels.timing"); foreground: root.fg }
    SettingSlider {
      id: smoothingSlider
      bar: root.bar
      label: strings.t("levels.smoothing")
      valueText: root.secs(smoothingSlider.liveValue)
      minimum: 5
      maximum: 120
      step: 5
      integer: true
      value: root.val("lux_smoothing_seconds", 30)
      onReleased: function(v) { root.set("lux_smoothing_seconds", Math.round(v)) }
    }
    CardCaption { width: parent.width; text: strings.t("levels.smoothing.hint") }
    SettingSlider {
      id: stepSlider
      bar: root.bar
      label: strings.t("levels.minStep")
      valueText: root.pct(stepSlider.liveValue)
      minimum: 0
      maximum: 10
      step: 1
      integer: true
      value: root.val("min_step_percent", 3)
      onReleased: function(v) { root.set("min_step_percent", Math.round(v)) }
    }

    PanelSectionHeader { text: strings.t("levels.bar"); foreground: root.fg }
    Toggle {
      width: parent.width
      label: strings.t("levels.showLevel")
      description: strings.t("levels.showLevel.desc")
      checked: root.val("show_level", true) === true
      foreground: root.fg
      onClicked: root.set("show_level", !(root.val("show_level", true) === true))
    }
  }

  // ---- idle ----
  Column {
    visible: root.tab === "idle"
    width: parent.width
    spacing: Style.space(10)

    Toggle {
      width: parent.width
      label: strings.t("idle.toggle")
      description: root.val("idle_dim", true) === true
        ? strings.t("idle.desc.on").arg(root.duration(root.val("idle_after", 120))).arg(root.pct(root.val("idle_level", 10)))
        : strings.t("idle.desc.off")
      checked: root.val("idle_dim", true) === true
      foreground: root.fg
      onClicked: root.set("idle_dim", !(root.val("idle_dim", true) === true))
    }

    Column {
      visible: root.val("idle_dim", true) === true
      width: parent.width
      spacing: Style.space(10)

      SettingSlider {
        id: afterSlider
        bar: root.bar
        label: strings.t("idle.after")
        valueText: root.duration(afterSlider.liveValue)
        minimum: 15
        maximum: 1800
        step: 15
        integer: true
        value: root.val("idle_after", 120)
        onReleased: function(v) { root.set("idle_after", Math.round(v)) }
      }
      SettingSlider {
        id: levelSlider
        bar: root.bar
        label: strings.t("idle.level")
        valueText: root.pct(levelSlider.liveValue)
        minimum: 1
        maximum: 60
        step: 1
        integer: true
        value: root.val("idle_level", 10)
        onReleased: function(v) { root.set("idle_level", Math.round(v)) }
      }
      SettingSlider {
        id: outSlider
        bar: root.bar
        label: strings.t("idle.fadeOut")
        valueText: root.secs(outSlider.liveValue, 1)
        minimum: 0
        maximum: 10
        step: 0.1
        value: root.val("idle_fade_seconds", 2)
        onReleased: function(v) { root.set("idle_fade_seconds", Math.round(v * 10) / 10) }
      }
      SettingSlider {
        id: backSlider
        bar: root.bar
        label: strings.t("idle.fadeBack")
        valueText: root.secs(backSlider.liveValue, 1)
        minimum: 0
        maximum: 3
        step: 0.1
        value: root.val("wake_fade_seconds", 0.4)
        onReleased: function(v) { root.set("wake_fade_seconds", Math.round(v * 10) / 10) }
      }
    }

    CardCaption {
      width: parent.width
      text: strings.t("idle.hint")
    }
  }
}
