//! ASUS ROG USB HID peripherals (keyboards, mice, headsets, mousemats, monitors, docks).

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Throne",
        vendor_id: 0x0B05,
        product_id: 0x18D9,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Throne QI",
        vendor_id: 0x0B05,
        product_id: 0x18C5,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Throne QI GUNDAM",
        vendor_id: 0x0B05,
        product_id: 0x1994,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Scope TKL",
        vendor_id: 0x0B05,
        product_id: 0x190C,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Scope TKL PNK LTD",
        vendor_id: 0x0B05,
        product_id: 0x1954,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Scope RX TKL Wireless Deluxe",
        vendor_id: 0x0B05,
        product_id: 0x1A05,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Scope NX TKL Moonlight White",
        vendor_id: 0x0B05,
        product_id: 0x19D0,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Azoth USB",
        vendor_id: 0x0B05,
        product_id: 0x1A83,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Azoth 2.4GHz",
        vendor_id: 0x0B05,
        product_id: 0x1A85,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Claymore",
        vendor_id: 0x0B05,
        product_id: 0x184D,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Falchion (Wired)",
        vendor_id: 0x0B05,
        product_id: 0x193C,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Falchion (Wireless)",
        vendor_id: 0x0B05,
        product_id: 0x193E,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Flare",
        vendor_id: 0x0B05,
        product_id: 0x1875,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Flare PNK LTD",
        vendor_id: 0x0B05,
        product_id: 0x18CF,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Flare CoD Black Ops 4 Edition",
        vendor_id: 0x0B05,
        product_id: 0x18AF,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Flare II Animate",
        vendor_id: 0x0B05,
        product_id: 0x19FC,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Flare II",
        vendor_id: 0x0B05,
        product_id: 0x19FE,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Scope",
        vendor_id: 0x0B05,
        product_id: 0x18F8,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Scope RX",
        vendor_id: 0x0B05,
        product_id: 0x1951,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Scope RX EVA-02 Edition",
        vendor_id: 0x0B05,
        product_id: 0x1B12,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Scope NX Wireless Deluxe USB",
        vendor_id: 0x0B05,
        product_id: 0x19F6,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Scope NX Wireless Deluxe 2.4GHz",
        vendor_id: 0x0B05,
        product_id: 0x19F8,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Scope II",
        vendor_id: 0x0B05,
        product_id: 0x1AB3,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Scope II RX",
        vendor_id: 0x0B05,
        product_id: 0x1AB5,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Scope II 96 Wireless USB",
        vendor_id: 0x0B05,
        product_id: 0x1AAE,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Scope II 96 RX Wireless USB",
        vendor_id: 0x0B05,
        product_id: 0x1B78,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS TUF Gaming K1",
        vendor_id: 0x0B05,
        product_id: 0x1945,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS TUF Gaming K3",
        vendor_id: 0x0B05,
        product_id: 0x194B,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS TUF Gaming K3 GEN II",
        vendor_id: 0x0B05,
        product_id: 0x1B30,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS TUF Gaming K5",
        vendor_id: 0x0B05,
        product_id: 0x1899,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS TUF Gaming K7",
        vendor_id: 0x0B05,
        product_id: 0x18AA,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS TUF Gaming K3 GEN II MIKU EDITION",
        vendor_id: 0x0B05,
        product_id: 0x1C5E,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix XG27AQ",
        vendor_id: 0x0B05,
        product_id: 0x198C,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix XG27AQM",
        vendor_id: 0x0B05,
        product_id: 0x19BB,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix XG279Q",
        vendor_id: 0x0B05,
        product_id: 0x1919,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix XG27W",
        vendor_id: 0x0B05,
        product_id: 0x1933,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix XG32VC",
        vendor_id: 0x0B05,
        product_id: 0x1968,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG PG32UQ",
        vendor_id: 0x0B05,
        product_id: 0x19B9,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix XG32VQ",
        vendor_id: 0x0B05,
        product_id: 0x186E,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius II Core",
        vendor_id: 0x0B05,
        product_id: 0x18DD,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius II",
        vendor_id: 0x0B05,
        product_id: 0x1845,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius II Origin",
        vendor_id: 0x0B05,
        product_id: 0x1877,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius II Origin PNK LTD",
        vendor_id: 0x0B05,
        product_id: 0x18CD,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius II Origin COD",
        vendor_id: 0x0B05,
        product_id: 0x18B1,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius II Wireless",
        vendor_id: 0x0B05,
        product_id: 0x189E,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius II Wireless",
        vendor_id: 0x0B05,
        product_id: 0x18A0,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius III",
        vendor_id: 0x0B05,
        product_id: 0x197B,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius III Core",
        vendor_id: 0x0B05,
        product_id: 0x1C8D,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius III Wireless USB",
        vendor_id: 0x0B05,
        product_id: 0x197D,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius III Wireless 2.4Ghz",
        vendor_id: 0x0B05,
        product_id: 0x197F,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius III Wireless Bluetooth",
        vendor_id: 0x0B05,
        product_id: 0x1981,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius III Wireless AimPoint USB",
        vendor_id: 0x0B05,
        product_id: 0x1A70,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Gladius III Wireless AimPoint 2.4Ghz",
        vendor_id: 0x0B05,
        product_id: 0x1A72,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Chakram (Wireless)",
        vendor_id: 0x0B05,
        product_id: 0x18E5,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Chakram (Wired)",
        vendor_id: 0x0B05,
        product_id: 0x18E3,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Chakram Core",
        vendor_id: 0x0B05,
        product_id: 0x1958,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Chakram X USB",
        vendor_id: 0x0B05,
        product_id: 0x1A18,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Chakram X 2.4GHz",
        vendor_id: 0x0B05,
        product_id: 0x1A1A,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "Asus ROG Spatha X USB",
        vendor_id: 0x0B05,
        product_id: 0x1977,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "Asus ROG Spatha X 2.4GHz",
        vendor_id: 0x0B05,
        product_id: 0x1979,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Pugio",
        vendor_id: 0x0B05,
        product_id: 0x1846,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Pugio II (Wired)",
        vendor_id: 0x0B05,
        product_id: 0x1906,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Pugio II (Wireless)",
        vendor_id: 0x0B05,
        product_id: 0x1908,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Impact",
        vendor_id: 0x0B05,
        product_id: 0x1847,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Impact II",
        vendor_id: 0x0B05,
        product_id: 0x18E1,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Impact II Electro Punk",
        vendor_id: 0x0B05,
        product_id: 0x1956,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Impact II Moonlight White",
        vendor_id: 0x0B05,
        product_id: 0x19D2,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Impact II Wireless USB",
        vendor_id: 0x0B05,
        product_id: 0x1947,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Impact II Wireless 2.4 Ghz",
        vendor_id: 0x0B05,
        product_id: 0x1949,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Impact III",
        vendor_id: 0x0B05,
        product_id: 0x1A88,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Keris",
        vendor_id: 0x0B05,
        product_id: 0x195C,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Keris Wireless USB",
        vendor_id: 0x0B05,
        product_id: 0x195E,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Keris Wireless 2.4Ghz",
        vendor_id: 0x0B05,
        product_id: 0x1960,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Keris Wireless Bluetooth",
        vendor_id: 0x0B05,
        product_id: 0x1962,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Keris Wireless AimPoint USB",
        vendor_id: 0x0B05,
        product_id: 0x1A66,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Keris Wireless AimPoint 2.4Ghz",
        vendor_id: 0x0B05,
        product_id: 0x1A68,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS TUF Gaming M3",
        vendor_id: 0x0B05,
        product_id: 0x1910,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS TUF Gaming M3 Gen II",
        vendor_id: 0x0B05,
        product_id: 0x1A9B,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS TUF Gaming M5",
        vendor_id: 0x0B05,
        product_id: 0x1898,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix Evolve",
        vendor_id: 0x0B05,
        product_id: 0x185B,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Spatha Wired",
        vendor_id: 0x0B05,
        product_id: 0x181C,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Spatha Wireless",
        vendor_id: 0x0B05,
        product_id: 0x1824,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Balteus",
        vendor_id: 0x0B05,
        product_id: 0x1891,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Balteus Qi",
        vendor_id: 0x0B05,
        product_id: 0x1890,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Ally",
        vendor_id: 0x0B05,
        product_id: 0x1ABE,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Ally X",
        vendor_id: 0x0B05,
        product_id: 0x1B4C,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Omni Receiver",
        vendor_id: 0x0B05,
        product_id: 0x1ACE,
    },
    SupportedDevice {
        vendor: "ASUS ROG",
        model: "ASUS ROG Strix LC",
        vendor_id: 0x0B05,
        product_id: 0x879E,
    },
];

