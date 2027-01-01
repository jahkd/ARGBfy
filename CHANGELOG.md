# Changelog

This file lists the notable changes in each ARGBfy release.
It uses the [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) format.
The version numbers follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.5.0] - 2027-01-02

### Added
- **Tray icon on Windows.** It has the same menu as on Linux. `argbfy-gui` starts it, and the login entry starts it too.
- **`argbfy dynamic-lighting <status|take|release>`** on Windows. It selects who controls the LEDs: ARGBfy or Windows Dynamic Lighting. The tray menu has the same switch.

### Fixed
- **Windows Dynamic Lighting and Armoury Crate replaced the lighting of ARGBfy.** Windows controlled the same mainboard LEDs through a second interface. ARGBfy now sets Dynamic Lighting to off for the controllers that it uses. It changes no other device. The uninstaller restores the setting.
- **Commands had no effect after another program or the firmware changed the mode of a controller.** Some drivers sent the software mode only at the start, so the controller ignored later colors. ARGBfy still reported a success. A lighting command now sends the mode again. This fix is for Linux and Windows, with and without the daemon. It applies to these drivers:
  - Mainboards, memory, and graphics cards: ASUS Aura, Gigabyte RGB Fusion 2, ENE SMBus, Kingston Fury, and GPU I2C.
  - Hubs and coolers: Cooler Master, Corsair Hydro Platinum, Corsair iCUE LINK, and Lian Li Uni Hub SL.
  - Peripherals: ASUS ROG, HyperX, Keychron, Logitech, QMK, Razer, SteelSeries, Wooting, and HID LampArray devices.
  - Network: Twinkly and the OpenRGB bridge.
  - Programs that use the OpenRGB SDK server of the daemon.
- **Setup did not close the ARGBfy window before an upgrade.**
- **The D-Bus library of the Linux tray had four security problems.** ARGBfy now uses `zbus` 5.19.3 and `zvariant` 5.15.3.

## [1.4.0] - 2026-12-22

### Added
- **Animated gradients.** Each gradient profile has an **Animate** checkbox on the Profiles tab. The colors move along the LEDs, and one cycle takes 6 seconds. The daemon must run.
- ARGBfy saves the setting in the profile. The tray, the CLI, and the startup profile also use it. If the profile is active, the LEDs change immediately.
- The gradient editor in the Lighting tab has the same checkbox for your own gradients.
- `argbfy profile animate <name> <on|off>` changes the setting from the command line.

- **RHEL 9 support.** The Linux packages now need glibc 2.34, not 2.35. They also run on Rocky Linux 9 and AlmaLinux 9.

### Changed
- The search box on the Profiles tab is easier to see. It is now above the categories.
- The tray uses less CPU time. It updates its menu only after a change, and it decodes its icons one time.
- ARGBfy makes the list of built-in profiles one time. The GUI, the tray, and the daemon read the profiles faster.
- The daemon applies a change immediately when an animation runs. Before, it waited up to 0.1 seconds.
- The programs are smaller.

### Upgrade Notes
- Update the CLI, the GUI, and the daemon together. A daemon of an older version does not know the new request.

## [1.3.0] - 2026-12-22

This release fixes the problems from a full audit of the program.

### Upgrade Notes
- **RGB memory and graphics cards on Linux:** the packages do not give access to I2C buses any more. If you use `smbus_enabled = true`, install the rules again with `argbfy udev --smbus`. See README.md.
- **Philips Hue and Nanoleaf:** older versions show the API key or the token in `argbfy list`. If you published this output, make a new key.
- **Windows:** update the CLI, the GUI, and the daemon together. The daemon refuses requests from older versions.
- **AppImage:** if you turned on autostart in an older version, turn it off and on again one time.
- **Zone sizes of MSI and Gigabyte mainboards:** set the sizes again. The zone list of these mainboards changed, so ARGBfy does not use the old values.
- **Supported devices:** the number of USB device IDs changes from 1,213 to 1,123. We removed the models whose packet format we did not find in a reference.

### Fixed: Effects and Profiles
- **Police Lights showed only red on fans.** The effect put red on the first half of the header and blue on the second half. A header has 120 LEDs by default, so the blue half was on LEDs that do not exist. All software effects now repeat their pattern every 12 LEDs. Each LED of Police Lights shows red and blue.
- **Rainbow, Wave, and Chase effects showed few colors on fans** for the same reason.
- **Built-in gradients did not show all colors on small fans.** The 31 gradients now repeat every 12 LEDs. ARGBfy updates your saved copies if you did not change them.
- **Flashes were lost.** Some flashes of Strobe, Heartbeat, and Police Lights were shorter than one frame.
- **ARGBfy dimmed a saved profile with a changed luminosity two times.**

