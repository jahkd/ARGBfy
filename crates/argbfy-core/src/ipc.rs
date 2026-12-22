//! JSON-line IPC protocol over a local Unix domain socket (Unix) or localhost TCP (Windows)
//! for daemon <-> CLI/GUI communication.

use crate::color::{LuminosityCurve, Rgb};
use crate::controller::DeviceSnapshot;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// Localhost TCP port used for daemon IPC on non-Unix platforms (Windows).
pub const DEFAULT_TCP_PORT: u16 = 47391;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DaemonRequest {
    Ping,
    List,
    /// Full daemon state: devices, active profile, luminosity and curve.
    Status,
    ApplyProfile {
        profile: String,
        luminosity: Option<u8>,
        curve: LuminosityCurve,
        device: Option<usize>,
        /// Optional zone index (requires device).
        #[serde(default)]
        zone: Option<usize>,
    },
    SetColor {
        color: Rgb,
        luminosity: u8,
        curve: LuminosityCurve,
        device: Option<usize>,
        zone: Option<usize>,
    },
    /// Apply a custom cyclic gradient palette.
    ApplyGradient {
        palette: Vec<Rgb>,
        cycle_leds: usize,
        /// Move the pattern along the LEDs.
        #[serde(default)]
        animate: bool,
        luminosity: u8,
        curve: LuminosityCurve,
        device: Option<usize>,
        #[serde(default)]
        zone: Option<usize>,
    },
    SetMode {
        mode: String,
        color: Option<Rgb>,
        luminosity: Option<u8>,
        device: Option<usize>,
    },
    ResizeZone {
        device: usize,
        zone: usize,
        size: usize,
    },
    /// Re-apply the last lighting command at a new luminosity.
    SetLuminosity {
        luminosity: u8,
        curve: LuminosityCurve,
    },
    /// A client changed a saved profile. Send it again to the controllers that
    /// show it.
    ProfileChanged {
        profile: String,
    },
    /// Re-read config.toml and re-detect all controllers.
    ReloadDevices,
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DaemonResponse {
    Pong {
        version: String,
        devices: usize,
    },
    Devices {
        devices: Vec<DeviceSnapshot>,
    },
    State {
        version: String,
        devices: Vec<DeviceSnapshot>,
        active_profile: Option<String>,
        luminosity: u8,
        curve: LuminosityCurve,
        /// Local devices that exist but that the daemon cannot open.
        #[serde(default)]
        inaccessible: Vec<String>,
    },
    Ok {
        message: String,
        #[serde(default)]
        warnings: Vec<String>,
    },
    Error {
        message: String,
    },
}

#[cfg(unix)]
type IpcStream = std::os::unix::net::UnixStream;
#[cfg(not(unix))]
type IpcStream = std::net::TcpStream;

#[cfg(unix)]
fn connect(socket_path: &Path) -> std::io::Result<IpcStream> {
    IpcStream::connect(socket_path)
}

#[cfg(not(unix))]
fn connect(_socket_path: &Path) -> std::io::Result<IpcStream> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], DEFAULT_TCP_PORT));
    IpcStream::connect_timeout(&addr, CLIENT_WRITE_TIMEOUT)
}

/// Send one request to a running daemon over Unix domain socket (Unix) or localhost TCP (Windows).
pub fn send_request(socket_path: &Path, req: &DaemonRequest) -> std::io::Result<DaemonResponse> {
    exchange(connect(socket_path)?, req)
}

/// Send one request when a daemon runs.
///
/// `Ok(None)` means that no daemon runs, so the caller can open the devices
/// directly. An error means that a daemon is present but did not answer. Then
/// the caller must not open the devices.
pub fn try_request(
    socket_path: &Path,
    req: &DaemonRequest,
) -> std::io::Result<Option<DaemonResponse>> {
    match connect(socket_path) {
        Ok(stream) => exchange(stream, req).map(Some),
        Err(e) if means_absent(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// True when this connection error shows that no daemon runs.
fn means_absent(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{ConnectionRefused, NotFound, TimedOut};
    // Windows sends the connection request to a closed local port again, so the
    // connection can time out. A daemon always accepts, because the operating
    // system completes the connection.
    matches!(e.kind(), NotFound | ConnectionRefused) || (cfg!(windows) && e.kind() == TimedOut)
}

/// True when a daemon is present on the default socket. The daemon can be busy.
pub fn daemon_present() -> bool {
    daemon_present_at(&crate::config::AppConfig::default_socket_path())
}

/// True when a daemon is present on this socket. The daemon can be busy.
pub fn daemon_present_at(socket_path: &Path) -> bool {
    match connect(socket_path) {
        Ok(_) => true,
        Err(e) => !means_absent(&e),
    }
}

fn exchange(mut stream: IpcStream, req: &DaemonRequest) -> std::io::Result<DaemonResponse> {
    stream.set_read_timeout(Some(response_timeout(req)))?;
    stream.set_write_timeout(Some(CLIENT_WRITE_TIMEOUT))?;
    // The file permissions protect a Unix socket. All local accounts can open a
    // TCP port, so each TCP request contains the token of the daemon.
    let token = if cfg!(unix) {
        None
    } else {
        read_token_file(&token_path())
    };
    exchange_json_line(&mut stream, req, token.as_deref())
}

/// File that holds the token of the running daemon (TCP transport only).
/// On Windows, this is in `%LOCALAPPDATA%\ARGBfy`.
pub fn token_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(crate::config::AppConfig::config_dir)
        .join("ARGBfy")
        .join("daemon.token")
}

fn read_token_file(path: &Path) -> Option<String> {
    let token = std::fs::read_to_string(path).ok()?;
    Some(token.trim().to_string()).filter(|t| !t.is_empty())
}

/// Make a random 256-bit token and write it to `path`.
pub fn create_token_file(path: &Path) -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, &token)?;
    Ok(token)
}

