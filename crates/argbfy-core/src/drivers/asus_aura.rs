//! ASUS Aura USB Mainboard (Gen1/Gen2) and Addressable Controller driver.
//!
//! Strictly filters HID interfaces to usage page 0xFF72 / usage 0x00A1 on
//! multi-interface controllers like 0b05:19af so the auxiliary interface (I=3)
//! is never opened and detection never hangs.
//!
//! Protocol notes (matching ASUS Aura USB Mainboard Gen1/Gen2):
//! - Query firmware (0x82), config table (0xB0), and optional channel info (0x31/0xB1).
//! - Switch Gen2 controllers to Gen1 direct protocol (0xEC 0x52 0x53 0x00 0x01) on init
//!   and put all effect channels into Direct mode (0xFF).
//! - Fixed/Mainboard LEDs use direct_channel = 0x04 in 0x40 Direct packets.
//! - Addressable headers 1..N use direct_channel = 0x00, 0x01, 0x02, ...
//! - Direct packets chunk at 20 LEDs (0x14), set 0x80 apply bit on the final chunk,
//!   and set 0x10 overflow bit when LED offset exceeds 255.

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

const CMD_SELECT_CHANNEL_INFO: u8 = 0x31;
const CMD_REQUEST_CHANNEL_INFO: u8 = 0xB1;
const CMD_SET_EFFECT: u8 = 0x35;
const CMD_SET_COLOR: u8 = 0x36;
const CMD_COMMIT: u8 = 0x3F;
const CMD_DIRECT: u8 = 0x40;
const CMD_GET_FIRMWARE: u8 = 0x82;
const CMD_GET_CONFIG: u8 = 0xB0;

const DIRECT_APPLY_FLAG: u8 = 0x80;
const DIRECT_8BIT_OVERFLOW_FLAG: u8 = 0x10;
const FIXED_DIRECT_CHANNEL: u8 = 0x04;

const CHANNEL_TYPE_MASK: u8 = 0xF0;
const CHANNEL_TYPE_FIXED: u8 = 0x10;
const CHANNEL_TYPE_ADDRESSABLE: u8 = 0x20;
const MAX_EFFECT_CHANNELS: u8 = 16;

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
    SupportedDevice {
        vendor: "ASUS",
        model: "ROG Aura Terminal",
        vendor_id: ASUS_VID,
        product_id: 0x1889,
    },
    SupportedDevice {
        vendor: "ASUS",
        model: "ROG Ryuo AIO",
        vendor_id: ASUS_VID,
        product_id: 0x1887,
    },
    SupportedDevice {
        vendor: "ASUS",
        model: "ROG Ryujin AIO",
        vendor_id: ASUS_VID,
        product_id: 0x18AE,
    },
    SupportedDevice {
        vendor: "ASUS",
        model: "ROG Strix LC III AIO",
        vendor_id: ASUS_VID,
        product_id: 0x1B29,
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

#[derive(Debug, Clone, Copy)]
struct AuraZoneChannel {
    effect_channel: u8,
    direct_channel: u8,
    effect_led_count: u8,
}

pub struct AsusAuraController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    channels: Vec<AuraZoneChannel>,
    all_effect_channels: Vec<u8>,
    modes: Vec<Mode>,
    active_mode: usize,
    channels_in_direct: bool,
}

