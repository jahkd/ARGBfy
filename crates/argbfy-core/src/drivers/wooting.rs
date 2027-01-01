//! Wooting keyboard USB HID driver.
//!
//! The firmware generation selects the protocol:
//!
//! * V1: USB vendor `03EB`, usage page `0x1337`. PWM registers in 129-byte reports.
//! * V2: USB vendor `31E3`, usage page `0x1337`. One 257-byte RGB565 report.
//! * V3: USB vendor `31E3`, usage page `0xFF55`. One 2046-byte RGB565 report.
//!
//! All generations use a color grid of 6 rows and 21 columns. Smaller keyboards
//! use a part of the grid.

use crate::color::Rgb;
use crate::controller::{ControllerError, DeviceType, Mode, Result, RgbController, ZoneType};
use crate::drivers::peripheral::{device_info, fixed_zone, PeripheralController, Protocol};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};
use std::time::Duration;

const VID_V1: u16 = 0x03EB;
const VID: u16 = 0x31E3;
const USAGE_PAGE_V1_V2: u16 = 0x1337;
const USAGE_PAGE_V3: u16 = 0xFF55;

const GRID_COLUMNS: usize = 21;
const GRID_CELLS: usize = 6 * GRID_COLUMNS;

/// Key position without an LED.
const NA: u8 = 0xFF;

const KEYS_FULL: &[u8] = &[
    0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, //
    21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, //
    42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, //
    63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 80, 81, 82, //
    84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 97, 99, 101, 102, 103, 104, //
    105, 106, 107, 111, 115, 116, 117, 118, 119, 120, 121, 123, 124,
];
const KEYS_TKL: &[u8] = &[
    0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, //
    21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, //
    42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, //
    63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, //
    84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 97, 99, //
    105, 106, 107, 111, 115, 116, 117, 118, 119, 120, 121,
];
const KEYS_80HE: &[u8] = &[
    0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15, 16, //
    21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, //
    42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 56, 57, 58, //
    63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 77, //
    84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 97, 98, 99, //
    105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 119, 120, 121,
];
const KEYS_60: &[u8] = &[
    21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, //
    42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, //
    63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, //
    84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 97, //
    105, 106, 107, 109, 110, 111, 112, 113, 115, 116, 117, 118,
];
const KEYS_UWU: &[u8] = &[
    0, 2, 4, 6, 21, 27, 42, 43, 45, 47, 48, 63, 69, 85, 86, 88, 89,
];

/// V1: PWM channel number of each grid cell.
#[rustfmt::skip]
const V1_CHANNELS: [u8; GRID_CELLS] = [
     0, NA, 11, 12, 23, 24, 36, 47, 85, 84, 49, 48, 59, 61, 73, 81, 80, 113, 114, 115, 116,
     2,  1, 14, 13, 26, 25, 35, 38, 37, 87, 86, 95, 51, 63, 75, 72, 74,  96,  97,  98,  99,
     3,  4, 15, 16, 27, 28, 39, 42, 40, 88, 89, 52, 53, 71, 76, 83, 77, 102, 103, 104, 100,
     5,  6, 17, 18, 29, 30, 41, 46, 44, 90, 93, 54, 57, 65, NA, NA, NA, 105, 106, 107,  NA,
     9,  8, 19, 20, 31, 34, 32, 45, 43, 91, 92, 55, NA, 66, NA, 78, NA, 108, 109, 110, 101,
    10, 22, 21, NA, NA, NA, 33, NA, NA, NA, 94, 58, 67, 68, 70, 79, 82,  NA, 111, 112,  NA,
];
const V1_BUFFER_LEN: usize = 96;
const V1_CHANNELS_PER_BUFFER: usize = 24;

struct Model {
    vid: u16,
    pid: u16,
    name: &'static str,
    keys: &'static [u8],
}

