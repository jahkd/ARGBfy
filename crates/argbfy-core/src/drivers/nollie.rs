//! Nollie / Prism8 USB HID ARGB controller driver (1/8/16/28/32 channel).
//!
//! Protocol matches OpenRGB's NollieController:
//! - High-speed 16/32CH controllers send 1025-byte HID reports ([0x00, ch, flag, hi, lo, GRB...]).
//! - Full-speed 1/8/28CH controllers chunk 21 LEDs per 65-byte HID report ([0x00, pkt_id, ch, GRB...]).
//! - Commit packet: 65-byte report with byte[1] = 0xFF.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

const NOLLIE_VID_1: u16 = 0x3061;
const NOLLIE_VID_2: u16 = 0x16D2;
const NOLLIE_VID_3: u16 = 0x16D5;

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 32CH",
        vendor_id: NOLLIE_VID_1,
        product_id: 0x4714,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 16CH",
        vendor_id: NOLLIE_VID_1,
        product_id: 0x4716,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 8CH",
        vendor_id: NOLLIE_VID_2,
        product_id: 0x1F01,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 1CH",
        vendor_id: NOLLIE_VID_2,
        product_id: 0x1F11,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 28 12",
        vendor_id: NOLLIE_VID_2,
        product_id: 0x1616,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 28 L1",
        vendor_id: NOLLIE_VID_2,
        product_id: 0x1617,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 28 L2",
        vendor_id: NOLLIE_VID_2,
        product_id: 0x1618,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 32 OS2",
        vendor_id: NOLLIE_VID_3,
        product_id: 0x4714,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 16 OS2",
        vendor_id: NOLLIE_VID_3,
        product_id: 0x4716,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 8 OS2",
        vendor_id: NOLLIE_VID_3,
        product_id: 0x1F01,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 1 OS2",
        vendor_id: NOLLIE_VID_3,
        product_id: 0x1F11,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 32 OS2.1",
        vendor_id: NOLLIE_VID_3,
        product_id: 0x2A32,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 16 OS2.1",
        vendor_id: NOLLIE_VID_3,
        product_id: 0x2A16,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 8 OS2.1",
        vendor_id: NOLLIE_VID_3,
        product_id: 0x2A08,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Prism8 8 OS2.1",
        vendor_id: NOLLIE_VID_3,
        product_id: 0x2C08,
    },
    SupportedDevice {
        vendor: "Nollie",
        model: "Nollie 1 OS2.1",
        vendor_id: NOLLIE_VID_3,
        product_id: 0x2A01,
    },
];

pub struct NollieDriver;

impl HidDriverPlugin for NollieDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "nollie-hid",
            vendor: "Nollie",
            protocol: "USB HID (1025-byte HS / 65-byte FS GRB Direct)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        SUPPORTED
            .iter()
            .any(|d| d.vendor_id == dev.vendor_id && d.product_id == dev.product_id)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(NollieController::new(dev, handle)))
    }
}

fn channel_count_for_pid(pid: u16) -> usize {
    match pid {
        0x4714 | 0x2A32 => 32,
        0x4716 | 0x2A16 => 16,
        0x1616..=0x1618 => 28,
        0x1F01 | 0x2A08 | 0x2C08 => 8,
        _ => 1,
    }
}

fn uses_high_speed_packets(pid: u16) -> bool {
    matches!(pid, 0x4714 | 0x4716 | 0x2A32 | 0x2A16)
}

pub struct NollieController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    high_speed: bool,
}

impl NollieController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Self {
        let channels = channel_count_for_pid(dev.product_id);
        let high_speed = uses_high_speed_packets(dev.product_id);
        let max_leds = if high_speed { 256 } else { 126 };

        let zones = (0..channels)
            .map(|ch| Zone {
                name: format!("Channel {}", ch + 1),
                zone_type: ZoneType::Linear,
                leds_count: 16,
                leds_min: 0,
                leds_max: max_leds,
            })
            .collect();

        let model_name = SUPPORTED
            .iter()
            .find(|d| d.vendor_id == dev.vendor_id && d.product_id == dev.product_id)
            .map(|d| d.model)
            .unwrap_or("Nollie ARGB Controller");

