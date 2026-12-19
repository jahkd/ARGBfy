//! SMBus DRAM RGB drivers:
//! - Corsair Vengeance / Dominator SMBus DRAM (0x58..=0x5F, 0xA0..0xAF == 0xBA)
//! - Crucial Ballistix SMBus DRAM (0x20..=0x27, 0x39..=0x3F, 0x1030 == "Micron")
//! - Kingston Fury DDR4/DDR5 SMBus DRAM (0x58..=0x67, reg 0x06 model ID)

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::ene_smbus::is_chipset_smbus;
use crate::drivers::DriverDescriptor;
use crate::transport::SmbusBus;

pub fn descriptor_corsair_dram() -> DriverDescriptor {
    DriverDescriptor {
        id: "corsair-dram-smbus",
        vendor: "Corsair",
        protocol: "SMBus/I2C Vengeance / Dominator DRAM (opt-in)",
        devices: Vec::new(),
    }
}

pub fn descriptor_crucial_dram() -> DriverDescriptor {
    DriverDescriptor {
        id: "crucial-dram-smbus",
        vendor: "Crucial",
        protocol: "SMBus/I2C Ballistix DRAM (opt-in)",
        devices: Vec::new(),
    }
}

pub fn descriptor_kingston_fury() -> DriverDescriptor {
    DriverDescriptor {
        id: "kingston-fury-smbus",
        vendor: "Kingston",
        protocol: "SMBus/I2C Fury DDR4/DDR5 DRAM (opt-in)",
        devices: Vec::new(),
    }
}

// ============================================================================
// Corsair Vengeance SMBus DRAM
// ============================================================================

const CORSAIR_CMD_FADE_TIME: u8 = 0xA4;
const CORSAIR_CMD_MODE: u8 = 0xA6;
const CORSAIR_CMD_RED: u8 = 0xB0;
const CORSAIR_CMD_GREEN: u8 = 0xB1;
const CORSAIR_CMD_BLUE: u8 = 0xB2;
const CORSAIR_MODE_SINGLE: u8 = 0x00;

pub fn probe_corsair_dram(bus: &mut dyn SmbusBus) -> Vec<u8> {
    if !is_chipset_smbus(bus.info()) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for addr in 0x58..=0x5F {
        let mut all_ba = true;
        for reg in 0xA0..0xB0 {
            if bus.read_byte_data(addr, reg).ok() != Some(0xBA) {
                all_ba = false;
                break;
            }
        }
        if all_ba {
            found.push(addr);
        }
    }
    found
}

pub struct CorsairDramController {
    bus: Box<dyn SmbusBus>,
    addr: u8,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl CorsairDramController {
    pub fn new(bus: Box<dyn SmbusBus>, addr: u8) -> Self {
        let bus_id = bus.info().bus_id;
        Self {
            bus,
            addr,
            info: DeviceInfo {
                driver: "corsair-dram-smbus".to_string(),
                vendor: "Corsair".to_string(),
                name: format!("Corsair Vengeance DRAM (0x{addr:02X})"),
                description: format!("Corsair SMBus DRAM on /dev/i2c-{bus_id} addr 0x{addr:02X}"),
                device_type: DeviceType::Memory,
                vendor_id: 0x1B1C,
                product_id: addr as u16,
                firmware: String::new(),
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x{addr:02x}"),
            },
            zones: vec![Zone {
                name: "DIMM".to_string(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            }],
            modes: vec![Mode::direct(0), Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
        }
    }
}

impl RgbController for CorsairDramController {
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
        let z = self
            .zones
            .get(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, self.zones.len()))?;
        Err(ControllerError::InvalidZoneSize {
            zone: z.name.clone(),
            size: new_size,
            min: z.leds_min,
            max: z.leds_max,
        })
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
        let c = if self.modes[mode_idx].name == "Off" {
            Rgb::BLACK
        } else {
            let base = color.unwrap_or(Rgb::WHITE);
            match brightness_pct {
                Some(pct) => base.scale_luminosity(pct, crate::color::LuminosityCurve::Perceptual),
                None => base,
            }
        };
        self.set_zone_leds(0, &[c])
    }
    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        let Some(&c) = colors.first() else {
            return Ok(());
        };
        self.bus
            .write_byte_data(self.addr, CORSAIR_CMD_FADE_TIME, 0x00)?;
        self.bus.write_byte_data(self.addr, CORSAIR_CMD_RED, c.r)?;
        self.bus
            .write_byte_data(self.addr, CORSAIR_CMD_GREEN, c.g)?;
        self.bus.write_byte_data(self.addr, CORSAIR_CMD_BLUE, c.b)?;
        self.bus
            .write_byte_data(self.addr, CORSAIR_CMD_MODE, CORSAIR_MODE_SINGLE)
    }
}

