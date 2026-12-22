# Contributing to ARGBfy

You can send pull requests for bug fixes, controller drivers, packages, and documentation.

Read [AGENTS.md](AGENTS.md) before you start. It contains the rules for code, text, hardware safety, and releases.

## Set Up the Development Environment

1. Install the stable Rust toolchain with `rustup`. Include `rustfmt` and `clippy`.
2. On Debian or Ubuntu, install the build dependencies:
   ```bash
   sudo apt-get install -y libudev-dev pkg-config
   ```
3. On Fedora, install the same libraries:
   ```bash
   sudo dnf install -y systemd-devel pkgconf-pkg-config
   ```
4. On Windows, install the stable MSVC toolchain and the Visual Studio Build Tools.
5. Clone the repository with Git 2.36 or later. The repository uses the SHA-256 object format.

## Check Your Change

Run the local gates before you open a pull request. All must pass with zero warnings:

```bash
./scripts/check.sh
```

Use `./scripts/check.sh --quick` during your work. See [Quality Gates](docs/DEVELOPMENT.md#quality-gates) for the tools that the script needs.

## Rules in Short

- Sign commits on `main` with GPG (`git commit -S`).
- Keep icons and fonts in `assets/`. Do not load remote assets.
- Use plain ASCII in GUI and tray labels.
- Add `MockHidHandle` tests for each HID driver change. Assert the exact packet bytes.
- Write text in ASD-STE100 Simplified Technical English.

## More Information

- [Add a Controller](docs/ADDING_CONTROLLERS.md)
- [Development and Architecture](docs/DEVELOPMENT.md)
- [Code of Conduct](CODE_OF_CONDUCT.md)
