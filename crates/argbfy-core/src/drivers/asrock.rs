//! ASRock Polychrome USB (26CE:01A2 / 01A6) and Polychrome v2 SMBus (0x6A) drivers.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport, SmbusBus};

pub const ASROCK_VID: u16 = 0x26CE;
const POLYCHROME_USB_SET_ZONE: u8 = 0x10;
const POLYCHROME_USB_COMMIT: u8 = 0x12;

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "ASRock",
        model: "ASRock Polychrome USB",
        vendor_id: 0x26CE,
        product_id: 0x01A2,
    },
    SupportedDevice {
        vendor: "ASRock",
        model: "ASRock Deskmini Addressable LED Strip",
        vendor_id: 0x26CE,
        product_id: 0x01A6,
    },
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
        SUPPORTED
            .iter()
            .any(|s| s.vendor_id == dev.vendor_id && s.product_id == dev.product_id)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        let model = SUPPORTED
            .iter()
            .find(|s| s.vendor_id == dev.vendor_id && s.product_id == dev.product_id)
            .map(|s| s.model.to_string())
            .unwrap_or_else(|| "ASRock Polychrome USB".into());
        Ok(Box::new(AsrockUsbController {
            handle,
            info: DeviceInfo {
                driver: "asrock-polychrome-usb".into(),
                vendor: "ASRock".into(),
                name: model,
                description: "ASRock Polychrome USB motherboard controller".into(),
                device_type: DeviceType::Motherboard,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones: vec![Zone {
                name: "Motherboard".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            }],
            modes: vec![Mode::direct(1)],
            active_mode: 0,
        }))
    }
}

pub struct AsrockUsbController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl AsrockUsbController {
    fn write_static(&mut self, color: Rgb) -> Result<()> {
        let mut pkt = [0u8; 65];
        pkt[1] = POLYCHROME_USB_SET_ZONE;
        pkt[4] = 0x01;
        pkt[5] = color.r;
        pkt[6] = color.g;
        pkt[7] = color.b;
        self.handle.write(&pkt)?;
        let mut commit = [0u8; 65];
        commit[1] = POLYCHROME_USB_COMMIT;
        self.handle.write(&commit)?;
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
            return self.write_static(c);
        }
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        self.write_static(colors.first().copied().unwrap_or(Rgb::BLACK))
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
    use crate::transport::{MockHidHandle, MockHidTransport, MockSmbusBus, SmbusBusInfo, SmbusOp};

    #[test]
    fn asrock_usb_and_smbus_write_expected_packets() {
        let mut tr = MockHidTransport::new();
        let handle = MockHidHandle::new();
        tr.add_device(
            HidDeviceInfo {
                path: "/dev/hidraw15".into(),
                vendor_id: ASROCK_VID,
                product_id: 0x01A2,
                serial_number: "ASR1".into(),
                manufacturer: "ASRock".into(),
                product: "ASRock Polychrome USB".into(),
                interface_number: 0,
                usage_page: 0xFF00,
                usage: 0x0001,
            },
            handle.clone(),
        );
        let devs = tr.enumerate().unwrap();
        let mut ctrl = AsrockUsbDriver.open(&devs[0], &tr).unwrap();
        ctrl.set_all_leds(&[Rgb::new(0x11, 0x22, 0x33)]).unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 2);
        assert_eq!(&writes[0][5..8], &[0x11, 0x22, 0x33]);
        assert_eq!(writes[1][1], POLYCHROME_USB_COMMIT);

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
