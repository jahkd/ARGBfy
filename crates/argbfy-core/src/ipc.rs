//! JSON-line IPC protocol over a local Unix domain socket for daemon <-> CLI communication.

use crate::color::{LuminosityCurve, Rgb};
use crate::controller::DeviceSnapshot;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DaemonRequest {
    Ping,
    List,
    ApplyProfile {
        profile: String,
        luminosity: Option<u8>,
        curve: LuminosityCurve,
        device: Option<usize>,
    },
    SetColor {
        color: Rgb,
        luminosity: u8,
        curve: LuminosityCurve,
        device: Option<usize>,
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
    Ok {
        message: String,
        #[serde(default)]
        warnings: Vec<String>,
    },
    Error {
        message: String,
    },
}

/// Send one request to a running daemon over a Unix domain socket.
pub fn send_request(socket_path: &Path, req: &DaemonRequest) -> std::io::Result<DaemonResponse> {
    let mut stream = UnixStream::connect(socket_path)?;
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
