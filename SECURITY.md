# Security Policy

## Supported Versions

| Version | Supported |
| --- | --- |
| 1.0.x | Yes |
| < 1.0.0 | No |

## Reporting a Vulnerability

Please do **not** open a public GitHub issue for security vulnerabilities.

Report vulnerabilities privately via one of:
- GitHub Security Advisories: <https://github.com/jahkd/ARGBfy/security/advisories/new>
- Email: `me@jahanzaibdurrani.com`

Please include steps to reproduce, affected OS/architecture, and any proof-of-concept details. We aim to acknowledge reports within 72 hours.

## Security Model

- **Offline by default, no telemetry:** icons and fonts are embedded in the binaries. ARGBfy makes no network requests on startup. It connects only to user-configured WLED endpoints and to GitHub Releases when an update check is requested (`argbfy upgrade` or **Check for Updates**).
- **Update verification:** downloads are verified against `SHA256SUMS` / `*.sha256` when attached, and a checksum mismatch aborts the upgrade. Archive extraction rejects path traversal (`..`, absolute paths) and atomically replaces binaries.
- **Local-Only IPC:** Daemon IPC binds only to a per-user Unix domain socket (`$XDG_RUNTIME_DIR/argbfy.sock`) on Linux/Unix or loopback (`127.0.0.1:47391`) on Windows, never external network interfaces.
- **Least-Privilege Hardware Access:** Linux udev rules grant user-session access (`TAG+="uaccess"`) only to supported RGB/ARGB HID VID:PIDs, avoiding running the daemon or GUI as `root`.
- **Input Sanitization:** Profile names are validated to reject path traversal and control characters before reading or writing disk files.
