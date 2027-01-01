//! Standard USB HID LampArray driver (HID Usage Page 0x0059, Usage 0x0001).
//!
//! Supports Windows Dynamic Lighting / USB-IF LampArray compliant keyboards,
//! mice, hubs, and case controllers using standard feature reports:
//! - Report ID 1: LampArrayAttributes (GET_FEATURE -> u16 lamp_count, kind)
//! - Report ID 4: LampMultiUpdate (SET_FEATURE -> up to 8 lamps per report, RGBI)
//! - Report ID 6: LampArrayControl (SET_FEATURE -> autonomous_mode = 0)

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const LAMPARRAY_USAGE_PAGE: u16 = 0x0059;
pub const LAMPARRAY_USAGE: u16 = 0x0001;

const REPORT_LAMPARRAY_ATTRIBUTES: u8 = 0x01;
const REPORT_LAMP_MULTI_UPDATE: u8 = 0x04;
const REPORT_LAMPARRAY_CONTROL: u8 = 0x06;

const LAMP_MULTI_UPDATE_MAX_LAMPS: usize = 8;
const LAMP_UPDATE_FLAG_COMPLETE: u8 = 0x01;

pub struct HidLampArrayDriver;

impl HidDriverPlugin for HidLampArrayDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "hid-lamparray",
            vendor: "USB-IF",
            protocol: "USB HID LampArray (Usage Page 0x0059)",
            devices: Vec::new(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        dev.usage_page == LAMPARRAY_USAGE_PAGE && (dev.usage == LAMPARRAY_USAGE || dev.usage == 0)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(HidLampArrayController::open(dev, handle)?))
    }
}

