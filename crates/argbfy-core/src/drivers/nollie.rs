//! Nollie / Prism8 USB HID ARGB controller driver (1/8/16/28/32 channel).
//!
//! Reference: OpenRGB `Controllers/NollieController/`
//! (https://gitlab.com/CalcProgrammer1/OpenRGB).
//!
//! - High-speed 16/32CH controllers use one 1025-byte report for each channel:
//!   `[0x00, hardware channel, flag, count hi, count lo, GRB...]`. The flag on
//!   hardware channels 15 and 31 ends a group and updates the LEDs.
//! - Full-speed 1/8/28CH controllers use 65-byte reports with 21 LEDs:
//!   `[0x00, packet + channel * interval, colors...]`. A report with byte 1 = 0xFF
//!   updates the LEDs.

use crate::color::Rgb;
use crate::controller::{DeviceInfo, DeviceType, Mode, Result, RgbController, Zone};
use crate::drivers::hid_common::{
    check_zone, device_info, fill, find_supported, mode_at, resize, usb, zone,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};
use std::time::Duration;

const NOLLIE_VID_1: u16 = 0x3061;
const NOLLIE_VID_2: u16 = 0x16D2;
const NOLLIE_VID_3: u16 = 0x16D5;

const HS_PACKET_LEN: usize = 1025;
const FS_PACKET_LEN: usize = 65;
const LEDS_PER_FS_PACKET: usize = 21;
const DEFAULT_LEDS: usize = 16;
/// Hardware channels that carry an end-of-group flag, with the flag value.
const GROUP_END: [(u8, u8); 2] = [(15, 1), (31, 2)];
const GROUP_END_DELAY: Duration = Duration::from_millis(8);

const fn nollie(model: &'static str, vendor_id: u16, product_id: u16) -> SupportedDevice {
    usb("Nollie", model, vendor_id, product_id)
}

const SUPPORTED: &[SupportedDevice] = &[
    nollie("Nollie 32CH", NOLLIE_VID_1, 0x4714),
    nollie("Nollie 16CH", NOLLIE_VID_1, 0x4716),
    nollie("Nollie 8CH", NOLLIE_VID_2, 0x1F01),
    nollie("Nollie 1CH", NOLLIE_VID_2, 0x1F11),
    nollie("Nollie 28 12", NOLLIE_VID_2, 0x1616),
    nollie("Nollie 28 L1", NOLLIE_VID_2, 0x1617),
    nollie("Nollie 28 L2", NOLLIE_VID_2, 0x1618),
    nollie("Nollie 32 OS2", NOLLIE_VID_3, 0x4714),
    nollie("Nollie 16 OS2", NOLLIE_VID_3, 0x4716),
    nollie("Nollie 8 OS2", NOLLIE_VID_3, 0x1F01),
    nollie("Nollie 1 OS2", NOLLIE_VID_3, 0x1F11),
    nollie("Nollie 32 OS2.1", NOLLIE_VID_3, 0x2A32),
    nollie("Nollie 16 OS2.1", NOLLIE_VID_3, 0x2A16),
    nollie("Nollie 8 OS2.1", NOLLIE_VID_3, 0x2A08),
    nollie("Prism8 8 OS2.1", NOLLIE_VID_3, 0x2C08),
    nollie("Nollie 1 OS2.1", NOLLIE_VID_3, 0x2A01),
];

/// Hardware channel for each zone of the 32-channel controllers.
const MAP_32CH: [u8; 32] = [
    5, 4, 3, 2, 1, 0, 15, 14, 26, 27, 28, 29, 30, 31, 8, 9, 19, 18, 17, 16, 7, 6, 25, 24, 23, 22,
    21, 20, 13, 12, 11, 10,
];
/// Hardware channel for each zone of the first 16-channel controller (3061:4716).
const MAP_16CH: [u8; 16] = [
    19, 18, 17, 16, 24, 25, 26, 27, 20, 21, 22, 23, 31, 30, 29, 28,
];
/// Hardware channel for each zone of the OS2 and OS2.1 16-channel controllers.
const MAP_16CH_OS2: [u8; 16] = [3, 2, 1, 0, 8, 9, 10, 11, 4, 5, 6, 7, 15, 14, 13, 12];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Protocol {
    /// One 1025-byte report for each channel. The value maps zones to channels.
    HighSpeed(&'static [u8]),
    /// 65-byte reports. `interval` is the number of packet IDs for each channel.
    FullSpeed {
        channels: usize,
        interval: usize,
        grb: bool,
    },
}

fn protocol(vendor_id: u16, product_id: u16) -> Protocol {
    let full = |channels, interval, grb| Protocol::FullSpeed {
        channels,
        interval,
        grb,
    };
    match product_id {
        0x4714 | 0x2A32 => Protocol::HighSpeed(&MAP_32CH),
        0x4716 if vendor_id == NOLLIE_VID_1 => Protocol::HighSpeed(&MAP_16CH),
        0x4716 | 0x2A16 => Protocol::HighSpeed(&MAP_16CH_OS2),
        0x1F01 | 0x2A08 | 0x2C08 => full(8, 6, true),
        0x1616 => full(1, 2, false),
        0x1617 | 0x1618 => full(8, 25, false),
        _ => full(1, 30, true),
    }
}

/// USB interface that carries the lighting reports, when the reference names one.
fn lighting_interface(product_id: u16) -> Option<i32> {
    match product_id {
        0x2A32 | 0x2A16 => Some(0),
        0x2A08 | 0x2C08 | 0x2A01 => Some(2),
        _ => None,
    }
}

pub struct NollieDriver;

impl HidDriverPlugin for NollieDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "nollie-hid",
            vendor: "Nollie",
            protocol: "USB HID (1025-byte HS / 65-byte FS Direct)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        find_supported(SUPPORTED, dev).is_some()
            && lighting_interface(dev.product_id).is_none_or(|n| dev.interface_number == n)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(NollieController::new(dev, handle)))
    }
}

