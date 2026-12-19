# ARGBfy

Open-source RGB/ARGB controller for Linux and Windows. Provides a CLI, a local daemon, a desktop GUI, and a GNOME top-bar tray icon on Linux, with perceptual luminosity control and 41 built-in profiles in six categories.

## Architecture Overview

ARGBfy is a Rust Cargo workspace with three crates:

| Crate | Binary / Role |
|---|---|
| `crates/argbfy-core` | Color math (perceptual gamma 2.2 and linear luminosity), 50 controller drivers across 7 transports (HID, HTTP, UDP, TCP, Serial, Sysfs, SMBus/I2C), plus optional OpenRGB SDK v6 server/bridge with deterministic mocks, profiles, TOML config, IPC types (Unix socket on Linux, `127.0.0.1:47391` on Windows), and the GitHub Releases updater. |
| `crates/argbfy-cli` | `argbfy` console CLI and local daemon that keeps HID handles open across CLI, GUI, and tray calls (`$XDG_RUNTIME_DIR/argbfy.sock` on Linux, `127.0.0.1:47391` on Windows). |
| `crates/argbfy-gui` | `argbfy-gui` `eframe`/`egui` desktop app with Lighting, Profiles, Devices & Zones, Settings & System, and About tabs. On Linux it also provides the `ksni` StatusNotifier tray icon (`--minimized`). On Windows it opens no console window. |

## Supported Controllers

ARGBfy ships **50 built-in drivers** and **1,219 verified USB VID:PIDs** across seven transports (`USB HID`, `HTTP`, `UDP`, `TCP`, `Serial`, Linux `Sysfs`, and opt-in `SMBus/I2C` via Linux `i2c-dev` or Windows `PawnIO`). Run `argbfy drivers` for the full device table.

| Transport | Drivers | Coverage |
|---|---|---|
| **USB HID (20)** | `asus-aura-usb`, `asus-rog-peripherals`, `corsair-lighting`, `corsair-icue-link`, `nzxt-hue2`, `msi-mystic-light`, `gigabyte-rgb-fusion2`, `asrock-polychrome-usb`, `lianli-uni-hub`, `coolermaster-argb`, `thermaltake-evga`, `razer-chroma`, `qmk-openrgb`, `logitech-hidpp`, `steelseries`, `hyperx`, `wooting`, `nollie-hid`, `drgb-hid`, `hid-lamparray` | Motherboards, ARGB hubs, fans, AIO coolers, cases, Strimer cables, QMK/VIA/Keychron/Wooting keyboards, Logitech G, SteelSeries, HyperX, ASUS ROG, Razer Chroma peripherals, and USB-IF HID LampArray (`0x0059`). |
| **Network, Smart Lighting & Bridge (15)** | `wled-http`, `e131-sacn`, `ddp-udp`, `artnet-dmx`, `govee-lan`, `wiz-udp`, `twinkly-xled`, `philips-hue`, `nanoleaf`, `lifx`, `yeelight`, `tplink-kasa`, `elgato`, `home-assistant-mqtt`, `openrgb-sdk-bridge` | WLED, E1.31, DDP, Art-Net 4, Govee, WiZ, Twinkly, Philips Hue, Nanoleaf, LIFX, Yeelight, TP-Link Kasa, Elgato, Home Assistant MQTT (Matter/Thread/Zigbee), and optional OpenRGB SDK v6 server/bridge (port 6742). |
| **USB-Serial (2)** | `serial-adalight`, `serial-tpm2` | Adalight and TPM2 Arduino/ESP/RP2040 LED strips. Configured in `config.toml`. |
| **Linux Sysfs (1)** | `linux-sysfs-leds` | Standard `/sys/class/leds` multicolor/RGB devices (laptop keyboards, handhelds, kernel LEDs). |
| **SMBus / I2C (12, opt-in)** | `ene-smbus`, `corsair-dram-smbus`, `crucial-dram-smbus`, `kingston-fury-smbus`, `asrock-polychrome-smbus`, `asus-gpu-i2c`, `gigabyte-gpu-i2c`, `msi-gpu-i2c`, `evga-gpu-i2c`, `sapphire-gpu-i2c`, `palit-gpu-i2c`, `zotac-gpu-i2c` | DDR4/DDR5 RGB DRAM, ASRock Polychrome SMBus boards, and ASUS/Gigabyte/MSI/EVGA/Sapphire/Palit/Gainward/Zotac GPUs via Linux `/dev/i2c-*` or Windows `PawnIO` (no WinRing0). Off by default (`smbus_enabled = true`). |

## Quick Start & Installation

### Install on Linux

