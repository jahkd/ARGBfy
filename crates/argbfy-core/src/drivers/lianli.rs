//! Lian Li Uni Hub (SL, AL, SL Infinity, SL V2, AL V2) USB HID driver.
//!
//! Reference: OpenRGB `Controllers/LianLiController/LianLiUniHubSLController/`,
//! `LianLiUniHubALController/`, `LianLiUniHubSLV2Controller/`, and
//! `LianLiUniHubSLInfinityController/` (https://gitlab.com/CalcProgrammer1/OpenRGB).
//!
//! The Strimer L-Connect and the GA II Trinity use other protocols. This driver
//! does not claim them.

use crate::color::Rgb;
use crate::controller::{DeviceInfo, DeviceType, Mode, Result, RgbController, Zone};
use crate::drivers::hid_common::{
    check_zone, device_info, dimmable_effect, fill, find_supported, mode_at, not_identified,
    resize, usage_is, usb, zone, DEFAULT_EFFECT_COLOR,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};
use std::time::Duration;

pub const LIANLI_VID: u16 = 0x0CF2;
const REPORT_ID: u8 = 0xE0;
const WRITE_DELAY: Duration = Duration::from_millis(5);

const MODE_STATIC: u8 = 0x01;
const MODE_BREATHING: u8 = 0x02;
const SPEED_SLOWEST: u8 = 0x02;
const SPEED_MEDIUM: u8 = 0x00;
/// Brightness codes for 0%, 25%, 50%, 75%, and 100%.
const BRIGHTNESS: [u8; 5] = [0x08, 0x03, 0x02, 0x01, 0x00];
const BRIGHTNESS_FULL: u8 = 0x00;

const fn lianli(model: &'static str, product_id: u16) -> SupportedDevice {
    usb("Lian Li", model, LIANLI_VID, product_id)
}

const SUPPORTED: &[SupportedDevice] = &[
    lianli("Uni Hub - SL", 0xA100),
    lianli("Uni Hub - AL", 0xA101),
    lianli("Uni Hub - SL Infinity", 0xA102),
    lianli("Uni Hub - SL V2", 0xA103),
    lianli("Uni Hub - AL V2", 0xA104),
    lianli("Uni Hub - SL V2 v0.5", 0xA105),
];

pub struct LianLiDriver;

impl HidDriverPlugin for LianLiDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "lianli-uni-hub",
            vendor: "Lian Li",
            protocol: "Lian Li Uni Hub RBG HID reports (0xE0)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        find_supported(SUPPORTED, dev).is_some()
            && dev.interface_number == 1
            && usage_is(dev, 0xFF72, 0xA1)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        check_firmware(dev)?;
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(LianLiController::new(dev, handle)?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Sl,
    Al,
    SlV2,
    SlInfinity,
}

impl Family {
    fn of(product_id: u16) -> Self {
        match product_id {
            0xA100 => Self::Sl,
            0xA101 => Self::Al,
            0xA102 => Self::SlInfinity,
            _ => Self::SlV2,
        }
    }

    fn channels(self) -> usize {
        if self == Self::SlInfinity {
            8
        } else {
            4
        }
    }

    fn leds_per_fan(self) -> usize {
        if self == Self::Al {
            20
        } else {
            16
        }
    }

    fn max_leds(self) -> usize {
        match self {
            Self::Sl => 64,
            Self::Al => 80,
            Self::SlV2 | Self::SlInfinity => 96,
        }
    }

    /// Reduces a color to the limit that the manufacturer sets for the LEDs.
    fn limit(self, color: Rgb) -> Rgb {
        match self {
            Self::Sl => color,
            Self::Al => {
                if color.r == color.g && color.g == color.b && color.r > 153 {
                    Rgb::new(153, 153, 153)
                } else {
                    color
                }
            }
            Self::SlV2 | Self::SlInfinity => {
                let sum = u32::from(color.r) + u32::from(color.g) + u32::from(color.b);
                if sum <= 460 {
                    return color;
                }
                let scale = |v: u8| (u32::from(v) * 460 / sum) as u8;
                Rgb::new(scale(color.r), scale(color.g), scale(color.b))
            }
        }
    }
}

/// Firmware version from the product string, for example
/// `LianLi-UNI FAN-SL-v1.8`.
fn firmware_version(product: &str) -> &str {
    product.rsplit('-').next().unwrap_or_default().trim_end()
}

