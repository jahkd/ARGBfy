# Changelog

All notable changes to ARGBfy are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.1.2] - 2026-12-20

### Fixed
- **Reduced USB HID bus traffic during software dimming:** lowered the daemon software-dimming animation loop from 20 FPS to 10 FPS (`FRAME_INTERVAL_MS = 100`) and added per-`(device, zone)` RGB frame deduplication (`FrameCache`) to skip strictly identical quantized frames.
- **Reaped spawned GUI child processes:** reaped `argbfy-gui` children spawned by the Linux tray and single-instance launcher via a detached waiter thread so exiting windows never leave `<defunct>` zombie processes.
- **Fixed `60-argbfy.rules` udev rule syntax:** moved model comments onto standalone comment lines above each rule so `udevadm verify` passes with zero errors on systemd 259 while keeping all 1,220 device permissions unchanged.
- **Eliminated unnecessary 500 ms idle GUI repaints:** replaced unconditional 500 ms repaint polling in `argbfy-gui` with event-driven repaint wakeups for tray/CLI window commands and update threads, waking on a 3 s background status refresh interval (or sooner for expiring toasts and in-flight updates).

## [1.1.1] - 2026-12-20

### Added
- Expanded to **50 built-in drivers** and **1,219 verified USB VID:PIDs** across **7 transports** (`USB HID`, `HTTP`, `UDP`, `TCP`, `Serial`, Linux `Sysfs`, and `SMBus/I2C`):
  - **Shared-protocol USB HID sweep (9 new drivers + expanded Razer table):** QMK/VIA/OpenRGB-QMK (`0xFF60:0x61` raw HID + 426 verified Keychron QMK IDs), Logitech G HID++ 2.0 Lightsync (`0x8070`/`0x8071`), SteelSeries HID RGB, HyperX Alloy/Pulsefire/QuadCast, Wooting V1/V2/V3 RGB565 (`0x1337`/`0xFF55`), Corsair iCUE LINK System Hub (`0xFF42`), ASRock Polychrome USB, Thermaltake Riing & EVGA USB, ASUS ROG USB peripherals, and 187 additional verified Razer Chroma peripheral IDs.
  - **Smart lighting & Home Assistant MQTT (7 new drivers):** Philips Hue Bridge (HTTP REST CIE xy), Nanoleaf (HTTP OpenAPI), LIFX (UDP port 56700 HSBK), Yeelight (TCP port 55443 JSON-RPC), TP-Link Kasa (TCP port 9999 XOR), Elgato Key Light / Light Strip (HTTP port 9123), and pure-Rust **Home Assistant MQTT 3.1.1** (`ha_mqtt` for Matter, Thread, and Zigbee lights).
  - **PC hardware & cross-platform SMBus:** Linux `/sys/class/leds` multicolor/RGB driver (`linux-sysfs-leds`), **ASRock Polychrome v2 SMBus**, **EVGA / Sapphire / Palit / Gainward / Zotac GPU I2C** drivers, and a native **Windows PawnIO** SMBus backend (`\\.\PawnIO`, no WinRing0).
  - **Optional OpenRGB SDK v6 TCP Server & Client Bridge (`openrgb_sdk.rs`, port 6742, off by default):** lets OpenRGB SDK apps control ARGBfy natively (`openrgb_sdk_server = true`) and optionally bridges legacy OpenRGB controllers (`openrgb_bridge_endpoints`).
- **System tray "Check for Updates" menu item:** raises the ARGBfy window to the About tab and triggers the GitHub Releases version check (always prompting before downloading or installing).
- Byte-level mock-transport unit tests for every new driver and transport, zero-duplicate VID:PID conformance verification, and GUI tray/window-command unit tests (109 workspace tests total).

## [1.1.0] - 2026-12-20

### Added
- Multi-transport architecture in `argbfy-core` with production backends and deterministic in-memory mocks: `HidTransport`, `HttpTransport`, `UdpTransport`, `SerialTransport` (Linux termios / OS file handle), and `SmbusTransport` (Linux `/dev/i2c-*` pure-Rust ioctl).
- **27 built-in drivers** and **274 verified USB VID:PIDs** (up from 9 drivers and 44 USB IDs):
  - **New USB HID drivers:** USB-IF **HID LampArray** (Usage Page `0x0059`, deduplicated against vendor HID drivers), **Nollie / Prism8** (1/8/16/28/32CH HS/FS), and **DRGB / DeepRGB / Airgoo / YICO** (V2/V3/V4/V5).
  - **Network drivers:** **E1.31 (sACN)**, **DDP**, **Art-Net 4 (ArtDMX)**, **Govee LAN**, **Philips WiZ**, and **Twinkly** (HTTP xled v1 + UDP 7777 realtime), alongside WLED refactored onto `HttpTransport`.
  - **Serial strip drivers:** **Adalight** and **TPM2** over USB-Serial.
  - **Linux SMBus/I2C drivers (opt-in via `smbus_enabled = true`):** **ENE SMBus** (G.Skill Trident Z, TeamGroup, Patriot, ADATA/XPG, ASUS Aura SMBus), **Corsair Vengeance/Dominator DRAM**, **Crucial Ballistix DRAM**, **Kingston Fury DDR4/DDR5 DRAM**, and **ASUS / Gigabyte / MSI GPU I2C**.
- Settings tab toggle for opt-in Linux `/dev/i2c-*` SMBus/I2C probing and `i2c-dev` rule in `argbfy udev`.
- Byte-level mock-transport unit tests for every driver plus VID:PID uniqueness and luminosity scaling conformance tests (85 workspace tests total).