### Fixed: Daemon
- **The daemon used too much CPU time.** It listed all USB devices every 2 seconds. On Linux it now lists them only after a change, and at least every 60 seconds.
- **Lighting of other controllers and zones was lost after a resume or a rescan.** The daemon remembered only the last action. It now remembers the lighting of each controller and each zone.
- **After an unplug, lighting could go to a different controller.**
- **One failed controller stopped the action for all later controllers.** The daemon now continues and returns a warning.
- **An offline network light blocked the daemon.** A controller that fails now waits up to 30 seconds before the next try. The daemon finds WLED, Twinkly, and OpenRGB endpoints that were offline at login.
- **A luminosity change turned all LEDs off** when no lighting was active.
- **The CLI and the GUI opened the hardware when the daemon was busy.** They now open it only when no daemon is present.
- **ARGBfy replaced a `config.toml` that it could not read with defaults.** It now makes a backup and shows a warning.
- `argbfy systemd` wrote a fixed profile into the unit. The unit now uses `startup_profile`.

### Fixed: Controllers
- **Many drivers sent packets that the devices do not accept.** These drivers now use the packet format of each model:
  - Motherboards, hubs, and coolers: MSI, Gigabyte, ASRock, Lian Li, NZXT, Cooler Master, Nollie, Corsair, and Thermaltake Riing.
  - Peripherals: Razer, Logitech, SteelSeries, HyperX, ASUS ROG, Wooting, DRGB, and QMK.
- **Safety:** the drivers identify a device before the first write when the protocol has a query. The MSI driver refuses the boards that OpenRGB marks as untested.
- **Graphics cards:** the drivers now use an exact list of 734 cards. They do not probe other cards or display buses.
- **WLED:** a solid color works after a gradient. Strips with more than 256 LEDs work.
- **LIFX:** bulbs come on again after Dark Zero.
- **Twinkly:** RGBW strings work. The login renews before it expires.
- **Kasa, Yeelight, and MQTT** report rejected commands and logins. Kasa light strips work.
- **OpenRGB bridge:** all LEDs of each remote device work, not only the first 16.
- **OpenRGB SDK server:** clients see the correct modes and device types. Single-LED and mode commands work.
- **Serial strips** use the correct baud rate and do not block the daemon.
- Saved zone sizes now apply to network and serial controllers.

### Fixed: GUI
- All hardware and daemon requests run on a separate thread, so the window does not freeze.
- The Windows light theme no longer makes the text unreadable.
- **Start on login** works on Windows and with an AppImage.
- The Lighting target follows its controller after a hotplug.
- The tray opens the window after an upgrade.
- Settings finds the udev rules of the packages.
- The GUI asks before it replaces a saved profile.

### Fixed: Packages
- **The Linux programs did not start on most distributions.** The x86_64 GUI needed glibc 2.43. All Linux programs now need glibc 2.35.
- **The Windows programs needed the Visual C++ runtime.** They no longer need it.
- The `.deb` and `.rpm` packages declare their dependencies.
- The Windows installer stops the daemon before it changes files. The uninstaller removes the `PATH` entry.
- The release has an AppImage for armv7.

### Security
- API keys and tokens do not appear in the device list, in errors, or in logs.
- On Windows, the daemon requires a token with each request, because all local accounts can open its port.
- The updater stops when a release has no checksum file. It replaces all binaries or none.
- The `zip` crate changes from 2.6.1 to 9.10.0. This fixes six published advisories.
- The release workflow uses a full commit ID for each action. Only the publish job can write to the repository.
- `Cargo.lock` is in the repository, and all builds use it.

### Added
- `argbfy stop` stops the daemon.
- `argbfy udev --smbus` and `argbfy udev --connected`.
- The Devices & Zones tab shows the devices that ARGBfy cannot open, and the commands that give access.
- Screen readers can read the names of the GUI controls.
- Keychron keyboards with stock firmware, more Logitech keyboards, and two Razer devices.
- `scripts/check.sh` runs the CI gates, CodeQL, and `cargo audit` on your computer.

