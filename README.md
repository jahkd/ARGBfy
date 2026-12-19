# ARGBfy

Standalone, open-source multi-vendor RGB/ARGB hardware controller for Linux with perceptual luminosity control, 19 built-in lighting profiles, a Unix-socket daemon, a native desktop GUI, and a GNOME top-bar tray icon.

## About

- **Author:** Jahanzaib Durrani (<me@jahanzaibdurrani.com>)
- **Repository:** <https://github.com/jahkd/ARGBfy>
- **License:** MIT
- **Privacy & Offline-first:** 100% local embedded UI assets (icons & fonts). ARGBfy never phones home on startup; GitHub Releases is contacted **only** when you explicitly click **Check for Updates** in the GUI or run \`argbfy upgrade\` on the CLI.

## Architecture Overview

ARGBfy is a Rust Cargo workspace with three crates:

| Crate | Binary / Role |
|---|---|
| \`crates/argbfy-core\` | Core color math (perceptual gamma 2.2 & linear luminosity), 9 vendor drivers, mock HID transport, profile engine, TOML config, Unix-socket IPC types, and on-demand GitHub Releases updater. |
| \`crates/argbfy-cli\` | \`argbfy\` CLI and local Unix-socket daemon (\`/run/user/$UID/argbfy.sock\`) that holds HID handles cleanly across CLI/GUI/tray calls. |
| \`crates/argbfy-gui\` | \`argbfy-gui\` native \`eframe\`/\`egui\` desktop studio (Lighting Studio, Profiles, Devices & Zones, Settings & System, About ARGBfy) + \`ksni\` GNOME StatusNotifier tray icon (\`--minimized\`). |

## Supported Controllers

| Vendor | Driver ID | Protocol | Notes |
|---|---|---|---|
| **ASUS** | \`asus-aura-usb\` | Aura USB HID (0xEC 65-byte reports) | Gen1/Gen2 Mainboards (\`0b05:19af\`, \`18f3\`, \`1939\`, \`1aa6\`, \`1bed\`) & Addressable Controllers (\`1867\`, \`1872\`, \`18a3\`, \`18a5\`). Filters strictly to usage page \`0xFF72\` / usage \`0x00A1\`. |
| **Corsair** | \`corsair-lighting\` | Corsair 64-byte HID planar RGB | Lighting Node Pro, Commander Pro, Lighting Node Core. |
| **NZXT** | \`nzxt-hue2\` | NZXT Hue 2 64-byte GRB HID | Hue 2, Smart Device V2, RGB & Fan Controller. |
| **MSI** | \`msi-mystic-light\` | Mystic Light 185-byte HID feature reports | Mystic Light USB mainboard controllers. |
| **Gigabyte** | \`gigabyte-rgb-fusion2\` | IT8297 64-byte HID feature reports | RGB Fusion 2.0 mainboards (D_LED1/D_LED2 + fixed zones). |
| **Lian Li** | \`lianli-uni-hub\` | Uni Hub 64-byte RBG HID reports | Uni Fan SL/AL/SL-INF controllers. |
| **Cooler Master** | \`coolermaster-argb\` | Cooler Master 65-byte HID reports | ARGB Gen1/Gen2 controllers. |
| **Razer** | \`razer-chroma\` | Razer 90-byte HID feature reports + XOR CRC | Chroma Addressable RGB Controller. |
| **WLED** | \`wled-http\` | WLED JSON HTTP API | Networked ESP8266/ESP32 WLED strips (\`--wled <host>\` or \`config.toml\`). |

## Quick Start & Installation

### Build from Source

\`\`\`bash
# Ubuntu / Debian build dependencies
sudo apt-get install -y libudev-dev pkg-config libxkbcommon-dev libwayland-dev libgtk-3-dev

cargo build --release --workspace
install -Dm755 target/release/argbfy ~/.local/bin/argbfy
install -Dm755 target/release/argbfy-gui ~/.local/bin/argbfy-gui
\`\`\`

### Linux udev Rules (No Root Required)

\`\`\`bash
argbfy udev | sudo tee /etc/udev/rules.d/60-argbfy.rules >/dev/null
sudo udevadm control --reload-rules && sudo udevadm trigger
\`\`\`

### Systemd User Service (Daemon)

\`\`\`bash
mkdir -p ~/.config/systemd/user
argbfy systemd > ~/.config/systemd/user/argbfy.service
systemctl --user daemon-reload
systemctl --user enable --now argbfy.service
\`\`\`

## CLI Usage

\`\`\`bash
argbfy list                               # Detect connected controllers
argbfy info 0                             # Show zones, modes, firmware
argbfy color "#00D4FF" -l 40              # Solid color at 40% perceptual luminosity
argbfy apply cyberpunk -l 50              # Apply built-in/saved profile at 50%
argbfy apply "Dark Zero"                  # Turn LEDs off (preserves active luminosity)
argbfy mode Rainbow                       # Switch to native hardware Rainbow mode
argbfy zone resize 0 1 60                 # Resize ARGB Header 1 to 60 LEDs (saved to config.toml)
argbfy version                            # Print version, git commit, and build date
argbfy upgrade --check                    # Check GitHub Releases without installing
argbfy upgrade                            # Interactive confirm-before-upgrade
\`\`\`

## Desktop GUI & Tray

- \`argbfy-gui\` — Opens the desktop utility window (single-instance) and ensures the top-bar tray icon is running.
- \`argbfy-gui --minimized\` — Runs only the lightweight top-bar tray icon (ideal for login autostart).
- **About ARGBfy tab** — Displays embedded version, git commit, build date, supported controller families, and an on-demand **Check for Updates** button with an explicit confirmation prompt before downloading or replacing binaries.

## Upgrading

- **In-app:** Open **About ARGBfy** -> **Check for Updates** -> review the version and release notes -> click **Install & Upgrade**.
- **CLI:** Run \`argbfy upgrade\`. Archives are verified against \`SHA256SUMS\` when attached (failing closed on mismatch), atomically installed into \`~/.local/bin/\`, and \`argbfy.service\` is restarted automatically.

## Troubleshooting

- **Permission denied on \`/dev/hidraw*\`:** Install the udev rules above and unplug/replug or run \`sudo udevadm trigger\`.
- **Luminosity slider has no effect on Rainbow / motherboard-default:** Native hardware-animated modes on ASUS Aura (and similar boards) run in controller firmware without a hardware brightness register. Switch to any Direct Solid or Gradient profile for full 0–100% perceptual dimming.
- **Daemon not responding:** Check \`systemctl --user status argbfy.service\` or pass \`--direct\` to bypass the daemon.

## Documentation

- [Adding New Controllers](docs/ADDING_CONTROLLERS.md)
- [Development & Architecture Guide](docs/DEVELOPMENT.md)
- [Contributor & AI Agent Conventions](AGENTS.md)
- [Contributing Guide](CONTRIBUTING.md)
- [Security Policy](SECURITY.md)
- [Changelog](CHANGELOG.md)
- [Code of Conduct](CODE_OF_CONDUCT.md)
