//! Logitech G USB HID driver.
//!
//! Most models use HID++ 2.0. A HID++ device has a table of features, and the
//! position of a feature is different on each model. The driver asks the root
//! feature for the position of each lighting feature:
//!
//! * `0x8080`: key colors of the older keyboards.
//! * `0x8081`: key colors of the newer keyboards and the G203 Lightsync.
//! * `0x8070` and `0x8071`: effects for each lighting zone.
//!
//! The driver refuses a HID++ device that gives no valid reply. The G600 mouse
//! and the X56 joystick use simple feature reports without a query command.

use crate::color::Rgb;
use crate::controller::{ControllerError, DeviceType, Mode, Result, RgbController, Zone, ZoneType};
use crate::drivers::peripheral::{
    device_info, dimmable_effect, drain_input, find_sibling, fixed_zone, HidFilter as F,
    PeripheralController, Protocol,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};
use std::time::Duration;

const VID: u16 = 0x046D;
const X56_VID: u16 = 0x0738;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    /// HID++ 2.0 device. The value is the HID++ device index.
    Hidpp(u8),
    G600,
    X56,
}

struct Model {
    vid: u16,
    pid: u16,
    name: &'static str,
    filter: F,
    family: Family,
}

const fn m(pid: u16, name: &'static str, filter: F) -> Model {
    Model {
        vid: VID,
        pid,
        name,
        filter,
        family: Family::Hidpp(0xFF),
    }
}

/// Keyboard behind a receiver. The receiver gives index 1 to the first device.
const fn receiver(pid: u16, name: &'static str) -> Model {
    Model {
        vid: VID,
        pid,
        name,
        filter: F::ipu(2, 0xFF00, 2),
        family: Family::Hidpp(1),
    }
}

const fn x56(pid: u16, name: &'static str, usage: u16) -> Model {
    Model {
        vid: X56_VID,
        pid,
        name,
        filter: F::ipu(2, 0xFF00, usage),
        family: Family::X56,
    }
}

const KEYBOARD: F = F::ipu(1, 0xFF43, 0x0602);
const MOUSE: F = F::ipu(1, 0xFF00, 2);
const MOUSE_IF2: F = F::ipu(2, 0xFF00, 2);
const MOUSE_ANY: F = F::pu(0xFF00, 2);
const HEADSET: F = F::ipu(3, 0xFF43, 0x0202);

#[rustfmt::skip]
const MODELS: &[Model] = &[
    m(0xC336, "Logitech G213", KEYBOARD),
    m(0xC232, "Logitech G813 RGB Mechanical Gaming Keyboard", KEYBOARD),
    m(0xC33F, "Logitech G815 RGB Mechanical Gaming Keyboard", KEYBOARD),
    m(0xC330, "Logitech G410 Atlas Spectrum", KEYBOARD),
    m(0xC331, "Logitech G810 Orion Spectrum", KEYBOARD),
    m(0xC337, "Logitech G810 Orion Spectrum", KEYBOARD),
    m(0xC333, "Logitech G610 Orion", KEYBOARD),
    m(0xC338, "Logitech G610 Orion", KEYBOARD),
    m(0xC342, "Logitech G512", KEYBOARD),
    m(0xC33C, "Logitech G512 RGB", KEYBOARD),
    m(0xC32B, "Logitech G910 Orion Spark", KEYBOARD),
    m(0xC335, "Logitech G910 Orion Spectrum", KEYBOARD),
    m(0xC339, "Logitech G Pro Gaming Keyboard", KEYBOARD),
    receiver(0xC541, "Logitech G915 Wireless RGB Mechanical Gaming Keyboard"),
    receiver(0xC547, "Logitech G915 Wireless RGB Mechanical Gaming Keyboard (Receiver 2)"),
    receiver(0xC545, "Logitech G915TKL Wireless RGB Mechanical Gaming Keyboard"),
    m(0xC33E, "Logitech G915 Wireless RGB Mechanical Gaming Keyboard (Wired)", MOUSE_IF2),
    m(0xC343, "Logitech G915TKL Wireless RGB Mechanical Gaming Keyboard (Wired)", MOUSE_IF2),
    m(0xC084, "Logitech G203 Prodigy", MOUSE),
    m(0xC092, "Logitech G203 Lightsync", MOUSE),
    m(0xC09D, "Logitech G203 Lightsync", MOUSE),
    m(0xC080, "Logitech G303 Daedalus Apex", MOUSE),
    m(0xC08F, "Logitech G403 HERO", MOUSE),
    m(0xC085, "Logitech G Pro Gaming Mouse", MOUSE),
    m(0xC08C, "Logitech G Pro HERO Gaming Mouse", MOUSE),
    m(0xC332, "Logitech G502 Proteus Spectrum Gaming Mouse", MOUSE),
    m(0xC08B, "Logitech G502 HERO Gaming Mouse", MOUSE),
    m(0xC083, "Logitech G403 Prodigy Gaming Mouse", MOUSE),
    m(0xC08D, "Logitech G502 Wireless Gaming Mouse (wired)", MOUSE_ANY),
    m(0xC082, "Logitech G403 Wireless Gaming Mouse (wired)", MOUSE),
    m(0xC087, "Logitech G703 Wireless Gaming Mouse (wired)", MOUSE),
    m(0xC090, "Logitech G703 HERO Wireless Gaming Mouse (wired)", MOUSE_ANY),
    m(0xC081, "Logitech G900 Wireless Gaming Mouse (wired)", MOUSE),
    m(0xC086, "Logitech G903 Wireless Gaming Mouse (wired)", MOUSE),
    m(0xC091, "Logitech G903 HERO Wireless Gaming Mouse (wired)", MOUSE_IF2),
    m(0xC088, "Logitech G Pro Wireless Gaming Mouse (wired)", MOUSE_IF2),
    // The Linux kernel makes one HID node for each device behind a receiver.
    m(0x405D, "Logitech G403 Wireless Gaming Mouse", MOUSE_IF2),
    m(0x407F, "Logitech G502 Wireless Gaming Mouse", MOUSE_IF2),
    m(0x4070, "Logitech G703 Wireless Gaming Mouse", MOUSE_IF2),
    m(0x4086, "Logitech G703 HERO Wireless Gaming Mouse", MOUSE_IF2),
    m(0x4053, "Logitech G900 Wireless Gaming Mouse", MOUSE_IF2),
    m(0x4067, "Logitech G903 Wireless Gaming Mouse", MOUSE_IF2),
    m(0x4087, "Logitech G903 HERO Wireless Gaming Mouse", MOUSE_IF2),
    m(0x4079, "Logitech G Pro Wireless Gaming Mouse", MOUSE_IF2),
    m(0x405F, "Logitech Powerplay Mat", MOUSE_IF2),
    m(0x0A5B, "Logitech G933 Lightsync Headset", HEADSET),
    m(0x0A5C, "Logitech G633 Gaming Headset", HEADSET),
    m(0x0A89, "Logitech G635 Gaming Headset", HEADSET),
    m(0x0AB5, "Logitech G733 Gaming Headset", HEADSET),
    m(0x0AFE, "Logitech G733 Gaming Headset", HEADSET),
    m(0x0B1F, "Logitech G733 Gaming Headset", HEADSET),
    m(0x0A87, "Logitech G935 Gaming Headset", HEADSET),
    Model {
        vid: VID,
        pid: 0xC24A,
        name: "Logitech G600 Gaming Mouse",
        filter: F::ip(1, 0xFF80),
        family: Family::G600,
    },
    // The usage is 1 or 3. It depends on the firmware.
    x56(0x2221, "Logitech X56 Rhino Hotas Joystick", 1),
    x56(0x2221, "Logitech X56 Rhino Hotas Joystick", 3),
    x56(0xA221, "Logitech X56 Rhino Hotas Throttle", 1),
    x56(0xA221, "Logitech X56 Rhino Hotas Throttle", 3),
];

