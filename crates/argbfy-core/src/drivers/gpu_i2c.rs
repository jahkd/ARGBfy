//! GPU I2C RGB drivers (opt-in via smbus_enabled):
//! - ASUS Aura GPU I2C (subvendor 0x1043, magic 0x1589)
//! - Gigabyte RGB Fusion 2 GPU I2C (subvendor 0x1458)
//! - MSI GPU I2C (subvendor 0x1462)

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{SmbusBus, SmbusBusInfo};

const PCI_VENDOR_NVIDIA: u16 = 0x10DE;
const PCI_VENDOR_AMD: u16 = 0x1002;
const SUBVENDOR_ASUS: u16 = 0x1043;
const SUBVENDOR_GIGABYTE: u16 = 0x1458;
const SUBVENDOR_MSI: u16 = 0x1462;

pub fn descriptor_asus_gpu() -> DriverDescriptor {
    DriverDescriptor {
        id: "asus-gpu-i2c",
        vendor: "ASUS",
        protocol: "GPU I2C Aura (subvendor 0x1043, opt-in)",
        devices: Vec::new(),
    }
}

pub fn descriptor_gigabyte_gpu() -> DriverDescriptor {
    DriverDescriptor {
        id: "gigabyte-gpu-i2c",
        vendor: "Gigabyte",
        protocol: "GPU I2C RGB Fusion 2.0 (subvendor 0x1458, opt-in)",
        devices: Vec::new(),
    }
}

pub fn descriptor_msi_gpu() -> DriverDescriptor {
    DriverDescriptor {
        id: "msi-gpu-i2c",
        vendor: "MSI",
        protocol: "GPU I2C Mystic Light (subvendor 0x1462, opt-in)",
        devices: Vec::new(),
    }
}

fn is_gpu_bus(info: &SmbusBusInfo) -> bool {
    matches!(info.pci_vendor, PCI_VENDOR_NVIDIA | PCI_VENDOR_AMD)
}

// ============================================================================
// ASUS Aura GPU I2C
// ============================================================================

const AURA_GPU_REG_RED: u8 = 0x04;
const AURA_GPU_REG_GREEN: u8 = 0x05;
const AURA_GPU_REG_BLUE: u8 = 0x06;
const AURA_GPU_REG_MODE: u8 = 0x07;
const AURA_GPU_REG_APPLY: u8 = 0x0E;
const AURA_GPU_MODE_STATIC: u8 = 0x01;
const AURA_GPU_APPLY_VAL: u8 = 0x01;

pub fn probe_asus_gpu(bus: &mut dyn SmbusBus) -> Option<u8> {
    if !is_gpu_bus(bus.info()) || bus.info().pci_subvendor != SUBVENDOR_ASUS {
        return None;
    }
    for addr in [0x29u8, 0x2A, 0x60] {
        let hi = bus.read_byte_data(addr, 0x20).ok();
        let lo = bus.read_byte_data(addr, 0x21).ok();
        if hi == Some(0x15) && lo == Some(0x89) {
            return Some(addr);
        }
    }
    None
}

