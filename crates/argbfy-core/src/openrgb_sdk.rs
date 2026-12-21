//! Optional OpenRGB SDK v6 wire-compatible TCP Server & Client Bridge.
//!
//! - Default port: 6742 ("ORGB" on a phone keypad), disabled by default in config.toml.
//! - Server lets existing OpenRGB SDK apps (Artemis, Aurora, game integrations) control
//!   ARGBfy controllers natively without OpenRGB installed.
//! - Client bridge connects to an existing OpenRGB SDK server over TcpTransport and
//!   exposes its controllers as ARGBfy RgbControllers.

use crate::color::Rgb;
use crate::config::OpenRgbBridgeEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{TcpStreamHandle, TcpTransport};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};

pub const OPENRGB_SDK_MAGIC: &[u8; 4] = b"ORGB";
pub const OPENRGB_SDK_DEFAULT_PORT: u16 = 6742;
/// Highest OpenRGB SDK protocol version whose controller-data layout we encode.
/// Clients that negotiate a lower version get the matching older layout.
pub const OPENRGB_SDK_PROTOCOL_VERSION: u32 = 4;
/// Largest SDK packet payload accepted from a network peer (server and bridge client).
pub const MAX_SDK_PACKET_SIZE: u32 = 8 * 1024 * 1024;

pub const PKT_REQUEST_CONTROLLER_COUNT: u32 = 0;
pub const PKT_REQUEST_CONTROLLER_DATA: u32 = 1;
pub const PKT_REQUEST_PROTOCOL_VERSION: u32 = 40;
pub const PKT_SET_CLIENT_NAME: u32 = 50;
pub const PKT_RESIZE_ZONE: u32 = 1000;
pub const PKT_UPDATE_LEDS: u32 = 1050;
pub const PKT_UPDATE_ZONE_LEDS: u32 = 1051;
pub const PKT_UPDATE_SINGLE_LED: u32 = 1052;
pub const PKT_UPDATE_MODE: u32 = 1101;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkPacketHeader {
    pub dev_id: u32,
    pub pkt_id: u32,
    pub pkt_size: u32,
}

pub fn encode_packet(dev_id: u32, pkt_id: u32, payload: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(16 + payload.len());
    buf.extend_from_slice(OPENRGB_SDK_MAGIC);
    buf.extend_from_slice(&dev_id.to_le_bytes());
    buf.extend_from_slice(&pkt_id.to_le_bytes());
    buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    buf.extend_from_slice(payload);
    buf
}

pub fn decode_header(bytes: &[u8; 16]) -> Result<SdkPacketHeader> {
    if &bytes[0..4] != OPENRGB_SDK_MAGIC {
        return Err(ControllerError::Protocol(
            "invalid OpenRGB SDK magic".into(),
        ));
    }
    Ok(SdkPacketHeader {
        dev_id: u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
        pkt_id: u32::from_le_bytes(bytes[8..12].try_into().unwrap()),
        pkt_size: u32::from_le_bytes(bytes[12..16].try_into().unwrap()),
    })
}

fn push_string(buf: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len = (bytes.len() + 1) as u16;
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(bytes);
    buf.push(0);
}

fn read_string(data: &[u8], cursor: &mut usize) -> String {
    if *cursor + 2 > data.len() {
        return String::new();
    }
    let len = u16::from_le_bytes([data[*cursor], data[*cursor + 1]]) as usize;
    *cursor += 2;
    let end = (*cursor + len).min(data.len());
    let slice = &data[*cursor..end];
    *cursor = end;
    let trimmed = slice.strip_suffix(&[0]).unwrap_or(slice);
    String::from_utf8_lossy(trimmed).to_string()
}

/// Encode an ARGBfy RgbController into an OpenRGB SDK controller data block
/// using the newest layout this server supports.
pub fn encode_controller_data(ctrl: &dyn RgbController) -> Vec<u8> {
    encode_controller_data_versioned(ctrl, OPENRGB_SDK_PROTOCOL_VERSION)
}