fn find_model(dev: &HidDeviceInfo) -> Option<&'static Model> {
    MODELS
        .iter()
        .find(|m| m.vid == dev.vendor_id && m.pid == dev.product_id && m.filter.matches(dev))
}

pub struct LogitechDriver;

impl HidDriverPlugin for LogitechDriver {
    fn descriptor(&self) -> DriverDescriptor {
        let mut devices: Vec<SupportedDevice> = MODELS
            .iter()
            .map(|m| SupportedDevice {
                vendor: "Logitech G",
                model: m.name,
                vendor_id: m.vid,
                product_id: m.pid,
            })
            .collect();
        devices.dedup_by_key(|d| (d.vendor_id, d.product_id));
        DriverDescriptor {
            id: "logitech-hidpp",
            vendor: "Logitech G",
            protocol: "HID++ 2.0 lighting (0x8070/0x8071/0x8080/0x8081), G600, and X56",
            devices,
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        find_model(dev).is_some()
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let model = find_model(dev).ok_or_else(|| {
            ControllerError::Protocol("this interface is not a Logitech lighting interface".into())
        })?;
        let handle = transport.open_path(&dev.path)?;
        let info = |description: &str| {
            device_info(
                "logitech-hidpp",
                "Logitech G",
                model.name,
                description,
                DeviceType::Peripheral,
                dev,
            )
        };
        match model.family {
            Family::Hidpp(index) => {
                let mut hidpp = Hidpp {
                    handle,
                    second: None,
                    index,
                    paired: dev.product_id & 0xFF00 == 0x4000,
                };
                let lighting = discover(&mut hidpp)?;
                if matches!(lighting.keys, Some(Keys::V1 { .. })) {
                    // Windows has a separate node for the 64-byte reports.
                    if let Ok(node) = find_sibling(dev, transport, F::pu(0xFF43, 0x0604)) {
                        hidpp.second = Some(transport.open_path(&node.path)?);
                    }
                }
                let (zones, modes) = (lighting.zones(), lighting.modes());
                Ok(Box::new(PeripheralController::new(
                    info(lighting.description()),
                    zones,
                    modes,
                    Box::new(HidppProtocol {
                        hidpp,
                        lighting,
                        claimed: false,
                        keys_active: false,
                    }),
                )))
            }
            Family::G600 => Ok(Box::new(PeripheralController::new(
                info("Logitech G600 HID mouse"),
                vec![fixed_zone("Side Buttons", ZoneType::Single, 1)],
                vec![
                    Mode::direct(0),
                    Mode::hardware_effect("Breathing", 1, true),
                    Mode::hardware_effect("Spectrum Cycle", 2, false),
                ],
                Box::new(G600 { handle }),
            ))),
            Family::X56 => Ok(Box::new(PeripheralController::new(
                info("Logitech X56 HID controller"),
                vec![fixed_zone("Primary", ZoneType::Single, 1)],
                vec![Mode::direct(0)],
                Box::new(X56 { handle }),
            ))),
        }
    }
}

// HID++ 2.0 transport.

/// Number that marks the requests of this program.
const SOFTWARE_ID: u8 = 0x0A;
const REPORT_LONG: u8 = 0x11;
const REPORT_VERY_LONG: u8 = 0x12;
const LONG_LEN: usize = 20;
const VERY_LONG_LEN: usize = 64;
const REPLY_TIMEOUT_MS: i32 = 300;
const ERROR_BUSY: u8 = 0x08;

struct Hidpp {
    handle: Box<dyn HidDeviceHandle>,
    /// Node for the very long reports when it is not the same node.
    second: Option<Box<dyn HidDeviceHandle>>,
    index: u8,
    /// The Linux kernel made this node for a device behind a receiver.
    paired: bool,
}

impl Hidpp {
    /// Send a request and return the reply data after the 4-byte header.
    fn request(&mut self, feature: u8, function: u8, data: &[u8]) -> Result<Vec<u8>> {
        let call = function | SOFTWARE_ID;
        let mut packet = [0u8; LONG_LEN];
        packet[..4].copy_from_slice(&[REPORT_LONG, self.index, feature, call]);
        packet[4..4 + data.len()].copy_from_slice(data);
        drain_input(self.handle.as_mut());
        for _ in 0..10 {
            self.handle.write(&packet)?;
            match self.read_reply(feature, call)? {
                Reply::Data(data) => return Ok(data),
                Reply::Error(ERROR_BUSY) => std::thread::sleep(Duration::from_millis(5)),
                Reply::Error(code) => {
                    return Err(ControllerError::Protocol(format!(
                        "HID++ feature {feature:02x} function {function:02x} \
                         returns error {code:02x}"
                    )))
                }
            }
        }
        Err(ControllerError::Protocol("the HID++ device is busy".into()))
    }

