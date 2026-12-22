//! MSI Mystic Light USB mainboard driver (185-byte HID feature report).
//!
//! Reference: OpenRGB `Controllers/MSIMotherboardController/MSIMotherboard185Controller/`
//! and `MSIMotherboardControllerDetect.cpp`
//! (https://gitlab.com/CalcProgrammer1/OpenRGB).
//!
//! Some MSI mainboards lost their RGB function after a program sent a packet that
//! their firmware does not support. For this reason:
//!
//! - The driver reads feature report 0x52 first. It refuses a mainboard when the
//!   length is not 185 or 186 bytes. Other lengths are other protocols.
//! - The driver claims only the mainboards in `BOARDS`. This table lists the
//!   mainboards that the reference supports with the 185-byte report.
//! - Each write starts from the report that the mainboard has now. The driver
//!   changes only the bytes of the applicable zones.
//! - The last byte (save to flash) is always 0.

use crate::color::Rgb;
use crate::controller::{DeviceInfo, DeviceType, Mode, Result, RgbController, Zone};
use crate::drivers::hid_common::{
    check_zone, device_info, dimmable_effect, drain_input, mode_at, not_identified, resize, usb,
    zone, DEFAULT_EFFECT_COLOR,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const MSI_VID_1: u16 = 0x1462;
pub const MSI_VID_2: u16 = 0x0DB0;
/// Many new mainboards use this product ID. The serial number starts with the
/// mainboard number.
const COMMON_PID: u16 = 0x0076;
const REPORT_ID: u8 = 0x52;
const REPORT_LEN: usize = 185;
const SAVE_BYTE: usize = 184;
/// JRGB2 and onboard LED 6 have other positions from this mainboard number.
const FIRST_NEW_LAYOUT: u16 = 0x7D03;

const EFFECT_STATIC: u8 = 1;
const EFFECT_BREATHING: u8 = 2;
const EFFECT_FLASHING: u8 = 3;
/// The highest effect that each onboard LED can show on its own.
const EFFECT_LIGHTNING: u8 = 5;
const EFFECT_RAINBOW: u8 = 26;
const SPEED_MEDIUM: u8 = 1;

const COLOR_CUSTOM: u8 = 0x80;
const COLOR_SYNC_ONBOARD: u8 = 0x01;
const COLOR_SYNC_PIPES: u8 = 0x30;
const SPEED_SYNC_JRGB: u8 = 0x80;

// Position of each zone in the report. The rainbow zones have one more byte for
// the LED count.
const ONBOARD: usize = 74;
const ONBOARD_6: usize = 134;
const FAN_RING: usize = 64;
const JRGB_2: usize = 174;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HwZone {
    Jrgb1,
    Jrgb2,
    Jrainbow1,
    Jrainbow2,
    Jrainbow3,
    Jcorsair,
    Jpipe1,
    Jpipe2,
    Onboard,
}
use HwZone::*;

impl HwZone {
    fn name(self) -> &'static str {
        match self {
            Jrgb1 => "JRGB1",
            Jrgb2 => "JRGB2",
            Jrainbow1 => "JRAINBOW1",
            Jrainbow2 => "JRAINBOW2",
            Jrainbow3 => "JRAINBOW3",
            Jcorsair => "JCORSAIR",
            Jpipe1 => "JPIPE1",
            Jpipe2 => "JPIPE2",
            Onboard => "Onboard LEDs",
        }
    }

    fn offset(self, new_layout: bool) -> usize {
        match self {
            Jrgb1 => 1,
            Jrgb2 if new_layout => ONBOARD_6,
            Jrgb2 => JRGB_2,
            Jpipe1 => 11,
            Jpipe2 => 21,
            Jrainbow1 => 31,
            Jrainbow2 => 42,
            Jrainbow3 | Jcorsair => 53,
            Onboard => ONBOARD,
        }
    }

    /// Position of the LED count, for the addressable headers.
    fn count_offset(self) -> Option<usize> {
        match self {
            Jrainbow1 => Some(41),
            Jrainbow2 => Some(52),
            Jrainbow3 => Some(63),
            _ => None,
        }
    }

    /// Headers that also control the onboard LEDs when a mainboard has no onboard zone.
    fn copies_to_onboard(self) -> bool {
        matches!(self, Jrgb1 | Jrgb2 | Jpipe1 | Jpipe2)
    }
}

