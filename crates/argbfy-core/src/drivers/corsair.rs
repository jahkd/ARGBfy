//! Corsair Lighting Node Pro / Core, Commander Pro, LS100, LT100, 1000D, and
//! SPEC-OMEGA USB HID driver.
//!
//! Reference: OpenRGB `Controllers/CorsairLightingNodeController/`
//! (https://gitlab.com/CalcProgrammer1/OpenRGB).
//!
//! Hydro Platinum, Pro XT, and Elite RGB coolers use a different protocol.
//! See `corsair_hydro_platinum.rs`. Commander Core and Commander Core XT also
//! use a different protocol. This driver does not claim them.

use crate::color::Rgb;
use crate::controller::{DeviceInfo, DeviceType, Mode, Result, RgbController, Zone};
use crate::drivers::hid_common::{
    check_zone, device_info, drain_input, fill, find_supported, lock, mode_at, not_identified,
    resize, usb, zone, Keepalive, DEFAULT_EFFECT_COLOR,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const CORSAIR_VID: u16 = 0x1B1C;
const PACKET_LEN: usize = 65;
const MAX_LEDS: usize = 204;
const LEDS_PER_PACKET: usize = 50;
const REPLY_TIMEOUT_MS: i32 = 15;
const IDENTIFY_TIMEOUT_MS: i32 = 250;
/// The controller returns to its stored effect when no packet arrives for some seconds.
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(5);

const CMD_FIRMWARE: u8 = 0x02;
const CMD_DIRECT: u8 = 0x32;
const CMD_COMMIT: u8 = 0x33;
const CMD_BEGIN: u8 = 0x34;
const CMD_EFFECT_CONFIG: u8 = 0x35;
const CMD_RESET: u8 = 0x37;
const CMD_PORT_STATE: u8 = 0x38;
const PORT_STATE_HARDWARE: u8 = 0x01;
const PORT_STATE_SOFTWARE: u8 = 0x02;
const SPEED_MEDIUM: u8 = 0x01;
const DIRECTION_RIGHT: u8 = 0x01;

const fn corsair(model: &'static str, product_id: u16) -> SupportedDevice {
    usb("Corsair", model, CORSAIR_VID, product_id)
}

const SUPPORTED: &[SupportedDevice] = &[
    corsair("Lighting Node Pro", 0x0C0B),
    corsair("Commander Pro", 0x0C10),
    corsair("Lighting Node Core", 0x0C1A),
    corsair("LS100 Lighting Kit", 0x0C1E),
    corsair("iCUE LT100 Smart Lighting Towers", 0x0C23),
    corsair("1000D Obsidian Case", 0x1D00),
    corsair("SPEC-OMEGA RGB Case", 0x1D04),
];

pub struct CorsairDriver;

impl HidDriverPlugin for CorsairDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "corsair-lighting-node",
            vendor: "Corsair",
            protocol: "Corsair HID 65-byte channel reports (0x32/0x33)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        find_supported(SUPPORTED, dev).is_some()
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(CorsairController::new(dev, handle)?))
    }
}

type SharedHandle = Arc<Mutex<Box<dyn HidDeviceHandle>>>;

/// Writes one report and reads its reply. `parts` starts at the command byte.
fn transfer(handle: &SharedHandle, parts: &[u8]) -> Result<()> {
    let mut pkt = [0u8; PACKET_LEN];
    pkt[1..1 + parts.len()].copy_from_slice(parts);
    let mut handle = lock(handle);
    handle.write(&pkt)?;
    let mut reply = [0u8; 17];
    handle.read_timeout(&mut reply, REPLY_TIMEOUT_MS)?;
    Ok(())
}