/// Encode a controller data block for a specific (negotiated) SDK protocol version.
///
/// Field gating follows OpenRGB `RGBController::GetDeviceDescription`:
/// - v1+: vendor string
/// - v3+: mode brightness_min / brightness_max / brightness
/// - v4+: per-zone segment list
pub fn encode_controller_data_versioned(ctrl: &dyn RgbController, protocol: u32) -> Vec<u8> {
    let protocol = protocol.min(OPENRGB_SDK_PROTOCOL_VERSION);
    let mut body = Vec::new();
    let info = ctrl.info();
    let dev_type: i32 = match info.device_type {
        DeviceType::Motherboard => 0,
        DeviceType::Memory => 1,
        DeviceType::Gpu => 2,
        DeviceType::Cooler => 3,
        DeviceType::LedStrip | DeviceType::FanHub => 4,
        DeviceType::Peripheral => 5,
        DeviceType::Case | DeviceType::PowerSupply | DeviceType::Storage => 12,
        DeviceType::Network => 10,
    };
    body.extend_from_slice(&dev_type.to_le_bytes());
    push_string(&mut body, &info.name);
    if protocol >= 1 {
        push_string(&mut body, &info.vendor);
    }
    push_string(&mut body, &info.description);
    push_string(&mut body, &info.firmware);
    push_string(&mut body, &info.serial);
    push_string(&mut body, &info.location);

    // Modes
    let modes = ctrl.modes();
    body.extend_from_slice(&(modes.len() as u16).to_le_bytes());
    body.extend_from_slice(&(ctrl.active_mode() as i32).to_le_bytes());
    for m in modes {
        push_string(&mut body, &m.name);
        body.extend_from_slice(&(m.value as i32).to_le_bytes());
        body.extend_from_slice(&0u32.to_le_bytes()); // flags
        body.extend_from_slice(&0u32.to_le_bytes()); // speed_min
        body.extend_from_slice(&0u32.to_le_bytes()); // speed_max
        if protocol >= 3 {
            body.extend_from_slice(&0u32.to_le_bytes()); // brightness_min
            body.extend_from_slice(&100u32.to_le_bytes()); // brightness_max
        }
        body.extend_from_slice(&0u32.to_le_bytes()); // colors_min
        body.extend_from_slice(&0u32.to_le_bytes()); // colors_max
        body.extend_from_slice(&0u32.to_le_bytes()); // speed
        if protocol >= 3 {
            body.extend_from_slice(&100u32.to_le_bytes()); // brightness
        }
        body.extend_from_slice(&0u32.to_le_bytes()); // direction
        body.extend_from_slice(&1u32.to_le_bytes()); // color_mode (PerLed)
        body.extend_from_slice(&0u16.to_le_bytes()); // colors_len
    }

    // Zones
    let zones = ctrl.zones();
    body.extend_from_slice(&(zones.len() as u16).to_le_bytes());
    for z in zones {
        push_string(&mut body, &z.name);
        let zt: i32 = match z.zone_type {
            ZoneType::Single => 0,
            ZoneType::Linear => 1,
            ZoneType::Matrix => 2,
        };
        body.extend_from_slice(&zt.to_le_bytes());
        body.extend_from_slice(&(z.leds_min as u32).to_le_bytes());
        body.extend_from_slice(&(z.leds_max as u32).to_le_bytes());
        body.extend_from_slice(&(z.leds_count as u32).to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes()); // matrix_len
        if protocol >= 4 {
            body.extend_from_slice(&0u16.to_le_bytes()); // segments_len (v4)
        }
    }

    // LEDs + Colors
    let total = ctrl.total_leds();
    body.extend_from_slice(&(total as u16).to_le_bytes());
    for i in 0..total {
        push_string(&mut body, &format!("LED {i}"));
        body.extend_from_slice(&(i as u32).to_le_bytes());
    }
    body.extend_from_slice(&(total as u16).to_le_bytes());
    for _ in 0..total {
        body.extend_from_slice(&0u32.to_le_bytes());
    }

    // Prepend total block size (u32 LE)
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

pub fn encode_update_leds_payload(colors: &[Rgb]) -> Vec<u8> {
    let data_size = (4 + 2 + colors.len() * 4) as u32;
    let mut out = Vec::with_capacity(data_size as usize);
    out.extend_from_slice(&data_size.to_le_bytes());
    out.extend_from_slice(&(colors.len() as u16).to_le_bytes());
    for c in colors {
        out.extend_from_slice(&[c.r, c.g, c.b, 0]);
    }
    out
}

pub fn decode_update_leds_payload(data: &[u8]) -> Result<Vec<Rgb>> {
    if data.len() < 6 {
        return Err(ControllerError::Protocol(
            "UPDATE_LEDS payload too short".into(),
        ));
    }
    let count = u16::from_le_bytes([data[4], data[5]]) as usize;
    let mut colors = Vec::with_capacity(count);
    for i in 0..count {
        let off = 6 + i * 4;
        if off + 3 > data.len() {
            break;
        }
        colors.push(Rgb::new(data[off], data[off + 1], data[off + 2]));
    }
    Ok(colors)
}

/// Per-connection SDK server state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SdkSession {
    /// Protocol version negotiated via REQUEST_PROTOCOL_VERSION. OpenRGB treats a
    /// client that never negotiates as protocol 0.
    pub protocol: u32,
}

