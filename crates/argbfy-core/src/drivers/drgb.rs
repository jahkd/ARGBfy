//! DRGB, DeepRGB, Airgoo, and YICO USB HID ARGB controller driver.
//!
//! The product ID selects one of four packet layouts:
//!
//! * Version 4: 1025-byte packets. A table with the LED count of each channel
//!   starts the color data.
//! * Versions 3 and 1: one 65-byte count packet, then color packets with 21 LEDs.
//! * Version 2: color packets with 20 LEDs and a channel number.
//!
//! The devices have no identification command. After the first frame the driver
//! sends a keepalive packet when no frame occurs for 500 ms.

use crate::color::Rgb;
use crate::controller::{ControllerError, DeviceType, Mode, Result, RgbController, Zone, ZoneType};
use crate::drivers::peripheral::{device_info, PeripheralController, Protocol};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};
use std::time::Duration;

const DRGB_V4_VID: u16 = 0x2486;
const DRGB_V23_VID: u16 = 0x2023;
const YICO_VID: u16 = 0x1368;

const DEFAULT_LEDS: usize = 16;
/// Length of the version 4 table: two bytes for each of 36 channels.
const V4_TABLE_LEN: usize = 72;
const V4_FIRST_LEDS: usize = 316;
const V4_NEXT_LEDS: usize = 340;
const V4_MAX_LEDS: usize = 8192;
const V3_MAX_LEDS: usize = 1800;

struct Model {
    vid: u16,
    pid: u16,
    name: &'static str,
    channels: usize,
    max_leds: usize,
    version: u8,
}

const fn m(
    vid: u16,
    pid: u16,
    name: &'static str,
    channels: usize,
    max_leds: usize,
    version: u8,
) -> Model {
    Model {
        vid,
        pid,
        name,
        channels,
        max_leds,
        version,
    }
}

#[rustfmt::skip]
const MODELS: &[Model] = &[
    m(DRGB_V4_VID, 0x3608, "DeepRGB LED V4", 8, 512, 4),
    m(DRGB_V4_VID, 0x3616, "DeepRGB ULTRA V4F", 16, 256, 4),
    m(DRGB_V4_VID, 0x3628, "DeepRGB CORE V4F", 32, 256, 4),
    m(DRGB_V4_VID, 0x3636, "DeepRGB SIG V4F", 36, 256, 4),
    m(DRGB_V4_VID, 0x3204, "Airgoo AG-DRGB04", 4, 256, 4),
    m(DRGB_V4_VID, 0x3216, "Airgoo AG-DRGB16", 16, 256, 4),
    m(DRGB_V4_VID, 0x3F08, "Airgoo AG-DRGB08", 8, 256, 4),
    m(DRGB_V4_VID, 0x3F16, "Airgoo AG-F8-DRGB08", 8, 256, 4),
    m(DRGB_V4_VID, 0x3F28, "Airgoo AG-F12-DRGB16", 16, 256, 4),
    m(DRGB_V4_VID, 0x3208, "DeepRGB L8 V5", 8, 512, 4),
    m(DRGB_V4_VID, 0x3215, "DeepRGB U16 V5", 16, 256, 4),
    m(DRGB_V4_VID, 0x3217, "DeepRGB U16 V5F", 16, 256, 4),
    m(DRGB_V4_VID, 0x3228, "DeepRGB C16 V5", 32, 256, 4),
    m(DRGB_V4_VID, 0x3229, "DeepRGB C16 V5F", 32, 256, 4),
    m(DRGB_V4_VID, 0x3232, "DeepRGB S16 V5F", 32, 256, 4),
    m(DRGB_V4_VID, 0x1616, "YICO 16 ELITE", 16, 256, 4),
    m(DRGB_V23_VID, 0x1209, "DeepRGB LED V3", 8, 256, 3),
    m(DRGB_V23_VID, 0x1221, "DeepRGB Ultra V3", 16, 256, 3),
    m(DRGB_V23_VID, 0x1226, "DeepRGB CORE V3", 30, 256, 3),
    m(YICO_VID, 0x6077, "YICO 8 ELITE", 8, 256, 3),
    m(YICO_VID, 0x6078, "YICO 08 ELITE (0x6078)", 8, 256, 3),
    m(YICO_VID, 0x6079, "YICO 08 ELITE (0x6079)", 8, 132, 3),
    m(DRGB_V23_VID, 0x1208, "DeepRGB LED Controller", 8, 256, 2),
    m(DRGB_V23_VID, 0x1220, "DeepRGB ULTRA", 16, 256, 2),
    m(DRGB_V23_VID, 0x1210, "DeepRGB SIG AB", 16, 256, 2),
    m(DRGB_V23_VID, 0x1211, "DeepRGB SIG CD", 6, 256, 2),
    m(DRGB_V23_VID, 0x1215, "DeepRGB Strimer Controller", 6, 256, 2),
    m(DRGB_V23_VID, 0x1408, "DeepRGB E8 F", 8, 132, 1),
    m(DRGB_V23_VID, 0x1407, "DeepRGB E8", 8, 132, 1),
    m(DRGB_V23_VID, 0x1416, "DeepRGB E16", 16, 132, 1),
    m(DRGB_V23_VID, 0x1410, "NEEDMAX 10 ELITE", 10, 132, 1),
    m(DRGB_V23_VID, 0x1412, "JPU ELITE", 12, 60, 1),
    m(DRGB_V23_VID, 0x1614, "YICO 14 LCD", 14, 132, 1),
];

