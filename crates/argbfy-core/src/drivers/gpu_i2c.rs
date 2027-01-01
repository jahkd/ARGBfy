//! Graphics card RGB drivers on the I2C buses of the card (opt-in with `smbus_enabled`).
//!
//! A probe accepts a card only when all of these conditions are true:
//! 1. The four PCI identifiers of the bus match an entry in [`gpu_ids`].
//! 2. The bus is the RGB bus of the card.
//! 3. The controller gives the reply that the protocol defines, when the protocol has one.
//!
//! The drivers never send a "save" command, because each save writes to flash memory.
//! Cards that save each color automatically (for example ZOTAC) are not supported.

use crate::color::{LuminosityCurve, Rgb};
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::gpu_ids::{self, GpuCard};
use crate::drivers::DriverDescriptor;
use crate::transport::{SmbusBus, SmbusBusInfo};
use std::time::Duration;

const PCI_VENDOR_NVIDIA: u16 = 0x10DE;
const PCI_VENDOR_AMD: u16 = 0x1002;

/// Names that the Linux driver gives to the RGB bus of AMD cards.
pub const AMD_RGB_BUS_NAMES: [&str; 2] = ["AMDGPU DM i2c OEM bus", "AMDGPU i2c bit bus OEM 0x97"];

fn descriptor(id: &'static str, vendor: &'static str, protocol: &'static str) -> DriverDescriptor {
    DriverDescriptor {
        id,
        vendor,
        protocol,
        devices: Vec::new(),
    }
}

/// One descriptor for each graphics card vendor.
pub fn descriptors() -> Vec<DriverDescriptor> {
    vec![
        descriptor(
            "asus-gpu-i2c",
            "ASUS",
            "GPU I2C Aura and ENE (Linux, opt-in)",
        ),
        descriptor(
            "gigabyte-gpu-i2c",
            "Gigabyte",
            "GPU I2C RGB Fusion and RGB Fusion 2 (Linux, opt-in)",
        ),
        descriptor("msi-gpu-i2c", "MSI", "GPU I2C Mystic Light (Linux, opt-in)"),
        descriptor(
            "evga-gpu-i2c",
            "EVGA",
            "GPU I2C RTX 20 and RTX 30 (Linux, opt-in)",
        ),
        descriptor(
            "sapphire-gpu-i2c",
            "Sapphire",
            "GPU I2C Nitro Glow V3 (Linux, opt-in)",
        ),
        descriptor(
            "palit-gpu-i2c",
            "Palit / Gainward / PNY",
            "GPU I2C (Linux, opt-in)",
        ),
    ]
}

/// Protocol of a graphics card RGB controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuProtocol {
    AsusAura,
    GigabyteFusion,
    GigabyteFusion2,
    MsiV1,
    MsiV2,
    EvgaV2,
    EvgaV3,
    SapphireV3,
    PalitV1,
    PalitV2,
}

const PROTOCOLS: &[(GpuProtocol, &[GpuCard])] = &[
    (GpuProtocol::AsusAura, gpu_ids::ASUS_AURA),
    (GpuProtocol::GigabyteFusion, gpu_ids::GIGABYTE_FUSION),
    (GpuProtocol::GigabyteFusion2, gpu_ids::GIGABYTE_FUSION2),
    (GpuProtocol::MsiV1, gpu_ids::MSI_V1),
    (GpuProtocol::MsiV2, gpu_ids::MSI_V2),
    (GpuProtocol::EvgaV2, gpu_ids::EVGA_V2),
    (GpuProtocol::EvgaV3, gpu_ids::EVGA_V3),
    (GpuProtocol::SapphireV3, gpu_ids::SAPPHIRE_V3),
    (GpuProtocol::PalitV1, gpu_ids::PALIT_V1),
    (GpuProtocol::PalitV2, gpu_ids::PALIT_V2),
];

impl GpuProtocol {
    fn driver_id(self) -> &'static str {
        match self {
            Self::AsusAura => "asus-gpu-i2c",
            Self::GigabyteFusion | Self::GigabyteFusion2 => "gigabyte-gpu-i2c",
            Self::MsiV1 | Self::MsiV2 => "msi-gpu-i2c",
            Self::EvgaV2 | Self::EvgaV3 => "evga-gpu-i2c",
            Self::SapphireV3 => "sapphire-gpu-i2c",
            Self::PalitV1 | Self::PalitV2 => "palit-gpu-i2c",
        }
    }

    /// On NVIDIA cards, these controllers are on I2C port 1 only.
    fn needs_nvidia_port_1(self) -> bool {
        matches!(
            self,
            Self::MsiV1 | Self::MsiV2 | Self::EvgaV2 | Self::EvgaV3 | Self::PalitV1 | Self::PalitV2
        )
    }
}

