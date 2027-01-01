//! ENE SMBus RGB driver for memory modules (G.Skill Trident Z, TeamGroup T-Force, ADATA XPG),
//! ASUS Aura mainboards, and ASUS graphics cards.
//!
//! The controller has 16-bit registers behind an SMBus register window:
//! - Select a register: write_word_data(addr, 0x00, reg.swap_bytes())
//! - Read a byte:       read_byte_data(addr, 0x81)
//! - Write a byte:      write_byte_data(addr, 0x01, val)
//! - Write a block:     write_block_data(addr, 0x03, data), 3 bytes maximum
//!
//! A register selection is a write. Thus the probe first reads registers 0xA0-0xAF, which
//! contain 0x00-0x0F on an ENE controller. It writes only after this pattern is correct.
//! After that, the device name must be in the list of known firmware names.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::gpu_i2c::{is_card, is_gpu_rgb_bus};
use crate::drivers::gpu_ids::{self, GpuCard};
use crate::drivers::DriverDescriptor;
use crate::transport::{SmbusBus, SmbusBusInfo};

const ENE_REG_DEVICE_NAME: u16 = 0x1000;
const ENE_REG_MICRON_CHECK: u16 = 0x1030;
const ENE_REG_CONFIG_TABLE: u16 = 0x1C00;
const ENE_REG_DIRECT: u16 = 0x8020;
const ENE_REG_MODE: u16 = 0x8021;
const ENE_REG_APPLY: u16 = 0x80A0;
const ENE_APPLY_VAL: u8 = 0x01;

/// Addresses of memory modules, then addresses that mainboards also use.
const ENE_PROBE_ADDRS: &[u8] = &[
    0x70, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x77, 0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0x66, 0x67, 0x40,
    0x4E, 0x4F,
];

/// Register layout of an ENE firmware family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EneLayout {
    direct_reg: u16,
    effect_reg: u16,
    /// Position of the LED count in the configuration table.
    count_offset: u16,
    /// Number of LEDs that fit in the color registers.
    max_leds: u8,
}

const ENE_V1: EneLayout = EneLayout {
    direct_reg: 0x8000,
    effect_reg: 0x8010,
    count_offset: 0x02,
    max_leds: 5,
};
const ENE_V2: EneLayout = EneLayout {
    direct_reg: 0x8100,
    effect_reg: 0x8160,
    count_offset: 0x02,
    max_leds: 32,
};
/// Graphics cards store the LED count one byte later.
const ENE_V2_GPU: EneLayout = EneLayout {
    count_offset: 0x03,
    ..ENE_V2
};

/// Register layout for an exact firmware name. Unknown firmware is not supported.
fn layout_for(name: &str) -> Option<EneLayout> {
    Some(match name {
        "LED-0116" | "DIMM_LED-0102" | "DIMM_LED-0103" | "AUMA0-E8K4-0101" => ENE_V1,
        "AUDA0-E6K5-0101" | "AUMA0-E6K5-0104" | "AUMA0-E6K5-0105" | "AUMA0-E6K5-0106" => ENE_V2,
        "AUMA0-E6K5-0107" | "AUMA0-E6K5-0008" | "AUMA0-E6K5-1107" | "AUMA0-E6K5-1110"
        | "AUMA0-E6K5-1111" | "AUMA0-E6K5-1113" | "AUMA0-E6K5-1114" => ENE_V2_GPU,
        _ => return None,
    })
}

pub fn descriptor() -> DriverDescriptor {
    DriverDescriptor {
        id: "ene-smbus",
        vendor: "ENE / Aura SMBus",
        protocol: "SMBus/I2C 16-bit paged (DRAM and mainboards, Linux, opt-in)",
        devices: Vec::new(),
    }
}

