# Development and Architecture

## Workspace

```text
ARGBfy/
|-- assets/                 Embedded icons and fonts
|-- crates/
|   |-- argbfy-core/        Library: drivers, transports, color, config, profiles,
|   |                       animation, hotplug watcher, IPC, updater
|   |-- argbfy-cli/         argbfy: CLI and daemon
|   `-- argbfy-gui/         argbfy-gui: egui window, Linux tray, Windows tray and daemon start
|-- docs/                   Guides for developers
|-- packaging/windows/      package.ps1 and the Inno Setup script (argbfy.iss)
|-- scripts/
|   |-- check.sh            All quality gates, with CodeQL (--full)
|   |-- package-release.sh  Linux packages: .tar.gz, .deb, .rpm, .AppImage
|   |-- package-in-container.sh  The same packages in the release container
|   |-- release-notes.sh    Tag check and release notes from CHANGELOG.md
|   `-- ste-lint.py         ASD-STE100 text linter
`-- .github/workflows/      ci.yml and release.yml
```

## Platforms

| OS | Architecture | Rust target | CI runner |
|---|---|---|---|
| Linux | x86_64 | `x86_64-unknown-linux-gnu` | `ubuntu-24.04` |
| Linux | aarch64 | `aarch64-unknown-linux-gnu` | `ubuntu-24.04-arm` |
| Linux | armv7 | `armv7-unknown-linux-gnueabihf` | `ubuntu-24.04`, cross compiler, tests in `qemu-arm` |
| Windows | x86_64 | `x86_64-pc-windows-msvc` | `windows-2025` |
| Windows | aarch64 | `aarch64-pc-windows-msvc` | `windows-2025`, cross compiler, no tests |
| Windows | x86 | `i686-pc-windows-msvc` | `windows-2025` |

The Linux jobs run in an `ubuntu:22.04` container. The programs must run with glibc 2.34, which is the version of RHEL 9. `package-release.sh` stops when a program needs a newer glibc. Ubuntu 22.04 has glibc 2.35, so `argbfy-gui` contains its own `hypotf` function (`compat.rs`).

- **HID.** Linux uses `hidapi` with the `linux-native` backend (hidraw). Windows uses the default `hidapi` backend.
- **Daemon IPC.** Each message is one line of JSON. On Unix the daemon listens on `$XDG_RUNTIME_DIR/argbfy.sock`. On Windows it listens on `127.0.0.1:47391`. All local accounts can open this port, so each request must contain the token from `%LOCALAPPDATA%\ARGBfy\daemon.token`. The daemon makes a new token at each start.
- **Runtime folder.** Without `XDG_RUNTIME_DIR`, the sockets are in `/run/user/<uid>`, then `/tmp/argbfy-<uid>` (mode `0700`), then the `run` folder in the configuration folder.
- **Console.** `argbfy.exe` is a console program. `argbfy-gui.exe` uses the Windows subsystem and opens no console window.
- **Linux only.** The `ksni` tray, udev rules, the systemd user service, SMBus/I2C, and serial strips.
- **Windows only.** `argbfy-gui --minimized` starts `argbfy.exe daemon` with `CREATE_NO_WINDOW` (see `crates/argbfy-gui/src/win_daemon.rs`). Then it shows the tray icon with `Shell_NotifyIconW` (`win_tray.rs`). The mutex `Local\ARGBfyTray` permits one icon for each login session. Both trays use `tray_state.rs`. The window uses the port `127.0.0.1:47392` as its single-instance lock.

## Daemon

The daemon (`argbfy daemon`) holds the controllers open. The CLI, the GUI, and the tray send requests to it. They open the controllers directly only when no daemon is present. A busy daemon is present.

| File in `crates/argbfy-cli/src` | Function |
|---|---|
| `daemon.rs` | Main loop, requests, and hotplug. |
| `lighting.rs` | The list of lighting actions, and the replay after a rescan. |
| `animator.rs` | Software effects. |
| `takeover.rs` | Control of Windows Dynamic Lighting. |
| `windows_lighting.rs` | The command `argbfy dynamic-lighting`. |
| `unit.rs` | The systemd user service. |

### Start

1. The daemon takes an exclusive lock on `<socket>.lock` (Unix) or on the TCP port (Windows). It stops with an error if another daemon has the lock.
2. It detects the controllers and records a hotplug baseline.
3. It applies the startup profile (`--profile`, or `startup_profile` in `config.toml`).

### Hotplug and Permission Watcher

`argbfy_core::hotplug::ResourceWatcher` runs in the main loop every 2 seconds. A full HID enumeration uses about 12 ms of CPU time. On Linux, the watcher reads only the state of each `/dev/hidraw*` node first. It enumerates when this state changes, on the next 2 polls, and at least every 60 seconds. It tracks these resources:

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

After a rescan, the daemon sends the lighting of each controller and each zone again. It identifies a controller by its configuration key, not by its index. A resource that a driver rejects, but that the OS can open, does not cause a rescan loop.

`EndpointRetrier` tries unreachable WLED, Twinkly, and OpenRGB bridge endpoints again after 5, 15, and 30 seconds, and then every 60 seconds.

### Windows Dynamic Lighting

Some controllers have a HID LampArray interface and a vendor interface for the same LEDs. Windows controls the LampArray interface. `argbfy_core::dynamic_lighting` changes the value `AmbientLightingEnabled` in `HKCU\Software\Microsoft\Lighting\Devices\<device>`. It changes only devices that have the USB ID of a controller in the action list.

1. Each lighting command takes the controller. The daemon also checks the devices every 2 seconds, and takes only devices that it did not take before. So it does not undo a change that the user makes in Windows.
2. ARGBfy writes the previous value to `%LOCALAPPDATA%\ARGBfy\dynamic-lighting.json` before the change. `argbfy dynamic-lighting release` and the uninstaller restore it.
3. When Windows releases an ASUS mainboard, the firmware starts its own effect and ignores Direct packets. The daemon sends the lighting again after 0.5, 2, 5, 15, and 30 seconds. It calls `RgbController::reacquire` first, so that the driver sends the Direct mode again.
4. `take_dynamic_lighting = false` in `config.toml` stops the takeover. Then a lighting command returns a warning.

ARGBfy does not use the LampArray interface of these controllers. For example, Windows shows an ASUS mainboard with all its headers as one lamp.

### Mode Recovery

Another RGB program, the firmware, or Windows can change the mode of a controller. A driver that sends its mode one time only then sends colors that the controller ignores. This can occur on Linux and Windows.

1. Each lighting command calls `RgbController::reacquire` first. The daemon and the GUI without a daemon use `ModeKeeper` for this.
2. `ModeKeeper` calls it at most one time each second for a controller. So a slider does not send the mode for each step.
3. The OpenRGB SDK server calls it at the start of a color stream, and again after a pause of 1 second. So a stream does not flicker.
4. A peripheral driver implements `Protocol::reacquire`. The test helper `assert_reacquire_sends_the_mode_again` compares the packets with the first frame.
5. `reacquire` sends only packets that the driver also sends at the start. It must not send a command that saves to flash or EEPROM.

These drivers implement it. The other drivers send the mode with each update.

| Type | Drivers |
|---|---|
| Mainboards, memory, graphics cards | `asus_aura.rs`, `gigabyte.rs`, `ene_smbus.rs`, `dram_smbus.rs` (Kingston Fury), `gpu_i2c.rs` |
| Hubs and coolers | `coolermaster.rs`, `corsair_hydro_platinum.rs`, `corsair_icue.rs`, `lianli.rs` |
| Peripherals | `asus_rog_peripherals.rs`, `hid_lamparray.rs`, `hyperx.rs`, `logitech.rs`, `qmk_openrgb.rs`, `razer.rs`, `steelseries.rs`, `wooting.rs` |
| Network | `twinkly.rs`, `openrgb_sdk.rs` (the bridge) |

### Requests

| Request | Function |
|---|---|
| `Ping`, `List`, `Status` | Read the state. The answer comes from a copy, so a slow controller does not delay it. |
| `ApplyProfile`, `SetColor`, `ApplyGradient`, `SetMode` | Change the lighting. |
| `SetLuminosity` | Apply all active lighting again at a new luminosity. Without active lighting, save the level only. |
| `ProfileChanged` | A client changed a saved profile. Send it again to the controllers that show it. |
| `ResizeZone` | Change the LED count of a zone and save it in `config.toml`. |
| `ReloadDevices` | Read `config.toml`, detect again, and apply the active lighting. |
| `Shutdown` | Stop the daemon. |

Responses: `Pong`, `Devices`, `State`, `Ok { message, warnings }`, `Error { message }`.

When a request for all controllers fails on one controller, the daemon continues and returns a warning. It returns an error only when all controllers fail.

When `ApplyProfile` has no luminosity, the daemon uses the current luminosity. `Dark Zero` does not change the current luminosity.

### Software Effects

The daemon renders effects in Direct mode at 10 frames per second. It uses `argbfy_core::animation::render_frame` in two cases:

1. The controller has a hardware effect, the effect has no hardware brightness, and the luminosity is between 1% and 99%.
2. The controller does not have the effect, but `is_renderable` returns true (for example "Candle Flicker"). This case applies at all luminosity values above 0%.

The daemon uses `render_gradient` for a gradient with `animate: true`. The first frame is equal to the still gradient. The pattern moves by one full cycle in 6 seconds. The `animate` field is absent from the profile file when it is false.

`FrameCache` skips a frame that is the same as the last frame for that zone. Smart lights (for example Hue, WLED, and Kasa) get at most 2 frames per second. A controller that fails gets no frames for 1 to 30 seconds.

## Configuration

`config.toml` is in `~/.config/argbfy/` on Linux and in `%APPDATA%\argbfy\` on Windows.

- ARGBfy writes the file to a temporary file and then renames it. On Unix the mode is `0600`.
- If ARGBfy cannot read or parse the file, it copies it to `config.toml.bak` and uses the defaults.
- `zone_sizes` keys come from `DeviceInfo::config_key()`: `VID:PID:serial`. Without a serial, a HID device uses `VID:PID`, because the hidraw number can change at each boot.
- A saved zone size applies to USB, network, and serial controllers. It overrides a `led_count` value.

## Updater

`argbfy_core::updater` downloads `argbfy-linux-<arch>.tar.gz` or `argbfy-windows-<arch>.zip`. The `<arch>` value is `x86_64`, `aarch64`, `armv7`, or `i686`.

1. It decides the installation folder before the download. This is the folder of the program that runs.
2. It stops if the program runs from an AppImage, a package-managed folder (`/usr/bin`, `/usr/lib`, `/nix/store`, `/snap`), or a folder that it cannot write to.
3. It checks SHA-256 against `<asset>.sha256` or `SHA256SUMS`. A mismatch stops the update. If the release has no checksum file, the update stops before the download.
4. It rejects archive paths that contain `..` or that start with `/`.
5. It replaces all binaries with renames. If one rename fails, it restores the old binaries. On Linux it restarts `argbfy.service` if the service is active.

## Release Packages

Linux, from `scripts/package-release.sh [version]`:

| File | Note |
|---|---|
| `argbfy-linux-<arch>.tar.gz` | The updater uses this file. |
| `argbfy_<version>_<amd64,arm64,armhf>.deb` | Needs `dpkg-deb`. |
| `argbfy-<version>-1.<x86_64,aarch64,armv7hl>.rpm` | Needs `rpmbuild`. |
| `argbfy-<version>-linux-<arch>.AppImage` | Needs `appimagetool`. |
| `*.sha256`, `SHA256SUMS` | Checksums. |

To build the packages of the current commit with the release tools, use Docker:

```bash
./scripts/package-in-container.sh
./scripts/package-in-container.sh armv7-unknown-linux-gnueabihf
```

For a cross build without the container, set `ARGBFY_TARGET` and `BIN_RUNNER` (for example `qemu-arm`). Do not set `CARGO_BUILD_TARGET`. The script runs the binary to write the udev rules.

Windows:

- `argbfy-windows-<arch>.zip`
- `argbfy-<version>-windows-<arch>-setup.exe`

`packaging/windows/package.ps1` builds both files. The architecture is `x86_64`, `aarch64`, or `i686`:

```powershell
packaging/windows/package.ps1 -Arch x86_64
```

## CI and Release

The repository uses SHA-256 object IDs. The workflows use `git clone` and `git checkout`, not `actions/checkout`.

- `ci.yml` runs on each push to `main` and on each pull request. It runs clippy, tests, and the full package build for all six targets.
- `release.yml` runs when you push a `v*` tag. It checks that the tag matches `Cargo.toml`, builds all packages, writes `SHA256SUMS`, and publishes the GitHub Release. The release notes are the `CHANGELOG.md` section of the version.
- Each action uses a full commit ID. Only the publish job can write to the repository.

## Quality Gates

`scripts/check.sh` runs the gates on your computer:

| Command | Gates | When |
|---|---|---|
| `./scripts/check.sh --quick` | Format, Clippy, tests, and text. | During your work. |
| `./scripts/check.sh` | The quick gates, release build, `shellcheck`, `actionlint`, `zizmor`, and `cargo audit`. | Before a push. |
| `./scripts/check.sh --full` | The default gates, CodeQL, and Clippy in Docker for Linux, Windows, and armv7. | Before a release tag. |

The full gates need Docker and these tools on `PATH`: `shellcheck`, `actionlint`, `zizmor`, `cargo-audit`, and `codeql` (the bundle from `github/codeql-action`). A missing tool is a failure.

Sign each commit with GPG (`git commit -S`).
