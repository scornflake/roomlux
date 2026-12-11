# roomlux

**Still setting your laptop's screen brightness *by hand*, like some kind of animal?**

**Is your laptop so old it never got a light sensor?**

**Do you happen to have Home Assistant, lux sensors and other things normal people
don't keep in their homes?**

**Well, friend, have I got an over-engineered solution for you!**

Introducing **roomlux**! It reads the light in your room, from your laptop's own
sensor or, for the discerning enthusiast, from Home Assistant across your network,
and fades your screen to match. It'll even check your Wi-Fi signal to make sure
you're in the right room first. All of this, to save you pressing a key!

But wait, there's more! Walk away and it dims the screen for you! Come back and it's
bright again! There's a light bulb in your bar! No config files! Order now!\*

<sub>\*roomlux is free. Ordering is neither required nor possible.</sub>

---

In plain terms: roomlux dims a laptop screen to suit the light in the room. You
choose how bright the screen should be in the light and in the dark, and roomlux
fades between the two as the light changes. It also dims the screen when you step
away.

It's a small Rust service (about 2 MB, a few MB of memory) with a bar widget for
[Omarchy](https://omarchy.org). Everything is set from the widget; there's no config
file to edit.

## Quick start

1. **Install it:**

   ```bash
   omarchy plugin add https://github.com/scornflake/roomlux --enable
   ~/.config/omarchy/plugins/scornflake.roomlux/install.sh
   ```

2. **Set it up:** click the light bulb in the bar, then the gear. Under **Levels**,
   press **This is dark** when the room is dark and **This is bright** when it's
   bright.
3. **Choose your brightnesses** on the card: the screen in the light and in the dark.

Or let [the manual](MANUAL.md) walk you through it, with pictures. It covers every
setting, and Home Assistant if your laptop has no light sensor.

## Built on Omarchy

roomlux tries to rely only on what Omarchy 4.6 already ships:

- The widget is an ordinary Omarchy shell plugin, built from the shell's own controls,
  so it follows your theme.
- It watches for idle with the shell's own idle monitor, so Omarchy's stay-awake
  toggle, and apps that keep the screen on (a playing video), hold off the idle dim.
  The screensaver and lock stay in Omarchy's settings.
- Brightness goes through `brightnessctl`, like Omarchy's brightness keys and
  display slider.

## Where the light comes from

Most laptops have an ambient light sensor, and roomlux uses it by default.

Mine doesn't. What I do have is Home Assistant and a lux sensor in the one room I
care about, and when your house already measures its own light levels it seems rude
not to ask. So roomlux can read any Home Assistant light sensor instead.

That sensor is stuck to the wall of one room, though, and the laptop isn't. So
roomlux can check the laptop is actually in that room, by the signal from the room's
Wi-Fi access point, before believing it. Carry the laptop to the kitchen and it stops
dimming for an office it can't see.

If your laptop has its own sensor, skip the Home Assistant parts and feel smug.

## Requirements

- A Linux laptop with a backlight that `brightnessctl` can set
- A light sensor: the laptop's own (Linux IIO), or a Home Assistant lux sensor
  (over `https`; plain `http` only if you allow it)
- NetworkManager (`nmcli`) for the room check, systemd user services, and Rust
  (`rustup`) to build it
- Omarchy 4.6 or later, for the widget and the idle dim

## Installing and updating

The [quick start](#quick-start) installs it in two commands. The first puts the light
bulb on the bar. The second builds the roomlux service
(it's Rust, so give it a minute), installs it into `~/.local/bin` and starts it as a
systemd user service. The bulb is only the front end: nothing dims until the service
runs.

To update, run `omarchy plugin update scornflake.roomlux`, then `install.sh` again to
rebuild the service. If you'd rather not use the plugin manager, clone the repo
anywhere and run `./install.sh` from it; that copies the widget into place as well.

## Setting it up

Click the bulb. The card has what you'll touch day to day: the screen's brightness in
the light and in the dark, and how long it takes to fade between them. Everything you
set once is behind the gear.

![The card](images/card.png)

[MANUAL.md](MANUAL.md) walks through it: getting started with the laptop's own sensor,
what every setting does, and, optionally, [Home Assistant as the light
sensor](MANUAL.md#optional-home-assistant-as-the-light-sensor) with its room check.

## Commands

Everything in the card is also a command. That's handy without Omarchy, though then
there's no idle dim. Logs: `journalctl --user -u roomlux`.

```
roomlux status                    what the service sees (JSON)
roomlux toggle                    turn dimming on or off
roomlux set KEY VALUE             change a setting (below); applied at once
roomlux calibrate dark|bright     take the light right now as dark or bright
roomlux calibrate room            take the signal right now as the edge of the room
roomlux token [--clear]           save a Home Assistant token read from stdin, or delete it
roomlux sensors                   list Home Assistant light sensors (JSON)
roomlux als                       list the laptop's light sensors (JSON)
roomlux wifi                      list nearby access points (JSON)
roomlux live                      update quickly for 30 s (the card does this while open)
roomlux idle | active             sent by the widget when you step away and come back
```

## Settings

Saved in `~/.config/roomlux/config.json`; the Home Assistant token is in
`~/.config/roomlux/ha-token` (mode 600).

| Key | Default | What |
|---|---|---|
| `enabled` | `true` | dim to the light |
| `source` | `sensor` | `sensor` (the laptop's own) or `homeassistant` |
| `sensor_name` | first found | which of the laptop's sensors, if it has several |
| `ha_url` | `https://homeassistant.local:8123` | Home Assistant address |
| `allow_http` | `false` | send the token to a plain `http` address, unencrypted |
| `lux_entity` | none | the Home Assistant light sensor |
| `room_only` | `false` | apply only near `room_ap` |
| `room_ap` | none | the room's access point (BSSID) |
| `room_signal` | `60` | signal (0–100) from which the laptop is in the room |
| `dark_lux` | `10` | the dark point |
| `bright_lux` | `1000` | the bright point |
| `min_brightness` | `10` | Screen in the dark, in percent |
| `max_brightness` | brightness at install | Screen in the light, in percent |
| `fade_seconds` | `5` | Fade time |
| `show_level` | `true` | show the screen's level in the bar |
| `lux_smoothing_seconds` | `30` | average gradual changes over about this long |
| `min_step_percent` | `3` | ignore changes smaller than this |
| `idle_dim` | `true` | dim when idle |
| `idle_after` | `120` | seconds without input before the idle dim (15–3600) |
| `idle_level` | `10` | brightness when idle, in percent |
| `idle_fade_seconds` | `2` | fade into idle |
| `wake_fade_seconds` | `0.4` | fade back from idle |
| `poll_seconds` | `5` | how often to read the light while following it |
| `idle_poll_seconds` | `60` | how often otherwise |
| `wifi_check_seconds` | `60` | how often to check the room |
| `confirm_checks` | `2` | checks in a row to enter or leave the room |

## Uninstall

```bash
systemctl --user disable --now roomlux
rm ~/.local/bin/roomlux ~/.config/systemd/user/roomlux.service
omarchy plugin disable scornflake.roomlux
rm -rf ~/.config/omarchy/plugins/scornflake.roomlux ~/.config/roomlux \
  ~/.cache/roomlux ~/.local/state/roomlux
```

## Licence

MIT