pub struct NollieController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    protocol: Protocol,
    /// Last colors of each zone. A group-end flag updates all channels, so each
    /// update sends all zones.
    leds: Vec<Vec<Rgb>>,
}

fn zone_name(channels: usize, idx: usize) -> String {
    match idx {
        28.. if channels == 32 => format!("Channel EXT {}", idx - 27),
        22.. if channels == 32 => format!("Channel GPU {}", idx - 21),
        16.. if channels == 32 => format!("Channel ATX {}", idx - 15),
        _ => format!("Channel {}", idx + 1),
    }
}

impl NollieController {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Self {
        let protocol = protocol(dev.vendor_id, dev.product_id);
        let (channels, max_leds) = match protocol {
            Protocol::HighSpeed(map) => (map.len(), 256),
            Protocol::FullSpeed {
                channels, interval, ..
            } => (channels, interval * LEDS_PER_FS_PACKET),
        };
        let model = find_supported(SUPPORTED, dev).map_or("Nollie ARGB Controller", |d| d.model);
        let name = if dev.product.is_empty() {
            model.to_string()
        } else {
            dev.product.clone()
        };
        Self {
            handle,
            info: device_info(
                dev,
                "nollie-hid",
                "Nollie",
                name,
                &format!("Nollie {channels}-channel ARGB HID controller"),
                DeviceType::FanHub,
                String::new(),
            ),
            zones: (0..channels)
                .map(|idx| zone(zone_name(channels, idx), DEFAULT_LEDS, 0, max_leds))
                .collect(),
            modes: vec![Mode::direct(0), Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
            protocol,
            leds: vec![vec![Rgb::BLACK; DEFAULT_LEDS]; channels],
        }
    }

    fn store(&mut self, zone_idx: usize, colors: &[Rgb]) {
        for (dst, src) in self.leds[zone_idx].iter_mut().zip(colors) {
            *dst = *src;
        }
    }

    fn flush(&mut self) -> Result<()> {
        match self.protocol {
            Protocol::HighSpeed(map) => {
                let mut order: Vec<(u8, usize)> =
                    map.iter().enumerate().map(|(z, ch)| (*ch, z)).collect();
                order.sort_unstable();
                for (channel, zone_idx) in order {
                    self.send_high_speed(channel, zone_idx)?;
                }
                Ok(())
            }
            Protocol::FullSpeed { interval, grb, .. } => {
                for zone_idx in 0..self.leds.len() {
                    self.send_full_speed(zone_idx, interval, grb)?;
                }
                let mut update = [0u8; FS_PACKET_LEN];
                update[1] = 0xFF;
                self.handle.write(&update)?;
                Ok(())
            }
        }
    }

    fn send_high_speed(&mut self, channel: u8, zone_idx: usize) -> Result<()> {
        let flag = GROUP_END
            .iter()
            .find(|(end, _)| *end == channel)
            .map(|(_, flag)| *flag);
        let leds = &self.leds[zone_idx];
        if leds.is_empty() && flag.is_none() {
            return Ok(());
        }
        let mut pkt = vec![0u8; HS_PACKET_LEN];
        pkt[1] = channel;
        pkt[2] = flag.unwrap_or(0);
        pkt[3..5].copy_from_slice(&(leds.len() as u16).to_be_bytes());
        for (dst, c) in pkt[5..].as_chunks_mut::<3>().0.iter_mut().zip(leds) {
            dst.copy_from_slice(&[c.g, c.r, c.b]);
        }
        self.handle.write(&pkt)?;
        if flag.is_some() {
            std::thread::sleep(GROUP_END_DELAY);
        }
        Ok(())
    }

