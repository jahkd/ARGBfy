# Development and Architecture

## Workspace

```text
ARGBfy/
|-- assets/                 Embedded icons and fonts
|-- crates/
|   |-- argbfy-core/        Library: drivers, transports, color, config, profiles,
|   |                       animation, hotplug watcher, IPC, updater
|   |-- argbfy-cli/         argbfy: CLI and daemon
|   `-- argbfy-gui/         argbfy-gui: egui window, Linux tray, Windows daemon start
|-- docs/                   Guides for developers
|-- packaging/windows/      Inno Setup script (argbfy.iss)
|-- scripts/
|   |-- package-release.sh  Linux packages: .tar.gz, .deb, .rpm, .AppImage
|   `-- ste-lint.py         ASD-STE100 text linter
`-- .github/workflows/      ci.yml and release.yml
```

## Platforms

| OS | Architecture | Rust target | CI runner |
|---|---|---|---|
| Linux | x86_64 | `x86_64-unknown-linux-gnu` | `ubuntu-latest` |
| Linux | aarch64 | `aarch64-unknown-linux-gnu` | `ubuntu-24.04-arm` |
| Linux | armv7 | `armv7-unknown-linux-gnueabihf` | `ubuntu-24.04`, cross compiler, tests in `qemu-arm` |
| Windows | x86_64 | `x86_64-pc-windows-msvc` | `windows-latest` |
| Windows | aarch64 | `aarch64-pc-windows-msvc` | `windows-latest`, cross compiler |
| Windows | x86 | `i686-pc-windows-msvc` | `windows-latest` |

- **HID.** Linux uses `hidapi` with the `linux-native` backend (hidraw). Windows uses the default `hidapi` backend.
- **Daemon IPC.** Each message is one line of JSON. On Unix the daemon listens on `$XDG_RUNTIME_DIR/argbfy.sock`. On Windows it listens on `127.0.0.1:47391`.
- **Console.** `argbfy.exe` is a console program. `argbfy-gui.exe` uses the Windows subsystem and opens no console window.
- **Linux only.** The `ksni` tray, the single-instance sockets, udev rules, and the systemd user service.
- **Windows only.** `argbfy-gui --minimized` starts `argbfy.exe daemon` with `CREATE_NO_WINDOW` (see `crates/argbfy-gui/src/win_daemon.rs`).

## Daemon

The daemon (`argbfy daemon`) holds the controllers open. The CLI, the GUI, and the tray send requests to it.

### Start

1. The daemon stops with an error if another daemon answers `Ping` on the same socket.
2. It detects the controllers and records a hotplug baseline.
3. It applies the startup profile (`--profile`, or `startup_profile` in `config.toml`).

### Hotplug and Permission Watcher

`argbfy_core::hotplug::ResourceWatcher` runs in the main loop every 2 seconds. It tracks these resources:

| Key | Resource | Access test |
|---|---|---|
| `hid:<path>` | HID interfaces that a driver claims | Open and close the node. Controllers that the daemon holds are not opened again. |
| `i2c:<bus>` | SMBus buses (only with `smbus_enabled`) | Open and close the bus. |
| `serial:<port>` | Configured serial ports | Existence only. An open can reset an Arduino. |
| `sysfs:<name>` | RGB LEDs in `/sys/class/leds` | Open `brightness` for write. Write nothing. |

The daemon rescans when one of these conditions occurs:

- A resource appears or disappears.
- A resource that was not accessible becomes accessible. For example, logind gives the `uaccess` ACL after the seat session becomes active.
- The system resumes from suspend. On Linux, the wall clock moves more than `Instant` does. On Windows, the gap between two polls is longer than 30 seconds.

After a rescan, the daemon applies the last lighting action again. A resource that a driver rejects, but that the OS can open, does not cause a rescan loop.

### Requests

| Request | Function |
|---|---|
| `Ping`, `List`, `Status` | Read the state. |
| `ApplyProfile`, `SetColor`, `ApplyGradient`, `SetMode` | Change the lighting. |
| `SetLuminosity` | Apply the last action again at a new luminosity. |
| `ResizeZone` | Change the LED count of a zone and save it in `config.toml`. |
| `ReloadDevices` | Read `config.toml`, detect again, and apply the last action. |
| `Shutdown` | Stop the daemon. |

Responses: `Pong`, `Devices`, `State`, `Ok { message, warnings }`, `Error { message }`.

When `ApplyProfile` has no luminosity, the daemon uses the current luminosity. `Dark Zero` does not change the current luminosity.

### Software Effects

`argbfy_core::animation::render_frame` renders effects in Direct mode at 10 frames per second. The daemon uses it in two cases:

1. The controller has a hardware effect, the effect has no hardware brightness, and the luminosity is between 1% and 99%.
2. The controller does not have the effect, but `is_renderable` returns true (for example "Candle Flicker"). This case applies at all luminosity values above 0%.

`FrameCache` skips a frame that is the same as the last frame for that zone.

## Configuration

`config.toml` is in `~/.config/argbfy/` on Linux and in `%APPDATA%\argbfy\` on Windows.

- ARGBfy writes the file to a temporary file and then renames it. On Unix the mode is `0600`.
- If the file does not parse, ARGBfy copies it to `config.toml.bak` and uses the defaults.
- `zone_sizes` keys come from `DeviceInfo::config_key()`: `VID:PID:serial`. Without a serial, a HID device uses `VID:PID`, because the hidraw number can change at each boot.

## Updater

`argbfy_core::updater` downloads `argbfy-linux-<arch>.tar.gz` or `argbfy-windows-<arch>.zip`. The `<arch>` value is `x86_64`, `aarch64`, `armv7`, or `i686`.

1. It decides the installation folder before the download. This is the folder of the program that runs.
2. It stops if the program runs from an AppImage, a package-managed folder (`/usr/bin`, `/usr/lib`, `/nix/store`, `/snap`), or a folder that it cannot write to.
3. It checks SHA-256 against `<asset>.sha256` or `SHA256SUMS`. A mismatch stops the update.
4. It rejects archive paths that contain `..` or that start with `/`.
5. It replaces each binary with a rename. On Linux it restarts `argbfy.service` if the service is active.

## Release Packages

Linux, from `scripts/package-release.sh [version]`:

| File | Note |
|---|---|
| `argbfy-linux-<arch>.tar.gz` | The updater uses this file. |
| `argbfy_<version>_<amd64,arm64,armhf>.deb` | Needs `dpkg-deb`. |
| `argbfy-<version>-1.<x86_64,aarch64,armv7hl>.rpm` | Needs `rpmbuild`. |
| `argbfy-<version>-linux-<arch>.AppImage` | Needs `appimagetool`. For armv7 the release builds it only if the tool works. |
| `*.sha256`, `SHA256SUMS`, `SHA256SUMS.txt` | Checksums. |

For a cross build, set `CARGO_BUILD_TARGET` and `BIN_RUNNER` (for example `qemu-arm`). The script runs the binary to write the udev rules.

Windows:

- `argbfy-windows-<arch>.zip`
- `argbfy-<version>-windows-<arch>-setup.exe`, from `packaging/windows/argbfy.iss`:

```powershell
iscc /DAppVersion=1.2.0 /DAppArch=x86_64 /DBinDir=..\..\target\x86_64-pc-windows-msvc\release packaging\windows\argbfy.iss
```

## CI and Release

The repository uses SHA-256 object IDs. The workflows use `git clone` and `git checkout`, not `actions/checkout`.

- `ci.yml` runs on each push to `main` and on each pull request. It runs clippy, tests, and a release build for all six targets.
- `release.yml` runs when you push a `v*` tag. It builds all packages, writes `SHA256SUMS`, and publishes the GitHub Release.

## Quality Gates

```bash
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --workspace
python3 -I scripts/ste-lint.py --disable synonym-rotation README.md docs/*.md
```

Sign each commit with GPG (`git commit -S`).