const SET_0: &[HwZone] = &[Jrgb1, Jrgb2, Jrainbow1, Jrainbow2, Onboard];
const SET_1: &[HwZone] = &[Jrgb1, Jrainbow1, Jrainbow2, Jcorsair];
const SET_2: &[HwZone] = &[Jrgb1, Jrainbow1, Jrainbow2, Onboard];
const SET_3: &[HwZone] = &[Jrgb1, Jrainbow1, Jrainbow2, Jcorsair, Jpipe1, Onboard];
const SET_5: &[HwZone] = &[Jrgb1, Jrainbow1];
const SET_6: &[HwZone] = &[Jrainbow1];
const SET_7: &[HwZone] = &[Jrgb1, Jrgb2, Jrainbow1, Jrainbow2, Jpipe1, Onboard];
const SET_8: &[HwZone] = &[Jrgb1, Jrainbow1, Jrainbow2, Jcorsair, Jpipe1, Jpipe2];
const SET_9: &[HwZone] = &[Jrgb1, Jrainbow1, Jrainbow2, Jcorsair, Jpipe1];
const SET_10: &[HwZone] = &[Jrgb1, Jrainbow1, Jrainbow2, Jrainbow3];
const SET_11: &[HwZone] = &[Jrgb1, Jrainbow1, Jrainbow2];
const SET_12: &[HwZone] = &[Jrgb1, Jrainbow1, Jrainbow2, Jrainbow3, Jpipe1, Onboard];
const SET_13: &[HwZone] = &[Jrgb1, Jrgb2, Jrainbow1, Jrainbow2];
const SET_14: &[HwZone] = &[Jrainbow1, Jrainbow2];
const SET_15: &[HwZone] = &[
    Jrgb1, Jrainbow1, Jrainbow2, Jrainbow3, Jpipe1, Jpipe2, Onboard,
];
const SET_16: &[HwZone] = &[Jrgb1, Jrainbow1, Jrainbow2, Jrainbow3, Jpipe1, Jpipe2];
const SET_17: &[HwZone] = &[Jrgb1, Jrgb2, Jrainbow1, Jrainbow2, Jpipe1];
const SET_18: &[HwZone] = &[Jrgb1, Jrainbow1, Jrainbow2, Jrainbow3, Jpipe1];
const SET_19: &[HwZone] = &[Jrainbow1, Jrainbow2, Jrainbow3];
const SET_20: &[HwZone] = &[Jrgb1];
const SET_21: &[HwZone] = &[
    Jrgb1, Jrgb2, Jrainbow1, Jrainbow2, Jcorsair, Jpipe1, Jpipe2, Onboard,
];

struct Board {
    /// Mainboard number, for example 0x7D25 for MS-7D25.
    id: u16,
    model: &'static str,
    /// Number of onboard LEDs that follow the onboard zone.
    onboard_leds: usize,
    zones: &'static [HwZone],
    /// The addressable headers can have more than 30 LEDs.
    long_strips: bool,
    /// The mainboard has its own USB product ID.
    own_product_id: bool,
    min_firmware: u8,
}

const fn board(
    id: u16,
    model: &'static str,
    onboard_leds: usize,
    zones: &'static [HwZone],
) -> Board {
    Board {
        id,
        model,
        onboard_leds,
        zones,
        long_strips: true,
        own_product_id: true,
        min_firmware: 0,
    }
}

impl Board {
    const fn short_strips(mut self) -> Self {
        self.long_strips = false;
        self
    }

    const fn virtual_only(mut self) -> Self {
        self.own_product_id = false;
        self
    }

    const fn firmware(mut self, version: u8) -> Self {
        self.min_firmware = version;
        self
    }

    fn max_leds(&self, zone: HwZone) -> usize {
        match zone {
            Jrainbow1 | Jrainbow2 | Jrainbow3 if !self.long_strips => 30,
            Jrainbow1 => 200,
            Jrainbow2 | Jrainbow3 => 240,
            _ => 1,
        }
    }
}