    fn send_full_speed(&mut self, zone_idx: usize, interval: usize, grb: bool) -> Result<()> {
        for (pkt_idx, chunk) in self.leds[zone_idx].chunks(LEDS_PER_FS_PACKET).enumerate() {
            let mut pkt = [0u8; FS_PACKET_LEN];
            pkt[1] = (pkt_idx + zone_idx * interval) as u8;
            for (dst, c) in pkt[2..].as_chunks_mut::<3>().0.iter_mut().zip(chunk) {
                dst.copy_from_slice(&if grb {
                    [c.g, c.r, c.b]
                } else {
                    [c.r, c.g, c.b]
                });
            }
            self.handle.write(&pkt)?;
        }
        Ok(())
    }

    /// Two models store the channel size. This tells them the new size.
    fn send_size(&mut self, zone_idx: usize, size: usize) -> Result<()> {
        let mut pkt = [0u8; FS_PACKET_LEN];
        match (self.info.vendor_id, self.info.product_id) {
            (NOLLIE_VID_1, 0x4714) if zone_idx == 26 => {
                pkt[1] = 0x80;
                pkt[2] = u8::from(size <= 20);
            }
            (NOLLIE_VID_2, 0x1F11) => {
                pkt[1..3].copy_from_slice(&[0xFE, 0x03]);
                pkt[3..5].copy_from_slice(&(size as u16).to_le_bytes());
            }
            _ => return Ok(()),
        }
        self.handle.write(&pkt)?;
        Ok(())
    }
}

impl RgbController for NollieController {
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
        self.leds[zone_idx].resize(new_size, Rgb::BLACK);
        self.send_size(zone_idx, new_size)
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        _brightness_pct: Option<u8>,
    ) -> Result<()> {
        let mode = mode_at(&self.modes, mode_idx, &self.info.name)?;
        if !mode.capabilities.per_led {
            fill(self, Rgb::BLACK)?;
        } else if let Some(color) = color {
            fill(self, color)?;
        }
        self.active_mode = mode_idx;
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        check_zone(&self.zones, zone_idx)?;
        if colors.is_empty() {
            return Ok(());
        }
        self.store(zone_idx, colors);
        self.flush()?;
        self.active_mode = 0;
        Ok(())
    }

    /// Sends the zones in one update.
    fn set_zones(&mut self, zones: &[(usize, Vec<Rgb>)]) -> Result<()> {
        for (zone_idx, _) in zones {
            check_zone(&self.zones, *zone_idx)?;
        }
        let mut stored = false;
        for (zone_idx, colors) in zones.iter().filter(|(_, c)| !c.is_empty()) {
            self.store(*zone_idx, colors);
            stored = true;
        }
        if stored {
            self.flush()?;
            self.active_mode = 0;
        }
        Ok(())
    }

