//! Razer Chroma USB HID driver.
//!
//! Each row of [`DEVICES`] gives the interface, the transaction ID, the matrix
//! format, the LED ID, and the matrix size of one product ID. The values come
//! from the OpenRGB and OpenRazer device tables. The Bluetooth product IDs are
//! absent because those tables give no HID interface for them.
//!
//! Most devices use 90-byte reports. The 6-channel ARGB hub (`1532:0F1F`) uses
//! 90-byte reports on interface 0 and 320-byte color frames on interface 1.
//! The Kraken V3 headsets use short output reports.

use crate::color::Rgb;
use crate::controller::{ControllerError, DeviceType, Mode, Result, RgbController, Zone, ZoneType};
use crate::drivers::peripheral::{
    device_info, dimmable_effect, find_sibling, fixed_zone, require_first_match, HidFilter as F,
    PeripheralController, Protocol,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};
use std::time::Duration;

pub const RAZER_VID: u16 = 0x1532;
pub const RAZER_CHROMA_ARGB_PID: u16 = 0x0F1F;

/// Report ID and 90-byte Razer report.
const REPORT_LEN: usize = 91;
/// Report ID and 320-byte ARGB frame.
const ARGB_REPORT_LEN: usize = 321;
const ARGB_CHANNELS: usize = 6;
const ARGB_CHANNEL_LEDS: usize = 80;
/// LED ID of the first ARGB channel.
const LED_ARGB_CHANNEL_1: u8 = 0x1A;

const LED_ZERO: u8 = 0x00;
const LED_SCROLL: u8 = 0x01;
const LED_LOGO: u8 = 0x04;
const LED_BACKLIGHT: u8 = 0x05;

/// Hardware effect flags.
const BREATHING: u8 = 1;
const WAVE: u8 = 2;

const MODE_OFF: u16 = 1;
const MODE_STATIC: u16 = 2;
const MODE_BREATHING: u16 = 3;
const MODE_SPECTRUM: u16 = 4;
const MODE_WAVE: u16 = 5;

/// Lighting report format of a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Matrix {
    /// Class 0x03 reports, one report for each row.
    Standard,
    /// Class 0x03 reports for one row, without a row number.
    Linear,
    /// Class 0x0F reports, one report for each row.
    Extended,
    /// 6-channel hub: class 0x0F control reports and 320-byte color frames.
    Argb,
    /// One color report and one effect report for each LED ID.
    PerLed(&'static [u8]),
    /// Class 0x03 reports with an offset matrix (Orbweaver Chroma).
    Orbweaver,
}

struct Device {
    pid: u16,
    model: &'static str,
    /// HID collections that accept the reports. The first one has priority.
    filters: &'static [F],
    matrix: Matrix,
    transaction: u8,
    led: u8,
    rows: usize,
    cols: usize,
    zones: &'static [(&'static str, ZoneType, usize)],
    effects: u8,
}

#[allow(clippy::too_many_arguments)]
const fn d(
    pid: u16,
    model: &'static str,
    filters: &'static [F],
    matrix: Matrix,
    transaction: u8,
    led: u8,
    rows: usize,
    cols: usize,
    zones: &'static [(&'static str, ZoneType, usize)],
    effects: u8,
) -> Device {
    Device {
        pid,
        model,
        filters,
        matrix,
        transaction,
        led,
        rows,
        cols,
        zones,
        effects,
    }
}

