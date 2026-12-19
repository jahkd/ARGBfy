//! Thermaltake Riing / Quad / Trio / Floe (0x264A) and EVGA USB (0x3842) HID driver.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FA5)",
        vendor_id: 0x264A,
        product_id: 0x1FA5,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FA6)",
        vendor_id: 0x264A,
        product_id: 0x1FA6,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FA7)",
        vendor_id: 0x264A,
        product_id: 0x1FA7,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FA8)",
        vendor_id: 0x264A,
        product_id: 0x1FA8,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FA9)",
        vendor_id: 0x264A,
        product_id: 0x1FA9,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FAA)",
        vendor_id: 0x264A,
        product_id: 0x1FAA,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FAB)",
        vendor_id: 0x264A,
        product_id: 0x1FAB,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FAC)",
        vendor_id: 0x264A,
        product_id: 0x1FAC,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FAD)",
        vendor_id: 0x264A,
        product_id: 0x1FAD,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FAE)",
        vendor_id: 0x264A,
        product_id: 0x1FAE,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FAF)",
        vendor_id: 0x264A,
        product_id: 0x1FAF,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FB0)",
        vendor_id: 0x264A,
        product_id: 0x1FB0,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FB1)",
        vendor_id: 0x264A,
        product_id: 0x1FB1,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FB2)",
        vendor_id: 0x264A,
        product_id: 0x1FB2,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FB3)",
        vendor_id: 0x264A,
        product_id: 0x1FB3,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FB4)",
        vendor_id: 0x264A,
        product_id: 0x1FB4,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing (PID 0x1FB5)",
        vendor_id: 0x264A,
        product_id: 0x1FB5,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x2260)",
        vendor_id: 0x264A,
        product_id: 0x2260,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x2261)",
        vendor_id: 0x264A,
        product_id: 0x2261,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x2262)",
        vendor_id: 0x264A,
        product_id: 0x2262,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x2263)",
        vendor_id: 0x264A,
        product_id: 0x2263,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x2264)",
        vendor_id: 0x264A,
        product_id: 0x2264,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x2265)",
        vendor_id: 0x264A,
        product_id: 0x2265,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x2266)",
        vendor_id: 0x264A,
        product_id: 0x2266,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x2267)",
        vendor_id: 0x264A,
        product_id: 0x2267,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x2268)",
        vendor_id: 0x264A,
        product_id: 0x2268,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x2269)",
        vendor_id: 0x264A,
        product_id: 0x2269,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x226A)",
        vendor_id: 0x264A,
        product_id: 0x226A,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x226B)",
        vendor_id: 0x264A,
        product_id: 0x226B,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x226C)",
        vendor_id: 0x264A,
        product_id: 0x226C,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x226D)",
        vendor_id: 0x264A,
        product_id: 0x226D,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x226E)",
        vendor_id: 0x264A,
        product_id: 0x226E,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x226F)",
        vendor_id: 0x264A,
        product_id: 0x226F,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x2270)",
        vendor_id: 0x264A,
        product_id: 0x2270,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Quad (PID 0x232B)",
        vendor_id: 0x264A,
        product_id: 0x232B,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x2135)",
        vendor_id: 0x264A,
        product_id: 0x2135,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x2136)",
        vendor_id: 0x264A,
        product_id: 0x2136,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x2137)",
        vendor_id: 0x264A,
        product_id: 0x2137,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x2138)",
        vendor_id: 0x264A,
        product_id: 0x2138,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x2139)",
        vendor_id: 0x264A,
        product_id: 0x2139,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x213A)",
        vendor_id: 0x264A,
        product_id: 0x213A,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x213B)",
        vendor_id: 0x264A,
        product_id: 0x213B,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x213C)",
        vendor_id: 0x264A,
        product_id: 0x213C,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x213D)",
        vendor_id: 0x264A,
        product_id: 0x213D,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x213E)",
        vendor_id: 0x264A,
        product_id: 0x213E,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x213F)",
        vendor_id: 0x264A,
        product_id: 0x213F,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x2141)",
        vendor_id: 0x264A,
        product_id: 0x2141,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x2142)",
        vendor_id: 0x264A,
        product_id: 0x2142,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x2143)",
        vendor_id: 0x264A,
        product_id: 0x2143,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x2144)",
        vendor_id: 0x264A,
        product_id: 0x2144,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "Thermaltake Riing Trio (PID 0x2145)",
        vendor_id: 0x264A,
        product_id: 0x2145,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "EVGA Z15 Keyboard",
        vendor_id: 0x3842,
        product_id: 0x260E,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "EVGA Z15 Keyboard",
        vendor_id: 0x3842,
        product_id: 0x2608,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "EVGA Z20 Keyboard",
        vendor_id: 0x3842,
        product_id: 0x260A,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "EVGA Z20 Keyboard",
        vendor_id: 0x3842,
        product_id: 0x2610,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "EVGA X20 Gaming Mouse",
        vendor_id: 0x3842,
        product_id: 0x2420,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "EVGA X20 USB Receiver",
        vendor_id: 0x3842,
        product_id: 0x2402,
    },
    SupportedDevice {
        vendor: "Thermaltake / EVGA",
        model: "EVGA X12 Gaming Mouse",
        vendor_id: 0x3842,
        product_id: 0x2422,
    },
];

