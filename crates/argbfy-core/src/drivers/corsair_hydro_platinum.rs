//! Corsair Hydro Platinum, Pro XT, and Elite RGB AIO coolers (USB HID).
//!
//! References:
//! - OpenRGB `Controllers/CorsairHydroPlatinumController/CorsairHydroPlatinumController.cpp`
//!   (https://gitlab.com/CalcProgrammer1/OpenRGB)
//! - liquidctl `liquidctl/driver/hydro_platinum.py`
//!   (https://github.com/liquidctl/liquidctl)
//!
//! Frame format (65 bytes, report ID 0x00):
//! `[0x00, 0x3F, (seq << 3) | cmd, data[0..61], crc8]`.
//! The sequence number counts 1..=31 and wraps to 1. The CRC is CRC-8
//! (polynomial 0x07, init 0x00) over bytes 2..64. The device has no
//! hardware effect selection. It shows the colors of the last frame.
//! LED data is in BGR order, 20 LEDs for each frame.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const CORSAIR_VID: u16 = 0x1B1C;
const PACKET_LEN: usize = 65;
const WRITE_PREFIX: u8 = 0x3F;
const PUMP_LEDS: usize = 16;
const MAX_FAN_LEDS: usize = 32;
const LEDS_PER_FRAME: usize = 20;
const READ_TIMEOUT_MS: i32 = 100;
const PACKET_DELAY_MS: u64 = 5;

const CMD_MAGIC_1: u8 = 0b001;
const CMD_MAGIC_2: u8 = 0b010;
const CMD_MAGIC_3: u8 = 0b011;
const CMD_SET_LIGHTING: [u8; 3] = [0b100, 0b101, 0b110];

const MAGIC_1: [u8; 61] = [
    0x01, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F,
    0x7F, 0x7F, 0x7F, 0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0xFF,
    0xFF, 0xFF, 0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
];

const fn magic_index_block(start: u8) -> [u8; 61] {
    let mut out = [0xFFu8; 61];
    let mut i = 0;
    while i < 40 {
        out[i] = start + i as u8;
        i += 1;
    }
    out
}

const MAGIC_2: [u8; 61] = magic_index_block(0x00);
const MAGIC_3: [u8; 61] = magic_index_block(0x28);

/// Fan LED count for each model. Platinum: 2 fans x 4 LEDs. Platinum SE:
/// 2 fans x 16 LEDs. Pro XT and Elite RGB: no RGB fan header.
struct Model {
    pid: u16,
    name: &'static str,
    fan_leds: usize,
}

const MODELS: &[Model] = &[
    Model {
        pid: 0x0C17,
        name: "Hydro H115i Platinum",
        fan_leds: 8,
    },
    Model {
        pid: 0x0C18,
        name: "Hydro H100i Platinum",
        fan_leds: 8,
    },
    Model {
        pid: 0x0C19,
        name: "Hydro H100i Platinum SE",
        fan_leds: 32,
    },
    Model {
        pid: 0x0C20,
        name: "Hydro H100i Pro XT",
        fan_leds: 0,
    },
    Model {
        pid: 0x0C21,
        name: "Hydro H115i Pro XT",
        fan_leds: 0,
    },
    Model {
        pid: 0x0C22,
        name: "Hydro H150i Pro XT",
        fan_leds: 0,
    },
    Model {
        pid: 0x0C29,
        name: "Hydro H60i Pro XT",
        fan_leds: 0,
    },
    Model {
        pid: 0x0C2D,
        name: "Hydro H100i Pro XT v2",
        fan_leds: 0,
    },
    Model {
        pid: 0x0C35,
        name: "iCUE H100i Elite RGB",
        fan_leds: 0,
    },
    Model {
        pid: 0x0C36,
        name: "iCUE H115i Elite RGB",
        fan_leds: 0,
    },
    Model {
        pid: 0x0C37,
        name: "iCUE H150i Elite RGB",
        fan_leds: 0,
    },
    Model {
        pid: 0x0C40,
        name: "iCUE H100i Elite RGB White",
        fan_leds: 0,
    },
    Model {
        pid: 0x0C41,
        name: "iCUE H150i Elite RGB White",
        fan_leds: 0,
    },
];

