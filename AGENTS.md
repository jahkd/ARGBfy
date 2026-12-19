# AGENTS.md — Contributor & AI-Agent Conventions for ARGBfy

## Repository Rules

1. **SHA-256 Git Object Format & GPG-Signed Commits:**
   - This repository uses Git's `sha256` object format. Do not assume 40-character SHA-1 hashes.
   - All commits on `main` must be GPG-signed (`git commit -S`).
2. **100% Local Assets & Offline-by-Default Policy:**
   - All GUI icons and fonts must be stored locally under `assets/` and embedded into binaries via `include_bytes!`.
   - Never fetch external fonts, icons, or CDN resources.
   - Network requests are permitted ONLY for user-configured WLED endpoints and on-demand update checks (`argbfy upgrade` or clicking **Check for Updates** in the About tab). Never auto-check on startup.
3. **Plain ASCII UI Text:**
   - Keep all GUI and tray labels plain ASCII (no Unicode arrows, em-dashes, or emoji) to guarantee zero missing-glyph boxes across Linux font configurations.
4. **Hardware Protocol Safety:**
   - Always test HID packet framing against `MockHidHandle` before touching live hardware.
   - On multi-interface HID devices (e.g., ASUS `0b05:19af`), strictly filter by `usage_page` and `usage` so auxiliary interfaces are never opened.
   - Never let `Dark Zero` reset the user's `active_luminosity`.
   - Profile names must be validated against path traversal (`validate_profile_name`).
   - Updater archive extraction must verify SHA-256 when a checksum asset is present (fail closed on mismatch) and reject archive paths containing `..` or leading `/`.

## Cross-Platform Rules

- Keep Linux (`x86_64`, `aarch64`) and Windows (`x86_64`, `aarch64`) building with zero warnings under `cargo clippy --workspace --all-targets -- -D warnings` on both local stable and the GitHub Actions stable toolchain.
- Gate Unix-only code (`UnixListener`, `UnixStream`, `PermissionsExt`, `systemctl`, udev, systemd, `ksni`) behind `#[cfg(unix)]` or `#[cfg(target_os = "linux")]`.
- Daemon IPC uses a Unix domain socket on Unix and localhost TCP `127.0.0.1:47391` on Windows.
- Keep `windows_subsystem = "windows"` on `argbfy-gui` only. `argbfy` stays a console application.
- Release packaging: `scripts/package-release.sh` builds Linux `.tar.gz`, `.deb`, `.rpm`, and `.AppImage`; `packaging/windows/argbfy.iss` builds the Windows Setup installer alongside the portable `.zip`. Keep asset names matching `argbfy-core::updater` (`argbfy-linux-<arch>.tar.gz`, `argbfy-windows-<arch>.zip`).
- GitHub Actions workflows must use native `git clone` + `git checkout` because this is a SHA-256 repository. CI (`.github/workflows/ci.yml`) and Release (`.github/workflows/release.yml`) cover all four platform/arch targets.

## Quality Gates Before Pushing

Run and ensure zero errors or warnings:

```bash
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --workspace
```
