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
    ColorMode, ControllerError, DeviceInfo, DeviceType, Mode, ModeKeeper, Result, RgbController,
    Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{TcpStreamHandle, TcpTransport};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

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
pub const PKT_SET_CUSTOM_MODE: u32 = 1100;
pub const PKT_UPDATE_MODE: u32 = 1101;

// OpenRGB device types.
const DEVICE_TYPE_MOTHERBOARD: i32 = 0;
const DEVICE_TYPE_DRAM: i32 = 1;
const DEVICE_TYPE_GPU: i32 = 2;
const DEVICE_TYPE_COOLER: i32 = 3;
const DEVICE_TYPE_LEDSTRIP: i32 = 4;
const DEVICE_TYPE_KEYBOARD: i32 = 5;
const DEVICE_TYPE_LIGHT: i32 = 11;
const DEVICE_TYPE_STORAGE: i32 = 14;
const DEVICE_TYPE_CASE: i32 = 15;
const DEVICE_TYPE_ACCESSORY: i32 = 17;

// OpenRGB mode flags.
const MODE_FLAG_HAS_SPEED: u32 = 1 << 0;
const MODE_FLAG_HAS_BRIGHTNESS: u32 = 1 << 4;
const MODE_FLAG_HAS_PER_LED_COLOR: u32 = 1 << 5;
const MODE_FLAG_HAS_MODE_SPECIFIC_COLOR: u32 = 1 << 6;
const MODE_FLAG_HAS_RANDOM_COLOR: u32 = 1 << 7;

// OpenRGB mode color types.
const MODE_COLORS_NONE: u32 = 0;
const MODE_COLORS_PER_LED: u32 = 1;
const MODE_COLORS_MODE_SPECIFIC: u32 = 2;
const MODE_COLORS_RANDOM: u32 = 3;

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
    // The length field has 16 bits and includes the null byte.
    let bytes = &s.as_bytes()[..s.len().min(u16::MAX as usize - 1)];
    let len = (bytes.len() + 1) as u16;
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(bytes);
    buf.push(0);
}

/// Reads the fields of an SDK data block. Each read checks the bounds.
struct BlockReader<'a> {
    data: &'a [u8],
}

impl<'a> BlockReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    fn bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        if len > self.data.len() {
            return Err(ControllerError::Protocol(
                "the OpenRGB SDK data block is too short".into(),
            ));
        }
        let (head, tail) = self.data.split_at(len);
        self.data = tail;
        Ok(head)
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }

    /// A string for display: no control characters and at most 128 characters.
    fn string(&mut self) -> Result<String> {
        let len = self.u16()? as usize;
        let raw = self.bytes(len)?;
        let text = raw.split(|b| *b == 0).next().unwrap_or_default();
        Ok(String::from_utf8_lossy(text)
            .chars()
            .filter(|c| !c.is_control())
            .take(128)
            .collect())
    }

    fn color(&mut self) -> Result<Rgb> {
        let b = self.bytes(4)?;
        Ok(Rgb::new(b[0], b[1], b[2]))
    }

    /// A color list with a 16-bit length.
    fn colors(&mut self) -> Result<Vec<Rgb>> {
        let count = self.u16()?;
        (0..count).map(|_| self.color()).collect()
    }
}

/// The fields of an SDK mode block that ARGBfy uses.
struct ModeBlock {
    brightness: Option<u32>,
    color_mode: u32,
    colors: Vec<Rgb>,
}

fn read_mode_block(r: &mut BlockReader, protocol: u32) -> Result<ModeBlock> {
    r.string()?; // name
    r.bytes(4 * 4)?; // value, flags, speed_min, speed_max
    if protocol >= 3 {
        r.bytes(4 * 2)?; // brightness_min, brightness_max
    }
    r.bytes(4 * 3)?; // colors_min, colors_max, speed
    let brightness = if protocol >= 3 { Some(r.u32()?) } else { None };
    r.u32()?; // direction
    Ok(ModeBlock {
        brightness,
        color_mode: r.u32()?,
        colors: r.colors()?,
    })
}

fn device_type_code(t: DeviceType) -> i32 {
    match t {
        DeviceType::Motherboard => DEVICE_TYPE_MOTHERBOARD,
        DeviceType::Memory => DEVICE_TYPE_DRAM,
        DeviceType::Gpu => DEVICE_TYPE_GPU,
        DeviceType::Cooler => DEVICE_TYPE_COOLER,
        DeviceType::LedStrip | DeviceType::FanHub => DEVICE_TYPE_LEDSTRIP,
        DeviceType::Peripheral => DEVICE_TYPE_KEYBOARD,
        DeviceType::Network => DEVICE_TYPE_LIGHT,
        DeviceType::Storage => DEVICE_TYPE_STORAGE,
        DeviceType::Case => DEVICE_TYPE_CASE,
        DeviceType::PowerSupply => DEVICE_TYPE_ACCESSORY,
    }
}

fn color_mode_code(m: ColorMode) -> u32 {
    match m {
        ColorMode::None => MODE_COLORS_NONE,
        ColorMode::PerLed => MODE_COLORS_PER_LED,
        ColorMode::ModeSpecific => MODE_COLORS_MODE_SPECIFIC,
        ColorMode::Random => MODE_COLORS_RANDOM,
    }
}

