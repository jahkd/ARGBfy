//! Cooler Master ARGB Controller (2516:1011) USB HID driver.
//!
//! Reference: OpenRGB `Controllers/CoolerMasterController/CMARGBController/`
//! (https://gitlab.com/CalcProgrammer1/OpenRGB).
//!
//! The other Cooler Master controllers, mice, keyboards, and monitors use other
//! protocols. This driver does not claim them.

use crate::color::Rgb;
use crate::controller::{DeviceInfo, DeviceType, Mode, Result, RgbController, Zone};
use crate::drivers::hid_common::{
    check_zone, device_info, dimmable_effect, fill, find_supported, mode_at, not_identified,
    resize, usage_is, usb, zone, DEFAULT_EFFECT_COLOR,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const COOLERMASTER_VID: u16 = 0x2516;
const PACKET_LEN: usize = 65;
const MAX_LEDS: usize = 48;
/// Port IDs of the four addressable headers.
const ARGB_PORT_IDS: [u8; 4] = [0x01, 0x02, 0x04, 0x08];
const RGB_ZONE: usize = 4;
const COLOR_CUSTOM: u8 = 0x10;
const COLOR_RANDOM: u8 = 0x00;
const SPEED_MEDIUM: u8 = 0x02;
const ARGB_STATIC: u8 = 0x0A;
const RGB_STATIC: u8 = 0x05;

const SUPPORTED: &[SupportedDevice] = &[usb(
    "Cooler Master",
    "ARGB Controller",
    COOLERMASTER_VID,
    0x1011,
)];

pub struct CoolerMasterDriver;

impl HidDriverPlugin for CoolerMasterDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "coolermaster-argb",
            vendor: "Cooler Master",
            protocol: "Cooler Master ARGB 65-byte HID reports (0x80)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        find_supported(SUPPORTED, dev).is_some()
            && dev.interface_number == 0
            && usage_is(dev, 0xFF00, 1)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        firmware(dev)?;
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(CoolerMasterController::new(dev, handle)?))
    }
}

/// The serial number identifies the firmware. The protocol is known for two
/// versions only.
fn firmware(dev: &HidDeviceInfo) -> Result<&'static str> {
    match dev.serial_number.trim() {
        "A202011171238" => Ok("0023"),
        "A202105291658" => Ok("0028"),
        other => Err(not_identified(
            "Cooler Master ARGB Controller",
            &format!("the firmware '{other}' is not known"),
        )),
    }
}

pub struct CoolerMasterController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    /// Firmware 0028 has a mode for one color for each LED. Firmware 0023 has not.
    has_direct: bool,
    in_direct: bool,
}

impl CoolerMasterController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Result<Self> {
        let version = firmware(dev)?;
        let mut zones: Vec<Zone> = (1..=ARGB_PORT_IDS.len())
            .map(|n| zone(format!("Addressable RGB Header {n}"), 24, 0, MAX_LEDS))
            .collect();
        zones.push(zone("RGB Header", 1, 1, 1));
        Ok(Self {
            handle,
            info: device_info(
                dev,
                "coolermaster-argb",
                "Cooler Master",
                "Cooler Master ARGB Controller".into(),
                "Cooler Master USB ARGB / RGB header controller",
                DeviceType::FanHub,
                version.into(),
            ),
            zones,
            modes: vec![
                Mode::direct(0xFE),
                dimmable_effect("Static", u16::from(ARGB_STATIC), true),
                dimmable_effect("Breathing", 0x04, true),
                dimmable_effect("Spectrum", 0x01, false),
                dimmable_effect("Reload", 0x02, true),
                dimmable_effect("Recoil", 0x03, true),
                dimmable_effect("Refill", 0x05, true),
                dimmable_effect("Demo", 0x06, false),
                dimmable_effect("Fill Flow", 0x08, false),
                dimmable_effect("Rainbow", 0x09, false),
                dimmable_effect("Off", 0x0B, false),
            ],
            active_mode: 0,
            has_direct: version == "0028",
            in_direct: false,
        })
    }

    fn send(&mut self, parts: &[u8]) -> Result<()> {
        let mut pkt = [0u8; PACKET_LEN];
        pkt[1..1 + parts.len()].copy_from_slice(parts);
        self.handle.write(&pkt)?;
        Ok(())
    }

    /// Starts an effect on one header. The RGB header has its own packet and its
    /// own mode numbers. No color selects random colors.
    fn send_effect(
        &mut self,
        zone_idx: usize,
        argb_mode: u8,
        color: Option<Rgb>,
        brightness: u8,
    ) -> Result<()> {
        let c = color.unwrap_or(Rgb::BLACK);
        let mut index = if color.is_some() {
            COLOR_CUSTOM
        } else {
            COLOR_RANDOM
        };
        if let Some(port) = ARGB_PORT_IDS.get(zone_idx) {
            self.in_direct = false;
            self.send(&[0x80, 0x01, 0x01])?;
            return self.send(&[
                0x80,
                0x0B,
                0x02,
                *port,
                argb_mode,
                index,
                SPEED_MEDIUM,
                brightness,
                c.r,
                c.g,
                c.b,
            ]);
        }
        let rgb_mode = match argb_mode {
            0x01 | 0x08 | 0x09 => 0x01,
            0x02 | 0x03 | 0x06 => 0x02,
            0x04 => 0x03,
            0x05 | ARGB_STATIC => RGB_STATIC,
            _ => 0x06,
        };
        if rgb_mode == 0x06 {
            index = COLOR_CUSTOM;
        }
        self.send(&[0x80, 0x01, 0x03])?;
        self.send(&[
            0x80,
            0x04,
            rgb_mode,
            index,
            SPEED_MEDIUM,
            brightness,
            c.r,
            c.g,
            c.b,
        ])
    }

    fn send_direct(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if !self.in_direct {
            self.send(&[0x80, 0x01, 0x01, 0x02])?;
            self.in_direct = true;
        }
        // The colors continue across packets. Bit 7 of byte 1 marks the last packet.
        let bytes: Vec<u8> = colors.iter().flat_map(|c| [c.r, c.g, c.b]).collect();
        let (first, rest) = bytes.split_at(bytes.len().min(PACKET_LEN - 5));
        let mut packets = vec![[&[0, 0x07, zone_idx as u8, colors.len() as u8], first].concat()];
        for (idx, chunk) in rest.chunks(PACKET_LEN - 2).enumerate() {
            packets.push([&[idx as u8 + 1], chunk].concat());
        }
        if let Some(last) = packets.last_mut() {
            last[0] |= 0x80;
        }
        packets.iter().try_for_each(|parts| self.send(parts))
    }
}