/// The first SL and AL hubs have firmware versions that use USB control
/// transfers. Only the versions below use HID reports.
fn check_firmware(dev: &HidDeviceInfo) -> Result<()> {
    let version = firmware_version(&dev.product);
    let supported = match dev.product_id {
        0xA100 => version == "v1.8",
        0xA101 => version.starts_with("v1.7"),
        _ => true,
    };
    if supported {
        Ok(())
    } else {
        Err(not_identified(
            "Lian Li Uni Hub",
            &format!("firmware '{version}' does not use HID reports"),
        ))
    }
}

pub struct LianLiController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    family: Family,
    /// The SL hub gets the fan counts one time, before the first colors.
    fans_sent: bool,
}

impl LianLiController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Result<Self> {
        check_firmware(dev)?;
        let model = find_supported(SUPPORTED, dev).map_or("Uni Hub", |d| d.model);
        let family = Family::of(dev.product_id);
        let default_leds = 4 * family.leds_per_fan();
        let (rainbow, morph) = if family == Family::Al {
            (0x28, 0x35)
        } else {
            (0x05, 0x04)
        };
        Ok(Self {
            handle,
            info: device_info(
                dev,
                "lianli-uni-hub",
                "Lian Li",
                format!("Lian Li {model}"),
                "Lian Li Uni Hub USB ARGB Fan Controller",
                DeviceType::FanHub,
                firmware_version(&dev.product).to_string(),
            ),
            zones: (1..=family.channels())
                .map(|ch| zone(format!("Channel {ch}"), default_leds, 0, family.max_leds()))
                .collect(),
            modes: vec![
                Mode::direct(0x100),
                dimmable_effect("Static", u16::from(MODE_STATIC), true),
                dimmable_effect("Breathing", u16::from(MODE_BREATHING), true),
                dimmable_effect("Rainbow", rainbow, false),
                dimmable_effect("Rainbow Morph", morph, false),
            ],
            active_mode: 0,
            family,
            fans_sent: false,
        })
    }

    fn send(&mut self, len: usize, parts: &[u8]) -> Result<()> {
        let mut pkt = vec![0u8; len];
        pkt[0] = REPORT_ID;
        pkt[1..1 + parts.len()].copy_from_slice(parts);
        self.handle.write(&pkt)?;
        std::thread::sleep(WRITE_DELAY);
        Ok(())
    }

    fn fans(&self, zone_idx: usize) -> u8 {
        self.zones[zone_idx]
            .leds_count
            .div_ceil(self.family.leds_per_fan()) as u8
    }

    /// Sends the start action, the colors, and the commit for one channel.
    ///
    /// `commit` is effect, speed, direction, brightness.
    fn send_channel(&mut self, zone_idx: usize, colors: &[Rgb], commit: [u8; 4]) -> Result<()> {
        let ch = zone_idx as u8;
        let fans = self.fans(zone_idx);
        let family = self.family;
        let rbg = |leds: &mut dyn Iterator<Item = &Rgb>| -> Vec<u8> {
            leds.flat_map(|c| {
                let c = family.limit(*c);
                [c.r, c.b, c.g]
            })
            .collect()
        };
        match family {
            Family::Sl => {
                if !self.fans_sent {
                    for z in 0..self.zones.len() {
                        self.send(11, &[0x10, 0x32, 0x10 * z as u8 + self.fans(z)])?;
                    }
                    self.send(11, &[0x10, 0x34])?;
                    self.fans_sent = true;
                }
                let mut data = vec![0x30 + ch];
                data.extend(rbg(&mut colors.iter()));
                self.send(194, &data)?;
                self.send_commit(11, 0x10 + ch, commit)
            }
            Family::SlV2 | Family::SlInfinity => {
                let (short, start) = if family == Family::SlV2 {
                    (353, [0x10, 0x60, (ch << 4) + fans, 0])
                } else {
                    // Each fan group uses two channels. The reference always sends 4 fans.
                    (65, [0x10, 0x60, 1 + ch / 2, 4])
                };
                self.send(short, &start)?;
                let mut data = vec![0x30 + ch];
                data.extend(rbg(&mut colors.iter()));
                self.send(353, &data)?;
                self.send_commit(short, 0x10 + ch, commit)
            }
            Family::Al => {
                // A fan has 8 center LEDs, then 12 edge LEDs. The effects without
                // colors only use the center channel.
                let parts = if colors.is_empty() { 1 } else { 2 };
                for edge in 0..parts {
                    let mut leds = colors
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| (i % 20 >= 8) == (edge == 1))
                        .map(|(_, c)| c);
                    let mut data = vec![0x30 + edge + ch * 2];
                    data.extend(rbg(&mut leds));
                    self.send(65, &[0x10, 0x40, ch + 1, fans])?;
                    self.send(146, &data)?;
                    self.send_commit(65, 0x10 + edge + ch * 2, commit)?;
                }
                Ok(())
            }
        }
    }

    fn send_commit(&mut self, len: usize, target: u8, commit: [u8; 4]) -> Result<()> {
        let [effect, speed, direction, brightness] = commit;
        self.send(len, &[target, effect, speed, direction, brightness])
    }
}

