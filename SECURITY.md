# Security Policy

## Supported Versions

| Version | Supported |
| --- | --- |
| 1.3.x | Yes |
| 1.2.x | Security fixes only |
| < 1.2.0 | No |

## Report a Vulnerability

Do not open a public GitHub issue for a vulnerability. Send a private report with one of these methods:

- GitHub Security Advisories: <https://github.com/jahkd/ARGBfy/security/advisories/new>
- Email: `me@jahanzaibdurrani.com`

Include the steps to reproduce, the OS, the architecture, and a proof of concept if you have one. We reply to reports in 72 hours or less.

## Security Model

- **No telemetry.** The binaries contain all icons and fonts. ARGBfy sends no network request at startup. It connects only to lighting endpoints that you configure, and to GitHub Releases when you start an update check.
- **Update verification.** The updater checks each download against `SHA256SUMS` or the `.sha256` file and uses HTTPS only. A mismatch or a missing checksum file stops the upgrade. The updater rejects archive paths that contain `..` or that start with `/`.
- **Local IPC only.** The daemon listens on a per-user Unix domain socket (`$XDG_RUNTIME_DIR/argbfy.sock`) on Linux, or on `127.0.0.1:47391` on Windows. On Windows, each request must contain a random token from a file in the profile folder of the user. Each connection has a read and write timeout, so a client that stops cannot block the daemon.
- **Least privilege.** The udev rules give the logged-in user (`TAG+="uaccess"`) access to supported RGB controllers. The group `video` gets access to multicolor LEDs. The rules give no access to SMBus or I2C adapters. The option `argbfy udev --smbus` adds this access. With it, each program of the logged-in user can write to these adapters. You do not run the daemon or the GUI as `root`.
- **Input validation.** The daemon validates profile names before it uses them as file names. It rejects `..`, path separators, drive prefixes, and control characters.
- **Data from devices and peers.** The OpenRGB SDK server and bridge reject packets larger than 8 MiB. They limit color counts to the size of each zone.
- **Configuration file.** ARGBfy writes `config.toml` with mode `0600` on Unix, because the file can contain API keys and passwords. API keys and tokens do not appear in the device list, in errors, or in logs.