/// True when a request line contains the token of the daemon.
pub fn request_has_token(line: &str, token: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
        return false;
    };
    let given = value.get("token").and_then(|t| t.as_str()).unwrap_or("");
    // Compare all bytes, so the time does not show how many are correct.
    given.len() == token.len()
        && given
            .bytes()
            .zip(token.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

fn encode_request(req: &DaemonRequest, token: Option<&str>) -> std::io::Result<String> {
    let invalid = |e| std::io::Error::new(std::io::ErrorKind::InvalidData, e);
    let mut value = serde_json::to_value(req).map_err(invalid)?;
    if let (Some(token), Some(map)) = (token, value.as_object_mut()) {
        map.insert("token".into(), token.into());
    }
    serde_json::to_string(&value).map_err(invalid)
}

const CLIENT_WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// How long a client waits for the daemon. A rescan (ReloadDevices) can take a
/// while with network endpoints configured; everything else answers quickly.
/// Without a bound a hung daemon froze the GUI and tray forever.
fn response_timeout(req: &DaemonRequest) -> std::time::Duration {
    match req {
        DaemonRequest::Ping => std::time::Duration::from_secs(2),
        DaemonRequest::ReloadDevices => std::time::Duration::from_secs(60),
        _ => std::time::Duration::from_secs(20),
    }
}

fn exchange_json_line<S: std::io::Read + Write>(
    stream: &mut S,
    req: &DaemonRequest,
    token: Option<&str>,
) -> std::io::Result<DaemonResponse> {
    let line = encode_request(req, token)?;
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut resp_line = String::new();
    reader.read_line(&mut resp_line)?;
    serde_json::from_str(&resp_line)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Returns true when a daemon answers Ping.
pub fn daemon_available(socket_path: &Path) -> bool {
    matches!(
        send_request(socket_path, &DaemonRequest::Ping),
        Ok(DaemonResponse::Pong { .. })
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_protects_a_request_and_old_daemons_ignore_it() {
        let path = std::env::temp_dir()
            .join(format!("argbfy-token-{}", std::process::id()))
            .join("daemon.token");
        let token = create_token_file(&path).unwrap();
        assert_eq!(token.len(), 64);
        assert_eq!(read_token_file(&path).as_deref(), Some(token.as_str()));
        assert_ne!(create_token_file(&path).unwrap(), token);

        for req in [
            DaemonRequest::Ping,
            DaemonRequest::ResizeZone {
                device: 0,
                zone: 1,
                size: 2,
            },
        ] {
            let line = encode_request(&req, Some(&token)).unwrap();
            assert!(request_has_token(&line, &token));
            assert!(!request_has_token(&line, &token.replace(&token[..1], "x")));
            assert!(serde_json::from_str::<DaemonRequest>(&line).is_ok());
            // A client without a token.
            let old = encode_request(&req, None).unwrap();
            assert!(!old.contains("token"));
            assert!(!request_has_token(&old, &token));
        }
        assert!(!request_has_token("not json", &token));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_silent_daemon_is_present_and_a_dead_socket_is_absent() {
        let sock = std::env::temp_dir().join(format!("argbfy-absent-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock);
        assert!(!daemon_present_at(&sock), "no file");
        assert!(matches!(try_request(&sock, &DaemonRequest::Ping), Ok(None)));

        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        assert!(daemon_present_at(&sock));
        // The daemon is present, but it does not answer.
        assert!(try_request(&sock, &DaemonRequest::Ping).is_err());

        drop(listener);
        assert!(!daemon_present_at(&sock), "file without a listener");
        assert!(matches!(try_request(&sock, &DaemonRequest::Ping), Ok(None)));
        let _ = std::fs::remove_file(&sock);
    }

    #[test]
    fn state_from_an_older_daemon_has_no_inaccessible_devices() {
        let raw = r#"{"status":"state","version":"1.2.1","devices":[],"active_profile":null,"luminosity":80,"curve":"perceptual"}"#;
        match serde_json::from_str(raw).unwrap() {
            DaemonResponse::State { inaccessible, .. } => assert!(inaccessible.is_empty()),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn legacy_apply_profile_without_zone_deserializes() {
        let raw = r#"{"op":"apply_profile","profile":"Dark Zero","luminosity":null,"curve":"perceptual","device":null}"#;
        let req: DaemonRequest = serde_json::from_str(raw).unwrap();
        match req {
            DaemonRequest::ApplyProfile { zone, profile, .. } => {
                assert!(zone.is_none());
                assert_eq!(profile, "Dark Zero");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn gradient_request_roundtrips() {
        let req = DaemonRequest::ApplyGradient {
            palette: vec![Rgb::new(255, 0, 0), Rgb::new(0, 0, 255)],
            cycle_leds: 16,
            animate: true,
            luminosity: 40,
            curve: LuminosityCurve::Linear,
            device: Some(0),
            zone: Some(2),
        };
        let s = serde_json::to_string(&req).unwrap();
        let back: DaemonRequest = serde_json::from_str(&s).unwrap();
        assert!(matches!(
            back,
            DaemonRequest::ApplyGradient {
                zone: Some(2),
                animate: true,
                ..
            }
        ));
    }

    #[test]
    fn gradient_request_without_animate_is_still() {
        let raw = r##"{"op":"apply_gradient","palette":[{"r":255,"g":0,"b":0}],"cycle_leds":12,"luminosity":50,"curve":"linear","device":null}"##;
        let req: DaemonRequest = serde_json::from_str(raw).unwrap();
        assert!(matches!(
            req,
            DaemonRequest::ApplyGradient { animate: false, .. }
        ));
    }
}