fn find_model(dev: &HidDeviceInfo) -> Option<&'static Model> {
    MODELS
        .iter()
        .find(|m| m.vid == dev.vendor_id && m.pid == dev.product_id)
}

pub struct DrgbDriver;

impl HidDriverPlugin for DrgbDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "drgb-hid",
            vendor: "DRGB",
            protocol: "USB HID (DeepRGB / Airgoo / YICO ARGB)",
            devices: MODELS
                .iter()
                .map(|m| SupportedDevice {
                    vendor: "DRGB",
                    model: m.name,
                    vendor_id: m.vid,
                    product_id: m.pid,
                })
                .collect(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        find_model(dev).is_some()
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let model = find_model(dev).ok_or_else(|| {
            ControllerError::Protocol(format!("unknown DRGB product {:04x}", dev.product_id))
        })?;
        let handle = transport.open_path(&dev.path)?;
        let zones: Vec<Zone> = (1..=model.channels)
            .map(|i| Zone {
                name: format!("Channel {i}"),
                zone_type: ZoneType::Linear,
                leds_count: DEFAULT_LEDS,
                leds_min: 0,
                leds_max: model.max_leds,
            })
            .collect();
        let info = device_info(
            "drgb-hid",
            "DRGB",
            if dev.product.is_empty() {
                model.name
            } else {
                &dev.product
            },
            &format!("DRGB {}-channel ARGB HID controller", model.channels),
            DeviceType::FanHub,
            dev,
        );
        let protocol = DrgbProtocol {
            handle,
            version: model.version,
            counts: vec![DEFAULT_LEDS; model.channels],
        };
        let modes = vec![Mode::direct(0), Mode::hardware_effect("Off", 1, false)];
        Ok(Box::new(
            PeripheralController::new(info, zones, modes, Box::new(protocol))
                .with_keepalive(Duration::from_millis(500)),
        ))
    }
}

struct DrgbProtocol {
    handle: Box<dyn HidDeviceHandle>,
    version: u8,
    /// LED count of each channel.
    counts: Vec<usize>,
}

impl DrgbProtocol {
    /// Write a 65-byte packet that starts with report ID 0.
    fn write_short(&mut self, data: &[&[u8]]) -> Result<()> {
        let mut packet = [0u8; 65];
        let bytes = data.iter().flat_map(|part| part.iter());
        for (dst, src) in packet[1..].iter_mut().zip(bytes) {
            *dst = *src;
        }
        self.handle.write(&packet).map(|_| ())
    }

    /// LED count of each channel as big-endian 16-bit values.
    fn count_table(&self) -> Vec<u8> {
        self.counts
            .iter()
            .flat_map(|&n| (n as u16).to_be_bytes())
            .collect()
    }