/// Mainboards that the reference supports with the 185-byte report.
const BOARDS: &[Board] = &[
    board(0x7B93, "Mystic Light MS-7B93", 6, SET_3).short_strips(),
    board(0x7C34, "Mystic Light MS-7C34", 0, SET_8).short_strips(),
    board(0x7C35, "Mystic Light MS-7C35", 0, SET_9).short_strips(),
    board(0x7C36, "Mystic Light MS-7C36", 6, SET_3).short_strips(),
    board(0x7C37, "Mystic Light MS-7C37", 6, SET_0).short_strips(),
    board(0x7C56, "Mystic Light MS-7C56", 6, SET_2).firmware(6),
    board(0x7C59, "Mystic Light MS-7C59", 0, SET_9).short_strips(),
    board(0x7C60, "Mystic Light MS-7C60", 6, SET_1),
    board(0x7C67, "Mystic Light MS-7C67", 6, SET_5),
    board(0x7C71, "Mystic Light MS-7C71", 6, SET_3),
    board(0x7C73, "Mystic Light MS-7C73", 6, SET_3),
    board(0x7C75, "Mystic Light MS-7C75", 6, SET_2),
    board(0x7C76, "Mystic Light MS-7C76", 6, SET_0).short_strips(),
    board(0x7C77, "Mystic Light MS-7C77", 0, SET_14),
    board(0x7C79, "Mystic Light MS-7C79", 6, SET_0),
    board(0x7C80, "Mystic Light MS-7C80", 6, SET_0),
    board(0x7C02, "Mystic Light MS-7C02", 6, SET_0),
    board(0x7C81, "Mystic Light MS-7C81", 6, SET_0),
    board(0x7C82, "Mystic Light MS-7C82", 6, SET_5),
    board(0x7C83, "Mystic Light MS-7C83", 6, SET_5).short_strips(),
    board(0x7C84, "Mystic Light MS-7C84", 6, SET_0).short_strips(),
    board(0x7C86, "Mystic Light MS-7C86", 6, SET_5).short_strips(),
    board(0x7C87, "Mystic Light MS-7C87", 6, SET_13),
    board(0x7C90, "Mystic Light MS-7C90", 6, SET_3),
    board(0x7C91, "Mystic Light MS-7C91", 6, SET_0),
    board(0x7C92, "Mystic Light MS-7C92", 6, SET_6),
    board(0x7C94, "Mystic Light MS-7C94", 6, SET_11),
    board(0x7C95, "Mystic Light MS-7C95", 6, SET_0),
    board(0x7C98, "Mystic Light MS-7C98", 6, SET_5),
    board(0x7D03, "Mystic Light MS-7D03", 0, SET_8),
    board(0x7D06, "Mystic Light MS-7D06", 4, SET_3),
    board(0x7D07, "Mystic Light MS-7D07", 4, SET_7),
    board(0x7D08, "Mystic Light MS-7D08", 6, SET_0),
    board(0x7D09, "Mystic Light MS-7D09", 6, SET_11),
    board(0x7D13, "Mystic Light MS-7D13", 6, SET_1),
    board(0x7D14, "Mystic Light MS-7D14", 6, SET_5),
    board(0x7D15, "Mystic Light MS-7D15", 6, SET_0),
    board(0x7D17, "Mystic Light MS-7D17", 6, SET_11),
    board(0x7D18, "Mystic Light MS-7D18", 6, SET_5),
    board(0x7D19, "Mystic Light MS-7D19", 6, SET_5),
    board(0x7D20, "Mystic Light MS-7D20", 6, SET_5),
    board(0x7D25, "Mystic Light MS-7D25", 6, SET_11),
    board(0x7D27, "Mystic Light MS-7D27", 6, SET_1),
    board(0x7D28, "Mystic Light MS-7D28", 6, SET_1),
    board(0x7D29, "Mystic Light MS-7D29", 6, SET_6),
    board(0x7D30, "Mystic Light MS-7D30", 6, SET_3),
    board(0x7D31, "Mystic Light MS-7D31", 4, SET_12),
    board(0x7D32, "Mystic Light MS-7D32", 1, SET_10),
    board(0x7D33, "Mystic Light MS-7D33", 6, SET_5),
    board(0x7D36, "Mystic Light MS-7D36", 6, SET_5),
    board(0x7D37, "Mystic Light MS-7D37", 6, SET_11),
    board(0x7D38, "Mystic Light MS-7D38", 0, SET_1),
    board(0x7D40, "Mystic Light MS-7D40", 0, SET_5),
    board(0x7D41, "Mystic Light MS-7D41", 6, SET_13),
    board(0x7D42, "Mystic Light MS-7D42", 6, SET_11),
    board(0x7D43, "Mystic Light MS-7D43", 0, SET_11),
    board(0x7D46, "Mystic Light MS-7D46", 0, SET_11),
    board(0x7D50, "Mystic Light MS-7D50", 6, SET_3),
    board(0x7D51, "Mystic Light MS-7D51", 6, SET_1),
    board(0x7D52, "Mystic Light MS-7D52", 6, SET_3),
    board(0x7D53, "Mystic Light MS-7D53", 6, SET_0),
    board(0x7D54, "Mystic Light MS-7D54", 6, SET_0),
    board(0x7D59, "Mystic Light MS-7D59", 0, SET_11),
    board(0x7D67, "Mystic Light MS-7D67", 0, SET_11),
    board(0x7D69, "Mystic Light MS-7D69", 9, SET_15),
    board(0x7D70, "Mystic Light MS-7D70", 0, SET_9),
    board(0x7D73, "Mystic Light MS-7D73", 1, SET_6),
    board(0x7D74, "Mystic Light MS-7D74", 0, SET_18),
    board(0x7D75, "Mystic Light MS-7D75", 0, SET_13),
    board(0x7D76, "Mystic Light MS-7D76", 0, SET_13),
    board(0x7D77, "Mystic Light MS-7D77", 0, SET_13),
    board(0x7D78, "Mystic Light MS-7D78", 0, SET_13),
    board(0x7D86, "Mystic Light MS-7D86", 0, SET_16),
    board(0x7D88, "Mystic Light MS-7D88", 0, SET_20),
    board(0x7D89, "Mystic Light MS-7D89", 0, SET_18),
    board(0x7D90, "Mystic Light MS-7D90", 0, SET_11),
    board(0x7D91, "Mystic Light MS-7D91", 1, SET_10),
    board(0x7D93, "Mystic Light MS-7D93", 6, SET_2),
    board(0x7D96, "Mystic Light MS-7D96", 0, SET_13),
    board(0x7D97, "Mystic Light MS-7D97", 6, SET_11),
    board(0x7D98, "Mystic Light MS-7D98", 0, SET_11),
    board(0x7D99, "Mystic Light MS-7D99", 6, SET_11),
    board(0x7E01, "Mystic Light MS-7E01", 0, SET_11),
    board(0x7E03, "Mystic Light MS-7E03", 6, SET_6),
    board(0x7E06, "Mystic Light MS-7E06", 0, SET_11),
    board(0x7E07, "Mystic Light MS-7E07", 0, SET_10),
    board(0x7E09, "Mystic Light MS-7E09", 0, SET_19),
    board(0x7E10, "Mystic Light MS-7E10", 0, SET_17),
    board(0x7E12, "Mystic Light MS-7E12", 0, SET_13).virtual_only(),
    board(0x7E16, "Mystic Light MS-7E16", 0, SET_13).virtual_only(),
    board(0x7E24, "Mystic Light MS-7E24", 0, SET_13).virtual_only(),
    board(0x7E25, "Mystic Light MS-7E25", 1, SET_10).virtual_only(),
    board(0x7E26, "Mystic Light MS-7E26", 0, SET_13).virtual_only(),
    board(0x7E27, "Mystic Light MS-7E27", 0, SET_13).virtual_only(),
    board(0x7E28, "Mystic Light MS-7E28", 6, SET_21)
        .short_strips()
        .virtual_only(),
    board(0x7E30, "Mystic Light MS-7E30", 0, SET_13),
];