    fn read_reply(&mut self, feature: u8, call: u8) -> Result<Reply> {
        // Other reports can arrive first, for example a battery event.
        for _ in 0..32 {
            let mut buf = [0u8; VERY_LONG_LEN];
            let n = self.handle.read_timeout(&mut buf, REPLY_TIMEOUT_MS)?;
            if n == 0 {
                break;
            }
            // The Linux receiver driver sends a request for index 0xFF to the paired
            // device. The reply has the index of this device (1 to 7).
            let own_index = buf[1] == self.index || (self.paired && (1..=7).contains(&buf[1]));
            if n < 7 || !(0x10..=REPORT_VERY_LONG).contains(&buf[0]) || !own_index {
                continue;
            }
            // Error report 0xFF is HID++ 2.0. Error report 0x8F is HID++ 1.0.
            if matches!(buf[2], 0xFF | 0x8F) && buf[3] == feature && buf[4] == call {
                return Ok(Reply::Error(buf[5]));
            }
            if buf[2] == feature && buf[3] == call {
                return Ok(Reply::Data(buf[4..n].to_vec()));
            }
        }
        Err(ControllerError::Protocol(
            "the device gives no valid HID++ reply. The device is possibly off".into(),
        ))
    }

    /// Return the position of a feature, or `None` when the device does not have it.
    fn feature(&mut self, page: u16) -> Result<Option<u8>> {
        let reply = self.request(0x00, 0x00, &page.to_be_bytes())?;
        Ok(Some(reply[0]).filter(|&index| index != 0))
    }

