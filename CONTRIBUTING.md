# Contributing to ARGBfy

Contributions are welcome -- whether bug fixes, new controller drivers, packaging improvements, or documentation updates.

## Development Setup

1. Install the stable Rust toolchain (`rustup`, `cargo`, `rustfmt`, `clippy`).
2. On Ubuntu/Debian Linux, install build dependencies:
   ```bash
   sudo apt-get install -y libudev-dev libhidapi-dev pkg-config libxkbcommon-dev libwayland-dev libgtk-3-dev
   ```
3. On Windows, install the stable MSVC Rust toolchain and Visual Studio Build Tools. To cross-check ARM64: `rustup target add aarch64-pc-windows-msvc`.
4. Clone the repository. **Note:** ARGBfy uses Git's **SHA-256** object format (requires Git >= 2.36).

## Quality Checks

Before opening a pull request, run:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Conventions

- **GPG-Signed Commits:** All commits merged to `main` must be GPG-signed (`git commit -S`).
- **Local Assets Only:** Keep all UI assets embedded locally under `assets/`. Never add external font or CDN fetches.
- **Plain ASCII UI Text:** Keep GUI and tray labels plain ASCII to avoid missing-glyph boxes across Linux font configurations.
- **Mock Hardware Tests:** Every HID driver change should include unit/integration tests using `MockHidHandle`.

## Further Reading

- [Adding New Controllers](docs/ADDING_CONTROLLERS.md)
- [Development & Architecture Guide](docs/DEVELOPMENT.md)
- [Code of Conduct](CODE_OF_CONDUCT.md)