pub struct ThermaltakeEvgaDriver;

impl HidDriverPlugin for ThermaltakeEvgaDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "thermaltake-evga",
            vendor: "Thermaltake / EVGA",
            protocol: "Thermaltake Riing & EVGA USB HID",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        SUPPORTED
            .iter()
            .any(|s| s.vendor_id == dev.vendor_id && s.product_id == dev.product_id)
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
        let is_evga = dev.vendor_id == 0x3842;
        let led_count = if is_evga { 1 } else { 12 };
        Ok(Box::new(ThermaltakeEvgaController {
            handle,
            info: DeviceInfo {
                driver: "thermaltake-evga".into(),
                vendor: if is_evga {
                    "EVGA".into()
                } else {
                    "Thermaltake".into()
                },
                name: model,
                description: if is_evga {
                    "EVGA USB HID RGB controller".into()
                } else {
                    "Thermaltake Riing USB HID controller".into()
                },
                device_type: if is_evga {
                    DeviceType::Peripheral
                } else {
                    DeviceType::FanHub
                },
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones: vec![Zone {
                name: if is_evga {
                    "Primary".into()
                } else {
                    "Channel 1".into()
                },
                zone_type: if is_evga {
                    ZoneType::Single
                } else {
                    ZoneType::Linear
                },
                leds_count: led_count,
                leds_min: 1,
                leds_max: 20,
            }],
            modes: vec![Mode::direct(0x18)],
            active_mode: 0,
            leds: vec![Rgb::BLACK; led_count],
        }))
    }
}

pub struct ThermaltakeEvgaController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl ThermaltakeEvgaController {
    fn flush(&mut self) -> Result<()> {
        let mut pkt = [0u8; 65];
        if self.info.vendor_id == 0x3842 {
            let c = self.leds.first().copied().unwrap_or(Rgb::BLACK);
            pkt[1] = 0x05;
            pkt[2] = 0x01;
            pkt[3] = c.r;
            pkt[4] = c.g;
            pkt[5] = c.b;
        } else {
            pkt[1] = 0x32;
            pkt[2] = 0x52;
            pkt[3] = 0x01;
            pkt[4] = 0x18;
            for (i, c) in self.leds.iter().take(20).enumerate() {
                let off = 5 + i * 3;
                pkt[off] = c.g;
                pkt[off + 1] = c.r;
                pkt[off + 2] = c.b;
            }
        }
        self.handle.write(&pkt)?;
        Ok(())
    }
}

impl RgbController for ThermaltakeEvgaController {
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
    fn thermaltake_writes_grb_packet() {
        let mut tr = MockHidTransport::new();
        let handle = MockHidHandle::new();
        tr.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw16".into(),
                vendor_id: 0x264A,
                product_id: SUPPORTED[0].product_id,
                serial_number: "TT1".into(),
                manufacturer: "Thermaltake".into(),
                product: SUPPORTED[0].model.into(),
                interface_number: 0,
                usage_page: 0xFF00,
                usage: 0x0001,
            },
            handle.clone(),
        );
        let devs = tr.enumerate().unwrap();
        let mut ctrl = ThermaltakeEvgaDriver.open(&devs[0], &tr).unwrap();
        ctrl.set_all_leds(&[Rgb::new(0x10, 0x20, 0x30); 12])
            .unwrap();
        assert_eq!(
            &handle.recorded_writes()[0][1..8],
            &[0x32, 0x52, 0x01, 0x18, 0x20, 0x10, 0x30]
        );
    }
}