const fn m(vid: u16, pid: u16, name: &'static str, keys: &'static [u8]) -> Model {
    Model {
        vid,
        pid,
        name,
        keys,
    }
}

/// The last digit of the product ID shows the gamepad emulation of the keyboard.
#[rustfmt::skip]
const MODELS: &[Model] = &[
    m(VID_V1, 0xFF01, "Wooting One (Legacy)", KEYS_TKL),
    m(VID_V1, 0xFF02, "Wooting Two (Legacy)", KEYS_FULL),
    m(VID, 0x1100, "Wooting One (XInput)", KEYS_TKL),
    m(VID, 0x1101, "Wooting One (DInput)", KEYS_TKL),
    m(VID, 0x1102, "Wooting One (No Gamepad)", KEYS_TKL),
    m(VID, 0x1200, "Wooting Two (XInput)", KEYS_FULL),
    m(VID, 0x1201, "Wooting Two (DInput)", KEYS_FULL),
    m(VID, 0x1202, "Wooting Two (No Gamepad)", KEYS_FULL),
    m(VID, 0x1210, "Wooting Two Lekker Edition (XInput)", KEYS_FULL),
    m(VID, 0x1211, "Wooting Two Lekker Edition (DInput)", KEYS_FULL),
    m(VID, 0x1212, "Wooting Two Lekker Edition (No Gamepad)", KEYS_FULL),
    m(VID, 0x1220, "Wooting Two HE (XInput)", KEYS_FULL),
    m(VID, 0x1221, "Wooting Two HE (DInput)", KEYS_FULL),
    m(VID, 0x1222, "Wooting Two HE (No Gamepad)", KEYS_FULL),
    m(VID, 0x1230, "Wooting Two HE (ARM) (XInput)", KEYS_FULL),
    m(VID, 0x1231, "Wooting Two HE (ARM) (DInput)", KEYS_FULL),
    m(VID, 0x1232, "Wooting Two HE (ARM) (No Gamepad)", KEYS_FULL),
    m(VID, 0x1300, "Wooting 60HE (XInput)", KEYS_60),
    m(VID, 0x1301, "Wooting 60HE (DInput)", KEYS_60),
    m(VID, 0x1302, "Wooting 60HE (No Gamepad)", KEYS_60),
    m(VID, 0x1310, "Wooting 60HE (ARM) (XInput)", KEYS_60),
    m(VID, 0x1311, "Wooting 60HE (ARM) (DInput)", KEYS_60),
    m(VID, 0x1312, "Wooting 60HE (ARM) (No Gamepad)", KEYS_60),
    m(VID, 0x1320, "Wooting 60HE+ (XInput)", KEYS_60),
    m(VID, 0x1321, "Wooting 60HE+ (DInput)", KEYS_60),
    m(VID, 0x1322, "Wooting 60HE+ (No Gamepad)", KEYS_60),
    m(VID, 0x1340, "Wooting 60HEv2 (XInput)", KEYS_60),
    m(VID, 0x1341, "Wooting 60HEv2 (DInput)", KEYS_60),
    m(VID, 0x1342, "Wooting 60HEv2 (No Gamepad)", KEYS_60),
    m(VID, 0x1400, "Wooting 80HE (XInput)", KEYS_80HE),
    m(VID, 0x1401, "Wooting 80HE (DInput)", KEYS_80HE),
    m(VID, 0x1402, "Wooting 80HE (No Gamepad)", KEYS_80HE),
    m(VID, 0x1510, "Wooting UwU RGB (XInput)", KEYS_UWU),
    m(VID, 0x1511, "Wooting UwU RGB (DInput)", KEYS_UWU),
    m(VID, 0x1512, "Wooting UwU RGB (No Gamepad)", KEYS_UWU),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Generation {
    V1,
    V2,
    V3,
}

fn generation(dev: &HidDeviceInfo) -> Option<Generation> {
    match (dev.vendor_id, dev.usage_page) {
        (VID_V1, USAGE_PAGE_V1_V2) => Some(Generation::V1),
        (VID, USAGE_PAGE_V1_V2) => Some(Generation::V2),
        (VID, USAGE_PAGE_V3) => Some(Generation::V3),
        _ => None,
    }
}

fn find_model(dev: &HidDeviceInfo) -> Option<&'static Model> {
    MODELS
        .iter()
        .find(|m| m.vid == dev.vendor_id && m.pid == dev.product_id)
}