### Removed
- The ZOTAC graphics card driver, because these cards save each color to flash memory.
- PawnIO support on Windows. It never found a device. SMBus and I2C need Linux.
- `SHA256SUMS.txt`. Use `SHA256SUMS`.

### Notes
- We tested the ASUS Aura USB driver on real hardware. Mock devices test the other drivers.

## [1.2.1] - 2026-12-22

### Fixed
- **The release build failed on Linux.** The release workflow set `CARGO_BUILD_TARGET` to an empty value for native builds. Cargo reads this variable and stops when it is empty. The workflow and `scripts/package-release.sh` now use `ARGBFY_TARGET`.
- **CI failed at checkout on pull requests.** The workflow now fetches the pull request ref before the checkout.

### Changed
- CI cancels an older run when a newer push arrives on the same branch or pull request.

### Notes
- Version 1.2.0 has no release, because its release build failed. We removed the `v1.2.0` tag. Version 1.2.1 contains all changes of 1.2.0.

## [1.2.0] - 2026-12-21

### Fixed
- **Controllers stayed undetected after a reboot.** A systemd user service can start before logind gives the `uaccess` ACL on `/dev/hidraw*`. The daemon got "Permission denied", found 0 controllers, and did not try again. The startup profile did not apply, so the LEDs stayed on the firmware effect. The new hotplug watcher (`argbfy_core::hotplug`) checks every 2 seconds. It detects the controller when it becomes accessible and applies the lighting again.
- **Lighting was lost after suspend or a USB reconnect.** The daemon now detects a resume and each change of USB, SMBus, serial, or sysfs devices. It applies the last lighting again.
- **Windows did not apply the startup profile at login.** The startup entry opened the window and did not start the daemon. `argbfy-gui --minimized` now starts `argbfy.exe daemon` in the background with no console window.
- **Saved zone sizes set other headers to 0 LEDs.** A resize saved 0 for each zone that you did not change. ARGBfy now saves the current size of the other zones.
- **Saved zone sizes did not survive a reboot on devices without a serial number.** The key contained the `/dev/hidrawN` path, which can change at each boot. The key is now `VID:PID` for these devices.
- **Duplicate controllers on Linux.** hidapi lists one entry for each HID usage, with the same path. Detection now opens each path one time only.
- **The QMK driver sent commands to keyboards with stock VIA firmware.** On stock VIA, command `0x09` saves to EEPROM. The driver sent it in each frame. The driver now requires a valid OpenRGB-QMK version reply before it writes.
- **Wrong protocol on some coolers.** The `corsair-lighting-node` driver claimed Hydro Platinum, Pro XT, and Elite coolers. The `nzxt-hue2` driver claimed the Kraken X2 and M2. New drivers now handle these devices.
- **One client could stop the daemon.** A client that connected and sent nothing blocked the daemon, the GUI, and the tray. Both sides of each connection now have timeouts.
- **A second daemon took the socket of the first daemon.** The daemon now stops with an error if another daemon answers.
- **`argbfy upgrade` changed the wrong file.** It wrote to `~/.local/bin`, but packages run `/usr/bin/argbfy`. The updater now replaces the binaries next to the running program. For a package or an AppImage, it tells you to install the new package.
- **The updater could pick the checksum file of a different archive.** It now uses only `<asset>.sha256` or `SHA256SUMS`.
- **ASUS Aura: old input reports caused wrong replies.** The driver now discards old reports before it reads the firmware and the configuration table.
- **ASUS Aura: overflow with 16 fixed LEDs.** The effect color mask used `1u16 << 16`.
- **Dark Zero in the GUI reset the luminosity** when no daemon ran.
- **The GUI kept an empty controller list** from a detection before the udev ACL was ready.
- **Profile names from IPC were not validated** in `find_profile_in`. On Windows, a name such as `C:x` could leave the profiles folder.
- **The next save replaced a bad `config.toml` with defaults.** ARGBfy now copies it to `config.toml.bak` first. It writes the file through a temporary file and sets mode `0600` on Unix.
- **OpenRGB SDK server and bridge:** they now limit color counts to the zone size and reject packets larger than 8 MiB. They recover from a poisoned lock. They reply to a controller index that is out of range. They follow the protocol version that the client asks for.
- **Serial strips:** `open` used to wait for the DCD line on some USB adapters. It no longer waits.
- **`argbfy drivers | head` panicked** on the closed pipe.
- **The RPM package did not reload the udev rules** during installation.

