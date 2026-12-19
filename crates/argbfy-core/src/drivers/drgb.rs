//! DRGB / DeepRGB / Airgoo / YICO USB HID ARGB controller driver.
//!
//! Protocol matches OpenRGB's DRGBController:
//! - V4/V5 (VID 0x2486) sends 1025-byte packets with header [0x00, i+100, total+99, hi, lo, RGB...].
//! - V2/V3 (VID 0x2023 / 0x1368) sends 65-byte packets chunked at 20 LEDs (0x64 array prefix).

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

const DRGB_V4_VID: u16 = 0x2486;
const DRGB_V23_VID: u16 = 0x2023;
const YICO_VID: u16 = 0x1368;

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB LED V4",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3608,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB ULTRA V4F",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3616,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB CORE V4F",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3628,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB SIG V4F",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3636,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "Airgoo AG-DRGB04",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3204,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "Airgoo AG-DRGB16",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3216,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "Airgoo AG-DRGB08",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3F08,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "Airgoo AG-F8-DRGB08",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3F16,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "Airgoo AG-F12-DRGB16",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3F28,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB L8 V5",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3208,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB U16 V5",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3215,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB U16 V5F",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3217,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB C16 V5",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3228,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB C16 V5F",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3229,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB S16 V5F",
        vendor_id: DRGB_V4_VID,
        product_id: 0x3232,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "YICO 16 ELITE",
        vendor_id: DRGB_V4_VID,
        product_id: 0x1616,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB LED V3",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1209,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB Ultra V3",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1221,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB CORE V3",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1226,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB E8 F",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1408,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB E8",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1407,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB E16",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1416,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "NEEDMAX 10 ELITE",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1410,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "JPU ELITE",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1412,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB LED Controller",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1208,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB ULTRA",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1220,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB SIG AB",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1210,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB SIG CD",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1211,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "DeepRGB Strimer Controller",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1215,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "YICO 14 LCD",
        vendor_id: DRGB_V23_VID,
        product_id: 0x1614,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "YICO 8 ELITE",
        vendor_id: YICO_VID,
        product_id: 0x6077,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "YICO 08 ELITE (0x6078)",
        vendor_id: YICO_VID,
        product_id: 0x6078,
    },
    SupportedDevice {
        vendor: "DRGB",
        model: "YICO 08 ELITE (0x6079)",
        vendor_id: YICO_VID,
        product_id: 0x6079,
    },
];

pub struct DrgbDriver;

impl HidDriverPlugin for DrgbDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "drgb-hid",
            vendor: "DRGB",
            protocol: "USB HID (DeepRGB / Airgoo / YICO ARGB)",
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
        Ok(Box::new(DrgbController::new(dev, handle)))
    }
}

pub struct DrgbController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    is_v4: bool,
    zone_buffers: Vec<Vec<Rgb>>,
}

impl DrgbController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Self {
        let is_v4 = dev.vendor_id == DRGB_V4_VID;
        let channels = match dev.product_id {
            0x3204 => 4,
            0x1215 => 6,
            0x3608 | 0x3F08 | 0x3F16 | 0x3208 | 0x1407 | 0x1408 | 0x1208 | 0x1209 | 0x6077
            | 0x6078 | 0x6079 => 8,
            0x1410 => 10,
            0x1412 => 12,
            0x1614 => 14,
            _ => 16,
        };
        let default_leds = 16;
        let zones: Vec<Zone> = (0..channels)
            .map(|i| Zone {
                name: format!("Channel {}", i + 1),
                zone_type: ZoneType::Linear,
                leds_count: default_leds,
                leds_min: 0,
                leds_max: 256,
            })
            .collect();
        let zone_buffers = vec![vec![Rgb::BLACK; default_leds]; channels];

        let model_name = SUPPORTED
            .iter()
            .find(|d| d.vendor_id == dev.vendor_id && d.product_id == dev.product_id)
            .map(|d| d.model)
            .unwrap_or("DRGB ARGB Controller");

        Self {
            handle,
            info: DeviceInfo {
                driver: "drgb-hid".to_string(),
                vendor: "DRGB".to_string(),
                name: if dev.product.is_empty() {
                    model_name.to_string()
                } else {
                    dev.product.clone()
                },
                description: format!("DRGB {channels}-channel ARGB HID controller"),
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
            is_v4,
            zone_buffers,
        }
    }

