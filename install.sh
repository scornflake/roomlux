#!/usr/bin/env bash
# Build roomlux, install the binary and user service, put the bar widget in place,
# and (re)start it. Works from a clone anywhere, or from the plugin folder that
# `omarchy plugin add` made.
set -euo pipefail

PLUGIN_ID=scornflake.roomlux
SRC=$(dirname "$(realpath "$0")")
PLUGIN_DIR=~/.config/omarchy/plugins/$PLUGIN_ID
TARGET_DIR=${CARGO_TARGET_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/roomlux/target}
STAMP=${XDG_STATE_HOME:-$HOME/.local/state}/roomlux/widget.sha256

missing=()
for cmd in cargo brightnessctl nmcli systemctl; do
  command -v "$cmd" >/dev/null || missing+=("$cmd")
done
if (( ${#missing[@]} )); then
  echo "Missing: ${missing[*]}" >&2
  echo "Install them first. cargo comes with rustup; brightnessctl and nmcli come in the brightnessctl and networkmanager packages." >&2
  exit 1
fi

# The build stays out of the plugin folder, so the shell doesn't watch it churn.
cargo build --release --locked --manifest-path "$SRC/service/Cargo.toml" --target-dir "$TARGET_DIR"
install -Dm755 "$TARGET_DIR/release/roomlux" ~/.local/bin/roomlux
install -Dm644 "$SRC/service/roomlux.service" ~/.config/systemd/user/roomlux.service
systemctl --user daemon-reload

# Bar widget (Omarchy shell plugin)
if [[ -d ~/.config/omarchy ]]; then
  in_place=0
  [[ -d $PLUGIN_DIR && $(realpath "$PLUGIN_DIR") == "$SRC" ]] && in_place=1

  hash=$(cd "$SRC" && cat manifest.json ./*.qml i18n/*.json | sha256sum | cut -d' ' -f1)
  changed=0
  if [[ -f $STAMP ]]; then
    [[ $(<"$STAMP") != "$hash" ]] && changed=1
  elif (( ! in_place )) && [[ -d $PLUGIN_DIR ]]; then
    changed=1
  fi

  if (( in_place )); then
    : # omarchy plugin add/update keeps these files
  elif [[ -d $PLUGIN_DIR/.git ]]; then
    echo "The widget came from 'omarchy plugin add', so it's left alone; update it with: omarchy plugin update $PLUGIN_ID"
    changed=0
  else
    rm -rf "$PLUGIN_DIR"
    mkdir -p "$PLUGIN_DIR/i18n"
    cp "$SRC"/manifest.json "$SRC"/*.qml "$PLUGIN_DIR"/
    cp "$SRC"/i18n/*.json "$PLUGIN_DIR"/i18n/
  fi
  mkdir -p "$(dirname "$STAMP")"
  echo "$hash" >"$STAMP"

  if command -v omarchy >/dev/null; then
    enabled=$(omarchy-shell shell listPlugins 2>/dev/null |
      jq -r --arg id "$PLUGIN_ID" '.[] | select(.id == $id) | .enabled' 2>/dev/null || true)
    if [[ $enabled == true ]]; then
      if (( changed )); then
        # The shell's hot reload can rebuild the widget from its cached copy of the
        # old code, so restart it to be sure the new code runs.
        omarchy restart shell >/dev/null 2>&1 || echo "Restart the shell to load the new widget: omarchy restart shell"
      fi
    else
      omarchy-shell shell rescanPlugins >/dev/null 2>&1 || true
      omarchy bar put "$PLUGIN_ID" --section right >/dev/null 2>&1 ||
        echo "Put the widget on the bar with: omarchy bar put $PLUGIN_ID --section right"
    fi
  fi
fi

systemctl --user enable roomlux.service >/dev/null
systemctl --user restart roomlux.service

if [[ -d ~/.config/omarchy ]]; then
  echo "Installed. Click the light bulb in the bar, then the gear, to choose the light sensor and calibrate."
else
  echo "Installed. Check with: roomlux status (the README lists the setup commands)"
fi