### Added
- Release builds for Linux armv7 (`.deb` armhf, `.rpm` armv7hl, `.tar.gz`) and Windows x86 32-bit (Setup and `.zip`). CI checks all six targets.
- 40 built-in profiles (81 in total), including color temperatures, pastels, flags, and nature gradients.
- Software effects for controllers that do not have them in hardware: Candle Flicker, Fireplace, Heartbeat, Comet Cyan, Starfield, and Police Lights. The daemon renders them in Direct mode.
- Drivers: `corsair-hydro-platinum` (13 coolers), `nzxt-kraken2` (Kraken X2 and M2), and `nzxt-smart-device-v1` (H500i and H700i cases). 53 drivers in total.
- `scripts/ste-lint.py`, a linter for ASD-STE100 text (MIT, from danyuchn/asd-ste100-skill).

### Changed
- All documentation, CLI help, and GUI text use ASD-STE100 Simplified Technical English.
- The Lian Li driver opens only the lighting interface.
- The Corsair Commander Core and Commander Core XT are no longer listed. They need a different protocol, which ARGBfy does not have yet.

### Notes
- The version fields for OpenRGB SDK clients older than protocol 4, and the list of accepted OpenRGB-QMK versions, come from the OpenRGB protocol. No real client or keyboard tested them.

## [1.1.2] - 2026-12-20

### Fixed
- **Less USB HID bus traffic during software dimming:**
  - The daemon software-dimming animation loop now runs at 10 FPS, not 20 FPS (`FRAME_INTERVAL_MS = 100`).
  - A per-`(device, zone)` RGB frame cache (`FrameCache`) skips quantized frames that are strictly identical to the previous frame.
- **Reap GUI child processes:** The Linux tray and the single-instance launcher start `argbfy-gui` child processes. A detached waiter thread now reaps each child. Closed windows no longer leave `<defunct>` zombie processes.
- **Correct `60-argbfy.rules` udev rule syntax:** Model comments now sit on standalone comment lines above each rule. `udevadm verify` passes with zero errors on systemd 259. All 1,220 device permissions stay the same.
- **No unnecessary 500 ms idle GUI repaints:**
  - `argbfy-gui` no longer polls for a repaint every 500 ms.
  - Tray/CLI window commands and update threads now send event-driven repaint wakeups.
  - A background status refresh wakes the GUI every 3 s. Expiring toasts and in-flight updates wake it sooner.

## [1.1.1] - 2026-12-20

### Added
- **50 built-in drivers** and **1,219 verified USB VID:PIDs** across **7 transports**: `USB HID`, `HTTP`, `UDP`, `TCP`, `Serial`, Linux `Sysfs`, and `SMBus/I2C`.
  - **Shared-protocol USB HID sweep (9 new drivers and a larger Razer table):**
    - QMK/VIA/OpenRGB-QMK (`0xFF60:0x61` raw HID and 426 verified Keychron QMK IDs).
    - Logitech G HID++ 2.0 Lightsync (`0x8070`/`0x8071`), SteelSeries HID RGB, and HyperX Alloy/Pulsefire/QuadCast.
    - Wooting V1/V2/V3 RGB565 (`0x1337`/`0xFF55`) and Corsair iCUE LINK System Hub (`0xFF42`).
    - ASRock Polychrome USB, Thermaltake Riing and EVGA USB, and ASUS ROG USB peripherals.
    - 187 more verified Razer Chroma peripheral IDs.
  - **Smart lighting and Home Assistant MQTT (7 new drivers):**
    - Philips Hue Bridge (HTTP REST CIE xy), Nanoleaf (HTTP OpenAPI), and LIFX (UDP port 56700 HSBK).
    - Yeelight (TCP port 55443 JSON-RPC), TP-Link Kasa (TCP port 9999 XOR), and Elgato Key Light / Light Strip (HTTP port 9123).
    - Pure-Rust **Home Assistant MQTT 3.1.1** (`ha_mqtt`) for Matter, Thread, and Zigbee lights.
  - **PC hardware and cross-platform SMBus:**
    - Linux `/sys/class/leds` multicolor/RGB driver (`linux-sysfs-leds`).
    - **ASRock Polychrome v2 SMBus** and **EVGA / Sapphire / Palit / Gainward / Zotac GPU I2C** drivers.
    - A native **Windows PawnIO** SMBus backend (`\\.\PawnIO`, no WinRing0).
  - **Optional OpenRGB SDK v6 TCP server and client bridge (`openrgb_sdk.rs`, port 6742, off by default):**
    - With `openrgb_sdk_server = true`, OpenRGB SDK apps control ARGBfy directly.
    - With `openrgb_bridge_endpoints`, ARGBfy can bridge legacy OpenRGB controllers.
