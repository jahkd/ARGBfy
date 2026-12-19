//! Logitech G HID++ 2.0 Lightsync RGB Effects (0x8070 / 0x8071) USB HID driver.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G213",
        vendor_id: 0x046D,
        product_id: 0xC336,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G813 RGB Mechanical Gaming Keyboard",
        vendor_id: 0x046D,
        product_id: 0xC232,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G815 RGB Mechanical Gaming Keyboard",
        vendor_id: 0x046D,
        product_id: 0xC33F,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G915 Wireless RGB Mechanical Gaming Keyboard",
        vendor_id: 0x046D,
        product_id: 0xC541,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G915 Wireless RGB Mechanical Gaming Keyboard (Receiver 2)",
        vendor_id: 0x046D,
        product_id: 0xC547,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G915 Wireless RGB Mechanical Gaming Keyboard (Wired)",
        vendor_id: 0x046D,
        product_id: 0xC33E,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G915TKL Wireless RGB Mechanical Gaming Keyboard",
        vendor_id: 0x046D,
        product_id: 0xC545,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G915TKL Wireless RGB Mechanical Gaming Keyboard (Wired)",
        vendor_id: 0x046D,
        product_id: 0xC343,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G203 Prodigy",
        vendor_id: 0x046D,
        product_id: 0xC084,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G203 Lightsync",
        vendor_id: 0x046D,
        product_id: 0xC092,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G203 Lightsync",
        vendor_id: 0x046D,
        product_id: 0xC09D,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G303 Daedalus Apex",
        vendor_id: 0x046D,
        product_id: 0xC080,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G403 HERO",
        vendor_id: 0x046D,
        product_id: 0xC08F,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G600 Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0xC24A,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G Pro Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0xC085,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G Pro HERO Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0xC08C,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G933 Lightsync Headset",
        vendor_id: 0x046D,
        product_id: 0x0A5B,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech X56 Rhino Hotas Joystick",
        vendor_id: 0x0738,
        product_id: 0x2221,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech X56 Rhino Hotas Throttle",
        vendor_id: 0x0738,
        product_id: 0xA221,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech Lightspeed Receiver",
        vendor_id: 0x046D,
        product_id: 0xC539,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G Powerplay Mousepad",
        vendor_id: 0x046D,
        product_id: 0xC53A,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G403 Wireless Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0x405D,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G502 Wireless Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0x407F,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G703 Wireless Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0x4070,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G703 HERO Wireless Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0x4086,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G900 Wireless Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0x4053,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G903 Wireless Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0x4067,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G903 HERO Wireless Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0x4087,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G Pro Wireless Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0x4079,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech Powerplay Mat",
        vendor_id: 0x046D,
        product_id: 0x405F,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G502 Wireless Gaming Mouse (wired)",
        vendor_id: 0x046D,
        product_id: 0xC08D,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G502 Proteus Spectrum Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0xC332,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G502 HERO Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0xC08B,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G403 Prodigy Gaming Mouse",
        vendor_id: 0x046D,
        product_id: 0xC083,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G403 Wireless Gaming Mouse (wired)",
        vendor_id: 0x046D,
        product_id: 0xC082,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G703 Wireless Gaming Mouse (wired)",
        vendor_id: 0x046D,
        product_id: 0xC087,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G703 HERO Wireless Gaming Mouse (wired)",
        vendor_id: 0x046D,
        product_id: 0xC090,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G900 Wireless Gaming Mouse (wired)",
        vendor_id: 0x046D,
        product_id: 0xC081,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G903 Wireless Gaming Mouse (wired)",
        vendor_id: 0x046D,
        product_id: 0xC086,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G903 HERO Wireless Gaming Mouse (wired)",
        vendor_id: 0x046D,
        product_id: 0xC091,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G Pro Wireless Gaming Mouse (wired)",
        vendor_id: 0x046D,
        product_id: 0xC088,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G633 Gaming Headset",
        vendor_id: 0x046D,
        product_id: 0x0A5C,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G635 Gaming Headset",
        vendor_id: 0x046D,
        product_id: 0x0A89,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G733 Gaming Headset",
        vendor_id: 0x046D,
        product_id: 0x0AB5,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G733 Gaming Headset",
        vendor_id: 0x046D,
        product_id: 0x0AFE,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G733 Gaming Headset",
        vendor_id: 0x046D,
        product_id: 0x0B1F,
    },
    SupportedDevice {
        vendor: "Logitech G",
        model: "Logitech G935 Gaming Headset",
        vendor_id: 0x046D,
        product_id: 0x0A87,
    },
];

pub struct LogitechDriver;

impl HidDriverPlugin for LogitechDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "logitech-hidpp",
            vendor: "Logitech G",
            protocol: "HID++ 2.0 Lightsync (0x8070/0x8071)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        SUPPORTED
            .iter()
            .any(|s| s.vendor_id == dev.vendor_id && s.product_id == dev.product_id)
            && (dev.usage_page == 0xFF00 || dev.usage_page == 0xFF43 || dev.usage_page == 0)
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
        Ok(Box::new(LogitechController {
            handle,
            info: DeviceInfo {
                driver: "logitech-hidpp".into(),
                vendor: "Logitech G".into(),
                name: model,
                description: "Logitech G HID++ 2.0 Lightsync peripheral".into(),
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
            modes: vec![
                Mode::direct(1),
                Mode::hardware_effect("Breathing", 2, true),
                Mode::hardware_effect("Spectrum Cycle", 3, false),
            ],
            active_mode: 0,
            leds: vec![Rgb::BLACK],
        }))
    }
}

pub struct LogitechController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl LogitechController {
    fn flush(&mut self) -> Result<()> {
        let c = self.leds.first().copied().unwrap_or(Rgb::BLACK);
        let mut pkt = [0u8; 20];
        pkt[0] = 0x11; // HID++ long report
        pkt[1] = 0xFF; // wired device index
        pkt[2] = 0x0E; // RGB effects feature index
        pkt[3] = 0x1E; // set LED effect
        pkt[4] = 0x00; // zone 0
        pkt[5] = self.modes[self.active_mode].value as u8;
        pkt[6] = c.r;
        pkt[7] = c.g;
        pkt[8] = c.b;
        self.handle.write(&pkt)?;
        Ok(())
    }
}

impl RgbController for LogitechController {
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
    fn logitech_writes_hidpp_lightsync() {
        let mut tr = MockHidTransport::new();
        let handle = MockHidHandle::new();
        tr.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw10".into(),
                vendor_id: 0x046D,
                product_id: SUPPORTED[0].product_id,
                serial_number: "L1".into(),
                manufacturer: "Logitech".into(),
                product: SUPPORTED[0].model.into(),
                interface_number: 1,
                usage_page: 0xFF00,
                usage: 0x0002,
            },
            handle.clone(),
        );
        let devs = tr.enumerate().unwrap();
        let mut ctrl = LogitechDriver.open(&devs[0], &tr).unwrap();
        ctrl.set_all_leds(&[Rgb::new(0x00, 0xAA, 0xFF)]).unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 1);
        assert_eq!(
            &writes[0][0..9],
            &[0x11, 0xFF, 0x0E, 0x1E, 0x00, 0x01, 0x00, 0xAA, 0xFF]
        );
    }
}