pub struct WootingDriver;

impl HidDriverPlugin for WootingDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "wooting",
            vendor: "Wooting",
            protocol: "Wooting HID color reports (V1, V2, and V3 firmware)",
            devices: MODELS
                .iter()
                .map(|m| SupportedDevice {
                    vendor: "Wooting",
                    model: m.name,
                    vendor_id: m.vid,
                    product_id: m.pid,
                })
                .collect(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        find_model(dev).is_some() && generation(dev).is_some()
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let (Some(model), Some(generation)) = (find_model(dev), generation(dev)) else {
            return Err(ControllerError::Protocol(format!(
                "usage page {:04x} is not a Wooting lighting interface",
                dev.usage_page
            )));
        };
        let mut handle = transport.open_path(&dev.path)?;
        start_software_lighting(handle.as_mut(), generation)?;
        let info = device_info(
            "wooting",
            "Wooting",
            model.name,
            "Wooting USB HID keyboard",
            DeviceType::Peripheral,
            dev,
        );
        Ok(Box::new(PeripheralController::new(
            info,
            vec![fixed_zone("Keyboard", ZoneType::Matrix, model.keys.len())],
            vec![Mode::direct(0)],
            Box::new(WootingProtocol {
                handle,
                generation,
                keys: model.keys,
            }),
        )))
    }
}

fn start_software_lighting(handle: &mut dyn HidDeviceHandle, generation: Generation) -> Result<()> {
    let init = handle.send_feature_report(&[0x00, 0xD0, 0xDA, 0x21, 0, 0, 0, 0]);
    // V3 firmware can reject this report. It accepts the colors without it.
    if generation != Generation::V3 {
        init?;
    }
    std::thread::sleep(Duration::from_millis(50));
    Ok(())
}

struct WootingProtocol {
    handle: Box<dyn HidDeviceHandle>,
    generation: Generation,
    /// Grid cell of each LED.
    keys: &'static [u8],
}

fn rgb565(c: Rgb) -> [u8; 2] {
    let value = (u16::from(c.r & 0xF8) << 8) | (u16::from(c.g & 0xFC) << 3) | (u16::from(c.b) >> 3);
    value.to_le_bytes()
}

/// CRC-16 with polynomial 0x1021 and start value 0.
fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |mut crc, &b| {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
        crc
    })
}

impl WootingProtocol {
    fn write_rgb565(&mut self, head: [u8; 4], len: usize, grid: &[Rgb]) -> Result<()> {
        let mut report = vec![0u8; len];
        report[..4].copy_from_slice(&head);
        for (i, &c) in grid.iter().enumerate() {
            report[4 + i * 2..6 + i * 2].copy_from_slice(&rgb565(c));
        }
        self.handle.write(&report).map(|_| ())
    }

