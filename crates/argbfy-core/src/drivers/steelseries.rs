//! SteelSeries USB HID driver for mice, keyboards, headsets, and mouse mats.
//!
//! Each model family has its own packet format. The driver asks the models with
//! a version or brightness query for a reply before it writes a color. The
//! other families have no query, so the interface and the usage select them.

use crate::color::Rgb;
use crate::controller::{ControllerError, DeviceType, Mode, Result, RgbController, Zone, ZoneType};
use crate::drivers::peripheral::{
    device_info, dimmable_effect, drain_input, fixed_zone, HidFilter as F, PeripheralController,
    Protocol,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};
use std::time::Duration;

const VID: u16 = 0x1038;
const REPLY_TIMEOUT_MS: i32 = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Aerox3,
    Aerox5,
    /// 2.4 GHz receiver of the wireless Aerox models.
    AeroxRadio,
    /// Wireless Aerox model with a cable.
    AeroxCable,
    Rival100,
    Rival300,
    Rival3,
    Rival3Wireless,
    Rival5,
    Rival600,
    Rival650,
    Rival700,
    /// Sensei 310, Sensei TEN, and Rival 310.
    Sensei,
    Siberia350,
    Arctis5,
    ArctisNova3,
    Qck,
    Apex3,
    Apex3Tkl,
    ApexGen1,
    ApexGen2,
    ApexGen3,
    /// The firmware version selects generation 1 or 3.
    ApexProTkl,
    /// Shorter report. The firmware version selects generation 2 or 3.
    Apex9,
    /// 2.4 GHz receiver of the wireless Apex Pro models.
    ApexRadio,
    ApexM750,
    /// Apex, Apex Fnatic, and Apex 350 with five zones.
    OldApex,
}

struct Model {
    pid: u16,
    name: &'static str,
    filters: &'static [F],
    family: Family,
}

const fn m(pid: u16, name: &'static str, filters: &'static [F], family: Family) -> Model {
    Model {
        pid,
        name,
        filters,
        family,
    }
}

const IF0: &[F] = &[F::i(0)];
const IF1: &[F] = &[F::i(1)];
const IF3: &[F] = &[F::i(3)];
const FFC0_IF3: &[F] = &[F::ipu(3, 0xFFC0, 1)];

#[rustfmt::skip]
const MODELS: &[Model] = &[
    m(0x1838, "SteelSeries Aerox 3 Wireless", FFC0_IF3, Family::AeroxRadio),
    m(0x183A, "SteelSeries Aerox 3 Wireless Wired", FFC0_IF3, Family::AeroxCable),
    m(0x1878, "SteelSeries Aerox 3 CS2 Dragon Lore Edition Wireless", FFC0_IF3, Family::AeroxRadio),
    m(0x187A, "SteelSeries Aerox 3 CS2 Dragon Lore Edition Wireless Wired", FFC0_IF3, Family::AeroxCable),
    m(0x1890, "SteelSeries Aerox 3 Wireless Gen 2", FFC0_IF3, Family::AeroxRadio),
    m(0x1836, "SteelSeries Aerox 3 Wired", FFC0_IF3, Family::Aerox3),
    m(0x1852, "SteelSeries Aerox 5 Wireless", FFC0_IF3, Family::AeroxRadio),
    m(0x1854, "SteelSeries Aerox 5 Wireless Wired", FFC0_IF3, Family::AeroxCable),
    m(0x185C, "SteelSeries Aerox 5 Destiny 2 Edition Wireless", FFC0_IF3, Family::AeroxRadio),
    m(0x185E, "SteelSeries Aerox 5 Destiny 2 Edition Wireless Wired", FFC0_IF3, Family::AeroxCable),
    m(0x1860, "SteelSeries Aerox 5 Diablo IV Edition Wireless", FFC0_IF3, Family::AeroxRadio),
    m(0x1862, "SteelSeries Aerox 5 Diablo IV Edition Wireless Wired", FFC0_IF3, Family::AeroxCable),
    m(0x1850, "SteelSeries Aerox 5 Wired", FFC0_IF3, Family::Aerox5),
    m(0x1858, "SteelSeries Aerox 9 Wireless", FFC0_IF3, Family::AeroxRadio),
    m(0x185A, "SteelSeries Aerox 9 Wireless Wired", FFC0_IF3, Family::AeroxCable),
    m(0x1702, "SteelSeries Rival 100", IF0, Family::Rival100),
    m(0x170C, "SteelSeries Rival 100 DotA 2 Edition", IF0, Family::Rival100),
    m(0x1814, "SteelSeries Rival 105", IF0, Family::Rival100),
    m(0x1816, "SteelSeries Rival 106", IF0, Family::Rival100),
    m(0x1729, "SteelSeries Rival 110", IF0, Family::Rival100),
    m(0x1710, "SteelSeries Rival 300", IF0, Family::Rival300),
    m(0x1714, "Acer Predator Gaming Mouse (Rival 300)", IF0, Family::Rival300),
    m(0x1394, "SteelSeries Rival 300 CS:GO Fade Edition", IF0, Family::Rival300),
    m(0x1716, "SteelSeries Rival 300 CS:GO Fade Edition (stm32)", IF0, Family::Rival300),
    m(0x171A, "SteelSeries Rival 300 CS:GO Hyperbeast Edition", IF0, Family::Rival300),
    m(0x1392, "SteelSeries Rival 300 Dota 2 Edition", IF0, Family::Rival300),
    m(0x1718, "SteelSeries Rival 300 HP Omen Edition", IF0, Family::Rival300),
    m(0x1720, "SteelSeries Rival 310", IF0, Family::Sensei),
    m(0x171E, "SteelSeries Rival 310 CS:GO Howl Edition", IF0, Family::Sensei),
    m(0x1736, "SteelSeries Rival 310 PUBG Edition", IF0, Family::Sensei),
    m(0x1724, "SteelSeries Rival 600", IF0, Family::Rival600),
    m(0x172E, "SteelSeries Rival 600 Dota 2 Edition", IF0, Family::Rival600),
    m(0x172B, "SteelSeries Rival 650", IF0, Family::Rival650),
    m(0x1726, "SteelSeries Rival 650 Wireless", IF0, Family::Rival650),
    m(0x1700, "SteelSeries Rival 700", IF0, Family::Rival700),
    m(0x1730, "SteelSeries Rival 710", IF0, Family::Rival700),
    m(0x1824, "SteelSeries Rival 3 (Old Firmware)", IF3, Family::Rival3),
    m(0x184C, "SteelSeries Rival 3", IF3, Family::Rival3),
    m(0x1830, "SteelSeries Rival 3 Wireless", FFC0_IF3, Family::Rival3Wireless),
    m(0x183C, "SteelSeries Rival 5", &[F::ipu(0, 0xFFC0, 1)], Family::Rival5),
    m(0x1832, "SteelSeries Sensei TEN", IF0, Family::Sensei),
    m(0x1834, "SteelSeries Sensei TEN CS:GO Neon Rider Edition", IF0, Family::Sensei),
    m(0x1722, "SteelSeries Sensei 310", IF0, Family::Sensei),
    m(0x1229, "SteelSeries Siberia 350", IF3, Family::Siberia350),
    m(0x12EC, "SteelSeries Arctis Nova 3", &[F::ipu(4, 0xFFC0, 1)], Family::ArctisNova3),
    m(0x1250, "SteelSeries Arctis 5", &[F::i(5)], Family::Arctis5),
    m(0x12AA, "SteelSeries Arctis 5", &[F::i(5)], Family::Arctis5),
    m(0x150A, "SteelSeries QCK Prism Cloth Medium", IF0, Family::Qck),
    m(0x150D, "SteelSeries QCK Prism Cloth XL", IF0, Family::Qck),
    m(0x151E, "SteelSeries QCK Prism Cloth XL Destiny Ed.", IF0, Family::Qck),
    m(0x1520, "SteelSeries QCK Prism Cloth XL Destiny 2 Lightfall Ed.", IF0, Family::Qck),
    m(0x1514, "SteelSeries QCK Prism Cloth XL CS:GO Neon Rider Ed.", IF0, Family::Qck),
    m(0x151C, "SteelSeries QCK Prism Cloth XL CS:GO Neo Noir Ed.", IF0, Family::Qck),
    m(0x1516, "SteelSeries QCK Prism Cloth 3XL", IF0, Family::Qck),
    m(0x1518, "SteelSeries QCK Prism Cloth 4XL", IF0, Family::Qck),
    m(0x151A, "SteelSeries QCK Prism Cloth 5XL", IF0, Family::Qck),
    m(0x161A, "SteelSeries Apex 3", IF3, Family::Apex3),
    m(0x1622, "SteelSeries Apex 3 TKL", &[F::ipu(1, 0xFFC0, 1)], Family::Apex3Tkl),
    m(0x161C, "SteelSeries Apex 5", IF1, Family::ApexGen1),
    m(0x1612, "SteelSeries Apex 7", IF1, Family::ApexGen1),
    m(0x1618, "SteelSeries Apex 7 TKL", IF1, Family::ApexGen1),
    m(0x1634, "SteelSeries Apex 9 TKL", IF1, Family::Apex9),
    m(0x1620, "SteelSeries Apex 9 Mini", IF1, Family::Apex9),
    m(0x1610, "SteelSeries Apex Pro", IF1, Family::ApexGen1),
    m(0x1614, "SteelSeries Apex Pro TKL", IF1, Family::ApexProTkl),
    m(0x1628, "SteelSeries Apex Pro TKL 2023 Wired", IF1, Family::ApexGen2),
    m(0x1630, "SteelSeries Apex Pro TKL 2023 Wireless", FFC0_IF3, Family::ApexRadio),
    m(0x1632, "SteelSeries Apex Pro TKL 2023 Wireless", FFC0_IF3, Family::ApexRadio),
    m(0x1642, "SteelSeries Apex Pro TKL Gen 3 Wired", IF1, Family::ApexGen3),
    m(0x1644, "SteelSeries Apex Pro TKL Gen 3 Wireless", FFC0_IF3, Family::ApexRadio),
    m(0x1646, "SteelSeries Apex Pro TKL Gen 3 Wireless", FFC0_IF3, Family::ApexRadio),
    m(0x0616, "SteelSeries Apex M750", &[F::i(2)], Family::ApexM750),
    m(0x1202, "SteelSeries Apex (OG)/Apex Fnatic", IF0, Family::OldApex),
    m(0x1206, "SteelSeries Apex 350", IF0, Family::OldApex),
    m(0x1640, "SteelSeries Apex Pro 3", IF1, Family::ApexGen1),
];