fn model_for(pid: u16) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.pid == pid)
}

/// CRC-8 with polynomial 0x07 and init 0x00 (SMBus PEC).
pub fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &byte in data {
        crc ^= byte;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
    }
    crc
}

pub struct CorsairHydroPlatinumDriver;

impl HidDriverPlugin for CorsairHydroPlatinumDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "corsair-hydro-platinum",
            vendor: "Corsair",
            protocol: "Corsair Hydro Platinum 65-byte HID frames (0x3F, CRC-8)",
            devices: MODELS
                .iter()
                .map(|m| SupportedDevice {
                    vendor: "Corsair",
                    model: m.name,
                    vendor_id: CORSAIR_VID,
                    product_id: m.pid,
                })
                .collect(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        dev.vendor_id == CORSAIR_VID && model_for(dev.product_id).is_some()
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(CorsairHydroPlatinumController::new(dev, handle)))
    }
}

pub struct CorsairHydroPlatinumController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
    sequence: u8,
    lighting_enabled: bool,
    packet_delay_ms: u64,
}

impl CorsairHydroPlatinumController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Self {
        let model = model_for(dev.product_id);
        let name = model.map(|m| m.name).unwrap_or("Hydro Platinum");
        let fan_leds = model.map(|m| m.fan_leds).unwrap_or(0);
        let mut zones = vec![Zone {
            name: "Pump".to_string(),
            zone_type: ZoneType::Linear,
            leds_count: PUMP_LEDS,
            leds_min: PUMP_LEDS,
            leds_max: PUMP_LEDS,
        }];
        if fan_leds > 0 {
            zones.push(Zone {
                name: "Fans".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: fan_leds,
                leds_min: 0,
                leds_max: MAX_FAN_LEDS,
            });
        }
        let total = zones.iter().map(|z| z.leds_count).sum();
        Self {
            handle,
            info: DeviceInfo {
                driver: "corsair-hydro-platinum".to_string(),
                vendor: "Corsair".to_string(),
                name: format!("Corsair {name}"),
                description: "Corsair AIO liquid cooler with RGB pump head".to_string(),
                device_type: DeviceType::Cooler,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones,
            modes: vec![Mode::direct(0)],
            active_mode: 0,
            leds: vec![Rgb::BLACK; total],
            sequence: 0,
            lighting_enabled: false,
            packet_delay_ms: PACKET_DELAY_MS,
        }
    }

    fn next_sequence(&mut self) -> u8 {
        self.sequence = if self.sequence < 31 {
            self.sequence + 1
        } else {
            1
        };
        self.sequence << 3
    }

    /// Builds one frame. `cmd` goes in the low 3 bits of byte 2.
    fn build_frame(&mut self, cmd: u8, data: &[u8]) -> [u8; PACKET_LEN] {
        let mut pkt = [0u8; PACKET_LEN];
        pkt[1] = WRITE_PREFIX;
        pkt[2] = self.next_sequence() | (cmd & 0x07);
        let n = data.len().min(61);
        pkt[3..3 + n].copy_from_slice(&data[..n]);
        pkt[PACKET_LEN - 1] = crc8(&pkt[2..PACKET_LEN - 1]);
        pkt
    }

    fn send(&mut self, cmd: u8, data: &[u8], read_reply: bool) -> Result<()> {
        let pkt = self.build_frame(cmd, data);
        self.handle.write(&pkt)?;
        if read_reply {
            let mut reply = [0u8; PACKET_LEN];
            let n = self.handle.read_timeout(&mut reply, READ_TIMEOUT_MS)?;
            if n > 3 && self.info.firmware.is_empty() {
                self.info.firmware = format!("{}.{}.{}", reply[2] >> 4, reply[2] & 0x0F, reply[3]);
            }
        }
        if self.packet_delay_ms > 0 {
            // The pump firmware can lock up when frames arrive back to back.
            std::thread::sleep(std::time::Duration::from_millis(self.packet_delay_ms));
        }
        Ok(())
    }