    /// Send a very long report without a wait for the reply.
    fn write_very_long(&mut self, feature: u8, function: u8, data: &[u8]) -> Result<()> {
        let mut packet = [0u8; VERY_LONG_LEN];
        let call = function | SOFTWARE_ID;
        packet[..4].copy_from_slice(&[REPORT_VERY_LONG, self.index, feature, call]);
        packet[4..4 + data.len()].copy_from_slice(data);
        let handle = self.second.as_mut().unwrap_or(&mut self.handle);
        handle.write(&packet).map(|_| ())
    }
}

enum Reply {
    Data(Vec<u8>),
    Error(u8),
}

fn be16(data: &[u8], offset: usize) -> u16 {
    let byte = |i| data.get(i).copied().unwrap_or(0);
    u16::from_be_bytes([byte(offset), byte(offset + 1)])
}

// Lighting features.

const FEATURE_DISABLE_KEYS: u16 = 0x4522;
const FEATURE_ZONES_V1: u16 = 0x8070;
const FEATURE_ZONES_V2: u16 = 0x8071;
const FEATURE_KEYS_V1: u16 = 0x8080;
const FEATURE_KEYS_V2: u16 = 0x8081;

const EFFECT_OFF: u16 = 0x0000;
const EFFECT_STATIC: u16 = 0x0001;
const EFFECT_CYCLE: u16 = 0x0003;
const EFFECT_WAVE: u16 = 0x0004;
const EFFECT_BREATHING: u16 = 0x000A;
const EFFECT_CYCLE_SATURATION: u16 = 0x0015;
const EFFECT_WAVE_SATURATION: u16 = 0x0016;

/// Mode values of the hardware effects.
const MODE_BREATHING: u16 = 1;
const MODE_CYCLE: u16 = 2;
const MODE_WAVE: u16 = 3;

/// Key types of feature 0x8080: keyboard, media keys, G keys, buttons, logo.
/// The driver does not use type 0x40, which has the status indicators.
const KEY_TYPES: [u16; 5] = [0x01, 0x02, 0x04, 0x08, 0x10];

#[derive(Debug, Clone, Copy)]
struct Effect {
    /// Position in the effect list of the zone.
    index: u8,
    id: u16,
    period: u16,
}

#[derive(Debug)]
struct EffectZone {
    location: u16,
    effects: Vec<Effect>,
}

impl EffectZone {
    fn find(&self, ids: &[u16]) -> Option<Effect> {
        ids.iter()
            .find_map(|id| self.effects.iter().find(|e| e.id == *id).copied())
    }
}

/// Zone effects (feature 0x8070 or 0x8071).
#[derive(Debug)]
struct Zones {
    feature: u8,
    v2: bool,
    zones: Vec<EffectZone>,
}

#[derive(Debug)]
enum Keys {
    /// Feature 0x8080: key type and key numbers.
    V1 { feature: u8, keys: Vec<(u16, u8)> },
    /// Feature 0x8081. Keyboards have feature 0x4522 also.
    V2 {
        feature: u8,
        disable_keys: Option<u8>,
        keys: Vec<u8>,
    },
}

#[derive(Debug)]
struct Lighting {
    effects: Option<Zones>,
    keys: Option<Keys>,
}

/// Read the lighting features. All requests in this function only read.
fn discover(hidpp: &mut Hidpp) -> Result<Lighting> {
    if let Some(feature) = hidpp.feature(FEATURE_KEYS_V1)? {
        let keys = discover_keys_v1(hidpp, feature)?;
        if !keys.is_empty() {
            // These keyboards show the key colors without a software claim. A
            // claim of the zone effects stops the key colors on some models.
            return Ok(Lighting {
                effects: None,
                keys: Some(Keys::V1 { feature, keys }),
            });
        }
    }
    let effects = discover_effects(hidpp)?;
    let Some(effects) = effects else {
        return Err(ControllerError::Protocol(
            "the device has no supported HID++ lighting feature".into(),
        ));
    };
    let mut keys = None;
    if effects.v2 {
        if let Some(feature) = hidpp.feature(FEATURE_KEYS_V2)? {
            let numbers = discover_keys_v2(hidpp, feature)?;
            let disable_keys = hidpp.feature(FEATURE_DISABLE_KEYS)?;
            // The driver knows the takeover sequence of the keyboards with
            // feature 0x4522 and of the G203 Lightsync with three LEDs.
            if disable_keys.is_some() || (1..=3).contains(&numbers.len()) {
                keys = Some(Keys::V2 {
                    feature,
                    disable_keys,
                    keys: numbers,
                });
            }
        }
    }
    let has_static = |z: &EffectZone| z.find(&[EFFECT_STATIC]).is_some();
    if keys.is_none() && !effects.zones.iter().any(has_static) {
        return Err(ControllerError::Protocol(
            "the device has no static HID++ lighting effect".into(),
        ));
    }
    Ok(Lighting {
        effects: Some(effects),
        keys,
    })
}

fn discover_effects(hidpp: &mut Hidpp) -> Result<Option<Zones>> {
    if let Some(feature) = hidpp.feature(FEATURE_ZONES_V2)? {
        let count = hidpp.request(feature, 0x00, &[0xFF, 0xFF, 0x00])?[2];
        let mut zones = Vec::new();
        for zone in 0..count.min(16) {
            let info = hidpp.request(feature, 0x00, &[zone, 0xFF, 0x00])?;
            let mut effects = Vec::new();
            for index in 0..info.get(4).copied().unwrap_or(0).min(32) {
                let e = hidpp.request(feature, 0x00, &[zone, index, 0x00])?;
                effects.push(effect(index, &e));
            }
            zones.push(EffectZone {
                location: be16(&info, 2),
                effects,
            });
        }
        return Ok(Some(Zones {
            feature,
            v2: true,
            zones,
        }));
    }
    let Some(feature) = hidpp.feature(FEATURE_ZONES_V1)? else {
        return Ok(None);
    };
    let count = hidpp.request(feature, 0x00, &[])?[0];
    let mut zones = Vec::new();
    for zone in 0..count.min(16) {
        let info = hidpp.request(feature, 0x10, &[zone])?;
        let mut effects = Vec::new();
        for index in 0..info.get(3).copied().unwrap_or(0).min(32) {
            let e = hidpp.request(feature, 0x20, &[zone, index])?;
            effects.push(effect(index, &e));
        }
        zones.push(EffectZone {
            location: be16(&info, 1),
            effects,
        });
    }
    Ok(Some(Zones {
        feature,
        v2: false,
        zones,
    }))
}

fn effect(index: u8, reply: &[u8]) -> Effect {
    Effect {
        index,
        id: be16(reply, 2),
        period: match be16(reply, 6) {
            0 => 5000,
            period => period,
        },
    }
}

fn discover_keys_v1(hidpp: &mut Hidpp, feature: u8) -> Result<Vec<(u16, u8)>> {
    let types = be16(&hidpp.request(feature, 0x00, &[])?, 0);
    let mut keys = Vec::new();
    for key_type in KEY_TYPES.into_iter().filter(|t| types & t != 0) {
        let [hi, lo] = key_type.to_be_bytes();
        // Some keyboards report a key type that they do not have.
        let Ok(info) = hidpp.request(feature, 0x10, &[hi, lo]) else {
            continue;
        };
        let count = usize::from(be16(&info, 0)).min(256);
        let mut start = 0;
        while start < count {
            let [start_hi, start_lo] = (start as u16).to_be_bytes();
            let Ok(reply) = hidpp.request(feature, 0x20, &[hi, lo, start_hi, start_lo, 0]) else {
                break;
            };
            // A 4-byte header, then the number and the color of each key.
            let entries = reply.get(4..).unwrap_or_default().as_chunks::<4>().0.iter();
            let step = entries.len();
            let before = keys.len();
            keys.extend(entries.filter(|e| e[0] != 0).map(|e| (key_type, e[0])));
            if step == 0 || keys.len() == before {
                break;
            }
            start += step;
        }
    }
    let mut seen = std::collections::HashSet::new();
    keys.retain(|key| seen.insert(*key));
    Ok(keys)
}

fn discover_keys_v2(hidpp: &mut Hidpp, feature: u8) -> Result<Vec<u8>> {
    let mut keys = Vec::new();
    for page in 0..3u8 {
        let reply = hidpp.request(feature, 0x00, &[0x00, page, 0x00])?;
        for (i, bits) in reply.iter().skip(2).take(14).enumerate() {
            for bit in (0..8).filter(|bit| bits & (1 << bit) != 0) {
                let number = usize::from(page) * 112 + i * 8 + bit;
                // 0 and 0xFF have a special function in the color packets.
                if (1..0xFF).contains(&number) {
                    keys.push(number as u8);
                }
            }
        }
    }
    Ok(keys)
}

impl Lighting {
    fn description(&self) -> &'static str {
        match (&self.keys, &self.effects) {
            (Some(Keys::V1 { .. }), _) => "Logitech G HID++ 2.0 device (feature 0x8080)",
            (Some(Keys::V2 { .. }), _) => "Logitech G HID++ 2.0 device (feature 0x8081)",
            (None, Some(Zones { v2: true, .. })) => "Logitech G HID++ 2.0 device (feature 0x8071)",
            _ => "Logitech G HID++ 2.0 device (feature 0x8070)",
        }
    }

    fn zones(&self) -> Vec<Zone> {
        match (&self.keys, &self.effects) {
            (Some(Keys::V1 { keys, .. }), _) => {
                vec![fixed_zone("Keyboard", ZoneType::Matrix, keys.len())]
            }
            (Some(Keys::V2 { keys, .. }), _) if keys.len() <= 3 => {
                vec![fixed_zone("Mouse", ZoneType::Linear, keys.len())]
            }
            (Some(Keys::V2 { keys, .. }), _) => {
                vec![fixed_zone("Keyboard", ZoneType::Matrix, keys.len())]
            }
            (None, effects) => effects
                .iter()
                .flat_map(|e| &e.zones)
                .enumerate()
                .map(|(i, zone)| {
                    let name = match zone.location {
                        1 => "Primary".to_string(),
                        2 => "Logo".to_string(),
                        3 => "Left".to_string(),
                        4 => "Right".to_string(),
                        5 => "Combined".to_string(),
                        _ => format!("Zone {}", i + 1),
                    };
                    fixed_zone(&name, ZoneType::Single, 1)
                })
                .collect(),
        }
    }