fn read_u32(payload: &[u8], off: usize) -> Option<u32> {
    payload
        .get(off..off + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
}

fn read_colors(payload: &[u8], start: usize, count: usize, limit: usize) -> Vec<Rgb> {
    let take = count.min(limit);
    let mut colors = Vec::with_capacity(take);
    for i in 0..take {
        let off = start + i * 4;
        if off + 3 > payload.len() {
            break;
        }
        colors.push(Rgb::new(payload[off], payload[off + 1], payload[off + 2]));
    }
    colors
}

/// Handle a single OpenRGB SDK request packet against a shared list of ARGBfy controllers.
///
/// Stateless convenience wrapper: assumes the client speaks the newest protocol version.
/// The TCP server uses [`handle_sdk_request_with_session`] so per-connection negotiation
/// is honoured.
pub fn handle_sdk_request(
    hdr: &SdkPacketHeader,
    payload: &[u8],
    controllers: &mut [Box<dyn RgbController>],
) -> Option<Vec<u8>> {
    let mut session = SdkSession {
        protocol: OPENRGB_SDK_PROTOCOL_VERSION,
    };
    handle_sdk_request_with_session(&mut session, hdr, payload, controllers)
}

/// Handle a single OpenRGB SDK request packet, tracking negotiated protocol in `session`.
pub fn handle_sdk_request_with_session(
    session: &mut SdkSession,
    hdr: &SdkPacketHeader,
    payload: &[u8],
    controllers: &mut [Box<dyn RgbController>],
) -> Option<Vec<u8>> {
    match hdr.pkt_id {
        PKT_REQUEST_PROTOCOL_VERSION => {
            let client_ver = read_u32(payload, 0).unwrap_or(0);
            let negotiated = client_ver.min(OPENRGB_SDK_PROTOCOL_VERSION);
            session.protocol = negotiated;
            Some(encode_packet(
                0,
                PKT_REQUEST_PROTOCOL_VERSION,
                &negotiated.to_le_bytes(),
            ))
        }
        PKT_REQUEST_CONTROLLER_COUNT => {
            let count = controllers.len() as u32;
            Some(encode_packet(
                0,
                PKT_REQUEST_CONTROLLER_COUNT,
                &count.to_le_bytes(),
            ))
        }
        PKT_REQUEST_CONTROLLER_DATA => {
            // OpenRGB clients send their protocol version as the request payload; fall
            // back to the per-connection negotiated version otherwise.
            let protocol = read_u32(payload, 0)
                .unwrap_or(session.protocol)
                .min(OPENRGB_SDK_PROTOCOL_VERSION);
            let block = controllers
                .get(hdr.dev_id as usize)
                .map(|ctrl| encode_controller_data_versioned(ctrl.as_ref(), protocol))
                // Out-of-range index: reply with an empty data packet so the client
                // never blocks waiting for a reply that will not come.
                .unwrap_or_default();
            Some(encode_packet(
                hdr.dev_id,
                PKT_REQUEST_CONTROLLER_DATA,
                &block,
            ))
        }
        PKT_SET_CLIENT_NAME => None,
        PKT_UPDATE_LEDS => {
            if let Some(ctrl) = controllers.get_mut(hdr.dev_id as usize) {
                if payload.len() >= 6 {
                    let count = u16::from_le_bytes([payload[4], payload[5]]) as usize;
                    let colors = read_colors(payload, 6, count, ctrl.total_leds());
                    let _ = ctrl.set_all_leds(&colors);
                }
            }
            None
        }
        PKT_UPDATE_ZONE_LEDS => {
            if payload.len() >= 10 {
                let zone_idx = u32::from_le_bytes(payload[4..8].try_into().unwrap()) as usize;
                let count = u16::from_le_bytes([payload[8], payload[9]]) as usize;
                if let Some(ctrl) = controllers.get_mut(hdr.dev_id as usize) {
                    if let Some(zone_len) = ctrl.zones().get(zone_idx).map(|z| z.leds_count) {
                        let colors = read_colors(payload, 10, count, zone_len);
                        let _ = ctrl.set_zone_leds(zone_idx, &colors);
                    }
                }
            }
            None
        }
        PKT_RESIZE_ZONE => {
            if payload.len() >= 8 {
                let zone_idx = i32::from_le_bytes(payload[0..4].try_into().unwrap()) as usize;
                let new_size = i32::from_le_bytes(payload[4..8].try_into().unwrap()) as usize;
                if let Some(ctrl) = controllers.get_mut(hdr.dev_id as usize) {
                    let _ = ctrl.resize_zone(zone_idx, new_size);
                }
            }
            None
        }
        _ => None,
    }
}

/// Lock the shared controller list, recovering from a poisoned mutex (a driver that
/// panicked mid-request must not take the whole SDK server down with it).
fn lock_controllers(
    m: &Mutex<Vec<Box<dyn RgbController>>>,
) -> MutexGuard<'_, Vec<Box<dyn RgbController>>> {
    match m.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

/// Optional background TCP listener serving the OpenRGB SDK protocol on 127.0.0.1:<port>.
pub fn spawn_sdk_server(
    port: u16,
    controllers: Arc<Mutex<Vec<Box<dyn RgbController>>>>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    Ok(std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let ctrls = controllers.clone();
            std::thread::spawn(move || handle_tcp_client(stream, ctrls));
        }
    }))
}