/// Apex keyboards: USB HID usage of each key.
#[rustfmt::skip]
const APEX_KEYS: [u8; 112] = [
    0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F, 0x10, 0x11, 0x12, 0x13,
    0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23,
    0x24, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x2B, 0x2C, 0x2D, 0x2E, 0x2F, 0x30, 0x32, 0x33, 0x34,
    0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42, 0x43, 0x44,
    0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x4B, 0x4C, 0x4D, 0x4E, 0x4F, 0x50, 0x51, 0x52, 0x64, 0xE0,
    0xE1, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xF0, 0x31, 0x87, 0x88, 0x89, 0x8A, 0x8B, 0x53, 0x54,
    0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x5B, 0x5C, 0x5D, 0x5E, 0x5F, 0x60, 0x61, 0x62, 0x63, 0xFB,
];

/// Apex M750: matrix position without a key.
const NA: u8 = 0xFF;
const M750_LEDS: usize = 106;
/// Apex M750: LED at each position of the 22 x 6 matrix, from the bottom row.
#[rustfmt::skip]
const M750_MATRIX: [u8; 132] = [
    79, 82, 81, NA, 40, NA, NA, NA, NA, 85, 86, 87, 83, NA, NA, 75, 76, 74, NA, 104, NA, 105,
    80, 25, 23, 2, 21, 1, 13, 12, 49, 50, 51, NA, 84, NA, NA, NA, 77, NA, 95, 96, 97, 94,
    52, 0, 18, 3, 5, 6, 7, 9, 10, 11, 46, 47, NA, 36, NA, NA, NA, NA, 98, 99, 100, NA,
    39, 16, 22, 4, 17, 19, 24, 20, 8, 14, 15, 43, 44, NA, 88, 71, 72, 73, 101, 102, 103, 93,
    48, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 41, 42, NA, 38, 68, 69, 70, 89, 90, 91, 92,
    37, 53, 54, 55, 56, NA, 57, 58, 59, 60, NA, 61, 62, 63, 64, 65, 66, 67, NA, NA, NA, NA,
];

const BREATHING: u16 = 1;
const RAINBOW: u16 = 2;
const RAINBOW_BREATHING: u16 = 3;

fn find_model(dev: &HidDeviceInfo) -> Option<&'static Model> {
    MODELS.iter().find(|m| {
        dev.vendor_id == VID && m.pid == dev.product_id && m.filters.iter().any(|f| f.matches(dev))
    })
}

pub struct SteelSeriesDriver;

impl HidDriverPlugin for SteelSeriesDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "steelseries",
            vendor: "SteelSeries",
            protocol: "SteelSeries HID RGB (one packet format for each model family)",
            devices: MODELS
                .iter()
                .map(|m| SupportedDevice {
                    vendor: "SteelSeries",
                    model: m.name,
                    vendor_id: VID,
                    product_id: m.pid,
                })
                .collect(),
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
            ControllerError::Protocol(
                "this interface is not a SteelSeries lighting interface".into(),
            )
        })?;
        let mut handle = transport.open_path(&dev.path)?;
        let firmware = identify(handle.as_mut(), model.family)?;
        let info = device_info(
            "steelseries",
            "SteelSeries",
            model.name,
            "SteelSeries HID RGB device",
            DeviceType::Peripheral,
            dev,
        );
        let protocol = SteelSeriesProtocol {
            handle,
            family: resolve_apex(model.family, firmware),
            short_apex: model.family == Family::Apex9,
            direct: false,
            initialized: false,
        };
        Ok(Box::new(PeripheralController::new(
            info,
            zones(model.family),
            modes(model.family),
            Box::new(protocol),
        )))
    }
}