    fn write_v1(&mut self, grid: &[Rgb]) -> Result<()> {
        let mut buffers = [[0u8; V1_BUFFER_LEN + 48]; 5];
        for (&channel, c) in V1_CHANNELS.iter().zip(grid) {
            if channel == NA {
                continue;
            }
            let buffer = &mut buffers[usize::from(channel) / V1_CHANNELS_PER_BUFFER];
            let index = usize::from(channel) % V1_CHANNELS_PER_BUFFER;
            // Each group of 12 channels uses 48 registers: 6 LEDs at offset 0
            // and 6 LEDs at offset 8, with 16 registers between the colors.
            let register = index / 12 * 48 + index % 12 + if index % 12 >= 6 { 2 } else { 0 };
            buffer[register] = c.r;
            buffer[register + 0x10] = c.g;
            buffer[register + 0x20] = c.b;
        }
        // The Wooting One has two LED controllers. The Wooting Two has three.
        let parts = if self.keys.len() == KEYS_FULL.len() {
            5
        } else {
            4
        };
        for (part, buffer) in buffers[..parts].iter().enumerate() {
            let mut report = [0u8; 129];
            report[1..4].copy_from_slice(&[0xD0, 0xDA, 0x0B]);
            report[4] = part as u8 / 2;
            report[5] = if part % 2 == 1 {
                V1_BUFFER_LEN as u8
            } else {
                0
            };
            report[6..6 + V1_BUFFER_LEN].copy_from_slice(&buffer[..V1_BUFFER_LEN]);
            let crc = crc16(&report[..127]);
            report[127..].copy_from_slice(&crc.to_le_bytes());
            self.handle.write(&report)?;
        }
        Ok(())
    }
}

impl Protocol for WootingProtocol {
    fn reacquire(&mut self) -> Result<()> {
        start_software_lighting(self.handle.as_mut(), self.generation)
    }

