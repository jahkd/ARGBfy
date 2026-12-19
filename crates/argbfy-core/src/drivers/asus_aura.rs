//! ASUS Aura USB Mainboard (Gen1/Gen2) and Addressable Controller driver.
//!
//! Strictly filters HID interfaces to usage page 0xFF72 / usage 0x00A1 on
//! multi-interface controllers like 0b05:19af so the auxiliary interface (I=3)
//! is never opened and detection never hangs.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const ASUS_VID: u16 = 0x0B05;
const AURA_REPORT_ID: u8 = 0xEC;
const AURA_PACKET_LEN: usize = 65;
const MAX_LEDS_PER_DIRECT_PACKET: usize = 20;

const CMD_SET_EFFECT: u8 = 0x35;
const CMD_SET_COLOR: u8 = 0x36;
const CMD_COMMIT: u8 = 0x3F;
const CMD_DIRECT: u8 = 0x40;
const CMD_GET_FIRMWARE: u8 = 0x82;
const CMD_GET_CONFIG: u8 = 0xB0;

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "ASUS",
        model: "Aura Mainboard (0x18F3)",
        vendor_id: ASUS_VID,
        product_id: 0x18F3,
    },
    SupportedDevice {
        vendor: "ASUS",
        model: "Aura Mainboard (0x1939)",
        vendor_id: ASUS_VID,
        product_id: 0x1939,
    },
    SupportedDevice {
        vendor: "ASUS",
        model: "Aura Mainboard Gen2 (0x19AF)",
        vendor_id: ASUS_VID,
        product_id: 0x19AF,
    },
    SupportedDevice {
        vendor: "ASUS",
        model: "Aura Mainboard (0x1AA6)",
        vendor_id: ASUS_VID,
        product_id: 0x1AA6,
    },
    SupportedDevice {
        vendor: "ASUS",
        model: "Aura Mainboard (0x1BED)",
        vendor_id: ASUS_VID,
        product_id: 0x1BED,
    },
    SupportedDevice {
        vendor: "ASUS",
        model: "Aura Addressable Controller (0x1867)",
        vendor_id: ASUS_VID,
        product_id: 0x1867,
    },
    SupportedDevice {
        vendor: "ASUS",
        model: "Aura Addressable Controller (0x1872)",
        vendor_id: ASUS_VID,
        product_id: 0x1872,
    },
    SupportedDevice {
        vendor: "ASUS",
        model: "Aura Addressable Controller (0x18A3)",
        vendor_id: ASUS_VID,
        product_id: 0x18A3,
    },
    SupportedDevice {
        vendor: "ASUS",
        model: "Aura Addressable Controller (0x18A5)",
        vendor_id: ASUS_VID,
        product_id: 0x18A5,
    },
];

pub struct AsusAuraDriver;

impl HidDriverPlugin for AsusAuraDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "asus-aura-usb",
            vendor: "ASUS",
            protocol: "Aura USB HID (0xEC 65-byte reports)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        if dev.vendor_id != ASUS_VID {
            return false;
        }
        if !SUPPORTED.iter().any(|d| d.product_id == dev.product_id) {
            return false;
        }
        if dev.usage_page != 0 || dev.usage != 0 {
            dev.usage_page == 0xFF72 && dev.usage == 0x00A1
        } else {
            dev.interface_number == 2 || dev.interface_number == 0
        }
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(AsusAuraController::new(dev, handle)?))
    }
}

pub struct AsusAuraController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    has_fixed_zone: bool,
}