    fn modes(&self) -> Vec<Mode> {
        let has = |ids: &[u16]| {
            self.effects
                .iter()
                .flat_map(|e| &e.zones)
                .any(|z| z.find(ids).is_some())
        };
        let mut modes = vec![Mode::direct(0)];
        for (name, value, color) in [
            ("Breathing", MODE_BREATHING, true),
            ("Spectrum Cycle", MODE_CYCLE, false),
            ("Wave", MODE_WAVE, false),
        ] {
            if has(effect_ids(value)) {
                modes.push(dimmable_effect(name, value, color));
            }
        }
        modes
    }
}

/// HID++ effects for a mode, best match first.
fn effect_ids(mode: u16) -> &'static [u16] {
    match mode {
        MODE_BREATHING => &[EFFECT_BREATHING],
        MODE_CYCLE => &[EFFECT_CYCLE, EFFECT_CYCLE_SATURATION],
        _ => &[EFFECT_WAVE, EFFECT_WAVE_SATURATION],
    }
}

/// Parameters 2 to 11 of the "set effect" request.
fn effect_parameters(effect: Effect, color: Rgb, brightness: u8) -> [u8; 10] {
    let [period_hi, period_lo] = effect.period.to_be_bytes();
    let Rgb { r, g, b } = color;
    match effect.id {
        EFFECT_STATIC if color == Rgb::BLACK => [0; 10],
        EFFECT_STATIC => [r, g, b, 2, 0, 0, 0, 0, 0, 0],
        EFFECT_BREATHING => [r, g, b, period_hi, period_lo, 0, brightness, 0, 0, 0],
        EFFECT_CYCLE => [0, 0, 0, 0, 0, period_hi, period_lo, brightness, 0, 0],
        EFFECT_WAVE => [0, 0, 0, 0, 0, 0, period_lo, 1, brightness.max(1), period_hi],
        EFFECT_CYCLE_SATURATION => [0, 0xFF, 0, 0, 0, 0, period_hi, period_lo, brightness, 0],
        EFFECT_WAVE_SATURATION => [0, 0xFF, 0, 0, 0, 0, period_hi, period_lo, brightness, 1],
        _ => [0; 10],
    }
}

struct HidppProtocol {
    hidpp: Hidpp,
    lighting: Lighting,
    /// The software has control of the zone effects.
    claimed: bool,
    /// The device shows the key colors.
    keys_active: bool,
}

impl HidppProtocol {
    /// Take the control of the lighting from the firmware.
    fn claim(&mut self) -> Result<()> {
        let Some(effects) = &self.lighting.effects else {
            return Ok(());
        };
        if self.claimed {
            return Ok(());
        }
        if effects.v2 {
            // Bit 1 of the last value also stops the power management of the
            // firmware. Only the G203 Lightsync needs it.
            let small_mouse = matches!(
                self.lighting.keys,
                Some(Keys::V2 {
                    disable_keys: None,
                    ..
                })
            );
            let flags = if small_mouse { 7 } else { 5 };
            self.hidpp
                .request(effects.feature, 0x50, &[0x01, 0x03, flags])?;
        } else {
            self.hidpp.request(effects.feature, 0x80, &[0x01, 0x01])?;
        }
        self.claimed = true;
        Ok(())
    }

    fn set_zone(
        &mut self,
        zone: usize,
        effect: Effect,
        color: Rgb,
        brightness: u8,
        keep: bool,
    ) -> Result<()> {
        let Some(effects) = &self.lighting.effects else {
            return Ok(());
        };
        let mut data = [0u8; 13];
        data[0] = zone as u8;
        data[1] = effect.index;
        data[2..12].copy_from_slice(&effect_parameters(effect, color, brightness));
        data[12] = u8::from(keep);
        let function = if effects.v2 { 0x10 } else { 0x30 };
        self.hidpp.request(effects.feature, function, &data)?;
        Ok(())
    }

    /// Stop the zone effects, because they cover the key colors.
    fn start_keys(&mut self) -> Result<()> {
        let Some(Keys::V2 {
            disable_keys: Some(feature),
            ..
        }) = self.lighting.keys
        else {
            return Ok(());
        };
        self.hidpp.request(feature, 0x30, &[])?;
        self.hidpp.request(feature, 0x10, &[])?;
        let zones = self.lighting.effects.as_ref().map_or(0, |e| e.zones.len());
        let off = Effect {
            index: 0,
            id: EFFECT_OFF,
            period: 0,
        };
        for zone in 0..zones {
            self.set_zone(zone, off, Rgb::BLACK, 0, true)?;
        }
        Ok(())
    }

    fn write_keys(&mut self, colors: &[Rgb]) -> Result<()> {
        match &self.lighting.keys {
            Some(Keys::V1 { feature, keys }) => {
                let leds: Vec<_> = keys.iter().zip(colors).collect();
                for group in leds.chunk_by(|a, b| a.0 .0 == b.0 .0) {
                    for chunk in group.chunks(14) {
                        let mut data = chunk[0].0 .0.to_be_bytes().to_vec();
                        data.extend((chunk.len() as u16).to_be_bytes());
                        data.extend(chunk.iter().flat_map(|((_, key), c)| [*key, c.r, c.g, c.b]));
                        self.hidpp.write_very_long(*feature, 0x30, &data)?;
                    }
                }
                self.hidpp.request(*feature, 0x50, &[])?;
            }
            Some(Keys::V2 { feature, keys, .. }) => {
                let leds: Vec<_> = keys.iter().zip(colors).collect();
                for chunk in leds.chunks(4) {
                    let mut data: Vec<u8> = chunk
                        .iter()
                        .flat_map(|(key, c)| [**key, c.r, c.g, c.b])
                        .collect();
                    if chunk.len() < 4 {
                        data.push(0xFF);
                    }
                    self.hidpp.request(*feature, 0x10, &data)?;
                }
                self.hidpp.request(*feature, 0x70, &[])?;
            }
            None => {}
        }
        Ok(())
    }
}

impl Protocol for HidppProtocol {
    fn reacquire(&mut self) -> Result<()> {
        self.claimed = false;
        self.keys_active = false;
        Ok(())
    }