    fn write_v4(&mut self, colors: &[Rgb]) -> Result<()> {
        let mut data = self.count_table();
        data.resize(V4_TABLE_LEN, 0);
        data.extend(rgb(colors));
        let packets = data.len().div_ceil(1020);
        let mut leds_left = colors.len();
        for (i, chunk) in data.chunks(1020).enumerate() {
            let capacity = if i == 0 { V4_FIRST_LEDS } else { V4_NEXT_LEDS };
            let leds = leds_left.min(capacity);
            leds_left -= leds;
            let mut packet = vec![0u8; 1025];
            packet[1] = i as u8 + 100;
            packet[2] = packets as u8 + 99;
            packet[3..5].copy_from_slice(&(leds as u16).to_be_bytes());
            packet[5..5 + chunk.len()].copy_from_slice(chunk);
            self.handle.write(&packet)?;
        }
        Ok(())
    }

    /// Versions 3 and 1 have the same layout with different command numbers.
    fn write_v3(&mut self, colors: &[Rgb], count: u8, first: u8, last: u8) -> Result<()> {
        let table = self.count_table();
        self.write_short(&[&[count, 0xBB], &table])?;
        let data: Vec<u8> = rgb(colors).collect();
        let packets = data.len().div_ceil(63);
        for (i, chunk) in data.chunks(63).enumerate() {
            let base = if i + 1 == packets { last } else { first };
            self.write_short(&[&[base.wrapping_add(i as u8)], chunk])?;
        }
        Ok(())
    }

    fn write_v2(&mut self, colors: &[Rgb]) -> Result<()> {
        let mut rest = colors;
        for channel in 0..self.counts.len() {
            let (leds, tail) = rest.split_at(self.counts[channel].min(rest.len()));
            rest = tail;
            let data: Vec<u8> = rgb(leds).collect();
            let packets = data.len().div_ceil(60) as u8;
            for (i, chunk) in data.chunks(60).enumerate() {
                self.write_short(&[&[i as u8 + 1, packets, channel as u8, 0xBB], chunk])?;
            }
        }
        Ok(())
    }
}

fn rgb(colors: &[Rgb]) -> impl Iterator<Item = u8> + '_ {
    colors.iter().flat_map(|c| [c.r, c.g, c.b])
}

impl Protocol for DrgbProtocol {
    fn write_frame(&mut self, colors: &[Rgb]) -> Result<()> {
        let max = match self.version {
            4 => V4_MAX_LEDS,
            2 => usize::MAX,
            _ => V3_MAX_LEDS,
        };
        if colors.len() > max {
            return Err(ControllerError::Protocol(format!(
                "the controller accepts {max} LEDs on all channels, not {}. Set smaller zone sizes",
                colors.len()
            )));
        }
        match self.version {
            4 => self.write_v4(colors),
            3 => self.write_v3(colors, 0x60, 0x64, 0x64 + 100),
            2 => self.write_v2(colors),
            _ => self.write_v3(colors, 0x46, 0x47, 0x47 + 92),
        }
    }

    fn set_effect(&mut self, _mode: &Mode, _color: Rgb, _brightness: u8) -> Result<()> {
        // The only effect is "Off". The hardware has no command for it.
        let total = self.counts.iter().sum();
        self.write_frame(&vec![Rgb::BLACK; total])
    }

    fn sizes_changed(&mut self, zones: &[Zone]) -> Result<()> {
        self.counts = zones.iter().map(|z| z.leds_count).collect();
        Ok(())
    }

    fn keepalive(&mut self) -> Result<()> {
        self.write_short(&[&[0x65]])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::peripheral::test_util::{hid_info, padded};
    use crate::transport::{MockHidHandle, MockHidTransport};

    const C: Rgb = Rgb::new(1, 2, 3);

    fn open(vid: u16, pid: u16, sizes: &[usize]) -> (Box<dyn RgbController>, MockHidHandle) {
        let dev = hid_info("/dev/hidraw1", (vid, pid), 0, 0, 0);
        let handle = MockHidHandle::new();
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle.clone());
        let mut ctrl = DrgbDriver.open(&dev, &tr).unwrap();
        for zone in 0..ctrl.zones().len() {
            let size = sizes.get(zone).copied().unwrap_or(0);
            ctrl.resize_zone(zone, size).unwrap();
        }
        assert!(handle.recorded_writes().is_empty());
        (ctrl, handle)
    }

    fn packet(head: &[u8], leds: usize, len: usize) -> Vec<u8> {
        let mut p = head.to_vec();
        p.extend([1, 2, 3].repeat(leds));
        padded(&p, len)
    }