/// Minimum, maximum, and current brightness of a mode that has brightness.
/// A driver that sets no range uses percent.
fn brightness_range(m: &Mode) -> Option<(u32, u32, u32)> {
    if !m.capabilities.hardware_brightness {
        None
    } else if m.brightness_max > m.brightness_min {
        Some((m.brightness_min, m.brightness_max, m.brightness))
    } else {
        Some((0, 100, 100))
    }
}

fn push_mode_block(body: &mut Vec<u8>, m: &Mode, protocol: u32) {
    let caps = m.capabilities;
    let mut flags = 0;
    for (on, flag) in [
        (caps.speed, MODE_FLAG_HAS_SPEED),
        (caps.hardware_brightness, MODE_FLAG_HAS_BRIGHTNESS),
        (caps.per_led, MODE_FLAG_HAS_PER_LED_COLOR),
        (caps.mode_specific_color, MODE_FLAG_HAS_MODE_SPECIFIC_COLOR),
        (caps.random_color, MODE_FLAG_HAS_RANDOM_COLOR),
    ] {
        if on {
            flags |= flag;
        }
    }
    let (speed_min, speed_max, speed) = if caps.speed {
        (m.speed_min, m.speed_max, m.speed)
    } else {
        (0, 0, 0)
    };
    let (bright_min, bright_max, bright) = brightness_range(m).unwrap_or_default();
    // Clients read the first color of a mode that has a mode color.
    let color = caps
        .mode_specific_color
        .then(|| m.colors.first().copied().unwrap_or(Rgb::WHITE));
    let color_count = u32::from(color.is_some());

    let mut put = |v: u32| body.extend_from_slice(&v.to_le_bytes());
    put(flags);
    put(speed_min);
    put(speed_max);
    if protocol >= 3 {
        put(bright_min);
        put(bright_max);
    }
    put(color_count); // colors_min
    put(color_count); // colors_max
    put(speed);
    if protocol >= 3 {
        put(bright);
    }
    put(0); // direction
    put(color_mode_code(m.color_mode));
    body.extend_from_slice(&(color_count as u16).to_le_bytes());
    if let Some(c) = color {
        body.extend_from_slice(&[c.r, c.g, c.b, 0]);
    }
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
    encode_with_colors(ctrl, protocol, &[])
}