// ============================================================================
// Crucial Ballistix SMBus DRAM
// ============================================================================

const CRUCIAL_PROBE_ADDRS: &[u8] = &[0x20, 0x21, 0x22, 0x23, 0x39, 0x3A, 0x3B, 0x3C];

fn crucial_read_reg(bus: &mut dyn SmbusBus, addr: u8, reg: u16) -> Result<u8> {
    bus.write_word_data(addr, 0x00, reg.swap_bytes())?;
    bus.read_byte_data(addr, 0x81)
}

fn crucial_write_reg(bus: &mut dyn SmbusBus, addr: u8, reg: u16, val: u8) -> Result<()> {
    bus.write_word_data(addr, 0x00, reg.swap_bytes())?;
    bus.write_byte_data(addr, 0x01, val)
}

pub fn probe_crucial_dram(bus: &mut dyn SmbusBus) -> Vec<u8> {
    if !is_chipset_smbus(bus.info()) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for &addr in CRUCIAL_PROBE_ADDRS {
        let mut sig = [0u8; 6];
        let mut ok = true;
        for (i, slot) in sig.iter_mut().enumerate() {
            match crucial_read_reg(bus, addr, 0x1030 + i as u16) {
                Ok(b) => *slot = b,
                Err(_) => {
                    ok = false;
                    break;
                }
            }
        }
        if ok && &sig == b"Micron" {
            found.push(addr);
        }
    }
    found
}

pub struct CrucialDramController {
    bus: Box<dyn SmbusBus>,
    addr: u8,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl CrucialDramController {
    pub fn new(bus: Box<dyn SmbusBus>, addr: u8) -> Self {
        let bus_id = bus.info().bus_id;
        Self {
            bus,
            addr,
            info: DeviceInfo {
                driver: "crucial-dram-smbus".to_string(),
                vendor: "Crucial".to_string(),
                name: format!("Crucial Ballistix DRAM (0x{addr:02X})"),
                description: format!(
                    "Crucial Ballistix SMBus DRAM on /dev/i2c-{bus_id} addr 0x{addr:02X}"
                ),
                device_type: DeviceType::Memory,
                vendor_id: 0,
                product_id: addr as u16,
                firmware: String::new(),
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x{addr:02x}"),
            },
            zones: vec![Zone {
                name: "DIMM".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: 8,
                leds_min: 8,
                leds_max: 8,
            }],
            modes: vec![Mode::direct(0), Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
        }
    }
}

impl RgbController for CrucialDramController {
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
        let z = self
            .zones
            .get(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, self.zones.len()))?;
        Err(ControllerError::InvalidZoneSize {
            zone: z.name.clone(),
            size: new_size,
            min: z.leds_min,
            max: z.leds_max,
        })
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
        let fill = if self.modes[mode_idx].name == "Off" {
            Rgb::BLACK
        } else {
            let base = color.unwrap_or(Rgb::WHITE);
            match brightness_pct {
                Some(pct) => base.scale_luminosity(pct, crate::color::LuminosityCurve::Perceptual),
                None => base,
            }
        };
        self.set_zone_leds(0, &[fill; 8])
    }
    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        for (i, c) in colors.iter().take(8).enumerate() {
            crucial_write_reg(self.bus.as_mut(), self.addr, 0x82E9, 1u8 << i)?;
            crucial_write_reg(self.bus.as_mut(), self.addr, 0x82EA, 0x00)?;
            crucial_write_reg(self.bus.as_mut(), self.addr, 0x82EB, 0x00)?;
            crucial_write_reg(self.bus.as_mut(), self.addr, 0x82EC, 0x00)?;
            crucial_write_reg(self.bus.as_mut(), self.addr, 0x82ED, c.r)?;
            crucial_write_reg(self.bus.as_mut(), self.addr, 0x82EE, c.g)?;
            crucial_write_reg(self.bus.as_mut(), self.addr, 0x82EF, c.b)?;
            crucial_write_reg(self.bus.as_mut(), self.addr, 0x82F0, 0x01)?;
        }
        Ok(())
    }
}