    /// Sends all zones in one update.
    fn set_all_leds(&mut self, colors: &[Rgb]) -> Result<()> {
        let mut rest = colors;
        for zone_idx in 0..self.zones.len() {
            let count = self.zones[zone_idx].leds_count;
            let (now, later) = rest.split_at(count.min(rest.len()));
            rest = later;
            let mut slice = now.to_vec();
            slice.resize(count, now.last().copied().unwrap_or(Rgb::BLACK));
            self.store(zone_idx, &slice);
        }
        self.flush()?;
        self.active_mode = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Golden packets: OpenRGB NollieController.cpp, SendPacket and SendPacketFS.
    use super::*;
    use crate::drivers::hid_common::{packet, test_device};
    use crate::transport::MockHidHandle;

    fn open(vid: u16, pid: u16) -> (NollieController, MockHidHandle) {
        let handle = MockHidHandle::new();
        let dev = test_device(vid, pid, 0, 0, 0);
        let mut ctrl = NollieController::new(&dev, Box::new(handle.clone()));
        for i in 0..ctrl.zones().len() {
            ctrl.resize_zone(i, 0).unwrap();
        }
        handle.state.lock().unwrap().writes.clear();
        (ctrl, handle)
    }

    #[test]
    fn high_speed_maps_channels_and_sets_the_group_end_flag() {
        let (mut ctrl, handle) = open(0x3061, 0x4716);
        assert_eq!(ctrl.zones().len(), 16);
        ctrl.resize_zone(2, 1).unwrap();
        ctrl.set_zone_leds(2, &[Rgb::new(0x11, 0x22, 0x33)])
            .unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                packet(1025, &[(1, &[17, 0, 0, 1, 0x22, 0x11, 0x33])]),
                packet(1025, &[(1, &[31, 2, 0, 0])]),
            ]
        );
    }

    #[test]
    fn thirty_two_channels_go_out_in_hardware_order_with_two_flags() {
        let (mut ctrl, handle) = open(0x16D5, 0x2A32);
        ctrl.resize_zone(0, 256).unwrap();
        ctrl.resize_zone(1, 1).unwrap();
        ctrl.set_all_leds(&[Rgb::new(1, 2, 3); 257]).unwrap();
        let heads: Vec<Vec<u8>> = handle
            .recorded_writes()
            .iter()
            .map(|p| p[1..5].to_vec())
            .collect();
        assert_eq!(
            heads,
            [[4, 0, 0, 1], [5, 0, 1, 0], [15, 1, 0, 0], [31, 2, 0, 0]]
        );
        assert_eq!(handle.recorded_writes()[1][5..773], [2, 1, 3].repeat(256));
    }

    #[test]
    fn channel_maps_use_each_hardware_channel_once() {
        for (map, first) in [
            (&MAP_32CH[..], 0),
            (&MAP_16CH[..], 16),
            (&MAP_16CH_OS2[..], 0),
        ] {
            let mut sorted = map.to_vec();
            sorted.sort_unstable();
            let want: Vec<u8> = (first..first + map.len() as u8).collect();
            assert_eq!(sorted, want);
        }
    }

    #[test]
    fn full_speed_packet_id_uses_the_channel_interval() {
        let (mut ctrl, handle) = open(0x16D2, 0x1F01);
        assert_eq!(ctrl.zones().len(), 8);
        assert_eq!(ctrl.zones()[0].leds_max, 126);
        ctrl.resize_zone(2, 22).unwrap();
        let mut colors = vec![Rgb::new(10, 20, 30); 21];
        colors.push(Rgb::new(1, 2, 3));
        ctrl.set_zone_leds(2, &colors).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                packet(65, &[(1, &[12]), (2, &[20, 10, 30].repeat(21))]),
                packet(65, &[(1, &[13, 2, 1, 3])]),
                packet(65, &[(1, &[0xFF])]),
            ]
        );
    }

    #[test]
    fn nollie_28_uses_rgb_order_and_interval_25() {
        let (mut ctrl, handle) = open(0x16D2, 0x1617);
        assert_eq!(ctrl.zones()[0].leds_max, 525);
        ctrl.resize_zone(1, 1).unwrap();
        ctrl.set_zone_leds(1, &[Rgb::new(1, 2, 3)]).unwrap();
        assert_eq!(
            handle.recorded_writes()[0],
            packet(65, &[(1, &[25, 1, 2, 3])])
        );
        assert_eq!(open(0x16D2, 0x1616).0.zones()[0].leds_max, 42);
    }

    #[test]
    fn resize_tells_the_controllers_that_store_the_size() {
        let (mut ctrl, handle) = open(0x16D2, 0x1F11);
        ctrl.resize_zone(0, 300).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [packet(65, &[(1, &[0xFE, 0x03, 0x2C, 0x01])])]
        );
        let (mut ctrl, handle) = open(0x3061, 0x4714);
        ctrl.resize_zone(26, 21).unwrap();
        ctrl.resize_zone(26, 20).unwrap();
        ctrl.resize_zone(25, 20).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                packet(65, &[(1, &[0x80, 0])]),
                packet(65, &[(1, &[0x80, 1])])
            ]
        );
    }

    #[test]
    fn os2_1_controllers_match_only_the_lighting_interface() {
        for (pid, good, bad) in [(0x2A32, 0, 1), (0x2A08, 2, 0), (0x2A01, 2, 1)] {
            assert!(NollieDriver.matches(&test_device(0x16D5, pid, good, 0, 0)));
            assert!(!NollieDriver.matches(&test_device(0x16D5, pid, bad, 0, 0)));
        }
        assert!(NollieDriver.matches(&test_device(0x3061, 0x4714, 1, 0, 0)));
    }

    #[test]
    fn set_zones_sends_one_update_for_all_zones() {
        let (mut ctrl, handle) = open(NOLLIE_VID_1, 0x4714);
        let zones: Vec<_> = (0..ctrl.zones().len())
            .map(|z| (z, vec![Rgb::WHITE; 16]))
            .collect();
        for (z, colors) in &zones {
            ctrl.resize_zone(*z, colors.len()).unwrap();
        }
        let before = handle.recorded_writes().len();
        ctrl.set_zones(&zones).unwrap();
        let sent = handle.recorded_writes().len() - before;
        assert_eq!(sent, zones.len(), "one packet for each channel");
        assert!(ctrl.set_zones(&[(99, vec![Rgb::WHITE])]).is_err());
    }
}