fn handle_tcp_client(mut stream: TcpStream, controllers: Arc<Mutex<Vec<Box<dyn RgbController>>>>) {
    let mut session = SdkSession::default();
    let mut hdr_buf = [0u8; 16];
    while stream.read_exact(&mut hdr_buf).is_ok() {
        let Ok(hdr) = decode_header(&hdr_buf) else {
            break;
        };
        if hdr.pkt_size > MAX_SDK_PACKET_SIZE {
            break;
        }
        let mut payload = vec![0u8; hdr.pkt_size as usize];
        if !payload.is_empty() && stream.read_exact(&mut payload).is_err() {
            break;
        }
        let reply = {
            let mut guard = lock_controllers(&controllers);
            handle_sdk_request_with_session(&mut session, &hdr, &payload, &mut guard)
        };
        if let Some(bytes) = reply {
            if stream.write_all(&bytes).is_err() {
                break;
            }
        }
    }
}

// ============================================================================
// OpenRGB SDK Client Bridge Driver
// ============================================================================

/// Read one SDK packet (header + payload) from a peer, refusing payloads larger than
/// [`MAX_SDK_PACKET_SIZE`] so a hostile or broken server cannot make us allocate 4 GiB.
fn read_sdk_packet(stream: &mut dyn TcpStreamHandle) -> Result<(SdkPacketHeader, Vec<u8>)> {
    let mut hdr_buf = [0u8; 16];
    stream.read_exact(&mut hdr_buf)?;
    let hdr = decode_header(&hdr_buf)?;
    if hdr.pkt_size > MAX_SDK_PACKET_SIZE {
        return Err(ControllerError::Protocol(format!(
            "OpenRGB SDK packet is too large: {} bytes. The maximum is {MAX_SDK_PACKET_SIZE} bytes.",
            hdr.pkt_size
        )));
    }
    let mut body = vec![0u8; hdr.pkt_size as usize];
    if !body.is_empty() {
        stream.read_exact(&mut body)?;
    }
    Ok((hdr, body))
}

pub struct OpenRgbBridgeDriver;

impl OpenRgbBridgeDriver {
    pub fn descriptor() -> DriverDescriptor {
        DriverDescriptor {
            id: "openrgb-sdk-bridge",
            vendor: "OpenRGB SDK",
            protocol: "OpenRGB SDK v6 TCP Bridge (port 6742)",
            devices: Vec::new(),
        }
    }

