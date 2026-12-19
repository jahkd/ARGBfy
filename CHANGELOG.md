# Changelog

All notable changes to ARGBfy are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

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