/// True for the SMBus of an Intel or AMD chipset, which connects to the memory modules.
///
/// The adapter name must agree with the PCI vendor, because Intel and AMD graphics also
/// have I2C buses. Those buses connect to monitors.
pub fn is_chipset_smbus(info: &SmbusBusInfo) -> bool {
    (info.name.contains("PIIX4") && matches!(info.pci_vendor, 0 | 0x1022))
        || (info.name.contains("I801") && matches!(info.pci_vendor, 0 | 0x8086))
}

/// Reads registers 0xA0-0xAF and compares them with 0x00-0x0F. This function only reads.
pub(crate) fn has_ene_register_pattern(bus: &mut dyn SmbusBus, addr: u8) -> bool {
    (0..16u8).all(|i| bus.read_byte_data(addr, 0xA0 + i).ok() == Some(i))
}

fn ene_read_reg(bus: &mut dyn SmbusBus, addr: u8, reg: u16) -> Result<u8> {
    bus.write_word_data(addr, 0x00, reg.swap_bytes())?;
    bus.read_byte_data(addr, 0x81)
}

fn ene_write_reg(bus: &mut dyn SmbusBus, addr: u8, reg: u16, val: u8) -> Result<()> {
    bus.write_word_data(addr, 0x00, reg.swap_bytes())?;
    bus.write_byte_data(addr, 0x01, val)
}

/// Writes one LED. The controller accepts a maximum of 3 bytes in one block.
fn ene_write_led(bus: &mut dyn SmbusBus, addr: u8, reg: u16, c: Rgb) -> Result<()> {
    let data = [c.r, c.b, c.g]; // The hardware uses the R, B, G order.
    bus.write_word_data(addr, 0x00, reg.swap_bytes())?;
    if bus.write_block_data(addr, 0x03, &data).is_err() {
        for (i, &b) in data.iter().enumerate() {
            ene_write_reg(bus, addr, reg + i as u16, b)?;
        }
    }
    Ok(())
}

/// An ENE controller that a probe identified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EneDevice {
    addr: u8,
    firmware: String,
    layout: EneLayout,
    led_count: u8,
    device_type: DeviceType,
    /// Name of the graphics card, if the controller is on one.
    card: Option<&'static GpuCard>,
}

/// Identifies the ENE controller at one address.
fn identify_ene(bus: &mut dyn SmbusBus, addr: u8) -> Option<EneDevice> {
    if !has_ene_register_pattern(bus, addr) {
        return None;
    }
    let mut micron = [0u8; 6];
    for (i, slot) in micron.iter_mut().enumerate() {
        *slot = ene_read_reg(bus, addr, ENE_REG_MICRON_CHECK + i as u16).ok()?;
    }
    // Crucial modules use the same register window with other registers.
    if &micron == b"Micron" {
        return None;
    }
    let mut name = [0u8; 15];
    for (i, slot) in name.iter_mut().enumerate() {
        *slot = ene_read_reg(bus, addr, ENE_REG_DEVICE_NAME + i as u16).ok()?;
    }
    let text = name.split(|&b| b == 0).next().unwrap_or_default();
    let firmware = std::str::from_utf8(text).ok()?.to_string();
    let layout = layout_for(&firmware)?;
    let led_count = ene_read_reg(bus, addr, ENE_REG_CONFIG_TABLE + layout.count_offset)
        .ok()?
        .min(layout.max_leds);
    if led_count == 0 {
        return None;
    }
    let is_dram = firmware.starts_with("AUDA") || firmware.starts_with("DIMM");
    Some(EneDevice {
        addr,
        firmware,
        layout,
        led_count,
        device_type: if is_dram {
            DeviceType::Memory
        } else {
            DeviceType::Motherboard
        },
        card: None,
    })
}

/// Finds ENE controllers on a chipset SMBus.
pub fn probe_ene(bus: &mut dyn SmbusBus) -> Vec<EneDevice> {
    if !is_chipset_smbus(bus.info()) {
        return Vec::new();
    }
    ENE_PROBE_ADDRS
        .iter()
        .filter_map(|&addr| identify_ene(bus, addr))
        .collect()
}

