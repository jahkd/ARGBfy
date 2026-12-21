//! JSON-line IPC protocol over a local Unix domain socket (Unix) or localhost TCP (Windows)
//! for daemon <-> CLI/GUI communication.

use crate::color::{LuminosityCurve, Rgb};
use crate::controller::DeviceSnapshot;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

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

/// Send one request to a running daemon over Unix domain socket (Unix) or localhost TCP (Windows).
#[cfg(unix)]
pub fn send_request(socket_path: &Path, req: &DaemonRequest) -> std::io::Result<DaemonResponse> {
    let mut stream = std::os::unix::net::UnixStream::connect(socket_path)?;
    stream.set_read_timeout(Some(response_timeout(req)))?;
    stream.set_write_timeout(Some(CLIENT_WRITE_TIMEOUT))?;
    exchange_json_line(&mut stream, req)
}

#[cfg(not(unix))]
pub fn send_request(_socket_path: &Path, req: &DaemonRequest) -> std::io::Result<DaemonResponse> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], DEFAULT_TCP_PORT));
    let mut stream = std::net::TcpStream::connect_timeout(&addr, CLIENT_WRITE_TIMEOUT)?;
    stream.set_read_timeout(Some(response_timeout(req)))?;
    stream.set_write_timeout(Some(CLIENT_WRITE_TIMEOUT))?;
    exchange_json_line(&mut stream, req)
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
) -> std::io::Result<DaemonResponse> {
    let line = serde_json::to_string(req)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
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
            luminosity: 40,
            curve: LuminosityCurve::Linear,
            device: Some(0),
            zone: Some(2),
        };
        let s = serde_json::to_string(&req).unwrap();
        let back: DaemonRequest = serde_json::from_str(&s).unwrap();
        assert!(matches!(
            back,
            DaemonRequest::ApplyGradient { zone: Some(2), .. }
        ));
    }
}