    pub fn connect(
        ep: &OpenRgbBridgeEndpoint,
        transport: Arc<dyn TcpTransport>,
    ) -> Result<Vec<Box<dyn RgbController>>> {
        let addr = format!("{}:{}", ep.host, ep.port);
        let mut stream = transport.connect(&addr, 1500)?;

        // Send client name + request controller count
        stream.write_all(&encode_packet(0, PKT_SET_CLIENT_NAME, b"ARGBfy\0"))?;
        stream.write_all(&encode_packet(0, PKT_REQUEST_CONTROLLER_COUNT, &[]))?;

        let (_hdr, body) = read_sdk_packet(stream.as_mut())?;
        let count = if body.len() >= 4 {
            u32::from_le_bytes(body[0..4].try_into().unwrap())
        } else {
            0
        };

        let mut out: Vec<Box<dyn RgbController>> = Vec::new();
        for dev_id in 0..count {
            stream.write_all(&encode_packet(dev_id, PKT_REQUEST_CONTROLLER_DATA, &[]))?;
            let Ok((_dhdr, dbody)) = read_sdk_packet(stream.as_mut()) else {
                break;
            };
            if dbody.is_empty() {
                // Server had no controller at this index.
                continue;
            }
            let mut cursor = 8usize; // skip data_size (4) + device_type (4)
            let remote_name = read_string(&dbody, &mut cursor);
            let name = if ep.name.is_empty() {
                if remote_name.is_empty() {
                    format!("OpenRGB Bridge #{dev_id} ({addr})")
                } else {
                    format!("{remote_name} (OpenRGB Bridge)")
                }
            } else {
                format!("{} #{dev_id}", ep.name)
            };
            out.push(Box::new(OpenRgbBridgeController {
                addr: addr.clone(),
                dev_id,
                transport: transport.clone(),
                info: DeviceInfo {
                    driver: "openrgb-sdk-bridge".into(),
                    vendor: "OpenRGB SDK".into(),
                    name,
                    description: format!("Bridged OpenRGB SDK controller #{dev_id} at {addr}"),
                    device_type: DeviceType::Network,
                    vendor_id: 0,
                    product_id: dev_id as u16,
                    firmware: String::new(),
                    serial: format!("openrgb-{addr}-{dev_id}"),
                    location: format!("openrgb://{addr}/{dev_id}"),
                },
                zones: vec![Zone {
                    name: "Bridged Zone".into(),
                    zone_type: ZoneType::Linear,
                    leds_count: 16,
                    leds_min: 1,
                    leds_max: 512,
                }],
                modes: vec![Mode::direct(0)],
                active_mode: 0,
            }));
        }
        Ok(out)
    }
}

pub struct OpenRgbBridgeController {
    addr: String,
    dev_id: u32,
    transport: Arc<dyn TcpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl OpenRgbBridgeController {
    fn send_leds(&self, colors: &[Rgb]) -> Result<()> {
        let mut stream: Box<dyn TcpStreamHandle> = self.transport.connect(&self.addr, 1500)?;
        let payload = encode_update_leds_payload(colors);
        stream.write_all(&encode_packet(self.dev_id, PKT_UPDATE_LEDS, &payload))?;
        Ok(())
    }
}

impl RgbController for OpenRgbBridgeController {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }
    fn zones(&self) -> &[Zone] {
        &self.zones
    }
    fn modes(&self) -> &[Mode] {
        &self.modes
    }
    fn active_mode(&self) -> usize {
        self.active_mode
    }