impl AsusAuraController {
    pub fn new(dev: &HidDeviceInfo, mut handle: Box<dyn HidDeviceHandle>) -> Result<Self> {
        let firmware = Self::query_firmware(handle.as_mut());
        let config = Self::query_config_table(handle.as_mut());

        let is_addressable_only = matches!(dev.product_id, 0x1867 | 0x1872 | 0x18A3 | 0x18A5);
        let argb_count = if let Some(ref tbl) = config {
            let n = tbl.get(0x02).copied().unwrap_or(0) as usize;
            if n == 0 || n > 8 {
                3
            } else {
                n
            }
        } else if is_addressable_only {
            2
        } else {
            3
        };

        let mut zones = Vec::new();
        let has_fixed_zone = !is_addressable_only;
        if has_fixed_zone {
            let fixed_leds = config
                .as_ref()
                .and_then(|t| t.get(0x1B).copied())
                .map(|v| (v as usize).clamp(1, 16))
                .unwrap_or(1);
            zones.push(Zone {
                name: "Aura Mainboard".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: fixed_leds,
                leds_min: fixed_leds,
                leds_max: fixed_leds,
            });
        }

        for idx in 1..=argb_count {
            zones.push(Zone {
                name: format!("Addressable RGB Header {idx}"),
                zone_type: ZoneType::Linear,
                leds_count: 120,
                leds_min: 0,
                leds_max: 500,
            });
        }

        let board_name = detect_dmi_board_name().unwrap_or_else(|| {
            if !dev.product.is_empty() {
                format!("ASUS {}", dev.product)
            } else {
                format!("ASUS Aura USB ({:04X})", dev.product_id)
            }
        });

        let info = DeviceInfo {
            driver: "asus-aura-usb".to_string(),
            vendor: "ASUS".to_string(),
            name: board_name,
            description: "ASUS Aura USB Mainboard / ARGB Controller".to_string(),
            device_type: if is_addressable_only {
                DeviceType::LedStrip
            } else {
                DeviceType::Motherboard
            },
            vendor_id: dev.vendor_id,
            product_id: dev.product_id,
            firmware,
            serial: dev.serial_number.clone(),
            location: dev.path.clone(),
        };

        let modes = vec![
            Mode::direct(0xFF),
            Mode::hardware_effect("Off", 0x00, false),
            Mode::hardware_effect("Static", 0x01, true),
            Mode::hardware_effect("Breathing", 0x02, true),
            Mode::hardware_effect("Flashing", 0x03, true),
            Mode::hardware_effect("Spectrum Cycle", 0x04, false),
            Mode::hardware_effect("Rainbow", 0x05, false),
            Mode::hardware_effect("Chase Fade", 0x07, true),
            Mode::hardware_effect("Chase", 0x08, true),
            Mode::hardware_effect("Gentle Transition", 0x0E, false),
        ];

        Ok(Self {
            handle,
            info,
            zones,
            modes,
            active_mode: 0,
            has_fixed_zone,
        })
    }

    fn query_firmware(handle: &mut dyn HidDeviceHandle) -> String {
        let mut req = [0u8; AURA_PACKET_LEN];
        req[0] = AURA_REPORT_ID;
        req[1] = CMD_GET_FIRMWARE;
        if handle.write(&req).is_err() {
            return String::new();
        }
        let mut resp = [0u8; AURA_PACKET_LEN];
        match handle.read_timeout(&mut resp, 400) {
            Ok(n) if n >= 4 => {
                let start = if resp[0] == AURA_REPORT_ID { 2 } else { 1 };
                let end = (start + 16).min(n);
                let raw = &resp[start..end];
                let nul = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                String::from_utf8_lossy(&raw[..nul]).trim().to_string()
            }
            _ => String::new(),
        }
    }

    fn query_config_table(handle: &mut dyn HidDeviceHandle) -> Option<Vec<u8>> {
        let mut req = [0u8; AURA_PACKET_LEN];
        req[0] = AURA_REPORT_ID;
        req[1] = CMD_GET_CONFIG;
        handle.write(&req).ok()?;
        let mut resp = [0u8; AURA_PACKET_LEN];
        let n = handle.read_timeout(&mut resp, 400).ok()?;
        if n < 8 {
            return None;
        }
        let start = if resp[0] == AURA_REPORT_ID { 4 } else { 3 };
        Some(resp[start..n].to_vec())
    }

    fn send_effect_channel(&mut self, channel: u8, mode_val: u8) -> Result<()> {
        let mut pkt = [0u8; AURA_PACKET_LEN];
        pkt[0] = AURA_REPORT_ID;
        pkt[1] = CMD_SET_EFFECT;
        pkt[2] = channel;
        pkt[3] = 0x00;
        pkt[4] = 0x00;
        pkt[5] = mode_val;
        self.handle.write(&pkt)?;
        Ok(())
    }

    fn send_effect_color(&mut self, channel: u8, color: Rgb) -> Result<()> {
        let mut pkt = [0u8; AURA_PACKET_LEN];
        pkt[0] = AURA_REPORT_ID;
        pkt[1] = CMD_SET_COLOR;
        let mask: u16 = 1u16 << (channel.min(15));
        pkt[2] = (mask & 0xFF) as u8;
        pkt[3] = (mask >> 8) as u8;
        pkt[4] = 0x00;
        for slot in 0..8 {
            let base = 5 + slot * 3;
            pkt[base] = color.r;
            pkt[base + 1] = color.g;
            pkt[base + 2] = color.b;
        }
        self.handle.write(&pkt)?;
        Ok(())
    }

    fn send_commit(&mut self) -> Result<()> {
        let mut pkt = [0u8; AURA_PACKET_LEN];
        pkt[0] = AURA_REPORT_ID;
        pkt[1] = CMD_COMMIT;
        pkt[2] = 0x55;
        self.handle.write(&pkt)?;
        Ok(())
    }

