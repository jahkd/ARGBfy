# Security Policy

## Supported Versions

| Version | Supported |
| --- | --- |
| 1.2.x | Yes |
| 1.1.x | Security fixes only |
| < 1.1.0 | No |

## Report a Vulnerability

Do not open a public GitHub issue for a vulnerability. Send a private report with one of these methods:

- GitHub Security Advisories: <https://github.com/jahkd/ARGBfy/security/advisories/new>
- Email: `me@jahanzaibdurrani.com`

Include the steps to reproduce, the OS, the architecture, and a proof of concept if you have one. We reply to reports in 72 hours or less.

## Security Model

- **No telemetry.** The binaries contain all icons and fonts. ARGBfy sends no network request at startup. It connects only to lighting endpoints that you configure, and to GitHub Releases when you start an update check.
- **Update verification.** The updater checks each download against `SHA256SUMS` or the `.sha256` file when the release has one. A mismatch stops the upgrade. The updater rejects archive paths that contain `..` or that start with `/`.
- **Local IPC only.** The daemon listens on a per-user Unix domain socket (`$XDG_RUNTIME_DIR/argbfy.sock`) on Linux, or on `127.0.0.1:47391` on Windows. Each connection has a read and write timeout, so a client that stops cannot block the daemon.
- **Least privilege.** The udev rules give the logged-in user (`TAG+="uaccess"`) access to supported RGB controllers only. You do not run the daemon or the GUI as `root`.
- **Input validation.** The daemon validates profile names before it uses them as file names. It rejects `..`, path separators, drive prefixes, and control characters.
- **Data from devices and peers.** The OpenRGB SDK server and bridge reject packets larger than 8 MiB. They limit color counts to the size of each zone.
- **Configuration file.** ARGBfy writes `config.toml` with mode `0600` on Unix, because the file can contain API keys and passwords.