/// True when the PCI identity of the bus is exactly the identity of the card.
pub(crate) fn is_card(info: &SmbusBusInfo, card: &GpuCard) -> bool {
    info.pci_vendor == card.vendor
        && info.pci_device == card.device
        && info.pci_subvendor == card.subvendor
        && info.pci_subdevice == card.subdevice
}

/// True for the buses of a card that can have an RGB controller. The other buses of an
/// AMD card connect to monitors.
pub(crate) fn is_gpu_rgb_bus(info: &SmbusBusInfo) -> bool {
    match info.pci_vendor {
        PCI_VENDOR_NVIDIA => true,
        PCI_VENDOR_AMD => AMD_RGB_BUS_NAMES.iter().any(|n| info.name.starts_with(n)),
        _ => false,
    }
}

fn is_nvidia_port_1(info: &SmbusBusInfo) -> bool {
    info.name.starts_with("NVIDIA i2c adapter 1 ")
}

/// A graphics card RGB controller that a probe identified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuMatch {
    pub protocol: GpuProtocol,
    pub card: GpuCard,
    pub firmware: String,
    /// Hardware index of each zone.
    pub zones: Vec<u8>,
}

/// Finds a supported RGB controller on one bus of a graphics card.
pub fn probe_gpu(bus: &mut dyn SmbusBus) -> Option<GpuMatch> {
    if !is_gpu_rgb_bus(bus.info()) {
        return None;
    }
    for &(protocol, cards) in PROTOCOLS {
        if protocol.needs_nvidia_port_1()
            && bus.info().pci_vendor == PCI_VENDOR_NVIDIA
            && !is_nvidia_port_1(bus.info())
        {
            continue;
        }
        for card in cards {
            if !is_card(bus.info(), card) {
                continue;
            }
            if let Some((firmware, zones)) = identify(protocol, bus, card.addr) {
                return Some(GpuMatch {
                    protocol,
                    card: *card,
                    firmware,
                    zones,
                });
            }
        }
    }
    None
}

/// Asks a controller for its identity. Returns the firmware text and the zone indexes.
fn identify(protocol: GpuProtocol, bus: &mut dyn SmbusBus, addr: u8) -> Option<(String, Vec<u8>)> {
    let mut firmware = String::new();
    let mut zones = vec![0];
    let known = match protocol {
        GpuProtocol::AsusAura => {
            bus.read_byte_data(addr, 0x20).ok()? == 0x15
                && bus.read_byte_data(addr, 0x21).ok()? == 0x89
        }
        GpuProtocol::GigabyteFusion => {
            send_bytes(bus, addr, [0xAB, 0x00, 0x00, 0x00]).ok()?;
            let mut reply = [0u8; 4];
            for slot in &mut reply {
                *slot = bus.read_byte(addr).ok()?;
            }
            reply[0] == 0xAB && matches!(reply[1], 0x10 | 0x11 | 0x12 | 0x14)
        }
        GpuProtocol::GigabyteFusion2 => {
            zones = (0..FUSION2_ZONES).collect();
            bus.raw_write(addr, &[0xAB, 0, 0, 0, 0, 0, 0, 0]).ok()?;
            let reply = bus.raw_read(addr, 4).ok()?;
            // A monitor bus can return the written byte again and again.
            reply[0] == 0xAB && reply != [0xAB; 4]
        }
        // This protocol has no identity register. The PCI identity selects the card, and a
        // read shows that a controller answers.
        GpuProtocol::MsiV1 | GpuProtocol::MsiV2 => {
            bus.read_byte_data(addr, MSI_REG_MODE).ok()? != 0xFF
        }
        GpuProtocol::EvgaV2 => {
            let mut mode = bus.read_byte_data(addr, EVGA2_REG_MODE).ok()?;
            if mode == 0xFF {
                mode = bus.read_byte_data(addr, EVGA2_REG_MODE).ok()?;
            }
            matches!(mode, 0x00 | 0x01 | 0x0F | 0x22)
        }
        GpuProtocol::EvgaV3 => {
            let version = bus.read_i2c_block_data(addr, EVGA3_REG_FIRMWARE, 6).ok()?;
            let state = bus.read_i2c_block_data(addr, EVGA3_REG_MODE, 10).ok()?;
            if version.len() != 6 || state.len() != 10 {
                return None;
            }
            firmware = format!("1.{:02}.{:02}", version[4], version[5]);
            // Bytes 5-8 hold the LED count of zones 0-3.
            zones = (0..4u8).filter(|z| state[5 + *z as usize] > 0).collect();
            !zones.is_empty()
        }
        GpuProtocol::SapphireV3 => bus.read_byte_data(addr, SAPPHIRE_REG_MODE).ok()? <= 0x07,
        GpuProtocol::PalitV1 => (0x07u8..)
            .zip(*b"PALIT")
            .all(|(reg, letter)| bus.read_byte_data(addr, reg).ok() == Some(letter)),
        GpuProtocol::PalitV2 => {
            bus.read_byte_data(addr, 0x00).ok()? == 0x00
                && bus.read_byte_data(addr, PALIT2_REG_MODE).ok()? < 0x05
        }
    };
    known.then_some((firmware, zones))
}

