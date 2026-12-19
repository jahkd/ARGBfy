//! Corsair iCUE LINK System Hub (1B1C:0C3F) USB HID driver (Usage Page 0xFF42).

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

const SUPPORTED: &[SupportedDevice] = &[SupportedDevice {
    vendor: "Corsair",
    model: "Corsair iCUE Link System Hub",
    vendor_id: 0x1B1C,
    product_id: 0x0C3F,
}];

pub struct CorsairIcueLinkDriver;

impl HidDriverPlugin for CorsairIcueLinkDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "corsair-icue-link",
            vendor: "Corsair",
            protocol: "Corsair iCUE LINK HID (0xFF42)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        SUPPORTED
            .iter()
            .any(|s| s.vendor_id == dev.vendor_id && s.product_id == dev.product_id)
            && (dev.usage_page == 0xFF42 || dev.usage_page == 0)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(CorsairIcueLinkController {
            handle,
            info: DeviceInfo {
                driver: "corsair-icue-link".into(),
                vendor: "Corsair".into(),
                name: "Corsair iCUE LINK System Hub".into(),
                description: "Corsair iCUE LINK System Hub".into(),
                device_type: DeviceType::FanHub,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones: vec![Zone {
                name: "iCUE LINK Bus".into(),
                zone_type: ZoneType::Linear,
                leds_count: 34,
                leds_min: 1,
                leds_max: 238,
            }],
            modes: vec![Mode::direct(0)],
            active_mode: 0,
            leds: vec![Rgb::BLACK; 34],
        }))
    }
}

pub struct CorsairIcueLinkController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl CorsairIcueLinkController {
    fn flush(&mut self) -> Result<()> {
        let mut pkt = [0u8; 513];
        pkt[2] = 0x01;
        pkt[3] = 0x06;
        let data_len = (self.leds.len() * 3).min(500);
        let le = (data_len as u16).to_le_bytes();
        pkt[4] = le[0];
        pkt[5] = le[1];
        pkt[8] = 0x12;
        for (i, c) in self.leds.iter().take(data_len / 3).enumerate() {
            let off = 10 + i * 3;
            pkt[off] = c.r;
            pkt[off + 1] = c.g;
            pkt[off + 2] = c.b;
        }
        self.handle.write(&pkt)?;
        Ok(())
    }
}

impl RgbController for CorsairIcueLinkController {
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
    fn corsair_icue_link_writes_framed_rgb() {
        let mut tr = MockHidTransport::new();
        let handle = MockHidHandle::new();
        tr.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw14".into(),
                vendor_id: 0x1B1C,
                product_id: 0x0C3F,
                serial_number: "LK1".into(),
                manufacturer: "Corsair".into(),
                product: "iCUE LINK System Hub".into(),
                interface_number: 0,
                usage_page: 0xFF42,
                usage: 0x0001,
            },
            handle.clone(),
        );
        let devs = tr.enumerate().unwrap();
        let mut ctrl = CorsairIcueLinkDriver.open(&devs[0], &tr).unwrap();
        ctrl.set_all_leds(&[Rgb::new(0x10, 0x20, 0x30); 34])
            .unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 1);
        assert_eq!(&writes[0][10..13], &[0x10, 0x20, 0x30]);
    }
}
