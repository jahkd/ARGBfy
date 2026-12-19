#!/usr/bin/env bash
# Install ARGBfy desktop integration: icons, application launcher, and login autostart (tray).
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
icons="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor"
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
autostart="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"
bin="${ARGBFY_GUI_BIN:-$HOME/.local/bin/argbfy-gui}"

install -Dm644 "$here/assets/icons/argbfy.svg" "$icons/scalable/apps/argbfy.svg"
for s in 32 48 64 128 256; do
  install -Dm644 "$here/assets/icons/argbfy-$s.png" "$icons/${s}x${s}/apps/argbfy.png"
done
install -Dm644 "$here/assets/icons/argbfy-symbolic.svg" "$icons/scalable/status/argbfy-symbolic.svg"
install -Dm644 "$here/assets/icons/argbfy-tray.svg" "$icons/scalable/status/argbfy-tray.svg"
for s in 16 22 24 32 48; do
  install -Dm644 "$here/assets/icons/argbfy-tray-$s.png" "$icons/${s}x${s}/status/argbfy-tray.png"
  install -Dm644 "$here/assets/icons/argbfy-tray-$s.png" "$icons/${s}x${s}/status/argbfy-symbolic.png"
done

mkdir -p "$apps" "$autostart"
cat > "$apps/argbfy.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=ARGBfy
GenericName=RGB / ARGB Controller
Comment=Configure RGB and ARGB lighting: colors, gradients, effects, profiles and luminosity
Exec=$bin --window
Icon=argbfy
Terminal=false
Categories=Utility;HardwareSettings;Settings;
Keywords=RGB;ARGB;LED;lighting;Aura;
StartupWMClass=argbfy
DESK

cat > "$autostart/argbfy-gui.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=ARGBfy Tray
Comment=ARGBfy status icon (starts minimized to the top bar)
Exec=$bin --minimized
Icon=argbfy
Terminal=false
NoDisplay=true
X-GNOME-Autostart-enabled=true
DESK

gtk-update-icon-cache -q -t -f "$icons" 2>/dev/null || true
update-desktop-database "$apps" 2>/dev/null || true
echo "Installed ARGBfy icons, launcher ($apps/argbfy.desktop) and autostart ($autostart/argbfy-gui.desktop)."
