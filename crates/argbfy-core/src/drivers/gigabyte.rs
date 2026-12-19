//! Gigabyte RGB Fusion 2.0 USB (IT8297 / IT5702) HID feature-report driver.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, ModeCapabilities, Result, RgbController, Zone,
    ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const GIGABYTE_VID: u16 = 0x048D;
const REPORT_ID: u8 = 0xCC;
const REPORT_LEN: usize = 64;

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "Gigabyte",
        model: "RGB Fusion 2.0 (IT8297)",
        vendor_id: GIGABYTE_VID,
        product_id: 0x8297,
    },
    SupportedDevice {
        vendor: "Gigabyte",
        model: "RGB Fusion 2.0 (IT8950)",
        vendor_id: GIGABYTE_VID,
        product_id: 0x8950,
    },
    SupportedDevice {
        vendor: "Gigabyte",
        model: "RGB Fusion 2.0 (IT5702)",
        vendor_id: GIGABYTE_VID,
        product_id: 0x5702,
    },
    SupportedDevice {
        vendor: "Gigabyte",
        model: "RGB Fusion 2.0 (IT5711)",
        vendor_id: GIGABYTE_VID,
        product_id: 0x5711,
    },
    SupportedDevice {
        vendor: "Gigabyte",
        model: "RGB Fusion 2.0 (0x0414:0xA100)",
        vendor_id: 0x0414,
        product_id: 0xA100,
    },
];

pub struct GigabyteFusionDriver;

impl HidDriverPlugin for GigabyteFusionDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "gigabyte-rgb-fusion2",
            vendor: "Gigabyte",
            protocol: "IT8297 / IT5702 HID Feature Reports (0xCC, 64 bytes)",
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
        Ok(Box::new(GigabyteFusionController::new(dev, handle)))
    }
}

pub struct GigabyteFusionController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    brightness: u8,
}

impl GigabyteFusionController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Self {
        let zones = vec![
            Zone {
                name: "D_LED1 Bottom".into(),
                zone_type: ZoneType::Linear,
                leds_count: 60,
                leds_min: 0,
                leds_max: 300,
            },
            Zone {
                name: "D_LED2 Top".into(),
                zone_type: ZoneType::Linear,
                leds_count: 60,
                leds_min: 0,
                leds_max: 300,
            },
            Zone {
                name: "LED_C1/C2".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            },
            Zone {
                name: "Motherboard Zones".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            },
        ];
        let mut static_mode = Mode::hardware_effect("Static", 0x01, true);
        static_mode.capabilities = ModeCapabilities {
            mode_specific_color: true,
            hardware_brightness: true,
            ..Default::default()
        };
        static_mode.brightness_max = 100;
        static_mode.brightness = 100;

        Self {
            handle,
            info: DeviceInfo {
                driver: "gigabyte-rgb-fusion2".to_string(),
                vendor: "Gigabyte".to_string(),
                name: format!("Gigabyte RGB Fusion 2.0 ({:04X})", dev.product_id),
                description: "Gigabyte IT8297 / IT5702 USB Mainboard RGB Controller".to_string(),
                device_type: DeviceType::Motherboard,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones,
            modes: vec![
                Mode::direct(0x58),
                Mode::hardware_effect("Off", 0x00, false),
                static_mode,
                Mode::hardware_effect("Pulse", 0x02, true),
                Mode::hardware_effect("Flash", 0x03, true),
                Mode::hardware_effect("Color Cycle", 0x04, false),
            ],
            active_mode: 0,
            brightness: 100,
        }
    }

    fn send_apply(&mut self) -> Result<()> {
        let mut pkt = [0u8; REPORT_LEN];
        pkt[0] = REPORT_ID;
        pkt[1] = 0x28;
        pkt[2] = 0xFF;
        self.handle.send_feature_report(&pkt)
    }
}

impl RgbController for GigabyteFusionController {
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
        if let Some(b) = brightness_pct {
            self.brightness = b.min(100);
        }
        let c = color.unwrap_or(Rgb::new(0, 128, 255));
        for hdr in 0..8u8 {
            let mut pkt = [0u8; REPORT_LEN];
            pkt[0] = REPORT_ID;
            pkt[1] = 0x20 + hdr;
            pkt[2] = 1u8 << hdr;
            pkt[11] = mode.value as u8;
            pkt[12] = self.brightness;
            pkt[14] = c.b; // IT8297 uses BGR
            pkt[15] = c.g;
            pkt[16] = c.r;
            self.handle.send_feature_report(&pkt)?;
        }
        self.send_apply()
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx >= self.zones.len() {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        if colors.is_empty() {
            return Ok(());
        }
        if zone_idx >= 2 {
            // Non-addressable motherboard zones use static header reports (0x20 + hdr) + apply
            let hdr = (zone_idx - 2) as u8;
            let c = colors[0];
            let mut pkt = [0u8; REPORT_LEN];
            pkt[0] = REPORT_ID;
            pkt[1] = 0x20 + hdr;
            pkt[2] = 1u8 << hdr;
            pkt[11] = 0x01; // Static
            pkt[12] = self.brightness;
            pkt[14] = c.b;
            pkt[15] = c.g;
            pkt[16] = c.r;
            self.handle.send_feature_report(&pkt)?;
            self.send_apply()?;
            self.active_mode = 0;
            return Ok(());
        }
        let header_cmd = if zone_idx == 0 { 0x58 } else { 0x59 };
        let mut offset = 0usize;
        while offset < colors.len() {
            let chunk = (colors.len() - offset).min(19);
            let mut pkt = [0u8; REPORT_LEN];
            pkt[0] = REPORT_ID;
            pkt[1] = header_cmd;
            pkt[2] = (offset & 0xFF) as u8;
            pkt[3] = ((offset >> 8) & 0xFF) as u8;
            pkt[4] = (chunk * 3) as u8;
            for (i, c) in colors[offset..offset + chunk].iter().enumerate() {
                let off = 6 + i * 3;
                pkt[off] = c.g; // GRB for ARGB headers
                pkt[off + 1] = c.r;
                pkt[off + 2] = c.b;
            }
            self.handle.send_feature_report(&pkt)?;
            offset += chunk;
        }
        self.active_mode = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockHidHandle;

    #[test]
    fn gigabyte_sends_direct_grb_feature_reports() {
        let handle = MockHidHandle::new();
        let dev = HidDeviceInfo {
            path: "/dev/hidraw7".into(),
            vendor_id: GIGABYTE_VID,
            product_id: 0x8297,
            serial_number: "GB01".into(),
            manufacturer: "ITE".into(),
            product: "IT8297".into(),
            interface_number: 0,
            usage_page: 0,
            usage: 0,
        };
        let mut ctrl = GigabyteFusionController::new(&dev, Box::new(handle.clone()));
        ctrl.set_zone_leds(0, &[Rgb::new(0x10, 0x20, 0x30)])
            .unwrap();
        let reports = handle.recorded_feature_writes();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0][0], REPORT_ID);
        assert_eq!(reports[0][1], 0x58);
        assert_eq!(reports[0][6], 0x20); // G
        assert_eq!(reports[0][7], 0x10); // R
        assert_eq!(reports[0][8], 0x30); // B
    }
}