// ============================================================================
// Kingston Fury DDR4/DDR5 SMBus DRAM
// ============================================================================

const FURY_REG_MODEL: u8 = 0x06;
const FURY_REG_APPLY: u8 = 0x08;
const FURY_REG_MODE: u8 = 0x09;
const FURY_REG_BASE_RED: u8 = 0x50;
const FURY_BEGIN_TRANSFER: u8 = 0x53;
const FURY_END_TRANSFER: u8 = 0x44;
const FURY_MODE_DIRECT: u8 = 0x10;

const FURY_KNOWN_MODELS: &[u8] = &[0x10, 0x11, 0x12, 0x15, 0x21, 0x23];

pub fn probe_kingston_fury(bus: &mut dyn SmbusBus) -> Vec<(u8, bool)> {
    if !is_chipset_smbus(bus.info()) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for addr in (0x58u8..=0x5F).chain(0x60u8..=0x67) {
        if let Ok(word) = bus.read_word_data(addr, FURY_REG_MODEL) {
            let model = ((word >> 8) & 0xFF) as u8;
            if FURY_KNOWN_MODELS.contains(&model) {
                let is_ddr5 = addr >= 0x60 || matches!(model, 0x10..=0x15);
                found.push((addr, is_ddr5));
            }
        }
    }
    found
}

