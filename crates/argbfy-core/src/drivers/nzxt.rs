//! NZXT Hue 2, Smart Device V2, and RGB & Fan Controller USB HID driver.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const NZXT_VID: u16 = 0x1E71;
const PACKET_LEN: usize = 64;
const LEDS_PER_CHUNK: usize = 20;

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "NZXT",
        model: "Kraken X2 Series",
        vendor_id: NZXT_VID,
        product_id: 0x170E,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "Kraken M2 Series",
        vendor_id: NZXT_VID,
        product_id: 0x1715,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "Hue 2",
        vendor_id: NZXT_VID,
        product_id: 0x2001,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "Hue 2 Ambient",
        vendor_id: NZXT_VID,
        product_id: 0x2002,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "Hue 2 Motherboard (0x2005)",
        vendor_id: NZXT_VID,
        product_id: 0x2005,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "Smart Device V2 (0x2006)",
        vendor_id: NZXT_VID,
        product_id: 0x2006,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "Kraken X3 Series",
        vendor_id: NZXT_VID,
        product_id: 0x2007,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "RGB & Fan Controller (0x2009)",
        vendor_id: NZXT_VID,
        product_id: 0x2009,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "Hue 2 Motherboard",
        vendor_id: NZXT_VID,
        product_id: 0x200B,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "Smart Device V2 (0x200D)",
        vendor_id: NZXT_VID,
        product_id: 0x200D,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "RGB & Fan Controller (0x200E)",
        vendor_id: NZXT_VID,
        product_id: 0x200E,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "Smart Device V2 (0x200F)",
        vendor_id: NZXT_VID,
        product_id: 0x200F,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "RGB & Fan Controller (0x2010)",
        vendor_id: NZXT_VID,
        product_id: 0x2010,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "RGB & Fan Controller (0x2011)",
        vendor_id: NZXT_VID,
        product_id: 0x2011,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "RGB Controller (0x2012)",
        vendor_id: NZXT_VID,
        product_id: 0x2012,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "Kraken X3 Series RGB",
        vendor_id: NZXT_VID,
        product_id: 0x2014,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "RGB & Fan Controller (0x2019)",
        vendor_id: NZXT_VID,
        product_id: 0x2019,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "B650E Motherboard",
        vendor_id: NZXT_VID,
        product_id: 0x201B,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "RGB & Fan Controller (0x201F)",
        vendor_id: NZXT_VID,
        product_id: 0x201F,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "RGB & Fan Controller (0x2020)",
        vendor_id: NZXT_VID,
        product_id: 0x2020,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "RGB Controller (0x2021)",
        vendor_id: NZXT_VID,
        product_id: 0x2021,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "RGB & Fan Controller 2024",
        vendor_id: NZXT_VID,
        product_id: 0x2022,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "Kraken 2024 Elite RGB",
        vendor_id: NZXT_VID,
        product_id: 0x3012,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "Kraken 2024 Plus",
        vendor_id: NZXT_VID,
        product_id: 0x3014,
    },
];

pub struct NzxtDriver;

impl HidDriverPlugin for NzxtDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "nzxt-hue2",
            vendor: "NZXT",
            protocol: "NZXT Hue 2 64-byte GRB HID reports (0x22/0x28)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        dev.vendor_id == NZXT_VID && SUPPORTED.iter().any(|d| d.product_id == dev.product_id)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(NzxtController::new(dev, handle)))
    }
}

pub struct NzxtController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl NzxtController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Self {
        let (model, channels) = match dev.product_id {
            0x2001 => ("Hue 2", 4),
            0x2006 | 0x200D => ("Smart Device V2", 2),
            0x2009 => ("RGB & Fan Controller", 2),
            0x200B => ("RGB Controller", 3),
            0x2011 => ("RGB & Fan Controller V2", 6),
            _ => ("Hue 2 Compatible", 2),
        };
        let zones = (1..=channels)
            .map(|ch| Zone {
                name: format!("RGB Channel {ch}"),
                zone_type: ZoneType::Linear,
                leds_count: 40,
                leds_min: 0,
                leds_max: 40,
            })
            .collect();

        Self {
            handle,
            info: DeviceInfo {
                driver: "nzxt-hue2".to_string(),
                vendor: "NZXT".to_string(),
                name: format!("NZXT {model}"),
                description: "NZXT Hue 2 / Smart Device USB Controller".to_string(),
                device_type: DeviceType::FanHub,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones,
            modes: vec![
                Mode::direct(0),
                Mode::hardware_effect("Static", 0x00, true),
                Mode::hardware_effect("Breathing", 0x07, true),
                Mode::hardware_effect("Spectrum Wave", 0x02, false),
                Mode::hardware_effect("Off", 0xFF, false),
            ],
            active_mode: 0,
        }
    }
}

impl RgbController for NzxtController {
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
        _brightness_pct: Option<u8>,
    ) -> Result<()> {
        let mode = self.modes.get(mode_idx).cloned().ok_or_else(|| {
            ControllerError::UnsupportedMode(mode_idx.to_string(), self.info.name.clone())
        })?;
        self.active_mode = mode_idx;
        let c = if mode.name == "Off" {
            Rgb::BLACK
        } else {
            color.unwrap_or(Rgb::new(0, 180, 255))
        };
        for ch in 0..self.zones.len() {
            let mut pkt = [0u8; PACKET_LEN];
            pkt[0] = 0x28;
            pkt[1] = 0x03;
            pkt[2] = 1u8 << (ch as u8);
            pkt[3] = 0xFF;
            pkt[4] = mode.value as u8;
            pkt[5] = 0x02;
            pkt[12] = c.g;
            pkt[13] = c.r;
            pkt[14] = c.b;
            self.handle.write(&pkt)?;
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
        let ch_mask = 1u8 << (zone_idx as u8);
        for (chunk_idx, chunk) in colors.chunks(LEDS_PER_CHUNK).enumerate() {
            let mut pkt = [0u8; PACKET_LEN];
            pkt[0] = 0x22;
            pkt[1] = if chunk_idx == 0 { 0x10 } else { 0x11 };
            pkt[2] = ch_mask;
            pkt[3] = 0x00;
            for (i, c) in chunk.iter().enumerate() {
                let off = 4 + i * 3;
                pkt[off] = c.g;
                pkt[off + 1] = c.r;
                pkt[off + 2] = c.b;
            }
            self.handle.write(&pkt)?;
        }
        let mut apply = [0u8; PACKET_LEN];
        apply[0] = 0x22;
        apply[1] = 0xA0;
        apply[2] = ch_mask;
        self.handle.write(&apply)?;
        self.active_mode = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockHidHandle;

    #[test]
    fn nzxt_encodes_grb_direct_and_apply_packet() {
        let handle = MockHidHandle::new();
        let dev = HidDeviceInfo {
            path: "/dev/hidraw3".into(),
            vendor_id: NZXT_VID,
            product_id: 0x2009,
            serial_number: "NZ01".into(),
            manufacturer: "NZXT".into(),
            product: "RGB & Fan Controller".into(),
            interface_number: 0,
            usage_page: 0,
            usage: 0,
        };
        let mut ctrl = NzxtController::new(&dev, Box::new(handle.clone()));
        ctrl.set_zone_leds(0, &[Rgb::new(0xAA, 0xBB, 0xCC)])
            .unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0][0], 0x22);
        assert_eq!(writes[0][4], 0xBB);
        assert_eq!(writes[0][5], 0xAA);
        assert_eq!(writes[0][6], 0xCC);
        assert_eq!(writes[1][1], 0xA0);
    }
}