// Gigabyte RGB Fusion (byte protocol and 8-byte packets)
const FUSION_CMD_COLOR: u8 = 0x40;
const FUSION_CMD_MODE: u8 = 0x88;
const FUSION_MODE_STATIC: u8 = 0x01;
const FUSION_SPEED_NORMAL: u8 = 0x05;
const FUSION2_SPEED_NORMAL: u8 = 0x02;
const FUSION_BRIGHTNESS_MAX: u8 = 0x63;
const FUSION2_ZONES: u8 = 5;

// MSI Mystic Light
const MSI_REG_MODE: u8 = 0x22;
const MSI_REG_COLOR: u8 = 0x30;
const MSI_REG_BRIGHTNESS: u8 = 0x36;
const MSI1_REG_PREPARE: u8 = 0x26;
const MSI2_REG_PREPARE: u8 = 0x2E;
const MSI_MODE_STATIC: u8 = 0x13;
const MSI2_MODE_IDLE: u8 = 0x1C;
const MSI_BRIGHTNESS_MAX: u8 = 100;
/// The RTX 40 and RTX 50 controllers need this delay after each write.
const MSI2_WRITE_DELAY: Duration = Duration::from_millis(20);

// EVGA RTX 20
const EVGA2_REG_MODE: u8 = 0x60;
const EVGA2_REG_COLOR: u8 = 0x6C;
const EVGA2_BRIGHTNESS_MAX: u8 = 0x64;

// EVGA RTX 30
const EVGA3_REG_FIRMWARE: u8 = 0xB1;
const EVGA3_REG_ENABLE: u8 = 0xB2;
const EVGA3_REG_MODE: u8 = 0xC0;
const EVGA3_REG_STATIC: u8 = 0xC1;
const EVGA3_MODE_STATIC: u8 = 0x01;

// Sapphire Nitro Glow V3
const SAPPHIRE_REG_EXTERNAL: u8 = 0x0F;
const SAPPHIRE_REG_MODE: u8 = 0x10;
const SAPPHIRE_REG_COLOR: u8 = 0x1A;
const SAPPHIRE_MODE_CUSTOM: u8 = 0x06;

// Palit, Gainward and PNY
const PALIT2_REG_MODE: u8 = 0xE0;

/// Sends one RGB Fusion command as single bytes. The controller at 0x62 needs 4 more bytes.
fn send_bytes(bus: &mut dyn SmbusBus, addr: u8, cmd: [u8; 4]) -> Result<()> {
    for b in cmd {
        bus.write_byte(addr, b)?;
    }
    if addr == 0x62 {
        for _ in 0..4 {
            bus.write_byte(addr, 0x00)?;
        }
    }
    Ok(())
}

fn write_regs(bus: &mut dyn SmbusBus, addr: u8, regs: &[(u8, u8)]) -> Result<()> {
    for &(reg, val) in regs {
        bus.write_byte_data(addr, reg, val)?;
    }
    Ok(())
}

