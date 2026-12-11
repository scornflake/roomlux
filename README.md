# roomlux

Dims a laptop screen to suit the light around it. You choose how bright the screen
should be in the light and in the dark, and roomlux moves it between the two as the
room's light changes.

The light level comes from the laptop's own ambient light sensor. Laptops without
one can use any lux sensor in Home Assistant instead. Since that sensor sits in one
room, roomlux can apply it only while the laptop is in that room, judged by the
signal strength of the room's Wi-Fi access point.

roomlux also dims the screen when you stop using it, so one program moves the
backlight and every change fades. It comes with a bar widget for
[Omarchy](https://omarchy.org): a light bulb showing how much the screen is being
dimmed, and a card that shows what it's doing, with every setting behind a gear
button. No config files to edit.

It's a small Rust service (about 1 MB, 4–5 MB of memory) that wakes once a second.

## Requirements

- A Linux laptop with a backlight that `brightnessctl` can set
- A light sensor: the laptop's own (one the kernel exposes through IIO), or a
  Home Assistant lux sensor reachable over plain `http` on your network
- NetworkManager (`nmcli`), for the room check
- systemd user services
- Rust (`rustup`) to build it
- Optional: Omarchy 4.6 or later for the bar widget, which also does the idle dim

## Install

```bash
git clone https://github.com/scornflake/roomlux
cd roomlux
./install.sh
```

`install.sh` builds roomlux, installs it to `~/.local/bin/roomlux`, sets up and starts
a systemd user service, and puts the widget on the Omarchy bar. Run it again after
pulling changes; it restarts the Omarchy shell so the new widget code is loaded.

## Setting it up

Click the light bulb in the bar. The card has what you need day to day:

- **Dim to the light**: on or off (right-clicking the bulb does the same)
- the light right now, on a meter from dark to bright
- whether the laptop is in the room, when the room check is on
- the **screen** brightness right now
- **Screen in the light** and **Screen in the dark**, the two ends of its range, and
  **Fade time**, how long the screen takes to move when the light changes

Everything you set up once is behind the gear button, in four tabs. Escape or the
back arrow returns to the card.

### Sensor

**This laptop** uses its ambient light sensor; if there are several, pick one. If it
doesn't have one, the tab says so: switch to **Home Assistant** and fill in:

- **Address**: your Home Assistant, like `http://homeassistant.local:8123`.
- **Access token**: make one in Home Assistant (your profile, Security, Long-lived
  access tokens) and paste it in. It's saved to `~/.config/roomlux/ha-token`, readable
  only by you, and never shown again.
- **Light sensor**: **Find sensors** lists everything in Home Assistant that
  measures light, with its current reading. Pick the one in your room.

**Reading the light** sets how often it's read while dimming, and otherwise.

### Room

Mostly for a Home Assistant sensor, which measures one room rather than wherever
the laptop is. Turn on **Only in one room**, then choose the room's access point. Each
entry shows its networks, band, the end of its address and its signal.

The meter shows the signal live, and the shaded band is what counts as in the room.
Walk around with the card open and watch the dot. Drag **In the room from** to move
the edge, or stand at the far edge of the room and press **The edge of the room is
here**. A 5 GHz network changes more between rooms than a 2.4 GHz one, so it
separates rooms better.

With the room check off, the light is applied wherever the laptop is.

**Checking the room** sets how often the signal is checked, and how many checks in
a row it takes to count as having entered or left.

### Levels

- **This is dark** and **This is bright** take the light right now as your dark and
  bright levels. At the dark level and below the screen is at **Screen in the dark**;
  at the bright level and above, **Screen in the light**; in between it moves smoothly
  (on a log scale, as eyes judge light by ratios).
- **Average the light over** smooths out flicker and passing clouds; **Ignore changes
  smaller than** stops the screen creeping.
- **Show the screen's level** puts the brightness next to the bulb in the bar. Turn
  it off for just the bulb.

### Idle

**Dim when idle** turns the screen down after a while without input, and fades it
back when you return. Set how long, how far, and how fast it fades each way.
Omarchy's stay-awake toggle, and apps that keep the screen on (a playing video),
hold it off. The screensaver and lock are separate, in Omarchy's own settings.

### Without Omarchy

Everything in the card has a command. The idle dim needs the Omarchy widget, which is
what watches for idle.

```bash
roomlux als                              # lists the laptop's light sensors
roomlux set source homeassistant         # or: sensor (the laptop's own)
roomlux set ha_url http://homeassistant.local:8123
roomlux token < token.txt                # reads the token from stdin
roomlux sensors                          # lists Home Assistant light sensors
roomlux set lux_entity sensor.office_illuminance
roomlux wifi                             # lists access points
roomlux set room_only true
roomlux set room_ap 6C:63:F8:00:00:01
roomlux calibrate room                   # at the edge of the room
roomlux calibrate dark                   # with the room dark
roomlux calibrate bright                 # with the room bright
roomlux set idle_after 300               # see Settings below for the rest
```

## How brightness is decided

- The light sets the screen between **Screen in the dark** and **Screen in the
  light**, as calibrated above.
- Away from the room (with the room check on), turned off, or with no light reading,
  the screen sits at **Screen in the light**.
- Screen in the light starts at the brightness the screen had when roomlux was
  installed, so it keeps the level you'd already chosen.
- Setting the brightness yourself (the brightness keys, or Omarchy's display slider)
  is held until the light moves the screen's level by 10 points, or you change a
  setting in the card. Omarchy's display slider shows the screen as it is now,
  including roomlux's dimming.
- A light switched on or off (the light changing 3× or more, on two readings in a
  row) is followed within seconds. Everything else is averaged on a log scale over
  `lux_smoothing_seconds`, so flicker or a passing cloud doesn't move the screen, and
  it dims as quickly as it brightens.

## Commands

```
roomlux status                    what the service sees (JSON)
roomlux toggle                    turn dimming on or off
roomlux set KEY VALUE             change a setting; the service applies it at once
roomlux calibrate dark|bright     take the current light as dark or bright
roomlux calibrate room            take the current signal as the edge of the room
roomlux token [--clear]           save a Home Assistant token from stdin, or delete it
roomlux sensors                   list Home Assistant light sensors (JSON)
roomlux als                       list the laptop's light sensors (JSON)
roomlux wifi                      list nearby access points (JSON)
roomlux live                      update quickly for 30 s (the card does this while open)
roomlux idle | active             sent by the widget when you step away and come back
```

## Settings

Every setting is in the card. They're saved in `~/.config/roomlux/config.json`;
`roomlux set` checks a value before saving it, and the service rereads the file
within a second of a hand edit.

| Key | Default | What |
|---|---|---|
| `enabled` | `true` | dimming on or off |
| `source` | `sensor` | `sensor` (the laptop's own) or `homeassistant` |
| `sensor_name` | first found | which IIO device to use, if there are several |
| `ha_url` | `http://homeassistant.local:8123` | Home Assistant address (`http` only) |
| `lux_entity` | none | Home Assistant entity id of the light sensor |
| `room_only` | `false` | apply only near `room_ap` |
| `room_ap` | none | address (BSSID) of the room's access point |
| `room_signal` | `60` | signal (0–100) from which the laptop counts as in the room |
| `dark_lux` | `10` | at or below this the room is dark |
| `bright_lux` | `1000` | at or above this the room is bright |
| `min_brightness` | `10` | screen brightness in the dark, in percent |
| `max_brightness` | the screen's brightness at install | screen brightness in the light, in percent |
| `fade_seconds` | `5` | fade time for light changes |
| `show_level` | `true` | show the screen's level next to the bulb in the bar |
| `lux_smoothing_seconds` | `30` | gradual light changes are averaged over about this long |
| `idle_dim` | `true` | dim when idle |
| `idle_after` | `120` | seconds without input before dimming (15–3600) |
| `idle_level` | `10` | brightness percent when idle |
| `idle_fade_seconds` | `2` | fade into idle |
| `wake_fade_seconds` | `0.4` | fade back from idle |
| `poll_seconds` | `5` | how often to read the light while dimming |
| `idle_poll_seconds` | `60` | how often to read it otherwise |
| `wifi_check_seconds` | `60` | how often to check the room |
| `confirm_checks` | `2` | checks in a row needed to enter or leave the room |
| `min_step_percent` | `3` | ignore light changes that would move the screen less than this |

## Files

| Path | What |
|---|---|
| `~/.config/roomlux/config.json` | settings |
| `~/.config/roomlux/ha-token` | Home Assistant token (mode 600) |
| `$XDG_RUNTIME_DIR/roomlux.json` | live status, read by the widget |
| `src/main.rs` | the whole service |
| `widget/scornflake.roomlux/` | Omarchy bar widget: `BarWidget.qml` (bar, state and idle watch), `Panel.qml`, `Card.qml` (day-to-day), `SettingsView.qml` (the gear tabs), and small parts (`Meter.qml`, `SettingSlider.qml`, `InfoRow.qml`, `Card*.qml`) |
| `contrib/` | systemd service |

Logs: `journalctl --user -u roomlux`.

## Uninstall

```bash
systemctl --user disable --now roomlux
rm ~/.local/bin/roomlux ~/.config/systemd/user/roomlux.service
omarchy plugin remove scornflake.roomlux
rm -r ~/.config/roomlux          # settings and token
```

## Licence

MIT
