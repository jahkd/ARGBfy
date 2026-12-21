//! Lian Li Uni Hub (SL, AL, SL-Infinity, SLv2, ALv2, Strimer) USB HID driver.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, ModeCapabilities, Result, RgbController, Zone,
    ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const LIANLI_VID: u16 = 0x0CF2;
const REPORT_ID: u8 = 0xE0;
const PACKET_LEN: usize = 65;

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "Lian Li",
        model: "Uni Hub - SL",
        vendor_id: LIANLI_VID,
        product_id: 0xA100,
    },
    SupportedDevice {
        vendor: "Lian Li",
        model: "Uni Hub - AL",
        vendor_id: LIANLI_VID,
        product_id: 0xA101,
    },
    SupportedDevice {
        vendor: "Lian Li",
        model: "Uni Hub - SL Infinity",
        vendor_id: LIANLI_VID,
        product_id: 0xA102,
    },
    SupportedDevice {
        vendor: "Lian Li",
        model: "Uni Hub - SL V2",
        vendor_id: LIANLI_VID,
        product_id: 0xA103,
    },
    SupportedDevice {
        vendor: "Lian Li",
        model: "Uni Hub - AL V2",
        vendor_id: LIANLI_VID,
        product_id: 0xA104,
    },
    SupportedDevice {
        vendor: "Lian Li",
        model: "Uni Hub - SL V2 v0.5",
        vendor_id: LIANLI_VID,
        product_id: 0xA105,
    },
    SupportedDevice {
        vendor: "Lian Li",
        model: "Strimer L-Connect Controller",
        vendor_id: LIANLI_VID,
        product_id: 0xA200,
    },
    SupportedDevice {
        vendor: "Lian Li",
        model: "GA II Trinity AIO",
        vendor_id: 0x0416,
        product_id: 0x7373,
    },
];

pub struct LianLiDriver;

impl HidDriverPlugin for LianLiDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "lianli-uni-hub",
            vendor: "Lian Li",
            protocol: "Lian Li Uni Hub 65-byte RBG HID reports (0xE0)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        SUPPORTED
            .iter()
            .any(|d| d.vendor_id == dev.vendor_id && d.product_id == dev.product_id)
            && lighting_interface(dev)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(LianLiController::new(dev, handle)))
    }
}

/// Accepts only the lighting interface. The ENE-based hubs (VID 0x0CF2) use
/// interface 1 with usage page 0xFF72 and usage 0xA1. The GA II Trinity
/// (VID 0x0416) uses interface 2. Reference: OpenRGB
/// `Controllers/LianLiController/LianLiControllerDetect.cpp`.
fn lighting_interface(dev: &HidDeviceInfo) -> bool {
    if dev.vendor_id == 0x0416 {
        return dev.interface_number == 2;
    }
    if dev.usage_page != 0 {
        return dev.usage_page == 0xFF72 && dev.usage == 0xA1;
    }
    dev.interface_number == 1
}

pub struct LianLiController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    brightness: u8,
}

impl LianLiController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Self {
        let model = SUPPORTED
            .iter()
            .find(|d| d.product_id == dev.product_id)
            .map(|d| d.model)
            .unwrap_or("Uni Hub");
        let zones = (1..=4)
            .map(|ch| Zone {
                name: format!("Channel {ch}"),
                zone_type: ZoneType::Linear,
                leds_count: 64,
                leds_min: 0,
                leds_max: 64,
            })
            .collect();
        let mut static_mode = Mode::hardware_effect("Static", 0x01, true);
        static_mode.capabilities = ModeCapabilities {
            mode_specific_color: true,
            hardware_brightness: true,
            ..Default::default()
        };
        static_mode.brightness_max = 4;
        static_mode.brightness = 4;

        Self {
            handle,
            info: DeviceInfo {
                driver: "lianli-uni-hub".to_string(),
                vendor: "Lian Li".to_string(),
                name: format!("Lian Li {model}"),
                description: "Lian Li Uni Hub USB ARGB Fan Controller".to_string(),
                device_type: DeviceType::FanHub,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones,
            modes: vec![
                Mode::direct(0x01),
                static_mode,
                Mode::hardware_effect("Breathing", 0x02, true),
                Mode::hardware_effect("Rainbow", 0x05, false),
                Mode::hardware_effect("Rainbow Morph", 0x04, false),
            ],
            active_mode: 0,
            brightness: 4,
        }
    }

