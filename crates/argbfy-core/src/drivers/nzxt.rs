//! NZXT Hue 2, Smart Device V2, RGB & Fan Controller, and Kraken X3 / 2024 Elite
//! USB HID driver.
//!
//! Reference: OpenRGB `Controllers/NZXTHue2Controller/`
//! (https://gitlab.com/CalcProgrammer1/OpenRGB).
//!
//! The Kraken 2024 Plus (1E71:3014) uses 512-byte reports with other commands.
//! This driver does not claim it.

use crate::color::Rgb;
use crate::controller::{DeviceInfo, DeviceType, Mode, Result, RgbController, Zone};
use crate::drivers::hid_common::{
    check_zone, device_info, drain_input, fill, find_supported, mode_at, not_identified, resize,
    usb, zone, DEFAULT_EFFECT_COLOR,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const NZXT_VID: u16 = 0x1E71;
const PACKET_LEN: usize = 64;
const LEDS_PER_GROUP: usize = 20;
const MAX_LEDS: usize = 40;
const REPLY_TIMEOUT_MS: i32 = 1000;
const REPLY_ATTEMPTS: usize = 10;

const fn nzxt(model: &'static str, product_id: u16) -> SupportedDevice {
    usb("NZXT", model, NZXT_VID, product_id)
}

const SUPPORTED: &[SupportedDevice] = &[
    nzxt("Hue 2", 0x2001),
    nzxt("Hue 2 Ambient", 0x2002),
    nzxt("Hue 2 Motherboard (0x2005)", 0x2005),
    nzxt("Smart Device V2 (0x2006)", 0x2006),
    nzxt("Kraken X3 Series", 0x2007),
    nzxt("RGB & Fan Controller (0x2009)", 0x2009),
    nzxt("Hue 2 Motherboard", 0x200B),
    nzxt("Smart Device V2 (0x200D)", 0x200D),
    nzxt("RGB & Fan Controller (0x200E)", 0x200E),
    nzxt("Smart Device V2 (0x200F)", 0x200F),
    nzxt("RGB & Fan Controller (0x2010)", 0x2010),
    nzxt("RGB & Fan Controller (0x2011)", 0x2011),
    nzxt("RGB Controller (0x2012)", 0x2012),
    nzxt("Kraken X3 Series RGB", 0x2014),
    nzxt("RGB & Fan Controller (0x2019)", 0x2019),
    nzxt("B650E Motherboard", 0x201B),
    nzxt("RGB & Fan Controller (0x201F)", 0x201F),
    nzxt("RGB & Fan Controller (0x2020)", 0x2020),
    nzxt("RGB Controller (0x2021)", 0x2021),
    nzxt("RGB & Fan Controller 2024", 0x2022),
    nzxt("Kraken 2024 Elite RGB", 0x3012),
];

/// Number of lighting channels for each product.
fn channel_count(product_id: u16) -> usize {
    match product_id {
        0x2001 => 4,
        0x2007 | 0x2012 | 0x2014 | 0x2021 => 3,
        0x2011 | 0x2019 | 0x201B | 0x201F | 0x2020 | 0x2022 => 6,
        _ => 2,
    }
}

/// The Kraken coolers use the effect packet `2A 04`. The others use `28 03`.
fn uses_2a_effects(product_id: u16) -> bool {
    matches!(product_id, 0x2007 | 0x2014 | 0x3012)
}

/// Number of LEDs of a connected accessory.
fn accessory_leds(id: u8) -> usize {
    match id {
        0x11 => 1,
        0x06 => 6,
        0x02 | 0x05 | 0x0B | 0x0C | 0x10 | 0x17 | 0x18 | 0x19 => 8,
        0x01 | 0x04 | 0x0A => 10,
        0x08 => 14,
        0x09 => 15,
        0x1C => 16,
        0x13 | 0x14 => 18,
        0x15 | 0x16 => 20,
        0x1D | 0x1E | 0x1F | 0x2A => 24,
        _ => 0,
    }
}

pub struct NzxtDriver;

impl HidDriverPlugin for NzxtDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "nzxt-hue2",
            vendor: "NZXT",
            protocol: "NZXT Hue 2 64-byte GRB HID reports (0x22/0x28/0x2A)",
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
        Ok(Box::new(NzxtController::new(dev, handle)?))
    }
}