/// Finds the ENE controller of an ASUS graphics card.
pub fn probe_ene_gpu(bus: &mut dyn SmbusBus) -> Option<EneDevice> {
    if !is_gpu_rgb_bus(bus.info()) {
        return None;
    }
    let card = gpu_ids::ASUS_ENE.iter().find(|c| is_card(bus.info(), c))?;
    let mut dev = identify_ene(bus, card.addr)?;
    dev.device_type = DeviceType::Gpu;
    dev.card = Some(card);
    Some(dev)
}

pub struct EneSmbusController {
    bus: Box<dyn SmbusBus>,
    addr: u8,
    layout: EneLayout,
    /// True while the controller shows the direct colors.
    direct: bool,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl EneSmbusController {
    pub fn new(bus: Box<dyn SmbusBus>, dev: EneDevice) -> Self {
        let bus_id = bus.info().bus_id;
        let addr = dev.addr;
        let (kind, zone) = match dev.device_type {
            DeviceType::Memory => ("DRAM", "DRAM Stick"),
            DeviceType::Gpu => ("GPU", "GPU"),
            _ => ("Mainboard", "SMBus Header"),
        };
        let leds = usize::from(dev.led_count);
        Self {
            bus,
            addr,
            layout: dev.layout,
            direct: false,
            info: DeviceInfo {
                driver: match dev.card {
                    Some(_) => "asus-gpu-i2c",
                    None => "ene-smbus",
                }
                .to_string(),
                vendor: match dev.card {
                    Some(_) => "ASUS",
                    None => "ENE / Aura SMBus",
                }
                .to_string(),
                name: match dev.card {
                    Some(card) => card.name.to_string(),
                    None => format!("ENE SMBus {} (0x{addr:02X})", dev.firmware),
                },
                description: format!("ENE SMBus {kind} on /dev/i2c-{bus_id} addr 0x{addr:02X}"),
                device_type: dev.device_type,
                vendor_id: dev.card.map_or(0, |c| c.subvendor),
                product_id: dev.card.map_or(addr as u16, |c| c.subdevice),
                firmware: dev.firmware,
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x{addr:02x}"),
            },
            zones: vec![Zone {
                name: zone.to_string(),
                zone_type: ZoneType::Linear,
                leds_count: leds,
                leds_min: leds,
                leds_max: leds,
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

    fn write_reg(&mut self, reg: u16, val: u8) -> Result<()> {
        ene_write_reg(self.bus.as_mut(), self.addr, reg, val)
    }

    fn write_leds(&mut self, base: u16, colors: &[Rgb]) -> Result<()> {
        for (i, c) in colors.iter().take(self.zones[0].leds_count).enumerate() {
            ene_write_led(self.bus.as_mut(), self.addr, base + 3 * i as u16, *c)?;
        }
        Ok(())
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
        self.direct = false;
        self.write_reg(ENE_REG_DIRECT, 0x00)?;
        self.write_reg(ENE_REG_MODE, mode_val)?;
        if let Some(c) = color {
            let scaled = match brightness_pct {
                Some(pct) => c.scale_luminosity(pct, crate::color::LuminosityCurve::Perceptual),
                None => c,
            };
            let count = self.zones[0].leds_count;
            self.write_leds(self.layout.effect_reg, &vec![scaled; count])?;
        }
        self.write_reg(ENE_REG_APPLY, ENE_APPLY_VAL)
    }

    fn reacquire(&mut self) -> Result<()> {
        self.direct = false;
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        if colors.is_empty() {
            return Ok(());
        }
        if !self.direct {
            self.write_reg(ENE_REG_DIRECT, 0x01)?;
            self.write_reg(ENE_REG_APPLY, ENE_APPLY_VAL)?;
            self.direct = true;
        }
        self.write_leds(self.layout.direct_reg, colors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockSmbusBus, SmbusOp};

    fn info(name: &str, vendor: u16, device: u16) -> SmbusBusInfo {
        SmbusBusInfo {
            bus_id: 0,
            name: name.into(),
            pci_vendor: vendor,
            pci_device: device,
            pci_subvendor: 0,
            pci_subdevice: 0,
        }
    }

    fn chipset() -> SmbusBusInfo {
        info("SMBus PIIX4 adapter port 0 at 0b00", 0x1022, 0x790B)
    }

    fn add_ene(bus: &MockSmbusBus, addr: u8, name: &[u8], count_offset: u16, leds: u8) {
        for i in 0..16 {
            bus.set_byte(addr, 0xA0 + i, i);
        }
        bus.set_paged_bytes(addr, ENE_REG_MICRON_CHECK, &[0; 6]);
        let mut raw = [0u8; 16];
        raw[..name.len()].copy_from_slice(name);
        bus.set_paged_bytes(addr, ENE_REG_DEVICE_NAME, &raw);
        bus.set_paged_bytes(addr, ENE_REG_CONFIG_TABLE, &[0; 64]);
        bus.set_paged_bytes(addr, ENE_REG_CONFIG_TABLE + count_offset, &[leds]);
    }

    fn select(addr: u8, reg: u16) -> SmbusOp {
        SmbusOp::WriteWord {
            addr,
            reg: 0x00,
            val: reg.swap_bytes(),
        }
    }

    #[test]
    fn only_the_chipset_smbus_is_a_chipset_smbus() {
        assert!(is_chipset_smbus(&chipset()));
        assert!(is_chipset_smbus(&info(
            "SMBus I801 adapter at efa0",
            0x8086,
            0x7AA3
        )));
        for other in [
            info("NVIDIA i2c adapter 1 at 1:00.0", 0x10DE, 0x2204),
            info("i915 gmbus dpb", 0x8086, 0x4680),
            info("AMDGPU DM i2c hw bus 0", 0x1002, 0x164E),
            info("SMBus PIIX4", 0x10DE, 0x2204),
        ] {
            assert!(!is_chipset_smbus(&other), "{}", other.name);
        }
    }

    #[test]
    fn probe_writes_nothing_without_the_register_pattern() {
        let mut bus = MockSmbusBus::new(chipset());
        for addr in 0x08..0x78u8 {
            // A sensor that answers each read but has no pattern.
            bus.set_byte(addr, 0xA0, 0x00);
            bus.set_byte(addr, 0xA1, 0x7F);
        }
        assert!(probe_ene(&mut bus).is_empty());
        assert!(bus.recorded_writes().is_empty());
    }

    #[test]
    fn probe_rejects_unknown_firmware_micron_and_zero_leds() {
        let mut bus = MockSmbusBus::new(chipset());
        add_ene(&bus, 0x70, b"AUDA0-E6K5-9999", 0x02, 5);
        add_ene(&bus, 0x71, b"AUDA0-E6K5-0101", 0x02, 5);
        bus.set_paged_bytes(0x71, ENE_REG_MICRON_CHECK, b"Micron");
        add_ene(&bus, 0x72, b"DIMM_LED-0102", 0x02, 0);
        assert!(probe_ene(&mut bus).is_empty());
    }

    #[test]
    fn v1_module_uses_the_v1_registers_and_its_led_count() {
        let mut bus = MockSmbusBus::new(chipset());
        add_ene(&bus, 0x70, b"DIMM_LED-0102", 0x02, 2);
        let dev = probe_ene(&mut bus).remove(0);
        bus.clear_ops();
        let mut ctrl = EneSmbusController::new(Box::new(bus.clone()), dev);
        assert_eq!(ctrl.info().device_type, DeviceType::Memory);
        assert_eq!(ctrl.zones()[0].leds_count, 2);
        ctrl.set_all_leds(&[Rgb::new(0x11, 0x22, 0x33), Rgb::new(0x44, 0x55, 0x66)])
            .unwrap();
        let one = |val| SmbusOp::WriteByte {
            addr: 0x70,
            reg: 0x01,
            val,
        };
        let led = |data: [u8; 3]| SmbusOp::WriteBlock {
            addr: 0x70,
            reg: 0x03,
            data: data.to_vec(),
        };
        let colors = [
            select(0x70, 0x8000),
            led([0x11, 0x33, 0x22]),
            select(0x70, 0x8003),
            led([0x44, 0x66, 0x55]),
        ];
        let mut want = vec![select(0x70, 0x8020), one(1), select(0x70, 0x80A0), one(1)];
        want.extend(colors.clone());
        assert_eq!(bus.recorded_writes(), want);
        // The next frame sends only the colors.
        bus.clear_ops();
        ctrl.set_all_leds(&[Rgb::new(0x11, 0x22, 0x33), Rgb::new(0x44, 0x55, 0x66)])
            .unwrap();
        assert_eq!(bus.recorded_writes(), colors);
    }

    #[test]
    fn v2_mainboard_uses_register_0x8100() {
        let mut bus = MockSmbusBus::new(chipset());
        add_ene(&bus, 0x4E, b"AUMA0-E6K5-0106", 0x02, 8);
        let dev = probe_ene(&mut bus).remove(0);
        let mut ctrl = EneSmbusController::new(Box::new(bus.clone()), dev);
        assert_eq!(ctrl.info().device_type, DeviceType::Motherboard);
        assert_eq!(ctrl.zones()[0].leds_count, 8);
        bus.clear_ops();
        ctrl.set_all_leds(&[Rgb::new(1, 2, 3)]).unwrap();
        let writes = bus.recorded_writes();
        assert!(writes.contains(&select(0x4E, 0x8100)));
        assert!(writes.contains(&select(0x4E, 0x8115)));
        assert!(!writes.contains(&select(0x4E, 0x8000)));
        bus.clear_ops();
        ctrl.set_mode(1, Some(Rgb::new(1, 2, 3)), None).unwrap();
        assert!(bus.recorded_writes().contains(&select(0x4E, 0x8160)));
    }

    #[test]
    fn gpu_reads_the_count_at_offset_3_and_needs_an_exact_card() {
        let card = &gpu_ids::ASUS_ENE[gpu_ids::ASUS_ENE.len() - 1];
        let mut id = info("NVIDIA i2c adapter 1 at 1:00.0", card.vendor, card.device);
        id.pci_subvendor = card.subvendor;
        id.pci_subdevice = 0xFFFE;
        let mut bus = MockSmbusBus::new(id.clone());
        add_ene(&bus, 0x67, b"AUMA0-E6K5-0107", 0x03, 22);
        assert_eq!(probe_ene_gpu(&mut bus), None);
        assert!(bus.recorded_ops().is_empty());
        id.pci_subdevice = card.subdevice;
        let mut bus = MockSmbusBus::new(id);
        add_ene(&bus, 0x67, b"AUMA0-E6K5-0107", 0x03, 22);
        let dev = probe_ene_gpu(&mut bus).unwrap();
        let ctrl = EneSmbusController::new(Box::new(bus.clone()), dev);
        assert_eq!(ctrl.info().driver, "asus-gpu-i2c");
        assert_eq!(ctrl.info().name, card.name);
        assert_eq!(ctrl.total_leds(), 22);
    }

    #[test]
    fn reacquire_sends_the_direct_mode_again() {
        let mut bus = MockSmbusBus::new(chipset());
        add_ene(&bus, 0x70, b"DIMM_LED-0102", 0x02, 2);
        let dev = probe_ene(&mut bus).remove(0);
        let mut ctrl = EneSmbusController::new(Box::new(bus.clone()), dev);
        let mut frame = |reacquire: bool| {
            bus.clear_ops();
            if reacquire {
                ctrl.reacquire().unwrap();
            }
            ctrl.set_all_leds(&[Rgb::new(1, 2, 3); 2]).unwrap();
            bus.recorded_writes()
        };
        let first = frame(false);
        assert_ne!(frame(false), first);
        assert_eq!(frame(true), first);
    }
}
