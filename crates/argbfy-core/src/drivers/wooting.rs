//! Wooting One / Two / 60HE / 80HE / UwU RGB USB HID driver (V1/V2/V3 RGB565).

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting One (Legacy)",
        vendor_id: 0x03EB,
        product_id: 0xFF01,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting Two (Legacy)",
        vendor_id: 0x03EB,
        product_id: 0xFF02,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting One (XInput)",
        vendor_id: 0x31E3,
        product_id: 0x1100,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting One (DInput)",
        vendor_id: 0x31E3,
        product_id: 0x1101,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting One (No Gamepad)",
        vendor_id: 0x31E3,
        product_id: 0x1102,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting Two (XInput)",
        vendor_id: 0x31E3,
        product_id: 0x1200,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting Two (DInput)",
        vendor_id: 0x31E3,
        product_id: 0x1201,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting Two (No Gamepad)",
        vendor_id: 0x31E3,
        product_id: 0x1202,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting Two Lekker Edition (XInput)",
        vendor_id: 0x31E3,
        product_id: 0x1210,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting Two Lekker Edition (DInput)",
        vendor_id: 0x31E3,
        product_id: 0x1211,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting Two Lekker Edition (No Gamepad)",
        vendor_id: 0x31E3,
        product_id: 0x1212,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting Two HE (XInput)",
        vendor_id: 0x31E3,
        product_id: 0x1220,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting Two HE (DInput)",
        vendor_id: 0x31E3,
        product_id: 0x1221,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting Two HE (No Gamepad)",
        vendor_id: 0x31E3,
        product_id: 0x1222,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting Two HE (ARM) (XInput)",
        vendor_id: 0x31E3,
        product_id: 0x1230,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting Two HE (ARM) (DInput)",
        vendor_id: 0x31E3,
        product_id: 0x1231,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting Two HE (ARM) (No Gamepad)",
        vendor_id: 0x31E3,
        product_id: 0x1232,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 60HE (XInput)",
        vendor_id: 0x31E3,
        product_id: 0x1300,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 60HE (DInput)",
        vendor_id: 0x31E3,
        product_id: 0x1301,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 60HE (No Gamepad)",
        vendor_id: 0x31E3,
        product_id: 0x1302,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 60HE (ARM) (XInput)",
        vendor_id: 0x31E3,
        product_id: 0x1310,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 60HE (ARM) (DInput)",
        vendor_id: 0x31E3,
        product_id: 0x1311,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 60HE (ARM) (No Gamepad)",
        vendor_id: 0x31E3,
        product_id: 0x1312,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 60HE+ (XInput)",
        vendor_id: 0x31E3,
        product_id: 0x1320,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 60HE+ (DInput)",
        vendor_id: 0x31E3,
        product_id: 0x1321,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 60HE+ (No Gamepad)",
        vendor_id: 0x31E3,
        product_id: 0x1322,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 60HEv2 (XInput)",
        vendor_id: 0x31E3,
        product_id: 0x1340,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 60HEv2 (DInput)",
        vendor_id: 0x31E3,
        product_id: 0x1341,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 60HEv2 (No Gamepad)",
        vendor_id: 0x31E3,
        product_id: 0x1342,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 80HE (XInput)",
        vendor_id: 0x31E3,
        product_id: 0x1400,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 80HE (DInput)",
        vendor_id: 0x31E3,
        product_id: 0x1401,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting 80HE (No Gamepad)",
        vendor_id: 0x31E3,
        product_id: 0x1402,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting UwU RGB (XInput)",
        vendor_id: 0x31E3,
        product_id: 0x1510,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting UwU RGB (DInput)",
        vendor_id: 0x31E3,
        product_id: 0x1511,
    },
    SupportedDevice {
        vendor: "Wooting",
        model: "Wooting UwU RGB (No Gamepad)",
        vendor_id: 0x31E3,
        product_id: 0x1512,
    },
];

pub struct WootingDriver;

impl HidDriverPlugin for WootingDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "wooting",
            vendor: "Wooting",
            protocol: "Wooting HID RGB565 (V1/V2/V3)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        SUPPORTED
            .iter()
            .any(|s| s.vendor_id == dev.vendor_id && s.product_id == dev.product_id)
            && (dev.usage_page == 0x1337 || dev.usage_page == 0xFF55 || dev.usage_page == 0)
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
        let led_count = if model.contains("60HE") {
            61
        } else if model.contains("UwU") {
            14
        } else {
            84
        };
        Ok(Box::new(WootingController {
            handle,
            info: DeviceInfo {
                driver: "wooting".into(),
                vendor: "Wooting".into(),
                name: model,
                description: "Wooting RGB565 HID keyboard".into(),
                device_type: DeviceType::Peripheral,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones: vec![Zone {
                name: "Keyboard".into(),
                zone_type: ZoneType::Matrix,
                leds_count: led_count,
                leds_min: 1,
                leds_max: 126,
            }],
            modes: vec![Mode::direct(1)],
            active_mode: 0,
            leds: vec![Rgb::BLACK; led_count],
        }))
    }
}

pub struct WootingController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl WootingController {
    fn flush(&mut self) -> Result<()> {
        for (part, chunk) in self.leds.chunks(60).enumerate() {
            let mut pkt = [0u8; 129];
            pkt[1] = 0xD0;
            pkt[2] = 0xDA;
            pkt[3] = 0x0B;
            pkt[4] = part as u8;
            for (i, &c) in chunk.iter().enumerate() {
                let rgb565 = (((c.r as u16) & 0xF8) << 8)
                    | (((c.g as u16) & 0xFC) << 3)
                    | ((c.b as u16) >> 3);
                let v = rgb565.to_le_bytes();
                pkt[5 + i * 2] = v[0];
                pkt[6 + i * 2] = v[1];
            }
            self.handle.write(&pkt)?;
        }
        Ok(())
    }
}

impl RgbController for WootingController {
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
    fn wooting_encodes_rgb565_chunks() {
        let mut tr = MockHidTransport::new();
        let handle = MockHidHandle::new();
        tr.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw13".into(),
                vendor_id: 0x31E3,
                product_id: 0x1300,
                serial_number: "W60".into(),
                manufacturer: "Wooting".into(),
                product: "Wooting 60HE".into(),
                interface_number: 1,
                usage_page: 0xFF55,
                usage: 0x0001,
            },
            handle.clone(),
        );
        let devs = tr.enumerate().unwrap();
        let mut ctrl = WootingDriver.open(&devs[0], &tr).unwrap();
        ctrl.set_all_leds(&[Rgb::new(255, 0, 0); 61]).unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 2);
        assert_eq!(&writes[0][5..7], &0xF800u16.to_le_bytes());
    }
}
