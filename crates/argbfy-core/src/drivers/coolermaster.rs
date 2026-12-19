//! Cooler Master ARGB Gen2 / Small / Mini USB HID driver.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const COOLERMASTER_VID: u16 = 0x2516;
const PACKET_LEN: usize = 65;

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "Cooler Master",
        model: "RGB Controller",
        vendor_id: COOLERMASTER_VID,
        product_id: 0x004F,
    },
    SupportedDevice {
        vendor: "Cooler Master",
        model: "ARGB Gen 2 A1 Controller",
        vendor_id: COOLERMASTER_VID,
        product_id: 0x0173,
    },
    SupportedDevice {
        vendor: "Cooler Master",
        model: "GD160 ARGB Gaming Desk",
        vendor_id: COOLERMASTER_VID,
        product_id: 0x01A9,
    },
    SupportedDevice {
        vendor: "Cooler Master",
        model: "GM27-FQS ARGB Monitor",
        vendor_id: COOLERMASTER_VID,
        product_id: 0x01BB,
    },
    SupportedDevice {
        vendor: "Cooler Master",
        model: "GM34-CWQ ARGB Monitor",
        vendor_id: COOLERMASTER_VID,
        product_id: 0x01BF,
    },
    SupportedDevice {
        vendor: "Cooler Master",
        model: "ARGB Gen 2 A1 V2 Controller",
        vendor_id: COOLERMASTER_VID,
        product_id: 0x01C9,
    },
    SupportedDevice {
        vendor: "Cooler Master",
        model: "ARGB Gen 2 A1 Mini Controller",
        vendor_id: COOLERMASTER_VID,
        product_id: 0x01CB,
    },
    SupportedDevice {
        vendor: "Cooler Master",
        model: "Small ARGB Controller",
        vendor_id: COOLERMASTER_VID,
        product_id: 0x1000,
    },
    SupportedDevice {
        vendor: "Cooler Master",
        model: "ARGB Controller",
        vendor_id: COOLERMASTER_VID,
        product_id: 0x1011,
    },
];

pub struct CoolerMasterDriver;

impl HidDriverPlugin for CoolerMasterDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "coolermaster-argb",
            vendor: "Cooler Master",
            protocol: "Cooler Master 65-byte HID reports (0x80)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        dev.vendor_id == COOLERMASTER_VID
            && SUPPORTED.iter().any(|d| d.product_id == dev.product_id)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(CoolerMasterController::new(dev, handle)))
    }
}

pub struct CoolerMasterController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl CoolerMasterController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Self {
        let model = SUPPORTED
            .iter()
            .find(|d| d.product_id == dev.product_id)
            .map(|d| d.model)
            .unwrap_or("ARGB Controller");
        let zones = (1..=3)
            .map(|ch| Zone {
                name: format!("ARGB Channel {ch}"),
                zone_type: ZoneType::Linear,
                leds_count: 48,
                leds_min: 0,
                leds_max: 80,
            })
            .collect();

        Self {
            handle,
            info: DeviceInfo {
                driver: "coolermaster-argb".to_string(),
                vendor: "Cooler Master".to_string(),
                name: format!("Cooler Master {model}"),
                description: "Cooler Master USB ARGB Gen2 Controller".to_string(),
                device_type: DeviceType::LedStrip,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones,
            modes: vec![
                Mode::direct(0xFF),
                Mode::hardware_effect("Spectrum", 0x01, false),
                Mode::hardware_effect("Reload", 0x02, true),
                Mode::hardware_effect("Recoil", 0x03, true),
                Mode::hardware_effect("Breathing", 0x04, true),
                Mode::hardware_effect("Static", 0x08, true),
                Mode::hardware_effect("Off", 0x00, false),
            ],
            active_mode: 0,
        }
    }
}

impl RgbController for CoolerMasterController {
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
        let c = color.unwrap_or(Rgb::new(0, 180, 255));
        let bri = ((u16::from(brightness_pct.unwrap_or(100).min(100)) * 255) / 100) as u8;
        let mut pkt = [0u8; PACKET_LEN];
        pkt[0] = 0x00;
        pkt[1] = 0x80;
        pkt[2] = 0x0B;
        pkt[3] = 0x02;
        pkt[4] = mode.value as u8;
        pkt[5] = 0x02; // speed
        pkt[6] = bri;
        pkt[7] = c.r;
        pkt[8] = c.g;
        pkt[9] = c.b;
        self.handle.write(&pkt)?;
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx >= self.zones.len() {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        let mut offset = 0usize;
        while offset < colors.len() {
            let chunk = (colors.len() - offset).min(16);
            let mut pkt = [0u8; PACKET_LEN];
            pkt[0] = 0x00;
            pkt[1] = 0x80;
            pkt[2] = 0x01;
            pkt[3] = zone_idx as u8;
            pkt[4] = offset as u8;
            pkt[5] = chunk as u8;
            for (i, c) in colors[offset..offset + chunk].iter().enumerate() {
                let off = 6 + i * 3;
                pkt[off] = c.r;
                pkt[off + 1] = c.g;
                pkt[off + 2] = c.b;
            }
            self.handle.write(&pkt)?;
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
    fn coolermaster_chunks_direct_rgb() {
        let handle = MockHidHandle::new();
        let dev = HidDeviceInfo {
            path: "/dev/hidraw10".into(),
            vendor_id: COOLERMASTER_VID,
            product_id: 0x0129,
            serial_number: "CM01".into(),
            manufacturer: "Cooler Master".into(),
            product: "ARGB Gen2".into(),
            interface_number: 0,
            usage_page: 0,
            usage: 0,
        };
        let mut ctrl = CoolerMasterController::new(&dev, Box::new(handle.clone()));
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3); 20]).unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0][5], 16);
        assert_eq!(writes[1][4], 16);
        assert_eq!(writes[1][5], 4);
    }
}
