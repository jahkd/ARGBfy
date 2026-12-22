//! ASRock Polychrome USB (26CE:01A2 / 01A6) and Polychrome v2 SMBus (0x6A) drivers.
//!
//! USB reference: OpenRGB `Controllers/ASRockPolychromeUSBController/`
//! (https://gitlab.com/CalcProgrammer1/OpenRGB).

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::hid_common::{
    check_zone, device_info, drain_input, fill, find_supported, mode_at, not_identified, resize,
    usb, zone, DEFAULT_EFFECT_COLOR,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport, SmbusBus};

pub const ASROCK_VID: u16 = 0x26CE;
const USB_PACKET_LEN: usize = 65;
const USB_REPLY_LEN: usize = 64;
const USB_REPLY_TIMEOUT_MS: i32 = 500;
const USB_SET_ZONE: u8 = 0x10;
const USB_READ_HEADER: u8 = 0x14;
const USB_CFG_ZONE_MASK: u8 = 0x01;
const USB_CFG_LED_COUNT: u8 = 0x02;
const USB_CFG_RG_SWAP: u8 = 0x03;
const USB_ZONE_NOT_PRESENT: u8 = 0x1E;
const USB_MODE_STATIC: u8 = 0x01;
const USB_EFFECT_SPEED: u8 = 0xE0;

const USB_ZONE_NAMES: [&str; 8] = [
    "RGB LED 1 Header",
    "RGB LED 2 Header",
    "Addressable Header 1",
    "Addressable Header 2",
    "PCH",
    "IO Cover",
    "PCB",
    "Addressable Header 3/Audio",
];

const SUPPORTED: &[SupportedDevice] = &[
    usb("ASRock", "ASRock Polychrome USB", ASROCK_VID, 0x01A2),
    usb(
        "ASRock",
        "ASRock Deskmini Addressable LED Strip",
        ASROCK_VID,
        0x01A6,
    ),
];

pub struct AsrockUsbDriver;

impl HidDriverPlugin for AsrockUsbDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "asrock-polychrome-usb",
            vendor: "ASRock",
            protocol: "ASRock Polychrome USB HID",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        find_supported(SUPPORTED, dev).is_some()
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(AsrockUsbController::new(dev, handle)?))
    }
}

/// Hardware data of one zone.
struct UsbZone {
    id: u8,
    /// The header swaps red and green, so the packet has R, G, B order.
    rg_swap: bool,
}

pub struct AsrockUsbController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    hw_zones: Vec<UsbZone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

/// Reads one configuration table. The table data starts at byte 4 of the reply.
fn read_config(handle: &mut dyn HidDeviceHandle, table: u8) -> Result<[u8; 8]> {
    drain_input(handle);
    let mut pkt = [0u8; USB_PACKET_LEN];
    pkt[1] = USB_READ_HEADER;
    pkt[3] = table;
    handle.write(&pkt)?;
    let mut reply = [0u8; USB_REPLY_LEN];
    if handle.read_timeout(&mut reply, USB_REPLY_TIMEOUT_MS)? < 12 {
        return Err(not_identified(
            "ASRock Polychrome USB",
            "no reply to a configuration request",
        ));
    }
    let mut data = [0u8; 8];
    data.copy_from_slice(&reply[4..12]);
    Ok(data)
}

impl AsrockUsbController {
    /// Reads the zone tables. Fails when the controller does not reply or has no zones.
    pub fn new(dev: &HidDeviceInfo, mut handle: Box<dyn HidDeviceHandle>) -> Result<Self> {
        let model = find_supported(SUPPORTED, dev).map_or("ASRock Polychrome USB", |d| d.model);
        let counts = read_config(handle.as_mut(), USB_CFG_LED_COUNT)?;
        let swap = read_config(handle.as_mut(), USB_CFG_RG_SWAP)?[0];
        let mask = read_config(handle.as_mut(), USB_CFG_ZONE_MASK)?[0];

        let mut zones = Vec::new();
        let mut hw_zones = Vec::new();
        for (id, (name, count)) in USB_ZONE_NAMES.iter().zip(counts).enumerate() {
            let bit = 1u8 << id;
            if count != 0 && count != USB_ZONE_NOT_PRESENT && mask & bit != 0 {
                zones.push(zone(*name, 1, 1, 1));
                hw_zones.push(UsbZone {
                    id: id as u8,
                    rg_swap: swap & bit != 0,
                });
            }
        }
        if zones.is_empty() {
            return Err(not_identified(model, "the controller reports no zones"));
        }

        Ok(Self {
            handle,
            info: device_info(
                dev,
                "asrock-polychrome-usb",
                "ASRock",
                model.into(),
                "ASRock Polychrome USB motherboard controller",
                DeviceType::Motherboard,
                String::new(),
            ),
            zones,
            hw_zones,
            modes: vec![
                Mode::direct(u16::from(USB_MODE_STATIC)),
                Mode::hardware_effect("Static", u16::from(USB_MODE_STATIC), true),
                Mode::hardware_effect("Breathing", 0x02, true),
                Mode::hardware_effect("Spectrum Cycle", 0x04, false),
                Mode::hardware_effect("Off", 0x00, false),
            ],
            active_mode: 0,
        })
    }