impl AsusAuraController {
    pub fn new(dev: &HidDeviceInfo, mut handle: Box<dyn HidDeviceHandle>) -> Result<Self> {
        let firmware = Self::query_firmware(handle.as_mut());
        let config = Self::query_config_table(handle.as_mut());

        let is_addressable_only = is_addressable_only(dev.product_id);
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

        let fixed_leds = if is_addressable_only {
            0
        } else {
            config
                .as_ref()
                .and_then(|t| t.get(0x1B).copied())
                .map(|v| (v as usize).min(16))
                .unwrap_or(1)
        };

        let channel_info = if is_addressable_only {
            Vec::new()
        } else {
            Self::read_channel_info(handle.as_mut())
        };
        let mut fixed_eff_channels = Vec::new();
        let mut argb_eff_channels: Vec<Option<u8>> = vec![None; argb_count];
        for &(ch, kind) in &channel_info {
            let ty = kind & CHANNEL_TYPE_MASK;
            let idx = (kind & 0x0F) as usize;
            if ty == CHANNEL_TYPE_FIXED {
                fixed_eff_channels.push(ch);
            } else if ty == CHANNEL_TYPE_ADDRESSABLE && idx < argb_count {
                argb_eff_channels[idx] = Some(ch);
            }
        }
        let use_channel_info = !channel_info.is_empty()
            && (fixed_leds == 0 || !fixed_eff_channels.is_empty())
            && argb_eff_channels.iter().all(|c| c.is_some());

        // Fallback: AULA3-AR32 puts ARGB effect channels at 0..argb_count and Fixed at argb_count.
        let argb_from_zero = firmware.starts_with("AULA3-AR32");

        let mut zones = Vec::new();
        let mut channels = Vec::new();
        let mut next_eff_ch: u8 = 0;

        if fixed_leds > 0 {
            let eff = if use_channel_info {
                fixed_eff_channels[0]
            } else if argb_from_zero {
                argb_count as u8
            } else {
                let c = next_eff_ch;
                next_eff_ch += 1;
                c
            };
            zones.push(Zone {
                name: "Aura Mainboard".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: fixed_leds,
                leds_min: fixed_leds,
                leds_max: fixed_leds,
            });
            channels.push(AuraZoneChannel {
                effect_channel: eff,
                direct_channel: FIXED_DIRECT_CHANNEL,
                effect_led_count: fixed_leds as u8,
            });
        }

        for (i, eff_opt) in argb_eff_channels.iter().enumerate().take(argb_count) {
            let eff = if use_channel_info {
                eff_opt.unwrap_or(next_eff_ch)
            } else {
                let c = next_eff_ch;
                next_eff_ch += 1;
                c
            };
            zones.push(Zone {
                name: format!("Addressable RGB Header {}", i + 1),
                zone_type: ZoneType::Linear,
                leds_count: 120,
                leds_min: 0,
                leds_max: 500,
            });
            channels.push(AuraZoneChannel {
                effect_channel: eff,
                direct_channel: i as u8,
                effect_led_count: 1,
            });
        }

        let all_effect_channels: Vec<u8> = if use_channel_info {
            channel_info.iter().map(|&(ch, _)| ch).collect()
        } else {
            channels.iter().map(|c| c.effect_channel).collect()
        };

        if !is_addressable_only {
            Self::send_gen1(handle.as_mut());
            for &ch in &all_effect_channels {
                let _ = Self::write_effect_channel(handle.as_mut(), ch, 0xFF);
            }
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
            Mode::hardware_effect("Off", 0, false),
            Mode::hardware_effect("Static", 1, true),
            Mode::hardware_effect("Breathing", 2, true),
            Mode::hardware_effect("Flashing", 3, true),
            Mode::hardware_effect("Spectrum Cycle", 4, false),
            Mode::hardware_effect("Rainbow", 5, false),
            Mode::hardware_effect("Spectrum Cycle Breathing", 6, false),
            Mode::hardware_effect("Chase Fade", 7, true),
            Mode::hardware_effect("Spectrum Cycle Chase Fade", 8, false),
            Mode::hardware_effect("Chase", 9, true),
            Mode::hardware_effect("Spectrum Cycle Chase", 10, false),
            Mode::hardware_effect("Spectrum Cycle Wave", 11, false),
            Mode::hardware_effect("Chase Rainbow Pulse", 12, false),
            Mode::hardware_effect("Random Flicker", 13, false),
            Mode::hardware_effect("Gentle Transition", 16, false),
            Mode::hardware_effect("Wave Propagation", 17, false),
            Mode::hardware_effect("Wave Propagation Pause", 18, false),
            Mode::hardware_effect("Red Pulse", 19, false),
        ];

        Ok(Self {
            handle,
            info,
            zones,
            channels,
            all_effect_channels,
            modes,
            active_mode: 0,
            channels_in_direct: !is_addressable_only,
        })
    }