/// Finds the mainboard for a USB device.
fn find_board(dev: &HidDeviceInfo) -> Option<&'static Board> {
    match (dev.vendor_id, dev.product_id) {
        (MSI_VID_1, pid) => BOARDS.iter().find(|b| b.own_product_id && b.id == pid),
        (MSI_VID_2, COMMON_PID) => {
            let id = u16::from_str_radix(dev.serial_number.get(..4)?, 16).ok()?;
            BOARDS.iter().find(|b| b.id == id)
        }
        _ => None,
    }
}

pub struct MsiMysticLightDriver;

impl HidDriverPlugin for MsiMysticLightDriver {
    fn descriptor(&self) -> DriverDescriptor {
        let mut devices: Vec<_> = BOARDS
            .iter()
            .filter(|b| b.own_product_id)
            .map(|b| usb("MSI", b.model, MSI_VID_1, b.id))
            .collect();
        devices.push(usb(
            "MSI",
            "Mystic Light (common USB ID)",
            MSI_VID_2,
            COMMON_PID,
        ));
        DriverDescriptor {
            id: "msi-mystic-light",
            vendor: "MSI",
            protocol: "Mystic Light 185-byte HID feature reports (0x52)",
            devices,
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        let known = match dev.vendor_id {
            MSI_VID_1 => find_board(dev).is_some(),
            _ => (dev.vendor_id, dev.product_id) == (MSI_VID_2, COMMON_PID),
        };
        let usage = (dev.usage_page, dev.usage);
        known
            && (dev.usage_page == 0
                || usage == (0x0001, 0x00)
                || (dev.product_id == COMMON_PID && usage == (0xFF00, 0x01)))
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(MsiMysticLightController::new(dev, handle)?))
    }
}

type Report = [u8; REPORT_LEN];