    /// Sets one zone. The controller keeps the setting until the next power cycle.
    /// This driver does not send the commit command, because it writes to flash.
    fn write_zone(&mut self, zone_idx: usize, mode: u8, color: Rgb) -> Result<()> {
        let hw = &self.hw_zones[zone_idx];
        let mut pkt = [0u8; USB_PACKET_LEN];
        pkt[1] = USB_SET_ZONE;
        pkt[3] = hw.id;
        pkt[4] = mode;
        (pkt[5], pkt[6]) = if hw.rg_swap {
            (color.r, color.g)
        } else {
            (color.g, color.r)
        };
        pkt[7] = color.b;
        pkt[8] = USB_EFFECT_SPEED;
        pkt[9] = 0xFF;
        self.handle.write(&pkt)?;
        let mut reply = [0u8; USB_REPLY_LEN];
        self.handle.read_timeout(&mut reply, USB_REPLY_TIMEOUT_MS)?;
        Ok(())
    }
}

impl RgbController for AsrockUsbController {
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
        resize(&mut self.zones, zone_idx, new_size)
    }

    fn set_mode(&mut self, mode_idx: usize, color: Option<Rgb>, _b: Option<u8>) -> Result<()> {
        let mode = mode_at(&self.modes, mode_idx, &self.info.name)?;
        if mode.capabilities.per_led {
            self.active_mode = mode_idx;
            return color.map_or(Ok(()), |c| fill(self, c));
        }
        let color = if mode.capabilities.mode_specific_color {
            color.unwrap_or(DEFAULT_EFFECT_COLOR)
        } else {
            Rgb::BLACK
        };
        for zone_idx in 0..self.zones.len() {
            self.write_zone(zone_idx, mode.value as u8, color)?;
        }
        self.active_mode = mode_idx;
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        check_zone(&self.zones, zone_idx)?;
        let Some(color) = colors.first() else {
            return Ok(());
        };
        self.write_zone(zone_idx, USB_MODE_STATIC, *color)?;
        self.active_mode = 0;
        Ok(())
    }
}

// ASRock Polychrome v2 SMBus (I2C 0x6A)
const POLYCHROME_V2_ADDR: u8 = 0x6A;
const POLYCHROME_V2_REG_FW: u8 = 0x00;
const POLYCHROME_V2_REG_MODE: u8 = 0x30;
const POLYCHROME_V2_REG_LED_SELECT: u8 = 0x31;
const POLYCHROME_V2_REG_COLOR: u8 = 0x34;
const POLYCHROME_V2_MODE_STATIC: u8 = 0x11;

pub fn descriptor_asrock_smbus() -> DriverDescriptor {
    DriverDescriptor {
        id: "asrock-polychrome-smbus",
        vendor: "ASRock",
        protocol: "ASRock Polychrome v2 SMBus (0x6A, opt-in)",
        devices: Vec::new(),
    }
}

pub fn probe_asrock_smbus(bus: &mut dyn SmbusBus) -> Option<(u8, u8)> {
    if matches!(bus.info().pci_vendor, 0x10DE | 0x1002)
        && bus.info().name.to_ascii_lowercase().contains("nvidia")
    {
        return None;
    }
    let fw = bus
        .read_word_data(POLYCHROME_V2_ADDR, POLYCHROME_V2_REG_FW)
        .ok()?;
    let major = (fw & 0xFF) as u8;
    if !(2..=4).contains(&major) {
        return None;
    }
    Some((major, (fw >> 8) as u8))
}

pub struct AsrockSmbusController {
    bus: Box<dyn SmbusBus>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl AsrockSmbusController {
    pub fn new(bus: Box<dyn SmbusBus>, major: u8, minor: u8) -> Self {
        let bus_id = bus.info().bus_id;
        Self {
            bus,
            info: DeviceInfo {
                driver: "asrock-polychrome-smbus".into(),
                vendor: "ASRock".into(),
                name: format!("ASRock Polychrome v2 SMBus (i2c-{bus_id})"),
                description: format!(
                    "ASRock Polychrome v2 SMBus FW {major}.{minor} on i2c-{bus_id}"
                ),
                device_type: DeviceType::Motherboard,
                vendor_id: 0x26CE,
                product_id: 0x006A,
                firmware: format!("{major}.{minor}"),
                serial: String::new(),
                location: format!("/dev/i2c-{bus_id}:0x6a"),
            },
            zones: vec![Zone {
                name: "Motherboard".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            }],
            modes: vec![Mode::direct(POLYCHROME_V2_MODE_STATIC as u16)],
            active_mode: 0,
        }
    }

    fn write_color(&mut self, color: Rgb) -> Result<()> {
        self.bus
            .write_block_data(POLYCHROME_V2_ADDR, POLYCHROME_V2_REG_LED_SELECT, &[0x00])?;
        self.bus.write_block_data(
            POLYCHROME_V2_ADDR,
            POLYCHROME_V2_REG_MODE,
            &[POLYCHROME_V2_MODE_STATIC],
        )?;
        self.bus.write_block_data(
            POLYCHROME_V2_ADDR,
            POLYCHROME_V2_REG_COLOR,
            &[color.r, color.g, color.b],
        )?;
        Ok(())
    }
}

impl RgbController for AsrockSmbusController {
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

