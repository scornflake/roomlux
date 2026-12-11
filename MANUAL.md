# The roomlux manual

After [installing it](README.md#quick-start) there's a light bulb on the Omarchy bar, with the screen's
brightness next to it.

![The bulb on the bar](images/bar.png)

Click it to open the card. Right-click it to turn dimming on or off.

- [The card](#the-card)
- [Getting started](#getting-started)
- [The settings](#the-settings)
- [How it decides the brightness](#how-it-decides-the-brightness)
- [When something's wrong](#when-somethings-wrong)
- [Optional: Home Assistant as the light sensor](#optional-home-assistant-as-the-light-sensor)

## The card

![The card](images/card.png)

The card is for day to day:

- **Dim to the light** turns it on or off. Underneath, it says what's in charge right
  now: the light, you, or nothing.
- **Light** is the reading, on a meter. The shaded band runs from your dark point to
  your bright point.
- **Screen** is the brightness the screen is at, or heading to.
- **Screen in the light** and **Screen in the dark** are the two ends of the range.
  The light moves the screen between them. Neither slider can pass the other.
- **Fade time** is how long the screen takes to move when the light changes.

Everything you set once is behind the gear. Escape or the back arrow comes back.

## Getting started

Most laptops have an ambient light sensor, and roomlux uses it from the start.

**1. Check it's reading.** Open the gear, then **Sensor**. **This laptop** should be
selected, with a reading under it:

![The Sensor tab, reading the laptop's sensor](images/sensor-laptop.png)

If the laptop has more than one sensor, a **Which sensor** list appears; the first one
found is usually right. If it says there's no light sensor, the laptop doesn't have
one, or Linux can't see it (`roomlux als` lists what it can see). roomlux can [read
one from Home Assistant](#optional-home-assistant-as-the-light-sensor) instead.

**2. Tell it what dark and bright are.** Open **Levels**:

![The Levels tab](images/levels.png)

When the room is as dark as you'll use the laptop in, press **This is dark**. When
it's as bright as it gets (daylight, lights on), press **This is bright**. The
caption shows where the screen will sit for the light right now.

**3. Pick your two brightnesses** on the card: how bright you like the screen in the
light, and in the dark. That's it.

## The settings

### Sensor

Where the light comes from: **This laptop**, or [Home
Assistant](#optional-home-assistant-as-the-light-sensor). Also how often it's read:
**While following the light** (every 5 s), and **Otherwise** (off, out of the room or
idle: once a minute).

### Room

Only needed with a Home Assistant sensor: see [the room
check](#the-room-check).

### Levels

- **This is dark** and **This is bright** set the dark and bright points from the
  light right now.
- **Average the light over** smooths out flicker and passing clouds. A light switched
  on or off isn't averaged: it's followed within seconds.
- **Ignore changes smaller than** stops the screen creeping by a percent at a time.
- **Show the screen's level** puts the brightness next to the bulb. Off, the bar shows
  just the bulb:

  ![The bar with just the bulb](images/bar-no-level.png)

### Idle

![The Idle tab](images/idle.png)

**Dim when idle** turns the screen down when you step away, and fades it back when
you return: **After** how long without input, **Dim to** how far, and how quickly it
fades each way. Omarchy's stay-awake toggle, and apps that keep the screen on (a
playing video), hold it off. The screensaver and lock are Omarchy's, in its own
settings.

## How it decides the brightness

- At or below the dark point the screen is at **Screen in the dark**, and at or above
  the bright point at **Screen in the light**. In between it follows the light on a
  log scale, as eyes do.
- A light switched on or off (the light changing 3× or more, on two readings in a
  row) is followed within seconds. Smaller changes are averaged.
- With dimming off or no reading (or out of the room, with the room check on), the
  screen sits at **Screen in the light**. That starts at the brightness the screen
  had when roomlux was installed.
- If you set the brightness yourself (the brightness keys, or Omarchy's display
  slider), it's held until the light moves the screen's level by 10 points, or you
  change a setting. Omarchy's display slider shows the screen as it is, dimming
  included.

## When something's wrong

| The card says | Try |
|---|---|
| No ambient light sensor found | The laptop has none Linux can see: try [Home Assistant](#optional-home-assistant-as-the-light-sensor) |
| Waiting for a light reading | Give it a few seconds after starting, or check the Sensor tab |

`journalctl --user -u roomlux` shows what the service is doing, including each light
switch it notices.

## Optional: Home Assistant as the light sensor

For a laptop with no light sensor, in a house that has one. You'll need Home
Assistant on your network, ideally at an `https` address, and a sensor in it that
measures light in lux.

### Connecting

**1. Make a token.** In Home Assistant: your profile, **Security**, **Long-lived
access tokens**, **Create token**. Copy it.

**2. Connect.** Open the gear, then **Sensor**, and choose **Home Assistant**:

![The Sensor tab, set to Home Assistant, before a token is saved](images/ha-no-token.png)

- **Address**: your Home Assistant, like `https://homeassistant.local:8123`. It's
  saved when you press Enter or move on. Its certificate has to be one your system
  trusts: a public one such as Let's Encrypt, or your own added to the system's
  trust store.
- **Allow plain http** appears if the address starts with `http://`. Over plain http
  the token crosses your network unencrypted, so roomlux won't send it until you turn
  this on.
- **Access token**: paste it and press **Save**. It's kept in
  `~/.config/roomlux/ha-token`, readable only by you, and never shown again.

**3. Pick the sensor.** Press **Find sensors**. The list shows everything in Home
Assistant that measures light, with its reading. Choose the one in your room:

![Connected to a Home Assistant light sensor](images/ha.png)

**4. Calibrate**, as in [Getting started](#getting-started): **Levels**, then **This
is dark** and **This is bright**.

### The room check

The sensor stays in one room and the laptop doesn't. With the room check on, roomlux
follows that sensor only while the laptop is in its room, judged by the signal from
the room's Wi-Fi access point. Open **Room**:

![The Room tab, in the room](images/room-in.png)

- Turn on **Only in one room**.
- Choose the access point in that room. Each entry shows its networks, band, the end
  of its address and its signal. A 5 GHz one separates rooms better.
- Walk around with the card open and watch the dot. Inside the shaded band counts as
  in the room. Stand at the far edge of the room and press **The edge of the room is
  here**, or drag **In the room from**.
- **Check every** is how often to look at the Wi-Fi, and **Checks in a row to change
  room** stops a walk past the doorway from counting.

The card shows it too, with the signal:

![The card, in the room](images/card-room.png)

Leave the room and the tab says so:

![The Room tab, out of the room](images/room-out.png)

Out of the room, the screen sits at **Screen in the light**, and the card says why:

![The card, out of the room](images/card-away.png)

### If it doesn't connect

| The card says | Try |
|---|---|
| Can't reach Home Assistant: couldn't find its address | Check the address; try its IP address instead of `.local` |
| Can't reach Home Assistant: nothing answered | Home Assistant is down, or the port is wrong |
| Home Assistant didn't accept the token | Make a new token and save it again |
| No Home Assistant token saved | Paste the token and press **Save** |
| Home Assistant has no sensor.… | The sensor was renamed or removed: **Find sensors** again |
| Not in the room | Check the access point, then walk to the edge and press **The edge of the room is here** |