    fn enable_lighting(&mut self) -> Result<()> {
        if self.lighting_enabled {
            return Ok(());
        }
        self.send(CMD_MAGIC_1, &MAGIC_1, true)?;
        self.send(CMD_MAGIC_2, &MAGIC_2, true)?;
        self.send(CMD_MAGIC_3, &MAGIC_3, true)?;
        self.lighting_enabled = true;
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        self.enable_lighting()?;
        let total = self.leds.len();
        let frames = total
            .div_ceil(LEDS_PER_FRAME)
            .clamp(1, CMD_SET_LIGHTING.len());
        for (frame, &cmd) in CMD_SET_LIGHTING.iter().enumerate().take(frames) {
            let start = frame * LEDS_PER_FRAME;
            let end = (start + LEDS_PER_FRAME).min(total);
            let mut data = [0u8; LEDS_PER_FRAME * 3];
            for (i, c) in self.leds[start..end].iter().enumerate() {
                data[i * 3] = c.b;
                data[i * 3 + 1] = c.g;
                data[i * 3 + 2] = c.r;
            }
            self.send(cmd, &data, false)?;
        }
        Ok(())
    }

    fn zone_offset(&self, zone_idx: usize) -> usize {
        self.zones[..zone_idx].iter().map(|z| z.leds_count).sum()
    }
}