pub struct NzxtController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

/// Sends a request. Then reads reports until one starts with `reply_id`.
fn query(
    handle: &mut dyn HidDeviceHandle,
    request: [u8; 2],
    reply_id: [u8; 2],
) -> Result<Option<[u8; PACKET_LEN]>> {
    drain_input(handle);
    let mut pkt = [0u8; PACKET_LEN];
    pkt[..2].copy_from_slice(&request);
    handle.write(&pkt)?;
    for _ in 0..REPLY_ATTEMPTS {
        let mut reply = [0u8; PACKET_LEN];
        match handle.read_timeout(&mut reply, REPLY_TIMEOUT_MS)? {
            0 => return Ok(None),
            PACKET_LEN if reply[..2] == reply_id => return Ok(Some(reply)),
            _ => {}
        }
    }
    Ok(None)
}

impl NzxtController {
    /// Reads the firmware version and the accessory list. Fails when the
    /// controller does not send a firmware reply.
    pub fn new(dev: &HidDeviceInfo, mut handle: Box<dyn HidDeviceHandle>) -> Result<Self> {
        let model = find_supported(SUPPORTED, dev).map_or("Hue 2", |d| d.model);
        let fw = query(handle.as_mut(), [0x10, 0x01], [0x11, 0x01])?
            .ok_or_else(|| not_identified(model, "no reply to the firmware request"))?;
        let accessories =
            query(handle.as_mut(), [0x20, 0x03], [0x21, 0x03])?.unwrap_or([0u8; PACKET_LEN]);

        let kraken = uses_2a_effects(dev.product_id);
        let channels = channel_count(dev.product_id);
        let zones = (0..channels)
            .map(|ch| {
                let start = 0x0F + 6 * ch;
                let count: usize = accessories[start..start + 6]
                    .iter()
                    .map(|id| accessory_leds(*id))
                    .sum();
                let name = match (channels, kraken, ch) {
                    (3, true, 0) => "RGB Header".to_string(),
                    (3, true, 1) => "Ring".to_string(),
                    (3, true, 2) => "Logo".to_string(),
                    _ => format!("RGB Channel {}", ch + 1),
                };
                zone(name, count.min(MAX_LEDS), 0, MAX_LEDS)
            })
            .collect();

        Ok(Self {
            handle,
            info: device_info(
                dev,
                "nzxt-hue2",
                "NZXT",
                format!("NZXT {model}"),
                "NZXT Hue 2 / Smart Device USB Controller",
                if kraken {
                    DeviceType::Cooler
                } else {
                    DeviceType::FanHub
                },
                format!("{}.{}.{}", fw[0x11], fw[0x12], fw[0x13]),
            ),
            zones,
            modes: vec![
                Mode::direct(0xFFFF),
                Mode::hardware_effect("Static", 0x00, true),
                Mode::hardware_effect("Breathing", 0x07, true),
                Mode::hardware_effect("Spectrum Wave", 0x02, false),
                Mode::hardware_effect("Off", 0x100, false),
            ],
            active_mode: 0,
        })
    }

    fn effect_packet(&self, channel: usize, mode: &Mode, color: Rgb) -> [u8; PACKET_LEN] {
        let mask = 1u8 << channel;
        let value = mode.value as u8;
        let has_color = mode.capabilities.mode_specific_color;
        let grb = [color.g, color.r, color.b];
        let mut pkt = [0u8; PACKET_LEN];
        if uses_2a_effects(self.info.product_id) {
            // Speed bytes and modifier for the normal speed.
            let (speed, modifier) = match value {
                0x07 => ([0x14, 0x00], 0x08),
                0x02 => ([0xFA, 0x00], 0x00),
                _ => ([0x32, 0x00], 0x00),
            };
            pkt[..5].copy_from_slice(&[0x2A, 0x04, mask, mask, value]);
            pkt[5..7].copy_from_slice(&speed);
            if has_color {
                pkt[7..10].copy_from_slice(&grb);
            }
            pkt[0x38] = u8::from(has_color);
            pkt[0x39] = modifier;
            pkt[0x3A] = 0x08;
            pkt[0x3B] = 0x03;
        } else {
            pkt[..7].copy_from_slice(&[0x28, 0x03, mask, 0x28, value, 0x02, 0x01]);
            if has_color {
                pkt[8] = 0x01;
                pkt[0x0A..0x0D].copy_from_slice(&grb);
            }
        }
        pkt
    }
}