- **System tray "Check for Updates" menu item:** It opens the ARGBfy window on the About tab and starts the GitHub Releases version check. It always prompts before it downloads or installs an update.
- New tests (109 workspace tests in total):
  - Byte-level mock-transport unit tests for each new driver and transport.
  - A conformance test that verifies zero duplicate VID:PIDs.
  - GUI tray and window-command unit tests.

## [1.1.0] - 2026-12-20

### Added
- Multi-transport architecture in `argbfy-core`. Each transport has a production backend and a deterministic in-memory mock:
  - `HidTransport`, `HttpTransport`, and `UdpTransport`.
  - `SerialTransport` (Linux termios / OS file handle).
  - `SmbusTransport` (Linux `/dev/i2c-*` pure-Rust ioctl).
- **27 built-in drivers** and **274 verified USB VID:PIDs**. The previous release had 9 drivers and 44 USB IDs.
  - **New USB HID drivers:** USB-IF **HID LampArray** (Usage Page `0x0059`, deduplicated against vendor HID drivers), **Nollie / Prism8** (1/8/16/28/32CH HS/FS), and **DRGB / DeepRGB / Airgoo / YICO** (V2/V3/V4/V5).
  - **Network drivers:** **E1.31 (sACN)**, **DDP**, **Art-Net 4 (ArtDMX)**, **Govee LAN**, **Philips WiZ**, and **Twinkly** (HTTP xled v1 and UDP 7777 realtime). The WLED driver now uses `HttpTransport`.
  - **Serial strip drivers:** **Adalight** and **TPM2** over USB-Serial.
  - **Linux SMBus/I2C drivers (opt-in with `smbus_enabled = true`):**
    - **ENE SMBus** (G.Skill Trident Z, TeamGroup, Patriot, ADATA/XPG, ASUS Aura SMBus).
    - **Corsair Vengeance/Dominator DRAM**, **Crucial Ballistix DRAM**, and **Kingston Fury DDR4/DDR5 DRAM**.
    - **ASUS / Gigabyte / MSI GPU I2C**.
- A Settings tab toggle for opt-in Linux `/dev/i2c-*` SMBus/I2C probing. `argbfy udev` now writes an `i2c-dev` rule.
- New tests (85 workspace tests in total):
  - Byte-level mock-transport unit tests for each driver.
  - Conformance tests for VID:PID uniqueness and luminosity scaling.

### Fixed
- Corrected 4 USB VID:PID table mismatches against verified hardware IDs:
  - Cooler Master: Removed SK622 keyboard `2516:0149` and unverified `2516:0129`. Mapped Small ARGB (`0x1000`), Gen 2 A1 (`0x0173`), Gen 2 A1 V2 (`0x01C9`), and Gen 2 A1 Mini (`0x01CB`).
  - Corsair: Mapped `1B1C:0C22` to Hydro H150i Pro XT and `1B1C:0C23` to iCUE LT100.
  - MSI: Moved `7B93` from vendor `0x0DB0` to `0x1462`. Added more verified `0x1462` Mystic Light motherboard IDs.
  - Corrected model labels for Lian Li `0CF2:A105` (`Uni Hub - SL V2 v0.5`) and NZXT `1E71:200B` (`Hue 2 Motherboard`).

## [1.0.4] - 2026-12-20

### Added
- 22 new built-in profiles, for 41 in total. The original 19 keep their names.
- Profile categories: Essentials, Solids & Accents, Ambient & Workspace, Neon & Synth, Nature & Sky, Hardware Effects, and Custom for user-saved profiles.
- Profiles tab: category filter pills with counts, a search box, and profiles listed under category headers.
- `argbfy profiles [--category <name>]`, equivalent to `argbfy profile list`, prints profiles grouped by category.
- Linux tray: **Quick Profiles** lists profiles in one submenu per category. A `*` marks the submenu that holds the active profile.

