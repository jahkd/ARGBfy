//! HyperX Alloy keyboards, Pulsefire mice, and QuadCast microphones USB HID driver.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Alloy Elite 2",
        vendor_id: 0x0951,
        product_id: 0x1711,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Alloy Elite 2 (HP)",
        vendor_id: 0x03F0,
        product_id: 0x058F,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Alloy Elite RGB",
        vendor_id: 0x0951,
        product_id: 0x16BE,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Alloy FPS RGB",
        vendor_id: 0x0951,
        product_id: 0x16DC,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Alloy Origins 60",
        vendor_id: 0x0951,
        product_id: 0x1734,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Alloy Origins 60 (HP)",
        vendor_id: 0x03F0,
        product_id: 0x0C8E,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Alloy Origins 65 (HP)",
        vendor_id: 0x03F0,
        product_id: 0x038F,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Alloy Origins",
        vendor_id: 0x0951,
        product_id: 0x16E5,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Alloy Origins (HP)",
        vendor_id: 0x03F0,
        product_id: 0x0591,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Alloy Origins Core",
        vendor_id: 0x0951,
        product_id: 0x16E6,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Alloy Origins Core (HP)",
        vendor_id: 0x03F0,
        product_id: 0x098F,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Eve 1800 (HP)",
        vendor_id: 0x03F0,
        product_id: 0x08C2,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Origins 2 65 (HP)",
        vendor_id: 0x03F0,
        product_id: 0x0CC2,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Pulsefire Surge",
        vendor_id: 0x0951,
        product_id: 0x16D3,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Pulsefire Surge (HP)",
        vendor_id: 0x03F0,
        product_id: 0x0490,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Pulsefire FPS Pro",
        vendor_id: 0x0951,
        product_id: 0x16D7,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Pulsefire Core",
        vendor_id: 0x0951,
        product_id: 0x16DE,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Pulsefire Core (HP)",
        vendor_id: 0x03F0,
        product_id: 0x0D8F,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Pulsefire Dart (Wireless)",
        vendor_id: 0x0951,
        product_id: 0x16E1,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Pulsefire Dart (Wireless)",
        vendor_id: 0x03F0,
        product_id: 0x068E,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Pulsefire Dart (Wired)",
        vendor_id: 0x0951,
        product_id: 0x16E2,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Pulsefire Dart (Wired)",
        vendor_id: 0x03F0,
        product_id: 0x088E,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Pulsefire Raid",
        vendor_id: 0x0951,
        product_id: 0x16E4,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Pulsefire Haste",
        vendor_id: 0x03F0,
        product_id: 0x0F8F,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX Pulsefire Haste",
        vendor_id: 0x0951,
        product_id: 0x1727,
    },
    SupportedDevice {
        vendor: "HyperX",
        model: "HyperX QuadCast 2 S",
        vendor_id: 0x03F0,
        product_id: 0x02B5,
    },
];

pub struct HyperXDriver;

impl HidDriverPlugin for HyperXDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "hyperx",
            vendor: "HyperX",
            protocol: "HyperX HID RGB",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        SUPPORTED
            .iter()
            .any(|s| s.vendor_id == dev.vendor_id && s.product_id == dev.product_id)
            && (dev.interface_number <= 1 || dev.usage_page >= 0xFF00)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        let model = SUPPORTED
            .iter()
            .find(|s| s.vendor_id == dev.vendor_id && s.product_id == dev.product_id)
            .map(|s| s.model.to_string())
            .unwrap_or_else(|| dev.product.clone());
        Ok(Box::new(HyperXController {
            handle,
            info: DeviceInfo {
                driver: "hyperx".into(),
                vendor: "HyperX".into(),
                name: model,
                description: "HyperX HID RGB peripheral".into(),
                device_type: DeviceType::Peripheral,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones: vec![Zone {
                name: "Primary".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            }],
            modes: vec![Mode::direct(1)],
            active_mode: 0,
            leds: vec![Rgb::BLACK],
        }))
    }
}

pub struct HyperXController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl HyperXController {
    fn flush(&mut self) -> Result<()> {
        let c = self.leds.first().copied().unwrap_or(Rgb::BLACK);
        let mut pkt = [0u8; 65];
        pkt[1] = 0x07;
        pkt[2] = 0x02;
        pkt[3] = 0xFF;
        pkt[4] = c.r;
        pkt[5] = c.g;
        pkt[6] = c.b;
        self.handle.send_feature_report(&pkt)?;
        Ok(())
    }
}

impl RgbController for HyperXController {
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
        let zones_len = self.zones.len();
        let zone = self
            .zones
            .get_mut(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, zones_len))?;
        if !(zone.leds_min..=zone.leds_max).contains(&new_size) {
            return Err(ControllerError::InvalidZoneSize {
                zone: zone.name.clone(),
                size: new_size,
                min: zone.leds_min,
                max: zone.leds_max,
            });
        }
        zone.leds_count = new_size;
        self.leds.resize(new_size, Rgb::BLACK);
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

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        for (dst, &src) in self.leds.iter_mut().zip(colors.iter()) {
            *dst = src;
        }
        self.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockHidHandle, MockHidTransport};
    #[test]
    fn hyperx_sends_feature_report() {
        let mut tr = MockHidTransport::new();
        let handle = MockHidHandle::new();
        tr.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw12".into(),
                vendor_id: SUPPORTED[0].vendor_id,
                product_id: SUPPORTED[0].product_id,
                serial_number: "HX1".into(),
                manufacturer: "HyperX".into(),
                product: SUPPORTED[0].model.into(),
                interface_number: 1,
                usage_page: 0xFF90,
                usage: 0x0001,
            },
            handle.clone(),
        );
        let devs = tr.enumerate().unwrap();
        let mut ctrl = HyperXDriver.open(&devs[0], &tr).unwrap();
        ctrl.set_all_leds(&[Rgb::new(0xCC, 0x00, 0x22)]).unwrap();
        assert_eq!(
            &handle.recorded_feature_writes()[0][1..7],
            &[0x07, 0x02, 0xFF, 0xCC, 0x00, 0x22]
        );
    }
}