impl RgbController for CoolerMasterController {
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
        resize(&mut self.zones, zone_idx, new_size)?;
        match ARGB_PORT_IDS.get(zone_idx) {
            Some(port) => self.send(&[0x80, 0x0D, 0x02, *port, new_size as u8, 0x01]),
            None => Ok(()),
        }
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        brightness_pct: Option<u8>,
    ) -> Result<()> {
        let mode = mode_at(&self.modes, mode_idx, &self.info.name)?;
        if mode.capabilities.per_led {
            self.active_mode = mode_idx;
            return color.map_or(Ok(()), |c| fill(self, c));
        }
        let brightness = (u16::from(brightness_pct.unwrap_or(100).min(100)) * 255 / 100) as u8;
        let color = mode
            .capabilities
            .mode_specific_color
            .then(|| color.unwrap_or(DEFAULT_EFFECT_COLOR));
        for zone_idx in 0..self.zones.len() {
            self.send_effect(zone_idx, mode.value as u8, color, brightness)?;
        }
        self.active_mode = mode_idx;
        Ok(())
    }

    fn reacquire(&mut self) -> Result<()> {
        self.in_direct = false;
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        check_zone(&self.zones, zone_idx)?;
        let count = self.zones[zone_idx].leds_count.min(colors.len());
        if count == 0 {
            return Ok(());
        }
        if zone_idx < RGB_ZONE && self.has_direct {
            self.send_direct(zone_idx, &colors[..count])?;
        } else {
            self.send_effect(zone_idx, ARGB_STATIC, Some(colors[0]), 0xFF)?;
        }
        self.active_mode = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Golden packets: OpenRGB CMARGBController.cpp, SetPortMode,
    // SetPortLEDsDirect, and SetPortLEDCount.
    use super::*;
    use crate::drivers::hid_common::{packet, test_device};
    use crate::transport::{MockHidHandle, MockHidTransport};

    const FW_0023: &str = "A202011171238";
    const FW_0028: &str = "A202105291658";

    fn device(serial: &str) -> HidDeviceInfo {
        let mut dev = test_device(COOLERMASTER_VID, 0x1011, 0, 0xFF00, 1);
        dev.serial_number = serial.into();
        dev
    }

    fn open(serial: &str) -> (CoolerMasterController, MockHidHandle) {
        let handle = MockHidHandle::new();
        let ctrl = CoolerMasterController::new(&device(serial), Box::new(handle.clone())).unwrap();
        (ctrl, handle)
    }

    fn pkt(parts: &[u8]) -> Vec<u8> {
        packet(65, &[(1, parts)])
    }

    #[test]
    fn direct_splits_colors_across_packets_and_marks_the_last() {
        let (mut ctrl, handle) = open(FW_0028);
        let colors: Vec<Rgb> = (0..24).map(|i| Rgb::new(i, i + 100, i + 200)).collect();
        ctrl.set_zone_leds(1, &colors).unwrap();
        ctrl.set_zone_leds(3, &[Rgb::new(1, 2, 3)]).unwrap();
        let bytes: Vec<u8> = colors.iter().flat_map(|c| [c.r, c.g, c.b]).collect();
        assert_eq!(
            handle.recorded_writes(),
            [
                pkt(&[0x80, 0x01, 0x01, 0x02]),
                packet(65, &[(1, &[0x00, 0x07, 1, 24]), (5, &bytes[..60])]),
                packet(65, &[(1, &[0x81]), (2, &bytes[60..])]),
                pkt(&[0x80, 0x07, 3, 1, 1, 2, 3]),
            ]
        );
    }

    #[test]
    fn rgb_header_uses_its_own_static_packet() {
        let (mut ctrl, handle) = open(FW_0028);
        ctrl.set_zone_leds(4, &[Rgb::new(1, 2, 3)]).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                pkt(&[0x80, 0x01, 0x03]),
                pkt(&[0x80, 0x04, 0x05, 0x10, 0x02, 0xFF, 1, 2, 3]),
            ]
        );
    }

    #[test]
    fn effects_go_to_all_five_headers() {
        let (mut ctrl, handle) = open(FW_0028);
        let breathing = ctrl.find_mode("Breathing").unwrap();
        ctrl.set_mode(breathing, Some(Rgb::new(1, 2, 3)), Some(50))
            .unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 10);
        assert_eq!(writes[4], pkt(&[0x80, 0x01, 0x01]));
        assert_eq!(
            writes[5],
            pkt(&[0x80, 0x0B, 0x02, 0x04, 0x04, 0x10, 0x02, 127, 1, 2, 3])
        );
        assert_eq!(
            writes[9],
            pkt(&[0x80, 0x04, 0x03, 0x10, 0x02, 127, 1, 2, 3])
        );
        let rainbow = ctrl.find_mode("Rainbow").unwrap();
        ctrl.set_mode(rainbow, None, None).unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(
            writes[11],
            pkt(&[0x80, 0x0B, 0x02, 0x01, 0x09, 0x00, 0x02, 0xFF])
        );
        assert_eq!(writes[19], pkt(&[0x80, 0x04, 0x01, 0x00, 0x02, 0xFF]));
    }

    #[test]
    fn firmware_0023_uses_the_static_effect() {
        let (mut ctrl, handle) = open(FW_0023);
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3), Rgb::new(4, 5, 6)])
            .unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                pkt(&[0x80, 0x01, 0x01]),
                pkt(&[0x80, 0x0B, 0x02, 0x01, 0x0A, 0x10, 0x02, 0xFF, 1, 2, 3]),
            ]
        );
    }

    #[test]
    fn resize_sends_the_led_count() {
        let (mut ctrl, handle) = open(FW_0028);
        ctrl.resize_zone(3, 48).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [pkt(&[0x80, 0x0D, 0x02, 0x08, 48, 0x01])]
        );
        assert!(ctrl.resize_zone(3, 49).is_err());
        assert!(ctrl.resize_zone(4, 2).is_err());
    }

    #[test]
    fn unknown_firmware_and_other_products_are_refused() {
        let handle = MockHidHandle::new();
        let mut transport = MockHidTransport::new();
        let dev = device("A201804091608");
        transport.add_device(dev.clone(), handle.clone());
        assert!(CoolerMasterDriver.open(&dev, &transport).is_err());
        assert!(handle.recorded_writes().is_empty());
        for (pid, iface, page, usage, want) in [
            (0x1011, 0, 0xFF00, 1, true),
            (0x1011, 1, 0xFF00, 1, false),
            (0x1011, 0, 0x0001, 6, false),
            (0x1000, 0, 0xFF00, 1, false),
            (0x01CB, 0, 0xFF00, 1, false),
        ] {
            let dev = test_device(COOLERMASTER_VID, pid, iface, page, usage);
            assert_eq!(CoolerMasterDriver.matches(&dev), want);
        }
    }

    #[test]
    fn reacquire_sends_the_direct_mode_again() {
        let (mut ctrl, handle) = open(FW_0028);
        let colors = [Rgb::new(1, 2, 3)];
        ctrl.set_zone_leds(0, &colors).unwrap();
        ctrl.set_zone_leds(0, &colors).unwrap();
        ctrl.reacquire().unwrap();
        ctrl.set_zone_leds(0, &colors).unwrap();
        let start = pkt(&[0x80, 0x01, 0x01, 0x02]);
        let writes = handle.recorded_writes();
        let starts: Vec<bool> = writes.iter().map(|w| *w == start).collect();
        assert_eq!(starts, [true, false, false, true, false]);
    }
}
