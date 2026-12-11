#!/usr/bin/env bash
# Build roomlux, install the binary, user service and Omarchy bar widget, and (re)start it.
set -euo pipefail
cd "$(dirname "$0")"

PLUGIN_ID=scornflake.roomlux

missing=()
for cmd in cargo brightnessctl nmcli systemctl; do
  command -v "$cmd" >/dev/null || missing+=("$cmd")
done
if (( ${#missing[@]} )); then
  echo "Missing: ${missing[*]}" >&2
  echo "Install them first (cargo comes with rustup; on Arch: pacman -S rustup brightnessctl networkmanager)." >&2
  exit 1
fi

cargo build --release
install -Dm755 target/release/roomlux ~/.local/bin/roomlux
install -Dm644 contrib/roomlux.service ~/.config/systemd/user/roomlux.service
systemctl --user daemon-reload

# Bar widget (Omarchy shell plugin); the shell reloads it when the files change
if [[ -d ~/.config/omarchy ]]; then
  mkdir -p ~/.config/omarchy/plugins
  updating=0
  [[ -d ~/.config/omarchy/plugins/"$PLUGIN_ID" ]] && updating=1
  rm -rf ~/.config/omarchy/plugins/"$PLUGIN_ID"
  cp -r widget/"$PLUGIN_ID" ~/.config/omarchy/plugins/
  if command -v omarchy >/dev/null; then
    if (( updating )); then
      # The shell's hot reload can rebuild the widget from its cached copy of the old
      # code, so restart it to be sure the new code runs.
      omarchy restart shell >/dev/null 2>&1 || echo "Restart the shell to load the new widget: omarchy restart shell"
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