    fn send_direct_channel(&mut self, channel: u8, colors: &[Rgb]) -> Result<()> {
        if colors.is_empty() {
            return Ok(());
        }
        self.send_effect_channel(channel, 0xFF)?;

        let mut start = 0usize;
        while start < colors.len() {
            let count = (colors.len() - start).min(MAX_LEDS_PER_DIRECT_PACKET);
            let is_last = start + count >= colors.len();
            let mut pkt = [0u8; AURA_PACKET_LEN];
            pkt[0] = AURA_REPORT_ID;
            pkt[1] = CMD_DIRECT;
            pkt[2] = if is_last { channel | 0x80 } else { channel };
            pkt[3] = (start & 0xFF) as u8;
            pkt[4] = count as u8;
            for (i, c) in colors[start..start + count].iter().enumerate() {
                let off = 5 + i * 3;
                pkt[off] = c.r;
                pkt[off + 1] = c.g;
                pkt[off + 2] = c.b;
            }
            self.handle.write(&pkt)?;
            start += count;
        }
        Ok(())
    }
}

impl RgbController for AsusAuraController {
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
        let count = self.zones.len();
        let zone = self
            .zones
            .get_mut(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, count))?;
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
        let mode = self.modes.get(mode_idx).cloned().ok_or_else(|| {
            ControllerError::UnsupportedMode(mode_idx.to_string(), self.info.name.clone())
        })?;
        self.active_mode = mode_idx;

        if mode.value == 0xFF {
            let total_channels = self.zones.len();
            for ch in 0..total_channels {
                self.send_effect_channel(ch as u8, 0xFF)?;
            }
            return Ok(());
        }

        let total_channels = self.zones.len();
        for ch in 0..total_channels {
            self.send_effect_channel(ch as u8, mode.value as u8)?;
            if mode.capabilities.mode_specific_color {
                let c = color.unwrap_or(Rgb::new(0, 102, 255));
                self.send_effect_color(ch as u8, c)?;
            }
        }
        self.send_commit()?;
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx >= self.zones.len() {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        self.active_mode = 0;
        if self.has_fixed_zone && zone_idx == 0 {
            let c = colors.first().copied().unwrap_or(Rgb::BLACK);
            self.send_effect_channel(0x00, 0x01)?;
            self.send_effect_color(0x00, c)?;
            self.send_commit()?;
            let _ = self.send_direct_channel(0x00, colors);
            Ok(())
        } else {
            let argb_ch = if self.has_fixed_zone {
                (zone_idx - 1) as u8
            } else {
                zone_idx as u8
            };
            self.send_direct_channel(argb_ch, colors)
        }
    }
}

fn detect_dmi_board_name() -> Option<String> {
    let vendor = std::fs::read_to_string("/sys/devices/virtual/dmi/id/board_vendor").ok()?;
    let board = std::fs::read_to_string("/sys/devices/virtual/dmi/id/board_name").ok()?;
    let board = board.trim();
    if board.is_empty() {
        return None;
    }
    if vendor.to_ascii_uppercase().contains("ASUS")
        && !board.to_ascii_uppercase().starts_with("ASUS")
    {
        Some(format!("ASUS {board}"))
    } else {
        Some(board.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockHidHandle;

    #[test]
    fn asus_direct_chunks_20_leds_and_sets_apply_bit() {
        let handle = MockHidHandle::new();
        let mut fw = vec![0u8; 65];
        fw[0] = 0xEC;
        fw[1] = 0x02;
        fw[2..17].copy_from_slice(b"AULA3-AR32-0309");
        handle.push_read_response(fw);

        let mut cfg = vec![0u8; 65];
        cfg[0] = 0xEC;
        cfg[1] = 0x30;
        cfg[4 + 0x02] = 3;
        cfg[4 + 0x1B] = 1;
        handle.push_read_response(cfg);

        let dev = HidDeviceInfo {
            path: "/dev/hidraw4".into(),
            vendor_id: 0x0B05,
            product_id: 0x19AF,
            serial_number: "9876543210".into(),
            manufacturer: "ASUS".into(),
            product: "AURA LED Controller".into(),
            interface_number: 2,
            usage_page: 0xFF72,
            usage: 0x00A1,
        };

        let mut ctrl = AsusAuraController::new(&dev, Box::new(handle.clone())).unwrap();
        assert_eq!(ctrl.zones().len(), 4);
        assert_eq!(ctrl.info().firmware, "AULA3-AR32-0309");

        let leds = vec![Rgb::new(0x11, 0x22, 0x33); 25];
        ctrl.set_zone_leds(1, &leds).unwrap();

        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 5);
        assert_eq!(writes[3][1], CMD_DIRECT);
        assert_eq!(writes[3][2], 0x00);
        assert_eq!(writes[3][3], 0);
        assert_eq!(writes[3][4], 20);
        assert_eq!(writes[4][1], CMD_DIRECT);
        assert_eq!(writes[4][2], 0x80);
        assert_eq!(writes[4][3], 20);
        assert_eq!(writes[4][4], 5);
    }
}