pub struct KingstonFuryController {
    bus: Box<dyn SmbusBus>,
    addr: u8,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl KingstonFuryController {
    pub fn new(bus: Box<dyn SmbusBus>, addr: u8, is_ddr5: bool) -> Self {
        let bus_id = bus.info().bus_id;
        let leds = if is_ddr5 { 12 } else { 10 };
        let gen = if is_ddr5 { "DDR5" } else { "DDR4" };
        Self {
            bus,
            addr,
            info: DeviceInfo {
                driver: "kingston-fury-smbus".to_string(),
                vendor: "Kingston".to_string(),
                name: format!("Kingston Fury {gen} DRAM (0x{addr:02X})"),
                description: format!(
                    "Kingston Fury {gen} SMBus DRAM on /dev/i2c-{bus_id} addr 0x{addr:02X}"
                ),
                device_type: DeviceType::Memory,
                vendor_id: 0,
                product_id: addr as u16,
                firmware: String::new(),
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x{addr:02x}"),
            },
            zones: vec![Zone {
                name: "DIMM".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: leds,
                leds_min: leds,
                leds_max: leds,
            }],
            modes: vec![Mode::direct(0), Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
        }
    }
}

impl RgbController for KingstonFuryController {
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
        let z = self
            .zones
            .get(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, self.zones.len()))?;
        Err(ControllerError::InvalidZoneSize {
            zone: z.name.clone(),
            size: new_size,
            min: z.leds_min,
            max: z.leds_max,
        })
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
        let fill = if self.modes[mode_idx].name == "Off" {
            Rgb::BLACK
        } else {
            let base = color.unwrap_or(Rgb::WHITE);
            match brightness_pct {
                Some(pct) => base.scale_luminosity(pct, crate::color::LuminosityCurve::Perceptual),
                None => base,
            }
        };
        let count = self.zones[0].leds_count;
        self.set_zone_leds(0, &vec![fill; count])
    }
    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        if colors.is_empty() {
            return Ok(());
        }
        let max_leds = self.zones[0].leds_count;
        self.bus
            .write_byte_data(self.addr, FURY_REG_APPLY, FURY_BEGIN_TRANSFER)?;
        self.bus
            .write_byte_data(self.addr, FURY_REG_MODE, FURY_MODE_DIRECT)?;
        for (i, c) in colors.iter().take(max_leds).enumerate() {
            let base = FURY_REG_BASE_RED + (i as u8 * 3);
            self.bus.write_byte_data(self.addr, base, c.r)?;
            self.bus.write_byte_data(self.addr, base + 1, c.g)?;
            self.bus.write_byte_data(self.addr, base + 2, c.b)?;
        }
        self.bus
            .write_byte_data(self.addr, FURY_REG_APPLY, FURY_END_TRANSFER)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockSmbusBus, SmbusBusInfo, SmbusOp};

    fn chipset_bus() -> MockSmbusBus {
        MockSmbusBus::new(SmbusBusInfo {
            bus_id: 1,
            name: "SMBus I801 adapter".into(),
            pci_vendor: 0x8086,
            pci_device: 0x7AA3,
            pci_subvendor: 0,
            pci_subdevice: 0,
        })
    }

    #[test]
    fn corsair_dram_detects_ba_signature_and_writes_rgb() {
        let mut bus = chipset_bus();
        for reg in 0xA0..0xB0 {
            bus.set_byte(0x58, reg, 0xBA);
        }
        assert_eq!(probe_corsair_dram(&mut bus), vec![0x58]);
        let mut ctrl = CorsairDramController::new(Box::new(bus.clone()), 0x58);
        ctrl.set_zone_leds(0, &[Rgb::new(10, 20, 30)]).unwrap();
        let ops = bus.recorded_ops();
        assert!(ops.contains(&SmbusOp::WriteByte {
            addr: 0x58,
            reg: CORSAIR_CMD_RED,
            val: 10
        }));
        assert!(ops.contains(&SmbusOp::WriteByte {
            addr: 0x58,
            reg: CORSAIR_CMD_GREEN,
            val: 20
        }));
        assert!(ops.contains(&SmbusOp::WriteByte {
            addr: 0x58,
            reg: CORSAIR_CMD_BLUE,
            val: 30
        }));
    }

    #[test]
    fn crucial_dram_detects_micron_signature_and_writes_led_0() {
        let mut bus = chipset_bus();
        bus.set_paged_bytes(0x20, 0x1030, b"Micron");
        assert_eq!(probe_crucial_dram(&mut bus), vec![0x20]);
        let mut ctrl = CrucialDramController::new(Box::new(bus.clone()), 0x20);
        ctrl.set_zone_leds(0, &[Rgb::new(0xAA, 0xBB, 0xCC)])
            .unwrap();
        let ops = bus.recorded_ops();
        assert!(ops.contains(&SmbusOp::WriteByte {
            addr: 0x20,
            reg: 0x01,
            val: 0xAA
        }));
        assert!(ops.contains(&SmbusOp::WriteByte {
            addr: 0x20,
            reg: 0x01,
            val: 0xBB
        }));
        assert!(ops.contains(&SmbusOp::WriteByte {
            addr: 0x20,
            reg: 0x01,
            val: 0xCC
        }));
    }

    #[test]
    fn kingston_fury_detects_ddr5_model_and_brackets_transfer() {
        let mut bus = chipset_bus();
        bus.set_word(0x60, FURY_REG_MODEL, 0x1000); // Beast DDR5 (0x10 in high byte)
        assert_eq!(probe_kingston_fury(&mut bus), vec![(0x60, true)]);
        let mut ctrl = KingstonFuryController::new(Box::new(bus.clone()), 0x60, true);
        assert_eq!(ctrl.zones()[0].leds_count, 12);
        ctrl.set_zone_leds(0, &[Rgb::new(5, 6, 7)]).unwrap();
        let ops = bus.recorded_ops();
        assert!(ops.contains(&SmbusOp::WriteByte {
            addr: 0x60,
            reg: FURY_REG_APPLY,
            val: FURY_BEGIN_TRANSFER
        }));
        assert!(ops.contains(&SmbusOp::WriteByte {
            addr: 0x60,
            reg: FURY_REG_BASE_RED,
            val: 5
        }));
        assert!(ops.contains(&SmbusOp::WriteByte {
            addr: 0x60,
            reg: FURY_REG_APPLY,
            val: FURY_END_TRANSFER
        }));
    }
}
