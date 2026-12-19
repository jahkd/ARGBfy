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
use std::sync::{Arc, Mutex};

pub const OPENRGB_SDK_MAGIC: &[u8; 4] = b"ORGB";
pub const OPENRGB_SDK_DEFAULT_PORT: u16 = 6742;
pub const OPENRGB_SDK_PROTOCOL_VERSION: u32 = 4;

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

/// Encode an ARGBfy RgbController into an OpenRGB SDK controller data block.
pub fn encode_controller_data(ctrl: &dyn RgbController) -> Vec<u8> {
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
    push_string(&mut body, &info.vendor);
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
        body.extend_from_slice(&0u32.to_le_bytes()); // brightness_min
        body.extend_from_slice(&100u32.to_le_bytes()); // brightness_max
        body.extend_from_slice(&0u32.to_le_bytes()); // colors_min
        body.extend_from_slice(&0u32.to_le_bytes()); // colors_max
        body.extend_from_slice(&0u32.to_le_bytes()); // speed
        body.extend_from_slice(&100u32.to_le_bytes()); // brightness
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
        body.extend_from_slice(&0u16.to_le_bytes()); // segments_len (v4)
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

/// Handle a single OpenRGB SDK request packet against a shared list of ARGBfy controllers.
pub fn handle_sdk_request(
    hdr: &SdkPacketHeader,
    payload: &[u8],
    controllers: &mut [Box<dyn RgbController>],
) -> Option<Vec<u8>> {
    match hdr.pkt_id {
        PKT_REQUEST_PROTOCOL_VERSION => {
            let client_ver = if payload.len() >= 4 {
                u32::from_le_bytes(payload[0..4].try_into().unwrap())
            } else {
                0
            };
            let negotiated = client_ver.min(OPENRGB_SDK_PROTOCOL_VERSION);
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
            let idx = hdr.dev_id as usize;
            if let Some(ctrl) = controllers.get(idx) {
                let block = encode_controller_data(ctrl.as_ref());
                Some(encode_packet(
                    hdr.dev_id,
                    PKT_REQUEST_CONTROLLER_DATA,
                    &block,
                ))
            } else {
                None
            }
        }
        PKT_SET_CLIENT_NAME => None,
        PKT_UPDATE_LEDS => {
            if let (Some(ctrl), Ok(colors)) = (
                controllers.get_mut(hdr.dev_id as usize),
                decode_update_leds_payload(payload),
            ) {
                let _ = ctrl.set_all_leds(&colors);
            }
            None
        }
        PKT_UPDATE_ZONE_LEDS => {
            if payload.len() >= 10 {
                let zone_idx = u32::from_le_bytes(payload[4..8].try_into().unwrap()) as usize;
                let count = u16::from_le_bytes([payload[8], payload[9]]) as usize;
                let mut colors = Vec::with_capacity(count);
                for i in 0..count {
                    let off = 10 + i * 4;
                    if off + 3 <= payload.len() {
                        colors.push(Rgb::new(payload[off], payload[off + 1], payload[off + 2]));
                    }
                }
                if let Some(ctrl) = controllers.get_mut(hdr.dev_id as usize) {
                    let _ = ctrl.set_zone_leds(zone_idx, &colors);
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
    let mut hdr_buf = [0u8; 16];
    while stream.read_exact(&mut hdr_buf).is_ok() {
        let Ok(hdr) = decode_header(&hdr_buf) else {
            break;
        };
        if hdr.pkt_size > 8 * 1024 * 1024 {
            break;
        }
        let mut payload = vec![0u8; hdr.pkt_size as usize];
        if !payload.is_empty() && stream.read_exact(&mut payload).is_err() {
            break;
        }
        let reply = {
            let mut guard = controllers.lock().unwrap();
            handle_sdk_request(&hdr, &payload, &mut guard)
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

        let mut hdr_buf = [0u8; 16];
        stream.read_exact(&mut hdr_buf)?;
        let hdr = decode_header(&hdr_buf)?;
        let mut body = vec![0u8; hdr.pkt_size as usize];
        if !body.is_empty() {
            stream.read_exact(&mut body)?;
        }
        let count = if body.len() >= 4 {
            u32::from_le_bytes(body[0..4].try_into().unwrap())
        } else {
            0
        };

        let mut out: Vec<Box<dyn RgbController>> = Vec::new();
        for dev_id in 0..count {
            stream.write_all(&encode_packet(dev_id, PKT_REQUEST_CONTROLLER_DATA, &[]))?;
            let mut dhdr_buf = [0u8; 16];
            if stream.read_exact(&mut dhdr_buf).is_err() {
                break;
            }
            let Ok(dhdr) = decode_header(&dhdr_buf) else {
                break;
            };
            let mut dbody = vec![0u8; dhdr.pkt_size as usize];
            if !dbody.is_empty() && stream.read_exact(&mut dbody).is_err() {
                break;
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
}
