# Changelog

All notable changes to ARGBfy are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.0.2] - 2026-12-19

### Added
- Fully CI-driven multi-arch release: Linux x86_64 and aarch64 (.tar.gz, .deb, .rpm, .AppImage), Windows x86_64 and aarch64 (portable .zip and Inno Setup installer), per-asset .sha256 files, and combined SHA256SUMS / SHA256SUMS.txt.

### Changed
- Replaces the manually published v1.0.1 release; old releases and tags were removed.

## [1.0.1] - 2026-12-19

### Added
- Cross-platform support for **Linux (`x86_64`, `aarch64`)** and **Windows (`x86_64`, `aarch64`)**.
- Windows GUI subsystem flag (`windows_subsystem = "windows"`) so `argbfy-gui.exe` launches without a console window while `argbfy.exe` remains a console CLI.
- Loopback TCP IPC (`127.0.0.1:47391`) on Windows alongside Unix domain sockets on Linux.
- Multi-format release packaging: Linux `.tar.gz`, `.deb`, `.rpm`, `.AppImage`, plus Windows portable `.zip` and Inno Setup `.exe` installer (`packaging/windows/argbfy.iss`).
- **About ARGBfy** GUI tab with embedded app icon, compile-time git commit hash and build date, supported controller families table, and on-demand **Check for Updates** with explicit confirm-before-upgrade.
- `argbfy version` and `argbfy upgrade [--check] [--yes]` CLI commands with fail-closed SHA-256 verification and `.tar.gz` + `.zip` support.
- Multi-vendor driver support: ASUS Aura USB, Corsair, NZXT Hue 2, MSI Mystic Light, Gigabyte RGB Fusion 2.0, Lian Li Uni Hub, Cooler Master ARGB, Razer Chroma, and WLED HTTP.
- 19 built-in lighting profiles, perceptual gamma 2.2 & linear luminosity control, Unix-socket daemon, `eframe`/`egui` desktop studio, and GNOME StatusNotifier tray icon.
- Documentation suite (`README.md`, `AGENTS.md`, `SECURITY.md`, `CONTRIBUTING.md`, `CHANGELOG.md`, `CODE_OF_CONDUCT.md`, `docs/ADDING_CONTROLLERS.md`, `docs/DEVELOPMENT.md`).

### Fixed
- ASUS Aura USB Gen1/Gen2 Direct channel mapping (Zone 0 fixed LEDs on `0x04`, ARGB headers on `0x00..0x02`, `SetGen1()` init, big-endian `0x36` color mask, >255 LED `0x10` overflow flag).
- Perceptual luminosity curve formula (`channel * factor^2.2`) for smooth 0-100% LED dimming.
- Stacked profile luminosity preservation (`Dark Zero` no longer resets active luminosity).
- NZXT Breathing opcode, Gigabyte zones 2+ static header routing, Lian Li >20 LED chunking, Corsair empty-slice guard, and profile name path-traversal sanitization.
- Rust 1.100 Clippy lints across `argbfy-core` and `argbfy-gui`.
