# ARGBfy Development & Architecture Guide

## Workspace Layout

\`\`\`text
ARGBfy/
├── assets/                   # Local embedded icons and vendored DejaVu fonts
├── crates/
│   ├── argbfy-core/          # Core library: color, config, controller, drivers, ipc, profile, transport, updater
│   ├── argbfy-cli/           # CLI + Unix-socket daemon + build.rs (git hash & build date)
│   └── argbfy-gui/           # eframe/egui desktop app + ksni tray icon + build.rs
├── docs/                     # Developer & controller authoring guides
├── scripts/
│   └── package-release.sh    # Builds release tarball + SHA256SUMS matching argbfy-core::updater
└── .github/workflows/
    └── release.yml           # Automated GitHub Release workflow on v* tags
\`\`\`

## IPC Protocol (\`argbfy-core::ipc\`)

The daemon listens on \`$XDG_RUNTIME_DIR/argbfy.sock\` (newline-delimited JSON).
- Requests (\`DaemonRequest\`): \`Ping\`, \`List\`, \`Status\`, \`ApplyProfile\`, \`SetColor\`, \`ApplyGradient\`, \`SetMode\`, \`ResizeZone\`, \`SetLuminosity\`, \`ReloadDevices\`, \`Shutdown\`.
- Responses (\`DaemonResponse\`): \`Pong\`, \`Devices\`, \`State\`, \`Ok { message, warnings }\`, \`Error { message }\`.
- Stacked profile luminosity: when \`ApplyProfile\` omits \`luminosity\`, the daemon applies the profile at \`active_luminosity\` (except \`Dark Zero\`, which turns LEDs off without resetting \`active_luminosity\`).

## GUI & Tray Lifecycle

- \`argbfy-gui --minimized\` runs only the \`ksni\` StatusNotifier tray icon with minimal RAM and no GPU context.
- \`argbfy-gui\` (or \`--window\`) claims a single-instance window socket (\`$XDG_RUNTIME_DIR/argbfy-gui-window.sock\`), ensures the tray process is running, and opens the \`eframe\`/\`egui\` window. Launching a second instance signals the existing window to focus.
- All icons and fonts are embedded via \`include_bytes!\` (local-assets-only policy).

## Release & Built-in Upgrader Packaging

\`argbfy-core::updater\` queries \`https://api.github.com/repos/jahkd/ARGBfy/releases/latest\` strictly on demand.
It matches \`argbfy-<os>-<arch>.tar.gz\` (or \`argbfy-v<ver>-<target-triple>.tar.gz\`) plus \`SHA256SUMS\` / \`*.sha256\`.

To build a release archive locally:

\`\`\`bash
./scripts/package-release.sh
\`\`\`

Tagging \`vX.Y.Z\` and pushing triggers \`.github/workflows/release.yml\` to run tests, package the archive + checksums, and publish a GitHub Release.

## Testing, Linting & Commits

\`\`\`bash
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --workspace
\`\`\`

This repository uses Git's **SHA-256** object format and requires **GPG-signed** commits (\`git commit -S\`).