        Self {
            handle,
            info: DeviceInfo {
                driver: "nollie-hid".to_string(),
                vendor: "Nollie".to_string(),
                name: if dev.product.is_empty() {
                    model_name.to_string()
                } else {
                    dev.product.clone()
                },
                description: format!("Nollie {channels}-channel ARGB HID controller"),
                device_type: DeviceType::FanHub,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones,
            modes: vec![Mode::direct(0), Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
            high_speed,
        }
    }

    fn send_commit(&mut self) -> Result<()> {
        let mut buf = [0u8; 65];
        buf[1] = 0xFF;
        self.handle.write(&buf)?;
        Ok(())
    }

    fn send_channel_hs(&mut self, channel: u8, colors: &[Rgb]) -> Result<()> {
        let count = colors.len().min(340);
        let mut buf = vec![0u8; 1025];
        buf[1] = channel;
        buf[2] = 0;
        buf[3] = (count >> 8) as u8;
        buf[4] = (count & 0xFF) as u8;
        for (i, c) in colors.iter().take(count).enumerate() {
            buf[5 + i * 3] = c.g;
            buf[6 + i * 3] = c.r;
            buf[7 + i * 3] = c.b;
        }
        self.handle.write(&buf)?;
        self.send_commit()
    }

    fn send_channel_fs(&mut self, channel: u8, colors: &[Rgb]) -> Result<()> {
        for (pkt_idx, chunk) in colors.chunks(21).enumerate() {
            let mut buf = [0u8; 65];
            buf[1] = (channel << 4) | (pkt_idx as u8 & 0x0F);
            for (i, c) in chunk.iter().enumerate() {
                buf[2 + i * 3] = c.g;
                buf[3 + i * 3] = c.r;
                buf[4 + i * 3] = c.b;
            }
            self.handle.write(&buf)?;
        }
        self.send_commit()
    }
}

impl RgbController for NollieController {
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
            .get_mut(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, len))?;
        if new_size < z.leds_min || new_size > z.leds_max {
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
        let counts: Vec<usize> = self.zones.iter().map(|z| z.leds_count).collect();
        for (zi, count) in counts.into_iter().enumerate() {
            if count > 0 {
                self.set_zone_leds(zi, &vec![fill; count])?;
            }
        }
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx >= self.zones.len() {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        if colors.is_empty() {
            return Ok(());
        }
        if self.high_speed {
            self.send_channel_hs(zone_idx as u8, colors)
        } else {
            self.send_channel_fs(zone_idx as u8, colors)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockHidHandle;

    #[test]
    fn nollie_hs_encodes_1025_byte_grb_and_commit() {
        let handle = MockHidHandle::new();
        let dev = HidDeviceInfo {
            path: "/dev/hidraw-nollie16".into(),
            vendor_id: 0x3061,
            product_id: 0x4716,
            serial_number: "NL16".into(),
            manufacturer: "Nollie".into(),
            product: "Nollie 16CH".into(),
            interface_number: 0,
            usage_page: 0,
            usage: 0,
        };
        let mut ctrl = NollieController::new(&dev, Box::new(handle.clone()));
        assert_eq!(ctrl.zones().len(), 16);
        ctrl.set_zone_leds(2, &[Rgb::new(0x11, 0x22, 0x33)])
            .unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0].len(), 1025);
        assert_eq!(writes[0][1], 2);
        assert_eq!(writes[0][3], 0);
        assert_eq!(writes[0][4], 1);
        assert_eq!(&writes[0][5..8], &[0x22, 0x11, 0x33]);
        assert_eq!(writes[1].len(), 65);
        assert_eq!(writes[1][1], 0xFF);
    }

    #[test]
    fn nollie_fs_chunks_at_21_leds() {
        let handle = MockHidHandle::new();
        let dev = HidDeviceInfo {
            path: "/dev/hidraw-nollie8".into(),
            vendor_id: 0x16D2,
            product_id: 0x1F01,
            serial_number: "NL8".into(),
            manufacturer: "Nollie".into(),
            product: "Nollie 8CH".into(),
            interface_number: 0,
            usage_page: 0,
            usage: 0,
        };
        let mut ctrl = NollieController::new(&dev, Box::new(handle.clone()));
        assert_eq!(ctrl.zones().len(), 8);
        ctrl.set_zone_leds(0, &[Rgb::new(10, 20, 30); 30]).unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 3);
        assert_eq!(writes[0].len(), 65);
        assert_eq!(writes[0][1], 0);
        assert_eq!(writes[1][1], 1);
        assert_eq!(writes[2][1], 0xFF);
    }
}