/// Encode a controller data block. LEDs without an entry in `colors` are black.
fn encode_with_colors(ctrl: &dyn RgbController, protocol: u32, colors: &[Rgb]) -> Vec<u8> {
    let protocol = protocol.min(OPENRGB_SDK_PROTOCOL_VERSION);
    let mut body = Vec::new();
    let info = ctrl.info();
    body.extend_from_slice(&device_type_code(info.device_type).to_le_bytes());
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
        push_mode_block(&mut body, m, protocol);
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
    let total = ctrl.total_leds().min(u16::MAX as usize);
    body.extend_from_slice(&(total as u16).to_le_bytes());
    for i in 0..total {
        push_string(&mut body, &format!("LED {i}"));
        body.extend_from_slice(&(i as u32).to_le_bytes());
    }
    body.extend_from_slice(&(total as u16).to_le_bytes());
    for i in 0..total {
        let c = colors.get(i).copied().unwrap_or(Rgb::BLACK);
        body.extend_from_slice(&[c.r, c.g, c.b, 0]);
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
    let mut colors = Vec::with_capacity(count.min(data.len() / 4));
    for i in 0..count {
        let off = 6 + i * 4;
        if off + 3 > data.len() {
            break;
        }
        colors.push(Rgb::new(data[off], data[off + 1], data[off + 2]));
    }
    Ok(colors)
}

/// Last colors that SDK clients set, for each controller. The key contains the
/// index and the config key, because a rescan can change the controller list.
type SdkColors = Arc<Mutex<HashMap<(usize, String), Vec<Rgb>>>>;

/// Per-connection SDK server state.
#[derive(Debug, Clone, Default)]
pub struct SdkSession {
    /// Protocol version negotiated via REQUEST_PROTOCOL_VERSION. OpenRGB treats a
    /// client that never negotiates as protocol 0.
    pub protocol: u32,
    /// All connections of one server share these colors.
    colors: SdkColors,
    mode_keeper: ModeKeeper,
}

impl SdkSession {
    /// Get the color list of a controller and give it one entry for each LED.
    fn with_colors<T>(
        &self,
        index: usize,
        ctrl: &dyn RgbController,
        f: impl FnOnce(&mut Vec<Rgb>) -> T,
    ) -> T {
        let mut map = match self.colors.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let colors = map.entry((index, ctrl.info().config_key())).or_default();
        colors.resize(ctrl.total_leds(), Rgb::BLACK);
        f(colors)
    }

    fn known_colors(&self, index: usize, ctrl: &dyn RgbController) -> Option<Vec<Rgb>> {
        let map = match self.colors.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        map.get(&(index, ctrl.info().config_key())).cloned()
    }

    /// Record colors from LED `start`. Ignore the colors after the last LED.
    fn record(&self, index: usize, ctrl: &dyn RgbController, start: usize, new: &[Rgb]) {
        self.with_colors(index, ctrl, |all| {
            for (dst, src) in all.iter_mut().skip(start).zip(new) {
                *dst = *src;
            }
        });
    }
}

/// Index of the first LED of a zone.
fn zone_start(ctrl: &dyn RgbController, zone_idx: usize) -> usize {
    ctrl.zones()
        .iter()
        .take(zone_idx)
        .map(|z| z.leds_count)
        .sum()
}

/// Select a mode and show the client colors again when the mode has LED colors.
fn select_mode(
    session: &SdkSession,
    index: usize,
    ctrl: &mut dyn RgbController,
    mode_idx: usize,
    color: Option<Rgb>,
    brightness_pct: Option<u8>,
) {
    if ctrl.set_mode(mode_idx, color, brightness_pct).is_err() {
        return;
    }
    if ctrl.modes()[mode_idx].color_mode == ColorMode::PerLed {
        if let Some(mut colors) = session.known_colors(index, ctrl) {
            colors.resize(ctrl.total_leds(), Rgb::BLACK);
            let _ = ctrl.set_all_leds(&colors);
        }
    }
}

/// The mode for client colors. OpenRGB searches these names in this order.
fn custom_mode_index(modes: &[Mode]) -> Option<usize> {
    ["Direct", "Custom", "Static"].iter().find_map(|name| {
        modes.iter().position(|m| {
            m.name == *name && matches!(m.color_mode, ColorMode::PerLed | ColorMode::ModeSpecific)
        })
    })
}

/// Handle UPDATEMODE: data size, mode index, and the mode block.
fn update_mode(
    session: &SdkSession,
    index: usize,
    payload: &[u8],
    ctrl: &mut dyn RgbController,
) -> Result<()> {
    let mut r = BlockReader::new(payload);
    r.u32()?;
    let mode_idx = r.u32()? as usize;
    let block = read_mode_block(&mut r, session.protocol)?;
    let modes_len = ctrl.modes().len();
    let Some(mode) = ctrl.modes().get(mode_idx) else {
        return Err(ControllerError::Protocol(format!(
            "mode index {mode_idx} is not valid. The device has {modes_len} modes."
        )));
    };
    let pct = match (brightness_range(mode), block.brightness) {
        (Some((min, max, _)), Some(b)) => {
            let part = u64::from(b.clamp(min, max) - min);
            Some((part * 100 / u64::from(max - min)) as u8)
        }
        _ => None,
    };
    let color = if block.color_mode == MODE_COLORS_MODE_SPECIFIC {
        block.colors.first().copied()
    } else {
        None
    };
    select_mode(session, index, ctrl, mode_idx, color, pct);
    Ok(())
}

/// True for the client packets that change the lighting.
fn changes_lighting(pkt_id: u32) -> bool {
    matches!(
        pkt_id,
        PKT_UPDATE_LEDS
            | PKT_UPDATE_ZONE_LEDS
            | PKT_UPDATE_SINGLE_LED
            | PKT_SET_CUSTOM_MODE
            | PKT_UPDATE_MODE
    )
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
        ..Default::default()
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
    let index = hdr.dev_id as usize;
    // Another program or the firmware can have changed the mode.
    if let Some(ctrl) = controllers.get_mut(index) {
        let (keeper, now) = (&mut session.mode_keeper, Instant::now());
        match hdr.pkt_id {
            PKT_SET_CUSTOM_MODE | PKT_UPDATE_MODE => {
                keeper.before_command(index, ctrl.as_mut(), now);
            }
            id if changes_lighting(id) => keeper.before_frame(index, ctrl.as_mut(), now),
            _ => {}
        }
    }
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
                .map(|ctrl| {
                    let colors = session
                        .known_colors(index, ctrl.as_ref())
                        .unwrap_or_default();
                    encode_with_colors(ctrl.as_ref(), protocol, &colors)
                })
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
                    session.record(index, ctrl.as_ref(), 0, &colors);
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
                        let start = zone_start(ctrl.as_ref(), zone_idx);
                        session.record(index, ctrl.as_ref(), start, &colors);
                    }
                }
            }
            None
        }
        PKT_UPDATE_SINGLE_LED => {
            let mut r = BlockReader::new(payload);
            if let (Some(ctrl), Ok(led), Ok(color)) =
                (controllers.get_mut(index), r.u32(), r.color())
            {
                let led = led as usize;
                let mut start = 0;
                for zi in 0..ctrl.zones().len() {
                    let end = start + ctrl.zones()[zi].leds_count;
                    if (start..end).contains(&led) {
                        let zone = session.with_colors(index, ctrl.as_ref(), |all| {
                            all[led] = color;
                            all[start..end].to_vec()
                        });
                        let _ = ctrl.set_zone_leds(zi, &zone);
                        break;
                    }
                    start = end;
                }
            }
            None
        }
        PKT_SET_CUSTOM_MODE => {
            if let Some(ctrl) = controllers.get_mut(index) {
                if let Some(mi) = custom_mode_index(ctrl.modes()) {
                    // Some drivers show white when they get a mode without a color.
                    if mi != ctrl.active_mode() {
                        select_mode(session, index, ctrl.as_mut(), mi, None, None);
                    }
                }
            }
            None
        }
        PKT_UPDATE_MODE => {
            if let Some(ctrl) = controllers.get_mut(index) {
                if let Err(e) = update_mode(session, index, payload, ctrl.as_mut()) {
                    eprintln!("[argbfy] OpenRGB SDK client sent a bad mode packet: {e}");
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
    spawn_sdk_server_with_hook(port, controllers, Arc::new(|| {}))
}

/// Function that the SDK server calls before each client packet that changes the
/// lighting. The server does not hold the controller lock during the call.
pub type LightingHook = Arc<dyn Fn() + Send + Sync>;

/// Start the SDK server with a function that can stop a software animation.
pub fn spawn_sdk_server_with_hook(
    port: u16,
    controllers: Arc<Mutex<Vec<Box<dyn RgbController>>>>,
    on_lighting_change: LightingHook,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let colors = SdkColors::default();
    Ok(std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let ctrls = controllers.clone();
            let hook = on_lighting_change.clone();
            let session = SdkSession {
                protocol: 0,
                colors: colors.clone(),
                mode_keeper: ModeKeeper::default(),
            };
            std::thread::spawn(move || handle_tcp_client(stream, ctrls, session, hook));
        }
    }))
}

