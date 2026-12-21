# ARGBfy

ARGBfy controls RGB and ARGB lighting on Linux and Windows. It has a CLI, a background daemon, a desktop GUI, and a tray icon on Linux. It supports 53 drivers, 1,213 USB device IDs, and 81 built-in profiles.

## What ARGBfy Does Differently

ARGBfy uses the OpenRGB source code as a protocol reference. It adds these behaviors:

- **It finds controllers that appear after startup.** At login, the daemon can start before Linux gives you access to `/dev/hidraw*`. The daemon checks every 2 seconds. When a controller appears, becomes accessible, or reconnects, the daemon detects it and applies your lighting again. You do not set a detection delay.
- **It applies your lighting again after suspend.** Many controllers go back to the firmware effect after a resume. The daemon detects the resume and sends your last lighting again.
- **It dims hardware effects that have no brightness control.** The daemon renders these effects in software at the brightness that you set.
- **It renders effects that the hardware does not have.** Examples: Candle Flicker, Fireplace, Heartbeat, Starfield.
- **It identifies a device before it writes to it.** For example, the QMK driver does not send commands to a keyboard with stock VIA firmware.
- **It sends no data that you did not request.** ARGBfy has no telemetry. It checks for updates only when you ask.

## Components

ARGBfy is a Rust workspace with three crates:

| Crate | Binary | Function |
|---|---|---|
| `crates/argbfy-core` | (library) | Drivers, transports, color math, profiles, configuration, daemon IPC, hotplug watcher, and updater. |
| `crates/argbfy-cli` | `argbfy` | CLI and daemon. The daemon keeps the controllers open for the CLI, GUI, and tray. |
| `crates/argbfy-gui` | `argbfy-gui` | Desktop window with Lighting, Profiles, Devices and Zones, Settings, and About tabs. On Linux it also runs the tray icon. |

## Supported Controllers

Run `argbfy drivers` to see the full list of devices.

| Transport | Drivers | Devices |
|---|---|---|
| USB HID (23) | `asus-aura-usb`, `asus-rog-peripherals`, `corsair-lighting-node`, `corsair-hydro-platinum`, `corsair-icue-link`, `nzxt-hue2`, `nzxt-kraken2`, `nzxt-smart-device-v1`, `msi-mystic-light`, `gigabyte-rgb-fusion2`, `asrock-polychrome-usb`, `lianli-uni-hub`, `coolermaster-argb`, `thermaltake-evga`, `razer-chroma`, `qmk-openrgb`, `logitech-hidpp`, `steelseries`, `hyperx`, `wooting`, `nollie-hid`, `drgb-hid`, `hid-lamparray` | Motherboards, ARGB hubs, fans, AIO coolers, cases, keyboards, mice, headsets, and HID LampArray devices. |
| Network (15) | `wled-http`, `e131-sacn`, `ddp-udp`, `artnet-dmx`, `govee-lan`, `wiz-udp`, `twinkly-xled`, `philips-hue`, `nanoleaf`, `lifx`, `yeelight`, `tplink-kasa`, `elgato`, `home-assistant-mqtt`, `openrgb-sdk-bridge` | LED strips, smart lights, and controllers in an OpenRGB SDK server. You add each endpoint in `config.toml` or in Settings. |
| USB serial (2) | `serial-adalight`, `serial-tpm2` | Arduino, ESP, and RP2040 LED strips. |
| Linux sysfs (1) | `linux-sysfs-leds` | RGB LEDs in `/sys/class/leds`, for example laptop keyboards. |
| SMBus/I2C (12, opt-in) | `ene-smbus`, `corsair-dram-smbus`, `crucial-dram-smbus`, `kingston-fury-smbus`, `asrock-polychrome-smbus`, `asus-gpu-i2c`, `gigabyte-gpu-i2c`, `msi-gpu-i2c`, `evga-gpu-i2c`, `sapphire-gpu-i2c`, `palit-gpu-i2c`, `zotac-gpu-i2c` | RGB memory and graphics cards. Linux uses `/dev/i2c-*`. Windows uses PawnIO. This transport is off until you set `smbus_enabled = true`. |