pub struct CorsairController {
    // The keepalive is the first field, so it stops before the handle closes.
    keepalive: Option<Keepalive>,
    handle: SharedHandle,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl CorsairController {
    /// Reads the firmware version. Fails when the controller does not reply.
    pub fn new(dev: &HidDeviceInfo, mut handle: Box<dyn HidDeviceHandle>) -> Result<Self> {
        let model = find_supported(SUPPORTED, dev).map_or("Lighting Controller", |d| d.model);
        drain_input(handle.as_mut());
        let mut request = [0u8; PACKET_LEN];
        request[1] = CMD_FIRMWARE;
        handle.write(&request)?;
        let mut reply = [0u8; 17];
        if handle.read_timeout(&mut reply, IDENTIFY_TIMEOUT_MS)? < 4 {
            return Err(not_identified(model, "no reply to the firmware request"));
        }
        let firmware = format!("{}.{}.{}", reply[1], reply[2], reply[3]);

        let channels = if matches!(dev.product_id, 0x0C1A | 0x0C1E) {
            1
        } else {
            2
        };
        Ok(Self {
            keepalive: None,
            handle: Arc::new(Mutex::new(handle)),
            info: device_info(
                dev,
                "corsair-lighting-node",
                "Corsair",
                format!("Corsair {model}"),
                "Corsair USB Lighting / Fan Hub Controller",
                DeviceType::FanHub,
                firmware,
            ),
            zones: (1..=channels)
                .map(|ch| zone(format!("LED Channel {ch}"), 60, 0, MAX_LEDS))
                .collect(),
            modes: vec![
                Mode::direct(0xFF),
                Mode::hardware_effect("Rainbow Wave", 0x00, false),
                Mode::hardware_effect("Color Shift", 0x01, false),
                Mode::hardware_effect("Color Pulse", 0x02, true),
                Mode::hardware_effect("Static", 0x04, true),
            ],
            active_mode: 0,
        })
    }

    fn commit(&mut self) -> Result<()> {
        transfer(&self.handle, &[CMD_COMMIT, 0xFF])?;
        if self.keepalive.is_none() {
            let handle = Arc::clone(&self.handle);
            let mut first = true;
            self.keepalive = Some(Keepalive::spawn(move || {
                if !std::mem::take(&mut first) {
                    let _ = transfer(&handle, &[CMD_COMMIT, 0xFF]);
                }
                KEEPALIVE_INTERVAL
            }));
        }
        Ok(())
    }

    fn send_effect(&mut self, zone_idx: usize, mode: &Mode, color: Rgb) -> Result<()> {
        let ch = zone_idx as u8;
        let count = self.zones[zone_idx].leds_count as u8;
        // Color Shift has no color here, so the controller selects random colors.
        let random = u8::from(mode.name == "Color Shift");
        transfer(&self.handle, &[CMD_RESET, ch])?;
        transfer(&self.handle, &[CMD_BEGIN, ch])?;
        transfer(&self.handle, &[CMD_PORT_STATE, ch, PORT_STATE_HARDWARE])?;
        transfer(
            &self.handle,
            &[
                CMD_EFFECT_CONFIG,
                ch,
                0x00,
                count,
                mode.value as u8,
                SPEED_MEDIUM,
                DIRECTION_RIGHT,
                random,
                0x00,
                color.r,
                color.g,
                color.b,
            ],
        )?;
        self.commit()
    }
}

impl RgbController for CorsairController {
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
        _brightness_pct: Option<u8>,
    ) -> Result<()> {
        let mode = mode_at(&self.modes, mode_idx, &self.info.name)?;
        if mode.capabilities.per_led {
            self.active_mode = mode_idx;
            return color.map_or(Ok(()), |c| fill(self, c));
        }
        let color = if mode.capabilities.mode_specific_color {
            color.unwrap_or(DEFAULT_EFFECT_COLOR)
        } else {
            Rgb::BLACK
        };
        for zone_idx in 0..self.zones.len() {
            self.send_effect(zone_idx, &mode, color)?;
        }
        self.active_mode = mode_idx;
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        check_zone(&self.zones, zone_idx)?;
        if colors.is_empty() {
            return Ok(());
        }
        let ch = zone_idx as u8;
        let colors = &colors[..colors.len().min(MAX_LEDS)];
        transfer(&self.handle, &[CMD_PORT_STATE, ch, PORT_STATE_SOFTWARE])?;
        for (chunk_idx, chunk) in colors.chunks(LEDS_PER_PACKET).enumerate() {
            let start = (chunk_idx * LEDS_PER_PACKET) as u8;
            let planes: [fn(&Rgb) -> u8; 3] = [|c| c.r, |c| c.g, |c| c.b];
            for (plane, value) in planes.iter().enumerate() {
                let mut parts = vec![CMD_DIRECT, ch, start, chunk.len() as u8, plane as u8];
                parts.extend(chunk.iter().map(value));
                transfer(&self.handle, &parts)?;
            }
        }
        self.commit()?;
        self.active_mode = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Golden packets: OpenRGB CorsairLightingNodeController.cpp.
    use super::*;
    use crate::drivers::hid_common::{packet, test_device};
    use crate::transport::MockHidHandle;

    fn open(pid: u16) -> (CorsairController, MockHidHandle) {
        let handle = MockHidHandle::new();
        handle.push_read_response(packet(16, &[(1, &[0, 9, 212])]));
        let dev = test_device(CORSAIR_VID, pid, 0, 0, 0);
        let ctrl = CorsairController::new(&dev, Box::new(handle.clone())).unwrap();
        (ctrl, handle)
    }

    fn pkt(parts: &[u8]) -> Vec<u8> {
        packet(65, &[(1, parts)])
    }

    #[test]
    fn firmware_reply_is_required() {
        let (ctrl, handle) = open(0x0C0B);
        assert_eq!(ctrl.info().firmware, "0.9.212");
        assert_eq!(handle.recorded_writes(), vec![pkt(&[0x02])]);
        assert_eq!(ctrl.zones().len(), 2);
        assert_eq!(open(0x0C1E).0.zones().len(), 1);
        let dev = test_device(CORSAIR_VID, 0x0C0B, 0, 0, 0);
        assert!(CorsairController::new(&dev, Box::new(MockHidHandle::new())).is_err());
    }

    #[test]
    fn direct_sets_software_state_then_planes_then_commit() {
        let (mut ctrl, handle) = open(0x0C0B);
        ctrl.set_zone_leds(1, &[Rgb::new(10, 20, 30), Rgb::new(40, 50, 60)])
            .unwrap();
        assert_eq!(
            handle.recorded_writes()[1..],
            [
                pkt(&[0x38, 1, 0x02]),
                pkt(&[0x32, 1, 0, 2, 0, 10, 40]),
                pkt(&[0x32, 1, 0, 2, 1, 20, 50]),
                pkt(&[0x32, 1, 0, 2, 2, 30, 60]),
                pkt(&[0x33, 0xFF]),
            ]
        );
    }

    #[test]
    fn second_direct_packet_starts_at_led_50() {
        let (mut ctrl, handle) = open(0x0C0B);
        let mut colors = vec![Rgb::new(1, 2, 3); 50];
        colors.push(Rgb::new(7, 8, 9));
        ctrl.set_zone_leds(0, &colors).unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 9);
        assert_eq!(writes[2][1..6], [0x32, 0, 0, 50, 0]);
        assert_eq!(writes[2][6..56], [1; 50]);
        assert_eq!(writes[5], pkt(&[0x32, 0, 50, 1, 0, 7]));
        assert_eq!(writes[6], pkt(&[0x32, 0, 50, 1, 1, 8]));
        assert_eq!(writes[7], pkt(&[0x32, 0, 50, 1, 2, 9]));
    }

    #[test]
    fn effect_sends_reset_begin_state_config_commit_for_each_channel() {
        let (mut ctrl, handle) = open(0x0C0B);
        ctrl.resize_zone(1, 10).unwrap();
        let mode = ctrl.find_mode("Static").unwrap();
        ctrl.set_mode(mode, Some(Rgb::new(1, 2, 3)), Some(100))
            .unwrap();
        assert_eq!(
            handle.recorded_writes()[6..],
            [
                pkt(&[0x37, 1]),
                pkt(&[0x34, 1]),
                pkt(&[0x38, 1, 0x01]),
                pkt(&[0x35, 1, 0, 10, 4, 1, 1, 0, 0, 1, 2, 3]),
                pkt(&[0x33, 0xFF]),
            ]
        );
        assert_eq!(ctrl.active_mode(), mode);
    }
}