type Version = (u16, u16, u16);

/// Send the query of the family and check the reply. Apex keyboards return a
/// firmware version.
fn identify(handle: &mut dyn HidDeviceHandle, family: Family) -> Result<Option<Version>> {
    let mut query = [0u8; 65];
    let mut version = None;
    let valid = match family {
        Family::Aerox3 | Family::Aerox5 | Family::AeroxCable => {
            query[1] = 0x90;
            let len = if family == Family::AeroxCable { 64 } else { 65 };
            drain_input(handle);
            handle.send_feature_report(&query[..len])?;
            read_reply(handle, |r| r[0] == 0x90)?
        }
        Family::Rival3 | Family::Rival300 | Family::Rival700 => {
            query[1] = 0x10;
            drain_input(handle);
            handle.write(&query[..3])?;
            // The reply has only the two version bytes.
            read_reply(handle, |r| r.len() >= 2)?
        }
        Family::Apex3Tkl => {
            query[1] = 0xA3;
            drain_input(handle);
            handle.write(&query)?;
            read_reply(handle, |r| r.len() > 1 && r[0] == 0xA3)?
        }
        Family::ApexGen1
        | Family::ApexGen2
        | Family::ApexGen3
        | Family::ApexProTkl
        | Family::Apex9 => {
            query[1] = 0x90;
            drain_input(handle);
            handle.write(&query)?;
            read_reply(handle, |r| {
                version = parse_version(r);
                version.is_some()
            })?
        }
        // These families have no known query.
        _ => true,
    };
    if valid {
        Ok(version)
    } else {
        Err(ControllerError::Protocol(
            "the device gives no valid reply to the SteelSeries query".into(),
        ))
    }
}