    #[test]
    fn v4_single_packet_has_a_channel_table() {
        let (mut ctrl, handle) = open(0x2486, 0x3204, &[2, 0, 1]);
        ctrl.set_all_leds(&[C; 3]).unwrap();
        let mut head = vec![0, 100, 100, 0, 3, 0, 2, 0, 0, 0, 1];
        head.resize(5 + 72, 0);
        assert_eq!(handle.recorded_writes(), [packet(&head, 3, 1025)]);
    }

    #[test]
    fn v4_long_frame_uses_more_packets() {
        // 700 LEDs: 316 in the first packet, 340 in the second, 44 in the third.
        let (mut ctrl, handle) = open(0x2486, 0x3608, &[512, 188]);
        ctrl.set_all_leds(&[C; 700]).unwrap();
        let mut head = vec![0, 100, 102, 1, 60, 2, 0, 0, 188];
        head.resize(5 + 72, 0);
        assert_eq!(
            handle.recorded_writes(),
            [
                packet(&head, 316, 1025),
                packet(&[0, 101, 102, 1, 84], 340, 1025),
                packet(&[0, 102, 102, 0, 44], 44, 1025),
            ]
        );
    }

    #[test]
    fn v3_sends_a_count_packet_first() {
        let (mut ctrl, handle) = open(0x2023, 0x1209, &[21, 256]);
        ctrl.set_all_leds(&[C; 277]).unwrap();
        let w = handle.recorded_writes();
        assert_eq!(w.len(), 15);
        assert_eq!(w[0], padded(&[0, 0x60, 0xBB, 0, 21, 1, 0], 65));
        assert_eq!(w[1], packet(&[0, 0x64], 21, 65));
        assert_eq!(w[13], packet(&[0, 0x64 + 12], 21, 65));
        assert_eq!(w[14], packet(&[0, 0x64 + 100 + 13], 4, 65));
    }

    #[test]
    fn v1_uses_other_command_numbers() {
        let (mut ctrl, handle) = open(0x2023, 0x1412, &[22]);
        ctrl.set_all_leds(&[C; 22]).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                padded(&[0, 0x46, 0xBB, 0, 22], 65),
                packet(&[0, 0x47], 21, 65),
                packet(&[0, 0x47 + 92 + 1], 1, 65),
            ]
        );
    }

    #[test]
    fn v2_sends_packets_for_each_channel() {
        let (mut ctrl, handle) = open(0x2023, 0x1208, &[21, 0, 1]);
        ctrl.set_all_leds(&[C; 22]).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                packet(&[0, 1, 2, 0, 0xBB], 20, 65),
                packet(&[0, 2, 2, 0, 0xBB], 1, 65),
                packet(&[0, 1, 1, 2, 0xBB], 1, 65),
            ]
        );
    }

    #[test]
    fn zone_write_keeps_the_size_and_the_other_channels() {
        let (mut ctrl, handle) = open(0x2023, 0x1209, &[2, 1]);
        ctrl.set_zone_leds(1, &[C]).unwrap();
        ctrl.set_zone_leds(0, &[C; 1]).unwrap();
        assert_eq!(ctrl.zones()[0].leds_count, 2);
        let w = handle.recorded_writes();
        let expected = [0, 0x64 + 100, 1, 2, 3, 0, 0, 0, 1, 2, 3];
        assert_eq!(*w.last().unwrap(), padded(&expected, 65));
    }

    #[test]
    fn keepalive_follows_the_last_frame() {
        let (mut ctrl, handle) = open(0x2486, 0x3204, &[1]);
        std::thread::sleep(Duration::from_millis(600));
        assert!(handle.recorded_writes().is_empty());
        ctrl.set_all_leds(&[C]).unwrap();
        std::thread::sleep(Duration::from_millis(900));
        assert_eq!(handle.recorded_writes()[1], padded(&[0, 0x65], 65));
    }

    #[test]
    fn total_led_limit_is_enforced() {
        let (mut ctrl, handle) = open(0x2023, 0x1221, &[256, 256, 256, 256, 256, 256, 256, 9]);
        assert!(ctrl.set_all_leds(&[C]).is_err());
        assert!(handle.recorded_writes().is_empty());
        ctrl.resize_zone(7, 8).unwrap();
        ctrl.set_all_leds(&[C]).unwrap();
        // One count packet and 86 color packets. The last number is 285 - 256.
        let w = handle.recorded_writes();
        assert_eq!(w.len(), 87);
        assert_eq!(w[86][1], 29);
    }
}