ARGBfy has no driver for the Corsair Commander Core and Commander Core XT. These devices need a protocol that ARGBfy does not have yet.

## Install

### Linux

Download the package for your distribution and architecture from [GitHub Releases](https://github.com/jahkd/ARGBfy/releases).

| Format | x86_64 | aarch64 | armv7 |
|---|---|---|---|
| Debian, Ubuntu, Mint, Raspberry Pi OS | `argbfy_<version>_amd64.deb` | `argbfy_<version>_arm64.deb` | `argbfy_<version>_armhf.deb` |
| Fedora, RHEL, openSUSE | `argbfy-<version>-1.x86_64.rpm` | `argbfy-<version>-1.aarch64.rpm` | `argbfy-<version>-1.armv7hl.rpm` |
| AppImage | `argbfy-<version>-linux-x86_64.AppImage` | `argbfy-<version>-linux-aarch64.AppImage` | When available |
| Archive (Arch, other distributions) | `argbfy-linux-x86_64.tar.gz` | `argbfy-linux-aarch64.tar.gz` | `argbfy-linux-armv7.tar.gz` |

```bash
# Debian, Ubuntu
sudo apt install ./argbfy_1.2.0_amd64.deb

# Fedora, RHEL
sudo dnf install ./argbfy-1.2.0-1.x86_64.rpm

# Archive
tar -xzf argbfy-linux-x86_64.tar.gz
install -Dm755 argbfy ~/.local/bin/argbfy
install -Dm755 argbfy-gui ~/.local/bin/argbfy-gui
```

The `.deb` and `.rpm` packages install the binaries in `/usr/bin`, the udev rules, a systemd user service, a desktop entry, and icons. The package reloads the udev rules during installation.

To run the AppImage:

```bash
chmod +x argbfy-1.2.0-linux-x86_64.AppImage
./argbfy-1.2.0-linux-x86_64.AppImage             # opens the GUI
./argbfy-1.2.0-linux-x86_64.AppImage --cli list  # runs the CLI
```

### Windows

| Format | x86_64 | aarch64 | x86 (32-bit) |
|---|---|---|---|
| Setup | `argbfy-<version>-windows-x86_64-setup.exe` | `argbfy-<version>-windows-aarch64-setup.exe` | `argbfy-<version>-windows-i686-setup.exe` |
| Archive | `argbfy-windows-x86_64.zip` | `argbfy-windows-aarch64.zip` | `argbfy-windows-i686.zip` |

- Setup installs ARGBfy for the current user in `%LOCALAPPDATA%\ARGBfy`. You do not need administrator rights.
- Select **Start the ARGBfy daemon at login** in Setup to apply your startup profile each time you log in.
- `argbfy.exe` is a console program. `argbfy-gui.exe` opens no console window.
- Check each download against its `.sha256` file or `SHA256SUMS.txt`.

### Build from Source

```bash
# Debian, Ubuntu
sudo apt-get install -y libudev-dev pkg-config libxkbcommon-dev libwayland-dev libgtk-3-dev

cargo build --release --workspace
install -Dm755 target/release/argbfy ~/.local/bin/argbfy
install -Dm755 target/release/argbfy-gui ~/.local/bin/argbfy-gui
```

## Set Up on Linux

### 1. Give Your User Access to the Controllers

The packages install the udev rules for you. For an archive or a source build, install the rules:

```bash
argbfy udev | sudo tee /etc/udev/rules.d/60-argbfy.rules >/dev/null
sudo udevadm control --reload-rules
sudo udevadm trigger
```

The rules give access to the user at the local seat (`TAG+="uaccess"`). You do not run ARGBfy as `root`.

### 2. Start the Daemon at Login

With a `.deb` or `.rpm` package:

```bash
systemctl --user enable --now argbfy.service
```

With an archive or a source build:

```bash
mkdir -p ~/.config/systemd/user
argbfy systemd > ~/.config/systemd/user/argbfy.service
systemctl --user daemon-reload
systemctl --user enable --now argbfy.service
```

The daemon applies the startup profile (`startup_profile` in `config.toml`) when it finds your controllers. If a controller is not accessible at login, the daemon applies the profile when the controller becomes accessible.

## CLI

```bash
argbfy list                      # Show the detected controllers
argbfy info 0                    # Show the zones, modes, and firmware of controller 0
argbfy color "#00D4FF" -l 40     # Set one color at 40% luminosity
argbfy apply cyberpunk -l 50     # Apply a profile at 50% luminosity
argbfy apply "Dark Zero"         # Turn all LEDs off. Your luminosity setting stays.
argbfy apply "Candle Flicker"    # Start a software effect (the daemon must run)
argbfy mode Rainbow              # Start the hardware Rainbow effect
argbfy zone resize 0 1 60        # Set header 1 of controller 0 to 60 LEDs
argbfy profiles                  # List the profiles by category
argbfy profiles --category neon  # List one category
argbfy profile init              # Install the missing built-in profiles
argbfy version                   # Show the version, commit, and build date
argbfy upgrade --check           # Check for a new release. Install nothing.
argbfy upgrade                   # Install a new release after you confirm
```

Add `--direct` to use the controllers without the daemon. Software effects and software dimming need the daemon.

## Profiles

ARGBfy has 81 built-in profiles in six categories:

| Category | Profiles | Examples |
|---|---|---|
| Essentials | 8 | Dark Zero, Warm White 2700K, Daylight 6500K |
| Solids & Accents | 16 | Crimson, Teal, Pastel Mint |
| Ambient & Workspace | 8 | Focus Cool, Reading Nook |
| Neon & Synth | 14 | Cyberpunk, Miami Nights, Pride |
| Nature & Sky | 14 | Northern Lights, Ocean Depth, Ember |
| Hardware Effects | 21 | Rainbow, Breathing Red, Candle Flicker, Heartbeat |

Profiles that you save go in the Custom category.

- The daemon installs new built-in profiles in `~/.config/argbfy/profiles/` when it starts. It does not change profiles that are already there.
- The Hardware Effects category has hardware effects and software effects. A software effect works on each controller that has a Direct mode.

## GUI and Tray

- `argbfy-gui` opens the window. Only one window runs at a time. On Linux it also starts the tray icon.
- `argbfy-gui --minimized` on Linux starts only the tray icon. On Windows it starts the daemon in the background and opens no window.
- The About tab shows the version and the supported controllers. **Check for Updates** asks before it installs.

## Update ARGBfy

- **GUI:** Open the About tab and click **Check for Updates**. Read the release notes. Click **Install & Upgrade**.
- **CLI:** Run `argbfy upgrade`.

The updater replaces the binaries in the folder of the program that runs. It checks the download against `SHA256SUMS`. A mismatch stops the update. On Linux it restarts `argbfy.service`.

The updater does not change a package-managed installation (`/usr/bin`) or an AppImage. For these, install the new `.deb`, `.rpm`, or AppImage.

## Troubleshooting

| Problem | Solution |
|---|---|
| `argbfy list` shows no controllers | Install the udev rules (see "Set Up on Linux"). Then disconnect and connect the device, or run `sudo udevadm trigger`. |
| The daemon log shows "cannot open yet" | The daemon waits for access and tries again every 2 seconds. If the message continues, install the udev rules. |
| Lighting is wrong after a reboot | Run `systemctl --user status argbfy.service`. If the status shows `disabled`, run `systemctl --user enable --now argbfy.service`. |
| A hardware effect does not dim | The daemon dims effects in software. With `--direct`, no daemon runs, so it cannot dim them. |
| The daemon does not respond | Run `journalctl --user -u argbfy.service`. Use `--direct` to bypass the daemon. |

## Documentation

- [Rules for Contributors and Agents](AGENTS.md)
- [Development and Architecture](docs/DEVELOPMENT.md)
- [Add a Controller](docs/ADDING_CONTROLLERS.md)
- [Contributing](CONTRIBUTING.md)
- [Security Policy](SECURITY.md)
- [Changelog](CHANGELOG.md)
- [Code of Conduct](CODE_OF_CONDUCT.md)