/// Read input reports until one is valid.
fn read_reply(
    handle: &mut dyn HidDeviceHandle,
    mut valid: impl FnMut(&[u8]) -> bool,
) -> Result<bool> {
    for _ in 0..4 {
        let mut reply = [0u8; 65];
        let n = handle.read_timeout(&mut reply, REPLY_TIMEOUT_MS)?;
        if n == 0 {
            return Ok(false);
        }
        if valid(&reply[..n]) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Find a version such as "1.19.7" in the reply of an Apex keyboard.
fn parse_version(reply: &[u8]) -> Option<Version> {
    let text: String = reply
        .iter()
        .filter(|b| b.is_ascii_digit() || **b == b'.')
        .map(|&b| char::from(b))
        .collect();
    let mut parts = text.split('.').map(|p| p.parse::<u16>().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

/// Select the packet generation of an Apex keyboard.
fn resolve_apex(family: Family, version: Option<Version>) -> Family {
    let new = version.is_some_and(|v| v >= (1, 19, 7));
    match family {
        Family::ApexProTkl | Family::Apex9 if new => Family::ApexGen3,
        Family::ApexProTkl => Family::ApexGen1,
        Family::Apex9 => Family::ApexGen2,
        other => other,
    }
}

fn zones(family: Family) -> Vec<Zone> {
    let single = |names: &[&str]| -> Vec<Zone> {
        names
            .iter()
            .map(|n| fixed_zone(n, ZoneType::Single, 1))
            .collect()
    };
    match family {
        Family::Aerox3 | Family::Aerox5 | Family::AeroxRadio | Family::AeroxCable => {
            single(&["Front", "Middle", "Rear"])
        }
        Family::Rival100 => single(&["Logo"]),
        Family::Rival300 | Family::Rival700 | Family::Sensei => single(&["Logo", "Scroll Wheel"]),
        Family::Rival3 => single(&["Front", "Middle", "Rear", "Logo"]),
        Family::Rival3Wireless => single(&["Scroll Wheel"]),
        Family::Rival5 => vec![fixed_zone("Mouse", ZoneType::Linear, 10)],
        Family::Rival600 | Family::Rival650 => {
            let mut zones = single(&["Logo", "Scroll Wheel"]);
            zones.push(fixed_zone("Mouse", ZoneType::Linear, 6));
            zones
        }
        Family::Siberia350 => single(&["Headset"]),
        Family::Arctis5 => single(&["Left", "Right"]),
        Family::ArctisNova3 => single(&["Right", "Left"]),
        Family::Qck => single(&["Bottom", "Top"]),
        Family::Apex3 => vec![fixed_zone("Keyboard", ZoneType::Linear, 10)],
        Family::Apex3Tkl => vec![fixed_zone("Keyboard", ZoneType::Linear, 8)],
        Family::ApexM750 => vec![fixed_zone("Keyboard", ZoneType::Matrix, M750_LEDS)],
        Family::OldApex => single(&["QWERTY", "Numpad", "Function Keys", "MX Keys", "Logo"]),
        Family::ApexGen1
        | Family::ApexGen2
        | Family::ApexGen3
        | Family::ApexProTkl
        | Family::Apex9
        | Family::ApexRadio => {
            vec![fixed_zone("Keyboard", ZoneType::Matrix, APEX_KEYS.len())]
        }
    }
}

fn modes(family: Family) -> Vec<Mode> {
    let mut modes = vec![Mode::direct(0)];
    let breathing = || Mode::hardware_effect("Breathing", BREATHING, true);
    match family {
        Family::Rival100 | Family::Rival300 => modes.push(breathing()),
        Family::Rival3 => modes.extend([
            breathing(),
            Mode::hardware_effect("Spectrum Cycle", RAINBOW, false),
            Mode::hardware_effect("Rainbow Breathing", RAINBOW_BREATHING, false),
        ]),
        Family::Sensei | Family::ArctisNova3 => modes.extend([
            breathing(),
            Mode::hardware_effect("Spectrum Cycle", RAINBOW, false),
        ]),
        Family::AeroxRadio | Family::AeroxCable | Family::Rival5 | Family::Apex3Tkl => {
            modes.push(dimmable_effect("Rainbow Wave", RAINBOW, false));
        }
        _ => {}
    }
    modes
}

struct SteelSeriesProtocol {
    handle: Box<dyn HidDeviceHandle>,
    family: Family,
    short_apex: bool,
    /// The device shows direct colors at full brightness.
    direct: bool,
    initialized: bool,
}

fn report(head: &[u8], len: usize) -> Vec<u8> {
    let mut report = head.to_vec();
    report.resize(len, 0);
    report
}

impl SteelSeriesProtocol {
    fn output(&mut self, head: &[u8], len: usize) -> Result<()> {
        self.handle.write(&report(head, len)).map(|_| ())
    }

    fn feature(&mut self, head: &[u8], len: usize) -> Result<()> {
        self.handle
            .send_feature_report(&report(head, len))
            .map(|_| ())
    }

    /// Packet for a wireless Aerox. The receiver needs a flag and gives a reply.
    fn aerox(&mut self, command: u8, data: &[u8]) -> Result<()> {
        let radio = self.family == Family::AeroxRadio;
        let mut head = vec![0, if radio { command | 0x40 } else { command }];
        head.extend(data);
        self.output(&head, 64)?;
        if radio {
            let mut reply = [0u8; 64];
            self.handle.read_timeout(&mut reply, REPLY_TIMEOUT_MS)?;
        }
        Ok(())
    }

    /// Packets before the first color or effect packet.
    fn initialize(&mut self) -> Result<()> {
        if self.initialized {
            return Ok(());
        }
        match self.family {
            Family::Aerox3 | Family::Aerox5 => self.feature(&[0, 0x2D], 65)?,
            Family::AeroxRadio | Family::AeroxCable | Family::Rival3Wireless => {
                self.feature(&[0, 0x2D], 64)?;
            }
            Family::ApexGen3 | Family::ApexRadio => self.feature(&[0, 0x4B], 65)?,
            Family::ApexM750 => {
                self.feature(&[0, 0, 0, 0, 0x01, 0, 0x85], 513)?;
                self.feature(&[0, 0, 0, 0, 0x03, 0x01, 0, 0xFF], 513)?;
                self.feature(&[0, 0, 0, 0, 0x01, 0, 0x85, 0xFF], 513)?;
            }
            _ => {}
        }
        self.initialized = true;
        Ok(())
    }

    /// Stop an effect and set full brightness.
    fn start_direct(&mut self) -> Result<()> {
        match self.family {
            Family::Rival100 => self.output(&[0, 0x07, 0, 0x01], 10),
            Family::Rival300 => {
                self.output(&[0, 0x07, 1, 0x01], 10)?;
                self.output(&[0, 0x07, 2, 0x01], 10)
            }
            Family::Rival5 => {
                // Stop the reactive effect. The mouse keeps it after a restart.
                self.feature(&[0, 0x26], 64)?;
                self.feature(&[0, 0x23, 0x64], 64)
            }
            _ => Ok(()),
        }
    }

    /// Full brightness for the families that need it after the colors.
    fn finish_direct(&mut self) -> Result<()> {
        match self.family {
            Family::Aerox3 | Family::Aerox5 => self.output(&[0, 0x23, 0x64], 65),
            Family::AeroxRadio | Family::AeroxCable | Family::Rival3Wireless => {
                self.aerox(0x23, &[10])
            }
            Family::Apex3Tkl => self.output(&[0, 0x23, 0x10], 65),
            _ => Ok(()),
        }
    }

    fn write_colors(&mut self, colors: &[Rgb]) -> Result<()> {
        let rgb: Vec<u8> = colors.iter().flat_map(|c| [c.r, c.g, c.b]).collect();
        match self.family {
            Family::Aerox3 | Family::Aerox5 => {
                for (i, c) in colors.iter().take(3).enumerate() {
                    let mut head = [0u8; 12];
                    head[1] = 0x21;
                    head[2] = 1 << i;
                    head[3 + i * 3..6 + i * 3].copy_from_slice(&[c.r, c.g, c.b]);
                    self.output(&head, 65)?;
                    if self.family == Family::Aerox5 {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
            }
            Family::AeroxRadio | Family::AeroxCable => {
                for (i, c) in colors.iter().enumerate() {
                    self.aerox(0x21, &[1, i as u8, c.r, c.g, c.b])?;
                }
            }
            Family::Rival3Wireless => {
                self.aerox(0x13, &[&[1], &rgb[..]].concat())?;
            }
            Family::Rival100 => self.output(&[&[0, 0x05, 0], &rgb[..]].concat(), 10)?,
            Family::Rival300 => {
                for (i, c) in (1u8..).zip(colors) {
                    self.output(&[0, 0x08, i, c.r, c.g, c.b], 10)?;
                }
            }
            Family::Rival3 => {
                for (i, c) in (1u8..).zip(colors) {
                    self.output(&[0, 0x05, 0, i, c.r, c.g, c.b, 0x64], 8)?;
                }
                self.output(&[0, 0x06, 0, 0x04], 4)?;
            }
            Family::Rival5 => {
                self.feature(&[&[0, 0x21, 0xFF, 0x03], &rgb[..]].concat(), 64)?;
            }
            Family::Rival600 => {
                for (led, c) in [1u8, 0, 2, 4, 6, 3, 5, 7].into_iter().zip(colors) {
                    self.output(&[0, 0x1C, 0x27, 0, 1 << led, c.r, c.g, c.b], 8)?;
                }
            }
            Family::Rival650 => {
                let leds = [0x11, 0x10, 0x12, 0x14, 0x16, 0x13, 0x15, 0x17];
                for (led, &c) in leds.into_iter().zip(colors) {
                    self.write_rival_650(led, c)?;
                }
            }
            Family::Rival700 => {
                for (i, c) in (0u8..).zip(colors) {
                    let head = [0, 0x05, 0, i, c.r, c.g, c.b, 0, 0, 0, 0, 0, i, 0x01];
                    self.feature(&head, 579)?;
                }
            }
            Family::Sensei => {
                for (i, c) in (0u8..).zip(colors) {
                    let mut r = sensei(i, (0, 0), 1);
                    r[0x14] = 0x01;
                    r[0x1D..0x20].copy_from_slice(&[c.r, c.g, c.b]);
                    r[0x20..0x23].copy_from_slice(&[c.r, c.g, c.b]);
                    self.output(&r, 66)?;
                }
            }
            Family::Siberia350 => {
                self.output(&[0x01, 0, 0x95, 2, 0x80, 0xBF], 16)?;
                self.output(&[0x01, 0, 0x80, 2, 0x52, 0x20], 16)?;
                self.output(&[&[0x01, 0, 0x83, 3], &rgb[..]].concat(), 16)?;
                self.output(&[0x01, 0, 0x93, 2, 0x03, 0x80], 16)?;
            }
            Family::Arctis5 => {
                for (i, &c) in (0u8..).zip(colors) {
                    self.write_arctis_5(i, c)?;
                }
            }
            Family::ArctisNova3 => {
                for (i, c) in colors.iter().enumerate() {
                    let mut r = nova_3(i, (0x98, 0x3A), 2);
                    r[0x1D] = 0x01;
                    r[0x2D..0x31].copy_from_slice(&[c.r, c.g, c.b, 0xFF]);
                    self.write_nova_3(i, &r)?;
                }
            }
            Family::Qck => {
                let mut r = [0u8; 0x1D];
                r[0x01] = 0x0E;
                r[0x03] = 0x02;
                r[0x05..0x08].copy_from_slice(&rgb[..3]);
                r[0x08..0x0B].copy_from_slice(&[0xFF, 0x32, 0xC8]);
                r[0x0E] = 0x01;
                r[0x11..0x14].copy_from_slice(&rgb[3..6]);
                r[0x14..0x17].copy_from_slice(&[0xFF, 0x32, 0xC8]);
                r[0x19] = 0x01;
                r[0x1A] = 0x01;
                r[0x1C] = 0x01;
                self.feature(&r, 525)?;
                self.output(&[0, 0x0D], 65)?;
            }
            Family::Apex3 => {
                self.output(&[0, 0x0A, 0, 0x64], 33)?;
                self.output(&[&[0, 0x0B, 0], &rgb[..]].concat(), 33)?;
            }
            Family::Apex3Tkl => {
                self.output(&[&[0, 0x21, 0xFF], &rgb[..]].concat(), 65)?;
            }
            Family::ApexGen1
            | Family::ApexGen2
            | Family::ApexGen3
            | Family::ApexRadio
            | Family::ApexProTkl
            | Family::Apex9 => {
                let command = match self.family {
                    Family::ApexGen1 => 0x3A,
                    Family::ApexRadio => 0x61,
                    _ => 0x40,
                };
                let mut head = vec![0, command, APEX_KEYS.len() as u8];
                for (key, c) in APEX_KEYS.iter().zip(colors) {
                    head.extend([*key, c.r, c.g, c.b]);
                }
                self.feature(&head, if self.short_apex { 513 } else { 643 })?;
            }
            Family::ApexM750 => {
                let mut head = vec![0, 0, 0, 0x01, 0x8E, 0x01, 0x03, 0x06, 0x16];
                for led in M750_MATRIX {
                    head.extend(match colors.get(usize::from(led)) {
                        Some(c) => [c.r, c.g, c.b],
                        None => [0xFF, 0x32, 0x00],
                    });
                }
                self.feature(&head, 513)?;
            }
            Family::OldApex => {
                let mut head = vec![0, 0x07, 0];
                for c in colors {
                    // The last byte is the brightness from 0 to 8.
                    head.extend([c.r, c.g, c.b, 0x08]);
                }
                self.output(&head, 33)?;
            }
        }
        Ok(())
    }

    fn write_rival_650(&mut self, led: u8, c: Rgb) -> Result<()> {
        let mut r = [0u8; 61];
        for (i, value) in [
            (0x00, 0x03),
            (0x04, 0x30),
            (0x06, 0x10),
            (0x07, 0x27),
            (0x16, 0x01),
            (0x1E, 0x04),
            (0x1F, c.r),
            (0x20, c.g),
            (0x21, c.b),
            (0x22, 0xFF),
            (0x27, 0xFF),
            (0x29, 0x54),
            (0x2C, 0xFF),
            (0x2D, 0x54),
            (0x2E, c.r),
            (0x2F, c.g),
            (0x30, c.b),
            (0x31, 0x56),
        ] {
            r[i + 1] = value;
        }
        self.output(&r, 61)?;
        self.output(&[0, 0x03, 0, 0x30, 0, 0x2C], 61)?;
        self.output(&[0, 0x05, 0, led, 0xFF, 0, 0, 0, 0, 0x5C], 61)?;
        self.output(&[0, 0x1C, 0, 0x55, 0, 0x46], 61)
    }

    fn write_arctis_5(&mut self, zone: u8, c: Rgb) -> Result<()> {
        self.output(&[0x06, 0x81, 0x43, 0x01, 0x22], 37)?;
        self.output(&[0x06, 0x81, 0x43, 0x01, 0x23], 37)?;
        let color = [
            0x06, 0x8A, 0x42, 0, 0x20, 0x41, 0, c.r, c.g, c.b, 0xFF, 0x32, 0xC8, 0xC8,
        ];
        self.output(&color, 37)?;
        self.output(&[0x06, 0x8A, 0x42, 0, 0x20, 0x41, 0x08, zone, 0x01], 37)?;
        self.output(&[0x06, 0x8A, 0x42, 0, 0x20, 0x60, zone], 37)?;
        self.output(&[0x06, 0x8A, 0x42, 0, 0x20, 0x05], 37)
    }

    /// Send the effect packet of one side, then select and apply it.
    fn write_nova_3(&mut self, led: usize, effect: &[u8]) -> Result<()> {
        self.output(effect, 521)?;
        let (select, apply) = if led == 0 { (0x02, 0x09) } else { (0x01, 0xA3) };
        self.output(&[0x06, 0xA5, select, 0x0A], 64)?;
        self.output(&[0x06, apply], 64)
    }

    fn write_effect(&mut self, effect: u16, c: Rgb, brightness: u8) -> Result<()> {
        match (self.family, effect) {
            (Family::Rival100, _) => {
                self.output(&[0, 0x07, 0, 0x03], 10)?;
                self.output(&[0, 0x05, 0, c.r, c.g, c.b], 10)
            }
            (Family::Rival300, _) => {
                for zone in [1, 2] {
                    self.output(&[0, 0x07, zone, 0x03], 10)?;
                    self.output(&[0, 0x08, zone, c.r, c.g, c.b], 10)?;
                }
                Ok(())
            }
            (Family::Rival3, _) => {
                let value = match effect {
                    BREATHING => {
                        for led in 1..=4 {
                            self.output(&[0, 0x05, 0, led, c.r, c.g, c.b, 0x64], 8)?;
                        }
                        0x02
                    }
                    RAINBOW => 0x00,
                    _ => 0x05,
                };
                self.output(&[0, 0x06, 0, value], 4)
            }
            (Family::Sensei, _) => {
                for zone in [0, 1] {
                    let mut r;
                    if effect == BREATHING {
                        // One cycle takes 5000 ms.
                        r = sensei(zone, (0x88, 0x13), 3);
                        for start in [0x1D, 0x20, 0x28] {
                            r[start..start + 3].copy_from_slice(&[c.r, c.g, c.b]);
                        }
                        r[0x27] = 0x7F;
                        r[0x2B] = 0x7F;
                    } else {
                        // One cycle takes 10000 ms.
                        r = sensei(zone, (0x10, 0x27), 7);
                        r[0x1D..0x3C].copy_from_slice(&SENSEI_RAINBOW);
                    }
                    self.output(&r, 66)?;
                }
                Ok(())
            }
            (Family::ArctisNova3, _) => {
                for led in [0, 1] {
                    let mut r;
                    if effect == BREATHING {
                        r = nova_3(led, (0x0C, 0x0D), 3);
                        r[0x29..0x2C].copy_from_slice(&[c.r, c.g, c.b]);
                        r[0x30..0x35].copy_from_slice(&[0x7F, c.r, c.g, c.b, 0x7F]);
                    } else {
                        r = nova_3(led, (0x1C, 0x34), 7);
                        r[0x26..0x45].copy_from_slice(&NOVA_3_RAINBOW);
                    }
                    self.write_nova_3(led, &r)?;
                }
                Ok(())
            }
            (Family::AeroxRadio | Family::AeroxCable, _) => {
                self.aerox(0x22, &[0xFF])?;
                // The mouse has 10 brightness steps.
                self.aerox(0x23, &[brightness.div_ceil(10)])
            }
            (Family::Rival5, _) => {
                self.feature(&[0, 0x23, brightness], 64)?;
                self.feature(&[0, 0x22, 0xFF, 0x03], 64)
            }
            (Family::Apex3Tkl, _) => {
                self.output(&[0, 0x22, 0xFF], 65)?;
                let step = (u16::from(brightness) * 16).div_ceil(100) as u8;
                self.output(&[0, 0x23, step], 65)
            }
            _ => Err(ControllerError::Protocol(
                "the device has no hardware effects".into(),
            )),
        }
    }
}

/// Colors and times of the Sensei spectrum cycle.
const SENSEI_RAINBOW: [u8; 31] = [
    0xFF, 0, 0, 0xFF, 0, 0, 0x14, 0xFF, 0xFF, 0, 0x2B, 0, 0xFF, 0, 0x2B, 0, 0xFF, 0xFF, 0x28, 0, 0,
    0xFF, 0x2B, 0xFF, 0, 0xFF, 0x2B, 0xFF, 0, 0, 0x14,
];
/// Colors and times of the Arctis Nova 3 spectrum cycle.
const NOVA_3_RAINBOW: [u8; 31] = [
    0xFF, 0, 0, 0xFF, 0, 0, 0, 0xFF, 0xFF, 0, 0x2B, 0, 0xFF, 0, 0x2B, 0, 0xFF, 0xFF, 0x2B, 0, 0,
    0xFF, 0x2B, 0xFF, 0, 0xFF, 0x2B, 0xFF, 0, 0, 0x26,
];

/// Common bytes of a Sensei packet. `cycle` is the time in milliseconds with
/// the low byte first.
fn sensei(zone: u8, cycle: (u8, u8), color_count: u8) -> [u8; 66] {
    let mut r = [0u8; 66];
    r[0x01] = 0x5B;
    r[0x03] = zone;
    r[0x04] = cycle.0;
    r[0x05] = cycle.1;
    r[0x1C] = color_count;
    r
}

/// Common bytes of an Arctis Nova 3 packet.
fn nova_3(led: usize, speed: (u8, u8), color_count: u8) -> [u8; 0x45] {
    let mut r = [0u8; 0x45];
    r[0x00] = 0x06;
    r[0x01] = 0xAA;
    r[0x02] = u8::from(led == 0);
    r[0x0D] = speed.0;
    r[0x0E] = speed.1;
    r[0x15] = 0x55;
    r[0x17] = 0x96;
    r[0x25] = color_count;
    r
}

impl Protocol for SteelSeriesProtocol {
    fn reacquire(&mut self) -> Result<()> {
        self.initialized = false;
        self.direct = false;
        Ok(())
    }

    fn write_frame(&mut self, colors: &[Rgb]) -> Result<()> {
        self.initialize()?;
        if self.direct {
            return self.write_colors(colors);
        }
        self.start_direct()?;
        self.write_colors(colors)?;
        self.finish_direct()?;
        self.direct = true;
        Ok(())
    }

    fn set_effect(&mut self, mode: &Mode, color: Rgb, brightness: u8) -> Result<()> {
        self.initialize()?;
        self.direct = false;
        self.write_effect(mode.value, color, brightness)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::peripheral::test_util::{
        assert_reacquire_sends_the_mode_again, hid_info, padded,
    };
    use crate::transport::{MockHidHandle, MockHidTransport};

    const C: Rgb = Rgb::new(1, 2, 3);
    const D: Rgb = Rgb::new(4, 5, 6);

    fn try_open(pid: u16, reply: Option<&[u8]>) -> (Result<Box<dyn RgbController>>, MockHidHandle) {
        let model = MODELS.iter().find(|m| m.pid == pid).unwrap();
        let f = model.filters[0];
        let dev = hid_info(
            "/dev/hidraw1",
            (VID, pid),
            f.interface.unwrap(),
            f.usage_page.unwrap_or(0xFFC0),
            f.usage.unwrap_or(1),
        );
        let handle = MockHidHandle::new();
        if let Some(reply) = reply {
            handle.push_read_response(reply.to_vec());
        }
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle.clone());
        assert!(SteelSeriesDriver.matches(&dev));
        (SteelSeriesDriver.open(&dev, &tr), handle)
    }

    fn valid_reply(family: Family) -> Option<&'static [u8]> {
        match family {
            Family::Aerox3 | Family::Aerox5 | Family::AeroxCable => Some(b"\x901.2.3"),
            Family::Rival3 | Family::Rival300 | Family::Rival700 => Some(&[0x24, 0x01]),
            Family::Apex3Tkl => Some(&[0xA3, 0x10]),
            Family::ApexGen1 | Family::ApexGen2 | Family::ApexGen3 => Some(b"\x902.1.0\0"),
            Family::ApexProTkl | Family::Apex9 => Some(b"\x901.19.6\0"),
            _ => None,
        }
    }

    /// Open a device. Return the reports after the identification.
    fn open(pid: u16) -> (Box<dyn RgbController>, impl Fn() -> Vec<Vec<u8>>) {
        let family = MODELS.iter().find(|m| m.pid == pid).unwrap().family;
        let (ctrl, handle) = try_open(pid, valid_reply(family));
        let outputs = handle.recorded_writes().len();
        let features = handle.recorded_feature_writes().len();
        let reports = move || {
            let mut all = handle.recorded_feature_writes().split_off(features);
            all.extend(handle.recorded_writes().split_off(outputs));
            all
        };
        (ctrl.unwrap(), reports)
    }

    /// Feature reports, then output reports of one frame.
    fn frame(pid: u16, colors: &[Rgb]) -> Vec<Vec<u8>> {
        let (mut ctrl, reports) = open(pid);
        ctrl.set_all_leds(colors).unwrap();
        reports()
    }

    fn effect(pid: u16, mode: usize) -> Vec<Vec<u8>> {
        let (mut ctrl, reports) = open(pid);
        ctrl.set_mode(mode, Some(C), None).unwrap();
        reports()
    }

    #[test]
    fn all_models_open_and_write_a_frame() {
        let mut pids = std::collections::HashSet::new();
        for m in MODELS {
            assert!(pids.insert(m.pid), "{:04X}", m.pid);
            let (mut ctrl, reports) = open(m.pid);
            ctrl.set_all_leds(&[C]).unwrap();
            assert!(!reports().is_empty(), "{}", m.name);
            for mode in 1..ctrl.modes().len() {
                ctrl.set_mode(mode, Some(C), None).unwrap();
            }
            let other = hid_info("b", (VID, m.pid), 9, 1, 6);
            assert!(!SteelSeriesDriver.matches(&other), "{}", m.name);
        }
        assert_eq!(MODELS.len(), 75);
    }

    #[test]
    fn a_device_without_a_reply_gets_no_color() {
        for m in MODELS.iter().filter(|m| valid_reply(m.family).is_some()) {
            let (ctrl, handle) = try_open(m.pid, None);
            assert!(ctrl.is_err(), "{}", m.name);
            let sent = handle.recorded_writes().len() + handle.recorded_feature_writes().len();
            assert_eq!(sent, 1, "{}", m.name);
        }
        let (ctrl, handle) = try_open(0x1836, Some(&[0x55, 1]));
        assert!(ctrl.is_err());
        assert_eq!(handle.recorded_feature_writes(), [padded(&[0, 0x90], 65)]);
        let (ctrl, handle) = try_open(0x1610, Some(&[0x90, 1]));
        assert!(ctrl.is_err());
        assert_eq!(handle.recorded_writes(), [padded(&[0, 0x90], 65)]);
    }

    #[test]
    fn aerox_wired_packets() {
        for pid in [0x1836, 0x1850] {
            let w = frame(pid, &[C, D, C]);
            assert_eq!(
                w,
                [
                    padded(&[0, 0x2D], 65),
                    padded(&[0, 0x21, 1, 1, 2, 3], 65),
                    padded(&[0, 0x21, 2, 0, 0, 0, 4, 5, 6], 65),
                    padded(&[0, 0x21, 4, 0, 0, 0, 0, 0, 0, 1, 2, 3], 65),
                    padded(&[0, 0x23, 0x64], 65),
                ]
            );
        }
    }

    #[test]
    fn aerox_wireless_packets() {
        for (pid, flag) in [(0x1838, 0x40), (0x183A, 0), (0x1858, 0x40)] {
            let w = frame(pid, &[C, D, C]);
            assert_eq!(
                w,
                [
                    padded(&[0, 0x2D], 64),
                    padded(&[0, 0x21 | flag, 1, 0, 1, 2, 3], 64),
                    padded(&[0, 0x21 | flag, 1, 1, 4, 5, 6], 64),
                    padded(&[0, 0x21 | flag, 1, 2, 1, 2, 3], 64),
                    padded(&[0, 0x23 | flag, 10], 64),
                ]
            );
        }
        let (mut ctrl, reports) = open(0x1838);
        ctrl.set_mode(1, None, Some(45)).unwrap();
        assert_eq!(
            reports()[1..],
            [padded(&[0, 0x62, 0xFF], 64), padded(&[0, 0x63, 5], 64)]
        );
    }

    #[test]
    fn rival_100_and_300_packets() {
        assert_eq!(
            frame(0x1702, &[C]),
            [padded(&[0, 7, 0, 1], 10), padded(&[0, 5, 0, 1, 2, 3], 10)]
        );
        assert_eq!(
            frame(0x1710, &[C, D]),
            [
                padded(&[0, 7, 1, 1], 10),
                padded(&[0, 7, 2, 1], 10),
                padded(&[0, 8, 1, 1, 2, 3], 10),
                padded(&[0, 8, 2, 4, 5, 6], 10)
            ]
        );
        assert_eq!(
            effect(0x1702, 1),
            [padded(&[0, 7, 0, 3], 10), padded(&[0, 5, 0, 1, 2, 3], 10)]
        );
    }

    #[test]
    fn rival_3_packets() {
        let w = frame(0x184C, &[C, D, C, D]);
        assert_eq!(
            w,
            [
                vec![0, 5, 0, 1, 1, 2, 3, 0x64],
                vec![0, 5, 0, 2, 4, 5, 6, 0x64],
                vec![0, 5, 0, 3, 1, 2, 3, 0x64],
                vec![0, 5, 0, 4, 4, 5, 6, 0x64],
                vec![0, 6, 0, 4],
            ]
        );
        assert_eq!(effect(0x184C, 1)[4], [0, 6, 0, 2]);
        assert_eq!(effect(0x184C, 2), [[0, 6, 0, 0]]);
        assert_eq!(effect(0x184C, 3), [[0, 6, 0, 5]]);
        assert_eq!(
            frame(0x1830, &[C]),
            [
                padded(&[0, 0x2D], 64),
                padded(&[0, 0x13, 1, 1, 2, 3], 64),
                padded(&[0, 0x23, 10], 64),
            ]
        );
    }

    #[test]
    fn rival_5_packets() {
        let mut color = vec![0, 0x21, 0xFF, 3];
        color.extend([1, 2, 3].repeat(10));
        assert_eq!(
            frame(0x183C, &[C; 10]),
            [
                padded(&[0, 0x26], 64),
                padded(&[0, 0x23, 0x64], 64),
                padded(&color, 64)
            ]
        );
        assert_eq!(effect(0x183C, 1)[1], padded(&[0, 0x22, 0xFF, 3], 64));
    }

    #[test]
    fn rival_600_650_and_700_packets() {
        let mut colors = [C; 8];
        colors[2] = D;
        let w = frame(0x1724, &colors);
        assert_eq!(w.len(), 8);
        assert_eq!(w[0], [0, 0x1C, 0x27, 0, 0x02, 1, 2, 3]);
        assert_eq!(w[1], [0, 0x1C, 0x27, 0, 0x01, 1, 2, 3]);
        assert_eq!(w[2], [0, 0x1C, 0x27, 0, 0x04, 4, 5, 6]);

        let w = frame(0x172B, &colors);
        assert_eq!(w.len(), 32);
        let mut first = vec![0, 3, 0, 0, 0, 0x30, 0, 0x10, 0x27];
        first.resize(23, 0);
        first.extend([1, 0, 0, 0, 0, 0, 0, 0, 4, 1, 2, 3, 0xFF, 0, 0, 0, 0, 0xFF]);
        first.extend([0, 0x54, 0, 0, 0xFF, 0x54, 1, 2, 3, 0x56]);
        assert_eq!(w[0], padded(&first, 61));
        assert_eq!(w[1], padded(&[0, 3, 0, 0x30, 0, 0x2C], 61));
        assert_eq!(w[2], padded(&[0, 5, 0, 0x11, 0xFF, 0, 0, 0, 0, 0x5C], 61));
        assert_eq!(w[3], padded(&[0, 0x1C, 0, 0x55, 0, 0x46], 61));

        let w = frame(0x1700, &[C, D]);
        assert_eq!(
            w[1],
            padded(&[0, 5, 0, 1, 4, 5, 6, 0, 0, 0, 0, 0, 1, 1], 579)
        );
    }

    #[test]
    fn sensei_packets() {
        let w = frame(0x1832, &[C, D]);
        let mut r = padded(&[0, 0x5B, 0, 1], 66);
        r[20] = 1;
        r[28] = 1;
        r[29..35].copy_from_slice(&[4, 5, 6, 4, 5, 6]);
        assert_eq!(w[1], r);
        let w = effect(0x1832, 1);
        let mut r = padded(&[0, 0x5B, 0, 0, 0x88, 0x13], 66);
        r[28] = 3;
        r[29..35].copy_from_slice(&[1, 2, 3, 1, 2, 3]);
        r[39..44].copy_from_slice(&[0x7F, 1, 2, 3, 0x7F]);
        assert_eq!(w[0], r);
        let w = effect(0x1832, 2);
        // Data byte n of the reference is report byte n + 1.
        for (i, value) in [
            (0x1C, 0xFF),
            (0x1F, 0xFF),
            (0x22, 0x14),
            (0x23, 0xFF),
            (0x24, 0xFF),
            (0x26, 0x2B),
            (0x28, 0xFF),
            (0x2A, 0x2B),
            (0x2C, 0xFF),
            (0x2D, 0xFF),
            (0x2E, 0x28),
            (0x31, 0xFF),
            (0x32, 0x2B),
            (0x33, 0xFF),
            (0x35, 0xFF),
            (0x36, 0x2B),
            (0x37, 0xFF),
            (0x3A, 0x14),
        ] {
            assert_eq!(w[0][i + 1], value, "{i:02X}");
        }
        assert_eq!(w[0].iter().filter(|b| **b != 0).count(), 1 + 2 + 1 + 18);
    }

    #[test]
    fn headset_packets() {
        assert_eq!(
            frame(0x1229, &[C]),
            [
                padded(&[1, 0, 0x95, 2, 0x80, 0xBF], 16),
                padded(&[1, 0, 0x80, 2, 0x52, 0x20], 16),
                padded(&[1, 0, 0x83, 3, 1, 2, 3], 16),
                padded(&[1, 0, 0x93, 2, 3, 0x80], 16),
            ]
        );
        let w = frame(0x1250, &[C, D]);
        assert_eq!(w.len(), 12);
        assert_eq!(w[0], padded(&[6, 0x81, 0x43, 1, 0x22], 37));
        assert_eq!(w[7], padded(&[6, 0x81, 0x43, 1, 0x23], 37));
        assert_eq!(
            w[8],
            padded(
                &[6, 0x8A, 0x42, 0, 0x20, 0x41, 0, 4, 5, 6, 0xFF, 0x32, 0xC8, 0xC8],
                37
            )
        );
        assert_eq!(w[9], padded(&[6, 0x8A, 0x42, 0, 0x20, 0x41, 8, 1, 1], 37));
        assert_eq!(w[10], padded(&[6, 0x8A, 0x42, 0, 0x20, 0x60, 1], 37));
        assert_eq!(w[11], padded(&[6, 0x8A, 0x42, 0, 0x20, 5], 37));
    }

    #[test]
    fn arctis_nova_3_packets() {
        let w = frame(0x12EC, &[C, D]);
        assert_eq!(w.len(), 6);
        let mut r = padded(&[6, 0xAA, 1], 521);
        r[0x0D] = 0x98;
        r[0x0E] = 0x3A;
        r[0x15] = 0x55;
        r[0x17] = 0x96;
        r[0x1D] = 1;
        r[0x25] = 2;
        r[0x2D..0x31].copy_from_slice(&[1, 2, 3, 0xFF]);
        assert_eq!(w[0], r);
        assert_eq!(w[1], padded(&[6, 0xA5, 2, 0x0A], 64));
        assert_eq!(w[2], padded(&[6, 9], 64));
        assert_eq!(w[3][2], 0);
        assert_eq!(w[4], padded(&[6, 0xA5, 1, 0x0A], 64));
        assert_eq!(w[5], padded(&[6, 0xA3], 64));
        let w = effect(0x12EC, 1);
        assert_eq!(w[0][0x25..0x2C], [3, 0, 0, 0, 1, 2, 3]);
        assert_eq!(w[0][0x30..0x35], [0x7F, 1, 2, 3, 0x7F]);
        let w = effect(0x12EC, 2);
        assert_eq!(w[0][0x25..0x2A], [7, 0xFF, 0, 0, 0xFF]);
        assert_eq!(w[0][0x44], 0x26);
    }

    #[test]
    fn qck_packets() {
        let w = frame(0x150A, &[C, D]);
        let head = [
            0, 0x0E, 0, 2, 0, 1, 2, 3, 0xFF, 0x32, 0xC8, 0, 0, 0, 1, 0, 0, 4, 5, 6, 0xFF, 0x32,
            0xC8, 0, 0, 1, 1, 0, 1,
        ];
        assert_eq!(w, [padded(&head, 525), padded(&[0, 0x0D], 65)]);
    }

    #[test]
    fn apex_3_packets() {
        let w = frame(0x161A, &[C; 10]);
        let mut color = vec![0, 0x0B, 0];
        color.extend([1, 2, 3].repeat(10));
        assert_eq!(w, [padded(&[0, 0x0A, 0, 0x64], 33), color]);
        let w = frame(0x1622, &[C; 8]);
        let mut color = vec![0, 0x21, 0xFF];
        color.extend([1, 2, 3].repeat(8));
        assert_eq!(w, [padded(&color, 65), padded(&[0, 0x23, 0x10], 65)]);
    }

    #[test]
    fn apex_generations_use_different_commands() {
        let direct = |command: u8, len: usize| {
            let mut r = vec![0, command, 112];
            for key in APEX_KEYS {
                r.extend([key, 1, 2, 3]);
            }
            padded(&r, len)
        };
        let init = padded(&[0, 0x4B], 65);
        assert_eq!(frame(0x1610, &[C]), [direct(0x3A, 643)]);
        assert_eq!(frame(0x1628, &[C]), [direct(0x40, 643)]);
        assert_eq!(frame(0x1642, &[C]), [init.clone(), direct(0x40, 643)]);
        assert_eq!(frame(0x1644, &[C]), [init.clone(), direct(0x61, 643)]);
        // The firmware version selects the generation.
        for (pid, version, expected) in [
            (0x1614, b"\x901.19.6", vec![direct(0x3A, 643)]),
            (0x1614, b"\x901.19.7", vec![init.clone(), direct(0x40, 643)]),
            (0x1634, b"\x901.19.6", vec![direct(0x40, 513)]),
            (0x1634, b"\x901.20.0", vec![init, direct(0x40, 513)]),
        ] {
            let (ctrl, handle) = try_open(pid, Some(version));
            ctrl.unwrap().set_all_leds(&[C]).unwrap();
            assert_eq!(handle.recorded_feature_writes(), expected);
        }
    }

    #[test]
    fn apex_m750_and_old_apex_packets() {
        let mut colors = vec![C; M750_LEDS];
        colors[79] = D;
        let w = frame(0x0616, &colors);
        assert_eq!(w.len(), 4);
        assert_eq!(w[0], padded(&[0, 0, 0, 0, 1, 0, 0x85], 513));
        assert_eq!(w[1], padded(&[0, 0, 0, 0, 3, 1, 0, 0xFF], 513));
        assert_eq!(w[2], padded(&[0, 0, 0, 0, 1, 0, 0x85, 0xFF], 513));
        assert_eq!(w[3].len(), 513);
        assert_eq!(
            w[3][..21],
            [0, 0, 0, 1, 0x8E, 1, 3, 6, 0x16, 4, 5, 6, 1, 2, 3, 1, 2, 3, 0xFF, 0x32, 0]
        );
        let mut leds: Vec<u8> = M750_MATRIX.iter().copied().filter(|l| *l != NA).collect();
        leds.sort_unstable();
        // LEDs 45 and 78 have no key in this matrix.
        let expected: Vec<u8> = (0..M750_LEDS as u8)
            .filter(|l| ![45, 78].contains(l))
            .collect();
        assert_eq!(leds, expected);

        let mut color = vec![0, 7, 0];
        color.extend([1, 2, 3, 8].repeat(5));
        assert_eq!(frame(0x1202, &[C]), [padded(&color, 33)]);
    }

    #[test]
    fn reacquire_sends_the_start_packets_again() {
        for family in [Family::Rival100, Family::Aerox3, Family::ApexGen3] {
            let pid = MODELS.iter().find(|m| m.family == family).unwrap().pid;
            let (mut ctrl, reports) = open(pid);
            assert_reacquire_sends_the_mode_again(ctrl.as_mut(), &reports);
        }
    }
}