    fn flush_all(&mut self) -> Result<()> {
        let mut flat: Vec<u8> = Vec::new();
        let mut total_leds = 0usize;
        for buf in &self.zone_buffers {
            total_leds += buf.len();
            for c in buf {
                flat.push(c.r);
                flat.push(c.g);
                flat.push(c.b);
            }
        }
        if total_leds == 0 {
            return Ok(());
        }

        if self.is_v4 {
            let chunks: Vec<&[u8]> = flat.chunks(1020).collect();
            let total_pkts = chunks.len();
            let mut rem = total_leds;
            for (i, chunk) in chunks.into_iter().enumerate() {
                let mut pkt = vec![0u8; 1025];
                let pkt_leds = chunk.len() / 3;
                pkt[1] = (i + 100) as u8;
                pkt[2] = (total_pkts + 99) as u8;
                pkt[3] = u8::from(rem >= 256);
                pkt[4] = (rem.min(340) % 256) as u8;
                pkt[5..5 + chunk.len()].copy_from_slice(chunk);
                self.handle.write(&pkt)?;
                rem = rem.saturating_sub(pkt_leds);
            }
        } else {
            let chunks: Vec<&[u8]> = flat.chunks(60).collect();
            let total_pkts = chunks.len();
            for (i, chunk) in chunks.into_iter().enumerate() {
                let mut pkt = [0u8; 65];
                let is_last = i + 1 == total_pkts;
                pkt[1] = if is_last {
                    (0x64u16 + 100 + i as u16) as u8
                } else {
                    (0x64u16 + i as u16) as u8
                };
                pkt[5..5 + chunk.len()].copy_from_slice(chunk);
                self.handle.write(&pkt)?;
            }
        }
        Ok(())
    }
}

impl RgbController for DrgbController {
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
        self.zone_buffers[zone_idx].resize(new_size, Rgb::BLACK);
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
        for buf in &mut self.zone_buffers {
            buf.fill(fill);
        }
        self.flush_all()
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx >= self.zones.len() {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        if colors.is_empty() {
            return Ok(());
        }
        self.zone_buffers[zone_idx] = colors.to_vec();
        self.zones[zone_idx].leds_count = colors.len();
        self.flush_all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockHidHandle;

    #[test]
    fn drgb_v4_sends_1025_byte_packet_with_v4_header() {
        let handle = MockHidHandle::new();
        let dev = HidDeviceInfo {
            path: "/dev/hidraw-drgb4".into(),
            vendor_id: 0x2486,
            product_id: 0x3204,
            serial_number: "DR4".into(),
            manufacturer: "Airgoo".into(),
            product: "Airgoo AG-DRGB04".into(),
            interface_number: 0,
            usage_page: 0,
            usage: 0,
        };
        let mut ctrl = DrgbController::new(&dev, Box::new(handle.clone()));
        assert_eq!(ctrl.zones().len(), 4);
        ctrl.set_zone_leds(0, &[Rgb::new(0xAA, 0xBB, 0xCC)])
            .unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].len(), 1025);
        assert_eq!(writes[0][1], 100);
        assert_eq!(writes[0][2], 100);
        assert_eq!(&writes[0][5..8], &[0xAA, 0xBB, 0xCC]);
    }

    #[test]
    fn drgb_v3_chunks_65_byte_fs_packets_and_marks_last() {
        let handle = MockHidHandle::new();
        let dev = HidDeviceInfo {
            path: "/dev/hidraw-drgb3".into(),
            vendor_id: 0x2023,
            product_id: 0x1209,
            serial_number: "DR3".into(),
            manufacturer: "DRGB".into(),
            product: "DeepRGB LED V3".into(),
            interface_number: 0,
            usage_page: 0,
            usage: 0,
        };
        let mut ctrl = DrgbController::new(&dev, Box::new(handle.clone()));
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3); 16]).unwrap();
        let writes = handle.recorded_writes();
        assert!(writes.len() >= 2);
        assert_eq!(writes[0].len(), 65);
        assert_eq!(writes[0][1], 0x64);
        let last = writes.last().unwrap();
        assert_eq!(last[1], (0x64u16 + 100 + (writes.len() - 1) as u16) as u8);
    }
}