    fn write_frame(&mut self, colors: &[Rgb]) -> Result<()> {
        self.claim()?;
        if self.lighting.keys.is_some() {
            if !self.keys_active {
                self.start_keys()?;
                self.keys_active = true;
            }
            return self.write_keys(colors);
        }
        for (zone, &color) in colors.iter().enumerate() {
            let effect = self
                .lighting
                .effects
                .as_ref()
                .and_then(|e| e.zones.get(zone)?.find(&[EFFECT_STATIC]));
            if let Some(effect) = effect {
                self.set_zone(zone, effect, color, 100, false)?;
            }
        }
        Ok(())
    }

    fn set_effect(&mut self, mode: &Mode, color: Rgb, brightness: u8) -> Result<()> {
        self.claim()?;
        self.keys_active = false;
        let ids = effect_ids(mode.value);
        let cycle = effect_ids(MODE_CYCLE);
        // A logo zone frequently has no wave effect. It then shows the cycle.
        let effects: Vec<_> = self
            .lighting
            .effects
            .iter()
            .flat_map(|e| &e.zones)
            .map(|z| z.find(ids).or_else(|| z.find(cycle)))
            .collect();
        for (zone, effect) in effects.into_iter().enumerate() {
            if let Some(effect) = effect {
                self.set_zone(zone, effect, color, brightness, false)?;
            }
        }
        Ok(())
    }
}

struct G600 {
    handle: Box<dyn HidDeviceHandle>,
}

impl G600 {
    fn send(&mut self, mode: u8, seconds: u8, c: Rgb) -> Result<()> {
        self.handle
            .send_feature_report(&[0xF1, c.r, c.g, c.b, mode, seconds, 0, 0])
            .map(|_| ())
    }
}

impl Protocol for G600 {
    fn write_frame(&mut self, colors: &[Rgb]) -> Result<()> {
        self.send(0, 0, colors.first().copied().unwrap_or(Rgb::BLACK))
    }

    fn set_effect(&mut self, mode: &Mode, color: Rgb, _brightness: u8) -> Result<()> {
        self.send(mode.value as u8, 3, color)
    }
}

struct X56 {
    handle: Box<dyn HidDeviceHandle>,
}