Download the package for your architecture from [GitHub Releases](https://github.com/jahkd/ARGBfy/releases):

| Format | x86_64 | aarch64 |
|---|---|---|
| Debian / Ubuntu | `argbfy_<version>_amd64.deb` | `argbfy_<version>_arm64.deb` |
| Fedora / RHEL / openSUSE | `argbfy-<version>-1.x86_64.rpm` | `argbfy-<version>-1.aarch64.rpm` |
| AppImage (portable) | `argbfy-<version>-linux-x86_64.AppImage` | `argbfy-<version>-linux-aarch64.AppImage` |
| Portable archive | `argbfy-linux-x86_64.tar.gz` | `argbfy-linux-aarch64.tar.gz` |

```bash
# Debian / Ubuntu
sudo apt install ./argbfy_1.1.2_amd64.deb

# Fedora / RHEL
sudo dnf install ./argbfy-1.1.2-1.x86_64.rpm

# AppImage
chmod +x argbfy-1.1.2-linux-x86_64.AppImage
./argbfy-1.1.2-linux-x86_64.AppImage            # opens the GUI
./argbfy-1.1.2-linux-x86_64.AppImage --cli list # runs the CLI

# Portable archive
tar -xzf argbfy-linux-x86_64.tar.gz
install -Dm755 argbfy ~/.local/bin/argbfy
install -Dm755 argbfy-gui ~/.local/bin/argbfy-gui
```

The `.deb` and `.rpm` packages install `/usr/bin/argbfy`, `/usr/bin/argbfy-gui`, `/usr/lib/udev/rules.d/60-argbfy.rules`, `/usr/lib/systemd/user/argbfy.service`, the desktop entry, and hicolor icons.

### Install on Windows

| Format | x86_64 | aarch64 |
|---|---|---|
| Setup installer | `argbfy-<version>-windows-x86_64-setup.exe` | `argbfy-<version>-windows-aarch64-setup.exe` |
| Portable archive | `argbfy-windows-x86_64.zip` | `argbfy-windows-aarch64.zip` |

- The Setup installer installs per-user into `%LOCALAPPDATA%\ARGBfy`, creates a Start Menu shortcut for `ARGBfy` (`argbfy-gui.exe`), offers optional Desktop shortcut and "Launch ARGBfy at Windows startup" options, can add `argbfy.exe` to the user `PATH`, and includes an uninstaller.
- `argbfy.exe` is a console application for PowerShell, Windows Terminal, and CMD. `argbfy-gui.exe` is a window-only app and does not open a console window.
- Verify downloads with the matching `.sha256` file or `SHA256SUMS.txt`.

### Build from Source

```bash
# Ubuntu / Debian build dependencies
sudo apt-get install -y libudev-dev pkg-config libxkbcommon-dev libwayland-dev libgtk-3-dev

cargo build --release --workspace
install -Dm755 target/release/argbfy ~/.local/bin/argbfy
install -Dm755 target/release/argbfy-gui ~/.local/bin/argbfy-gui
```

### Linux udev Rules (No Root Required)

```bash
argbfy udev | sudo tee /etc/udev/rules.d/60-argbfy.rules >/dev/null
sudo udevadm control --reload-rules && sudo udevadm trigger
```

### Systemd User Service (Daemon)

```bash
mkdir -p ~/.config/systemd/user
argbfy systemd > ~/.config/systemd/user/argbfy.service
systemctl --user daemon-reload
systemctl --user enable --now argbfy.service
```

## CLI Usage

```bash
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
argbfy profiles                           # List profiles grouped by category
argbfy profiles --category neon           # List one category
argbfy profile init                       # Install missing built-in profiles
```

## Profiles

41 built-in profiles in six categories: Essentials (5), Solids & Accents (7), Ambient & Workspace (6), Neon & Synth (8), Nature & Sky (7), and Hardware Effects (8). User-saved profiles go in Custom.

- The Profiles tab filters by category and searches names and descriptions, and shows profiles under category headers.
- `argbfy profiles` (or `argbfy profile list`) prints profiles grouped by category; `--category <name>` limits output to one group.
- The Linux tray lists profiles in one submenu per category under **Quick Profiles**.
- On daemon start, missing built-in profiles are written to `~/.config/argbfy/profiles/` and saved files with a missing or legacy category (`utility`, `gradient`, `animated`) get the current category. Existing profile contents are not overwritten.

## Desktop GUI & Tray

- `argbfy-gui`: opens the desktop utility window (single-instance). On Linux it also ensures the top-bar tray icon is running.
- `argbfy-gui --minimized`: on Linux, runs only the top-bar tray icon (for login autostart). On Windows there is no tray, so the window opens.
- On Windows, `argbfy-gui.exe` is window-only and never opens a console window; use `argbfy.exe` for CLI commands.
- **About tab**: shows version, git commit, build date, and supported controllers. **Check for Updates** queries GitHub Releases and asks for confirmation before installing.

## Upgrading

- **In-app:** Open **About ARGBfy** -> **Check for Updates** -> review the version and release notes -> click **Install & Upgrade**.
- **CLI:** Run `argbfy upgrade`. Archives are verified against `SHA256SUMS` when present (a mismatch aborts the upgrade) and installed atomically into `~/.local/bin/` on Linux (or `%LOCALAPPDATA%\ARGBfy\bin` on Windows), and `argbfy.service` is restarted automatically on Linux. The updater downloads the portable `.tar.gz` (Linux) or `.zip` (Windows) for the current OS and architecture.

## Troubleshooting

- **Permission denied on `/dev/hidraw*`:** Install the udev rules above and unplug/replug or run `sudo udevadm trigger`.
- **Luminosity on hardware effects:** hardware-animated modes on controllers without a hardware brightness register (such as ASUS Aura Rainbow) are rendered by the daemon in Direct mode and dimmed in software. 0% turns the LEDs off. With `--direct`, no daemon is running, so these modes cannot be dimmed.
- **Daemon not responding:** Check `systemctl --user status argbfy.service` or pass `--direct` to bypass the daemon.

## Documentation

- [Adding Controllers](docs/ADDING_CONTROLLERS.md)
- [Development & Architecture Guide](docs/DEVELOPMENT.md)
- [Contributor & AI Agent Conventions](AGENTS.md)
- [Contributing Guide](CONTRIBUTING.md)
- [Security Policy](SECURITY.md)
- [Changelog](CHANGELOG.md)
- [Code of Conduct](CODE_OF_CONDUCT.md)
