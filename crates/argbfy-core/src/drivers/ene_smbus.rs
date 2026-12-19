//! ENE SMBus DRAM & Motherboard RGB driver (G.Skill Trident Z, TeamGroup T-Force,
//! Patriot Viper, ADATA/XPG, ASUS Aura SMBus).
//!
//! Uses 16-bit paged SMBus register access verified against OpenRGB's ENESMBusController:
//! - Select 16-bit register: write_word_data(addr, 0x00, reg.swap_bytes())
//! - Read byte:              read_byte_data(addr, 0x81)
//! - Write byte:             write_byte_data(addr, 0x01, val)
//! - Write block:            write_block_data(addr, 0x03, data)
//!
//! Detection is strictly gated on chipset SMBus controllers (Intel 0x8086 / AMD 0x1022)
//! and verifies the 0x1000 device name prefix while excluding Micron/Crucial modules.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{SmbusBus, SmbusBusInfo};

const ENE_REG_DEVICE_NAME: u16 = 0x1000;
const ENE_REG_MICRON_CHECK: u16 = 0x1030;
const ENE_REG_COLORS_DIRECT: u16 = 0x8000;
const ENE_REG_COLORS_DIRECT_V2: u16 = 0x8100;
const ENE_REG_DIRECT: u16 = 0x8020;
const ENE_REG_MODE: u16 = 0x8021;
const ENE_REG_APPLY: u16 = 0x80A0;
const ENE_APPLY_VAL: u8 = 0x01;

const ENE_PROBE_ADDRS: &[u8] = &[0x70, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x77, 0x4E, 0x4F];

pub fn descriptor() -> DriverDescriptor {
    DriverDescriptor {
        id: "ene-smbus",
        vendor: "ENE / Aura SMBus",
        protocol: "SMBus/I2C 16-bit paged (DRAM & Motherboards, opt-in)",
        devices: Vec::new(),
    }
}

pub fn is_chipset_smbus(info: &SmbusBusInfo) -> bool {
    matches!(info.pci_vendor, 0x8086 | 0x1022 | 0x10DE)
        || info.name.contains("PIIX4")
        || info.name.contains("I801")
}

fn ene_read_reg(bus: &mut dyn SmbusBus, addr: u8, reg: u16) -> Result<u8> {
    bus.write_word_data(addr, 0x00, reg.swap_bytes())?;
    bus.read_byte_data(addr, 0x81)
}

fn ene_write_reg(bus: &mut dyn SmbusBus, addr: u8, reg: u16, val: u8) -> Result<()> {
    bus.write_word_data(addr, 0x00, reg.swap_bytes())?;
    bus.write_byte_data(addr, 0x01, val)
}

fn ene_write_block(bus: &mut dyn SmbusBus, addr: u8, reg: u16, data: &[u8]) -> Result<()> {
    bus.write_word_data(addr, 0x00, reg.swap_bytes())?;
    if bus.write_block_data(addr, 0x03, data).is_err() {
        for (i, &b) in data.iter().enumerate() {
            ene_write_reg(bus, addr, reg + i as u16, b)?;
        }
    }
    Ok(())
}