    /// Discard stale input reports so the next read returns the reply to our
    /// request (same as OpenRGB's ClearReadBuffer).
    fn drain_input(handle: &mut dyn HidDeviceHandle) {
        let mut buf = [0u8; AURA_PACKET_LEN];
        for _ in 0..64 {
            match handle.read_timeout(&mut buf, 0) {
                Ok(n) if n > 0 => continue,
                _ => break,
            }
        }
    }

    fn query_firmware(handle: &mut dyn HidDeviceHandle) -> String {
        Self::drain_input(handle);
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
        Self::drain_input(handle);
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

    fn read_channel_info(handle: &mut dyn HidDeviceHandle) -> Vec<(u8, u8)> {
        let mut out = Vec::new();
        for ch in 0..MAX_EFFECT_CHANNELS {
            let mut sel = [0u8; AURA_PACKET_LEN];
            sel[0] = AURA_REPORT_ID;
            sel[1] = CMD_SELECT_CHANNEL_INFO;
            sel[2] = ch;
            if handle.write(&sel).is_err() {
                break;
            }
            let mut req = [0u8; AURA_PACKET_LEN];
            req[0] = AURA_REPORT_ID;
            req[1] = CMD_REQUEST_CHANNEL_INFO;
            if handle.write(&req).is_err() {
                break;
            }
            let mut resp = [0u8; AURA_PACKET_LEN];
            let n = match handle.read_timeout(&mut resp, 150) {
                Ok(n) if n >= 4 => n,
                _ => break,
            };
            let off = if resp[0] == AURA_REPORT_ID { 1 } else { 0 };
            if n < off + 3
                || resp[off] != CMD_SELECT_CHANNEL_INFO
                || resp[off + 1] != ch
                || resp[off + 2] == 0
            {
                break;
            }
            out.push((ch, resp[off + 2]));
        }
        out
    }

    fn send_gen1(handle: &mut dyn HidDeviceHandle) {
        let mut pkt = [0u8; AURA_PACKET_LEN];
        pkt[0] = AURA_REPORT_ID;
        pkt[1] = 0x52;
        pkt[2] = 0x53;
        pkt[3] = 0x00;
        pkt[4] = 0x01;
        if handle.write(&pkt).is_ok() {
            let mut swallow = [0u8; AURA_PACKET_LEN];
            let _ = handle.read_timeout(&mut swallow, 80);
        }
    }

    fn write_effect_channel(
        handle: &mut dyn HidDeviceHandle,
        channel: u8,
        mode_val: u8,
    ) -> Result<()> {
        let mut pkt = [0u8; AURA_PACKET_LEN];
        pkt[0] = AURA_REPORT_ID;
        pkt[1] = CMD_SET_EFFECT;
        pkt[2] = channel;
        pkt[3] = 0x00;
        pkt[4] = 0x00;
        pkt[5] = mode_val;
        handle.write(&pkt)?;
        Ok(())
    }

    fn send_effect_color(&mut self, start_led: u8, led_count: u8, color: Rgb) -> Result<()> {
        let count = led_count.clamp(1, 16);
        // u32 math: `1u16 << 16` overflowed (panic in debug, empty mask in release)
        // on boards reporting 16 fixed LEDs.
        let mask: u16 = ((((1u32 << count) - 1) << start_led.min(15)) & 0xFFFF) as u16;
        let mut pkt = [0u8; AURA_PACKET_LEN];
        pkt[0] = AURA_REPORT_ID;
        pkt[1] = CMD_SET_COLOR;
        // ASUS Aura 0x36 mask is big-endian (high byte first)
        pkt[2] = (mask >> 8) as u8;
        pkt[3] = (mask & 0xFF) as u8;
        pkt[4] = 0x00;
        for i in 0..count as usize {
            let base = 5 + (start_led as usize + i) * 3;
            if base + 2 < AURA_PACKET_LEN {
                pkt[base] = color.r;
                pkt[base + 1] = color.g;
                pkt[base + 2] = color.b;
            }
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

    fn ensure_direct_mode(&mut self) -> Result<()> {
        if !self.channels_in_direct {
            for &ch in &self.all_effect_channels {
                Self::write_effect_channel(self.handle.as_mut(), ch, 0xFF)?;
            }
            self.channels_in_direct = true;
        }
        Ok(())
    }

    fn send_direct_packets(&mut self, direct_channel: u8, colors: &[Rgb]) -> Result<()> {
        if colors.is_empty() {
            return Ok(());
        }
        let mut cmd = direct_channel;
        let mut leds_configured: usize = 0;
        let mut leds_offset: u8 = 0;
        let total = colors.len();

        while leds_configured < total {
            let remaining = total - leds_configured;
            let chunk = remaining.min(MAX_LEDS_PER_DIRECT_PACKET);
            let is_last = leds_configured + chunk >= total;
            if is_last {
                cmd |= DIRECT_APPLY_FLAG;
            }

            let mut pkt = [0u8; AURA_PACKET_LEN];
            pkt[0] = AURA_REPORT_ID;
            pkt[1] = CMD_DIRECT;
            pkt[2] = cmd;
            pkt[3] = leds_offset;
            pkt[4] = chunk as u8;
            for (i, c) in colors[leds_configured..leds_configured + chunk]
                .iter()
                .enumerate()
            {
                let off = 5 + i * 3;
                pkt[off] = c.r;
                pkt[off + 1] = c.g;
                pkt[off + 2] = c.b;
            }
            self.handle.write(&pkt)?;

            leds_configured += chunk;
            if leds_configured > 255 {
                cmd |= DIRECT_8BIT_OVERFLOW_FLAG;
                leds_offset = (leds_configured - 256) as u8;
            } else {
                leds_offset = leds_configured as u8;
            }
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
            self.channels_in_direct = false;
            return self.ensure_direct_mode();
        }

        self.channels_in_direct = false;
        let mut start_led: u8 = 0;
        let channels = self.channels.clone();
        for ch in channels {
            Self::write_effect_channel(self.handle.as_mut(), ch.effect_channel, mode.value as u8)?;
            if mode.capabilities.mode_specific_color {
                let c = color.unwrap_or(Rgb::new(0, 102, 255));
                self.send_effect_color(start_led, ch.effect_led_count, c)?;
            }
            start_led = start_led.saturating_add(ch.effect_led_count);
        }
        self.send_commit()?;
        Ok(())
    }

    fn reacquire(&mut self) -> Result<()> {
        if !is_addressable_only(self.info.product_id) {
            Self::send_gen1(self.handle.as_mut());
        }
        self.channels_in_direct = false;
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        let ch = *self
            .channels
            .get(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, self.zones.len()))?;
        self.active_mode = 0;
        self.ensure_direct_mode()?;
        self.send_direct_packets(ch.direct_channel, colors)
    }
}

fn is_addressable_only(product_id: u16) -> bool {
    matches!(product_id, 0x1867 | 0x1872 | 0x18A3 | 0x18A5)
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

    fn mock_b650m_device() -> (HidDeviceInfo, MockHidHandle) {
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
        (dev, handle)
    }

    #[test]
    fn reacquire_sends_direct_mode_again_before_the_next_colors() {
        let (dev, handle) = mock_b650m_device();
        let mut ctrl = AsusAuraController::new(&dev, Box::new(handle.clone())).unwrap();
        let red = [Rgb::new(255, 0, 0)];
        let commands = |skip: usize| -> Vec<(u8, u8, u8)> {
            let writes = handle.recorded_writes();
            writes[skip..].iter().map(|p| (p[1], p[2], p[5])).collect()
        };
        let init = handle.recorded_writes().len();
        ctrl.set_zone_leds(0, &red).unwrap();
        assert_eq!(commands(init), [(CMD_DIRECT, 0x84, 255)]);

        // Another program changed the mode, so the board ignores Direct packets.
        let before = handle.recorded_writes().len();
        ctrl.reacquire().unwrap();
        ctrl.set_zone_leds(0, &red).unwrap();
        ctrl.set_zone_leds(0, &red).unwrap();
        assert_eq!(
            commands(before),
            [
                (0x52, 0x53, 0),
                (CMD_SET_EFFECT, 3, 0xFF),
                (CMD_SET_EFFECT, 0, 0xFF),
                (CMD_SET_EFFECT, 1, 0xFF),
                (CMD_SET_EFFECT, 2, 0xFF),
                (CMD_DIRECT, 0x84, 255),
                (CMD_DIRECT, 0x84, 255),
            ]
        );
    }

    #[test]
    fn asus_solid_color_hits_all_four_zones_with_exact_direct_channels() {
        let (dev, handle) = mock_b650m_device();
        let mut ctrl = AsusAuraController::new(&dev, Box::new(handle.clone())).unwrap();
        assert_eq!(ctrl.zones().len(), 4);
        assert_eq!(ctrl.total_leds(), 361);
        assert_eq!(ctrl.info().firmware, "AULA3-AR32-0309");

        let init_writes = handle.recorded_writes();
        assert!(init_writes
            .iter()
            .any(|p| p[1] == 0x52 && p[2] == 0x53 && p[4] == 0x01));
        let eff_directs: Vec<u8> = init_writes
            .iter()
            .filter(|p| p[1] == CMD_SET_EFFECT && p[5] == 0xFF)
            .map(|p| p[2])
            .collect();
        assert_eq!(eff_directs, vec![3, 0, 1, 2]);

        let before = handle.recorded_writes().len();
        ctrl.set_all_leds(&vec![Rgb::new(0x00, 0xD4, 0xFF); 361])
            .unwrap();
        let after = &handle.recorded_writes()[before..];

        assert_eq!(after.len(), 1 + 6 + 6 + 6);
        assert_eq!(after[0][1], CMD_DIRECT);
        assert_eq!(after[0][2], FIXED_DIRECT_CHANNEL | DIRECT_APPLY_FLAG);
        assert_eq!(after[0][4], 1);
        assert_eq!(&after[0][5..8], &[0x00, 0xD4, 0xFF]);

        assert_eq!(after[6][2], DIRECT_APPLY_FLAG);
        assert_eq!(after[12][2], 0x01 | DIRECT_APPLY_FLAG);
        assert_eq!(after[18][2], 0x02 | DIRECT_APPLY_FLAG);
    }

    #[test]
    fn stale_input_report_is_drained_before_queries() {
        let (dev, handle) = mock_b650m_device();
        let mut stale = vec![0u8; 65];
        stale[0] = 0xEC;
        stale[1] = 0x30;
        stale[4 + 0x02] = 7; // would mis-detect 7 ARGB headers if read as a reply
        handle.push_stale_report(stale);
        let ctrl = AsusAuraController::new(&dev, Box::new(handle.clone())).unwrap();
        assert_eq!(ctrl.info().firmware, "AULA3-AR32-0309");
        assert_eq!(ctrl.zones().len(), 4);
    }

    #[test]
    fn effect_color_mask_with_16_fixed_leds_does_not_overflow() {
        let (dev, handle) = mock_b650m_device();
        let mut ctrl = AsusAuraController::new(&dev, Box::new(handle.clone())).unwrap();
        let before = handle.recorded_writes().len();
        ctrl.send_effect_color(0, 16, Rgb::new(1, 2, 3)).unwrap();
        let pkt = &handle.recorded_writes()[before];
        assert_eq!((pkt[2], pkt[3]), (0xFF, 0xFF));
    }

    #[test]
    fn asus_direct_sets_overflow_flag_above_255_leds() {
        let (dev, handle) = mock_b650m_device();
        let mut ctrl = AsusAuraController::new(&dev, Box::new(handle.clone())).unwrap();
        ctrl.resize_zone(1, 300).unwrap();
        let before = handle.recorded_writes().len();
        ctrl.set_zone_leds(1, &vec![Rgb::new(10, 20, 30); 300])
            .unwrap();
        let pkts = &handle.recorded_writes()[before..];
        assert_eq!(pkts.len(), 15);
        assert_eq!(
            pkts[13][2] & DIRECT_8BIT_OVERFLOW_FLAG,
            DIRECT_8BIT_OVERFLOW_FLAG
        );
        assert_eq!(pkts[13][3], 4);
        assert_eq!(pkts[14][2], DIRECT_8BIT_OVERFLOW_FLAG | DIRECT_APPLY_FLAG);
    }

    #[test]
    fn asus_transitions_cleanly_from_hardware_rainbow_back_to_direct() {
        let (dev, handle) = mock_b650m_device();
        let mut ctrl = AsusAuraController::new(&dev, Box::new(handle.clone())).unwrap();
        let rainbow_idx = ctrl.find_mode("Rainbow").unwrap();
        ctrl.set_mode(rainbow_idx, None, None).unwrap();

        let before = handle.recorded_writes().len();
        ctrl.set_zone_leds(1, &[Rgb::BLACK; 20]).unwrap();
        let pkts = &handle.recorded_writes()[before..];
        assert_eq!(
            pkts.iter()
                .filter(|p| p[1] == CMD_SET_EFFECT && p[5] == 0xFF)
                .count(),
            4
        );
        assert_eq!(pkts.last().unwrap()[1], CMD_DIRECT);
        assert_eq!(pkts.last().unwrap()[2], 0x80);
    }

    #[test]
    fn asus_mode_color_uses_big_endian_mask() {
        let (dev, handle) = mock_b650m_device();
        let mut ctrl = AsusAuraController::new(&dev, Box::new(handle.clone())).unwrap();
        let breath_idx = ctrl.find_mode("Breathing").unwrap();
        let before = handle.recorded_writes().len();
        ctrl.set_mode(breath_idx, Some(Rgb::new(0x00, 0x66, 0xFF)), None)
            .unwrap();
        let pkts = &handle.recorded_writes()[before..];
        let color_pkts: Vec<&Vec<u8>> = pkts.iter().filter(|p| p[1] == CMD_SET_COLOR).collect();
        assert_eq!(color_pkts.len(), 4);
        assert_eq!(color_pkts[0][2], 0x00);
        assert_eq!(color_pkts[0][3], 0x01);
        assert_eq!(&color_pkts[0][5..8], &[0x00, 0x66, 0xFF]);
    }

    #[test]
    fn zero_luminosity_turns_off_hardware_rainbow_via_direct_black() {
        use crate::profile::{find_profile_in, ProfileEffect};
        let (dev, handle) = mock_b650m_device();
        let mut ctrl = AsusAuraController::new(&dev, Box::new(handle.clone())).unwrap();
        let dir = std::env::temp_dir().join("argbfy-no-such-profiles-dir");
        let prof = find_profile_in(&dir, "motherboard-default").unwrap();
        assert!(matches!(prof.effect, ProfileEffect::HardwareMode { .. }));

        prof.apply(
            &mut ctrl,
            Some(100),
            crate::color::LuminosityCurve::Perceptual,
        )
        .unwrap();
        let rainbow = ctrl.find_mode("Rainbow").unwrap();
        assert_eq!(ctrl.active_mode(), rainbow);

        let before = handle.recorded_writes().len();
        let warning = prof
            .apply(
                &mut ctrl,
                Some(0),
                crate::color::LuminosityCurve::Perceptual,
            )
            .unwrap();
        assert!(warning.is_none());
        assert_eq!(ctrl.active_mode(), 0, "0% must switch to Direct");
        let after = &handle.recorded_writes()[before..];
        let direct: Vec<&Vec<u8>> = after.iter().filter(|p| p[1] == CMD_DIRECT).collect();
        assert!(!direct.is_empty());
        for p in direct {
            assert!(p[5..].iter().all(|b| *b == 0), "0% must write black pixels");
        }
    }
}