pub struct HidLampArrayController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl HidLampArrayController {
    pub fn open(dev: &HidDeviceInfo, mut handle: Box<dyn HidDeviceHandle>) -> Result<Self> {
        let mut attr_buf = [0u8; 23];
        attr_buf[0] = REPORT_LAMPARRAY_ATTRIBUTES;
        let n = handle.get_feature_report(&mut attr_buf).unwrap_or(0);
        let lamp_count = if n >= 3 {
            u16::from_le_bytes([attr_buf[1], attr_buf[2]]) as usize
        } else {
            16
        };
        if lamp_count == 0 {
            return Err(ControllerError::Protocol(
                "HID LampArray reported 0 lamps".to_string(),
            ));
        }

        let kind = if n >= 19 {
            u32::from_le_bytes([attr_buf[15], attr_buf[16], attr_buf[17], attr_buf[18]])
        } else {
            0
        };
        let device_type = match kind {
            1..=4 | 7 => DeviceType::Peripheral,
            5 => DeviceType::Case,
            _ => DeviceType::LedStrip,
        };

        let _ = Self::stop_autonomous_mode(handle.as_mut());

        let zones = vec![Zone {
            name: "LampArray".to_string(),
            zone_type: ZoneType::Linear,
            leds_count: lamp_count,
            leds_min: lamp_count,
            leds_max: lamp_count,
        }];

        Ok(Self {
            handle,
            info: DeviceInfo {
                driver: "hid-lamparray".to_string(),
                vendor: if dev.manufacturer.is_empty() {
                    "USB-IF".to_string()
                } else {
                    dev.manufacturer.clone()
                },
                name: if dev.product.is_empty() {
                    format!(
                        "HID LampArray ({:04x}:{:04x})",
                        dev.vendor_id, dev.product_id
                    )
                } else {
                    dev.product.clone()
                },
                description: format!("USB HID LampArray ({lamp_count} lamps)"),
                device_type,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones,
            modes: vec![Mode::direct(0), Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
        })
    }

    /// The device then shows the colors of the host and not its own effect.
    fn stop_autonomous_mode(handle: &mut dyn HidDeviceHandle) -> Result<()> {
        handle.send_feature_report(&[REPORT_LAMPARRAY_CONTROL, 0x00])
    }

    fn send_lamps(&mut self, colors: &[Rgb]) -> Result<()> {
        let count = colors.len().min(self.zones[0].leds_count);
        if count == 0 {
            return Ok(());
        }
        let total_chunks = count.div_ceil(LAMP_MULTI_UPDATE_MAX_LAMPS);
        for (chunk_idx, chunk) in colors[..count]
            .chunks(LAMP_MULTI_UPDATE_MAX_LAMPS)
            .enumerate()
        {
            let mut pkt = [0u8; 51];
            pkt[0] = REPORT_LAMP_MULTI_UPDATE;
            pkt[1] = chunk.len() as u8;
            pkt[2] = if chunk_idx + 1 == total_chunks {
                LAMP_UPDATE_FLAG_COMPLETE
            } else {
                0x00
            };
            let base_id = chunk_idx * LAMP_MULTI_UPDATE_MAX_LAMPS;
            for (i, c) in chunk.iter().enumerate() {
                let id_bytes = ((base_id + i) as u16).to_le_bytes();
                pkt[3 + i * 2] = id_bytes[0];
                pkt[4 + i * 2] = id_bytes[1];
                let color_off = 19 + i * 4;
                pkt[color_off] = c.r;
                pkt[color_off + 1] = c.g;
                pkt[color_off + 2] = c.b;
                pkt[color_off + 3] = if *c == Rgb::BLACK { 0x00 } else { 0xFF };
            }
            self.handle.send_feature_report(&pkt)?;
        }
        Ok(())
    }
}

impl RgbController for HidLampArrayController {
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
        let z = self
            .zones
            .get(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, len))?;
        Err(ControllerError::InvalidZoneSize {
            zone: z.name.clone(),
            size: new_size,
            min: z.leds_min,
            max: z.leds_max,
        })
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        brightness_pct: Option<u8>,
    ) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        let fill = if self.modes[mode_idx].name == "Off" {
            Rgb::BLACK
        } else {
            let base = color.unwrap_or(Rgb::WHITE);
            match brightness_pct {
                Some(pct) => base.scale_luminosity(pct, crate::color::LuminosityCurve::Perceptual),
                None => base,
            }
        };
        let count = self.zones[0].leds_count;
        self.send_lamps(&vec![fill; count])
    }

    fn reacquire(&mut self) -> Result<()> {
        Self::stop_autonomous_mode(self.handle.as_mut())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        self.send_lamps(colors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockHidHandle;

    #[test]
    fn lamparray_reads_attributes_disables_autonomous_and_chunks_by_8() {
        let handle = MockHidHandle::new();
        let mut attr = vec![0u8; 23];
        attr[0] = REPORT_LAMPARRAY_ATTRIBUTES;
        attr[1..3].copy_from_slice(&12u16.to_le_bytes());
        handle.push_feature_response(attr);

        let dev = HidDeviceInfo {
            path: "/dev/hidraw-lamp".into(),
            vendor_id: 0x045E,
            product_id: 0x0999,
            serial_number: "LAMP1".into(),
            manufacturer: "Generic".into(),
            product: "Dynamic Lighting Strip".into(),
            interface_number: 0,
            usage_page: LAMPARRAY_USAGE_PAGE,
            usage: LAMPARRAY_USAGE,
        };
        let mut ctrl = HidLampArrayController::open(&dev, Box::new(handle.clone())).unwrap();
        assert_eq!(ctrl.zones()[0].leds_count, 12);

        ctrl.set_zone_leds(0, &[Rgb::new(0x10, 0x20, 0x30); 12])
            .unwrap();
        let features = handle.recorded_feature_writes();
        assert_eq!(features.len(), 3);
        assert_eq!(features[0], vec![REPORT_LAMPARRAY_CONTROL, 0x00]);
        assert_eq!(features[1][0], REPORT_LAMP_MULTI_UPDATE);
        assert_eq!(features[1][1], 8);
        assert_eq!(features[1][2], 0x00);
        assert_eq!(features[2][1], 4);
        assert_eq!(features[2][2], LAMP_UPDATE_FLAG_COMPLETE);
        assert_eq!(&features[1][19..23], &[0x10, 0x20, 0x30, 0xFF]);

        ctrl.reacquire().unwrap();
        assert_eq!(
            handle.recorded_feature_writes()[3..],
            [[REPORT_LAMPARRAY_CONTROL, 0x00]]
        );
    }

    #[test]
    fn mode_keeper_sends_the_mode_one_time_each_second() {
        use crate::controller::ModeKeeper;
        use std::time::{Duration, Instant};

        let handle = MockHidHandle::new();
        let dev = crate::drivers::hid_common::test_device(1, 2, 0, 0x59, 1);
        let mut ctrl = HidLampArrayController::open(&dev, Box::new(handle.clone())).unwrap();
        let before = handle.recorded_feature_writes().len();
        let (mut keeper, start) = (ModeKeeper::default(), Instant::now());
        // A command each 400 ms. The mode goes out at 0, 1200, and 2400 ms.
        for step in 0..8 {
            let now = start + Duration::from_millis(400 * step);
            keeper.before_command(0, &mut ctrl, now);
        }
        assert_eq!(handle.recorded_feature_writes().len() - before, 3);
        keeper.before_command(1, &mut ctrl, start);
        assert_eq!(handle.recorded_feature_writes().len() - before, 4);
    }

    #[test]
    fn mode_keeper_sends_the_mode_only_at_the_start_of_a_stream() {
        use crate::controller::ModeKeeper;
        use std::time::{Duration, Instant};

        let handle = MockHidHandle::new();
        let dev = crate::drivers::hid_common::test_device(1, 2, 0, 0x59, 1);
        let mut ctrl = HidLampArrayController::open(&dev, Box::new(handle.clone())).unwrap();
        let before = handle.recorded_feature_writes().len();
        let (mut keeper, start) = (ModeKeeper::default(), Instant::now());
        // Frames for 3 seconds, a pause of 1 second, and more frames.
        for ms in (0..3000).step_by(20).chain((4000..5000).step_by(20)) {
            keeper.before_frame(0, &mut ctrl, start + Duration::from_millis(ms));
        }
        assert_eq!(handle.recorded_feature_writes().len() - before, 2);
    }
}