impl Protocol for X56 {
    fn write_frame(&mut self, colors: &[Rgb]) -> Result<()> {
        let c = colors.first().copied().unwrap_or(Rgb::BLACK);
        // Command 2 sets the brightness in percent. Command 3 sets the color.
        for head in [[9, 0, 2, 100, 0, 0], [9, 0, 3, c.r, c.g, c.b]] {
            let mut report = [0u8; 64];
            report[..6].copy_from_slice(&head);
            self.handle.send_feature_report(&report)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::peripheral::test_util::{
        assert_reacquire_sends_the_mode_again, hid_info, padded,
    };
    use crate::transport::{MockHidHandle, MockHidTransport};

    const SW: u8 = SOFTWARE_ID;

    /// Reply with a long report.
    fn reply(handle: &MockHidHandle, index: u8, feature: u8, function: u8, data: &[u8]) {
        let mut r = vec![0x11, index, feature, function | SW];
        r.extend(data);
        handle.push_read_response(padded(&r, 20));
    }

    fn open(
        pid: u16,
        filter: (i32, u16, u16),
        replies: impl FnOnce(&MockHidHandle),
    ) -> (Result<Box<dyn RgbController>>, MockHidHandle) {
        let dev = hid_info("/dev/hidraw4", (VID, pid), filter.0, filter.1, filter.2);
        assert!(LogitechDriver.matches(&dev));
        let handle = MockHidHandle::new();
        replies(&handle);
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle.clone());
        (LogitechDriver.open(&dev, &tr), handle)
    }

    fn long(data: &[u8]) -> Vec<u8> {
        padded(data, 20)
    }

    /// G502 HERO: feature 0x8070 at index 2 with two zones.
    fn g502_replies(h: &MockHidHandle) {
        g502_replies_from(h, 0xFF);
    }

    fn g502_replies_from(h: &MockHidHandle, index: u8) {
        reply(h, index, 0, 0, &[0]); // 0x8080
        reply(h, index, 0, 0, &[0]); // 0x8071
        reply(h, index, 0, 0, &[2]); // 0x8070
        reply(h, index, 2, 0x00, &[2]);
        for (zone, location) in [(0, 1), (1, 2)] {
            reply(h, index, 2, 0x10, &[zone, 0, location, 3]);
            reply(h, index, 2, 0x20, &[zone, 0, 0, 0]);
            reply(h, index, 2, 0x20, &[zone, 1, 0, 1]);
            reply(h, index, 2, 0x20, &[zone, 2, 0, 3, 0, 0, 0x10, 0x20]);
        }
    }

    #[test]
    fn zone_mouse_discovers_the_features_and_sets_static_colors() {
        let (ctrl, handle) = open(0xC08B, (1, 0xFF00, 2), g502_replies);
        let mut ctrl = ctrl.unwrap();
        let names: Vec<_> = ctrl.zones().iter().map(|z| z.name.as_str()).collect();
        assert_eq!(names, ["Primary", "Logo"]);
        let discovery = handle.recorded_writes();
        assert_eq!(discovery.len(), 12);
        assert_eq!(discovery[0], long(&[0x11, 0xFF, 0, SW, 0x80, 0x80]));
        assert_eq!(discovery[2], long(&[0x11, 0xFF, 0, SW, 0x80, 0x70]));
        assert_eq!(discovery[4], long(&[0x11, 0xFF, 2, 0x10 | SW, 0]));
        assert_eq!(discovery[11], long(&[0x11, 0xFF, 2, 0x20 | SW, 1, 2]));

        reply(&handle, 0xFF, 2, 0x80, &[]);
        for _ in 0..4 {
            reply(&handle, 0xFF, 2, 0x30, &[]);
        }
        ctrl.set_all_leds(&[Rgb::new(9, 8, 7), Rgb::BLACK]).unwrap();
        ctrl.set_mode(1, None, Some(50)).unwrap();
        assert_eq!(ctrl.modes()[1].name, "Spectrum Cycle");
        assert_eq!(
            handle.recorded_writes()[12..],
            [
                long(&[0x11, 0xFF, 2, 0x80 | SW, 1, 1]),
                long(&[0x11, 0xFF, 2, 0x30 | SW, 0, 1, 9, 8, 7, 2]),
                long(&[0x11, 0xFF, 2, 0x30 | SW, 1, 1]),
                long(&[
                    0x11,
                    0xFF,
                    2,
                    0x30 | SW,
                    0,
                    2,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0x10,
                    0x20,
                    50
                ]),
                long(&[
                    0x11,
                    0xFF,
                    2,
                    0x30 | SW,
                    1,
                    2,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0x10,
                    0x20,
                    50
                ]),
            ]
        );
    }

    #[test]
    fn device_without_a_valid_reply_is_refused() {
        // No reply.
        let (ctrl, handle) = open(0xC08B, (1, 0xFF00, 2), |_| {});
        assert!(ctrl.is_err());
        assert_eq!(handle.recorded_writes().len(), 1);
        // Reply from another device index, from another program, and an error.
        let (ctrl, handle) = open(0xC08B, (1, 0xFF00, 2), |h| {
            reply(h, 0x01, 0, 0, &[5]);
            h.push_read_response(padded(&[0x11, 0xFF, 0, 0x07, 5], 20));
            h.push_read_response(padded(&[0x11, 0xFF, 0xFF, 0, SW, 0x02], 20));
        });
        assert!(ctrl.is_err());
        assert_eq!(handle.recorded_writes().len(), 1);
        // No lighting feature.
        let (ctrl, handle) = open(0xC08B, (1, 0xFF00, 2), |h| {
            for _ in 0..3 {
                reply(h, 0xFF, 0, 0, &[0]);
            }
        });
        assert!(ctrl.is_err());
        assert_eq!(handle.recorded_writes().len(), 3);
    }

    #[test]
    fn busy_device_gets_the_request_again() {
        let (ctrl, handle) = open(0xC08B, (1, 0xFF00, 2), |h| {
            h.push_read_response(padded(&[0x11, 0xFF, 0xFF, 0, SW, 0x08], 20));
            g502_replies(h);
        });
        assert!(ctrl.is_ok());
        let w = handle.recorded_writes();
        assert_eq!(w[0], w[1]);
        assert_eq!(w.len(), 13);
    }

    /// Discovery replies of a device with features 0x8071 and 0x8081.
    fn v2_replies(h: &MockHidHandle, index: u8, bitmap: &[u8], disable_keys: u8) {
        reply(h, index, 0, 0, &[0]); // 0x8080
        reply(h, index, 0, 0, &[0x0F]); // 0x8071
        reply(h, index, 0x0F, 0x00, &[0xFF, 0xFF, 1]);
        reply(h, index, 0x0F, 0x00, &[0, 0xFF, 0, 1, 2]);
        reply(h, index, 0x0F, 0x00, &[0, 0, 0, 0]);
        reply(h, index, 0x0F, 0x00, &[0, 1, 0, 4, 0, 0, 0x0B, 0xB8]);
        reply(h, index, 0, 0, &[0x10]); // 0x8081
        let mut page = vec![0, 0];
        page.extend(bitmap);
        reply(h, index, 0x10, 0x00, &page);
        reply(h, index, 0x10, 0x00, &[0, 1]);
        reply(h, index, 0x10, 0x00, &[0, 2]);
        reply(h, index, 0, 0, &[disable_keys]); // 0x4522
    }

    #[test]
    fn g915_receiver_takes_over_and_writes_keys() {
        // Keys 1 to 5. Bit 0 is not a key.
        let (ctrl, handle) = open(0xC541, (2, 0xFF00, 2), |h| {
            v2_replies(h, 1, &[0b0011_1111], 8);
        });
        let mut ctrl = ctrl.unwrap();
        assert_eq!(ctrl.total_leds(), 5);
        let start = handle.recorded_writes().len();
        assert_eq!(start, 11);
        let answers = |h: &MockHidHandle| {
            reply(h, 1, 0x10, 0x10, &[]);
            reply(h, 1, 0x10, 0x10, &[]);
            reply(h, 1, 0x10, 0x70, &[]);
        };
        reply(&handle, 1, 0x0F, 0x50, &[]);
        reply(&handle, 1, 8, 0x30, &[]);
        reply(&handle, 1, 8, 0x10, &[]);
        reply(&handle, 1, 0x0F, 0x10, &[]);
        answers(&handle);
        ctrl.set_all_leds(&[Rgb::new(9, 8, 7); 5]).unwrap();
        answers(&handle);
        ctrl.set_all_leds(&[Rgb::new(9, 8, 7); 5]).unwrap();
        let keys = [
            long(&[
                0x11,
                1,
                0x10,
                0x10 | SW,
                1,
                9,
                8,
                7,
                2,
                9,
                8,
                7,
                3,
                9,
                8,
                7,
                4,
                9,
                8,
                7,
            ]),
            long(&[0x11, 1, 0x10, 0x10 | SW, 5, 9, 8, 7, 0xFF]),
            long(&[0x11, 1, 0x10, 0x70 | SW]),
        ];
        let mut expected = vec![
            long(&[0x11, 1, 0x0F, 0x50 | SW, 1, 3, 5]),
            long(&[0x11, 1, 8, 0x30 | SW]),
            long(&[0x11, 1, 8, 0x10 | SW]),
            long(&[
                0x11,
                1,
                0x0F,
                0x10 | SW,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                1,
            ]),
        ];
        expected.extend(keys.clone());
        expected.extend(keys);
        assert_eq!(handle.recorded_writes()[start..], expected);
    }

    #[test]
    fn g203_lightsync_writes_three_leds() {
        let (ctrl, handle) = open(0xC092, (1, 0xFF00, 2), |h| {
            v2_replies(h, 0xFF, &[0b1110], 0);
        });
        let mut ctrl = ctrl.unwrap();
        assert_eq!(ctrl.zones()[0].name, "Mouse");
        let start = handle.recorded_writes().len();
        reply(&handle, 0xFF, 0x0F, 0x50, &[]);
        reply(&handle, 0xFF, 0x10, 0x10, &[]);
        reply(&handle, 0xFF, 0x10, 0x70, &[]);
        reply(&handle, 0xFF, 0x0F, 0x10, &[]);
        ctrl.set_all_leds(&[Rgb::new(9, 8, 7); 3]).unwrap();
        ctrl.set_mode(1, None, None).unwrap();
        assert_eq!(ctrl.modes()[1].name, "Wave");
        assert_eq!(
            handle.recorded_writes()[start..],
            [
                long(&[0x11, 0xFF, 0x0F, 0x50 | SW, 1, 3, 7]),
                long(&[
                    0x11,
                    0xFF,
                    0x10,
                    0x10 | SW,
                    1,
                    9,
                    8,
                    7,
                    2,
                    9,
                    8,
                    7,
                    3,
                    9,
                    8,
                    7,
                    0xFF,
                ]),
                long(&[0x11, 0xFF, 0x10, 0x70 | SW]),
                long(&[
                    0x11,
                    0xFF,
                    0x0F,
                    0x10 | SW,
                    0,
                    1,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0xB8,
                    1,
                    100,
                    0x0B,
                ]),
            ]
        );
    }

    #[test]
    fn unknown_key_takeover_uses_the_zone_effects() {
        // Four LEDs without feature 0x4522 and no static effect.
        let (ctrl, _) = open(0xC092, (1, 0xFF00, 2), |h| {
            v2_replies(h, 0xFF, &[0b1_1110], 0);
        });
        assert!(ctrl.is_err());
    }

    #[test]
    fn g810_writes_very_long_reports() {
        let (ctrl, handle) = open(0xC337, (1, 0xFF43, 0x0602), |h| {
            reply(h, 0xFF, 0, 0, &[0x0C]);
            // Key types: keyboard, media, logo, indicators.
            reply(h, 0xFF, 0x0C, 0x00, &[0, 0x53, 0, 0, 4, 0, 16]);
            reply(h, 0xFF, 0x0C, 0x10, &[0, 15]);
            let mut page = vec![0x12, 0xFF, 0x0C, 0x20 | SW, 0, 1, 0, 0];
            for key in 4..18 {
                page.extend([key, 0, 0, 0]);
            }
            h.push_read_response(page);
            h.push_read_response(padded(&[0x12, 0xFF, 0x0C, 0x20 | SW, 0, 1, 0, 14, 18], 64));
            // The keyboard refuses the media type.
            h.push_read_response(padded(&[0x11, 0xFF, 0xFF, 0x0C, 0x10 | SW, 2], 20));
            reply(h, 0xFF, 0x0C, 0x10, &[0, 1]);
            reply(h, 0xFF, 0x0C, 0x20, &[0, 0x10, 0, 0, 1]);
        });
        let mut ctrl = ctrl.unwrap();
        assert_eq!(ctrl.total_leds(), 16);
        let start = handle.recorded_writes().len();
        assert_eq!(
            handle.recorded_writes()[4],
            long(&[0x11, 0xFF, 0x0C, 0x20 | SW, 0, 1, 0, 14, 0])
        );
        reply(&handle, 0xFF, 0x0C, 0x50, &[]);
        ctrl.set_all_leds(&[Rgb::new(9, 8, 7); 16]).unwrap();
        let mut first = vec![0x12, 0xFF, 0x0C, 0x30 | SW, 0, 1, 0, 14];
        for key in 4..18 {
            first.extend([key, 9, 8, 7]);
        }
        assert_eq!(
            handle.recorded_writes()[start..],
            [
                padded(&first, 64),
                padded(&[0x12, 0xFF, 0x0C, 0x30 | SW, 0, 1, 0, 1, 18, 9, 8, 7], 64),
                padded(
                    &[0x12, 0xFF, 0x0C, 0x30 | SW, 0, 0x10, 0, 1, 1, 9, 8, 7],
                    64
                ),
                long(&[0x11, 0xFF, 0x0C, 0x50 | SW]),
            ]
        );
    }

    #[test]
    fn g600_and_x56_use_feature_reports() {
        let (ctrl, handle) = open(0xC24A, (1, 0xFF80, 0x80), |_| {});
        let mut ctrl = ctrl.unwrap();
        ctrl.set_all_leds(&[Rgb::new(9, 8, 7)]).unwrap();
        ctrl.set_mode(1, Some(Rgb::new(1, 2, 3)), None).unwrap();
        assert_eq!(
            handle.recorded_feature_writes(),
            [[0xF1, 9, 8, 7, 0, 0, 0, 0], [0xF1, 1, 2, 3, 1, 3, 0, 0]]
        );

        let dev = hid_info("x", (X56_VID, 0x2221), 2, 0xFF00, 3);
        let handle = MockHidHandle::new();
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle.clone());
        let mut ctrl = LogitechDriver.open(&dev, &tr).unwrap();
        ctrl.set_all_leds(&[Rgb::new(9, 8, 7)]).unwrap();
        assert_eq!(
            handle.recorded_feature_writes(),
            [padded(&[9, 0, 2, 100], 64), padded(&[9, 0, 3, 9, 8, 7], 64)]
        );
    }