### Fixed
- Corrected 4 USB VID:PID table mismatches against verified hardware IDs:
  - Cooler Master: removed SK622 keyboard `2516:0149` and unverified `2516:0129`; mapped Small ARGB (`0x1000`), Gen 2 A1 (`0x0173`), Gen 2 A1 V2 (`0x01C9`), and Gen 2 A1 Mini (`0x01CB`).
  - Corsair: mapped `1B1C:0C22` to Hydro H150i Pro XT and `1B1C:0C23` to iCUE LT100.
  - MSI: moved `7B93` from vendor `0x0DB0` to `0x1462` and expanded verified `0x1462` Mystic Light motherboard IDs.
  - Corrected model labels for Lian Li `0CF2:A105` (`Uni Hub - SL V2 v0.5`) and NZXT `1E71:200B` (`Hue 2 Motherboard`).

## [1.0.4] - 2026-12-20

### Added
- 22 new built-in profiles, for 41 in total. The original 19 keep their names.
- Profile categories: Essentials, Solids & Accents, Ambient & Workspace, Neon & Synth, Nature & Sky, Hardware Effects, and Custom for user-saved profiles.
- Profiles tab: category filter pills with counts, a search box, and profiles listed under category headers.
- `argbfy profiles [--category <name>]`, equivalent to `argbfy profile list`, prints profiles grouped by category.
- Linux tray: **Quick Profiles** lists profiles in one submenu per category. The submenu holding the active profile is marked with `*`.

### Changed
- Profile lists are ordered by category, then by name.
- The daemon installs missing built-in profiles on start and rewrites missing or legacy profile categories (`utility`, `gradient`, `animated`) without changing other fields.
- Saved profiles without a `category` field load as Custom, or use their built-in category if the name matches a built-in profile.

## [1.0.3] - 2026-12-20

### Fixed
- Luminosity now applies to hardware-animated modes on controllers without a hardware brightness register. When the daemon is running and luminosity is between 1% and 99%, it renders the effect in Direct mode at about 20 FPS and scales each frame. Changing luminosity while this runs updates the level without restarting the animation. At 100% the native hardware effect is used.
- 0% luminosity turns the LEDs off, including on hardware-animated modes.
- The daemon applies the configured default luminosity to the startup profile.

### Changed
- Set explicit `permissions: contents: read` in the CI workflow (CodeQL `actions/missing-workflow-permissions`).
- Tightened wording across the README, docs, GUI labels, CLI help, and built-in profile descriptions. Profile names are unchanged.
- Renamed the GUI "Lighting Studio" tab to "Lighting".

## [1.0.2] - 2026-12-19

### Added
- First fully CI-built multi-arch release, published by `.github/workflows/release.yml`.
- Linux x86_64 and aarch64 packages: `.tar.gz`, `.deb`, `.rpm`, and `.AppImage`.
- Windows x86_64 and aarch64 packages: portable `.zip` and Inno Setup installer (`-setup.exe`).
- A `.sha256` file for every artifact, plus combined `SHA256SUMS` and `SHA256SUMS.txt`.
- Updated documentation for Linux and Windows installation, cross-platform architecture, and packaging.

### Changed
- Supersedes the earlier v1.0.0 and v1.0.1 releases and tags, which were removed.
- Removed the personal About section from the top of `README.md`.

## [1.0.1] - 2026-12-19

### Added
- Cross-platform support for **Linux (`x86_64`, `aarch64`)** and **Windows (`x86_64`, `aarch64`)**.
- Windows GUI subsystem flag (`windows_subsystem = "windows"`) so `argbfy-gui.exe` launches without a console window while `argbfy.exe` remains a console CLI.
- Loopback TCP IPC (`127.0.0.1:47391`) on Windows alongside Unix domain sockets on Linux.
- Multi-format release packaging: Linux `.tar.gz`, `.deb`, `.rpm`, `.AppImage`, plus Windows portable `.zip` and Inno Setup `.exe` installer (`packaging/windows/argbfy.iss`).
- About GUI tab with embedded app icon, compile-time git commit hash and build date, supported controller families table, and on-demand **Check for Updates** with explicit confirm-before-upgrade.
- `argbfy version` and `argbfy upgrade [--check] [--yes]` CLI commands with fail-closed SHA-256 verification and `.tar.gz` + `.zip` support.
- Multi-vendor driver support: ASUS Aura USB, Corsair, NZXT Hue 2, MSI Mystic Light, Gigabyte RGB Fusion 2.0, Lian Li Uni Hub, Cooler Master ARGB, Razer Chroma, and WLED HTTP.
- 19 built-in lighting profiles, perceptual gamma 2.2 & linear luminosity control, Unix-socket daemon, `eframe`/`egui` desktop studio, and GNOME StatusNotifier tray icon.
- Documentation (`README.md`, `AGENTS.md`, `SECURITY.md`, `CONTRIBUTING.md`, `CHANGELOG.md`, `CODE_OF_CONDUCT.md`, `docs/ADDING_CONTROLLERS.md`, `docs/DEVELOPMENT.md`).

### Fixed
- ASUS Aura USB Gen1/Gen2 Direct channel mapping (Zone 0 fixed LEDs on `0x04`, ARGB headers on `0x00..0x02`, `SetGen1()` init, big-endian `0x36` color mask, >255 LED `0x10` overflow flag).
- Perceptual luminosity curve formula (`channel * factor^2.2`) for 0-100% LED dimming.
- Stacked profile luminosity preservation (`Dark Zero` no longer resets active luminosity).
- NZXT Breathing opcode, Gigabyte zones 2+ static header routing, Lian Li >20 LED chunking, Corsair empty-slice guard, and profile name path-traversal sanitization.
- Rust 1.100 Clippy lints across `argbfy-core` and `argbfy-gui`.
