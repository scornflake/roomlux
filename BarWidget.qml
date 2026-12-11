import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import qs.Commons
import qs.Commons as Commons
import qs.Ui

// Bar widget for roomlux (https://github.com/scornflake/roomlux). The service writes its
// state to $XDG_RUNTIME_DIR/roomlux.json; this widget shows it and changes settings by
// running the roomlux command with an argument list (never through a shell), which
// wakes the service at once. The card with the details and settings is Panel.qml.
// It also watches for idle, for roomlux's idle dim.
BarWidget {
  id: root
  moduleName: "scornflake.roomlux"
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  readonly property string binary: Quickshell.env("HOME") + "/.local/bin/roomlux"
  property var info: null
  readonly property bool running: info !== null

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  // ---- what the user just chose, shown until the service reports it back ----
  // Without this a control snaps back to the old value for a moment after each change.
  property var pending: ({})
  function val(key, fallback) {
    if (pending[key] !== undefined) return pending[key]
    if (info && info[key] !== undefined && info[key] !== null) return info[key]
    return fallback
  }
  function setPending(key, value) {
    var p = Object.assign({}, pending)
    p[key] = value
    pending = p
    pendingTimer.restart()
  }
  Timer {
    id: pendingTimer
    interval: 3000
    onTriggered: root.pending = ({})
  }

  readonly property bool lightOn: running && val("enabled", false) === true
  readonly property bool here: running && info.here
  // The light is setting the screen: the bar shows the screen's level
  readonly property bool following: lightOn && here && info.lux_ok
  readonly property string level: running ? strings.t("pct").arg(Commons.I18n.formatNumber(info.target, 0)) : ""

  // ---- status from the service ----
  readonly property var bssidPattern: /^[0-9A-F]{2}(:[0-9A-F]{2}){5}$/
  readonly property var entityPattern: /^[a-z0-9_]+\.[a-z0-9_]+$/
  function str(v, max) { return typeof v === "string" ? v.slice(0, max) : "" }
  function num(v, fallback) {
    if (v === null || v === undefined || v === "") return fallback
    var n = Number(v)
    return isFinite(n) ? n : fallback
  }
  function clamp(v, lo, hi) { return Math.max(lo, Math.min(hi, v)) }

  function parse(text) {
    var d
    try { d = JSON.parse(String(text || "")) } catch (e) { return }   // mid-write: keep the last state
    if (!d || typeof d !== "object") return
    var aps = Array.isArray(d.aps) ? d.aps.slice(0, 16).filter(function(a) {
      return a && typeof a.bssid === "string" && root.bssidPattern.test(a.bssid)
    }).map(function(a) {
      return { bssid: a.bssid, name: root.str(a.name, 64), band: root.str(a.band, 8), short: root.str(a.short, 5),
               signal: root.clamp(root.num(a.signal, 0), 0, 100), connected: a.connected === true }
    }) : []
    var roomAp = root.bssidPattern.test(String(d.room_ap)) ? d.room_ap : ""
    var entity = root.entityPattern.test(String(d.lux_entity)) ? d.lux_entity : ""
    var next = {
      enabled: d.enabled === true,
      source: d.source === "homeassistant" ? "homeassistant" : "sensor",
      ha_url: root.str(d.ha_url, 200),
      lux_entity: entity,
      token_set: d.token_set === true,
      lux_ok: d.lux_ok === true,
      lux: root.num(d.lux, null),
      lux_error: root.str(d.lux_error, 200),
      lux_from: root.str(d.lux_from, 80),
      room_only: d.room_only === true,
      room_ap: roomAp,
      room_group: root.bssidPattern.test(String(d.room_group)) ? d.room_group : roomAp,
      room_ap_name: root.str(d.room_ap_name, 64),
      room_signal: root.clamp(Math.round(root.num(d.room_signal, 60)), 1, 100),
      signal: root.num(d.signal, null),
      in_room: d.in_room === true,
      here: d.here === true,
      wifi_error: root.str(d.wifi_error, 200),
      aps: aps,
      dark_lux: Math.max(0, root.num(d.dark_lux, 10)),
      bright_lux: Math.max(0.1, root.num(d.bright_lux, 1000)),
      min_brightness: root.clamp(Math.round(root.num(d.min_brightness, 10)), 1, 100),
      max_brightness: root.clamp(Math.round(root.num(d.max_brightness, 100)), 1, 100),
      fade_seconds: root.clamp(root.num(d.fade_seconds, 5), 0, 30),
      sensor_name: root.str(d.sensor_name, 64),
      idle_dim: d.idle_dim !== false,
      idle_after: root.clamp(Math.round(root.num(d.idle_after, 120)), 15, 3600),
      idle_level: root.clamp(Math.round(root.num(d.idle_level, 10)), 1, 100),
      idle_fade_seconds: root.clamp(root.num(d.idle_fade_seconds, 2), 0, 10),
      wake_fade_seconds: root.clamp(root.num(d.wake_fade_seconds, 0.4), 0, 5),
      poll_seconds: root.clamp(root.num(d.poll_seconds, 5), 1, 300),
      idle_poll_seconds: root.clamp(root.num(d.idle_poll_seconds, 60), 5, 3600),
      wifi_check_seconds: root.clamp(root.num(d.wifi_check_seconds, 60), 10, 3600),
      lux_smoothing_seconds: root.clamp(root.num(d.lux_smoothing_seconds, 30), 1, 600),
      confirm_checks: root.clamp(Math.round(root.num(d.confirm_checks, 2)), 1, 10),
      min_step_percent: root.clamp(root.num(d.min_step_percent, 3), 0, 20),
      level_for_light: root.num(d.level_for_light, null),
      light_level: root.num(d.light_level, null),
      target: Math.round(root.num(d.target, 0)),
      brightness: Math.round(root.num(d.brightness, 0)),
      manual: d.manual === true,
      show_level: d.show_level !== false,
      idle: d.idle === true
    }
    root.info = next
    // Drop the choices the service now reports
    var p = Object.assign({}, root.pending), changed = false
    for (var key in p) {
      var a = p[key], b = next[key]
      if (key === "room_ap" ? (a === next.room_ap || a === next.room_group)
          : (typeof a === "number" ? Math.abs(a - b) < 0.006 : a === b)) {
        delete p[key]
        changed = true
      }
    }
    if (changed) root.pending = p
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

  // ---- commands ----
  function run(args) {
    Quickshell.execDetached([root.binary].concat(args))
  }
  function set(key, value) {
    root.setPending(key, value)
    root.run(["set", key, String(value)])
  }

  // While the card is open the service scans Wi-Fi and reads the light every few seconds.
  readonly property bool panelOpen: panelLoader.item ? panelLoader.item.opened === true : false
  Timer {
    interval: 20000
    repeat: true
    triggeredOnStart: true
    running: root.panelOpen
    onTriggered: root.run(["live"])
  }

  // Commands whose result the card shows: one at a time.
  property string busy: ""            // which part of the card is waiting
  property string feedbackFor: ""
  property string feedback: ""
  property bool feedbackIsError: false
  function runChecked(tag, args) {
    if (checked.running) return
    root.busy = tag
    root.feedbackFor = tag
    root.feedback = ""
    checked.command = [root.binary].concat(args)
    checked.running = true
  }
  Process {
    id: checked
    stdout: StdioCollector { id: checkedOut; waitForEnd: true }
    stderr: StdioCollector { id: checkedErr; waitForEnd: true }
    onExited: function(code) {
      // Let the collectors finish before reading them
      Qt.callLater(function() {
        var err = String(checkedErr.text || "").trim().replace(/^roomlux: /, "")
        root.feedbackIsError = code !== 0
        root.feedback = code !== 0 ? (err || "failed").slice(0, 200) : ""
        root.busy = ""
      })
    }
  }

  // The token goes to `roomlux token` on stdin, so it never appears in a command line.
  function saveToken(token) {
    token = String(token || "").trim()
    if (token === "" || tokenProc.running) return
    root.busy = "token"
    root.feedbackFor = "token"
    root.feedback = ""
    tokenProc.secret = token
    tokenProc.running = true
  }
  Process {
    id: tokenProc
    property string secret: ""
    command: [root.binary, "token"]
    stdinEnabled: true
    stderr: StdioCollector { id: tokenErr; waitForEnd: true }
    onStarted: {
      write(secret + "\n")
      secret = ""
    }
    onExited: function(code) {
      secret = ""
      Qt.callLater(function() {
        root.feedbackIsError = code !== 0
        root.feedback = code !== 0 ? String(tokenErr.text || "").trim().replace(/^roomlux: /, "").slice(0, 200) : ""
        root.busy = ""
        if (code === 0) root.findSensors()
      })
    }
  }

  // Light sensors in Home Assistant, for the picker
  property var haSensors: []
  property string haSensorsError: ""
  property bool findingSensors: sensorsProc.running
  function findSensors() {
    if (sensorsProc.running) return
    sensorsProc.running = true
  }
  Process {
    id: sensorsProc
    command: [root.binary, "sensors"]
    stdout: StdioCollector { id: sensorsOut; waitForEnd: true }
    stderr: StdioCollector { id: sensorsErr; waitForEnd: true }
    onExited: function(code) {
      Qt.callLater(function() {
        if (code !== 0) {
          root.haSensorsError = String(sensorsErr.text || "").trim().replace(/^roomlux: /, "").slice(0, 200)
          return
        }
        var list = []
        try { list = JSON.parse(String(sensorsOut.text || "[]")) } catch (e) { list = [] }
        root.haSensors = (Array.isArray(list) ? list : []).slice(0, 100).filter(function(s) {
          return s && typeof s.entity_id === "string" && root.entityPattern.test(s.entity_id)
        }).map(function(s) {
          return { entity_id: s.entity_id, name: root.str(s.name, 60) || s.entity_id, lux: root.num(s.lux, null) }
        })
        root.haSensorsError = ""
      })
    }
  }

  // The laptop's own light sensors, for the picker when there's more than one
  property var alsSensors: []
  function findAls() {
    if (!alsProc.running) alsProc.running = true
  }
  Process {
    id: alsProc
    command: [root.binary, "als"]
    stdout: StdioCollector { id: alsOut; waitForEnd: true }
    onExited: function(code) {
      Qt.callLater(function() {
        var list = []
        try { list = JSON.parse(String(alsOut.text || "[]")) } catch (e) { list = [] }
        root.alsSensors = (code === 0 && Array.isArray(list) ? list : []).slice(0, 20).filter(function(s) {
          return s && typeof s.name === "string" && /^[A-Za-z0-9_.:-]{1,64}$/.test(s.name)
        }).map(function(s) { return { name: s.name, lux: root.num(s.lux, null) } })
      })
    }
  }

  // ---- idle dim ----
  // Omarchy's shell watches for idle the same way. After idle_after seconds without input
  // (unless something holds the screen on, like a playing video) roomlux dims; the first
  // input brings it back.
  readonly property bool idleWatch: running && info.idle_dim
  readonly property int idleAfter: running ? Math.max(15, Math.round(info.idle_after)) : 120
  // A retimed monitor can keep its old notification and never report the user coming back,
  // so the timeout only changes while they're here; switching it off and on rebinds it.
  function retimeIdle() {
    if (idleMonitor.isIdle || idleMonitor.timeout === idleAfter) return
    idleMonitor.timeout = idleAfter
    idleRearm.restart()
  }
  onIdleAfterChanged: retimeIdle()
  Component.onCompleted: retimeIdle()
  Timer { id: idleRearm; interval: 150 }
  IdleMonitor {
    id: idleMonitor
    enabled: root.idleWatch && !idleRearm.running
    timeout: 120
    respectInhibitors: true
    onIsIdleChanged: {
      root.run([isIdle ? "idle" : "active"])
      if (!isIdle) root.retimeIdle()
    }
  }
  // The "idle" and "active" commands run as separate processes and can arrive out of order,
  // and a reload starts a fresh monitor: if the service thinks we're away while we're
  // plainly here, tell it so rather than leave the screen dark.
  readonly property bool idleMismatch: running && info.idle && !idleMonitor.isIdle
  onIdleMismatchChanged: if (idleMismatch) idleResync.restart()
  Timer {
    id: idleResync
    interval: 1500
    onTriggered: if (root.idleMismatch) root.run(["active"])
  }

  // ---- the card ----
  function injectPanel() {
    var target = panelLoader.item
    if (!target) return
    target.bar = root.bar
    target.anchorItem = button
    target.hostWidget = root
  }

  // The bar routes open/close and popout switching through the widget in its slot.
  readonly property bool opened: panelOpen
  function open() { if (panelLoader.item) panelLoader.item.open() }
  function close() { if (panelLoader.item) panelLoader.item.close() }
  readonly property bool popoutSwitchClosing: panelLoader.item ? panelLoader.item.popoutSwitchClosing === true : false
  function closeForPopoutSwitch() { if (panelLoader.item) panelLoader.item.closeForPopoutSwitch() }

  onBarChanged: injectPanel()

  Loader {
    id: panelLoader
    active: true
    source: Qt.resolvedUrl("Panel.qml")
    visible: false
    onLoaded: {
      root.injectPanel()
      Qt.callLater(root.injectPanel)
    }
  }

  // ---- bar ----
  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    // A light bulb with a filament: lit while the light is being followed here. On a
    // vertical bar the level goes under the bulb, as a bare number: "100%" is wider
    // than the bar.
    text: (root.lightOn && root.here ? "󱠂" : "󱠃")
      + (!root.following || !root.val("show_level", true) ? ""
        : root.vertical ? "\n" + Commons.I18n.formatNumber(root.info.target, 0)
        : " " + root.level)
    dimmed: !root.lightOn || !root.here
    tooltipText: root.panelOpen ? ""
      : !root.running ? strings.t("tooltip.notRunning")
      : !root.lightOn ? strings.t("tooltip.off")
      : !root.here ? strings.t("tooltip.away")
      : !root.info.lux_ok ? strings.t("tooltip.noLight")
      : strings.t("tooltip.active").arg(Commons.I18n.formatNumber(Math.round(root.info.lux || 0), 0)).arg(root.level)
    onPressed: function(mouseButton) {
      if (mouseButton === Qt.RightButton) {
        if (root.running) root.set("enabled", !root.lightOn)
      } else if (panelLoader.item) {
        panelLoader.item.toggle()
      }
    }
  }
}