impl RgbController for LianLiController {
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
        self.fans_sent = false;
        Ok(())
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
        let pct = usize::from(brightness_pct.unwrap_or(100).min(100));
        let brightness = BRIGHTNESS[(pct * 4 + 50) / 100];
        // Static and Breathing need colors for all LEDs that a channel can have.
        let colors = if mode.capabilities.mode_specific_color {
            vec![color.unwrap_or(DEFAULT_EFFECT_COLOR); self.family.max_leds()]
        } else {
            Vec::new()
        };
        for zone_idx in 0..self.zones.len() {
            if self.zones[zone_idx].leds_count > 0 {
                let commit = [mode.value as u8, SPEED_MEDIUM, 0, brightness];
                self.send_channel(zone_idx, &colors, commit)?;
            }
        }
        self.active_mode = mode_idx;
        Ok(())
    }

    fn reacquire(&mut self) -> Result<()> {
        self.fans_sent = false;
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        check_zone(&self.zones, zone_idx)?;
        let count = self.zones[zone_idx].leds_count.min(colors.len());
        if count == 0 {
            return Ok(());
        }
        let commit = [MODE_STATIC, SPEED_SLOWEST, 0, BRIGHTNESS_FULL];
        self.send_channel(zone_idx, &colors[..count], commit)?;
        self.active_mode = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Golden packets: OpenRGB LianLiUniHubSLController.cpp,
    // LianLiUniHubALController.cpp, LianLiUniHubSLV2Controller.cpp, and
    // LianLiUniHubSLInfinityController.cpp.
    use super::*;
    use crate::drivers::hid_common::{packet, test_device};
    use crate::transport::MockHidHandle;

    fn device(pid: u16, product: &str) -> HidDeviceInfo {
        let mut dev = test_device(LIANLI_VID, pid, 1, 0xFF72, 0xA1);
        dev.product = product.into();
        dev
    }

    fn open(pid: u16, product: &str) -> (LianLiController, MockHidHandle) {
        let handle = MockHidHandle::new();
        let dev = device(pid, product);
        assert!(LianLiDriver.matches(&dev));
        let ctrl = LianLiController::new(&dev, Box::new(handle.clone())).unwrap();
        (ctrl, handle)
    }

    #[test]
    fn sl_sends_fan_counts_once_then_color_and_commit() {
        let (mut ctrl, handle) = open(0xA100, "LianLi-UNI FAN-SL-v1.8 ");
        ctrl.resize_zone(1, 17).unwrap();
        ctrl.set_zone_leds(1, &[Rgb::new(0x11, 0x22, 0x33); 17])
            .unwrap();
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3)]).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                packet(11, &[(0, &[0xE0, 0x10, 0x32, 0x04])]),
                packet(11, &[(0, &[0xE0, 0x10, 0x32, 0x12])]),
                packet(11, &[(0, &[0xE0, 0x10, 0x32, 0x24])]),
                packet(11, &[(0, &[0xE0, 0x10, 0x32, 0x34])]),
                packet(11, &[(0, &[0xE0, 0x10, 0x34])]),
                packet(
                    194,
                    &[(0, &[0xE0, 0x31]), (2, &[0x11, 0x33, 0x22].repeat(17))]
                ),
                packet(11, &[(0, &[0xE0, 0x11, 0x01, 0x02, 0x00, 0x00])]),
                packet(194, &[(0, &[0xE0, 0x30, 1, 3, 2])]),
                packet(11, &[(0, &[0xE0, 0x10, 0x01, 0x02, 0x00, 0x00])]),
            ]
        );
    }

    #[test]
    fn sl_v2_sends_one_full_report_for_more_than_20_leds() {
        let (mut ctrl, handle) = open(0xA103, "");
        ctrl.resize_zone(2, 96).unwrap();
        ctrl.set_zone_leds(2, &[Rgb::new(1, 2, 3); 96]).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                packet(353, &[(0, &[0xE0, 0x10, 0x60, 0x26])]),
                packet(353, &[(0, &[0xE0, 0x32]), (2, &[1, 3, 2].repeat(96))]),
                packet(353, &[(0, &[0xE0, 0x12, 0x01, 0x02, 0x00, 0x00])]),
            ]
        );
    }

    #[test]
    fn brightness_steps_match_the_reference_codes() {
        for (pct, code) in [(0, 0x08), (25, 0x03), (50, 0x02), (75, 0x01), (100, 0x00)] {
            let (mut ctrl, handle) = open(0xA104, "");
            let breathing = ctrl.find_mode("Breathing").unwrap();
            ctrl.set_mode(breathing, Some(Rgb::new(1, 2, 3)), Some(pct))
                .unwrap();
            let writes = handle.recorded_writes();
            assert_eq!(writes.len(), 12);
            assert_eq!(writes[4][2..290], [1, 3, 2].repeat(96));
            assert_eq!(
                writes[5],
                packet(353, &[(0, &[0xE0, 0x11, 0x02, 0x00, 0x00, code])])
            );
        }
    }

    #[test]
    fn sl_infinity_has_eight_channels_in_four_groups() {
        let (mut ctrl, handle) = open(0xA102, "");
        assert_eq!(ctrl.zones().len(), 8);
        ctrl.set_zone_leds(5, &[Rgb::new(0x11, 0x22, 0x33)])
            .unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                packet(65, &[(0, &[0xE0, 0x10, 0x60, 0x03, 0x04])]),
                packet(353, &[(0, &[0xE0, 0x35, 0x11, 0x33, 0x22])]),
                packet(65, &[(0, &[0xE0, 0x15, 0x01, 0x02, 0x00, 0x00])]),
            ]
        );
    }

    #[test]
    fn al_splits_center_and_edge_leds() {
        let (mut ctrl, handle) = open(0xA101, "LianLi-UNI FAN-AL-v1.7");
        ctrl.resize_zone(1, 40).unwrap();
        let mut colors = [vec![Rgb::new(1, 2, 3); 8], vec![Rgb::new(4, 5, 6); 12]].concat();
        colors.extend(colors.clone());
        ctrl.set_zone_leds(1, &colors).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                packet(65, &[(0, &[0xE0, 0x10, 0x40, 0x02, 0x02])]),
                packet(146, &[(0, &[0xE0, 0x32]), (2, &[1, 3, 2].repeat(16))]),
                packet(65, &[(0, &[0xE0, 0x12, 0x01, 0x02, 0x00, 0x00])]),
                packet(65, &[(0, &[0xE0, 0x10, 0x40, 0x02, 0x02])]),
                packet(146, &[(0, &[0xE0, 0x33]), (2, &[4, 6, 5].repeat(24))]),
                packet(65, &[(0, &[0xE0, 0x13, 0x01, 0x02, 0x00, 0x00])]),
            ]
        );
    }

    #[test]
    fn color_limits_follow_the_reference() {
        assert_eq!(Family::Al.limit(Rgb::WHITE), Rgb::new(153, 153, 153));
        assert_eq!(Family::Al.limit(Rgb::new(255, 0, 0)), Rgb::new(255, 0, 0));
        assert_eq!(Family::SlV2.limit(Rgb::WHITE), Rgb::new(153, 153, 153));
        assert_eq!(
            Family::SlInfinity.limit(Rgb::new(255, 205, 0)),
            Rgb::new(255, 205, 0)
        );
        assert_eq!(Family::Sl.limit(Rgb::WHITE), Rgb::WHITE);
    }

    #[test]
    fn unknown_firmware_and_other_interfaces_are_refused() {
        for (pid, product) in [
            (0xA100, "LianLi-UNI FAN-SL-v1.4"),
            (0xA101, "LianLi-UNI FAN-AL-v1.0"),
            (0xA100, ""),
        ] {
            let handle = MockHidHandle::new();
            let dev = device(pid, product);
            assert!(LianLiController::new(&dev, Box::new(handle.clone())).is_err());
            assert!(handle.recorded_writes().is_empty());
        }
        assert!(!LianLiDriver.matches(&test_device(LIANLI_VID, 0xA103, 0, 0xFF72, 0xA1)));
        assert!(!LianLiDriver.matches(&test_device(LIANLI_VID, 0xA103, 1, 0x0001, 0x06)));
        assert!(!LianLiDriver.matches(&test_device(LIANLI_VID, 0xA200, 1, 0xFF72, 0xA1)));
        assert!(!LianLiDriver.matches(&test_device(0x0416, 0x7373, 2, 0, 0)));
    }

    #[test]
    fn reacquire_sends_the_fan_counts_again() {
        let (mut ctrl, handle) = open(0xA100, "LianLi-UNI FAN-SL-v1.8 ");
        use crate::drivers::peripheral::test_util::assert_reacquire_sends_the_mode_again;
        assert_reacquire_sends_the_mode_again(&mut ctrl, &|| handle.recorded_writes());
    }
}