impl RgbController for CorsairHydroPlatinumController {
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
        let len = self.zones.len();
        let zone = self
            .zones
            .get(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, len))?;
        if new_size < zone.leds_min || new_size > zone.leds_max {
            return Err(ControllerError::InvalidZoneSize {
                zone: zone.name.clone(),
                size: new_size,
                min: zone.leds_min,
                max: zone.leds_max,
            });
        }
        let offset = self.zone_offset(zone_idx);
        let old = zone.leds_count;
        if new_size > old {
            let at = offset + old;
            self.leds
                .splice(at..at, std::iter::repeat_n(Rgb::BLACK, new_size - old));
        } else {
            self.leds.drain(offset + new_size..offset + old);
        }
        self.zones[zone_idx].leds_count = new_size;
        Ok(())
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        _brightness_pct: Option<u8>,
    ) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        if let Some(c) = color {
            self.leds.fill(c);
            self.flush()?;
        }
        Ok(())
    }

    fn reacquire(&mut self) -> Result<()> {
        self.lighting_enabled = false;
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx >= self.zones.len() {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        let offset = self.zone_offset(zone_idx);
        let count = self.zones[zone_idx].leds_count;
        for (dst, &src) in self.leds[offset..offset + count].iter_mut().zip(colors) {
            *dst = src;
        }
        self.active_mode = 0;
        self.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockHidHandle, MockHidTransport};

    fn dev(pid: u16) -> HidDeviceInfo {
        HidDeviceInfo {
            path: "/dev/hidraw20".into(),
            vendor_id: CORSAIR_VID,
            product_id: pid,
            serial_number: String::new(),
            manufacturer: "Corsair".into(),
            product: "H100i Platinum".into(),
            interface_number: 0,
            usage_page: 0xFF00,
            usage: 0x0001,
        }
    }

    #[test]
    fn crc8_matches_smbus_pec_check_value() {
        // CRC-8/SMBUS check value for ASCII "123456789" is 0xF4.
        assert_eq!(crc8(b"123456789"), 0xF4);
    }

    #[test]
    fn magic_blocks_match_reference() {
        assert_eq!(MAGIC_2[0], 0x00);
        assert_eq!(MAGIC_2[39], 0x27);
        assert_eq!(MAGIC_2[40], 0xFF);
        assert_eq!(MAGIC_3[0], 0x28);
        assert_eq!(MAGIC_3[39], 0x4F);
        assert_eq!(MAGIC_3[60], 0xFF);
    }

    #[test]
    fn hydro_platinum_sends_magic_then_bgr_frames_with_crc() {
        let mut tr = MockHidTransport::new();
        let handle = MockHidHandle::new();
        tr.add_device(dev(0x0C18), handle.clone());
        let devs = tr.enumerate().unwrap();
        assert!(CorsairHydroPlatinumDriver.matches(&devs[0]));
        let mut ctrl = CorsairHydroPlatinumController::new(&devs[0], Box::new(handle.clone()));
        ctrl.packet_delay_ms = 0;
        assert_eq!(ctrl.total_leds(), 24);

        ctrl.set_mode(0, Some(Rgb::new(0x11, 0x22, 0x33)), None)
            .unwrap();
        let w = handle.recorded_writes();
        // 3 magic frames + 2 lighting frames (24 LEDs > 20).
        assert_eq!(w.len(), 5);
        for (i, pkt) in w.iter().enumerate() {
            assert_eq!(pkt.len(), PACKET_LEN);
            assert_eq!(pkt[0], 0x00);
            assert_eq!(pkt[1], 0x3F);
            assert_eq!(pkt[2] >> 3, (i + 1) as u8, "sequence");
            assert_eq!(pkt[64], crc8(&pkt[2..64]), "crc");
        }
        assert_eq!(w[0][2] & 0x07, 0b001);
        assert_eq!(&w[0][3..7], &[0x01, 0x01, 0xFF, 0xFF]);
        assert_eq!(w[1][2] & 0x07, 0b010);
        assert_eq!(w[2][2] & 0x07, 0b011);
        assert_eq!(w[3][2], (4 << 3) | 0b100);
        assert_eq!(&w[3][3..6], &[0x33, 0x22, 0x11]); // BGR
        assert_eq!(&w[3][60..63], &[0x33, 0x22, 0x11]); // LED 19
        assert_eq!(w[4][2], (5 << 3) | 0b101);
        assert_eq!(&w[4][3..6], &[0x33, 0x22, 0x11]); // LED 20
        assert_eq!(&w[4][12..15], &[0x33, 0x22, 0x11]); // LED 23
        assert!(w[4][15..63].iter().all(|&b| b == 0));

        // Second update reuses the enabled state: no more magic frames.
        ctrl.set_zone_leds(0, &[Rgb::BLACK; 16]).unwrap();
        let w = handle.recorded_writes();
        assert_eq!(w.len(), 7);
        assert_eq!(w[5][2], (6 << 3) | 0b100);
        assert!(w[5][3..51].iter().all(|&b| b == 0)); // pump LEDs 0..16
        assert_eq!(&w[5][51..54], &[0x33, 0x22, 0x11]); // fan LED 0 kept
    }

    #[test]
    fn hydro_pro_xt_has_pump_zone_only_and_one_frame() {
        let handle = MockHidHandle::new();
        let mut ctrl = CorsairHydroPlatinumController::new(&dev(0x0C20), Box::new(handle.clone()));
        ctrl.packet_delay_ms = 0;
        assert_eq!(ctrl.zones().len(), 1);
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3); 16]).unwrap();
        assert_eq!(handle.recorded_writes().len(), 4);
    }

    #[test]
    fn sequence_wraps_from_31_to_1() {
        let handle = MockHidHandle::new();
        let mut ctrl = CorsairHydroPlatinumController::new(&dev(0x0C20), Box::new(handle));
        ctrl.sequence = 31;
        assert_eq!(ctrl.next_sequence(), 1 << 3);
    }

    #[test]
    fn fan_zone_resize_keeps_pump_colors() {
        let handle = MockHidHandle::new();
        let mut ctrl = CorsairHydroPlatinumController::new(&dev(0x0C19), Box::new(handle));
        ctrl.packet_delay_ms = 0;
        assert_eq!(ctrl.total_leds(), 48);
        ctrl.resize_zone(1, 4).unwrap();
        assert_eq!(ctrl.total_leds(), 20);
        assert_eq!(ctrl.leds.len(), 20);
        assert!(ctrl.resize_zone(1, 33).is_err());
        assert!(ctrl.resize_zone(0, 8).is_err());
    }

    #[test]
    fn reacquire_enables_the_lighting_again() {
        let handle = MockHidHandle::new();
        let mut ctrl = CorsairHydroPlatinumController::new(&dev(0x0C20), Box::new(handle.clone()));
        ctrl.packet_delay_ms = 0;
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3); 16]).unwrap();
        ctrl.reacquire().unwrap();
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3); 16]).unwrap();
        // The sequence number and the checksum change, but not the command and the data.
        let packets: Vec<_> = handle
            .recorded_writes()
            .iter()
            .map(|w| (w[2] & 0x07, w[3..PACKET_LEN - 1].to_vec()))
            .collect();
        assert_eq!(packets.len(), 8);
        assert_eq!(packets[..4], packets[4..]);
    }
}
