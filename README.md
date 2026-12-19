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