pub struct AsusGpuI2cController {
    bus: Box<dyn SmbusBus>,
    addr: u8,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl AsusGpuI2cController {
    pub fn new(bus: Box<dyn SmbusBus>, addr: u8) -> Self {
        let bus_id = bus.info().bus_id;
        let subdev = bus.info().pci_subdevice;
        Self {
            bus,
            addr,
            info: DeviceInfo {
                driver: "asus-gpu-i2c".to_string(),
                vendor: "ASUS".to_string(),
                name: format!("ASUS Aura GPU (i2c-{bus_id}:0x{addr:02X})"),
                description: format!("ASUS Aura GPU I2C on /dev/i2c-{bus_id} addr 0x{addr:02X}"),
                device_type: DeviceType::Gpu,
                vendor_id: SUBVENDOR_ASUS,
                product_id: subdev,
                firmware: String::new(),
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x{addr:02x}"),
            },
            zones: vec![Zone {
                name: "GPU".to_string(),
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

impl RgbController for AsusGpuI2cController {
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
        self.bus.write_byte_data(self.addr, AURA_GPU_REG_RED, c.r)?;
        self.bus
            .write_byte_data(self.addr, AURA_GPU_REG_GREEN, c.g)?;
        self.bus
            .write_byte_data(self.addr, AURA_GPU_REG_BLUE, c.b)?;
        self.bus
            .write_byte_data(self.addr, AURA_GPU_REG_MODE, AURA_GPU_MODE_STATIC)?;
        self.bus
            .write_byte_data(self.addr, AURA_GPU_REG_APPLY, AURA_GPU_APPLY_VAL)
    }
}

// ============================================================================
// Gigabyte RGB Fusion 2 GPU I2C
// ============================================================================

const GIGABYTE_GPU_REG_COLOR: u8 = 0x40;
const GIGABYTE_GPU_REG_MODE: u8 = 0x88;
const GIGABYTE_GPU_MODE_STATIC: u8 = 0x01;

pub fn probe_gigabyte_gpu(bus: &mut dyn SmbusBus) -> Option<u8> {
    if !is_gpu_bus(bus.info()) || bus.info().pci_subvendor != SUBVENDOR_GIGABYTE {
        return None;
    }
    [0x62u8, 0x63, 0x71]
        .into_iter()
        .find(|&addr| bus.read_byte_data(addr, 0x00).is_ok())
}

pub struct GigabyteGpuI2cController {
    bus: Box<dyn SmbusBus>,
    addr: u8,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl GigabyteGpuI2cController {
    pub fn new(bus: Box<dyn SmbusBus>, addr: u8) -> Self {
        let bus_id = bus.info().bus_id;
        let subdev = bus.info().pci_subdevice;
        Self {
            bus,
            addr,
            info: DeviceInfo {
                driver: "gigabyte-gpu-i2c".to_string(),
                vendor: "Gigabyte".to_string(),
                name: format!("Gigabyte RGB Fusion 2 GPU (i2c-{bus_id}:0x{addr:02X})"),
                description: format!("Gigabyte GPU I2C on /dev/i2c-{bus_id} addr 0x{addr:02X}"),
                device_type: DeviceType::Gpu,
                vendor_id: SUBVENDOR_GIGABYTE,
                product_id: subdev,
                firmware: String::new(),
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x{addr:02x}"),
            },
            zones: vec![Zone {
                name: "GPU".to_string(),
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

impl RgbController for GigabyteGpuI2cController {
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
        let color_pkt = [c.r, c.g, c.b, 0x00, 0x00, 0x00, 0x00];
        let mode_pkt = [GIGABYTE_GPU_MODE_STATIC, 0x02, 0x63, 0x00, 0x01, 0x00, 0x00];
        self.bus
            .write_i2c_block_data(self.addr, GIGABYTE_GPU_REG_COLOR, &color_pkt)?;
        self.bus
            .write_i2c_block_data(self.addr, GIGABYTE_GPU_REG_MODE, &mode_pkt)
    }
}

// ============================================================================
// MSI GPU I2C
// ============================================================================

const MSI_GPU_REG_MODE: u8 = 0x22;
const MSI_GPU_REG_R1: u8 = 0x30;
const MSI_GPU_REG_G1: u8 = 0x31;
const MSI_GPU_REG_B1: u8 = 0x32;
const MSI_GPU_REG_BRIGHTNESS: u8 = 0x36;
const MSI_GPU_REG_SAVE: u8 = 0x3F;
const MSI_GPU_MODE_OFF: u8 = 0x01;
const MSI_GPU_MODE_STATIC: u8 = 0x13;

pub fn probe_msi_gpu(bus: &mut dyn SmbusBus) -> Option<u8> {
    if !is_gpu_bus(bus.info()) || bus.info().pci_subvendor != SUBVENDOR_MSI {
        return None;
    }
    if bus.read_byte_data(0x68, MSI_GPU_REG_MODE).is_ok() {
        Some(0x68)
    } else {
        None
    }
}

pub struct MsiGpuI2cController {
    bus: Box<dyn SmbusBus>,
    addr: u8,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl MsiGpuI2cController {
    pub fn new(bus: Box<dyn SmbusBus>, addr: u8) -> Self {
        let bus_id = bus.info().bus_id;
        let subdev = bus.info().pci_subdevice;
        Self {
            bus,
            addr,
            info: DeviceInfo {
                driver: "msi-gpu-i2c".to_string(),
                vendor: "MSI".to_string(),
                name: format!("MSI Mystic Light GPU (i2c-{bus_id}:0x{addr:02X})"),
                description: format!("MSI GPU I2C on /dev/i2c-{bus_id} addr 0x{addr:02X}"),
                device_type: DeviceType::Gpu,
                vendor_id: SUBVENDOR_MSI,
                product_id: subdev,
                firmware: String::new(),
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x{addr:02x}"),
            },
            zones: vec![Zone {
                name: "GPU".to_string(),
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

impl RgbController for MsiGpuI2cController {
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
        if self.modes[mode_idx].name == "Off" || brightness_pct == Some(0) {
            self.bus
                .write_byte_data(self.addr, MSI_GPU_REG_MODE, MSI_GPU_MODE_OFF)?;
            return self.bus.write_byte_data(self.addr, MSI_GPU_REG_SAVE, 0x01);
        }
        let base = color.unwrap_or(Rgb::WHITE);
        let c = match brightness_pct {
            Some(pct) => base.scale_luminosity(pct, crate::color::LuminosityCurve::Perceptual),
            None => base,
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
        if c == Rgb::BLACK {
            self.bus
                .write_byte_data(self.addr, MSI_GPU_REG_MODE, MSI_GPU_MODE_OFF)?;
            return self.bus.write_byte_data(self.addr, MSI_GPU_REG_SAVE, 0x01);
        }
        self.bus.write_byte_data(self.addr, MSI_GPU_REG_R1, c.r)?;
        self.bus.write_byte_data(self.addr, MSI_GPU_REG_G1, c.g)?;
        self.bus.write_byte_data(self.addr, MSI_GPU_REG_B1, c.b)?;
        self.bus
            .write_byte_data(self.addr, MSI_GPU_REG_BRIGHTNESS, 5)?;
        self.bus
            .write_byte_data(self.addr, MSI_GPU_REG_MODE, MSI_GPU_MODE_STATIC)?;
        self.bus.write_byte_data(self.addr, MSI_GPU_REG_SAVE, 0x01)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockSmbusBus, SmbusOp};

    #[test]
    fn asus_gigabyte_and_msi_gpu_i2c_probe_and_write_registers() {
        let mut asus_bus = MockSmbusBus::new(SmbusBusInfo {
            bus_id: 2,
            name: "NVIDIA i2c".into(),
            pci_vendor: PCI_VENDOR_NVIDIA,
            pci_device: 0x2684,
            pci_subvendor: SUBVENDOR_ASUS,
            pci_subdevice: 0x8899,
        });
        asus_bus.set_byte(0x29, 0x20, 0x15);
        asus_bus.set_byte(0x29, 0x21, 0x89);
        assert_eq!(probe_asus_gpu(&mut asus_bus), Some(0x29));
        let mut asus_ctrl = AsusGpuI2cController::new(Box::new(asus_bus.clone()), 0x29);
        asus_ctrl.set_zone_leds(0, &[Rgb::new(11, 22, 33)]).unwrap();
        assert!(asus_bus.recorded_ops().contains(&SmbusOp::WriteByte {
            addr: 0x29,
            reg: AURA_GPU_REG_APPLY,
            val: AURA_GPU_APPLY_VAL,
        }));

        let mut gb_bus = MockSmbusBus::new(SmbusBusInfo {
            bus_id: 3,
            name: "NVIDIA i2c".into(),
            pci_vendor: PCI_VENDOR_NVIDIA,
            pci_device: 0x2684,
            pci_subvendor: SUBVENDOR_GIGABYTE,
            pci_subdevice: 0x4001,
        });
        gb_bus.set_byte(0x62, 0x00, 0x01);
        assert_eq!(probe_gigabyte_gpu(&mut gb_bus), Some(0x62));
        let mut gb_ctrl = GigabyteGpuI2cController::new(Box::new(gb_bus.clone()), 0x62);
        gb_ctrl.set_zone_leds(0, &[Rgb::new(44, 55, 66)]).unwrap();
        assert!(gb_bus.recorded_ops().iter().any(|op| matches!(
            op,
            SmbusOp::WriteI2cBlock {
                addr: 0x62,
                reg: GIGABYTE_GPU_REG_COLOR,
                ..
            }
        )));

        let mut msi_bus = MockSmbusBus::new(SmbusBusInfo {
            bus_id: 4,
            name: "NVIDIA i2c".into(),
            pci_vendor: PCI_VENDOR_NVIDIA,
            pci_device: 0x2684,
            pci_subvendor: SUBVENDOR_MSI,
            pci_subdevice: 0x5101,
        });
        msi_bus.set_byte(0x68, MSI_GPU_REG_MODE, MSI_GPU_MODE_STATIC);
        assert_eq!(probe_msi_gpu(&mut msi_bus), Some(0x68));
        let mut msi_ctrl = MsiGpuI2cController::new(Box::new(msi_bus.clone()), 0x68);
        msi_ctrl.set_zone_leds(0, &[Rgb::new(77, 88, 99)]).unwrap();
        assert!(msi_bus.recorded_ops().contains(&SmbusOp::WriteByte {
            addr: 0x68,
            reg: MSI_GPU_REG_SAVE,
            val: 0x01,
        }));
    }
}

// ============================================================================
// EVGA Ampere/Turing GPU I2C (subvendor 0x3842)
// ============================================================================

const SUBVENDOR_EVGA: u16 = 0x3842;
const SUBVENDOR_SAPPHIRE: u16 = 0x1DA2;
const SUBVENDOR_PALIT: u16 = 0x1569;
const SUBVENDOR_GAINWARD: u16 = 0x10B0;
const SUBVENDOR_ZOTAC: u16 = 0x19DA;

pub fn descriptor_evga_gpu() -> DriverDescriptor {
    DriverDescriptor {
        id: "evga-gpu-i2c",
        vendor: "EVGA",
        protocol: "GPU I2C EVGA v3 (subvendor 0x3842, opt-in)",
        devices: Vec::new(),
    }
}

pub fn descriptor_sapphire_gpu() -> DriverDescriptor {
    DriverDescriptor {
        id: "sapphire-gpu-i2c",
        vendor: "Sapphire",
        protocol: "GPU I2C Nitro Glow V3 (subvendor 0x1DA2, opt-in)",
        devices: Vec::new(),
    }
}

pub fn descriptor_palit_gpu() -> DriverDescriptor {
    DriverDescriptor {
        id: "palit-gpu-i2c",
        vendor: "Palit / Gainward",
        protocol: "GPU I2C Palit/Gainward (0x1569/0x10B0, opt-in)",
        devices: Vec::new(),
    }
}

pub fn descriptor_zotac_gpu() -> DriverDescriptor {
    DriverDescriptor {
        id: "zotac-gpu-i2c",
        vendor: "Zotac",
        protocol: "GPU I2C Zotac Spectra (subvendor 0x19DA, opt-in)",
        devices: Vec::new(),
    }
}

pub fn probe_evga_gpu(bus: &mut dyn SmbusBus) -> Option<u8> {
    if !is_gpu_bus(bus.info()) || bus.info().pci_subvendor != SUBVENDOR_EVGA {
        return None;
    }
    for addr in [0x2Du8, 0x49] {
        if let Ok(fw) = bus.read_byte_data(addr, 0xB1) {
            if fw != 0 && fw != 0xFF {
                return Some(addr);
            }
        }
    }
    None
}

pub struct EvgaGpuI2cController {
    bus: Box<dyn SmbusBus>,
    addr: u8,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl EvgaGpuI2cController {
    pub fn new(bus: Box<dyn SmbusBus>, addr: u8) -> Self {
        let bus_id = bus.info().bus_id;
        let subdev = bus.info().pci_subdevice;
        Self {
            bus,
            addr,
            info: DeviceInfo {
                driver: "evga-gpu-i2c".into(),
                vendor: "EVGA".into(),
                name: format!("EVGA GPU (i2c-{bus_id}:0x{addr:02X})"),
                description: format!("EVGA GPU I2C on /dev/i2c-{bus_id} addr 0x{addr:02X}"),
                device_type: DeviceType::Gpu,
                vendor_id: SUBVENDOR_EVGA,
                product_id: subdev,
                firmware: String::new(),
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x{addr:02x}"),
            },
            zones: vec![Zone {
                name: "GPU".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            }],
            modes: vec![Mode::direct(0x01)],
            active_mode: 0,
        }
    }

    fn write_rgb(&mut self, c: Rgb) -> Result<()> {
        self.bus.write_byte_data(self.addr, 0xC0, 0x01)?; // Static mode
        self.bus
            .write_i2c_block_data(self.addr, 0xC1, &[0xFF, c.r, c.g, c.b])?;
        Ok(())
    }
}

impl RgbController for EvgaGpuI2cController {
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
    fn resize_zone(&mut self, _z: usize, size: usize) -> Result<()> {
        Err(ControllerError::InvalidZoneSize {
            zone: "GPU".into(),
            size,
            min: 1,
            max: 1,
        })
    }
    fn set_mode(&mut self, mode_idx: usize, color: Option<Rgb>, _b: Option<u8>) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        if let Some(c) = color {
            return self.write_rgb(c);
        }
        Ok(())
    }
    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        self.write_rgb(colors.first().copied().unwrap_or(Rgb::BLACK))
    }
}

// ============================================================================
// Sapphire Nitro Glow V3 GPU I2C (subvendor 0x1DA2, addr 0x55)
// ============================================================================

pub fn probe_sapphire_gpu(bus: &mut dyn SmbusBus) -> Option<u8> {
    if !is_gpu_bus(bus.info()) || bus.info().pci_subvendor != SUBVENDOR_SAPPHIRE {
        return None;
    }
    if bus.read_byte_data(0x55, 0x10).is_ok() {
        return Some(0x55);
    }
    None
}

pub struct SapphireGpuI2cController {
    bus: Box<dyn SmbusBus>,
    addr: u8,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl SapphireGpuI2cController {
    pub fn new(bus: Box<dyn SmbusBus>, addr: u8) -> Self {
        let bus_id = bus.info().bus_id;
        let subdev = bus.info().pci_subdevice;
        Self {
            bus,
            addr,
            info: DeviceInfo {
                driver: "sapphire-gpu-i2c".into(),
                vendor: "Sapphire".into(),
                name: format!("Sapphire Nitro Glow V3 (i2c-{bus_id}:0x{addr:02X})"),
                description: format!(
                    "Sapphire Nitro Glow V3 on /dev/i2c-{bus_id} addr 0x{addr:02X}"
                ),
                device_type: DeviceType::Gpu,
                vendor_id: SUBVENDOR_SAPPHIRE,
                product_id: subdev,
                firmware: String::new(),
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x{addr:02x}"),
            },
            zones: vec![Zone {
                name: "GPU".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            }],
            modes: vec![Mode::direct(0x06)],
            active_mode: 0,
        }
    }

    fn write_rgb(&mut self, c: Rgb) -> Result<()> {
        self.bus.write_byte_data(self.addr, 0x10, 0x06)?; // Custom static mode
        self.bus.write_byte_data(self.addr, 0x1A, c.r)?;
        self.bus.write_byte_data(self.addr, 0x1B, c.g)?;
        self.bus.write_byte_data(self.addr, 0x1C, c.b)?;
        self.bus.write_byte_data(self.addr, 0x3E, 0xFF)?; // Brightness
        Ok(())
    }
}

impl RgbController for SapphireGpuI2cController {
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
    fn resize_zone(&mut self, _z: usize, size: usize) -> Result<()> {
        Err(ControllerError::InvalidZoneSize {
            zone: "GPU".into(),
            size,
            min: 1,
            max: 1,
        })
    }
    fn set_mode(&mut self, mode_idx: usize, color: Option<Rgb>, _b: Option<u8>) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        if let Some(c) = color {
            return self.write_rgb(c);
        }
        Ok(())
    }
    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        self.write_rgb(colors.first().copied().unwrap_or(Rgb::BLACK))
    }
}

// ============================================================================
// Palit / Gainward GPU I2C (subvendor 0x1569 / 0x10B0, addr 0x08, reg 0x03)
// ============================================================================

pub fn probe_palit_gpu(bus: &mut dyn SmbusBus) -> Option<u8> {
    if !is_gpu_bus(bus.info())
        || !matches!(
            bus.info().pci_subvendor,
            SUBVENDOR_PALIT | SUBVENDOR_GAINWARD
        )
    {
        return None;
    }
    if bus.read_byte_data(0x08, 0x03).is_ok() {
        return Some(0x08);
    }
    None
}

pub struct PalitGpuI2cController {
    bus: Box<dyn SmbusBus>,
    addr: u8,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl PalitGpuI2cController {
    pub fn new(bus: Box<dyn SmbusBus>, addr: u8) -> Self {
        let bus_id = bus.info().bus_id;
        let subven = bus.info().pci_subvendor;
        let subdev = bus.info().pci_subdevice;
        let vendor = if subven == SUBVENDOR_GAINWARD {
            "Gainward"
        } else {
            "Palit"
        };
        Self {
            bus,
            addr,
            info: DeviceInfo {
                driver: "palit-gpu-i2c".into(),
                vendor: vendor.into(),
                name: format!("{vendor} GPU (i2c-{bus_id}:0x{addr:02X})"),
                description: format!("{vendor} GPU I2C on /dev/i2c-{bus_id} addr 0x{addr:02X}"),
                device_type: DeviceType::Gpu,
                vendor_id: subven,
                product_id: subdev,
                firmware: String::new(),
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x{addr:02x}"),
            },
            zones: vec![Zone {
                name: "GPU".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            }],
            modes: vec![Mode::direct(0)],
            active_mode: 0,
        }
    }

    fn write_rgb(&mut self, c: Rgb) -> Result<()> {
        self.bus
            .write_i2c_block_data(self.addr, 0x03, &[c.r, c.g, c.b])?;
        Ok(())
    }
}

impl RgbController for PalitGpuI2cController {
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
    fn resize_zone(&mut self, _z: usize, size: usize) -> Result<()> {
        Err(ControllerError::InvalidZoneSize {
            zone: "GPU".into(),
            size,
            min: 1,
            max: 1,
        })
    }
    fn set_mode(&mut self, mode_idx: usize, color: Option<Rgb>, _b: Option<u8>) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        if let Some(c) = color {
            return self.write_rgb(c);
        }
        Ok(())
    }
    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        self.write_rgb(colors.first().copied().unwrap_or(Rgb::BLACK))
    }
}

// ============================================================================
// Zotac Turing/V2 Spectra GPU I2C (subvendor 0x19DA, addr 0x49, reg 0xA0)
// ============================================================================

pub fn probe_zotac_gpu(bus: &mut dyn SmbusBus) -> Option<u8> {
    if !is_gpu_bus(bus.info()) || bus.info().pci_subvendor != SUBVENDOR_ZOTAC {
        return None;
    }
    if bus.read_byte_data(0x49, 0xA0).is_ok() {
        return Some(0x49);
    }
    None
}

pub struct ZotacGpuI2cController {
    bus: Box<dyn SmbusBus>,
    addr: u8,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl ZotacGpuI2cController {
    pub fn new(bus: Box<dyn SmbusBus>, addr: u8) -> Self {
        let bus_id = bus.info().bus_id;
        let subdev = bus.info().pci_subdevice;
        Self {
            bus,
            addr,
            info: DeviceInfo {
                driver: "zotac-gpu-i2c".into(),
                vendor: "Zotac".into(),
                name: format!("Zotac Spectra GPU (i2c-{bus_id}:0x{addr:02X})"),
                description: format!("Zotac GPU I2C on /dev/i2c-{bus_id} addr 0x{addr:02X}"),
                device_type: DeviceType::Gpu,
                vendor_id: SUBVENDOR_ZOTAC,
                product_id: subdev,
                firmware: String::new(),
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x{addr:02x}"),
            },
            zones: vec![Zone {
                name: "GPU".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            }],
            modes: vec![Mode::direct(0)],
            active_mode: 0,
        }
    }

    fn write_rgb(&mut self, c: Rgb) -> Result<()> {
        // Zotac Turing/V2 register 0xA0: [0x00=static, r, g, b, speed=0x04]
        self.bus
            .write_i2c_block_data(self.addr, 0xA0, &[0x00, c.r, c.g, c.b, 0x04])?;
        Ok(())
    }
}

impl RgbController for ZotacGpuI2cController {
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
    fn resize_zone(&mut self, _z: usize, size: usize) -> Result<()> {
        Err(ControllerError::InvalidZoneSize {
            zone: "GPU".into(),
            size,
            min: 1,
            max: 1,
        })
    }
    fn set_mode(&mut self, mode_idx: usize, color: Option<Rgb>, _b: Option<u8>) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        if let Some(c) = color {
            return self.write_rgb(c);
        }
        Ok(())
    }
    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        self.write_rgb(colors.first().copied().unwrap_or(Rgb::BLACK))
    }
}

#[cfg(test)]
mod extra_gpu_tests {
    use super::*;
    use crate::transport::{MockSmbusBus, SmbusOp};

    #[test]
    fn evga_sapphire_palit_zotac_gpu_i2c_write_expected_registers() {
        // EVGA
        let mut bus = MockSmbusBus::new(SmbusBusInfo {
            bus_id: 1,
            name: "NVIDIA i2c".into(),
            pci_vendor: PCI_VENDOR_NVIDIA,
            pci_device: 0x2204,
            pci_subvendor: SUBVENDOR_EVGA,
            pci_subdevice: 0x3897,
        });
        bus.set_byte(0x2D, 0xB1, 0x12);
        let addr = probe_evga_gpu(&mut bus).unwrap();
        assert_eq!(addr, 0x2D);
        let mut ctrl = EvgaGpuI2cController::new(Box::new(bus.clone()), addr);
        ctrl.set_all_leds(&[Rgb::new(10, 20, 30)]).unwrap();
        assert!(bus.recorded_ops().contains(&SmbusOp::WriteI2cBlock {
            addr: 0x2D,
            reg: 0xC1,
            data: vec![0xFF, 10, 20, 30],
        }));

        // Sapphire
        let mut sbus = MockSmbusBus::new(SmbusBusInfo {
            bus_id: 2,
            name: "AMDGPU i2c".into(),
            pci_vendor: PCI_VENDOR_AMD,
            pci_device: 0x73BF,
            pci_subvendor: SUBVENDOR_SAPPHIRE,
            pci_subdevice: 0xE438,
        });
        sbus.set_byte(0x55, 0x10, 0x06);
        let saddr = probe_sapphire_gpu(&mut sbus).unwrap();
        let mut sctrl = SapphireGpuI2cController::new(Box::new(sbus.clone()), saddr);
        sctrl.set_all_leds(&[Rgb::new(1, 2, 3)]).unwrap();
        assert!(sbus.recorded_ops().contains(&SmbusOp::WriteByte {
            addr: 0x55,
            reg: 0x1A,
            val: 1
        }));
        assert!(sbus.recorded_ops().contains(&SmbusOp::WriteByte {
            addr: 0x55,
            reg: 0x1B,
            val: 2
        }));
        assert!(sbus.recorded_ops().contains(&SmbusOp::WriteByte {
            addr: 0x55,
            reg: 0x1C,
            val: 3
        }));

        // Palit
        let mut pbus = MockSmbusBus::new(SmbusBusInfo {
            bus_id: 3,
            name: "NVIDIA i2c".into(),
            pci_vendor: PCI_VENDOR_NVIDIA,
            pci_device: 0x2204,
            pci_subvendor: SUBVENDOR_PALIT,
            pci_subdevice: 0x1001,
        });
        pbus.set_byte(0x08, 0x03, 0x00);
        let paddr = probe_palit_gpu(&mut pbus).unwrap();
        let mut pctrl = PalitGpuI2cController::new(Box::new(pbus.clone()), paddr);
        pctrl.set_all_leds(&[Rgb::new(9, 8, 7)]).unwrap();
        assert!(pbus.recorded_ops().contains(&SmbusOp::WriteI2cBlock {
            addr: 0x08,
            reg: 0x03,
            data: vec![9, 8, 7],
        }));

        // Zotac
        let mut zbus = MockSmbusBus::new(SmbusBusInfo {
            bus_id: 4,
            name: "NVIDIA i2c".into(),
            pci_vendor: PCI_VENDOR_NVIDIA,
            pci_device: 0x2204,
            pci_subvendor: SUBVENDOR_ZOTAC,
            pci_subdevice: 0x1552,
        });
        zbus.set_byte(0x49, 0xA0, 0x00);
        let zaddr = probe_zotac_gpu(&mut zbus).unwrap();
        let mut zctrl = ZotacGpuI2cController::new(Box::new(zbus.clone()), zaddr);
        zctrl.set_all_leds(&[Rgb::new(50, 60, 70)]).unwrap();
        assert!(zbus.recorded_ops().contains(&SmbusOp::WriteI2cBlock {
            addr: 0x49,
            reg: 0xA0,
            data: vec![0x00, 50, 60, 70, 0x04],
        }));
    }
}
