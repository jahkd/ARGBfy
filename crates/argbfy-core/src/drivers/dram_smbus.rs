//! SMBus DRAM RGB drivers:
//! - Corsair Vengeance / Dominator SMBus DRAM (0x58..=0x5F, 0xA0..0xAF == 0xBA)
//! - Crucial Ballistix SMBus DRAM (0x20..=0x23, 0x39..=0x3C, text "Micron")
//! - Kingston Fury DDR4 (0x58..=0x5F) and DDR5 (0x60..=0x67), with a Kingston SPD

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::ene_smbus::{has_ene_register_pattern, is_chipset_smbus};
use crate::drivers::DriverDescriptor;
use crate::transport::SmbusBus;
use std::time::Duration;

pub fn descriptor_corsair_dram() -> DriverDescriptor {
    DriverDescriptor {
        id: "corsair-dram-smbus",
        vendor: "Corsair",
        protocol: "SMBus/I2C Vengeance / Dominator DRAM (Linux, opt-in)",
        devices: Vec::new(),
    }
}

pub fn descriptor_crucial_dram() -> DriverDescriptor {
    DriverDescriptor {
        id: "crucial-dram-smbus",
        vendor: "Crucial",
        protocol: "SMBus/I2C Ballistix DRAM (Linux, opt-in)",
        devices: Vec::new(),
    }
}

