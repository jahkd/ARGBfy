//! Corsair Lighting Node Pro / Core & Commander Pro / Core USB HID driver.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const CORSAIR_VID: u16 = 0x1B1C;
const PACKET_LEN: usize = 65;

const CMD_WRITE_LED_COLOR: u8 = 0x32;
const CMD_COMMIT_LED: u8 = 0x33;
const CMD_BEGIN_LED: u8 = 0x34;
const CMD_SET_PORT_STATE: u8 = 0x35;
const CMD_CLEAR_LED: u8 = 0x37;

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "Corsair",
        model: "Lighting Node Pro",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C0B,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Commander Pro",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C10,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Hydro H115i Platinum",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C17,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Hydro H100i Platinum",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C18,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Hydro H100i Platinum SE",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C19,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Lighting Node Core",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C1A,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Commander Core (0x0C1C)",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C1C,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Commander Core (0x0C1D)",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C1D,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "LS100 Lighting Kit",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C1E,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Hydro H100i Pro XT",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C20,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Hydro H115i Pro XT",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C21,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Hydro H150i Pro XT",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C22,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "iCUE LT100 Smart Lighting Towers",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C23,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Hydro H60i Pro XT",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C29,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Commander Core XT",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C2A,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Hydro H100i Pro XT v2",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C2D,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Commander Core (0x0C32)",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C32,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Hydro H100i Elite",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C35,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Hydro H115i Elite",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C36,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Hydro H150i Elite",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C37,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Commander Core (0x0C3C)",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C3C,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Commander Core (0x0C3D)",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C3D,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Commander Core (0x0C3E)",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C3E,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Hydro H100i Elite White",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C40,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "Hydro H150i Elite White",
        vendor_id: CORSAIR_VID,
        product_id: 0x0C41,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "1000D Obsidian Case",
        vendor_id: CORSAIR_VID,
        product_id: 0x1D00,
    },
    SupportedDevice {
        vendor: "Corsair",
        model: "SPEC-OMEGA RGB Case",
        vendor_id: CORSAIR_VID,
        product_id: 0x1D04,
    },
];

pub struct CorsairDriver;

impl HidDriverPlugin for CorsairDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "corsair-lighting-node",
            vendor: "Corsair",
            protocol: "Corsair HID 65-byte channel reports (0x32/0x33)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        dev.vendor_id == CORSAIR_VID && SUPPORTED.iter().any(|d| d.product_id == dev.product_id)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(CorsairController::new(dev, handle)))
    }
}

pub struct CorsairController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl CorsairController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Self {
        let model = SUPPORTED
            .iter()
            .find(|d| d.product_id == dev.product_id)
            .map(|d| d.model)
            .unwrap_or("Corsair Lighting Controller");
        let channel_count = if dev.product_id == 0x0C1A { 1 } else { 2 };
        let zones = (1..=channel_count)
            .map(|ch| Zone {
                name: format!("LED Channel {ch}"),
                zone_type: ZoneType::Linear,
                leds_count: 60,
                leds_min: 0,
                leds_max: 204,
            })
            .collect();

        Self {
            handle,
            info: DeviceInfo {
                driver: "corsair-lighting-node".to_string(),
                vendor: "Corsair".to_string(),
                name: format!("Corsair {model}"),
                description: "Corsair USB Lighting / Fan Hub Controller".to_string(),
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
                Mode::hardware_effect("Rainbow Wave", 1, false),
                Mode::hardware_effect("Color Shift", 2, true),
                Mode::hardware_effect("Color Pulse", 3, true),
                Mode::hardware_effect("Static", 4, true),
            ],
            active_mode: 0,
        }
    }

    fn send_channel_plane(&mut self, channel: u8, plane: u8, values: &[u8]) -> Result<()> {
        let mut offset = 0usize;
        while offset < values.len() {
            let chunk = (values.len() - offset).min(50);
            let mut pkt = [0u8; PACKET_LEN];
            pkt[0] = 0x00;
            pkt[1] = CMD_WRITE_LED_COLOR;
            pkt[2] = channel;
            pkt[3] = offset as u8;
            pkt[4] = chunk as u8;
            pkt[5] = plane;
            pkt[6..6 + chunk].copy_from_slice(&values[offset..offset + chunk]);
            self.handle.write(&pkt)?;
            offset += chunk;
        }
        Ok(())
    }

    fn send_simple(&mut self, cmd: u8, channel: u8, arg: u8) -> Result<()> {
        let mut pkt = [0u8; PACKET_LEN];
        pkt[0] = 0x00;
        pkt[1] = cmd;
        pkt[2] = channel;
        pkt[3] = arg;
        self.handle.write(&pkt)?;
        Ok(())
    }
}

impl RgbController for CorsairController {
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
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        let mode_val = self.modes[mode_idx].value as u8;
        self.active_mode = mode_idx;
        if let Some(c) = color {
            let counts: Vec<usize> = self.zones.iter().map(|z| z.leds_count).collect();
            for (zi, cnt) in counts.into_iter().enumerate() {
                if cnt > 0 {
                    self.set_zone_leds(zi, &vec![c; cnt])?;
                }
            }
        } else {
            for ch in 0..self.zones.len() as u8 {
                self.send_simple(CMD_SET_PORT_STATE, ch, mode_val)?;
            }
            self.send_simple(CMD_COMMIT_LED, 0xFF, 0x00)?;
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
        let ch = zone_idx as u8;
        self.send_simple(CMD_CLEAR_LED, ch, 0x00)?;
        self.send_simple(CMD_SET_PORT_STATE, ch, 0x01)?;
        self.send_simple(CMD_BEGIN_LED, ch, 0x00)?;

        let r: Vec<u8> = colors.iter().map(|c| c.r).collect();
        let g: Vec<u8> = colors.iter().map(|c| c.g).collect();
        let b: Vec<u8> = colors.iter().map(|c| c.b).collect();
        self.send_channel_plane(ch, 0, &r)?;
        self.send_channel_plane(ch, 1, &g)?;
        self.send_channel_plane(ch, 2, &b)?;
        self.send_simple(CMD_COMMIT_LED, 0xFF, 0x00)?;
        self.active_mode = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockHidHandle;

    #[test]
    fn corsair_writes_three_color_planes_and_commits() {
        let handle = MockHidHandle::new();
        let dev = HidDeviceInfo {
            path: "/dev/hidraw2".into(),
            vendor_id: CORSAIR_VID,
            product_id: 0x0C0B,
            serial_number: "CS01".into(),
            manufacturer: "Corsair".into(),
            product: "Lighting Node Pro".into(),
            interface_number: 0,
            usage_page: 0,
            usage: 0,
        };
        let mut ctrl = CorsairController::new(&dev, Box::new(handle.clone()));
        ctrl.set_zone_leds(0, &[Rgb::new(10, 20, 30), Rgb::new(40, 50, 60)])
            .unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 7);
        assert_eq!(writes[3][1], CMD_WRITE_LED_COLOR);
        assert_eq!(writes[3][5], 0);
        assert_eq!(writes[3][6], 10);
        assert_eq!(writes[6][1], CMD_COMMIT_LED);
    }
}