/// Controller for one graphics card. Each zone has one color.
pub struct GpuI2cController {
    bus: Box<dyn SmbusBus>,
    protocol: GpuProtocol,
    addr: u8,
    /// Hardware index of each zone.
    zone_ids: Vec<u8>,
    colors: Vec<Rgb>,
    /// True after the controller received its mode setup.
    ready: bool,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl GpuI2cController {
    pub fn new(bus: Box<dyn SmbusBus>, found: GpuMatch) -> Self {
        let bus_id = bus.info().bus_id;
        let addr = found.card.addr;
        let vendor = found.card.name.split(' ').next().unwrap_or_default();
        let many = found.zones.len() > 1;
        Self {
            bus,
            protocol: found.protocol,
            addr,
            colors: vec![Rgb::BLACK; found.zones.len()],
            ready: false,
            info: DeviceInfo {
                driver: found.protocol.driver_id().to_string(),
                vendor: vendor.to_string(),
                name: found.card.name.to_string(),
                description: format!("{} on /dev/i2c-{bus_id} addr 0x{addr:02X}", found.card.name),
                device_type: DeviceType::Gpu,
                vendor_id: found.card.subvendor,
                product_id: found.card.subdevice,
                firmware: found.firmware,
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x{addr:02x}"),
            },
            zones: found
                .zones
                .iter()
                .map(|z| Zone {
                    name: if many {
                        format!("GPU Zone {}", z + 1)
                    } else {
                        "GPU".to_string()
                    },
                    zone_type: ZoneType::Single,
                    leds_count: 1,
                    leds_min: 1,
                    leds_max: 1,
                })
                .collect(),
            zone_ids: found.zones,
            modes: vec![Mode::direct(0), Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
        }
    }

    fn send_zone(&mut self, zone_idx: usize) -> Result<()> {
        let bus = self.bus.as_mut();
        let addr = self.addr;
        let c = self.colors[zone_idx];
        let zone = self.zone_ids[zone_idx];
        match self.protocol {
            GpuProtocol::AsusAura => {
                write_regs(bus, addr, &[(0x04, c.r), (0x05, c.g), (0x06, c.b)])?;
                if !self.ready {
                    write_regs(bus, addr, &[(0x07, 0x01)])?;
                }
            }
            GpuProtocol::GigabyteFusion => {
                if !self.ready {
                    let mode = [
                        FUSION_CMD_MODE,
                        FUSION_MODE_STATIC,
                        FUSION_SPEED_NORMAL,
                        FUSION_BRIGHTNESS_MAX,
                    ];
                    send_bytes(bus, addr, mode)?;
                }
                send_bytes(bus, addr, [FUSION_CMD_COLOR, c.r, c.g, c.b])?;
            }
            GpuProtocol::GigabyteFusion2 => {
                bus.raw_write(
                    addr,
                    &[
                        FUSION_CMD_MODE,
                        FUSION_MODE_STATIC,
                        FUSION2_SPEED_NORMAL,
                        FUSION_BRIGHTNESS_MAX,
                        0x00,
                        zone + 1,
                        0x00,
                        0x00,
                    ],
                )?;
                let packet = match zone {
                    // Zones 1 and 2 share one color packet.
                    0 | 1 => {
                        let (a, b) = (self.colors[0], self.colors[1]);
                        [0xB0, FUSION_MODE_STATIC, a.r, a.g, a.b, b.r, b.g, b.b]
                    }
                    2 => [0xB1, FUSION_MODE_STATIC, c.r, c.g, c.b, 0, 0, 0],
                    _ => [FUSION_CMD_COLOR, c.r, c.g, c.b, zone + 1, 0, 0, 0],
                };
                bus.raw_write(addr, &packet)?;
            }
            GpuProtocol::MsiV1 => {
                write_regs(
                    bus,
                    addr,
                    &[
                        (MSI1_REG_PREPARE, 0x00),
                        (MSI_REG_COLOR, c.r),
                        (MSI_REG_COLOR + 1, c.g),
                        (MSI_REG_COLOR + 2, c.b),
                    ],
                )?;
                if !self.ready {
                    write_regs(
                        bus,
                        addr,
                        &[
                            (MSI_REG_BRIGHTNESS, MSI_BRIGHTNESS_MAX),
                            (MSI_REG_MODE, MSI_MODE_STATIC),
                        ],
                    )?;
                }
            }
            GpuProtocol::MsiV2 => {
                for reg in [
                    (MSI2_REG_PREPARE, 0x00),
                    (MSI_REG_MODE, MSI2_MODE_IDLE),
                    (MSI_REG_COLOR, c.r),
                    (MSI_REG_COLOR + 1, c.g),
                    (MSI_REG_COLOR + 2, c.b),
                    (MSI_REG_BRIGHTNESS, MSI_BRIGHTNESS_MAX),
                    (MSI_REG_MODE, MSI_MODE_STATIC),
                ] {
                    write_regs(bus, addr, &[reg])?;
                    std::thread::sleep(MSI2_WRITE_DELAY);
                }
            }
            GpuProtocol::EvgaV2 => {
                // Register 0x0E opens and closes the write access.
                let open = [(0x0E, 0xE5), (0x0E, 0xE9), (0x0E, 0xF5), (0x0E, 0xF9)];
                let close = [(0x08, 0x01), (0x0E, 0xF0), (0x0E, 0xE0)];
                let color = [
                    (EVGA2_REG_MODE, 0x01),
                    (EVGA2_REG_COLOR, c.r),
                    (EVGA2_REG_COLOR + 1, c.g),
                    (EVGA2_REG_COLOR + 2, c.b),
                    (EVGA2_REG_COLOR + 3, EVGA2_BRIGHTNESS_MAX),
                ];
                let sent =
                    write_regs(bus, addr, &open).and_then(|()| write_regs(bus, addr, &color));
                // Close the access also after an error.
                write_regs(bus, addr, &close)?;
                sent?;
            }
            GpuProtocol::EvgaV3 => {
                if !self.ready {
                    bus.write_i2c_block_data(
                        addr,
                        EVGA3_REG_ENABLE,
                        &[0x04, 0xC6, 0xEB, 0xEA, 0x15],
                    )?;
                    let m = EVGA3_MODE_STATIC;
                    bus.write_i2c_block_data(
                        addr,
                        EVGA3_REG_MODE,
                        &[0x09, m, m, m, m, 0xFF, 0xFF, 0xFF, 0xFF, 0x01],
                    )?;
                }
                bus.write_i2c_block_data(
                    addr,
                    EVGA3_REG_STATIC + zone,
                    &[0x04, 0xFF, c.r, c.g, c.b],
                )?;
            }
            GpuProtocol::SapphireV3 => {
                if !self.ready {
                    write_regs(
                        bus,
                        addr,
                        &[
                            (SAPPHIRE_REG_EXTERNAL, 0x00),
                            (SAPPHIRE_REG_MODE, SAPPHIRE_MODE_CUSTOM),
                        ],
                    )?;
                }
                write_regs(
                    bus,
                    addr,
                    &[
                        (SAPPHIRE_REG_COLOR, c.r),
                        (SAPPHIRE_REG_COLOR + 1, c.g),
                        (SAPPHIRE_REG_COLOR + 2, c.b),
                    ],
                )?;
            }
            GpuProtocol::PalitV1 => write_regs(
                bus,
                addr,
                &[(0x03, c.r), (0x04, c.g), (0x05, c.b), (0x06, 0xFF)],
            )?,
            GpuProtocol::PalitV2 => write_regs(
                bus,
                addr,
                &[
                    (PALIT2_REG_MODE, 0x00),
                    (0x60, 0x01),
                    (0x6C, c.r),
                    (0x6E, c.b),
                    (0x6D, c.g),
                    (0x6F, 0x64),
                ],
            )?,
        }
        self.ready = true;
        Ok(())
    }
}

impl RgbController for GpuI2cController {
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
                Some(pct) => base.scale_luminosity(pct, LuminosityCurve::Perceptual),
                None => base,
            }
        };
        self.colors.fill(c);
        for z in 0..self.zones.len() {
            self.send_zone(z)?;
        }
        Ok(())
    }
    fn reacquire(&mut self) -> Result<()> {
        self.ready = false;
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx >= self.zones.len() {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        let Some(&c) = colors.first() else {
            return Ok(());
        };
        self.colors[zone_idx] = c;
        self.send_zone(zone_idx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockSmbusBus, SmbusOp};
    use std::collections::HashSet;

    const RED: Rgb = Rgb {
        r: 0x11,
        g: 0x22,
        b: 0x33,
    };

    fn bus_for(card: &GpuCard) -> MockSmbusBus {
        MockSmbusBus::new(SmbusBusInfo {
            bus_id: 3,
            name: if card.vendor == PCI_VENDOR_NVIDIA {
                "NVIDIA i2c adapter 1 at 1:00.0".into()
            } else {
                "AMDGPU DM i2c OEM bus".into()
            },
            pci_vendor: card.vendor,
            pci_device: card.device,
            pci_subvendor: card.subvendor,
            pci_subdevice: card.subdevice,
        })
    }

    fn wb(addr: u8, regs: &[(u8, u8)]) -> Vec<SmbusOp> {
        regs.iter()
            .map(|&(reg, val)| SmbusOp::WriteByte { addr, reg, val })
            .collect()
    }

    fn sb(addr: u8, bytes: &[u8]) -> Vec<SmbusOp> {
        bytes
            .iter()
            .map(|&val| SmbusOp::SendByte { addr, val })
            .collect()
    }

    /// Probes the bus, sends one color, and returns the writes of that color only.
    fn first_frame(bus: &mut MockSmbusBus, want: GpuProtocol) -> (GpuI2cController, Vec<SmbusOp>) {
        let found = probe_gpu(bus).expect("the card is supported");
        assert_eq!(found.protocol, want);
        bus.clear_ops();
        let mut ctrl = GpuI2cController::new(Box::new(bus.clone()), found);
        ctrl.set_all_leds(&vec![RED; ctrl.total_leds()]).unwrap();
        let writes = bus.recorded_writes();
        bus.clear_ops();
        (ctrl, writes)
    }

    #[test]
    fn tables_have_no_unsafe_address_and_no_duplicate() {
        let mut total = 0;
        let ene = (GpuProtocol::AsusAura, gpu_ids::ASUS_ENE);
        for (protocol, cards) in PROTOCOLS.iter().copied().chain([ene]) {
            let mut seen = HashSet::new();
            for c in cards {
                assert!(!(0x50..=0x57).contains(&c.addr), "{}", c.name);
                assert!(
                    matches!(c.vendor, PCI_VENDOR_NVIDIA | PCI_VENDOR_AMD),
                    "{}",
                    c.name
                );
                assert!(
                    seen.insert((c.vendor, c.device, c.subvendor, c.subdevice, c.addr)),
                    "{protocol:?} {}",
                    c.name
                );
                total += 1;
            }
        }
        assert_eq!(total, 734);
    }

    #[test]
    fn unknown_card_gets_no_transfer() {
        let mut card = gpu_ids::MSI_V1[0];
        card.subdevice = 0xFFFE;
        let mut bus = bus_for(&card);
        for addr in 0..0x80 {
            bus.set_present(addr);
        }
        assert_eq!(probe_gpu(&mut bus), None);
        assert!(bus.recorded_ops().is_empty());
    }

    #[test]
    fn monitor_buses_get_no_transfer() {
        let amd = gpu_ids::MSI_V1
            .iter()
            .find(|c| c.vendor == PCI_VENDOR_AMD)
            .unwrap();
        let nvidia = gpu_ids::MSI_V1
            .iter()
            .find(|c| c.vendor == PCI_VENDOR_NVIDIA)
            .unwrap();
        for (card, name) in [
            (amd, "AMDGPU DM i2c hw bus 0"),
            (nvidia, "NVIDIA i2c adapter 2 at 1:00.0"),
            (nvidia, "NVIDIA i2c adapter 10 at 1:00.0"),
        ] {
            let mut info = bus_for(card).info().clone();
            info.name = name.into();
            let mut bus = MockSmbusBus::new(info);
            bus.set_present(card.addr);
            assert_eq!(probe_gpu(&mut bus), None);
            assert!(bus.recorded_ops().is_empty(), "{name}");
        }
    }

    #[test]
    fn asus_aura_checks_magic_and_never_saves() {
        let card = &gpu_ids::ASUS_AURA[0];
        let mut bus = bus_for(card);
        bus.set_byte(0x29, 0x20, 0x15);
        bus.set_byte(0x29, 0x21, 0x88);
        assert_eq!(probe_gpu(&mut bus), None);
        assert!(bus.recorded_writes().is_empty());
        bus.set_byte(0x29, 0x21, 0x89);
        let (mut ctrl, writes) = first_frame(&mut bus, GpuProtocol::AsusAura);
        let color = wb(0x29, &[(0x04, 0x11), (0x05, 0x22), (0x06, 0x33)]);
        let setup = wb(0x29, &[(0x07, 0x01)]);
        assert_eq!(writes, [color.clone(), setup].concat());
        ctrl.set_all_leds(&[RED]).unwrap();
        assert_eq!(bus.recorded_writes(), color);
    }

    #[test]
    fn gigabyte_fusion_uses_single_bytes_and_pads_at_0x62() {
        for addr in [0x47u8, 0x62] {
            let card = gpu_ids::GIGABYTE_FUSION
                .iter()
                .find(|c| c.addr == addr)
                .unwrap();
            let pad: &[u8] = if addr == 0x62 { &[0; 4] } else { &[] };
            let bus = bus_for(card);
            for b in [0xAB, 0x14, 0x00, 0x00] {
                bus.push_reply(addr, &[b]);
            }
            let mut probe = bus.clone();
            let found = probe_gpu(&mut probe).unwrap();
            assert_eq!(
                bus.recorded_writes(),
                sb(addr, &[&[0xAB, 0, 0, 0], pad].concat())
            );
            bus.clear_ops();
            let mut ctrl = GpuI2cController::new(Box::new(bus.clone()), found);
            ctrl.set_all_leds(&[RED]).unwrap();
            let want = [
                &[0x88, 0x01, 0x05, 0x63],
                pad,
                &[0x40, 0x11, 0x22, 0x33],
                pad,
            ]
            .concat();
            assert_eq!(bus.recorded_writes(), sb(addr, &want));
        }
    }

    #[test]
    fn gigabyte_fusion2_sends_8_byte_packets_for_each_zone() {
        let card = gpu_ids::GIGABYTE_FUSION2
            .iter()
            .find(|c| c.addr == 0x71)
            .unwrap();
        let mut bus = bus_for(card);
        bus.push_reply(0x71, &[0xAB; 4]);
        assert_eq!(probe_gpu(&mut bus), None, "an echo is not a controller");
        bus.push_reply(0x71, &[0xAB, 0x11, 0x52, 0x03]);
        let found = probe_gpu(&mut bus).unwrap();
        assert_eq!(found.protocol, GpuProtocol::GigabyteFusion2);
        bus.clear_ops();
        let mut ctrl = GpuI2cController::new(Box::new(bus.clone()), found);
        assert_eq!(ctrl.total_leds(), 5);
        let colors: Vec<Rgb> = (1..=5).map(|i| Rgb::new(i, i + 16, i + 32)).collect();
        for (z, c) in colors.iter().enumerate() {
            ctrl.set_zone_leds(z, &[*c]).unwrap();
        }
        let mode = |z: u8| vec![0x88, 0x01, 0x02, 0x63, 0x00, z, 0x00, 0x00];
        let want: Vec<SmbusOp> = [
            mode(1),
            vec![0xB0, 0x01, 1, 17, 33, 0, 0, 0],
            mode(2),
            vec![0xB0, 0x01, 1, 17, 33, 2, 18, 34],
            mode(3),
            vec![0xB1, 0x01, 3, 19, 35, 0, 0, 0],
            mode(4),
            vec![0x40, 4, 20, 36, 4, 0, 0, 0],
            mode(5),
            vec![0x40, 5, 21, 37, 5, 0, 0, 0],
        ]
        .into_iter()
        .map(|data| SmbusOp::RawWrite { addr: 0x71, data })
        .collect();
        assert_eq!(bus.recorded_writes(), want);
    }

    #[test]
    fn msi_v1_sets_brightness_and_mode_once_and_never_saves() {
        let mut bus = bus_for(&gpu_ids::MSI_V1[0]);
        bus.set_byte(0x68, 0x22, 0x08);
        let (mut ctrl, writes) = first_frame(&mut bus, GpuProtocol::MsiV1);
        let color = wb(
            0x68,
            &[(0x26, 0x00), (0x30, 0x11), (0x31, 0x22), (0x32, 0x33)],
        );
        let setup = wb(0x68, &[(0x36, 100), (0x22, 0x13)]);
        assert_eq!(writes, [color.clone(), setup].concat());
        ctrl.set_all_leds(&[RED]).unwrap();
        assert_eq!(bus.recorded_writes(), color);
    }

    #[test]
    fn msi_v2_writes_the_idle_mode_before_the_color() {
        let mut bus = bus_for(&gpu_ids::MSI_V2[0]);
        bus.set_byte(0x68, 0x22, 0x08);
        let (_, writes) = first_frame(&mut bus, GpuProtocol::MsiV2);
        let want = [
            (0x2E, 0x00),
            (0x22, 0x1C),
            (0x30, 0x11),
            (0x31, 0x22),
            (0x32, 0x33),
            (0x36, 100),
            (0x22, 0x13),
        ];
        assert_eq!(writes, wb(0x68, &want));
    }

    #[test]
    fn evga_v2_opens_and_closes_the_write_access() {
        let mut bus = bus_for(&gpu_ids::EVGA_V2[0]);
        bus.set_byte(0x49, 0x60, 0x77);
        assert_eq!(probe_gpu(&mut bus), None);
        bus.set_byte(0x49, 0x60, 0x0F);
        let (_, writes) = first_frame(&mut bus, GpuProtocol::EvgaV2);
        let want = [
            (0x0E, 0xE5),
            (0x0E, 0xE9),
            (0x0E, 0xF5),
            (0x0E, 0xF9),
            (0x60, 0x01),
            (0x6C, 0x11),
            (0x6D, 0x22),
            (0x6E, 0x33),
            (0x6F, 0x64),
            (0x08, 0x01),
            (0x0E, 0xF0),
            (0x0E, 0xE0),
        ];
        assert_eq!(writes, wb(0x49, &want));
    }

    #[test]
    fn evga_v3_reads_zones_and_sends_length_prefixed_blocks() {
        let mut bus = bus_for(&gpu_ids::EVGA_V3[0]);
        bus.set_block(0x2D, 0xB1, &[5, 0, 0, 0, 3, 7]);
        bus.set_block(0x2D, 0xC0, &[9, 3, 3, 3, 3, 1, 0, 8, 0, 1]);
        let (ctrl, writes) = first_frame(&mut bus, GpuProtocol::EvgaV3);
        assert_eq!(ctrl.info().firmware, "1.03.07");
        assert_eq!(ctrl.zones().len(), 2);
        let block = |reg, data: &[u8]| SmbusOp::WriteI2cBlock {
            addr: 0x2D,
            reg,
            data: data.to_vec(),
        };
        assert_eq!(
            writes,
            [
                block(0xB2, &[0x04, 0xC6, 0xEB, 0xEA, 0x15]),
                block(0xC0, &[9, 1, 1, 1, 1, 0xFF, 0xFF, 0xFF, 0xFF, 1]),
                block(0xC1, &[0x04, 0xFF, 0x11, 0x22, 0x33]),
                block(0xC3, &[0x04, 0xFF, 0x11, 0x22, 0x33]),
            ]
        );
    }

    #[test]
    fn sapphire_v3_selects_the_custom_mode_first() {
        let mut bus = bus_for(&gpu_ids::SAPPHIRE_V3[0]);
        bus.set_byte(0x28, 0x10, 0xFF);
        assert_eq!(probe_gpu(&mut bus), None);
        bus.set_byte(0x28, 0x10, 0x00);
        let (_, writes) = first_frame(&mut bus, GpuProtocol::SapphireV3);
        let want = [
            (0x0F, 0x00),
            (0x10, 0x06),
            (0x1A, 0x11),
            (0x1B, 0x22),
            (0x1C, 0x33),
        ];
        assert_eq!(writes, wb(0x28, &want));
    }

    #[test]
    fn palit_v1_requires_the_palit_text() {
        let mut bus = bus_for(&gpu_ids::PALIT_V1[0]);
        bus.set_present(0x08);
        assert_eq!(probe_gpu(&mut bus), None);
        for (reg, b) in (0x07u8..).zip(*b"PALIT") {
            bus.set_byte(0x08, reg, b);
        }
        let (_, writes) = first_frame(&mut bus, GpuProtocol::PalitV1);
        let want = [(0x03, 0x11), (0x04, 0x22), (0x05, 0x33), (0x06, 0xFF)];
        assert_eq!(writes, wb(0x08, &want));
    }

    #[test]
    fn palit_v2_uses_the_static_registers() {
        let mut bus = bus_for(&gpu_ids::PALIT_V2[0]);
        bus.set_byte(0x49, 0x00, 0x00);
        bus.set_byte(0x49, 0xE0, 0x05);
        assert_eq!(probe_gpu(&mut bus), None);
        bus.set_byte(0x49, 0xE0, 0x01);
        let (_, writes) = first_frame(&mut bus, GpuProtocol::PalitV2);
        let want = [
            (0xE0, 0x00),
            (0x60, 0x01),
            (0x6C, 0x11),
            (0x6E, 0x33),
            (0x6D, 0x22),
            (0x6F, 0x64),
        ];
        assert_eq!(writes, wb(0x49, &want));
    }

    #[test]
    fn reacquire_sends_the_mode_again() {
        let card = &gpu_ids::ASUS_AURA[0];
        let mut bus = bus_for(card);
        bus.set_byte(0x29, 0x20, 0x15);
        bus.set_byte(0x29, 0x21, 0x89);
        let (mut ctrl, first) = first_frame(&mut bus, GpuProtocol::AsusAura);
        ctrl.set_all_leds(&[RED]).unwrap();
        assert!(bus.recorded_writes().len() < first.len());
        bus.clear_ops();
        ctrl.reacquire().unwrap();
        ctrl.set_all_leds(&[RED]).unwrap();
        assert_eq!(bus.recorded_writes(), first);
    }
}