    #[test]
    fn other_interfaces_do_not_match() {
        for (pid, iface, page, usage) in [
            (0xC08B, 1, 0xFF00, 1),
            (0xC08B, 0, 0xFF00, 2),
            (0xC08B, 1, 0, 0),
            (0xC336, 1, 0xFF43, 0x0604),
            (0xC539, 2, 0xFF00, 1),
        ] {
            assert!(!LogitechDriver.matches(&hid_info("a", (VID, pid), iface, page, usage)));
        }
    }

    #[test]
    fn device_behind_a_receiver_replies_with_its_paired_index() {
        let (ctrl, _) = open(0x407F, (2, 0xFF00, 2), |h| g502_replies_from(h, 1));
        assert_eq!(ctrl.unwrap().zones().len(), 2);
    }

    #[test]
    fn reacquire_takes_the_control_from_the_firmware_again() {
        let (ctrl, handle) = open(0xC08B, (1, 0xFF00, 2), g502_replies);
        for claim in [true, false, true, false] {
            if claim {
                reply(&handle, 0xFF, 2, 0x80, &[]);
            }
            for _ in 0..2 {
                reply(&handle, 0xFF, 2, 0x30, &[]);
            }
        }
        let reports = || handle.recorded_writes();
        assert_reacquire_sends_the_mode_again(ctrl.unwrap().as_mut(), &reports);
    }
}
