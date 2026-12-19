# ARGBfy

Standalone, zero-OpenRGB-dependency **Rust RGB/ARGB hardware controller** with multi-vendor USB HID & network drivers, first-class perceptual luminosity control, 19 built-in profiles, zone persistence, and a local Unix socket daemon.

## Features

- **Completely independent from OpenRGB** — talks directly to USB HID (`hidraw`) and WLED HTTP controllers in pure Rust.
- **Multi-vendor driver registry** with strict HID usage-page filtering (e.g. ASUS `0b05:19af` narrowed to usage page `0xFF72` / usage `0x00A1` so auxiliary interfaces never hang):
  - **ASUS Aura USB** (`0x0B05`) — Mainboard Gen1/Gen2 (`0x18F3`, `0x1939`, `0x19AF`, `0x1AA6`, `0x1BED`) & Addressable controllers (`0x1867`, `0x1872`, `0x18A3`, `0x18A5`)
  - **Corsair** (`0x1B1C`) — Lighting Node Pro/Core & Commander Pro/Core XT (`0x0C0B`, `0x0C10`, `0x0C1A`, `0x0C22`, `0x0C32`)
  - **NZXT** (`0x1E71`) — Hue 2, Smart Device V2, RGB & Fan Controller (`0x2001`, `0x2006`, `0x2009`, `0x200B`, `0x200D`, `0x2011`)
  - **MSI Mystic Light USB** (`0x1462` / `0x0DB0`) — 185-byte HID feature-report mainboards
  - **Gigabyte RGB Fusion 2.0 USB** (`0x048D`) — IT8297 (`0x8297`) & IT5702 (`0x5702`)
  - **Lian Li Uni Hub** (`0x0CF2`) — SL / AL / SL-Infinity / SLv2 / ALv2 / Strimer (`0xA100`–`0xA105`)
  - **Cooler Master ARGB** (`0x2516`) — ARGB Gen2 / Small / Mini (`0x0129`, `0x0149`, `0x0173`)
  - **Razer Chroma** (`0x1532`) — Chroma Addressable RGB Controller (`0x0F1F`, 90-byte report + XOR CRC)
  - **WLED Network** — ESP8266/ESP32 Wi-Fi ARGB strips via HTTP JSON API (`/json/info`, `/json/state`)
- **First-class luminosity control (0–100%)** — gamma-aware perceptual scaling (`gamma = 2.2`, with `--linear` option) plus native hardware brightness when supported.
- **19 built-in profiles** saved as clean JSON in `~/.config/argbfy/profiles/`:
  - **Utility:** `Dark Zero`, `warm-white`, `cool-cyan`, `night-red`
  - **Gradients:** `aurora`, `cyberpunk`, `dracula`, `lava`, `matrix`, `nord`, `ocean`, `sunset`, `synthwave`, `vaporwave`
  - **Hardware Animated:** `motherboard-default`, `rainbow`, `spectrum-cycle`, `breathing-blue`, `gentle-transition`
- **Local daemon (`argbfy daemon`)** — holds HID handles on `$XDG_RUNTIME_DIR/argbfy.sock` so CLI invocations never contend for `/dev/hidraw*`, with automatic fallback to direct HID access when the daemon isn't running.

## Quick Start

```bash
# Build & install
cargo build --release
install -Dm755 target/release/argbfy ~/.local/bin/argbfy

# (Optional) Install udev rules for non-root HID access
argbfy udev | sudo tee /etc/udev/rules.d/60-argbfy.rules >/dev/null
sudo udevadm control --reload-rules && sudo udevadm trigger

# Detect hardware
argbfy list
argbfy info 0

# Resize ARGB headers (persisted to ~/.config/argbfy/config.toml)
argbfy zone resize 0 1 120
argbfy zone resize 0 2 120
argbfy zone resize 0 3 120

# Initialize all 19 built-in profile JSON files
argbfy profile init

# Apply profiles & control luminosity
argbfy apply cyberpunk --luminosity 40
argbfy lum warm-white 60 --save warm-white-dim
argbfy color "#00D4FF" --luminosity 50
argbfy apply "Dark Zero"

# Optional user systemd service for the daemon
argbfy systemd > ~/.config/systemd/user/argbfy.service
systemctl --user daemon-reload && systemctl --user enable --now argbfy.service
```

## License

MIT

## Desktop GUI & GNOME top-bar status icon

`argbfy-gui` adds a full desktop lighting utility plus a monochrome status icon in the Ubuntu GNOME top bar (StatusNotifierItem via Ubuntu's built-in AppIndicator support, on Wayland and X11).

- `argbfy-gui --minimized` runs only the lightweight tray loop (no window, no GPU usage) and is started at login by `~/.config/autostart/argbfy-gui.desktop`.
- `argbfy-gui` / `argbfy-gui --window` opens the desktop window (single instance: launching again raises the existing window) and makes sure the tray icon is running. Closing the window leaves the tray icon in the top bar.

Tray menu: **Open ARGBfy**, active profile / luminosity status, **Quick Profiles** (Dark Zero and motherboard-default first, then all built-in and custom profiles, with the active one checked), **Luminosity** (100%, 75%, 50%, 25%, 10%, 0% (Off)), **Lights Off (Dark Zero)**, **Reload Controllers**, **Quit**.

Desktop window tabs:

1. **Lighting Studio** — target all controllers, one controller, or one zone/header; Solid Color (RGB/HSV picker, hex input, quick swatches); Custom Gradient builder (2–6 stops, reorder, live preview bar, save as profile); Hardware Effects populated from the controller's real modes with an optional mode color (apply or save as profile).
2. **Profiles** — swatch grid of built-in and custom profiles with category filters (All / Utility / Gradients / Hardware Animated / Custom), Apply at the current luminosity, Set as Startup Profile, and Delete for custom profiles.
3. **Devices & Zones** — controller details (vendor, model, VID:PID, driver, firmware, HID path, total LEDs) and per-zone LED count resizing within each zone's min/max, with Apply & Save, plus Refresh / Rescan.
4. **Settings & System** — default luminosity and curve, startup profile (saved to `config.toml` and `argbfy.service`), WLED network endpoints, autostart-minimized-to-tray toggle, daemon status and udev rules viewer.

The sidebar shows a live connection badge (daemon vs direct HID), the controller count and the active profile. The header has a global luminosity slider (0–100%), a Perceptual gamma 2.2 / Linear toggle, and a Lights Off button. The GUI talks to the `argbfy` daemon over `$XDG_RUNTIME_DIR/argbfy.sock` and falls back to direct HID access if the daemon is not running.

### Install desktop integration

```bash
cargo build --release
install -Dm755 target/release/argbfy ~/.local/bin/argbfy
install -Dm755 target/release/argbfy-gui ~/.local/bin/argbfy-gui
./scripts/install-desktop.sh   # icons, app launcher, login autostart
argbfy-gui --minimized &
```
