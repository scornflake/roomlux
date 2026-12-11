# roomlux

Dims a laptop screen to suit the light in a room, but only while the laptop is in
that room. The light level comes from any lux sensor in Home Assistant. Whether the
laptop is in the room comes from a Wi-Fi fingerprint: the signal strength of each
nearby access point, learned once.

roomlux can also do the idle dim for hypridle, so one program moves the backlight
and every change fades. It comes with a bar widget for [Omarchy](https://omarchy.org)
that shows the room's light, how much the screen is being dimmed, and the settings.

It's a small Rust service (about 1 MB, 4–5 MB of memory) that wakes once a second.

## Requirements

- Linux laptop with a backlight that `brightnessctl` can set
- NetworkManager (`nmcli`) for the Wi-Fi fingerprint
- systemd user services
- Rust (`rustup`) to build it
- A Home Assistant lux sensor, reachable over plain `http` on your network
- Optional: Omarchy for the bar widget, hypridle for the idle dim

## Install

```bash
git clone https://github.com/scornflake/roomlux
cd roomlux
./install.sh
```

`install.sh` builds roomlux, installs it to `~/.local/bin/roomlux`, sets up and starts
a systemd user service, and puts the widget on the Omarchy bar. Run it again after
pulling changes.

## Setup

1. **Home Assistant token.** In Home Assistant, open your profile, go to Security,
   and create a long-lived access token. Save it:

   ```bash
   mkdir -p ~/.config/roomlux
   install -m600 /dev/null ~/.config/roomlux/ha-token
   $EDITOR ~/.config/roomlux/ha-token     # paste the token
   ```

2. **The sensor and server.**

   ```bash
   roomlux set lux_entity sensor.office_illuminance   # your lux sensor's entity id
   roomlux set ha_url http://homeassistant.local:8123  # only if yours differs
   ```

3. **Teach it the room.** roomlux calls the room with the sensor `office`. Sit in it
   and run:

   ```bash
   roomlux learn office
   ```

   Repeat in two or three spots around the room. If a neighbouring room gets
   mistaken for it, run `roomlux learn away` there too. `roomlux where` shows what it
   thinks now.

4. **Check it.** `roomlux status` shows the lux, the limit, and what it's doing.

### Idle dim with hypridle (optional)

roomlux can dim the screen after two minutes idle and fade it back when you return.
Omarchy doesn't start hypridle on its own, so:

```bash
cp contrib/hypridle.conf ~/.config/hypr/hypridle.conf
echo 'o.launch_on_start("hypridle")' >> ~/.config/hypr/autostart.lua
```

If you already have a hypridle config, add only the `listener` block from
`contrib/hypridle.conf`, and remove any other listener that dims the screen.
Omarchy's stay-awake toggle stops the idle dim.

## The bar widget

The widget shows a sun icon, with how much it's dimming the screen beside it
(`󰃡 −40%`). It's greyed out when roomlux is off or you're away from the room.

- **Left-click** opens a card with the room's light, the brightness limit, your
  level, and the settings: on/off, strength, fade time, and location (auto, always
  in the room, always away).
- **Right-click** turns lux dimming on or off.

`install.sh` puts it on the bar. To move it: `omarchy bar move scornflake.roomlux --section left`.

## How brightness is decided

- **Your level** is whatever you last set with the brightness keys or slider.
- **The limit** comes from the room's lux through `curve` in the config, scaled by
  `strength`: 0 means no dimming, 1 the curve as written, 2 twice as much.
- In the room, the screen shows the lower of the two. Elsewhere, or when turned off,
  it shows your level.
- Going above the limit yourself is respected until the limit moves by 10 points or
  you leave the room.
- Changes fade over `fade_seconds`. Lux is smoothed over `lux_smoothing_seconds`, so a
  passing shadow doesn't move the screen.

## Commands

```
roomlux status                      what the service sees (JSON)
roomlux where                       which room the Wi-Fi says you're in
roomlux toggle                      turn lux dimming on or off
roomlux set KEY VALUE               change a setting; the service picks it up at once
roomlux learn office|away           record a Wi-Fi sample where you are now
roomlux forget [office|away]        drop learned samples
roomlux idle | active               for hypridle
```

## Settings

Settings live in `~/.config/roomlux/config.json`. `roomlux set` changes the common
ones; edit the file for the rest, and the service rereads it within a second.

| Key | Default | What |
|---|---|---|
| `enabled` | `true` | lux dimming on or off |
| `location` | `auto` | `auto` (Wi-Fi), `office` (always in the room), `away` |
| `lux_entity` | none | Home Assistant entity id of the lux sensor |
| `ha_url` | `http://homeassistant.local:8123` | Home Assistant address (`http` only) |
| `strength` | `1.0` | 0 to 2; how hard the curve dims |
| `curve` | see below | `[lux, max brightness %]` pairs, interpolated on a log scale |
| `min_brightness` | `5` | lux dimming never goes below this percent |
| `fade_seconds` | `5` | fade time for lux changes |
| `lux_smoothing_seconds` | `30` | lux is averaged over about this long |
| `idle_level` | `10` | brightness percent when idle |
| `idle_fade_seconds` | `2` | fade into idle |
| `wake_fade_seconds` | `0.4` | fade back from idle |
| `poll_seconds` | `5` | how often to read lux while dimming |
| `idle_poll_seconds` | `60` | how often to read lux otherwise |
| `wifi_check_seconds` | `60` | how often to check the room |
| `office_threshold` | `15` | how close a scan must be to an `office` sample, when no `away` samples exist |
| `min_signal` | `35` | ignore access points weaker than this |
| `confirm_checks` | `2` | scans in a row needed to change rooms |

The default curve is `[[0,10],[10,20],[50,35],[150,50],[300,65],[600,85],[1000,100]]`:
a dark room caps the screen at 10%, and 1000 lux or more allows full brightness.

## Files

| Path | What |
|---|---|
| `~/.config/roomlux/config.json` | settings |
| `~/.config/roomlux/fingerprints.json` | learned Wi-Fi samples |
| `~/.config/roomlux/ha-token` | Home Assistant token (mode 600) |
| `$XDG_RUNTIME_DIR/roomlux.json` | live status, read by the widget |
| `src/main.rs` | the whole program |
| `widget/scornflake.roomlux/` | Omarchy bar widget (QML) |
| `contrib/` | systemd service and hypridle config |

Logs: `journalctl --user -u roomlux`.

## Uninstall

```bash
systemctl --user disable --now roomlux
rm ~/.local/bin/roomlux ~/.config/systemd/user/roomlux.service
omarchy plugin remove scornflake.roomlux
rm -r ~/.config/roomlux          # settings, samples and token
```

Remove the `roomlux` listener from `~/.config/hypr/hypridle.conf` if you added it.

## Licence

MIT