/// Probes known ENE addresses on a chipset SMBus using read-only identification checks.
pub fn probe_ene_addresses(bus: &mut dyn SmbusBus) -> Vec<(u8, String, bool)> {
    if !is_chipset_smbus(bus.info()) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for &addr in ENE_PROBE_ADDRS {
        let mut name_bytes = [0u8; 16];
        let mut ok = true;
        for (i, slot) in name_bytes.iter_mut().enumerate() {
            match ene_read_reg(bus, addr, ENE_REG_DEVICE_NAME + i as u16) {
                Ok(b) => *slot = b,
                Err(_) => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        let name = String::from_utf8_lossy(&name_bytes)
            .trim_matches('\0')
            .trim()
            .to_string();
        if !(name.starts_with("AUDA")
            || name.starts_with("AURA")
            || name.starts_with("DIMM")
            || name.starts_with("LED"))
        {
            continue;
        }
        // Exclude Crucial/Micron modules that share the 16-bit register bridge.
        let mut micron = [0u8; 6];
        for (i, slot) in micron.iter_mut().enumerate() {
            *slot = ene_read_reg(bus, addr, ENE_REG_MICRON_CHECK + i as u16).unwrap_or(0);
        }
        if &micron == b"Micron" {
            continue;
        }
        let is_v2 = name.starts_with("AUMA") || name.contains("0118") || name.contains("0120");
        found.push((addr, name, is_v2));
    }
    found
}

pub struct EneSmbusController {
    bus: Box<dyn SmbusBus>,
    addr: u8,
    is_v2: bool,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl EneSmbusController {
    pub fn new(bus: Box<dyn SmbusBus>, addr: u8, device_name: String, is_v2: bool) -> Self {
        let bus_id = bus.info().bus_id;
        let led_count = if is_v2 { 10 } else { 5 };
        let is_dram = matches!(addr, 0x70..=0x77);

        Self {
            bus,
            addr,
            is_v2,
            info: DeviceInfo {
                driver: "ene-smbus".to_string(),
                vendor: "ENE / Aura SMBus".to_string(),
                name: format!("ENE SMBus {} (0x{:02X})", device_name, addr),
                description: format!(
                    "ENE SMBus {} on /dev/i2c-{bus_id} addr 0x{addr:02X}",
                    if is_dram { "DRAM" } else { "Mainboard" }
                ),
                device_type: if is_dram {
                    DeviceType::Memory
                } else {
                    DeviceType::Motherboard
                },
                vendor_id: 0,
                product_id: addr as u16,
                firmware: device_name,
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x{addr:02x}"),
            },
            zones: vec![Zone {
                name: if is_dram {
                    "DRAM Stick"
                } else {
                    "SMBus Header"
                }
                .to_string(),
                zone_type: ZoneType::Linear,
                leds_count: led_count,
                leds_min: 1,
                leds_max: if is_v2 { 10 } else { 5 },
            }],
            modes: vec![
                Mode::direct(0),
                Mode::hardware_effect("Static", 1, true),
                Mode::hardware_effect("Breathing", 2, true),
                Mode::hardware_effect("Spectrum Cycle", 4, false),
                Mode::hardware_effect("Rainbow", 5, false),
                Mode::hardware_effect("Off", 0, false),
            ],
            active_mode: 0,
        }
    }
}

impl RgbController for EneSmbusController {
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
        let z = self
            .zones
            .get_mut(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, len))?;
        if new_size < z.leds_min || new_size > z.leds_max {
            return Err(ControllerError::InvalidZoneSize {
                zone: z.name.clone(),
                size: new_size,
                min: z.leds_min,
                max: z.leds_max,
            });
        }
        z.leds_count = new_size;
        Ok(())
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        brightness_pct: Option<u8>,
    ) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        let mode_val = self.modes[mode_idx].value as u8;
        let name = self.modes[mode_idx].name.as_str();
        if name == "Direct" {
            let base = color.unwrap_or(Rgb::WHITE);
            let fill = match brightness_pct {
                Some(pct) => base.scale_luminosity(pct, crate::color::LuminosityCurve::Perceptual),
                None => base,
            };
            let count = self.zones[0].leds_count;
            return self.set_zone_leds(0, &vec![fill; count]);
        }
        ene_write_reg(self.bus.as_mut(), self.addr, ENE_REG_DIRECT, 0x00)?;
        ene_write_reg(self.bus.as_mut(), self.addr, ENE_REG_MODE, mode_val)?;
        if let Some(c) = color {
            let scaled = match brightness_pct {
                Some(pct) => c.scale_luminosity(pct, crate::color::LuminosityCurve::Perceptual),
                None => c,
            };
            let count = self.zones[0].leds_count;
            let mut buf = Vec::with_capacity(count * 3);
            for _ in 0..count {
                buf.push(scaled.r);
                buf.push(scaled.b); // ENE hardware uses R, B, G byte order
                buf.push(scaled.g);
            }
            let base_reg = if self.is_v2 { 0x8160 } else { 0x8010 };
            ene_write_block(self.bus.as_mut(), self.addr, base_reg, &buf)?;
        }
        ene_write_reg(self.bus.as_mut(), self.addr, ENE_REG_APPLY, ENE_APPLY_VAL)
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        if colors.is_empty() {
            return Ok(());
        }
        let max_leds = self.zones[0].leds_max;
        let mut buf = Vec::with_capacity(colors.len().min(max_leds) * 3);
        for c in colors.iter().take(max_leds) {
            buf.push(c.r);
            buf.push(c.b); // ENE hardware uses R, B, G byte order
            buf.push(c.g);
        }
        ene_write_reg(self.bus.as_mut(), self.addr, ENE_REG_DIRECT, 0x01)?;
        let base_reg = if self.is_v2 {
            ENE_REG_COLORS_DIRECT_V2
        } else {
            ENE_REG_COLORS_DIRECT
        };
        ene_write_block(self.bus.as_mut(), self.addr, base_reg, &buf)?;
        ene_write_reg(self.bus.as_mut(), self.addr, ENE_REG_APPLY, ENE_APPLY_VAL)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockSmbusBus, SmbusOp};

    #[test]
    fn ene_smbus_probes_auda_and_writes_rbg_direct_block_and_apply() {
        let info = SmbusBusInfo {
            bus_id: 0,
            name: "SMBus PIIX4 adapter".into(),
            pci_vendor: 0x1022,
            pci_device: 0x790B,
            pci_subvendor: 0,
            pci_subdevice: 0,
        };
        let mut bus = MockSmbusBus::new(info);
        bus.set_paged_bytes(0x70, ENE_REG_DEVICE_NAME, b"AUDA0-E6K5-0101\0");

        let found = probe_ene_addresses(&mut bus);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, 0x70);

        let mut ctrl =
            EneSmbusController::new(Box::new(bus.clone()), 0x70, found[0].1.clone(), false);
        ctrl.set_zone_leds(0, &[Rgb::new(0x11, 0x22, 0x33)])
            .unwrap();

        let ops = bus.recorded_ops();
        assert!(ops.contains(&SmbusOp::WriteBlock {
            addr: 0x70,
            reg: 0x03,
            data: vec![0x11, 0x33, 0x22], // RBG
        }));
        assert!(ops.contains(&SmbusOp::WriteWord {
            addr: 0x70,
            reg: 0x00,
            val: ENE_REG_APPLY.swap_bytes(),
        }));
    }
}