    fn set_mode(&mut self, mode_idx: usize, color: Option<Rgb>, _b: Option<u8>) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        if let Some(c) = color {
            return self.write_color(c);
        }
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        self.write_color(colors.first().copied().unwrap_or(Rgb::BLACK))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::hid_common::{packet, test_device};
    use crate::transport::{MockHidHandle, MockSmbusBus, SmbusBusInfo, SmbusOp};

    // Golden packets: OpenRGB ASRockPolychromeUSBController.cpp, ReadConfigTables
    // and WriteZone.
    fn open_usb(
        counts: [u8; 8],
        swap: u8,
        mask: u8,
    ) -> (Result<AsrockUsbController>, MockHidHandle) {
        let handle = MockHidHandle::new();
        for data in [&counts[..], &[swap], &[mask]] {
            handle.push_read_response(packet(64, &[(4, data)]));
        }
        let dev = test_device(ASROCK_VID, 0x01A2, 0, 0, 0);
        let ctrl = AsrockUsbController::new(&dev, Box::new(handle.clone()));
        (ctrl, handle)
    }

    #[test]
    fn usb_reads_the_zone_tables_and_skips_absent_zones() {
        let (ctrl, handle) = open_usb([1, 0x1E, 60, 60, 1, 0, 1, 0x1E], 0, 0b1101_0101);
        let names: Vec<String> = ctrl.unwrap().zones.iter().map(|z| z.name.clone()).collect();
        assert_eq!(
            names,
            ["RGB LED 1 Header", "Addressable Header 1", "PCH", "PCB"]
        );
        assert_eq!(
            handle.recorded_writes(),
            [
                packet(65, &[(1, &[0x14, 0, 0x02])]),
                packet(65, &[(1, &[0x14, 0, 0x03])]),
                packet(65, &[(1, &[0x14, 0, 0x01])]),
            ]
        );
    }

    #[test]
    fn usb_writes_each_zone_with_its_color_order() {
        let (ctrl, handle) = open_usb([1, 0x1E, 60, 0x1E, 1, 0x1E, 0x1E, 0x1E], 0b100, 0xFF);
        let mut ctrl = ctrl.unwrap();
        ctrl.set_all_leds(&[Rgb::new(0x11, 0x22, 0x33); 3]).unwrap();
        assert_eq!(
            handle.recorded_writes()[3..],
            [
                packet(65, &[(1, &[0x10, 0, 0, 1, 0x22, 0x11, 0x33, 0xE0, 0xFF])]),
                packet(65, &[(1, &[0x10, 0, 2, 1, 0x11, 0x22, 0x33, 0xE0, 0xFF])]),
                packet(65, &[(1, &[0x10, 0, 4, 1, 0x22, 0x11, 0x33, 0xE0, 0xFF])]),
            ]
        );
        let breathing = ctrl.find_mode("Breathing").unwrap();
        ctrl.set_mode(breathing, Some(Rgb::new(1, 2, 3)), None)
            .unwrap();
        assert_eq!(
            handle.recorded_writes()[8],
            packet(65, &[(1, &[0x10, 0, 4, 2, 2, 1, 3, 0xE0, 0xFF])])
        );
    }

    #[test]
    fn usb_refuses_a_controller_that_does_not_identify_itself() {
        assert!(open_usb([0x1E; 8], 0, 0xFF).0.is_err());
        assert!(open_usb([1; 8], 0, 0).0.is_err());
        let silent = MockHidHandle::new();
        let dev = test_device(ASROCK_VID, 0x01A2, 0, 0, 0);
        assert!(AsrockUsbController::new(&dev, Box::new(silent.clone())).is_err());
        assert_eq!(silent.recorded_writes().len(), 1);
    }

    #[test]
    fn asrock_smbus_writes_expected_block() {
        let bus_info = SmbusBusInfo {
            bus_id: 0,
            name: "SMBus PIIX4".into(),
            pci_vendor: 0x1022,
            pci_device: 0x790B,
            pci_subvendor: 0x1849,
            pci_subdevice: 0x790B,
        };
        let mut mock_bus = MockSmbusBus::new(bus_info);
        mock_bus.set_word(POLYCHROME_V2_ADDR, POLYCHROME_V2_REG_FW, 0x0103);
        let (maj, min) = probe_asrock_smbus(&mut mock_bus).unwrap();
        assert_eq!((maj, min), (3, 1));
        let mut smbus_ctrl = AsrockSmbusController::new(Box::new(mock_bus.clone()), maj, min);
        smbus_ctrl
            .set_all_leds(&[Rgb::new(0xAA, 0xBB, 0xCC)])
            .unwrap();
        assert!(mock_bus.recorded_ops().contains(&SmbusOp::WriteBlock {
            addr: POLYCHROME_V2_ADDR,
            reg: POLYCHROME_V2_REG_COLOR,
            data: vec![0xAA, 0xBB, 0xCC],
        }));
    }
}
