# ARGBfy Development & Architecture Guide

## Workspace Layout

```text
ARGBfy/
|-- assets/                   # Local embedded icons and vendored DejaVu fonts
|-- crates/
|   |-- argbfy-core/          # Core library: color, config, controller, drivers, ipc, profile, transport, updater
|   |-- argbfy-cli/           # Console CLI + local daemon + build.rs (git hash & build date)
|   `-- argbfy-gui/           # eframe/egui desktop app + Linux ksni tray icon + build.rs
|-- docs/                     # Developer & controller authoring guides
|-- packaging/windows/
|   `-- argbfy.iss            # Inno Setup installer script for Windows x86_64 and aarch64
|-- scripts/
|   `-- package-release.sh    # Builds Linux .tar.gz, .deb, .rpm, .AppImage + SHA256SUMS
`-- .github/workflows/
    |-- ci.yml                # CI matrix: linux-x86_64, linux-aarch64, windows-x86_64, windows-aarch64
    `-- release.yml           # Release matrix + publish job on v* tags or workflow_dispatch
```

## Cross-Platform Architecture

ARGBfy builds on Linux (`x86_64`, `aarch64`) and Windows (`x86_64`, `aarch64`).

- **HID backend:** Linux uses `hidapi` with the `linux-native` feature. Windows uses the default `hidapi` SetupAPI backend.
- **Daemon IPC:** newline-delimited JSON. On Unix the daemon listens on the per-user Unix domain socket `$XDG_RUNTIME_DIR/argbfy.sock`. On Windows it listens on localhost TCP `127.0.0.1:47391`.
- **Windows subsystems:** `argbfy.exe` is a console application. `argbfy-gui.exe` sets `#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]` so it opens no console window.
- **Tray and single instance:** the `ksni` StatusNotifier tray, tray/window Unix sockets, udev rules, and the systemd user service are Linux-only. On Windows, `argbfy-gui --minimized` opens the window.
- **Updater:** `argbfy-core::updater` selects `argbfy-linux-<arch>.tar.gz` on Linux and `argbfy-windows-<arch>.zip` on Windows, verifies SHA-256 against the per-asset `.sha256`, `SHA256SUMS`, or `SHA256SUMS.txt` when present (fail closed on mismatch), and installs into `~/.local/bin` on Linux or `%LOCALAPPDATA%\ARGBfy\bin` on Windows.

## IPC Protocol (`argbfy-core::ipc`)

- Requests (`DaemonRequest`): `Ping`, `List`, `Status`, `ApplyProfile`, `SetColor`, `ApplyGradient`, `SetMode`, `ResizeZone`, `SetLuminosity`, `ReloadDevices`, `Shutdown`.
- Responses (`DaemonResponse`): `Pong`, `Devices`, `State`, `Ok { message, warnings }`, `Error { message }`.
- Stacked profile luminosity: when `ApplyProfile` omits `luminosity`, the daemon applies the profile at `active_luminosity` (except `Dark Zero`, which turns LEDs off without resetting `active_luminosity`).

## GUI & Tray Lifecycle

- Linux: `argbfy-gui --minimized` runs only the `ksni` StatusNotifier tray icon. `argbfy-gui` (or `--window`) claims a single-instance window socket (`$XDG_RUNTIME_DIR/argbfy-gui-window.sock`), ensures the tray process is running, and opens the `eframe`/`egui` window.
- Windows: `argbfy-gui` opens the desktop window directly.
- All icons and fonts are embedded via `include_bytes!` (local-assets-only policy).

## Release Packaging

Linux, via `scripts/package-release.sh [version]`:

- `argbfy-linux-<arch>.tar.gz`
- `argbfy_<version>_amd64.deb` / `argbfy_<version>_arm64.deb` (needs `dpkg-deb`)
- `argbfy-<version>-1.x86_64.rpm` / `argbfy-<version>-1.aarch64.rpm` (needs `rpmbuild`)
- `argbfy-<version>-linux-<arch>.AppImage` (needs `appimagetool`, set `APPIMAGETOOL=/path/to/appimagetool`)
- one `.sha256` per artifact plus `SHA256SUMS` and `SHA256SUMS.txt`

Windows:

- portable `argbfy-windows-<arch>.zip`
- Inno Setup installer `argbfy-<version>-windows-<arch>-setup.exe` built from `packaging/windows/argbfy.iss`:

```powershell
iscc /DAppVersion=1.0.2 /DAppArch=x86_64 /DBinDir=..\..\target\x86_64-pc-windows-msvc\release packaging\windows\argbfy.iss
```

## CI and Release (GitHub Actions)

This is a SHA-256 Git repository, so workflows clone with native `git clone` + `git checkout` instead of `actions/checkout`.

- `.github/workflows/ci.yml` runs on pushes to `main` and pull requests across `linux-x86_64` (`ubuntu-latest`), `linux-aarch64` (`ubuntu-24.04-arm`), `windows-x86_64`, and `windows-aarch64` (`windows-latest` with `--target aarch64-pc-windows-msvc`).
- `.github/workflows/release.yml` runs on `v*` tags and `workflow_dispatch`. Four packaging jobs upload artifacts, then `publish-release` builds the combined `SHA256SUMS` / `SHA256SUMS.txt` and publishes the GitHub Release.

## Testing, Linting & Commits

```bash
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --workspace
```

This repository uses Git's **SHA-256** object format and requires **GPG-signed** commits (`git commit -S`).