#[rustfmt::skip]
const DEVICES: &[Device] = &[
    d(0x0024, "Razer Mamba 2012 (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::PerLed(&[LED_SCROLL]), 0x3F, LED_BACKLIGHT, 1, 15, &[("Scroll Wheel", ZoneType::Linear, 1)], BREATHING),
    d(0x0025, "Razer Mamba 2012 (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::PerLed(&[LED_SCROLL]), 0x3F, LED_BACKLIGHT, 1, 15, &[("Scroll Wheel", ZoneType::Linear, 1)], BREATHING),
    d(0x003E, "Razer Naga Epic Chroma", &[F::ipu(0, 0x0001, 0x02)], Matrix::PerLed(&[LED_SCROLL, LED_BACKLIGHT]), 0x1F, LED_BACKLIGHT, 1, 2, &[("Scroll Wheel", ZoneType::Single, 1), ("Numpad", ZoneType::Single, 1)], BREATHING),
    d(0x0043, "Razer DeathAdder Chroma", &[F::ipu(0, 0x0001, 0x02)], Matrix::PerLed(&[LED_LOGO, LED_SCROLL]), 0x1F, LED_BACKLIGHT, 1, 2, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1)], BREATHING),
    d(0x0044, "Razer Mamba 2015 (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Linear, 0x3F, LED_BACKLIGHT, 1, 15, &[("Chroma Zone", ZoneType::Linear, 15)], BREATHING | WAVE),
    d(0x0045, "Razer Mamba (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Linear, 0x3F, LED_BACKLIGHT, 1, 15, &[("Chroma Zone", ZoneType::Linear, 15)], BREATHING | WAVE),
    d(0x0046, "Razer Mamba Tournament Edition", &[F::ipu(0, 0x0001, 0x02)], Matrix::Linear, 0x3F, LED_BACKLIGHT, 1, 16, &[("Left LED Strip", ZoneType::Linear, 7), ("Right LED Strip", ZoneType::Linear, 7), ("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1)], BREATHING | WAVE),
    d(0x004C, "Razer Diamondback Chroma", &[F::ipu(0, 0x0001, 0x02)], Matrix::Linear, 0x3F, LED_BACKLIGHT, 1, 21, &[("LED Strip", ZoneType::Linear, 19), ("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1)], BREATHING | WAVE),
    d(0x0050, "Razer Naga Hex V2", &[F::ipu(0, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 1, 3, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1), ("Numpad", ZoneType::Single, 1)], BREATHING),
    d(0x0053, "Razer Naga Chroma", &[F::ipu(0, 0x0001, 0x02)], Matrix::Linear, 0x3F, LED_BACKLIGHT, 1, 3, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1), ("Numpad", ZoneType::Single, 1)], BREATHING),
    d(0x0059, "Razer Lancehead 2017 (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 16, &[("Right LED Strip", ZoneType::Linear, 7), ("Left LED Strip", ZoneType::Linear, 7), ("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1)], BREATHING),
    d(0x005A, "Razer Lancehead 2017 (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 16, &[("Right LED Strip", ZoneType::Linear, 7), ("Left LED Strip", ZoneType::Linear, 7), ("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1)], BREATHING),
    d(0x005C, "Razer DeathAdder Elite", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_ZERO, 1, 2, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1)], BREATHING),
    d(0x0060, "Razer Lancehead Tournament Edition", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 16, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1), ("Right LED Strip", ZoneType::Linear, 7), ("Left LED Strip", ZoneType::Linear, 7)], BREATHING),
    d(0x0064, "Razer Basilisk", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 2, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1)], BREATHING),
    d(0x0065, "Razer Basilisk Essential", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 1, &[("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x0067, "Razer Naga Trinity", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 3, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1), ("Numpad", ZoneType::Single, 1)], BREATHING),
    d(0x0068, "Razer Firefly Hyperflux", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_ZERO, 1, 14, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1), ("Mousemat", ZoneType::Linear, 12)], BREATHING | WAVE),
    d(0x0069, "Razer Mamba Hyperflux (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_ZERO, 1, 2, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x006A, "Razer Abyssus Elite DVa Edition", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 1, &[("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x006B, "Razer Abyssus Essential", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 1, &[("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x006C, "Razer Mamba Elite", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 20, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1), ("Left LED Strip", ZoneType::Linear, 9), ("Right LED Strip", ZoneType::Linear, 9)], BREATHING | WAVE),
    d(0x006E, "Razer DeathAdder Essential", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 2, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1)], BREATHING),
    d(0x006F, "Razer Lancehead 2019 (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 16, &[("Right LED Strip", ZoneType::Linear, 7), ("Left LED Strip", ZoneType::Linear, 7), ("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1)], BREATHING),
    d(0x0070, "Razer Lancehead 2019 (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 16, &[("Right LED Strip", ZoneType::Linear, 7), ("Left LED Strip", ZoneType::Linear, 7), ("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1)], BREATHING),
    d(0x0071, "Razer DeathAdder Essential (White Edition)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 2, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1)], BREATHING),
    d(0x0072, "Razer Mamba 2018 (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 2, &[("Scroll Wheel Zone", ZoneType::Single, 1), ("Logo Zone", ZoneType::Single, 1)], BREATHING),
    d(0x0073, "Razer Mamba 2018 (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 2, &[("Scroll Wheel Zone", ZoneType::Single, 1), ("Logo Zone", ZoneType::Single, 1)], BREATHING),
    d(0x0078, "Razer Viper", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_LOGO, 1, 1, &[("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x007A, "Razer Viper Ultimate (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 1, &[("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x007B, "Razer Viper Ultimate (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 1, &[("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x007C, "Razer DeathAdder V2 (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 1, &[("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x007D, "Razer DeathAdder V2 (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 1, &[("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x007E, "Razer Mouse Dock Chroma", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 1, &[("Base", ZoneType::Single, 1)], BREATHING),
    d(0x0084, "Razer DeathAdder V2", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 2, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x0085, "Razer Basilisk V2", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 2, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x0086, "Razer Basilisk Ultimate", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 14, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1), ("Left LED Strip", ZoneType::Linear, 8), ("Right LED Strip", ZoneType::Linear, 4)], BREATHING | WAVE),
    d(0x0088, "Razer Basilisk Ultimate (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 14, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1), ("Left LED Strip", ZoneType::Linear, 8), ("Right LED Strip", ZoneType::Linear, 4)], BREATHING | WAVE),
    d(0x008A, "Razer Viper Mini", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_LOGO, 1, 1, &[("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x008C, "Razer DeathAdder V2 Mini", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 1, &[("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x008D, "Razer Naga Left Handed", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 3, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1), ("Numpad", ZoneType::Single, 1)], BREATHING | WAVE),
    d(0x008F, "Razer Naga Pro (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 1, 3, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1), ("Numpad", ZoneType::Single, 1)], BREATHING),
    d(0x0090, "Razer Naga Pro (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 1, 3, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1), ("Numpad", ZoneType::Single, 1)], BREATHING),
    d(0x0091, "Razer Viper 8kHz", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 1, 1, &[("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x0093, "Razer Naga Classic", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 3, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1), ("Numpad", ZoneType::Single, 1)], BREATHING),
    d(0x0098, "Razer DeathAdder Essential V2", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 2, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1)], BREATHING),
    d(0x0099, "Razer Basilisk V3", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_ZERO, 1, 11, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1), ("LED Strip", ZoneType::Linear, 9)], WAVE),
    d(0x00A3, "Razer Cobra", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 1, 1, &[("Logo", ZoneType::Single, 1)], BREATHING),
    d(0x00A4, "Razer Mouse Dock Pro", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0xFF, LED_ZERO, 1, 9, &[("Base", ZoneType::Linear, 9)], BREATHING | WAVE),
    d(0x00A7, "Razer Naga Pro V2 (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 2, &[("Logo", ZoneType::Single, 1), ("Numpad", ZoneType::Single, 1)], BREATHING),
    d(0x00A8, "Razer Naga Pro V2 (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 2, &[("Logo", ZoneType::Single, 1), ("Numpad", ZoneType::Single, 1)], BREATHING),
    d(0x00AA, "Razer Basilisk V3 Pro (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 13, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1), ("LED Strip", ZoneType::Linear, 11)], WAVE),
    d(0x00AB, "Razer Basilisk V3 Pro (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 13, &[("Scroll Wheel", ZoneType::Single, 1), ("Logo", ZoneType::Single, 1), ("LED Strip", ZoneType::Linear, 11)], WAVE),
    d(0x00AF, "Razer Cobra Pro (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 11, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1), ("Underglow", ZoneType::Linear, 9)], BREATHING | WAVE),
    d(0x00B0, "Razer Cobra Pro (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 11, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1), ("Underglow", ZoneType::Linear, 9)], BREATHING | WAVE),
    d(0x00B9, "Razer Basilisk V3 X HyperSpeed", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 1, &[("Scroll Wheel", ZoneType::Single, 1)], BREATHING),
    d(0x00CB, "Razer Basilisk V3 35K", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_ZERO, 1, 11, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1), ("LED Strip", ZoneType::Linear, 9)], WAVE),
    d(0x00CC, "Razer Basilisk V3 Pro 35K (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 13, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1), ("LED Strip", ZoneType::Linear, 11)], WAVE),
    d(0x00CD, "Razer Basilisk V3 Pro 35K (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 13, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1), ("LED Strip", ZoneType::Linear, 11)], WAVE),
    d(0x00D6, "Razer Basilisk V3 Pro 35K Phantom Green Edition (Wired)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 13, &[("Scroll Wheel", ZoneType::Single, 1), ("LED Strip", ZoneType::Linear, 11)], WAVE),
    d(0x00D7, "Razer Basilisk V3 Pro 35K Phantom Green Edition (Wireless)", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 13, &[("Scroll Wheel", ZoneType::Single, 1), ("LED Strip", ZoneType::Linear, 11)], WAVE),
    d(0x00E2, "Razer Basilisk V4 Pro (Wired)", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_ZERO, 1, 13, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1), ("LED Strip", ZoneType::Linear, 5)], WAVE),
    d(0x00E3, "Razer Basilisk V4 Pro (Wireless)", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_ZERO, 1, 13, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1), ("LED Strip", ZoneType::Linear, 5)], WAVE),
    d(0x00E7, "Razer Naga Pro V3 (Wired)", &[F::pu(0x0001, 0x03)], Matrix::Extended, 0x1F, LED_ZERO, 1, 3, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1), ("Numpad", ZoneType::Single, 1)], BREATHING),
    d(0x00E8, "Razer Naga Pro V3 (Wireless)", &[F::pu(0x0001, 0x03)], Matrix::Extended, 0x1F, LED_ZERO, 1, 3, &[("Logo", ZoneType::Single, 1), ("Scroll Wheel", ZoneType::Single, 1), ("Numpad", ZoneType::Single, 1)], BREATHING),
    d(0x00F1, "Razer Mouse Dock V2 Pro", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0xFF, LED_ZERO, 1, 8, &[("Base", ZoneType::Linear, 8)], BREATHING | WAVE),
    d(0x0203, "Razer BlackWidow Chroma", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x0204, "Razer DeathStalker Chroma", &[F::ipu(2, 0x0001, 0x02)], Matrix::Linear, 0x3F, LED_BACKLIGHT, 1, 12, &[("Keyboard", ZoneType::Linear, 12)], BREATHING | WAVE),
    d(0x0205, "Razer Blade Stealth (2016)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x0207, "Razer Orbweaver Chroma", &[F::ipu(2, 0x0001, 0x02)], Matrix::Orbweaver, 0x3F, LED_BACKLIGHT, 4, 5, &[("Keypad", ZoneType::Matrix, 20)], BREATHING | WAVE),
    d(0x0208, "Razer Tartarus Chroma", &[F::ipu(2, 0x0001, 0x02)], Matrix::PerLed(&[LED_BACKLIGHT]), 0x1F, LED_BACKLIGHT, 1, 1, &[("Keypad", ZoneType::Single, 1)], BREATHING),
    d(0x0209, "Razer BlackWidow Chroma Tournament Edition", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x020F, "Razer Blade (2016)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x0210, "Razer Blade Pro (2016)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 25, &[("Keyboard", ZoneType::Matrix, 150)], BREATHING | WAVE),
    d(0x0211, "Razer Blackwidow Chroma Overwatch", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x0215, "Razer Core", &[F::ipu(0, 0xFF00, 0x01)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 1, 9, &[("Side Window Lights", ZoneType::Single, 1), ("LED Strip", ZoneType::Linear, 8)], BREATHING | WAVE),
    d(0x0216, "Razer BlackWidow X Chroma", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x021A, "Razer BlackWidow X Chroma Tournament Edition", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x021E, "Razer Ornata Chroma", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x0220, "Razer Blade Stealth (Late 2016)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x0221, "Razer BlackWidow Chroma V2", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x0224, "Razer Blade (Late 2016)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x0225, "Razer Blade Pro (2017)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 25, &[("Keyboard", ZoneType::Matrix, 150)], BREATHING | WAVE),
    d(0x0226, "Razer Huntsman Elite", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 9, 22, &[("Keyboard", ZoneType::Matrix, 132), ("Underglow", ZoneType::Matrix, 66)], BREATHING | WAVE),
    d(0x0227, "Razer Huntsman", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x0228, "Razer BlackWidow Elite", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING),
    d(0x022A, "Razer Cynosa Chroma", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x022B, "Razer Tartarus V2", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 4, 6, &[("Keypad", ZoneType::Matrix, 24)], BREATHING | WAVE),
    d(0x022D, "Razer Blade Stealth (2017)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x022F, "Razer Blade Pro (2017 FullHD)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 25, &[("Keyboard", ZoneType::Matrix, 150)], BREATHING | WAVE),
    d(0x0232, "Razer Blade Stealth (Late 2017)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x0233, "Razer Blade 15 (2018 Advanced)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x0234, "Razer Blade Pro (2019)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x0239, "Razer Blade Stealth (2019)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING),
    d(0x023A, "Razer Blade 15 (2019 Advanced)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x023B, "Razer Blade 15 (2018 Base)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING),
    d(0x023F, "Razer Cynosa Lite", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 1, &[("Keyboard", ZoneType::Single, 1)], BREATHING),
    d(0x0240, "Razer Blade 15 (2018 Mercury)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x0241, "Razer BlackWidow 2019", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING),
    d(0x0243, "Razer Huntsman Tournament Edition", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 6, 18, &[("Keyboard", ZoneType::Matrix, 108)], BREATHING | WAVE),
    d(0x0244, "Razer Tartarus Pro", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 21, &[("Keypad", ZoneType::Matrix, 20), ("Keypad LED 20", ZoneType::Single, 1)], BREATHING | WAVE),
    d(0x0245, "Razer Blade 15 (2019 Mercury)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x0246, "Razer Blade 15 (2019 Base)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 1, 1, &[("Keyboard", ZoneType::Single, 1)], BREATHING | WAVE),
    d(0x024A, "Razer Blade Stealth (Late 2019)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 1, 1, &[("Keyboard", ZoneType::Single, 1)], BREATHING),
    d(0x024C, "Razer Blade Pro (Late 2019)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x024D, "Razer Blade 15 (2019 Studio)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x024E, "Razer Blackwidow V3", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x0252, "Razer Blade Stealth (2020)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 1, 1, &[("Keyboard", ZoneType::Single, 1)], BREATHING),
    d(0x0253, "Razer Blade 15 (2020 Advanced)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x0255, "Razer Blade 15 (2020 Base)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 1, 16, &[("Keyboard", ZoneType::Linear, 16)], BREATHING | WAVE),
    d(0x0256, "Razer Blade Pro 17 (2020)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x0257, "Razer Huntsman Mini", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 5, 15, &[("Keyboard", ZoneType::Matrix, 75)], BREATHING | WAVE),
    d(0x0258, "Razer BlackWidow V3 Mini (Wired)", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 5, 16, &[("Keyboard", ZoneType::Matrix, 80)], BREATHING | WAVE),
    d(0x0259, "Razer Blade Stealth (Late 2020)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 1, 16, &[("Keyboard", ZoneType::Linear, 16)], BREATHING),
    d(0x025A, "Razer BlackWidow V3 Pro (Wired)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x025C, "Razer BlackWidow V3 Pro (Wireless)", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x025D, "Razer Ornata Chroma V2", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x025E, "Razer Cynosa v2", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x0266, "Razer Huntsman V2 Analog", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 9, 22, &[("Keyboard", ZoneType::Matrix, 132), ("Underglow", ZoneType::Matrix, 66)], BREATHING | WAVE),
    d(0x0268, "Razer Blade (Late 2020)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x026A, "Razer Book 13 (2020)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x026B, "Razer Huntsman V2 TKL", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 6, 17, &[("Keyboard", ZoneType::Matrix, 102)], BREATHING | WAVE),
    d(0x026C, "Razer Huntsman V2", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x026D, "Razer Blade 15 (2021 Advanced)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x026F, "Razer Blade 15 (2021 Base)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 1, 16, &[("Keyboard", ZoneType::Linear, 16)], BREATHING | WAVE),
    d(0x0270, "Razer Blade 14 (2021)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x0271, "Razer BlackWidow V3 Mini (Wireless)", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x9F, LED_BACKLIGHT, 5, 16, &[("Keyboard", ZoneType::Matrix, 80)], BREATHING | WAVE),
    d(0x0276, "Razer Blade 15 (Late 2021 Advanced)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x0279, "Razer Blade Pro 17 (2021)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x3F, LED_BACKLIGHT, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x027A, "Razer Blade 15 (2021 Base)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x1F, LED_BACKLIGHT, 1, 16, &[("Keyboard", ZoneType::Linear, 16)], BREATHING | WAVE),
    d(0x0282, "Razer Huntsman Mini Analog", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 5, 15, &[("Keyboard", ZoneType::Matrix, 75)], BREATHING | WAVE),
    d(0x0287, "Razer Blackwidow V4", &[F::ipu(3, 0x0001, 0x00), F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 8, 23, &[("Keyboard", ZoneType::Matrix, 138), ("Underglow Left", ZoneType::Linear, 9), ("Underglow Right", ZoneType::Linear, 9)], BREATHING | WAVE),
    d(0x028A, "Razer Blade 15 (2022)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x1F, LED_ZERO, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x028C, "Razer Blade 14 (2022)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x1F, LED_ZERO, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x028D, "Razer Blackwidow V4 Pro", &[F::ipu(3, 0x0001, 0x00), F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 8, 23, &[("Keyboard", ZoneType::Matrix, 138), ("Underglow Left", ZoneType::Linear, 9), ("Underglow Right", ZoneType::Linear, 9), ("Void", ZoneType::Linear, 5), ("Underglow Wrist Rest", ZoneType::Linear, 20)], BREATHING | WAVE),
    d(0x028F, "Razer Ornata V3", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 1, 10, &[("Keyboard", ZoneType::Linear, 10)], BREATHING | WAVE),
    d(0x0290, "Razer DeathStalker V2 Pro (Wireless)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x9F, LED_ZERO, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x0292, "Razer DeathStalker V2 Pro (Wired)", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x9F, LED_ZERO, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x0293, "Razer Blackwidow V4 X", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x0294, "Razer Ornata V3 X", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 1, 1, &[("Keyboard", ZoneType::Single, 1)], BREATHING | WAVE),
    d(0x0295, "Razer Deathstalker V2", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x0296, "Razer DeathStalker V2 Pro TKL (Wireless)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x9F, LED_ZERO, 6, 17, &[("Keyboard", ZoneType::Matrix, 102)], BREATHING | WAVE),
    d(0x0298, "Razer DeathStalker V2 Pro TKL (Wired)", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_ZERO, 6, 17, &[("Keyboard", ZoneType::Matrix, 102)], BREATHING | WAVE),
    d(0x029D, "Razer Blade 14 (2023)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Standard, 0x1F, LED_ZERO, 6, 16, &[("Keyboard", ZoneType::Matrix, 96)], BREATHING | WAVE),
    d(0x02A1, "Razer Ornata V3 rev2", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 1, 10, &[("Keyboard", ZoneType::Linear, 10)], BREATHING | WAVE),
    d(0x02A2, "Razer Ornata V3 X Rev2", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 1, 1, &[("Keyboard", ZoneType::Single, 1)], BREATHING),
    d(0x02A3, "Razer Ornata V3 TKL", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 1, 8, &[("Keyboard", ZoneType::Single, 8)], BREATHING | WAVE),
    d(0x02A5, "Razer Blackwidow V4 75% (Wired)", &[F::ipu(3, 0x0001, 0x00)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 6, 18, &[("Keyboard", ZoneType::Matrix, 108)], BREATHING | WAVE),
    d(0x02A6, "Razer Huntsman V3 Pro", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING | WAVE),
    d(0x02A7, "Razer Huntsman V3 Pro TKL White", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 6, 19, &[("Keyboard", ZoneType::Matrix, 114)], BREATHING | WAVE),
    d(0x02B3, "Razer Blackwidow V4 Pro 75% (Wired)", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 6, 18, &[("Keyboard", ZoneType::Matrix, 108)], BREATHING | WAVE),
    d(0x02B4, "Razer Blackwidow V4 Pro 75% (Wireless)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 6, 18, &[("Keyboard", ZoneType::Matrix, 108)], BREATHING | WAVE),
    d(0x02D2, "Razer Blackwidow V4 Low Profile TKL (Wireless)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x9F, LED_BACKLIGHT, 6, 18, &[("Keyboard", ZoneType::Matrix, 108)], BREATHING | WAVE),
    d(0x02D4, "Razer Blackwidow V4 Low Profile TKL (Wired)", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 6, 18, &[("Keyboard", ZoneType::Matrix, 108)], BREATHING | WAVE),
    d(0x02D5, "Razer Blackwidow V4 TKL (Wireless)", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x9F, LED_BACKLIGHT, 6, 18, &[("Keyboard", ZoneType::Matrix, 108)], BREATHING | WAVE),
    d(0x02D7, "Razer Blackwidow V4 TKL (Wired)", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 6, 18, &[("Keyboard", ZoneType::Matrix, 108)], BREATHING | WAVE),
    d(0x02E4, "Razer Huntsman V3 HE Magnetic Mini", &[F::ipu(3, 0x000C, 0x01)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 6, 22, &[("Keyboard", ZoneType::Matrix, 132)], BREATHING),
    d(0x0517, "Razer Nommo Chroma", &[F::ipu(0, 0x0001, 0x00), F::ipu(1, 0x0001, 0x03)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 2, 24, &[("Right Speaker", ZoneType::Linear, 24), ("Left Speaker", ZoneType::Linear, 24)], BREATHING | WAVE),
    d(0x0518, "Razer Nommo Pro", &[F::ipu(0, 0x0001, 0x00), F::ipu(1, 0x0001, 0x03)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 2, 8, &[("Left Speaker", ZoneType::Linear, 8), ("Right Speaker", ZoneType::Linear, 8)], BREATHING | WAVE),
    d(0x0532, "Razer Leviathan V2", &[F::ipu(2, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_ZERO, 2, 9, &[("Speaker Underglow", ZoneType::Linear, 18)], BREATHING | WAVE),
    d(0x054A, "Razer Leviathan V2 X", &[F::ipu(0, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_ZERO, 1, 14, &[("Speaker Underglow", ZoneType::Linear, 14)], BREATHING | WAVE),
    d(0x0A24, "Razer BlackWidow V3 TKL", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 6, 18, &[("Keyboard", ZoneType::Matrix, 108)], BREATHING | WAVE),
    d(0x0C00, "Razer Firefly", &[F::ipu(0, 0x0001, 0x02)], Matrix::Linear, 0x3F, LED_BACKLIGHT, 1, 15, &[("LED Strip", ZoneType::Linear, 15)], BREATHING | WAVE),
    d(0x0C01, "Razer Goliathus", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_ZERO, 1, 1, &[("LED Strip", ZoneType::Single, 1)], BREATHING),
    d(0x0C02, "Razer Goliathus Extended", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_ZERO, 1, 1, &[("LED Strip", ZoneType::Single, 1)], BREATHING),
    d(0x0C04, "Razer Firefly V2", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_ZERO, 1, 19, &[("LED Strip", ZoneType::Linear, 19)], BREATHING | WAVE),
    d(0x0C05, "Razer Strider Chroma", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_ZERO, 1, 19, &[("LED Strip", ZoneType::Linear, 19)], BREATHING | WAVE),
    d(0x0C06, "Razer Goliathus Chroma 3XL", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 1, &[("LED Strip", ZoneType::Single, 1)], BREATHING),
    d(0x0C08, "Razer Firefly V2 Pro", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 17, &[("LED Strip", ZoneType::Linear, 17)], BREATHING | WAVE),
    d(0x0F03, "Razer Tiamat 7.1 V2", &[F::i(0)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 17, &[("Controller", ZoneType::Linear, 15), ("Headset Left", ZoneType::Single, 1), ("Headset Right", ZoneType::Single, 1)], BREATHING | WAVE),
    d(0x0F07, "Razer Chroma Mug Holder", &[F::ipu(0, 0x0001, 0x02)], Matrix::Linear, 0x3F, LED_BACKLIGHT, 1, 15, &[("LED Strip", ZoneType::Linear, 15)], BREATHING | WAVE),
    d(0x0F08, "Razer Base Station Chroma", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_ZERO, 1, 15, &[("LED Strip", ZoneType::Linear, 15)], BREATHING | WAVE),
    d(0x0F09, "Razer Chroma HDK", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_ZERO, 4, 16, &[("Channel 1", ZoneType::Linear, 16), ("Channel 2", ZoneType::Linear, 16), ("Channel 3", ZoneType::Linear, 16), ("Channel 4", ZoneType::Linear, 16)], BREATHING | WAVE),
    d(0x0F0D, "Razer Laptop Stand Chroma", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 15, &[("LED Strip", ZoneType::Linear, 15)], BREATHING | WAVE),
    d(0x0F0E, "Razer Chroma PC Case Lighting Kit", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 2, 16, &[("Channel 1", ZoneType::Linear, 16), ("Channel 2", ZoneType::Linear, 16)], BREATHING | WAVE),
    d(0x0F13, "Lian Li O11 Dynamic - Razer Edition", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 4, 16, &[("Case LEDs", ZoneType::Linear, 64)], BREATHING | WAVE),
    d(0x0F19, "Razer Kraken Kitty Edition", &[F::ipu(1, 0x0001, 0x03)], Matrix::Extended, 0x1F, LED_BACKLIGHT, 1, 4, &[("Headset", ZoneType::Linear, 4)], BREATHING),
    d(0x0F1A, "Razer Core X", &[F::ipu(2, 0x0001, 0x02)], Matrix::Extended, 0x3F, LED_ZERO, 1, 16, &[("Side Window Lights", ZoneType::Single, 1), ("LED Strip", ZoneType::Linear, 15)], BREATHING | WAVE),
    d(0x0F1B, "Razer Seiren Emote", &[F::pu(0x000C, 0x01)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 4, 16, &[("8-Bit LED Matrix", ZoneType::Matrix, 64)], BREATHING),
    d(0x0F1D, "Razer Mouse Bungee V3 Chroma", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 8, &[("LED Strip", ZoneType::Linear, 8)], BREATHING | WAVE),
    d(0x0F1F, "Razer Chroma Addressable RGB Controller", &[F::i(0)], Matrix::Argb, 0x3F, LED_BACKLIGHT, 6, 80, &[("Channel 1", ZoneType::Linear, 80), ("Channel 2", ZoneType::Linear, 80), ("Channel 3", ZoneType::Linear, 80), ("Channel 4", ZoneType::Linear, 80), ("Channel 5", ZoneType::Linear, 80), ("Channel 6", ZoneType::Linear, 80)], BREATHING | WAVE),
    d(0x0F20, "Razer Base Station V2 Chroma", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 8, &[("LED Strip", ZoneType::Linear, 8)], BREATHING | WAVE),
    d(0x0F21, "Razer Thunderbolt 4 Dock Chroma", &[F::pu(0x000C, 0x01)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 12, &[("LED Strip", ZoneType::Linear, 12)], BREATHING | WAVE),
    d(0x0F26, "Razer Charging Pad Chroma", &[F::ipu(0, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_ZERO, 1, 10, &[("LED Strip", ZoneType::Linear, 10)], BREATHING | WAVE),
    d(0x0F28, "Razer Raptor 27 (165 Hz)", &[F::ipu(0, 0x000C, 0x01)], Matrix::Extended, 0x1F, LED_ZERO, 1, 12, &[("Underglow", ZoneType::Linear, 12)], BREATHING | WAVE),
    d(0x0F2B, "Razer Laptop Stand Chroma V2", &[F::ipu(0, 0x0001, 0x02)], Matrix::Extended, 0x1F, LED_ZERO, 1, 15, &[("LED Strip", ZoneType::Linear, 15)], BREATHING | WAVE),
    d(0x0F52, "Razer Thunderbolt 5 Dock Chroma", &[F::pu(0x000C, 0x01)], Matrix::Extended, 0x3F, LED_BACKLIGHT, 1, 12, &[("LED Strip", ZoneType::Linear, 12)], BREATHING | WAVE),
];

/// Kraken V3 headsets: interface 3, usage page 0x0C, usage 0x01.
const KRAKEN_V3: &[(u16, &str, &[&str])] = &[
    (0x0533, "Razer Kraken V3 HyperSense", &["Headset"]),
    (0x0537, "Razer Kraken V3 X", &["Headset"]),
    (0x0549, "Razer Kraken V3", &["Headset"]),
    (
        0x0554,
        "Razer Kraken Kitty V2 Pro",
        &["Left Cat Ear", "Right Cat Ear", "Left Logo", "Right Logo"],
    ),
    (
        0x0560,
        "Razer Kraken Kitty Black Edition V2",
        &["Headset Left", "Headset Right", "Cat Ear 1", "Cat Ear 2"],
    ),
];
const KRAKEN_V3_FILTER: F = F::ipu(3, 0x000C, 0x01);

pub struct RazerChromaDriver;

impl HidDriverPlugin for RazerChromaDriver {
    fn descriptor(&self) -> DriverDescriptor {
        let ids = DEVICES.iter().map(|d| (d.pid, d.model));
        let kraken = KRAKEN_V3.iter().map(|k| (k.0, k.1));
        DriverDescriptor {
            id: "razer-chroma",
            vendor: "Razer",
            protocol: "Razer 90-byte HID feature reports with one format per model",
            devices: ids
                .chain(kraken)
                .map(|(product_id, model)| SupportedDevice {
                    vendor: "Razer",
                    model,
                    vendor_id: RAZER_VID,
                    product_id,
                })
                .collect(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        if dev.vendor_id != RAZER_VID {
            return false;
        }
        if find_kraken_v3(dev.product_id).is_some() {
            return KRAKEN_V3_FILTER.matches(dev);
        }
        find_device(dev.product_id).is_some_and(|d| d.filters.iter().any(|f| f.matches(dev)))
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        if let Some(&(_, model, leds)) = find_kraken_v3(dev.product_id) {
            let handle = transport.open_path(&dev.path)?;
            return Ok(Box::new(open_kraken_v3(dev, model, leds, handle)));
        }
        let device = find_device(dev.product_id).ok_or_else(|| {
            ControllerError::Protocol(format!("unknown Razer product {:04x}", dev.product_id))
        })?;
        require_first_match(dev, transport, device.filters)?;
        // The hub needs its second interface before the driver sends a packet.
        let argb = if device.matrix == Matrix::Argb {
            let frames = find_sibling(dev, transport, F::i(1))?;
            Some(transport.open_path(&frames.path)?)
        } else {
            None
        };
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(open_device(dev, device, handle, argb)?))
    }
}

fn find_device(pid: u16) -> Option<&'static Device> {
    DEVICES.iter().find(|d| d.pid == pid)
}

fn find_kraken_v3(pid: u16) -> Option<&'static (u16, &'static str, &'static [&'static str])> {
    KRAKEN_V3.iter().find(|k| k.0 == pid)
}

/// Build a 91-byte feature report. The checksum is the XOR of bytes 3 to 88.
fn build_report(transaction: u8, class: u8, command: u8, size: u8, args: &[u8]) -> Vec<u8> {
    let mut report = vec![0u8; REPORT_LEN];
    report[2] = transaction;
    report[6] = size;
    report[7] = class;
    report[8] = command;
    report[9..9 + args.len()].copy_from_slice(args);
    report[89] = report[3..89].iter().fold(0, |crc, b| crc ^ b);
    report
}

fn rgb_bytes(colors: &[Rgb]) -> impl Iterator<Item = u8> + '_ {
    colors.iter().flat_map(|c| [c.r, c.g, c.b])
}

struct RazerProtocol {
    device: &'static Device,
    handle: Box<dyn HidDeviceHandle>,
    argb: Option<Box<dyn HidDeviceHandle>>,
    /// The device must get a full brightness report before the next frame.
    restore_brightness: bool,
    /// LED count of each ARGB channel.
    channels: [usize; ARGB_CHANNELS],
}

impl RazerProtocol {
    fn send(&mut self, class: u8, command: u8, args: &[u8]) -> Result<()> {
        self.send_sized(class, command, args.len() as u8, args)
    }

    fn send_sized(&mut self, class: u8, command: u8, size: u8, args: &[u8]) -> Result<()> {
        let mut report = build_report(self.device.transaction, class, command, size, args);
        report[0] = self.report_id();
        self.handle.send_feature_report(&report)
    }

    fn report_id(&self) -> u8 {
        // The Leviathan V2 speakers use a numbered report.
        match self.device.pid {
            0x0532 | 0x054A => 0x07,
            _ => 0x00,
        }
    }

    /// Send a query and return the status and the arguments of the reply.
    fn query(&mut self, class: u8, command: u8, size: u8) -> Result<(u8, Vec<u8>)> {
        for _ in 0..3 {
            self.send_sized(class, command, size, &[])?;
            for _ in 0..25 {
                std::thread::sleep(Duration::from_millis(2));
                let mut buf = [0u8; REPORT_LEN];
                buf[0] = self.report_id();
                let Ok(n) = self.handle.get_feature_report(&mut buf) else {
                    continue;
                };
                // Status 0 is a new command. Status 1 is a busy device.
                if n >= REPORT_LEN - 1
                    && buf[2] == self.device.transaction
                    && buf[7] == class
                    && buf[8] == command
                    && buf[1] > 1
                {
                    return Ok((buf[1], buf[9..89].to_vec()));
                }
            }
        }
        Err(ControllerError::Protocol(
            "the device does not answer the Razer firmware query".to_string(),
        ))
    }

    /// Some devices accept colors only in the software mode.
    fn start_software_mode(&mut self) -> Result<()> {
        if matches!(self.device.pid, 0x0068 | 0x0F07 | 0x0F26) {
            self.send(0x00, 0x04, &[0x03, 0x00])?;
        }
        Ok(())
    }

    /// Wait between two reports.
    fn pause() {
        std::thread::sleep(Duration::from_millis(1));
    }

    fn brightness_max(&self) -> u32 {
        // DeathAdder Essential V2.
        if self.device.pid == 0x0098 {
            100
        } else {
            255
        }
    }

    fn write_brightness(&mut self, pct: u8) -> Result<()> {
        let value = (u32::from(pct) * self.brightness_max() / 100) as u8;
        let led = self.device.led;
        match self.device.matrix {
            Matrix::Standard | Matrix::Linear | Matrix::Orbweaver => {
                self.send(0x03, 0x03, &[0x00, led, value])?;
            }
            Matrix::Extended => self.send(0x0F, 0x04, &[0x00, led, value])?,
            Matrix::Argb => {
                for channel in 0..ARGB_CHANNELS as u8 {
                    self.send(0x0F, 0x04, &[0x00, LED_ARGB_CHANNEL_1 + channel, value])?;
                }
            }
            Matrix::PerLed(_) => {}
        }
        self.restore_brightness = pct != 100;
        Ok(())
    }

    fn write_sizes(&mut self) -> Result<()> {
        let mut args = vec![0x06];
        for (i, &size) in self.channels.iter().enumerate() {
            let kind = if size == 0 { i as u8 + 1 } else { 0x19 };
            args.extend([kind, size as u8]);
        }
        self.send(0x0F, 0x08, &args)
    }

    fn write_argb(&mut self, colors: &[Rgb]) -> Result<()> {
        let argb = self.argb.as_mut().ok_or_else(|| {
            ControllerError::Protocol("the ARGB interface is not open".to_string())
        })?;
        let mut rest = colors;
        for (i, &size) in self.channels.iter().enumerate() {
            let (channel, tail) = rest.split_at(size.min(rest.len()));
            rest = tail;
            let mut report = vec![0u8; ARGB_REPORT_LEN];
            report[1] = if i < 5 { 0x04 } else { 0x84 };
            report[2] = i as u8;
            report[3] = i as u8;
            report[5] = ARGB_CHANNEL_LEDS as u8 - 1;
            for (dst, src) in report[6..].iter_mut().zip(rgb_bytes(channel)) {
                *dst = src;
            }
            Self::pause();
            argb.send_feature_report(&report)?;
        }
        Ok(())
    }

    fn write_row(&mut self, row: usize, colors: &[Rgb]) -> Result<()> {
        let stop = colors.len() as u8 - 1;
        let mut args = match self.device.matrix {
            Matrix::Standard => vec![0xFF, row as u8, 0x00, stop],
            Matrix::Linear => vec![0x00, stop],
            Matrix::Extended => vec![0x00, 0x00, row as u8, 0x00, stop],
            Matrix::Orbweaver if row == 3 => {
                // The bottom row has no LED at its second position.
                let mut args = vec![0xFF, 0x04, 0x01, stop + 2];
                args.extend(rgb_bytes(&colors[..1]));
                args.extend([0, 0, 0]);
                args.extend(rgb_bytes(&colors[1..]));
                return self.send(0x03, 0x0B, &args);
            }
            Matrix::Orbweaver => vec![0xFF, row as u8 + 1, 0x01, stop + 1],
            Matrix::Argb | Matrix::PerLed(_) => return Ok(()),
        };
        args.extend(rgb_bytes(colors));
        match self.device.matrix {
            Matrix::Extended => self.send(0x0F, 0x03, &args),
            // The linear frame has a constant size field.
            Matrix::Linear => self.send_sized(0x03, 0x0C, 0x32, &args),
            _ => self.send(0x03, 0x0B, &args),
        }
    }

    fn write_led_effect(&mut self, leds: &[u8], colors: &[Rgb], effect: u8) -> Result<()> {
        for (&led, c) in leds.iter().zip(colors) {
            self.send(0x03, 0x01, &[0x00, led, c.r, c.g, c.b])?;
            Self::pause();
        }
        for &led in leds {
            self.send(0x03, 0x02, &[0x00, led, effect])?;
            Self::pause();
        }
        Ok(())
    }
}

impl Protocol for RazerProtocol {
    fn reacquire(&mut self) -> Result<()> {
        self.restore_brightness = true;
        self.start_software_mode()
    }

    fn write_frame(&mut self, colors: &[Rgb]) -> Result<()> {
        if self.restore_brightness {
            self.write_brightness(100)?;
        }
        match self.device.matrix {
            Matrix::Argb => return self.write_argb(colors),
            Matrix::PerLed(leds) => return self.write_led_effect(leds, colors, 0),
            _ => {}
        }
        // Matrix positions without a zone stay black.
        let mut matrix = colors.to_vec();
        matrix.resize(self.device.rows * self.device.cols, Rgb::BLACK);
        for (row, colors) in matrix.chunks(self.device.cols).enumerate() {
            Self::pause();
            self.write_row(row, colors)?;
        }
        Self::pause();
        if self.device.matrix == Matrix::Extended {
            self.send_sized(0x0F, 0x02, 0x0C, &[0x00, 0x00, 0x08])
        } else {
            self.send(0x03, 0x0A, &[0x05, 0x00])
        }
    }

    fn set_effect(&mut self, mode: &Mode, c: Rgb, brightness: u8) -> Result<()> {
        self.write_brightness(brightness)?;
        let led = self.device.led;
        match self.device.matrix {
            Matrix::PerLed(leds) => {
                let (color, effect) = match mode.value {
                    MODE_STATIC => (c, 0),
                    MODE_BREATHING => (c, 2),
                    MODE_SPECTRUM => (c, 4),
                    _ => (Rgb::BLACK, 0),
                };
                self.write_led_effect(leds, &vec![color; leds.len()], effect)
            }
            Matrix::Extended | Matrix::Argb => match mode.value {
                MODE_STATIC => self.send(0x0F, 0x02, &[0, led, 1, 0, 0, 1, c.r, c.g, c.b]),
                MODE_BREATHING => self.send(0x0F, 0x02, &[0, led, 2, 1, 0, 1, c.r, c.g, c.b]),
                MODE_SPECTRUM => self.send(0x0F, 0x02, &[0, led, 3, 0, 0, 0]),
                MODE_WAVE => self.send(0x0F, 0x02, &[0, led, 4, 1, 0x28, 0]),
                _ => self.send(0x0F, 0x02, &[0, led, 0, 0, 0, 0]),
            },
            _ => match mode.value {
                MODE_STATIC => self.send(0x03, 0x0A, &[6, c.r, c.g, c.b]),
                MODE_BREATHING => self.send(0x03, 0x0A, &[3, 1, c.r, c.g, c.b, 0, 0, 0]),
                MODE_SPECTRUM => self.send(0x03, 0x0A, &[4]),
                MODE_WAVE => self.send(0x03, 0x0A, &[1, 1]),
                _ => self.send(0x03, 0x0A, &[0]),
            },
        }
    }

    fn sizes_changed(&mut self, zones: &[Zone]) -> Result<()> {
        if self.device.matrix != Matrix::Argb {
            return Ok(());
        }
        for (size, zone) in self.channels.iter_mut().zip(zones) {
            *size = zone.leds_count;
        }
        self.write_sizes()
    }

    fn keepalive(&mut self) -> Result<()> {
        // A device mode query keeps the direct lighting of the Blade 14 active.
        self.send_sized(0x00, 0x84, 0x02, &[])
    }
}

fn open_device(
    dev: &HidDeviceInfo,
    device: &'static Device,
    handle: Box<dyn HidDeviceHandle>,
    argb: Option<Box<dyn HidDeviceHandle>>,
) -> Result<PeripheralController> {
    let zones: Vec<Zone> = device
        .zones
        .iter()
        .map(|&(name, zone_type, leds)| {
            if device.matrix == Matrix::Argb {
                Zone {
                    name: name.to_string(),
                    zone_type,
                    leds_count: 40,
                    leds_min: 0,
                    leds_max: leds,
                }
            } else {
                fixed_zone(name, zone_type, leds)
            }
        })
        .collect();
    let mut protocol = RazerProtocol {
        device,
        handle,
        argb,
        restore_brightness: true,
        channels: [40; ARGB_CHANNELS],
    };

    // A reply with a final status proves the Razer protocol. A mouse that sleeps
    // answers with a timeout status, so the status itself is not important.
    let (status, version) = protocol.query(0x00, 0x81, 0x02)?;

    match device.matrix {
        Matrix::Argb => protocol.write_sizes()?,
        _ => protocol.start_software_mode()?,
    }

    let effect = |name, value, color| {
        if matches!(device.matrix, Matrix::PerLed(_)) {
            Mode::hardware_effect(name, value, color)
        } else {
            dimmable_effect(name, value, color)
        }
    };
    let mut modes = vec![
        Mode::direct(0),
        Mode::hardware_effect("Off", MODE_OFF, false),
        effect("Static", MODE_STATIC, true),
    ];
    if device.effects & BREATHING != 0 {
        modes.push(effect("Breathing", MODE_BREATHING, true));
    }
    modes.push(effect("Spectrum Cycle", MODE_SPECTRUM, false));
    if device.effects & WAVE != 0 {
        modes.push(effect("Wave", MODE_WAVE, false));
    }

    let hub = device.matrix == Matrix::Argb;
    let mut info = device_info(
        "razer-chroma",
        "Razer",
        device.model,
        if hub {
            "Razer 6-Channel USB ARGB Hub"
        } else {
            "Razer Chroma USB device"
        },
        if hub {
            DeviceType::LedStrip
        } else {
            DeviceType::Peripheral
        },
        dev,
    );
    if status == 0x02 {
        info.firmware = format!("v{}.{}", version[0], version[1]);
    }
    let ctrl = PeripheralController::new(info, zones, modes, Box::new(protocol));
    // Blade 14 (2021 and 2022): the firmware stops the direct lighting when it is idle.
    Ok(if matches!(device.pid, 0x0270 | 0x028C) {
        ctrl.with_keepalive(Duration::from_millis(2500))
    } else {
        ctrl
    })
}

struct KrakenV3Protocol {
    handle: Box<dyn HidDeviceHandle>,
    direct: bool,
}

impl KrakenV3Protocol {
    fn send(&mut self, args: &[u8]) -> Result<()> {
        let mut report = [0u8; 15];
        report[0] = 0x40;
        report[1..=args.len()].copy_from_slice(args);
        self.handle.write(&report).map(|_| ())
    }
}

impl Protocol for KrakenV3Protocol {
    fn reacquire(&mut self) -> Result<()> {
        self.direct = false;
        Ok(())
    }

    fn write_frame(&mut self, colors: &[Rgb]) -> Result<()> {
        if !self.direct {
            self.send(&[0x01, 0x00, 0x0F, 0x08])?;
            self.send(&[0x02, 0x00, 0x00, 0xFF])?;
            self.direct = true;
        }
        let mut args = vec![0x03, 0x00];
        args.extend(rgb_bytes(colors));
        self.send(&args)
    }

    fn set_effect(&mut self, mode: &Mode, c: Rgb, brightness: u8) -> Result<()> {
        self.direct = false;
        if mode.value == MODE_WAVE {
            self.send(&[0x01, 0x00, 0x0F, 0x03])?;
        } else {
            self.send(&[0x01, 0x01, 0x00, 0x01, 0x01, c.r, c.g, c.b])?;
        }
        let value = (u16::from(brightness) * 255 / 100) as u8;
        self.send(&[0x02, 0x00, 0x00, value])
    }
}

fn open_kraken_v3(
    dev: &HidDeviceInfo,
    model: &str,
    leds: &[&str],
    handle: Box<dyn HidDeviceHandle>,
) -> PeripheralController {
    PeripheralController::new(
        device_info(
            "razer-chroma",
            "Razer",
            model,
            "Razer Chroma USB headset",
            DeviceType::Peripheral,
            dev,
        ),
        leds.iter()
            .map(|name| fixed_zone(name, ZoneType::Single, 1))
            .collect(),
        vec![
            Mode::direct(0),
            dimmable_effect("Breathing", MODE_BREATHING, true),
            dimmable_effect("Wave", MODE_WAVE, false),
        ],
        Box::new(KrakenV3Protocol {
            handle,
            direct: false,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::peripheral::test_util::{
        assert_reacquire_sends_the_mode_again, hid_info, padded,
    };
    use crate::transport::{MockHidHandle, MockHidTransport};
    use std::collections::HashSet;

    const RED: Rgb = Rgb::new(255, 0, 0);

    /// 91-byte report with the given header and arguments.
    fn report(tx: u8, size: u8, class: u8, command: u8, args: &[u8]) -> Vec<u8> {
        let mut r = padded(&[0, 0, tx, 0, 0, 0, size, class, command], 9);
        r.extend(args);
        r.resize(91, 0);
        r[89] = size ^ class ^ command ^ args.iter().fold(0, |a, b| a ^ b);
        r
    }

    fn firmware_reply(tx: u8, status: u8) -> Vec<u8> {
        let mut r = report(tx, 2, 0x00, 0x81, &[1, 5]);
        r[1] = status;
        r
    }

    /// Open a device and forget the reports of the detection.
    fn open(pid: u16) -> (Box<dyn RgbController>, MockHidHandle) {
        let device = find_device(pid).unwrap();
        let f = device.filters[0];
        let dev = hid_info(
            "/dev/hidraw1",
            (RAZER_VID, pid),
            f.interface.unwrap_or(0),
            f.usage_page.unwrap_or(0),
            f.usage.unwrap_or(0),
        );
        let handle = MockHidHandle::new();
        handle.push_feature_response(firmware_reply(device.transaction, 2));
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle.clone());
        assert!(RazerChromaDriver.matches(&dev));
        let ctrl = RazerChromaDriver.open(&dev, &tr).unwrap();
        assert_eq!(ctrl.info().firmware, "v1.5");
        handle.state.lock().unwrap().feature_writes.clear();
        (ctrl, handle)
    }

    fn repeat_red(head: &[u8], leds: usize) -> Vec<u8> {
        let mut args = head.to_vec();
        args.extend([255, 0, 0].repeat(leds));
        args
    }

    #[test]
    fn firmware_query_has_the_exact_bytes() {
        let mut expected = vec![0u8; 91];
        expected[2] = 0x1F;
        expected[6] = 0x02;
        expected[8] = 0x81;
        expected[89] = 0x83;
        assert_eq!(build_report(0x1F, 0x00, 0x81, 0x02, &[]), expected);
    }

    #[test]
    fn device_without_a_reply_gets_no_lighting_report() {
        let dev = hid_info("/dev/hidraw1", (RAZER_VID, 0x0241), 2, 1, 2);
        let handle = MockHidHandle::new();
        // Wrong transaction ID, wrong command, and a busy status.
        handle.push_feature_response(firmware_reply(0x3F, 2));
        handle.push_feature_response(report(0x1F, 2, 0x00, 0x82, &[]));
        handle.push_feature_response(firmware_reply(0x1F, 1));
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle.clone());
        assert!(RazerChromaDriver.open(&dev, &tr).is_err());
        let query = report(0x1F, 2, 0x00, 0x81, &[]);
        assert_eq!(handle.recorded_feature_writes(), vec![query; 3]);
        assert!(handle.recorded_writes().is_empty());
    }

    #[test]
    fn sleeping_mouse_is_accepted_without_a_firmware_version() {
        let dev = hid_info("/dev/hidraw1", (RAZER_VID, 0x0084), 0, 1, 2);
        let tx = find_device(0x0084).unwrap().transaction;
        let handle = MockHidHandle::new();
        handle.push_feature_response(firmware_reply(tx, 4));
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle);
        let ctrl = RazerChromaDriver.open(&dev, &tr).unwrap();
        assert_eq!(ctrl.info().firmware, "");
    }

    #[test]
    fn extended_matrix_keyboard_frame() {
        // BlackWidow 2019: 6 rows of 22 LEDs, transaction ID 0x1F.
        let (mut ctrl, handle) = open(0x0241);
        assert_eq!(ctrl.total_leds(), 132);
        ctrl.set_all_leds(&[RED; 132]).unwrap();
        let mut expected = vec![report(0x1F, 3, 0x0F, 0x04, &[0, 5, 255])];
        for row in 0..6 {
            let args = repeat_red(&[0, 0, row, 0, 21], 22);
            expected.push(report(0x1F, 71, 0x0F, 0x03, &args));
        }
        expected.push(report(0x1F, 0x0C, 0x0F, 0x02, &[0, 0, 8]));
        assert_eq!(handle.recorded_feature_writes(), expected);
    }

    #[test]
    fn standard_matrix_keyboard_frame() {
        // BlackWidow Chroma: 6 rows of 22 LEDs, transaction ID 0x3F.
        let (mut ctrl, handle) = open(0x0203);
        ctrl.set_all_leds(&[RED; 132]).unwrap();
        let mut expected = vec![report(0x3F, 3, 0x03, 0x03, &[0, 5, 255])];
        for row in 0..6 {
            let args = repeat_red(&[0xFF, row, 0, 21], 22);
            expected.push(report(0x3F, 70, 0x03, 0x0B, &args));
        }
        expected.push(report(0x3F, 2, 0x03, 0x0A, &[5, 0]));
        assert_eq!(handle.recorded_feature_writes(), expected);
    }

    #[test]
    fn linear_matrix_mousemat_frame() {
        // Firefly: one row of 15 LEDs.
        let (mut ctrl, handle) = open(0x0C00);
        ctrl.set_all_leds(&[RED; 15]).unwrap();
        assert_eq!(
            handle.recorded_feature_writes(),
            [
                report(0x3F, 3, 0x03, 0x03, &[0, 5, 255]),
                report(0x3F, 0x32, 0x03, 0x0C, &repeat_red(&[0, 14], 15)),
                report(0x3F, 2, 0x03, 0x0A, &[5, 0]),
            ]
        );
    }

    #[test]
    fn per_led_mouse_writes_each_led_id() {
        let (mut ctrl, handle) = open(0x0043);
        assert_eq!(ctrl.zones()[0].name, "Logo");
        ctrl.set_all_leds(&[RED, Rgb::new(0, 0, 255)]).unwrap();
        let breathing = ctrl.find_mode("Breathing").unwrap();
        ctrl.set_mode(breathing, Some(RED), None).unwrap();
        assert_eq!(
            handle.recorded_feature_writes(),
            [
                report(0x1F, 5, 0x03, 0x01, &[0, 4, 255, 0, 0]),
                report(0x1F, 5, 0x03, 0x01, &[0, 1, 0, 0, 255]),
                report(0x1F, 3, 0x03, 0x02, &[0, 4, 0]),
                report(0x1F, 3, 0x03, 0x02, &[0, 1, 0]),
                report(0x1F, 5, 0x03, 0x01, &[0, 4, 255, 0, 0]),
                report(0x1F, 5, 0x03, 0x01, &[0, 1, 255, 0, 0]),
                report(0x1F, 3, 0x03, 0x02, &[0, 4, 2]),
                report(0x1F, 3, 0x03, 0x02, &[0, 1, 2]),
            ]
        );
    }

    #[test]
    fn orbweaver_rows_have_an_offset() {
        let (mut ctrl, handle) = open(0x0207);
        ctrl.set_all_leds(&[RED; 20]).unwrap();
        let w = handle.recorded_feature_writes();
        assert_eq!(w.len(), 6);
        let row = repeat_red(&[0xFF, 1, 1, 5], 5);
        assert_eq!(w[1], report(0x3F, 19, 0x03, 0x0B, &row));
        let mut last = repeat_red(&[0xFF, 4, 1, 6], 1);
        last.extend([0, 0, 0]);
        last.extend([255, 0, 0].repeat(4));
        assert_eq!(w[4], report(0x3F, 22, 0x03, 0x0B, &last));
    }

    #[test]
    fn extended_effects_and_brightness() {
        let (mut ctrl, handle) = open(0x0241);
        for (name, color) in [
            ("Off", None),
            ("Static", Some(RED)),
            ("Breathing", Some(RED)),
            ("Spectrum Cycle", None),
        ] {
            let mode = ctrl.find_mode(name).unwrap();
            ctrl.set_mode(mode, color, Some(50)).unwrap();
        }
        ctrl.set_zone_leds(0, &[RED]).unwrap();
        let w = handle.recorded_feature_writes();
        assert_eq!(w[0], report(0x1F, 3, 0x0F, 0x04, &[0, 5, 127]));
        assert_eq!(w[1], report(0x1F, 6, 0x0F, 0x02, &[0, 5, 0]));
        // The caller scaled this color, so the brightness is 100%.
        assert_eq!(w[2], report(0x1F, 3, 0x0F, 0x04, &[0, 5, 255]));
        assert_eq!(
            w[3],
            report(0x1F, 9, 0x0F, 0x02, &[0, 5, 1, 0, 0, 1, 255, 0, 0])
        );
        assert_eq!(
            w[5],
            report(0x1F, 9, 0x0F, 0x02, &[0, 5, 2, 1, 0, 1, 255, 0, 0])
        );
        assert_eq!(w[6], report(0x1F, 3, 0x0F, 0x04, &[0, 5, 127]));
        assert_eq!(w[7], report(0x1F, 6, 0x0F, 0x02, &[0, 5, 3]));
        // The direct frame restores the full brightness first.
        assert_eq!(w[8], report(0x1F, 3, 0x0F, 0x04, &[0, 5, 255]));
    }

    #[test]
    fn standard_effects() {
        let (mut ctrl, handle) = open(0x0203);
        for (name, args) in [
            ("Off", &[0u8][..]),
            ("Static", &[6, 255, 0, 0]),
            ("Breathing", &[3, 1, 255, 0, 0, 0, 0, 0]),
            ("Spectrum Cycle", &[4]),
            ("Wave", &[1, 1]),
        ] {
            let mode = ctrl.find_mode(name).unwrap();
            ctrl.set_mode(mode, Some(RED), None).unwrap();
            assert_eq!(
                *handle.recorded_feature_writes().last().unwrap(),
                report(0x3F, args.len() as u8, 0x03, 0x0A, args),
                "{name}"
            );
        }
    }

    #[test]
    fn deathadder_essential_v2_has_a_brightness_maximum_of_100() {
        let (mut ctrl, handle) = open(0x0098);
        ctrl.set_all_leds(&[RED]).unwrap();
        assert_eq!(handle.recorded_feature_writes()[0][11], 100);
    }

    #[test]
    fn leviathan_v2_uses_report_id_7() {
        let (mut ctrl, handle) = open(0x0532);
        ctrl.set_all_leds(&[RED]).unwrap();
        assert!(handle.recorded_feature_writes().iter().all(|r| r[0] == 7));
    }

    fn argb_hub() -> (
        MockHidTransport,
        HidDeviceInfo,
        MockHidHandle,
        MockHidHandle,
    ) {
        let control = MockHidHandle::new();
        let frames = MockHidHandle::new();
        let ids = (RAZER_VID, RAZER_CHROMA_ARGB_PID);
        let dev = hid_info("/dev/hidraw1", ids, 0, 0, 0);
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), control.clone());
        tr.add_device(hid_info("/dev/hidraw2", ids, 1, 0, 0), frames.clone());
        (tr, dev, control, frames)
    }

    #[test]
    fn argb_hub_uses_two_interfaces() {
        let (tr, dev, control, frames) = argb_hub();
        control.push_feature_response(firmware_reply(0x3F, 2));
        let second = tr.enumerate().unwrap()[1].clone();
        assert!(!RazerChromaDriver.matches(&second));
        let mut ctrl = RazerChromaDriver.open(&dev, &tr).unwrap();
        ctrl.resize_zone(0, 2).unwrap();
        ctrl.resize_zone(1, 0).unwrap();
        ctrl.set_all_leds(&[RED; 162]).unwrap();

        let sizes = [
            6, 0x19, 40, 0x19, 40, 0x19, 40, 0x19, 40, 0x19, 40, 0x19, 40,
        ];
        let mut small = sizes;
        small[2] = 2;
        let mut empty = small;
        empty[3..5].copy_from_slice(&[2, 0]);
        let mut expected = vec![
            report(0x3F, 2, 0x00, 0x81, &[]),
            report(0x3F, 13, 0x0F, 0x08, &sizes),
            report(0x3F, 13, 0x0F, 0x08, &small),
            report(0x3F, 13, 0x0F, 0x08, &empty),
        ];
        for led in 0x1A..=0x1F {
            expected.push(report(0x3F, 3, 0x0F, 0x04, &[0, led, 255]));
        }
        assert_eq!(control.recorded_feature_writes(), expected);

        let expected: Vec<Vec<u8>> = [2usize, 0, 40, 40, 40, 40]
            .iter()
            .enumerate()
            .map(|(i, &leds)| {
                let ch = i as u8;
                let id = if ch == 5 { 0x84 } else { 0x04 };
                padded(&repeat_red(&[0, id, ch, ch, 0, 79], leds), 321)
            })
            .collect();
        assert_eq!(frames.recorded_feature_writes(), expected);
        assert!(control.recorded_writes().is_empty() && frames.recorded_writes().is_empty());
    }

    #[test]
    fn argb_hub_without_its_second_interface_gets_no_packet() {
        let (_, dev, control, _) = argb_hub();
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), control.clone());
        assert!(RazerChromaDriver.open(&dev, &tr).is_err());
        assert!(control.recorded_feature_writes().is_empty());
    }

    #[test]
    fn kraken_v3_uses_output_reports() {
        let dev = hid_info("/dev/hidraw1", (RAZER_VID, 0x0549), 3, 0x0C, 1);
        assert!(RazerChromaDriver.matches(&dev));
        let handle = MockHidHandle::new();
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle.clone());
        let mut ctrl = RazerChromaDriver.open(&dev, &tr).unwrap();
        ctrl.set_all_leds(&[RED]).unwrap();
        ctrl.set_mode(1, Some(RED), None).unwrap();
        ctrl.set_mode(2, None, Some(50)).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                padded(&[0x40, 1, 0, 0x0F, 8], 15),
                padded(&[0x40, 2, 0, 0, 255], 15),
                padded(&[0x40, 3, 0, 255, 0, 0], 15),
                padded(&[0x40, 1, 1, 0, 1, 1, 255, 0, 0], 15),
                padded(&[0x40, 2, 0, 0, 255], 15),
                padded(&[0x40, 1, 0, 0x0F, 3], 15),
                padded(&[0x40, 2, 0, 0, 127], 15),
            ]
        );
    }

    #[test]
    fn other_interfaces_do_not_match() {
        for (interface, page, usage) in [(0, 1, 6), (1, 1, 2), (2, 1, 6)] {
            let dev = hid_info("/dev/hidraw1", (RAZER_VID, 0x0241), interface, page, usage);
            assert!(!RazerChromaDriver.matches(&dev));
        }
    }

    #[test]
    fn only_one_collection_of_a_device_opens() {
        let first = hid_info("a", (RAZER_VID, 0x0287), 3, 1, 0);
        let second = hid_info("b", (RAZER_VID, 0x0287), 3, 0x0C, 1);
        let mut tr = MockHidTransport::new();
        for dev in [&second, &first] {
            let handle = MockHidHandle::new();
            handle.push_feature_response(firmware_reply(0x1F, 2));
            tr.add_device(dev.clone(), handle);
        }
        assert!(RazerChromaDriver.open(&second, &tr).is_err());
        assert!(RazerChromaDriver.open(&first, &tr).is_ok());
    }

    #[test]
    fn device_table_is_consistent() {
        let mut pids = HashSet::new();
        for d in DEVICES {
            assert!(pids.insert(d.pid), "{:04x}", d.pid);
            assert!(!d.filters.is_empty(), "{}", d.model);
            let leds: usize = d.zones.iter().map(|z| z.2).sum();
            match d.matrix {
                Matrix::PerLed(ids) => assert_eq!(leds, ids.len(), "{}", d.model),
                Matrix::Linear => assert!(d.rows == 1 && d.cols <= 26, "{}", d.model),
                Matrix::Argb => assert_eq!(leds, ARGB_CHANNELS * ARGB_CHANNEL_LEDS),
                _ => {
                    assert!(d.cols <= 25, "{}", d.model);
                    assert!(leds <= d.rows * d.cols, "{}", d.model);
                }
            }
        }
    }

    #[test]
    fn reacquire_starts_the_software_mode_and_restores_the_brightness() {
        let (mut ctrl, handle) = open(0x0F26);
        ctrl.set_all_leds(&[RED; 10]).unwrap();
        handle.state.lock().unwrap().feature_writes.clear();
        ctrl.reacquire().unwrap();
        ctrl.set_all_leds(&[RED; 10]).unwrap();
        let writes = handle.recorded_feature_writes();
        assert_eq!(writes[0], report(0x1F, 2, 0x00, 0x04, &[3, 0]));
        assert_eq!(writes[1], report(0x1F, 3, 0x0F, 0x04, &[0, LED_ZERO, 255]));
    }

    #[test]
    fn reacquire_sends_the_direct_mode_of_the_kraken_v3_again() {
        let dev = hid_info("/dev/hidraw1", (RAZER_VID, 0x0549), 3, 0x0C, 1);
        let handle = MockHidHandle::new();
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle.clone());
        let mut ctrl = RazerChromaDriver.open(&dev, &tr).unwrap();
        assert_reacquire_sends_the_mode_again(ctrl.as_mut(), &|| handle.recorded_writes());
    }
}