fn handle_tcp_client(
    mut stream: TcpStream,
    controllers: Arc<Mutex<Vec<Box<dyn RgbController>>>>,
    mut session: SdkSession,
    on_lighting_change: LightingHook,
) {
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
        if changes_lighting(hdr.pkt_id) {
            on_lighting_change();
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

/// Most controllers that the bridge accepts from one server.
const MAX_BRIDGE_CONTROLLERS: u32 = 256;
/// Most packets that the bridge skips while it waits for a reply.
const MAX_SKIPPED_PACKETS: usize = 16;
/// Longest time for one reply, and for the full connection setup.
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
const SETUP_TIMEOUT: Duration = Duration::from_secs(15);

fn read_exact_before(
    stream: &mut dyn TcpStreamHandle,
    buf: &mut [u8],
    deadline: Instant,
) -> Result<()> {
    let mut done = 0;
    while done < buf.len() {
        if Instant::now() >= deadline {
            return Err(ControllerError::Network(
                "the OpenRGB SDK server did not reply in time".into(),
            ));
        }
        let n = stream.read(&mut buf[done..])?;
        if n == 0 {
            return Err(ControllerError::Network(
                "the OpenRGB SDK server closed the connection".into(),
            ));
        }
        done += n;
    }
    Ok(())
}

/// Read one SDK packet (header + payload) from a peer, refusing payloads larger than
/// [`MAX_SDK_PACKET_SIZE`] so a hostile or broken server cannot make us allocate 4 GiB.
fn read_sdk_packet(
    stream: &mut dyn TcpStreamHandle,
    deadline: Instant,
) -> Result<(SdkPacketHeader, Vec<u8>)> {
    let mut hdr_buf = [0u8; 16];
    read_exact_before(stream, &mut hdr_buf, deadline)?;
    let hdr = decode_header(&hdr_buf)?;
    if hdr.pkt_size > MAX_SDK_PACKET_SIZE {
        return Err(ControllerError::Protocol(format!(
            "OpenRGB SDK packet is too large: {} bytes. The maximum is {MAX_SDK_PACKET_SIZE} bytes.",
            hdr.pkt_size
        )));
    }
    let mut body = vec![0u8; hdr.pkt_size as usize];
    read_exact_before(stream, &mut body, deadline)?;
    Ok((hdr, body))
}

/// Read packets until the reply arrives. The server can send other packets first,
/// for example DEVICE_LIST_UPDATED.
fn read_reply(
    stream: &mut dyn TcpStreamHandle,
    pkt_id: u32,
    dev_id: Option<u32>,
    setup_deadline: Instant,
) -> Result<Vec<u8>> {
    let deadline = setup_deadline.min(Instant::now() + REPLY_TIMEOUT);
    for _ in 0..=MAX_SKIPPED_PACKETS {
        let (hdr, body) = read_sdk_packet(stream, deadline)?;
        if hdr.pkt_id == pkt_id && dev_id.is_none_or(|d| d == hdr.dev_id) {
            return Ok(body);
        }
    }
    Err(ControllerError::Protocol(format!(
        "the OpenRGB SDK server did not send reply {pkt_id}"
    )))
}

/// The fields of a controller data block that the bridge uses.
struct RemoteController {
    name: String,
    firmware: String,
    zones: Vec<Zone>,
    colors: Vec<Rgb>,
}

/// Parse a protocol 0 controller data block.
fn parse_controller_data(data: &[u8]) -> Result<RemoteController> {
    let mut r = BlockReader::new(data);
    r.bytes(4 + 4)?; // data_size, type
    let name = r.string()?;
    r.string()?; // description
    let firmware = r.string()?;
    r.string()?; // serial
    r.string()?; // location

    let num_modes = r.u16()?;
    r.u32()?; // active_mode
    for _ in 0..num_modes {
        read_mode_block(&mut r, 0)?;
    }

    let num_zones = r.u16()?;
    let mut zones = Vec::new();
    let mut total = 0usize;
    for _ in 0..num_zones {
        let name = r.string()?;
        let zone_type = match r.u32()? {
            0 => ZoneType::Single,
            2 => ZoneType::Matrix,
            _ => ZoneType::Linear,
        };
        r.bytes(4 * 2)?; // leds_min, leds_max
        let count = r.u32()? as usize;
        let matrix_len = r.u16()? as usize;
        r.bytes(matrix_len)?;
        // UPDATELEDS has a 16-bit color count.
        total = total.saturating_add(count);
        if total > u16::MAX as usize {
            return Err(ControllerError::Protocol(
                "the OpenRGB controller has too many LEDs".into(),
            ));
        }
        // The server owns the zone size, so ARGBfy does not resize the zone.
        zones.push(Zone {
            name,
            zone_type,
            leds_count: count,
            leds_min: count,
            leds_max: count,
        });
    }

    let num_leds = r.u16()?;
    for _ in 0..num_leds {
        r.string()?; // name
        r.u32()?; // value
    }
    let mut colors = r.colors()?;
    colors.resize(total, Rgb::BLACK);
    Ok(RemoteController {
        name,
        firmware,
        zones,
        colors,
    })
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

        let deadline = Instant::now() + SETUP_TIMEOUT;
        let body = read_reply(
            stream.as_mut(),
            PKT_REQUEST_CONTROLLER_COUNT,
            None,
            deadline,
        )?;
        let count = BlockReader::new(&body).u32()?;
        if count > MAX_BRIDGE_CONTROLLERS {
            return Err(ControllerError::Protocol(format!(
                "the OpenRGB SDK server reports {count} controllers. The maximum is {MAX_BRIDGE_CONTROLLERS}."
            )));
        }

        let mut out: Vec<Box<dyn RgbController>> = Vec::new();
        for dev_id in 0..count {
            let reply = stream
                .write_all(&encode_packet(dev_id, PKT_REQUEST_CONTROLLER_DATA, &[]))
                .and_then(|()| {
                    read_reply(
                        stream.as_mut(),
                        PKT_REQUEST_CONTROLLER_DATA,
                        Some(dev_id),
                        deadline,
                    )
                });
            let dbody = match reply {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("[argbfy] OpenRGB bridge {addr}: controller {dev_id}: {e}");
                    break;
                }
            };
            if dbody.is_empty() {
                // Server had no controller at this index.
                continue;
            }
            let remote = match parse_controller_data(&dbody) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("[argbfy] OpenRGB bridge {addr}: skipped controller {dev_id}: {e}");
                    continue;
                }
            };
            let remote_name = remote.name;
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
                    firmware: remote.firmware,
                    serial: format!("openrgb-{addr}-{dev_id}"),
                    location: format!("openrgb://{addr}/{dev_id}"),
                },
                zones: remote.zones,
                colors: remote.colors,
                custom_mode_sent: false,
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
    /// Colors of all LEDs in all zones.
    colors: Vec<Rgb>,
    /// True after the driver told the server to leave a hardware effect.
    custom_mode_sent: bool,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl OpenRgbBridgeController {
    /// Send the colors of all LEDs. The server checks the length of this packet, but
    /// OpenRGB 0.9 does not check the length of a packet for one zone.
    fn send_leds(&mut self) -> Result<()> {
        if self.colors.is_empty() {
            return Ok(());
        }
        let mut stream: Box<dyn TcpStreamHandle> = self.transport.connect(&self.addr, 1500)?;
        if !self.custom_mode_sent {
            stream.write_all(&encode_packet(self.dev_id, PKT_SET_CUSTOM_MODE, &[]))?;
        }
        let payload = encode_update_leds_payload(&self.colors);
        stream.write_all(&encode_packet(self.dev_id, PKT_UPDATE_LEDS, &payload))?;
        self.custom_mode_sent = true;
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
        self.custom_mode_sent = false;
        if let Some(c) = color {
            self.colors.fill(c);
            return self.send_leds();
        }
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        let zones_len = self.zones.len();
        let count = self
            .zones
            .get(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, zones_len))?
            .leds_count;
        let start = zone_start(self, zone_idx);
        for (dst, src) in self.colors[start..start + count].iter_mut().zip(colors) {
            *dst = *src;
        }
        self.send_leds()
    }

    fn reacquire(&mut self) -> Result<()> {
        self.custom_mode_sent = false;
        Ok(())
    }

    /// Send one packet for all zones.
    fn set_all_leds(&mut self, colors: &[Rgb]) -> Result<()> {
        let fill = colors.last().copied().unwrap_or(Rgb::BLACK);
        for (i, dst) in self.colors.iter_mut().enumerate() {
            *dst = colors.get(i).copied().unwrap_or(fill);
        }
        self.send_leds()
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

        // The bridge does not negotiate a version, so it gets protocol 0 data.
        let data_reply = handle_sdk_request_with_session(
            &mut SdkSession::default(),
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
        assert_eq!(udp.state.lock().unwrap().sent.len(), 2);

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

        // 5. The bridge sends the custom mode again only after a reacquire
        let custom = encode_packet(0, PKT_SET_CUSTOM_MODE, &[]);
        let count = || {
            let bytes = stream.written_bytes();
            bytes.windows(custom.len()).filter(|w| *w == custom).count()
        };
        let red = [Rgb::new(255, 0, 0); 4];
        bridged[0].set_all_leds(&red).unwrap();
        assert_eq!(count(), 1);
        bridged[0].reacquire().unwrap();
        bridged[0].set_all_leds(&red).unwrap();
        bridged[0].set_all_leds(&red).unwrap();
        assert_eq!(count(), 2);
    }

    /// Minimal controller that records every set_zone_leds call.
    struct RecordingCtrl {
        active: usize,
        reacquired: Arc<Mutex<usize>>,
        log: Log,
        info: DeviceInfo,
        zones: Vec<Zone>,
        modes: Vec<Mode>,
        calls: Arc<Mutex<Vec<(usize, usize)>>>,
    }

    type Calls = Arc<Mutex<Vec<(usize, usize)>>>;
    /// Text form of each set_mode and set_zone_leds call.
    type Log = Arc<Mutex<Vec<String>>>;

    fn recording_ctrl(zone_sizes: &[usize]) -> (RecordingCtrl, Calls) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let ctrl = RecordingCtrl {
            active: 0,
            reacquired: Arc::default(),
            log: Log::default(),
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
            self.active
        }
        fn resize_zone(&mut self, _zone_idx: usize, _new_size: usize) -> Result<()> {
            Ok(())
        }
        fn set_mode(&mut self, m: usize, c: Option<Rgb>, b: Option<u8>) -> Result<()> {
            self.active = m;
            let c = c.map(|c| (c.r, c.g, c.b));
            self.log
                .lock()
                .unwrap()
                .push(format!("mode {m} {c:?} {b:?}"));
            Ok(())
        }
        fn reacquire(&mut self) -> Result<()> {
            *self.reacquired.lock().unwrap() += 1;
            Ok(())
        }
        fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
            self.calls.lock().unwrap().push((zone_idx, colors.len()));
            let reds: Vec<u8> = colors.iter().map(|c| c.r).collect();
            self.log
                .lock()
                .unwrap()
                .push(format!("zone {zone_idx} {reds:?}"));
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
    fn sdk_client_sends_the_mode_again_only_at_the_start_of_a_stream() {
        let (ctrl, _) = recording_ctrl(&[4]);
        let reacquired = ctrl.reacquired.clone();
        let mut ctrls: Vec<Box<dyn RgbController>> = vec![Box::new(ctrl)];
        let mut session = SdkSession::default();
        let p = zone_leds_payload(0, 4);
        let mut send = |session: &mut SdkSession, id: u32, p: &[u8]| {
            handle_sdk_request_with_session(session, &hdr(0, id, p), p, &mut ctrls);
        };
        send(&mut session, PKT_REQUEST_CONTROLLER_DATA, &[]);
        assert_eq!(*reacquired.lock().unwrap(), 0, "not a lighting packet");
        for _ in 0..3 {
            send(&mut session, PKT_UPDATE_ZONE_LEDS, &p);
        }
        assert_eq!(*reacquired.lock().unwrap(), 1);
        // Some clients select the mode before each frame.
        send(&mut session, PKT_SET_CUSTOM_MODE, &[]);
        send(&mut session, PKT_UPDATE_ZONE_LEDS, &p);
        assert_eq!(*reacquired.lock().unwrap(), 1);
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

    fn send(session: &mut SdkSession, ctrls: &mut [Box<dyn RgbController>], id: u32, p: &[u8]) {
        assert!(handle_sdk_request_with_session(session, &hdr(0, id, p), p, ctrls).is_none());
    }

    /// Direct with brightness 0-200, Static with a color, and Off.
    fn mode_ctrl() -> (Vec<Box<dyn RgbController>>, Log) {
        let (mut ctrl, _) = recording_ctrl(&[2, 3]);
        let mut direct = Mode::direct(0);
        direct.capabilities.hardware_brightness = true;
        direct.brightness_max = 200;
        direct.brightness = 150;
        ctrl.modes = vec![
            direct,
            Mode::hardware_effect("Static", 7, true),
            Mode::hardware_effect("Off", 8, false),
        ];
        let log = ctrl.log.clone();
        (vec![Box::new(ctrl)], log)
    }

    fn mode_payload(index: u32, protocol: u32, bright: u32, color_mode: u32) -> Vec<u8> {
        let mut p = vec![0; 4];
        p.extend_from_slice(&index.to_le_bytes());
        push_string(&mut p, "x");
        let mut put = |v: u32| p.extend_from_slice(&v.to_le_bytes());
        for _ in 0..4 {
            put(0); // value, flags, speed_min, speed_max
        }
        if protocol >= 3 {
            put(0);
            put(200);
        }
        put(1);
        put(1);
        put(0); // speed
        if protocol >= 3 {
            put(bright);
        }
        put(0); // direction
        put(color_mode);
        p.extend_from_slice(&[1, 0, 10, 20, 30, 0]);
        let len = p.len() as u32;
        p[0..4].copy_from_slice(&len.to_le_bytes());
        p
    }

    #[test]
    fn sdk_mode_block_has_flags_colors_and_brightness() {
        let (ctrls, _) = mode_ctrl();
        let words = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
        let mut b = Vec::new();
        push_mode_block(&mut b, &ctrls[0].modes()[0], 4);
        // flags, speed range, brightness range, color range, speed, brightness,
        // direction, color mode, and color count
        let mut want = words(&[0x30, 0, 0, 0, 200, 0, 0, 0, 150, 0, 1]);
        want.extend_from_slice(&[0, 0]);
        assert_eq!(b, want);

        b.clear();
        push_mode_block(&mut b, &ctrls[0].modes()[1], 0);
        let mut want = words(&[0x40, 0, 0, 1, 1, 0, 0, 2]);
        want.extend_from_slice(&[1, 0, 255, 255, 255, 0]);
        assert_eq!(b, want);

        b.clear();
        push_mode_block(&mut b, &ctrls[0].modes()[2], 0);
        assert_eq!(b, words(&[0, 0, 0, 0, 0, 0, 0, 0, 0])[..34].to_vec());
    }

    #[test]
    fn sdk_device_types_match_openrgb() {
        for (t, code) in [
            (DeviceType::Network, 11),
            (DeviceType::Storage, 14),
            (DeviceType::Case, 15),
            (DeviceType::PowerSupply, 17),
        ] {
            let (mut ctrl, _) = recording_ctrl(&[1]);
            ctrl.info.device_type = t;
            assert_eq!(&encode_controller_data(&ctrl)[4..8], &[code, 0, 0, 0]);
        }
    }

    #[test]
    fn sdk_single_led_keeps_the_other_leds_of_the_zone() {
        let (mut ctrls, log) = mode_ctrl();
        let mut s = SdkSession::default();
        let all: Vec<Rgb> = (1..=5).map(|r| Rgb::new(r, 0, 0)).collect();
        send(
            &mut s,
            &mut ctrls,
            PKT_UPDATE_LEDS,
            &encode_update_leds_payload(&all),
        );
        // A second connection of the same server uses the same colors.
        let mut s2 = SdkSession {
            protocol: 0,
            colors: s.colors.clone(),
            ..Default::default()
        };
        send(
            &mut s2,
            &mut ctrls,
            PKT_UPDATE_SINGLE_LED,
            &[3, 0, 0, 0, 99, 0, 0, 0],
        );
        for bad in [&[5, 0, 0, 0, 99, 0, 0, 0][..], &[0xFF; 8], &[3, 0, 0, 0]] {
            send(&mut s2, &mut ctrls, PKT_UPDATE_SINGLE_LED, bad);
        }
        assert_eq!(
            *log.lock().unwrap(),
            ["zone 0 [1, 2]", "zone 1 [3, 4, 5]", "zone 1 [3, 99, 5]"]
        );
        // The controller data shows the client colors.
        let h = hdr(0, PKT_REQUEST_CONTROLLER_DATA, &[]);
        let r = handle_sdk_request_with_session(&mut s, &h, &[], &mut ctrls).unwrap();
        assert_eq!(
            &r[r.len() - 20..],
            &[1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 99, 0, 0, 0, 5, 0, 0, 0]
        );
    }

    #[test]
    fn sdk_update_mode_uses_the_session_protocol() {
        for protocol in [0, 4] {
            let (mut ctrls, log) = mode_ctrl();
            let mut s = SdkSession {
                protocol,
                ..Default::default()
            };
            send(
                &mut s,
                &mut ctrls,
                PKT_UPDATE_MODE,
                &mode_payload(1, protocol, 0, 2),
            );
            send(
                &mut s,
                &mut ctrls,
                PKT_UPDATE_MODE,
                &mode_payload(0, protocol, 100, 1),
            );
            // The server ignores a bad index and a short packet.
            send(
                &mut s,
                &mut ctrls,
                PKT_UPDATE_MODE,
                &mode_payload(9, protocol, 0, 2),
            );
            send(
                &mut s,
                &mut ctrls,
                PKT_UPDATE_MODE,
                &mode_payload(1, protocol, 0, 2)[..30],
            );
            let pct = if protocol >= 3 { "Some(50)" } else { "None" };
            assert_eq!(
                *log.lock().unwrap(),
                [
                    "mode 1 Some((10, 20, 30)) None".to_string(),
                    format!("mode 0 None {pct}")
                ]
            );
        }
    }

    #[test]
    fn sdk_custom_mode_selects_direct_and_shows_client_colors() {
        let (mut ctrls, log) = mode_ctrl();
        let mut s = SdkSession::default();
        // Direct is active, so the server does not change the mode.
        send(&mut s, &mut ctrls, PKT_SET_CUSTOM_MODE, &[]);
        assert!(log.lock().unwrap().is_empty());
        let p = zone_leds_payload(1, 3);
        send(&mut s, &mut ctrls, PKT_UPDATE_ZONE_LEDS, &p);
        send(
            &mut s,
            &mut ctrls,
            PKT_UPDATE_MODE,
            &mode_payload(2, 0, 0, 0),
        );
        log.lock().unwrap().clear();
        send(&mut s, &mut ctrls, PKT_SET_CUSTOM_MODE, &[]);
        assert_eq!(
            *log.lock().unwrap(),
            ["mode 0 None None", "zone 0 [0, 0]", "zone 1 [1, 1, 1]"]
        );
    }

    #[test]
    fn sdk_server_calls_the_hook_for_lighting_packets_only() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (ctrls, log) = mode_ctrl();
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            handle_tcp_client(
                stream,
                Arc::new(Mutex::new(ctrls)),
                SdkSession::default(),
                Arc::new(move || {
                    h.fetch_add(1, Ordering::SeqCst);
                }),
            );
        });
        let mut c = TcpStream::connect(addr).unwrap();
        c.write_all(&encode_packet(0, PKT_SET_CLIENT_NAME, b"t\0"))
            .unwrap();
        c.write_all(&encode_packet(0, PKT_REQUEST_CONTROLLER_COUNT, &[]))
            .unwrap();
        c.write_all(&encode_packet(
            0,
            PKT_UPDATE_SINGLE_LED,
            &[0, 0, 0, 0, 9, 0, 0, 0],
        ))
        .unwrap();
        c.shutdown(std::net::Shutdown::Write).unwrap();
        server.join().unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(*log.lock().unwrap(), ["zone 0 [9, 0]"]);
    }

    fn count_reply(n: u32) -> Vec<u8> {
        encode_packet(0, PKT_REQUEST_CONTROLLER_COUNT, &n.to_le_bytes())
    }

    fn data_reply(dev_id: u32, zone_sizes: &[usize]) -> Vec<u8> {
        let (mut ctrl, _) = recording_ctrl(zone_sizes);
        ctrl.modes.push(Mode::hardware_effect("Static", 7, true));
        let block = encode_controller_data_versioned(&ctrl, 0);
        encode_packet(dev_id, PKT_REQUEST_CONTROLLER_DATA, &block)
    }

    fn bridge(replies: Vec<Vec<u8>>) -> (Result<Vec<Box<dyn RgbController>>>, MockTcpStream) {
        let tcp = Arc::new(MockTcpTransport::new());
        let stream = MockTcpStream::new();
        // The mock connection reads one queue, so use one buffer for all replies.
        stream.push_read_bytes(replies.concat());
        tcp.add_endpoint("127.0.0.1:6742", stream.clone());
        (OpenRgbBridgeDriver::connect(&local_ep(), tcp), stream)
    }

    #[test]
    fn bridge_controls_all_leds_of_each_remote_device() {
        let (ctrls, stream) = bridge(vec![
            count_reply(2),
            data_reply(0, &[4]),
            data_reply(1, &[100, 20]),
        ]);
        let mut ctrls = ctrls.unwrap();
        assert_eq!(ctrls.len(), 2);
        assert_eq!(ctrls[0].total_leds(), 4);
        let sizes: Vec<_> = ctrls[1].zones().iter().map(|z| z.leds_count).collect();
        assert_eq!(sizes, [100, 20]);
        assert!(!ctrls[1].zones()[0].is_resizable());

        let setup = stream.written_packets().len();
        let red = Rgb::new(255, 0, 0);
        let blue = Rgb::new(0, 0, 255);
        ctrls[1].set_zone_leds(1, &[blue; 20]).unwrap();
        ctrls[1].set_all_leds(&[red; 120]).unwrap();
        let sent = &stream.written_packets()[setup..];
        assert_eq!(sent.len(), 3);
        // SETCUSTOMMODE (1100) goes before the first frame only.
        assert_eq!(
            sent[0],
            [b"ORGB".as_slice(), &[1, 0, 0, 0, 0x4C, 4, 0, 0, 0, 0, 0, 0]].concat()
        );
        // UPDATELEDS (1050) has 4 + 2 + 120 * 4 = 486 bytes.
        let head = [
            b"ORGB".as_slice(),
            &[1, 0, 0, 0, 0x1A, 4, 0, 0, 0xE6, 1, 0, 0],
            &[0xE6, 1, 0, 0, 120, 0],
        ]
        .concat();
        let frame = |c: Rgb| [c.r, c.g, c.b, 0];
        let mut first = head.clone();
        first.extend(std::iter::repeat_n(frame(Rgb::BLACK), 100).flatten());
        first.extend(std::iter::repeat_n(frame(blue), 20).flatten());
        assert_eq!(sent[1], first);
        let mut second = head;
        second.extend(std::iter::repeat_n(frame(red), 120).flatten());
        assert_eq!(sent[2], second);
        assert!(ctrls[1].set_zone_leds(2, &[red]).is_err());
    }

    #[test]
    fn bridge_skips_packets_that_are_not_the_reply() {
        let updated = encode_packet(0, 100, &[]);
        let (ctrls, _) = bridge(vec![
            updated.clone(),
            count_reply(2),
            updated.clone(),
            data_reply(0, &[3]),
            data_reply(0, &[9]),
            data_reply(1, &[5]),
        ]);
        let sizes: Vec<_> = ctrls.unwrap().iter().map(|c| c.total_leds()).collect();
        assert_eq!(sizes, [3, 5]);

        let mut flood = vec![updated; MAX_SKIPPED_PACKETS + 1];
        flood.push(count_reply(0));
        assert!(bridge(flood).0.is_err());
    }

    #[test]
    fn bridge_rejects_a_large_controller_count() {
        assert!(bridge(vec![count_reply(257)]).0.is_err());
        assert!(bridge(vec![count_reply(u32::MAX)]).0.is_err());
    }

    #[test]
    fn bridge_rejects_bad_controller_data() {
        let good = data_reply(0, &[4, 6])[16..].to_vec();
        for len in 0..good.len() {
            assert!(parse_controller_data(&good[..len]).is_err(), "{len}");
        }
        let parsed = parse_controller_data(&good).unwrap();
        assert_eq!(parsed.colors.len(), 10);

        // A zone with 4 billion LEDs.
        let at = good
            .windows(12)
            .position(|w| w == [4, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0])
            .unwrap();
        let mut huge = good;
        huge[at + 8..at + 12].copy_from_slice(&[0xFF; 4]);
        assert!(parse_controller_data(&huge).is_err());
        // The bridge skips the bad controller and continues.
        let (ctrls, _) = bridge(vec![
            count_reply(2),
            encode_packet(0, PKT_REQUEST_CONTROLLER_DATA, &huge),
            data_reply(1, &[5]),
        ]);
        assert_eq!(ctrls.unwrap().len(), 1);
    }
}