impl RgbController for NzxtController {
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

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        _brightness_pct: Option<u8>,
    ) -> Result<()> {
        let mode = mode_at(&self.modes, mode_idx, &self.info.name)?;
        if mode.name == "Off" {
            fill(self, Rgb::BLACK)?;
        } else if mode.capabilities.per_led {
            if let Some(color) = color {
                fill(self, color)?;
            }
        } else {
            let color = color.unwrap_or(DEFAULT_EFFECT_COLOR);
            for channel in 0..self.zones.len() {
                let pkt = self.effect_packet(channel, &mode, color);
                self.handle.write(&pkt)?;
            }
        }
        self.active_mode = mode_idx;
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        check_zone(&self.zones, zone_idx)?;
        if colors.is_empty() {
            return Ok(());
        }
        let mask = 1u8 << zone_idx;
        let colors = &colors[..colors.len().min(MAX_LEDS)];
        for (group, chunk) in colors.chunks(LEDS_PER_GROUP).enumerate() {
            let mut pkt = [0u8; PACKET_LEN];
            pkt[..3].copy_from_slice(&[0x22, 0x10 | group as u8, mask]);
            for (dst, c) in pkt[4..].as_chunks_mut::<3>().0.iter_mut().zip(chunk) {
                dst.copy_from_slice(&[c.g, c.r, c.b]);
            }
            self.handle.write(&pkt)?;
        }
        let mut apply = [0u8; PACKET_LEN];
        apply[..3].copy_from_slice(&[0x22, 0xA0, mask]);
        apply[0x04] = 0x01;
        apply[0x07] = 0x28;
        apply[0x0A] = 0x80;
        apply[0x0C] = 0x32;
        apply[0x0F] = 0x01;
        self.handle.write(&apply)?;
        self.active_mode = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Golden packets: OpenRGB NZXTHue2Controller.cpp, SendDirect, SendApply,
    // SendEffect, SendEffect2023, SendFirmwareRequest, and UpdateDeviceList.
    use super::*;
    use crate::drivers::hid_common::{packet, test_device};
    use crate::transport::MockHidHandle;

    fn open(pid: u16, accessories: &[(usize, &[u8])]) -> (NzxtController, MockHidHandle) {
        let handle = MockHidHandle::new();
        // A status report can arrive before the reply.
        handle.push_read_response(packet(64, &[(0, &[0x67, 0x02])]));
        handle.push_read_response(packet(64, &[(0, &[0x11, 0x01]), (0x11, &[1, 5, 0])]));
        let mut list = packet(64, accessories);
        list[..2].copy_from_slice(&[0x21, 0x03]);
        handle.push_read_response(list);
        let dev = test_device(NZXT_VID, pid, 0, 0, 0);
        let ctrl = NzxtController::new(&dev, Box::new(handle.clone())).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                packet(64, &[(0, &[0x10, 0x01])]),
                packet(64, &[(0, &[0x20, 0x03])])
            ]
        );
        handle.state.lock().unwrap().writes.clear();
        (ctrl, handle)
    }

    fn apply(mask: u8) -> Vec<u8> {
        packet(
            64,
            &[
                (0, &[0x22, 0xA0, mask, 0, 1, 0, 0, 0x28, 0, 0, 0x80]),
                (0x0C, &[0x32, 0, 0, 0x01]),
            ],
        )
    }

    #[test]
    fn identify_reads_firmware_and_accessory_sizes() {
        let (ctrl, _) = open(0x2009, &[(0x0F, &[0x13, 0x13]), (0x15, &[0x04])]);
        assert_eq!(ctrl.info().firmware, "1.5.0");
        let counts: Vec<usize> = ctrl.zones().iter().map(|z| z.leds_count).collect();
        assert_eq!(counts, [36, 10]);

        let dev = test_device(NZXT_VID, 0x2009, 0, 0, 0);
        let silent = MockHidHandle::new();
        assert!(NzxtController::new(&dev, Box::new(silent.clone())).is_err());
        assert_eq!(silent.recorded_writes().len(), 1);
    }

    #[test]
    fn direct_sends_grb_groups_and_the_full_apply_packet() {
        let (mut ctrl, handle) = open(0x2009, &[]);
        let mut colors = vec![Rgb::new(1, 2, 3); 20];
        colors.push(Rgb::new(0xAA, 0xBB, 0xCC));
        ctrl.set_zone_leds(1, &colors).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [
                packet(64, &[(0, &[0x22, 0x10, 0x02]), (4, &[2, 1, 3].repeat(20))]),
                packet(64, &[(0, &[0x22, 0x11, 0x02, 0, 0xBB, 0xAA, 0xCC])]),
                apply(0x02),
            ]
        );
    }

    #[test]
    fn hue_2_effect_layout() {
        let (mut ctrl, handle) = open(0x2009, &[]);
        let breathing = ctrl.find_mode("Breathing").unwrap();
        ctrl.set_mode(breathing, Some(Rgb::new(1, 2, 3)), Some(100))
            .unwrap();
        let wave = ctrl.find_mode("Spectrum Wave").unwrap();
        ctrl.set_mode(wave, None, None).unwrap();
        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 4);
        assert_eq!(
            writes[1],
            packet(
                64,
                &[(0, &[0x28, 0x03, 0x02, 0x28, 0x07, 2, 1, 0, 1, 0, 2, 1, 3])]
            )
        );
        assert_eq!(
            writes[2],
            packet(64, &[(0, &[0x28, 0x03, 0x01, 0x28, 0x02, 2, 1, 0, 0])])
        );
    }

    #[test]
    fn kraken_x3_effect_layout() {
        let (mut ctrl, handle) = open(0x2007, &[(0x15, &[0x10]), (0x1B, &[0x11])]);
        let zones: Vec<(&str, usize)> = ctrl
            .zones()
            .iter()
            .map(|z| (z.name.as_str(), z.leds_count))
            .collect();
        assert_eq!(zones, [("RGB Header", 0), ("Ring", 8), ("Logo", 1)]);
        let breathing = ctrl.find_mode("Breathing").unwrap();
        ctrl.set_mode(breathing, Some(Rgb::new(1, 2, 3)), None)
            .unwrap();
        assert_eq!(
            handle.recorded_writes()[2],
            packet(
                64,
                &[
                    (0, &[0x2A, 0x04, 0x04, 0x04, 0x07, 0x14, 0x00, 2, 1, 3]),
                    (0x37, &[0, 1, 0x08, 0x08, 0x03]),
                ]
            )
        );
    }

    #[test]
    fn off_writes_black_direct_data() {
        let (mut ctrl, handle) = open(0x2009, &[(0x0F, &[0x11])]);
        let off = ctrl.find_mode("Off").unwrap();
        ctrl.set_mode(off, Some(Rgb::WHITE), None).unwrap();
        assert_eq!(
            handle.recorded_writes(),
            [packet(64, &[(0, &[0x22, 0x10, 0x01])]), apply(0x01)]
        );
        assert_eq!(ctrl.active_mode(), off);
    }

    #[test]
    fn channel_counts_follow_the_reference_table() {
        for (pid, want) in [
            (0x2001, 4),
            (0x2006, 2),
            (0x2012, 3),
            (0x2011, 6),
            (0x2022, 6),
            (0x3012, 2),
        ] {
            assert_eq!(channel_count(pid), want, "{pid:04X}");
        }
        assert!(!NzxtDriver.matches(&test_device(NZXT_VID, 0x3014, 0, 0, 0)));
    }
}