/// Reads the current lighting report. Fails when the length or the ID does not
/// identify the 185-byte protocol.
fn read_report(handle: &mut dyn HidDeviceHandle) -> Result<Report> {
    let mut buf = [0u8; 200];
    buf[0] = REPORT_ID;
    let len = handle.get_feature_report(&mut buf)?;
    if !matches!(len, REPORT_LEN | 186) || buf[0] != REPORT_ID {
        return Err(not_identified(
            "MSI Mystic Light",
            &format!("feature report 0x52 has {len} bytes and not 185"),
        ));
    }
    let mut report = [0u8; REPORT_LEN];
    report.copy_from_slice(&buf[..REPORT_LEN]);
    Ok(report)
}

fn read_firmware(handle: &mut dyn HidDeviceHandle) -> Result<u8> {
    drain_input(handle);
    let mut request = [0xCCu8; 64];
    request[..2].copy_from_slice(&[0x01, 0xB0]);
    handle.write(&request)?;
    let mut reply = [0u8; 64];
    if handle.read_timeout(&mut reply, 500)? < 3 {
        return Err(not_identified(
            "MSI Mystic Light",
            "no reply to the firmware request",
        ));
    }
    Ok(reply[2])
}

#[derive(Clone, Copy)]
struct Effect {
    value: u8,
    /// `None` lets the mainboard select the colors.
    color: Option<Rgb>,
    /// 0 to 10.
    brightness: u8,
}

impl Effect {
    fn fixed(color: Rgb) -> Self {
        Self {
            value: EFFECT_STATIC,
            color: Some(color),
            brightness: 10,
        }
    }

    /// Writes this effect to the 10 bytes of one zone.
    fn write(self, zone: &mut [u8], padding: u8) {
        zone[0] = self.value;
        zone[4] = (self.brightness << 2) | SPEED_MEDIUM;
        if let Some(c) = self.color {
            zone[1..4].copy_from_slice(&[c.r, c.g, c.b]);
            zone[5..8].copy_from_slice(&[c.r, c.g, c.b]);
            zone[8] |= COLOR_CUSTOM;
        } else {
            zone[8] &= !COLOR_CUSTOM;
        }
        zone[9] = padding;
    }
}

pub struct MsiMysticLightController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    board: &'static Board,
    new_layout: bool,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl MsiMysticLightController {
    /// Reads the current report. Fails when the mainboard is not in the table or
    /// does not use the 185-byte report.
    pub fn new(dev: &HidDeviceInfo, mut handle: Box<dyn HidDeviceHandle>) -> Result<Self> {
        let board = find_board(dev).ok_or_else(|| {
            not_identified("MSI Mystic Light", "the mainboard is not in the list")
        })?;
        let report = read_report(handle.as_mut())?;
        let mut firmware = String::new();
        if board.min_firmware > 0 {
            let version = read_firmware(handle.as_mut())?;
            if version < board.min_firmware {
                return Err(not_identified(
                    board.model,
                    &format!(
                        "firmware {version} is older than the necessary version {}",
                        board.min_firmware
                    ),
                ));
            }
            firmware = version.to_string();
        }
        let zones = board
            .zones
            .iter()
            .map(|hw| {
                let max = board.max_leds(*hw);
                match hw.count_offset() {
                    Some(offset) => {
                        let stored = usize::from(report[offset]).min(max);
                        zone(hw.name(), if stored == 0 { 30 } else { stored }, 0, max)
                    }
                    None => zone(hw.name(), 1, 1, 1),
                }
            })
            .collect();
        Ok(Self {
            handle,
            info: device_info(
                dev,
                "msi-mystic-light",
                "MSI",
                format!("MSI {}", board.model),
                "MSI Mystic Light USB Mainboard RGB Controller",
                DeviceType::Motherboard,
                firmware,
            ),
            board,
            new_layout: board.id >= FIRST_NEW_LAYOUT,
            zones,
            modes: vec![
                Mode::direct(0x100),
                Mode::hardware_effect("Off", 0x00, false),
                dimmable_effect("Static", u16::from(EFFECT_STATIC), true),
                dimmable_effect("Breathing", u16::from(EFFECT_BREATHING), true),
                dimmable_effect("Flashing", u16::from(EFFECT_FLASHING), true),
                dimmable_effect("Rainbow", u16::from(EFFECT_RAINBOW), false),
            ],
            active_mode: 0,
        })
    }

    fn onboard_led_offset(&self, number: usize) -> usize {
        if number == 6 && self.new_layout {
            FAN_RING
        } else {
            ONBOARD + 10 * number
        }
    }

    fn write_zone(&self, report: &mut Report, zone_idx: usize, effect: Effect) {
        let hw = self.board.zones[zone_idx];
        let offset = hw.offset(self.new_layout);
        let padding = if hw == Jrainbow3 { 4 } else { 0 };
        effect.write(&mut report[offset..offset + 10], padding);
        if let Some(count) = hw.count_offset() {
            report[count] = self.zones[zone_idx].leds_count as u8;
        }

        if hw.copies_to_onboard() && !self.board.zones.contains(&Onboard) {
            let speed = report[ONBOARD + 4];
            let flags = report[ONBOARD + 8];
            effect.write(&mut report[ONBOARD..ONBOARD + 10], 0);
            report[ONBOARD + 4] = speed;
            report[ONBOARD + 8] = flags | COLOR_SYNC_ONBOARD;
        }
        if effect.value > EFFECT_LIGHTNING {
            report[ONBOARD + 4] |= SPEED_SYNC_JRGB;
            report[ONBOARD + 8] |= COLOR_SYNC_PIPES;
        } else {
            report[ONBOARD + 4] &= !SPEED_SYNC_JRGB;
            report[ONBOARD + 8] &= !COLOR_SYNC_PIPES;
            if hw == Onboard {
                for number in 1..=self.board.onboard_leds {
                    let led = self.onboard_led_offset(number);
                    effect.write(&mut report[led..led + 10], 0);
                }
            }
        }
    }

    /// Changes the given zones. Sends the old report first and then the new report,
    /// as the MSI software does.
    fn update(&mut self, changes: &[(usize, Effect)]) -> Result<()> {
        let mut report = read_report(self.handle.as_mut())?;
        report[SAVE_BYTE] = 0;
        self.handle.send_feature_report(&report)?;
        for (zone_idx, effect) in changes {
            self.write_zone(&mut report, *zone_idx, *effect);
        }
        self.handle.send_feature_report(&report)
    }

    /// Gives the zones that have LEDs, with the same effect for each zone.
    fn all_zones(&self, effect: Effect) -> Vec<(usize, Effect)> {
        (0..self.zones.len())
            .filter(|idx| self.zones[*idx].leds_count > 0)
            .map(|idx| (idx, effect))
            .collect()
    }
}

