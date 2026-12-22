//! Linux /sys/class/leds multicolor/RGB LED driver (laptops, handhelds, kernel RGB).

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{SysfsLedDevice, SysfsTransport};
use std::sync::Arc;

pub struct SysfsLedsDriver;

impl SysfsLedsDriver {
    pub fn descriptor() -> DriverDescriptor {
        DriverDescriptor {
            id: "linux-sysfs-leds",
            vendor: "Linux Kernel",
            protocol: "Linux /sys/class/leds multicolor RGB",
            devices: Vec::new(),
        }
    }

    pub fn detect(transport: Arc<dyn SysfsTransport>) -> Result<Vec<Box<dyn RgbController>>> {
        let mut out: Vec<Box<dyn RgbController>> = Vec::new();
        for dev in transport.enumerate_leds()? {
            // Without the udev rule, only root can write to an LED. The daemon scans again
            // when the LED becomes writable.
            if !transport.is_writable(&dev.path) {
                continue;
            }
            out.push(Box::new(SysfsLedController {
                device: dev.clone(),
                transport: transport.clone(),
                info: DeviceInfo {
                    driver: "sysfs-leds".into(),
                    firmware: String::new(),
                    name: format!("Sysfs LED ({})", dev.name),
                    vendor: "Linux Kernel".into(),
                    description: format!("Linux multicolor LED at {}", dev.path),
                    serial: format!("sysfs-{}", dev.name),
                    location: dev.path.clone(),
                    vendor_id: 0,
                    product_id: 0,
                    device_type: DeviceType::Peripheral,
                },
                zones: vec![Zone {
                    name: dev.name.clone(),
                    zone_type: ZoneType::Single,
                    leds_count: 1,
                    leds_min: 1,
                    leds_max: 1,
                }],
                modes: vec![Mode::direct(0)],
                active_mode: 0,
                leds: vec![Rgb::BLACK],
            }));
        }
        Ok(out)
    }
}

pub struct SysfsLedController {
    device: SysfsLedDevice,
    transport: Arc<dyn SysfsTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl SysfsLedController {
    fn write_rgb(&self, c: Rgb) -> Result<()> {
        // The kernel shows brightness * multi_intensity / max_brightness for each channel.
        // Thus the full value of a channel is max_brightness, and not always 255.
        let max = self.device.max_brightness;
        let scale = |v: u8| ((u64::from(v) * u64::from(max) + 127) / 255).to_string();
        let intensities: Vec<String> = self
            .device
            .multi_index
            .iter()
            .map(|ch| match ch.as_str() {
                "red" => scale(c.r),
                "green" => scale(c.g),
                "blue" => scale(c.b),
                _ => "0".to_string(),
            })
            .collect();
        self.transport
            .write_attr(&self.device.path, "multi_intensity", &intensities.join(" "))?;
        let bri = if c.r == 0 && c.g == 0 && c.b == 0 {
            0
        } else {
            self.device.max_brightness
        };
        self.transport
            .write_attr(&self.device.path, "brightness", &bri.to_string())?;
        Ok(())
    }
}

impl RgbController for SysfsLedController {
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

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        let c = colors.first().copied().unwrap_or(Rgb::BLACK);
        self.leds[0] = c;
        self.write_rgb(c)
    }

    fn resize_zone(&mut self, zone_idx: usize, new_size: usize) -> Result<()> {
        Err(ControllerError::InvalidZoneSize {
            zone: self
                .zones
                .get(zone_idx)
                .map(|z| z.name.clone())
                .unwrap_or_default(),
            size: new_size,
            min: 1,
            max: 1,
        })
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
            return self.set_zone_leds(0, &[c]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockSysfsTransport;

    #[test]
    fn sysfs_writes_multi_intensity_and_brightness() {
        let mock = Arc::new(MockSysfsTransport::new());
        mock.add_device(SysfsLedDevice {
            name: "asus::kbd_backlight".into(),
            path: "/sys/class/leds/asus::kbd_backlight".into(),
            max_brightness: 255,
            multi_index: vec!["red".into(), "green".into(), "blue".into()],
        });
        let mut ctrls = SysfsLedsDriver::detect(mock.clone()).unwrap();
        assert_eq!(ctrls.len(), 1);
        ctrls[0].set_all_leds(&[Rgb::new(10, 20, 30)]).unwrap();
        let writes = mock.recorded_writes();
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0].1, "multi_intensity");
        assert_eq!(writes[0].2, "10 20 30");
        assert_eq!(writes[1].1, "brightness");
        assert_eq!(writes[1].2, "255");
    }

    #[test]
    fn sysfs_scales_channels_to_max_brightness() {
        for (max, want) in [
            (100, "100 50 0"),
            (255, "255 128 1"),
            (65535, "65535 32896 257"),
        ] {
            let mock = Arc::new(MockSysfsTransport::new());
            mock.add_device(SysfsLedDevice {
                name: "kbd".into(),
                path: "/sys/class/leds/kbd".into(),
                max_brightness: max,
                multi_index: vec!["red".into(), "green".into(), "blue".into()],
            });
            let mut ctrls = SysfsLedsDriver::detect(mock.clone()).unwrap();
            ctrls[0].set_all_leds(&[Rgb::new(255, 128, 1)]).unwrap();
            let writes = mock.recorded_writes();
            assert_eq!(writes[0].2, want);
            assert_eq!(writes[1].2, max.to_string());
        }
    }

    #[test]
    fn sysfs_skips_leds_without_write_permission() {
        let mock = Arc::new(MockSysfsTransport::new());
        for name in ["a", "b"] {
            mock.add_device(SysfsLedDevice {
                name: name.into(),
                path: format!("/sys/class/leds/{name}"),
                max_brightness: 255,
                multi_index: vec!["red".into(), "green".into(), "blue".into()],
            });
        }
        mock.set_read_only("/sys/class/leds/a");
        let ctrls = SysfsLedsDriver::detect(mock).unwrap();
        assert_eq!(ctrls.len(), 1);
        assert_eq!(ctrls[0].info().location, "/sys/class/leds/b");
    }
}