pub fn descriptor_kingston_fury() -> DriverDescriptor {
    DriverDescriptor {
        id: "kingston-fury-smbus",
        vendor: "Kingston",
        protocol: "SMBus/I2C Fury DDR4/DDR5 DRAM (Linux, opt-in)",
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
        // The text check below selects a register, and that is a write. Do it only after
        // the read-only pattern check.
        if !has_ene_register_pattern(bus, addr) {
            continue;
        }
        let has_text = |bus: &mut dyn SmbusBus, start: u16| {
            (start..)
                .zip(*b"Micron")
                .all(|(reg, letter)| crucial_read_reg(bus, addr, reg).ok() == Some(letter))
        };
        if has_text(bus, 0x1025) || has_text(bus, 0x1030) {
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
const FURY_REG_BRIGHTNESS: u8 = 0x20;
const FURY_REG_BASE_RED: u8 = 0x50;
const FURY_BEGIN_TRANSFER: u8 = 0x53;
const FURY_END_TRANSFER: u8 = 0x44;
const FURY_MODE_DIRECT: u8 = 0x10;
const FURY_BRIGHTNESS_MAX: u8 = 100;
/// The controller needs this time after a begin or end command.
const FURY_DELAY: Duration = Duration::from_millis(10);

const FURY_MODELS_DDR4: &[u8] = &[0x21, 0x23];
const FURY_MODELS_DDR5: &[u8] = &[0x10, 0x11, 0x12, 0x15];

/// Memory generation and module maker from SPD data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SpdIdentity {
    ddr5: bool,
    kingston: bool,
}

fn spd_identity(spd: &[u8]) -> Option<SpdIdentity> {
    // Byte 2 holds the memory type: 12 is DDR4 and 18 is DDR5.
    let (ddr5, maker_at) = match spd.get(2)? {
        12 => (false, 320),
        18 => (true, 512),
        _ => return None,
    };
    let maker = [*spd.get(maker_at)?, *spd.get(maker_at + 1)?];
    // JEDEC maker codes of Kingston. DDR5 modules also use the third code.
    // Bit 7 of the second byte is a parity bit.
    let kingston = match (maker[0], maker[1] & 0x7F) {
        (0x01, 0x18) | (0x30, 0x10) => true,
        (0x30, 0x12) => ddr5,
        _ => false,
    };
    Some(SpdIdentity { ddr5, kingston })
}

/// Fury DDR5 modules can hide the text in the RGB controller, but their SPD data shows the
/// RGB model.
fn spd_has_fury_ddr5_model(spd: &[u8]) -> bool {
    let (Some(&variant), Some(&model)) = (spd.get(0x243), spd.get(0x244)) else {
        return false;
    };
    match variant {
        0 => matches!(model, 0x11 | 0x13 | 0x15),
        1 => matches!(model, 0x10 | 0x13 | 0x15),
        2 | 3 => matches!(model, 0x12 | 0x13 | 0x15),
        _ => false,
    }
}

/// Reads the text FURY and the model number from the RGB controller.
fn fury_signature_ok(bus: &mut dyn SmbusBus, addr: u8, models: &[u8]) -> bool {
    let mut high = |reg| bus.read_word_data(addr, reg).ok().map(|w| (w >> 8) as u8);
    (1u8..).zip(*b"FURY").all(|(r, c)| high(r) == Some(c))
        && high(FURY_REG_MODEL).is_some_and(|m| models.contains(&m))
}

/// Finds Kingston Fury modules. Returns the address and true for DDR5.
///
/// The controller answers only after a begin command. The probe sends this command only to
/// the slot of a module that has a Kingston SPD. The SPD data comes from the kernel ee1004
/// or spd5118 driver. Without this driver, the probe sends nothing.
pub fn probe_kingston_fury(bus: &mut dyn SmbusBus) -> Vec<(u8, bool)> {
    if !is_chipset_smbus(bus.info()) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for slot in 0..8u8 {
        let Some(spd) = bus.spd_data(slot) else {
            continue;
        };
        let Some(id) = spd_identity(&spd).filter(|id| id.kingston) else {
            continue;
        };
        let (addr, models) = if id.ddr5 {
            (0x60 + slot, FURY_MODELS_DDR5)
        } else {
            (0x58 + slot, FURY_MODELS_DDR4)
        };
        if bus
            .write_byte_data(addr, FURY_REG_APPLY, FURY_BEGIN_TRANSFER)
            .is_err()
        {
            continue;
        }
        std::thread::sleep(FURY_DELAY);
        let ok = (id.ddr5 && spd_has_fury_ddr5_model(&spd)) || fury_signature_ok(bus, addr, models);
        let ended = bus.write_byte_data(addr, FURY_REG_APPLY, FURY_END_TRANSFER);
        std::thread::sleep(FURY_DELAY);
        if ok && ended.is_ok() {
            found.push((addr, id.ddr5));
        }
    }
    found
}

pub struct KingstonFuryController {
    bus: Box<dyn SmbusBus>,
    addr: u8,
    /// True after the module received the direct mode.
    ready: bool,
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
            ready: false,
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
    fn reacquire(&mut self) -> Result<()> {
        self.ready = false;
        Ok(())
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
        std::thread::sleep(FURY_DELAY);
        let mut regs = Vec::with_capacity(2 + max_leds * 3);
        if !self.ready {
            regs.push((FURY_REG_MODE, FURY_MODE_DIRECT));
            regs.push((FURY_REG_BRIGHTNESS, FURY_BRIGHTNESS_MAX));
        }
        for (i, c) in colors.iter().take(max_leds).enumerate() {
            let base = FURY_REG_BASE_RED + (i as u8 * 3);
            regs.extend([(base, c.r), (base + 1, c.g), (base + 2, c.b)]);
        }
        let sent = regs
            .into_iter()
            .try_for_each(|(reg, val)| self.bus.write_byte_data(self.addr, reg, val));
        // Send the end command also after an error.
        let ended = self
            .bus
            .write_byte_data(self.addr, FURY_REG_APPLY, FURY_END_TRANSFER);
        self.ready = sent.is_ok() && ended.is_ok();
        sent.and(ended)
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
        bus.set_paged_bytes(0x39, 0x1025, b"Micron");
        // Without the register pattern, the probe must not write.
        assert!(probe_crucial_dram(&mut bus).is_empty());
        assert!(bus.recorded_writes().is_empty());
        for (addr, i) in [0x20, 0x39]
            .into_iter()
            .flat_map(|a| (0..16).map(move |i| (a, i)))
        {
            bus.set_byte(addr, 0xA0 + i, i);
        }
        assert_eq!(probe_crucial_dram(&mut bus), vec![0x20, 0x39]);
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

    fn spd(ddr5: bool, maker: [u8; 2]) -> Vec<u8> {
        let mut spd = vec![0u8; if ddr5 { 1024 } else { 512 }];
        spd[2] = if ddr5 { 18 } else { 12 };
        let at = if ddr5 { 512 } else { 320 };
        spd[at..at + 2].copy_from_slice(&maker);
        spd
    }

    fn set_fury(bus: &MockSmbusBus, addr: u8, model: u8) {
        for (reg, c) in (1u8..).zip(*b"FURY") {
            bus.set_word(addr, reg, u16::from(c) << 8);
        }
        bus.set_word(addr, FURY_REG_MODEL, u16::from(model) << 8);
    }

    fn wb(addr: u8, reg: u8, val: u8) -> SmbusOp {
        SmbusOp::WriteByte { addr, reg, val }
    }

    #[test]
    fn kingston_fury_writes_nothing_without_a_kingston_spd() {
        let mut bus = chipset_bus();
        for slot in 0..8 {
            set_fury(&bus, 0x58 + slot, 0x23);
            set_fury(&bus, 0x60 + slot, 0x10);
        }
        assert!(probe_kingston_fury(&mut bus).is_empty());
        bus.set_spd(0, spd(false, [0x04, 0xCD])); // G.Skill
        bus.set_spd(1, spd(false, [0x30, 0x92])); // This code is valid for DDR5 only.
        assert!(probe_kingston_fury(&mut bus).is_empty());
        assert!(bus.recorded_ops().is_empty());
    }

    #[test]
    fn kingston_fury_needs_the_text_and_a_model_of_the_same_generation() {
        let mut bus = chipset_bus();
        bus.set_spd(0, spd(false, [0x01, 0x98]));
        set_fury(&bus, 0x58, 0x10); // DDR5 model at a DDR4 address
        assert!(probe_kingston_fury(&mut bus).is_empty());
        let pair = [wb(0x58, 0x08, 0x53), wb(0x58, 0x08, 0x44)];
        assert_eq!(bus.recorded_writes(), pair);

        set_fury(&bus, 0x58, 0x23);
        assert_eq!(probe_kingston_fury(&mut bus), vec![(0x58, false)]);
        bus.set_word(0x58, 1, 0);
        bus.clear_ops();
        assert!(probe_kingston_fury(&mut bus).is_empty());
        assert_eq!(bus.recorded_writes(), pair);
    }

    #[test]
    fn kingston_fury_ddr5_accepts_the_spd_model() {
        let mut bus = chipset_bus();
        let mut data = spd(true, [0x30, 0x92]);
        data[0x243] = 0x01;
        data[0x244] = 0x10;
        bus.set_spd(2, data);
        bus.set_present(0x62);
        assert_eq!(probe_kingston_fury(&mut bus), vec![(0x62, true)]);
    }

    #[test]
    fn kingston_fury_brackets_each_frame() {
        let bus = chipset_bus();
        bus.set_present(0x60);
        let mut ctrl = KingstonFuryController::new(Box::new(bus.clone()), 0x60, true);
        assert_eq!(ctrl.zones()[0].leds_count, 12);
        ctrl.set_zone_leds(0, &[Rgb::new(5, 6, 7)]).unwrap();
        let color = [
            wb(0x60, 0x50, 5),
            wb(0x60, 0x51, 6),
            wb(0x60, 0x52, 7),
            wb(0x60, 0x08, 0x44),
        ];
        let mut want = vec![
            wb(0x60, 0x08, 0x53),
            wb(0x60, 0x09, 0x10),
            wb(0x60, 0x20, 100),
        ];
        want.extend(color.clone());
        assert_eq!(bus.recorded_writes(), want);
        bus.clear_ops();
        ctrl.set_zone_leds(0, &[Rgb::new(5, 6, 7)]).unwrap();
        let mut want = vec![wb(0x60, 0x08, 0x53)];
        want.extend(color);
        assert_eq!(bus.recorded_writes(), want);
    }

    #[test]
    fn kingston_fury_reacquire_sends_the_direct_mode_again() {
        let bus = chipset_bus();
        bus.set_present(0x60);
        let mut ctrl = KingstonFuryController::new(Box::new(bus.clone()), 0x60, true);
        let mut frame = |reacquire: bool| {
            bus.clear_ops();
            if reacquire {
                ctrl.reacquire().unwrap();
            }
            ctrl.set_zone_leds(0, &[Rgb::new(5, 6, 7)]).unwrap();
            bus.recorded_writes()
        };
        let first = frame(false);
        assert_ne!(frame(false), first);
        assert_eq!(frame(true), first);
    }
}