impl RgbController for MsiMysticLightController {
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
        resize(&mut self.zones, zone_idx, new_size)
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        brightness_pct: Option<u8>,
    ) -> Result<()> {
        let mode = mode_at(&self.modes, mode_idx, &self.info.name)?;
        let effect = if mode.name == "Off" {
            Effect::fixed(Rgb::BLACK)
        } else if mode.capabilities.per_led {
            let Some(color) = color else {
                self.active_mode = mode_idx;
                return Ok(());
            };
            Effect::fixed(color)
        } else {
            Effect {
                value: mode.value as u8,
                color: mode
                    .capabilities
                    .mode_specific_color
                    .then(|| color.unwrap_or(DEFAULT_EFFECT_COLOR)),
                brightness: (brightness_pct.unwrap_or(100).min(100) + 5) / 10,
            }
        };
        self.update(&self.all_zones(effect))?;
        self.active_mode = mode_idx;
        Ok(())
    }

    /// The 185-byte report has one color for each zone. The first color applies.
    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        check_zone(&self.zones, zone_idx)?;
        let Some(color) = colors.first() else {
            return Ok(());
        };
        self.update(&[(zone_idx, Effect::fixed(*color))])?;
        self.active_mode = 0;
        Ok(())
    }

    /// Changes all zones in one update.
    fn set_all_leds(&mut self, colors: &[Rgb]) -> Result<()> {
        let mut changes = Vec::new();
        let mut offset = 0;
        for (idx, zone) in self.zones.iter().enumerate() {
            if zone.leds_count > 0 {
                let color = colors.get(offset).copied().unwrap_or(Rgb::BLACK);
                changes.push((idx, Effect::fixed(color)));
                offset += zone.leds_count;
            }
        }
        self.update(&changes)?;
        self.active_mode = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Golden packets: OpenRGB MSIMotherboard185Controller.cpp, SetMode,
    // SetZoneColor, and Update. Offsets: struct FeaturePacket_185.
    use super::*;
    use crate::drivers::hid_common::test_device;
    use crate::transport::{MockHidHandle, MockHidTransport};
    use std::collections::HashSet;

    /// A report with a different value in each byte, so a test sees each change.
    fn stored() -> Vec<u8> {
        let mut report: Vec<u8> = (0..REPORT_LEN).map(|i| i as u8).collect();
        report[0] = REPORT_ID;
        for count in [41, 52, 63] {
            report[count] = 40;
        }
        report[SAVE_BYTE] = 1;
        report
    }

    fn device(id: u16) -> HidDeviceInfo {
        test_device(MSI_VID_1, id, 0, 0x0001, 0x00)
    }

    fn open(id: u16) -> (MsiMysticLightController, MockHidHandle) {
        let handle = MockHidHandle::new();
        for _ in 0..3 {
            handle.push_feature_response(stored());
        }
        let ctrl = MsiMysticLightController::new(&device(id), Box::new(handle.clone())).unwrap();
        (ctrl, handle)
    }

    /// The stored report with changes, and with the save byte at 0.
    fn want(changes: &[(usize, &[u8])]) -> Vec<u8> {
        let mut report = stored();
        report[SAVE_BYTE] = 0;
        for (offset, bytes) in changes {
            report[*offset..offset + bytes.len()].copy_from_slice(bytes);
        }
        report
    }

    #[test]
    fn open_writes_nothing_and_reads_the_led_counts() {
        let (ctrl, handle) = open(0x7D25);
        assert!(handle.recorded_feature_writes().is_empty());
        assert!(handle.recorded_writes().is_empty());
        let zones: Vec<(&str, usize, usize)> = ctrl
            .zones()
            .iter()
            .map(|z| (z.name.as_str(), z.leds_count, z.leds_max))
            .collect();
        assert_eq!(
            zones,
            [
                ("JRGB1", 1, 1),
                ("JRAINBOW1", 40, 200),
                ("JRAINBOW2", 40, 240)
            ]
        );
    }

    #[test]
    fn other_report_lengths_are_refused_without_a_write() {
        for len in [0, 112, 162, 163, 184, 187] {
            let handle = MockHidHandle::new();
            let mut report = vec![0u8; len];
            if let Some(id) = report.first_mut() {
                *id = REPORT_ID;
            }
            handle.push_feature_response(report);
            let ctrl = MsiMysticLightController::new(&device(0x7D25), Box::new(handle.clone()));
            assert!(ctrl.is_err(), "{len}");
            assert!(handle.recorded_feature_writes().is_empty());
        }
    }

    #[test]
    fn a_failed_read_before_an_update_stops_the_write() {
        let (mut ctrl, handle) = open(0x7D25);
        handle.state.lock().unwrap().feature_read_queue.clear();
        assert!(ctrl.set_all_leds(&[Rgb::WHITE]).is_err());
        assert!(handle.recorded_feature_writes().is_empty());
    }

    #[test]
    fn rainbow_header_write_changes_only_its_own_bytes() {
        let (mut ctrl, handle) = open(0x7D25);
        ctrl.resize_zone(2, 60).unwrap();
        ctrl.set_zone_leds(2, &[Rgb::new(1, 2, 3); 60]).unwrap();
        let writes = handle.recorded_feature_writes();
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0], want(&[]));
        assert_eq!(
            writes[1],
            want(&[
                (42, &[1, 1, 2, 3, 0x29, 1, 2, 3, 50 | 0x80, 0, 60]),
                // Onboard zone: the sync bits are off.
                (78, &[78]),
                (82, &[82 & !0x30]),
            ])
        );
    }

    #[test]
    fn jrgb_also_sets_the_onboard_zone_when_the_board_has_none() {
        let (mut ctrl, handle) = open(0x7D25);
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3)]).unwrap();
        assert_eq!(
            handle.recorded_feature_writes()[1],
            want(&[
                (1, &[1, 1, 2, 3, 0x29, 1, 2, 3, 9 | 0x80, 0]),
                (74, &[1, 1, 2, 3, 78, 1, 2, 3, (82 & !0x30) | 1, 0]),
            ])
        );
    }

    #[test]
    fn onboard_zone_sets_each_onboard_led() {
        // MS-7C71 has the old layout. MS-7D50 has the new layout.
        for (id, sixth) in [(0x7C71, 134), (0x7D50, 64)] {
            let (mut ctrl, handle) = open(id);
            let zone = ctrl
                .zones()
                .iter()
                .position(|z| z.name == "Onboard LEDs")
                .unwrap();
            ctrl.set_zone_leds(zone, &[Rgb::new(1, 2, 3)]).unwrap();
            let mut expected = want(&[]);
            for offset in [74, 84, 94, 104, 114, 124, sixth] {
                let mut flags = offset as u8 + 8;
                flags = if offset == 74 { flags & !0x30 } else { flags };
                expected[offset..offset + 10].copy_from_slice(&[
                    1,
                    1,
                    2,
                    3,
                    0x29,
                    1,
                    2,
                    3,
                    flags | 0x80,
                    0,
                ]);
            }
            assert_eq!(handle.recorded_feature_writes()[1], expected, "{id:04X}");
        }
    }

    #[test]
    fn jrgb2_position_depends_on_the_layout() {
        assert_eq!(Jrgb2.offset(false), 174);
        assert_eq!(Jrgb2.offset(true), 134);
    }

    #[test]
    fn rainbow_effect_uses_board_colors_and_sync_bits() {
        let (mut ctrl, handle) = open(0x7E07);
        let rainbow = ctrl.find_mode("Rainbow").unwrap();
        ctrl.set_mode(rainbow, None, Some(50)).unwrap();
        let writes = handle.recorded_feature_writes();
        assert_eq!(writes.len(), 2);
        let new = &writes[1];
        // JRAINBOW3 at 53: colors stay, custom color is off, padding is 4.
        assert_eq!(new[53..64], [26, 54, 55, 56, 0x15, 58, 59, 60, 61, 4, 40]);
        assert_eq!(new[78], 78 | 0x80);
        assert_eq!(new[82], 82 | 0x30 | 1);
        assert_eq!(new[SAVE_BYTE], 0);
    }

    #[test]
    fn all_zones_change_in_one_update() {
        let (mut ctrl, handle) = open(0x7D25);
        let mut colors = vec![Rgb::new(1, 1, 1)];
        colors.extend([Rgb::new(2, 2, 2); 40]);
        colors.extend([Rgb::new(3, 3, 3); 40]);
        ctrl.set_all_leds(&colors).unwrap();
        let writes = handle.recorded_feature_writes();
        assert_eq!(writes.len(), 2);
        assert_eq!((writes[1][2], writes[1][32], writes[1][43]), (1, 2, 3));
    }

    #[test]
    fn common_product_id_uses_the_mainboard_number_in_the_serial() {
        let mut dev = test_device(MSI_VID_2, COMMON_PID, 0, 0xFF00, 0x01);
        assert!(MsiMysticLightDriver.matches(&dev));
        for (serial, ok) in [("7E12A02X", true), ("7E70A02X", false), ("", false)] {
            dev.serial_number = serial.into();
            let handle = MockHidHandle::new();
            handle.push_feature_response(stored());
            let mut transport = MockHidTransport::new();
            transport.add_device(dev.clone(), handle.clone());
            assert_eq!(
                MsiMysticLightDriver.open(&dev, &transport).is_ok(),
                ok,
                "{serial}"
            );
            assert!(handle.recorded_feature_writes().is_empty());
        }
    }

    #[test]
    fn ms_7c56_needs_firmware_6() {
        for (version, ok) in [(5, false), (6, true)] {
            let handle = MockHidHandle::new();
            handle.push_feature_response(stored());
            let mut reply = vec![0u8; 64];
            reply[2] = version;
            handle.push_read_response(reply);
            let ctrl = MsiMysticLightController::new(&device(0x7C56), Box::new(handle.clone()));
            assert_eq!(ctrl.is_ok(), ok);
            let mut request = vec![0xCC; 64];
            request[..2].copy_from_slice(&[0x01, 0xB0]);
            assert_eq!(handle.recorded_writes(), [request]);
        }
    }

    #[test]
    fn only_known_boards_and_the_lighting_usage_match() {
        assert!(MsiMysticLightDriver.matches(&device(0x7D25)));
        // These IDs need the 162-byte or 761-byte protocol, or have no reference.
        for id in [0x1720, 0x7B12, 0x7B10, 0x7E70, 0x7E12, 0x3EA4] {
            assert!(!MsiMysticLightDriver.matches(&device(id)), "{id:04X}");
        }
        assert!(!MsiMysticLightDriver.matches(&test_device(MSI_VID_1, 0x7D25, 0, 0x0001, 0x06)));
        assert!(!MsiMysticLightDriver.matches(&test_device(MSI_VID_1, 0x7D25, 0, 0xFF00, 0x01)));
    }

    #[test]
    fn board_table_has_unique_ids_and_no_overlapping_zones() {
        assert_eq!(BOARDS.len(), 96);
        assert_eq!(MsiMysticLightDriver.descriptor().devices.len(), 90);
        let ids: HashSet<u16> = BOARDS.iter().map(|b| b.id).collect();
        assert_eq!(ids.len(), BOARDS.len());
        for b in BOARDS {
            let new_layout = b.id >= FIRST_NEW_LAYOUT;
            let offsets: HashSet<usize> = b.zones.iter().map(|z| z.offset(new_layout)).collect();
            assert_eq!(offsets.len(), b.zones.len(), "{}", b.model);
        }
    }
}