    fn commit_channel(&mut self, channel: u8, mode_val: u8) -> Result<()> {
        let mut pkt = [0u8; PACKET_LEN];
        pkt[0] = REPORT_ID;
        pkt[1] = 0x10 + channel;
        pkt[2] = mode_val;
        pkt[3] = 0x02; // medium speed
        pkt[4] = 0x00; // direction
        pkt[5] = self.brightness.min(4);
        self.handle.write(&pkt)?;
        Ok(())
    }
}

impl RgbController for LianLiController {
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
            .get_mut(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, len))?;
        if new_size < zone.leds_min || new_size > zone.leds_max {
            return Err(ControllerError::InvalidZoneSize {
                zone: zone.name.clone(),
                size: new_size,
                min: zone.leds_min,
                max: zone.leds_max,
            });
        }
        zone.leds_count = new_size;
        Ok(())
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        brightness_pct: Option<u8>,
    ) -> Result<()> {
        let mode = self.modes.get(mode_idx).cloned().ok_or_else(|| {
            ControllerError::UnsupportedMode(mode_idx.to_string(), self.info.name.clone())
        })?;
        self.active_mode = mode_idx;
        if let Some(pct) = brightness_pct {
            self.brightness = ((u16::from(pct.min(100)) * 4 + 50) / 100) as u8;
        }
        for ch in 0..self.zones.len() {
            if let Some(c) = color {
                let mut pkt = [0u8; PACKET_LEN];
                pkt[0] = REPORT_ID;
                pkt[1] = 0x30 + ch as u8;
                pkt[2] = c.r; // Lian Li uses RBG byte order
                pkt[3] = c.b;
                pkt[4] = c.g;
                self.handle.write(&pkt)?;
            }
            self.commit_channel(ch as u8, mode.value as u8)?;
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
        // Lian Li Uni Hub accepts 64-byte packets carrying up to 20 LEDs per packet (up to 64 LEDs total)
        for chunk in colors.iter().take(64).collect::<Vec<_>>().chunks(20) {
            let mut pkt = [0u8; PACKET_LEN];
            pkt[0] = REPORT_ID;
            pkt[1] = 0x30 + zone_idx as u8;
            for (i, c) in chunk.iter().enumerate() {
                let off = 2 + i * 3;
                pkt[off] = c.r; // RBG order
                pkt[off + 1] = c.b;
                pkt[off + 2] = c.g;
            }
            self.handle.write(&pkt)?;
        }
        self.commit_channel(zone_idx as u8, 0x01)?;
        self.active_mode = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockHidHandle;

    #[test]
    fn lianli_encodes_rbg_order_and_commits_channel() {
        let handle = MockHidHandle::new();
        let dev = HidDeviceInfo {
            path: "/dev/hidraw8".into(),
            vendor_id: LIANLI_VID,
            product_id: 0xA102,
            serial_number: "LL01".into(),
            manufacturer: "Lian Li".into(),
            product: "Uni Hub SL-Inf".into(),
            interface_number: 1,
            usage_page: 0xFF72,
            usage: 0xA1,
        };
        assert!(LianLiDriver.matches(&dev));
        let mut aux = dev.clone();
        aux.interface_number = 0;
        aux.usage_page = 0x0001;
        aux.usage = 0x0006;
        assert!(!LianLiDriver.matches(&aux));
        let mut ctrl = LianLiController::new(&dev, Box::new(handle.clone()));
        ctrl.set_zone_leds(1, &[Rgb::new(0x11, 0x22, 0x33)])
            .unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0][0], REPORT_ID);
        assert_eq!(writes[0][1], 0x31);
        assert_eq!(writes[0][2], 0x11); // R
        assert_eq!(writes[0][3], 0x33); // B
        assert_eq!(writes[0][4], 0x22); // G
        assert_eq!(writes[1][1], 0x11);
    }
}
