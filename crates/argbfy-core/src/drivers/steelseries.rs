//! SteelSeries Rival / Apex / Siberia / Arctis USB HID RGB driver (0x1038).

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 3 Wireless",
        vendor_id: 0x1038,
        product_id: 0x1838,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 3 Wireless Wired",
        vendor_id: 0x1038,
        product_id: 0x183A,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 3 CS2 Dragon Lore Edition Wireless",
        vendor_id: 0x1038,
        product_id: 0x1878,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 3 CS2 Dragon Lore Edition Wireless Wired",
        vendor_id: 0x1038,
        product_id: 0x187A,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 3 Wireless Gen 2",
        vendor_id: 0x1038,
        product_id: 0x1890,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 3 Wired",
        vendor_id: 0x1038,
        product_id: 0x1836,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 5 Wireless",
        vendor_id: 0x1038,
        product_id: 0x1852,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 5 Wireless Wired",
        vendor_id: 0x1038,
        product_id: 0x1854,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 5 Destiny 2 Edition Wireless",
        vendor_id: 0x1038,
        product_id: 0x185C,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 5 Destiny 2 Edition Wireless Wired",
        vendor_id: 0x1038,
        product_id: 0x185E,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 5 Diablo IV Edition Wireless",
        vendor_id: 0x1038,
        product_id: 0x1860,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 5 Diablo IV Edition Wireless Wired",
        vendor_id: 0x1038,
        product_id: 0x1862,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 5 Wired",
        vendor_id: 0x1038,
        product_id: 0x1850,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 9 Wireless",
        vendor_id: 0x1038,
        product_id: 0x1858,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Aerox 9 Wireless Wired",
        vendor_id: 0x1038,
        product_id: 0x185A,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 100",
        vendor_id: 0x1038,
        product_id: 0x1702,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 100 DotA 2 Edition",
        vendor_id: 0x1038,
        product_id: 0x170C,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 105",
        vendor_id: 0x1038,
        product_id: 0x1814,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 106",
        vendor_id: 0x1038,
        product_id: 0x1816,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 110",
        vendor_id: 0x1038,
        product_id: 0x1729,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 300",
        vendor_id: 0x1038,
        product_id: 0x1710,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "Acer Predator Gaming Mouse (Rival 300)",
        vendor_id: 0x1038,
        product_id: 0x1714,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 300 CS:GO Fade Edition",
        vendor_id: 0x1038,
        product_id: 0x1394,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 300 CS:GO Fade Edition (stm32)",
        vendor_id: 0x1038,
        product_id: 0x1716,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 300 CS:GO Hyperbeast Edition",
        vendor_id: 0x1038,
        product_id: 0x171A,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 300 Dota 2 Edition",
        vendor_id: 0x1038,
        product_id: 0x1392,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 300 HP Omen Edition",
        vendor_id: 0x1038,
        product_id: 0x1718,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 310",
        vendor_id: 0x1038,
        product_id: 0x1720,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 310 CS:GO Howl Edition",
        vendor_id: 0x1038,
        product_id: 0x171E,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 310 PUBG Edition",
        vendor_id: 0x1038,
        product_id: 0x1736,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 600",
        vendor_id: 0x1038,
        product_id: 0x1724,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 600 Dota 2 Edition",
        vendor_id: 0x1038,
        product_id: 0x172E,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 650",
        vendor_id: 0x1038,
        product_id: 0x172B,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 650 Wireless",
        vendor_id: 0x1038,
        product_id: 0x1726,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 700",
        vendor_id: 0x1038,
        product_id: 0x1700,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 710",
        vendor_id: 0x1038,
        product_id: 0x1730,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 3 (Old Firmware)",
        vendor_id: 0x1038,
        product_id: 0x1824,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 3",
        vendor_id: 0x1038,
        product_id: 0x184C,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 3 Wireless",
        vendor_id: 0x1038,
        product_id: 0x1830,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Rival 5",
        vendor_id: 0x1038,
        product_id: 0x183C,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Sensei TEN",
        vendor_id: 0x1038,
        product_id: 0x1832,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Sensei TEN CS:GO Neon Rider Edition",
        vendor_id: 0x1038,
        product_id: 0x1834,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Sensei 310",
        vendor_id: 0x1038,
        product_id: 0x1722,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Siberia 350",
        vendor_id: 0x1038,
        product_id: 0x1229,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Arctis Nova 3",
        vendor_id: 0x1038,
        product_id: 0x12EC,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Arctis 5",
        vendor_id: 0x1038,
        product_id: 0x1250,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Arctis 5",
        vendor_id: 0x1038,
        product_id: 0x12AA,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries QCK Prism Cloth Medium",
        vendor_id: 0x1038,
        product_id: 0x150A,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries QCK Prism Cloth XL",
        vendor_id: 0x1038,
        product_id: 0x150D,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries QCK Prism Cloth XL Destiny Ed.",
        vendor_id: 0x1038,
        product_id: 0x151E,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries QCK Prism Cloth XL Destiny 2 Lightfall Ed.",
        vendor_id: 0x1038,
        product_id: 0x1520,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries QCK Prism Cloth XL CS:GO Neon Rider Ed.",
        vendor_id: 0x1038,
        product_id: 0x1514,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries QCK Prism Cloth XL CS:GO Neo Noir Ed.",
        vendor_id: 0x1038,
        product_id: 0x151C,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries QCK Prism Cloth 3XL",
        vendor_id: 0x1038,
        product_id: 0x1516,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries QCK Prism Cloth 4XL",
        vendor_id: 0x1038,
        product_id: 0x1518,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries QCK Prism Cloth 5XL",
        vendor_id: 0x1038,
        product_id: 0x151A,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex 3",
        vendor_id: 0x1038,
        product_id: 0x161A,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex 3 TKL",
        vendor_id: 0x1038,
        product_id: 0x1622,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex 5",
        vendor_id: 0x1038,
        product_id: 0x161C,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex 7",
        vendor_id: 0x1038,
        product_id: 0x1612,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex 7 TKL",
        vendor_id: 0x1038,
        product_id: 0x1618,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex 9 TKL",
        vendor_id: 0x1038,
        product_id: 0x1634,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex 9 Mini",
        vendor_id: 0x1038,
        product_id: 0x1620,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex Pro",
        vendor_id: 0x1038,
        product_id: 0x1610,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex Pro TKL",
        vendor_id: 0x1038,
        product_id: 0x1614,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex Pro TKL 2023 Wired",
        vendor_id: 0x1038,
        product_id: 0x1628,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex Pro TKL 2023 Wireless",
        vendor_id: 0x1038,
        product_id: 0x1630,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex Pro TKL 2023 Wireless",
        vendor_id: 0x1038,
        product_id: 0x1632,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex Pro TKL Gen 3 Wired",
        vendor_id: 0x1038,
        product_id: 0x1642,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex Pro TKL Gen 3 Wireless",
        vendor_id: 0x1038,
        product_id: 0x1644,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex Pro TKL Gen 3 Wireless",
        vendor_id: 0x1038,
        product_id: 0x1646,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex M750",
        vendor_id: 0x1038,
        product_id: 0x0616,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex (OG)/Apex Fnatic",
        vendor_id: 0x1038,
        product_id: 0x1202,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex 350",
        vendor_id: 0x1038,
        product_id: 0x1206,
    },
    SupportedDevice {
        vendor: "SteelSeries",
        model: "SteelSeries Apex Pro 3",
        vendor_id: 0x1038,
        product_id: 0x1640,
    },
];

