//! Razer Chroma Addressable RGB Controller (0x1532:0x0F1F) USB HID driver.
//!
//! Uses Razer's 90-byte feature report protocol with XOR CRC at byte 88.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, ModeCapabilities, Result, RgbController, Zone,
    ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const RAZER_VID: u16 = 0x1532;
pub const RAZER_CHROMA_ARGB_PID: u16 = 0x0F1F;
const RAZER_REPORT_LEN: usize = 91; // 1 report ID + 90-byte Razer report
const TX_ID: u8 = 0x1F;

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "Razer",
        model: "Mouse Dock Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x007E,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Strider Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0C05,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Goliathus Chroma 3XL",
        vendor_id: RAZER_VID,
        product_id: 0x0C06,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Chroma Mug Holder",
        vendor_id: RAZER_VID,
        product_id: 0x0F07,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Base Station Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F08,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Chroma HDK",
        vendor_id: RAZER_VID,
        product_id: 0x0F09,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Laptop Stand Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F0D,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Chroma PC Case Lighting Kit",
        vendor_id: RAZER_VID,
        product_id: 0x0F0E,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Mouse Bungee V3 Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F1D,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Chroma Addressable RGB Controller",
        vendor_id: RAZER_VID,
        product_id: RAZER_CHROMA_ARGB_PID,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Base Station V2 Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F20,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Thunderbolt 4 Dock Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F21,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Charging Pad Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F26,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Laptop Stand Chroma V2",
        vendor_id: RAZER_VID,
        product_id: 0x0F2B,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Hanbo Chroma AIO",
        vendor_id: RAZER_VID,
        product_id: 0x0F35,
    },
    SupportedDevice {
        vendor: "Razer",
        model: "Thunderbolt 5 Dock Chroma",
        vendor_id: RAZER_VID,
        product_id: 0x0F52,
    },
];

pub struct RazerChromaDriver;

impl HidDriverPlugin for RazerChromaDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "razer-chroma",
            vendor: "Razer",
            protocol: "Razer 90-byte HID Feature Report with XOR CRC",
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
        Ok(Box::new(RazerChromaController::new(dev, handle)))
    }
}

/// Build a 91-byte HID feature report (leading 0x00 report ID + 90-byte Razer packet)
/// with the standard XOR checksum over bytes [2..88] of the Razer packet.
pub fn build_razer_report(
    command_class: u8,
    command_id: u8,
    args: &[u8],
) -> [u8; RAZER_REPORT_LEN] {
    let mut pkt = [0u8; RAZER_REPORT_LEN];
    // pkt[0] = 0x00 (HID report ID)
    // Razer report begins at pkt[1]:
    pkt[1] = 0x00; // status: new command
    pkt[2] = TX_ID; // transaction id
    pkt[3] = 0x00; // remaining packets hi
    pkt[4] = 0x00; // remaining packets lo
    pkt[5] = 0x00; // protocol type
    let data_size = args.len().min(80);
    pkt[6] = data_size as u8;
    pkt[7] = command_class;
    pkt[8] = command_id;
    pkt[9..9 + data_size].copy_from_slice(&args[..data_size]);

    let mut crc = 0u8;
    for &b in &pkt[3..89] {
        crc ^= b;
    }
    pkt[89] = crc;
    pkt[90] = 0x00; // reserved
    pkt
}

pub struct RazerChromaController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl RazerChromaController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Self {
        let zones = (1..=6)
            .map(|ch| Zone {
                name: format!("Channel {ch}"),
                zone_type: ZoneType::Linear,
                leds_count: 40,
                leds_min: 0,
                leds_max: 80,
            })
            .collect();
        let mut direct = Mode::direct(0x08);
        direct.capabilities = ModeCapabilities {
            per_led: true,
            hardware_brightness: true,
            ..Default::default()
        };
        direct.brightness_max = 255;
        direct.brightness = 255;

        Self {
            handle,
            info: DeviceInfo {
                driver: "razer-chroma".to_string(),
                vendor: "Razer".to_string(),
                name: "Razer Chroma Addressable RGB Controller".to_string(),
                description: "Razer 6-Channel USB ARGB Hub".to_string(),
                device_type: DeviceType::LedStrip,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones,
            modes: vec![
                direct,
                Mode::hardware_effect("Off", 0x00, false),
                Mode::hardware_effect("Static", 0x01, true),
                Mode::hardware_effect("Breathing", 0x02, true),
                Mode::hardware_effect("Spectrum Cycle", 0x03, false),
                Mode::hardware_effect("Wave", 0x04, false),
            ],
            active_mode: 0,
        }
    }

    fn set_hardware_brightness(&mut self, pct: u8) -> Result<()> {
        let val = ((u16::from(pct.min(100)) * 255) / 100) as u8;
        let report = build_razer_report(0x0F, 0x04, &[0x01, 0x05, val]);
        self.handle.send_feature_report(&report)
    }
}

impl RgbController for RazerChromaController {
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
            self.set_hardware_brightness(pct)?;
        }
        let c = color.unwrap_or(Rgb::new(0, 255, 100));
        let args = [
            0x01,
            0x05,
            mode.value as u8,
            0x00,
            0x00,
            0x01,
            c.r,
            c.g,
            c.b,
        ];
        let report = build_razer_report(0x0F, 0x02, &args);
        self.handle.send_feature_report(&report)
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx >= self.zones.len() {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        let mut offset = 0usize;
        while offset < colors.len() {
            let chunk = (colors.len() - offset).min(24);
            let mut args = Vec::with_capacity(5 + chunk * 3);
            args.push(0x00); // varstore
            args.push(0x1A + zone_idx as u8); // channel LED ID
            args.push(zone_idx as u8); // row
            args.push(offset as u8); // start col
            args.push((offset + chunk - 1) as u8); // stop col
            for c in &colors[offset..offset + chunk] {
                args.push(c.r);
                args.push(c.g);
                args.push(c.b);
            }
            let report = build_razer_report(0x0F, 0x03, &args);
            self.handle.send_feature_report(&report)?;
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
    fn razer_report_computes_xor_crc() {
        let r = build_razer_report(
            0x0F,
            0x03,
            &[0x00, 0x1A, 0x00, 0x00, 0x00, 0xFF, 0x00, 0xAA],
        );
        assert_eq!(r.len(), RAZER_REPORT_LEN);
        let mut expected_crc = 0u8;
        for &b in &r[3..89] {
            expected_crc ^= b;
        }
        assert_eq!(r[89], expected_crc);

        let handle = MockHidHandle::new();
        let dev = HidDeviceInfo {
            path: "/dev/hidraw11".into(),
            vendor_id: RAZER_VID,
            product_id: RAZER_CHROMA_ARGB_PID,
            serial_number: "RZ01".into(),
            manufacturer: "Razer".into(),
            product: "Razer Chroma ARGB".into(),
            interface_number: 0,
            usage_page: 0,
            usage: 0,
        };
        let mut ctrl = RazerChromaController::new(&dev, Box::new(handle.clone()));
        ctrl.set_zone_leds(0, &[Rgb::new(255, 0, 128)]).unwrap();
        assert_eq!(handle.recorded_feature_writes().len(), 1);
    }
}