### Changed
- Profile lists sort by category, then by name.
- The daemon installs missing built-in profiles on start. It rewrites missing or legacy profile categories (`utility`, `gradient`, `animated`) and keeps all other fields.
- Saved profiles without a `category` field load as Custom. If the name matches a built-in profile, they load with the built-in category.

## [1.0.3] - 2026-12-20

### Fixed
- Luminosity now applies to hardware-animated modes on controllers without a hardware brightness register.
  - When the daemon runs and luminosity is between 1% and 99%, the daemon renders the effect in Direct mode at about 20 FPS. It scales each frame.
  - A luminosity change during this rendering updates the level and does not restart the animation.
  - At 100%, the controller uses the native hardware effect.
- 0% luminosity switches off the LEDs, also on hardware-animated modes.
- The daemon applies the configured default luminosity to the startup profile.

### Changed
- Set explicit `permissions: contents: read` in the CI workflow (CodeQL `actions/missing-workflow-permissions`).
- Tightened wording across the README, docs, GUI labels, CLI help, and built-in profile descriptions. Profile names stay the same.
- Renamed the GUI "Lighting Studio" tab to "Lighting".

## [1.0.2] - 2026-12-19

### Added
- First multi-arch release that CI builds completely. `.github/workflows/release.yml` publishes it.
- Linux x86_64 and aarch64 packages: `.tar.gz`, `.deb`, `.rpm`, and `.AppImage`.
- Windows x86_64 and aarch64 packages: portable `.zip` and Inno Setup installer (`-setup.exe`).
- A `.sha256` file for every artifact, plus combined `SHA256SUMS` and `SHA256SUMS.txt`.
- Updated documentation for Linux and Windows installation, cross-platform architecture, and packaging.

### Changed
- Supersedes the earlier v1.0.0 and v1.0.1 releases and tags. We removed those releases and tags.
- Removed the personal About section from the top of `README.md`.

## [1.0.1] - 2026-12-19

### Added
- Cross-platform support for **Linux (`x86_64`, `aarch64`)** and **Windows (`x86_64`, `aarch64`)**.
- Windows GUI subsystem flag (`windows_subsystem = "windows"`). `argbfy-gui.exe` starts without a console window. `argbfy.exe` stays a console CLI.
- Loopback TCP IPC (`127.0.0.1:47391`) on Windows alongside Unix domain sockets on Linux.
- Multi-format release packaging: Linux `.tar.gz`, `.deb`, `.rpm`, `.AppImage`, plus Windows portable `.zip` and Inno Setup `.exe` installer (`packaging/windows/argbfy.iss`).
- About GUI tab:
  - Embedded app icon, compile-time git commit hash, and build date.
  - A table of supported controller families.
  - On-demand **Check for Updates** with explicit confirm-before-upgrade.
- `argbfy version` and `argbfy upgrade [--check] [--yes]` CLI commands with fail-closed SHA-256 verification and `.tar.gz` + `.zip` support.
- Multi-vendor driver support:
  - ASUS Aura USB, Corsair, NZXT Hue 2, MSI Mystic Light, and Gigabyte RGB Fusion 2.0.
  - Lian Li Uni Hub, Cooler Master ARGB, Razer Chroma, and WLED HTTP.
- 19 built-in lighting profiles, perceptual gamma 2.2 & linear luminosity control, Unix-socket daemon, `eframe`/`egui` desktop studio, and GNOME StatusNotifier tray icon.
- Documentation (`README.md`, `AGENTS.md`, `SECURITY.md`, `CONTRIBUTING.md`, `CHANGELOG.md`, `CODE_OF_CONDUCT.md`, `docs/ADDING_CONTROLLERS.md`, `docs/DEVELOPMENT.md`).

### Fixed
- ASUS Aura USB Gen1/Gen2 Direct channel mapping (Zone 0 fixed LEDs on `0x04`, ARGB headers on `0x00..0x02`, `SetGen1()` init, big-endian `0x36` color mask, >255 LED `0x10` overflow flag).
- Perceptual luminosity curve formula (`channel * factor^2.2`) for 0-100% LED dimming.
- Stacked profile luminosity preservation (`Dark Zero` no longer resets active luminosity).
- NZXT Breathing opcode, Gigabyte zones 2+ static header routing, Lian Li >20 LED chunking, Corsair empty-slice guard, and profile name path-traversal sanitization.
- Rust 1.100 Clippy lints across `argbfy-core` and `argbfy-gui`.