    fn write_frame(&mut self, colors: &[Rgb]) -> Result<()> {
        let mut grid = [Rgb::BLACK; GRID_CELLS];
        for (&cell, &c) in self.keys.iter().zip(colors) {
            grid[usize::from(cell)] = c;
        }
        match self.generation {
            Generation::V1 => self.write_v1(&grid),
            Generation::V2 => self.write_rgb565([0x00, 0xD0, 0xDA, 0x0B], 257, &grid),
            Generation::V3 => self.write_rgb565([0x04, 0xD1, 0xDA, 0x0B], 2046, &grid),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::peripheral::test_util::{hid_info, padded};
    use crate::transport::{MockHidHandle, MockHidTransport};

    fn open(vid: u16, pid: u16, usage_page: u16) -> (Box<dyn RgbController>, MockHidHandle) {
        let dev = hid_info("/dev/hidraw1", (vid, pid), 1, usage_page, 1);
        let handle = MockHidHandle::new();
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle.clone());
        assert!(WootingDriver.matches(&dev));
        let ctrl = WootingDriver.open(&dev, &tr).unwrap();
        assert_eq!(
            handle.recorded_feature_writes(),
            [vec![0x00, 0xD0, 0xDA, 0x21, 0, 0, 0, 0]]
        );
        (ctrl, handle)
    }

    #[test]
    fn v2_sends_one_full_grid_report() {
        let (mut ctrl, handle) = open(VID, 0x1100, 0x1337);
        assert_eq!(ctrl.total_leds(), 89);
        ctrl.set_all_leds(&[Rgb::new(0xF8, 0x04, 0x08); 89])
            .unwrap();
        let mut expected = padded(&[0x00, 0xD0, 0xDA, 0x0B], 257);
        for &cell in KEYS_TKL {
            let i = 4 + usize::from(cell) * 2;
            // 0xF8 << 8 | 0x04 << 3 | 0x08 >> 3 = 0xF821
            expected[i] = 0x21;
            expected[i + 1] = 0xF8;
        }
        assert_eq!(handle.recorded_writes(), [expected]);
    }

    #[test]
    fn v3_sends_one_report_with_id_4() {
        let (mut ctrl, handle) = open(VID, 0x1300, 0xFF55);
        assert_eq!(ctrl.total_leds(), 67);
        ctrl.set_zone_leds(0, &[Rgb::new(255, 0, 0)]).unwrap();
        let mut expected = padded(&[0x04, 0xD1, 0xDA, 0x0B], 2046);
        // The first key of the 60HE is at row 1, column 0.
        expected[4 + 21 * 2 + 1] = 0xF8;
        assert_eq!(handle.recorded_writes(), [expected]);
    }

    #[test]
    fn v1_writes_pwm_registers_with_a_crc() {
        let (mut ctrl, handle) = open(VID_V1, 0xFF02, 0x1337);
        let mut colors = vec![Rgb::BLACK; KEYS_FULL.len()];
        // Channel 0 is in part 0. Grid cell 4 (channel 23) is the last one there.
        colors[0] = Rgb::new(1, 2, 3);
        colors[3] = Rgb::new(4, 5, 6);
        // Grid cell 20 (channel 116) is in part 4, register 0x3A.
        colors[19] = Rgb::new(7, 8, 9);
        ctrl.set_all_leds(&colors).unwrap();
        let w = handle.recorded_writes();
        assert_eq!(w.len(), 5);
        let heads: Vec<&[u8]> = w.iter().map(|r| &r[..6]).collect();
        assert_eq!(
            heads,
            [
                [0, 0xD0, 0xDA, 0x0B, 0, 0],
                [0, 0xD0, 0xDA, 0x0B, 0, 96],
                [0, 0xD0, 0xDA, 0x0B, 1, 0],
                [0, 0xD0, 0xDA, 0x0B, 1, 96],
                [0, 0xD0, 0xDA, 0x0B, 2, 0],
            ]
        );
        let mut first = padded(&[0, 0xD0, 0xDA, 0x0B, 0, 0], 127);
        first[6] = 1;
        first[6 + 0x10] = 2;
        first[6 + 0x20] = 3;
        first[6 + 0x3D] = 4;
        first[6 + 0x4D] = 5;
        first[6 + 0x5D] = 6;
        let crc = crc16(&first);
        first.extend(crc.to_le_bytes());
        assert_eq!(w[0], first);
        assert_eq!(w[4][6 + 0x3A], 7);
        assert_eq!(w[4][6 + 0x4A], 8);
        assert_eq!(w[4][6 + 0x5A], 9);
    }

    #[test]
    fn crc_matches_the_xmodem_check_value() {
        assert_eq!(crc16(b"123456789"), 0x31C3);
    }

    #[test]
    fn wooting_one_v1_has_four_parts() {
        let (mut ctrl, handle) = open(VID_V1, 0xFF01, 0x1337);
        ctrl.set_all_leds(&[Rgb::WHITE; 89]).unwrap();
        assert_eq!(handle.recorded_writes().len(), 4);
    }

    #[test]
    fn other_usage_pages_do_not_match() {
        for page in [0, 1, 0xFF54] {
            assert!(!WootingDriver.matches(&hid_info("a", (VID, 0x1100), 1, page, 1)));
        }
        assert!(!WootingDriver.matches(&hid_info("a", (VID_V1, 0xFF01), 1, 0xFF55, 1)));
    }

    #[test]
    fn key_maps_are_inside_the_grid() {
        for m in MODELS {
            assert!(m.keys.windows(2).all(|w| w[0] < w[1]), "{}", m.name);
            assert!(usize::from(*m.keys.last().unwrap()) < GRID_CELLS);
        }
        // V1 keys always have a PWM channel.
        for keys in [KEYS_FULL, KEYS_TKL] {
            assert!(keys.iter().all(|&k| V1_CHANNELS[usize::from(k)] != NA));
        }
        assert!(KEYS_TKL.iter().all(|&k| V1_CHANNELS[usize::from(k)] < 96));
    }

    #[test]
    fn reacquire_starts_the_software_lighting_again() {
        let model = MODELS.iter().find(|m| m.vid == 0x31E3).unwrap();
        let (mut ctrl, handle) = open(model.vid, model.pid, 0x1337);
        ctrl.reacquire().unwrap();
        assert_eq!(
            handle.recorded_feature_writes(),
            [[0x00, 0xD0, 0xDA, 0x21, 0, 0, 0, 0]; 2]
        );
    }
}