    fn resize_zone(&mut self, zone_idx: usize, new_size: usize) -> Result<()> {
        let zones_len = self.zones.len();
        let z = self
            .zones
            .get_mut(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, zones_len))?;
        if !(z.leds_min..=z.leds_max).contains(&new_size) {
            return Err(ControllerError::InvalidZoneSize {
                zone: z.name.clone(),
                size: new_size,
                min: z.leds_min,
                max: z.leds_max,
            });
        }
        z.leds_count = new_size;
        Ok(())
    }

    fn set_mode(&mut self, mode_idx: usize, color: Option<Rgb>, _b: Option<u8>) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        if let Some(c) = color {
            let count = self.zones[0].leds_count;
            return self.send_leds(&vec![c; count]);
        }
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        self.send_leds(colors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::LifxEndpoint;
    use crate::drivers::lifx::LifxDriver;
    use crate::transport::{MockTcpStream, MockTcpTransport, MockUdpTransport};

    #[test]
    fn sdk_server_and_client_bridge_roundtrip() {
        // Build a mock controller to serve via handle_sdk_request
        let udp = Arc::new(MockUdpTransport::new());
        let lifx = LifxDriver::connect(
            &LifxEndpoint {
                host: "10.0.0.5".into(),
                port: 56700,
                name: "Test Bulb".into(),
            },
            udp.clone(),
        );
        let mut ctrls: Vec<Box<dyn RgbController>> = vec![lifx];

        // 1. Protocol version negotiation
        let ver_pkt = encode_packet(0, PKT_REQUEST_PROTOCOL_VERSION, &6u32.to_le_bytes());
        let hdr = decode_header(ver_pkt[0..16].try_into().unwrap()).unwrap();
        let reply = handle_sdk_request(&hdr, &ver_pkt[16..], &mut ctrls).unwrap();
        assert_eq!(
            u32::from_le_bytes(reply[16..20].try_into().unwrap()),
            OPENRGB_SDK_PROTOCOL_VERSION
        );

        // 2. Controller count & data
        let count_reply = handle_sdk_request(
            &SdkPacketHeader {
                dev_id: 0,
                pkt_id: PKT_REQUEST_CONTROLLER_COUNT,
                pkt_size: 0,
            },
            &[],
            &mut ctrls,
        )
        .unwrap();
        assert_eq!(
            u32::from_le_bytes(count_reply[16..20].try_into().unwrap()),
            1
        );

        let data_reply = handle_sdk_request(
            &SdkPacketHeader {
                dev_id: 0,
                pkt_id: PKT_REQUEST_CONTROLLER_DATA,
                pkt_size: 0,
            },
            &[],
            &mut ctrls,
        )
        .unwrap();

        // 3. UPDATE_LEDS forwards to ARGBfy controller
        let led_payload = encode_update_leds_payload(&[Rgb::new(0x10, 0x80, 0xFF)]);
        handle_sdk_request(
            &SdkPacketHeader {
                dev_id: 0,
                pkt_id: PKT_UPDATE_LEDS,
                pkt_size: led_payload.len() as u32,
            },
            &led_payload,
            &mut ctrls,
        );
        assert_eq!(udp.state.lock().unwrap().sent.len(), 1);

        // 4. Client bridge connects over MockTcpTransport using those server replies
        let tcp = Arc::new(MockTcpTransport::new());
        let stream = MockTcpStream::new();
        stream.push_read_bytes(count_reply);
        stream.push_read_bytes(data_reply);
        tcp.add_endpoint("127.0.0.1:6742", stream.clone());

        let ep = OpenRgbBridgeEndpoint {
            host: "127.0.0.1".into(),
            port: 6742,
            name: String::new(),
        };
        let mut bridged = OpenRgbBridgeDriver::connect(&ep, tcp).unwrap();
        assert_eq!(bridged.len(), 1);
        assert!(bridged[0].info().name.contains("Test Bulb"));
        bridged[0]
            .set_all_leds(&[Rgb::new(255, 128, 0); 4])
            .unwrap();
        let written = stream.written_bytes();
        assert!(written.windows(4).any(|w| w == OPENRGB_SDK_MAGIC));
    }

    /// Minimal controller that records every set_zone_leds call.
    struct RecordingCtrl {
        info: DeviceInfo,
        zones: Vec<Zone>,
        modes: Vec<Mode>,
        calls: Arc<Mutex<Vec<(usize, usize)>>>,
    }

    type Calls = Arc<Mutex<Vec<(usize, usize)>>>;

    fn recording_ctrl(zone_sizes: &[usize]) -> (RecordingCtrl, Calls) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let ctrl = RecordingCtrl {
            info: DeviceInfo {
                driver: "test".into(),
                vendor: "TestVendor".into(),
                name: "Rec".into(),
                description: String::new(),
                device_type: DeviceType::LedStrip,
                vendor_id: 0,
                product_id: 0,
                firmware: String::new(),
                serial: String::new(),
                location: String::new(),
            },
            zones: zone_sizes
                .iter()
                .enumerate()
                .map(|(i, &n)| Zone {
                    name: format!("Z{i}"),
                    zone_type: ZoneType::Linear,
                    leds_count: n,
                    leds_min: n,
                    leds_max: n,
                })
                .collect(),
            modes: vec![Mode::direct(0), Mode::direct(1)],
            calls: calls.clone(),
        };
        (ctrl, calls)
    }

    impl RgbController for RecordingCtrl {
        fn info(&self) -> &DeviceInfo {
            &self.info
        }
        fn zones(&self) -> &[Zone] {
            &self.zones
        }
        fn modes(&self) -> &[Mode] {
            &self.modes
        }
        fn active_mode(&self) -> usize {
            0
        }
        fn resize_zone(&mut self, _zone_idx: usize, _new_size: usize) -> Result<()> {
            Ok(())
        }
        fn set_mode(&mut self, _m: usize, _c: Option<Rgb>, _b: Option<u8>) -> Result<()> {
            Ok(())
        }
        fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
            self.calls.lock().unwrap().push((zone_idx, colors.len()));
            Ok(())
        }
    }

    fn hdr(dev_id: u32, pkt_id: u32, payload: &[u8]) -> SdkPacketHeader {
        SdkPacketHeader {
            dev_id,
            pkt_id,
            pkt_size: payload.len() as u32,
        }
    }

    fn zone_leds_payload(zone: u32, n: usize) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&((10 + n * 4) as u32).to_le_bytes());
        p.extend_from_slice(&zone.to_le_bytes());
        p.extend_from_slice(&(n as u16).to_le_bytes());
        for _ in 0..n {
            p.extend_from_slice(&[1, 2, 3, 0]);
        }
        p
    }

    fn local_ep() -> OpenRgbBridgeEndpoint {
        OpenRgbBridgeEndpoint {
            host: "127.0.0.1".into(),
            port: 6742,
            name: String::new(),
        }
    }

    #[test]
    fn sdk_update_zone_leds_truncates_to_zone_size() {
        let (ctrl, calls) = recording_ctrl(&[4, 6]);
        let mut ctrls: Vec<Box<dyn RgbController>> = vec![Box::new(ctrl)];
        let p = zone_leds_payload(1, 65535);
        handle_sdk_request(&hdr(0, PKT_UPDATE_ZONE_LEDS, &p), &p, &mut ctrls);
        // The server ignores a zone index that is out of range.
        let p = zone_leds_payload(7, 3);
        handle_sdk_request(&hdr(0, PKT_UPDATE_ZONE_LEDS, &p), &p, &mut ctrls);
        assert_eq!(*calls.lock().unwrap(), vec![(1, 6)]);
    }

    #[test]
    fn sdk_update_leds_splits_per_zone_and_truncates() {
        let (ctrl, calls) = recording_ctrl(&[4, 6]);
        let mut ctrls: Vec<Box<dyn RgbController>> = vec![Box::new(ctrl)];
        let p = encode_update_leds_payload(&vec![Rgb::new(9, 9, 9); 65535]);
        handle_sdk_request(&hdr(0, PKT_UPDATE_LEDS, &p), &p, &mut ctrls);
        assert_eq!(*calls.lock().unwrap(), vec![(0, 4), (1, 6)]);
    }

    #[test]
    fn sdk_controller_data_out_of_range_gets_empty_reply() {
        let (ctrl, _) = recording_ctrl(&[4]);
        let mut ctrls: Vec<Box<dyn RgbController>> = vec![Box::new(ctrl)];
        let reply = handle_sdk_request(&hdr(5, PKT_REQUEST_CONTROLLER_DATA, &[]), &[], &mut ctrls)
            .expect("server must always reply to REQUEST_CONTROLLER_DATA");
        let h = decode_header(reply[0..16].try_into().unwrap()).unwrap();
        assert_eq!(h.dev_id, 5);
        assert_eq!(h.pkt_id, PKT_REQUEST_CONTROLLER_DATA);
        assert_eq!(h.pkt_size, 0);
        assert_eq!(reply.len(), 16);
    }

    #[test]
    fn sdk_controller_data_layout_follows_negotiated_version() {
        let (ctrl, _) = recording_ctrl(&[4, 6]);
        let modes = 2usize;
        let zones = 2usize;
        let len = |v| encode_controller_data_versioned(&ctrl, v).len();
        let vendor_len = 2 + "TestVendor".len() + 1;
        assert_eq!(len(1) - len(0), vendor_len);
        assert_eq!(len(2), len(1));
        assert_eq!(len(3) - len(2), modes * 12);
        assert_eq!(len(4) - len(3), zones * 2);
        assert_eq!(len(99), len(4));
        for v in 0..=4 {
            let b = encode_controller_data_versioned(&ctrl, v);
            assert_eq!(
                u32::from_le_bytes(b[0..4].try_into().unwrap()) as usize,
                b.len()
            );
        }

        // A session without negotiation gets v0. After it negotiates v2, it gets v2.
        let mut ctrls: Vec<Box<dyn RgbController>> = vec![Box::new(ctrl)];
        let mut session = SdkSession::default();
        let r = handle_sdk_request_with_session(
            &mut session,
            &hdr(0, PKT_REQUEST_CONTROLLER_DATA, &[]),
            &[],
            &mut ctrls,
        )
        .unwrap();
        let v0_len = r.len() - 16;
        let ver = 2u32.to_le_bytes();
        let r = handle_sdk_request_with_session(
            &mut session,
            &hdr(0, PKT_REQUEST_PROTOCOL_VERSION, &ver),
            &ver,
            &mut ctrls,
        )
        .unwrap();
        assert_eq!(u32::from_le_bytes(r[16..20].try_into().unwrap()), 2);
        assert_eq!(session.protocol, 2);
        let r = handle_sdk_request_with_session(
            &mut session,
            &hdr(0, PKT_REQUEST_CONTROLLER_DATA, &[]),
            &[],
            &mut ctrls,
        )
        .unwrap();
        assert_eq!(r.len() - 16, v0_len + vendor_len);
        // The server uses the version in the request payload, up to its own maximum.
        let ver = 9u32.to_le_bytes();
        let r = handle_sdk_request_with_session(
            &mut session,
            &hdr(0, PKT_REQUEST_CONTROLLER_DATA, &ver),
            &ver,
            &mut ctrls,
        )
        .unwrap();
        assert_eq!(
            r.len() - 16,
            encode_controller_data(ctrls[0].as_ref()).len()
        );
    }

    #[test]
    fn sdk_lock_recovers_from_poisoned_mutex() {
        let (ctrl, _) = recording_ctrl(&[1]);
        let shared: Arc<Mutex<Vec<Box<dyn RgbController>>>> =
            Arc::new(Mutex::new(vec![Box::new(ctrl)]));
        let s2 = shared.clone();
        let _ = std::thread::spawn(move || {
            let _g = s2.lock().unwrap();
            panic!("simulated driver panic");
        })
        .join();
        assert!(shared.is_poisoned());
        assert_eq!(lock_controllers(&shared).len(), 1);
    }

    #[test]
    fn bridge_rejects_oversized_packet() {
        let tcp = Arc::new(MockTcpTransport::new());
        let stream = MockTcpStream::new();
        let mut h = Vec::new();
        h.extend_from_slice(OPENRGB_SDK_MAGIC);
        h.extend_from_slice(&0u32.to_le_bytes());
        h.extend_from_slice(&PKT_REQUEST_CONTROLLER_COUNT.to_le_bytes());
        h.extend_from_slice(&u32::MAX.to_le_bytes());
        stream.push_read_bytes(h);
        tcp.add_endpoint("127.0.0.1:6742", stream);
        let err = OpenRgbBridgeDriver::connect(&local_ep(), tcp)
            .err()
            .expect("must fail");
        assert!(matches!(err, ControllerError::Protocol(_)));
    }

    #[test]
    fn bridge_skips_empty_controller_data_reply() {
        let tcp = Arc::new(MockTcpTransport::new());
        let stream = MockTcpStream::new();
        stream.push_read_bytes(encode_packet(
            0,
            PKT_REQUEST_CONTROLLER_COUNT,
            &1u32.to_le_bytes(),
        ));
        stream.push_read_bytes(encode_packet(0, PKT_REQUEST_CONTROLLER_DATA, &[]));
        tcp.add_endpoint("127.0.0.1:6742", stream);
        assert!(OpenRgbBridgeDriver::connect(&local_ep(), tcp)
            .unwrap()
            .is_empty());
    }
}
