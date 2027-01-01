# AGENTS.md: Rules for Contributors and Agents

Read this file before you change the code. The rules apply to people and to AI agents.

## 1. Repository

1. The repository uses the Git `sha256` object format. Commit IDs have 64 hex characters. Do not assume 40-character SHA-1 IDs.
2. Sign all commits on `main` with GPG (`git commit -S`).
3. GitHub Actions workflows must use `git clone` and `git checkout`. `actions/checkout` does not support SHA-256 repositories.
4. A release starts when you push a tag `vX.Y.Z`. The tag must match `version` in the root `Cargo.toml`. When you change the version, update `Cargo.lock` too, because the builds use `--locked`. Add a `CHANGELOG.md` section for the version before you push the tag. This section becomes the release notes.

## 2. Network and Assets

1. Keep all GUI icons and fonts in `assets/`. Embed them with `include_bytes!`.
2. Do not load fonts, icons, or scripts from a CDN or another remote host.
3. The program can send network requests for two purposes only:
   - User-configured lighting endpoints (WLED, E1.31, DDP, Art-Net, Hue, and the other network drivers).
   - An update check that the user starts (`argbfy upgrade`, or **Check for Updates** in the About tab or tray).
4. Do not check for updates at startup.

## 3. Text

1. Write all text in ASD-STE100 Simplified Technical English. This includes Markdown files, release notes, GUI labels, tray labels, CLI help, errors, and log messages.
   - Use active voice and the simple tenses.
   - Write one instruction per sentence. Keep instructions to 20 words or fewer.
   - Do not use semicolons, phrasal verbs, or marketing adjectives. The linter lists the adjectives that it rejects.
   - Use one term for one thing. For example, always write "controller", not "controller" in one place and "device unit" in another.
2. Check text with the linter. `scripts/ste-lint.py` comes from https://github.com/danyuchn/asd-ste100-skill (MIT, see `scripts/ste-lint.LICENSE`).
   ```bash
   python3 -I scripts/ste-lint.py --disable synonym-rotation README.md
   ```
3. Use plain ASCII in GUI and tray labels. Do not use Unicode arrows, em dashes, or emoji. Some Linux font configurations show these characters as boxes.

## 4. Hardware Safety

1. Test HID packet framing with `MockHidHandle` before you send packets to real hardware. Assert the exact bytes.
2. On a HID device with more than one interface (for example ASUS `0b05:19af`), filter by `usage_page` and `usage`. Do not open the other interfaces.
3. Open each HID path one time only. On Linux, hidapi lists one entry for each top-level usage, and all of these entries have the same `/dev/hidrawN` path. `detect_with_all_transports` skips a path that it already opened.
4. A driver must not write to a device until the device identifies itself correctly. For example, the QMK driver must get a valid OpenRGB-QMK protocol reply first. Stock VIA firmware uses the same usage page, and some VIA commands write to EEPROM. If the protocol has no query, match the exact VID:PID, interface, and usage.
   Do not list a model whose packet format you did not find in a reference. Do not send a command that saves to flash or EEPROM in a color update.
5. Before a request-reply query, discard old input reports. The ASUS Aura driver does this in `drain_input`.
6. Keep SMBus/I2C probing opt-in (`smbus_enabled`). Keep the I2C udev rule opt-in (`argbfy udev --smbus`). Do not write to SPD/EEPROM addresses `0x50`-`0x57`.
7. `Dark Zero` turns all LEDs off. It must not change the user's `active_luminosity` in the daemon or the GUI.
8. Validate profile names with `validate_profile_name` before you use a name as a path.
9. The updater must:
   - Verify SHA-256. Stop on a mismatch, or when the release has no checksum file.
   - Replace all binaries or none.
   - Reject archive paths that contain `..` or that start with `/`.
10. Do not put an API key or a token in `DeviceInfo`, an error, or a log message.

## 5. Detection, Hotplug, and Persistence

1. Startup detection can fail even when the hardware is good. On Linux, logind gives the `uaccess` ACL on `/dev/hidraw*` only when the user's seat session becomes active. The daemon can start a few seconds before this happens.
2. Do not treat an empty detection result as final:
   - The daemon uses `hotplug::ResourceWatcher`. It polls every 2 seconds. On Linux it enumerates HID devices only after a change of `/dev/hidraw*`, and at least every 60 seconds. It rescans when a device appears, disappears, or becomes accessible. It also rescans after a resume from suspend.
   - After a rescan, the daemon sends the lighting of each controller and each zone again.
   - The daemon tries unreachable network endpoints again. A controller that fails must not stop the other controllers.
   - The GUI does not cache an empty controller list.
3. The watcher must not send packets to devices. It only opens and closes HID and I2C nodes. It checks serial ports for existence only, because an open can reset an Arduino-based strip.
4. Key saved zone sizes by `DeviceInfo::config_key()`. Do not use a `/dev/hidrawN` path in a key, because the number can change at each boot.
5. When you save one zone size, keep the current sizes of the other zones. Do not write 0 for zones that the user did not change.
6. Save `config.toml` with a temporary file and a rename. On Unix, set mode `0600`, because the file can contain API keys and passwords.
7. If `config.toml` does not parse, copy it to `config.toml.bak` before you use defaults.
8. Another program or the firmware can change the mode of a controller. A driver that sends its mode one time only must implement `RgbController::reacquire`.
9. On Windows, change the Dynamic Lighting switch only for controllers that ARGBfy uses. Save the previous value first. Do not stop or change the services of other vendors.

## 6. Daemon IPC

1. The daemon uses a Unix domain socket on Unix and TCP `127.0.0.1:47391` on Windows.
2. Set read and write timeouts on both sides of each connection. A client that stops must not stop the daemon, the GUI, or the tray.
3. Do not start a second daemon. On Unix, the daemon holds a lock on `<socket>.lock`.
4. A client must not open the hardware when a daemon is present but busy. Use `ipc::try_request` or `ipc::daemon_present`.
5. On Windows, each request must contain the token from `ipc::token_path`.

## 7. Platforms

1. Release targets:

   | OS | Architectures | Packages |
   |---|---|---|
   | Linux | x86_64, aarch64, armv7 | `.tar.gz`, `.deb`, `.rpm`, `.AppImage` |
   | Windows | x86_64, aarch64, i686 | Setup `.exe`, portable `.zip` |

   There is no macOS build. The Linux packages must run on glibc 2.34 (RHEL 9). The Windows programs must not need the Visual C++ runtime.
2. Asset names must match `argbfy-core::updater`: `argbfy-linux-<arch>.tar.gz` and `argbfy-windows-<arch>.zip`.
3. Put Unix-only code behind `#[cfg(unix)]` or `#[cfg(target_os = "linux")]`. Examples: `UnixListener`, `UnixStream`, `PermissionsExt`, `OpenOptionsExt`, `systemctl`, udev, systemd, `ksni`.
4. Keep `windows_subsystem = "windows"` on `argbfy-gui` only. `argbfy` is a console application.
5. `scripts/package-release.sh` builds the Linux packages. `packaging/windows/package.ps1` builds the Windows packages.

## 8. Quality Gates

Run the local gates. All must pass with zero errors and zero warnings:

```bash
./scripts/check.sh --quick   # During your work
./scripts/check.sh           # Before each push
./scripts/check.sh --full    # Before a release tag. Adds CodeQL, Windows, and armv7.
```

Do not push to find an error that a local gate can find. CI runs the tests and the package build on all release targets with the stable toolchain.

When you change behavior, change the Markdown files in the same commit.