pub struct AsusRogPeripheralDriver;

impl HidDriverPlugin for AsusRogPeripheralDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "asus-rog-peripherals",
            vendor: "ASUS ROG",
            protocol: "ASUS ROG Aura Peripheral HID",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        SUPPORTED
            .iter()
            .any(|s| s.vendor_id == dev.vendor_id && s.product_id == dev.product_id)
            && (dev.usage_page >= 0xFF00 || dev.interface_number == 0 || dev.usage_page == 0)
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
        Ok(Box::new(AsusRogPeripheralController {
            handle,
            info: DeviceInfo {
                driver: "asus-rog-peripherals".into(),
                vendor: "ASUS ROG".into(),
                name: model,
                description: "ASUS ROG Aura USB peripheral".into(),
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
            modes: vec![Mode::direct(0)],
            active_mode: 0,
            leds: vec![Rgb::BLACK],
        }))
    }
}

pub struct AsusRogPeripheralController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl AsusRogPeripheralController {
    fn flush(&mut self) -> Result<()> {
        let c = self.leds.first().copied().unwrap_or(Rgb::BLACK);
        let mut pkt = [0u8; 65];
        pkt[1] = 0x51;
        pkt[2] = 0x28;
        pkt[6] = 0x04;
        pkt[7] = c.r;
        pkt[8] = c.g;
        pkt[9] = c.b;
        self.handle.write(&pkt)?;
        Ok(())
    }
}

impl RgbController for AsusRogPeripheralController {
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
    fn asus_rog_peripheral_writes_aura_packet() {
        let mut tr = MockHidTransport::new();
        let handle = MockHidHandle::new();
        tr.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw17".into(),
                vendor_id: SUPPORTED[0].vendor_id,
                product_id: SUPPORTED[0].product_id,
                serial_number: "ROG1".into(),
                manufacturer: "ASUSTeK".into(),
                product: SUPPORTED[0].model.into(),
                interface_number: 0,
                usage_page: 0xFF00,
                usage: 0x0001,
            },
            handle.clone(),
        );
        let devs = tr.enumerate().unwrap();
        let mut ctrl = AsusRogPeripheralDriver.open(&devs[0], &tr).unwrap();
        ctrl.set_all_leds(&[Rgb::new(0x00, 0xFF, 0x80)]).unwrap();
        assert_eq!(
            &handle.recorded_writes()[0][1..10],
            &[0x51, 0x28, 0x00, 0x00, 0x00, 0x04, 0x00, 0xFF, 0x80]
        );
    }
}