pub struct SteelSeriesDriver;

impl HidDriverPlugin for SteelSeriesDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "steelseries",
            vendor: "SteelSeries",
            protocol: "SteelSeries HID RGB",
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
        Ok(Box::new(SteelSeriesController {
            handle,
            info: DeviceInfo {
                driver: "steelseries".into(),
                vendor: "SteelSeries".into(),
                name: model,
                description: "SteelSeries HID RGB peripheral".into(),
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

pub struct SteelSeriesController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl SteelSeriesController {
    fn flush(&mut self) -> Result<()> {
        let c = self.leds.first().copied().unwrap_or(Rgb::BLACK);
        let mut pkt = [0u8; 65];
        pkt[1] = 0x21;
        pkt[2] = 0x01;
        pkt[3] = c.r;
        pkt[4] = c.g;
        pkt[5] = c.b;
        self.handle.write(&pkt)?;
        Ok(())
    }
}

impl RgbController for SteelSeriesController {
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
    fn steelseries_writes_direct_rgb() {
        let mut tr = MockHidTransport::new();
        let handle = MockHidHandle::new();
        tr.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw11".into(),
                vendor_id: 0x1038,
                product_id: SUPPORTED[0].product_id,
                serial_number: "SS1".into(),
                manufacturer: "SteelSeries".into(),
                product: SUPPORTED[0].model.into(),
                interface_number: 0,
                usage_page: 0xFFC0,
                usage: 0x0001,
            },
            handle.clone(),
        );
        let devs = tr.enumerate().unwrap();
        let mut ctrl = SteelSeriesDriver.open(&devs[0], &tr).unwrap();
        ctrl.set_all_leds(&[Rgb::new(0xFF, 0x44, 0x00)]).unwrap();
        assert_eq!(
            &handle.recorded_writes()[0][1..6],
            &[0x21, 0x01, 0xFF, 0x44, 0x00]
        );
    }
}
