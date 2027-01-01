//! Gigabyte RGB Fusion 2.0 USB (IT8297 / IT5702 / IT8950 / IT5711) HID
//! feature-report driver.
//!
//! Reference: OpenRGB `Controllers/GigabyteRGBFusion2USBController/`
//! (https://gitlab.com/CalcProgrammer1/OpenRGB).

use crate::color::Rgb;
use crate::controller::{DeviceInfo, DeviceType, Mode, Result, RgbController, Zone};
use crate::drivers::hid_common::{
    check_zone, device_info, dimmable_effect, fill, find_supported, mode_at, not_identified,
    resize, usage_is, usb, zone, DEFAULT_EFFECT_COLOR,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};
use std::time::Duration;

pub const GIGABYTE_VID: u16 = 0x048D;
const GIGABYTE_VID_2: u16 = 0x0414;
const REPORT_ID: u8 = 0xCC;
const REPORT_LEN: usize = 64;
const LEDS_PER_PACKET: usize = 19;

const CMD_APPLY: u8 = 0x28;
const CMD_BEAT: u8 = 0x31;
const CMD_STRIP_EFFECT_DISABLE: u8 = 0x32;
const CMD_LED_COUNT: u8 = 0x34;
const CMD_LAMP_ARRAY: u8 = 0x48;
const CMD_INFO: u8 = 0x60;
const CMD_INFO_5711: u8 = 0x61;

const EFFECT_STATIC: u8 = 0x01;
const EFFECT_PULSE: u8 = 0x02;
const EFFECT_FLASH: u8 = 0x03;
const EFFECT_CYCLE: u8 = 0x04;

const STRIP_SETTLE: Duration = Duration::from_millis(50);

const fn gigabyte(model: &'static str, vendor_id: u16, product_id: u16) -> SupportedDevice {
    usb("Gigabyte", model, vendor_id, product_id)
}

const SUPPORTED: &[SupportedDevice] = &[
    gigabyte("RGB Fusion 2.0 (IT8297)", GIGABYTE_VID, 0x8297),
    gigabyte("RGB Fusion 2.0 (IT8950)", GIGABYTE_VID, 0x8950),
    gigabyte("RGB Fusion 2.0 (IT5702)", GIGABYTE_VID, 0x5702),
    gigabyte("RGB Fusion 2.0 (IT5711)", GIGABYTE_VID, 0x5711),
    gigabyte("RGB Fusion 2.0 (0x0414:0xA100)", GIGABYTE_VID_2, 0xA100),
];

pub struct GigabyteFusionDriver;

impl HidDriverPlugin for GigabyteFusionDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "gigabyte-rgb-fusion2",
            vendor: "Gigabyte",
            protocol: "IT8297 / IT5702 HID Feature Reports (0xCC, 64 bytes)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        find_supported(SUPPORTED, dev).is_some() && usage_is(dev, 0xFF89, 0xCC)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(GigabyteFusionController::new(dev, handle)?))
    }
}

/// An addressable header.
#[derive(Clone, Copy)]
struct Strip {
    /// Index in the LED count and calibration tables.
    index: usize,
    /// Command byte for LED data.
    header: u8,
    /// Bit that stops the effect of the controller on this header.
    disable_bit: u8,
}

const STRIP_1: Strip = Strip {
    index: 0,
    header: 0x58,
    disable_bit: 0x01,
};
const STRIP_2: Strip = Strip {
    index: 1,
    header: 0x59,
    disable_bit: 0x02,
};
const STRIP_3: Strip = Strip {
    index: 2,
    header: 0x62,
    disable_bit: 0x08,
};
const STRIP_4: Strip = Strip {
    index: 3,
    header: 0x63,
    disable_bit: 0x10,
};

#[derive(Clone, Copy)]
struct HwZone {
    name: &'static str,
    /// Effect register index. Bit `led` selects the zone in the apply command.
    led: u8,
    strip: Option<Strip>,
}

const fn single(name: &'static str, led: u8) -> HwZone {
    HwZone {
        name,
        led,
        strip: None,
    }
}

const fn strip(name: &'static str, led: u8, strip: Strip) -> HwZone {
    HwZone {
        name,
        led,
        strip: Some(strip),
    }
}

const ZONES_8297: &[HwZone] = &[
    strip("D_LED1", 5, STRIP_1),
    strip("D_LED2", 6, STRIP_2),
    single("LED 1", 0),
    single("LED 2", 1),
    single("LED 3", 2),
    single("LED 4", 3),
    single("LED 5", 4),
    single("LED 8", 7),
];
/// Second controller on a mainboard that has two controllers.
const ZONES_8297_SECOND: &[HwZone] = &[
    single("LED 1", 0),
    single("LED 2", 1),
    single("LED 3", 2),
    single("LED 4", 3),
    single("LED 5", 4),
    single("LED 6", 5),
    single("LED 7", 6),
    single("LED 8", 7),
];
const ZONES_8950: &[HwZone] = &[
    strip("ARGB_V2_1", 2, STRIP_1),
    strip("ARGB_V2_2", 3, STRIP_2),
];
const ZONES_5711: &[HwZone] = &[
    strip("ARGB_V2_1", 5, STRIP_1),
    strip("ARGB_V2_2", 6, STRIP_2),
    strip("ARGB_V2_3", 7, STRIP_3),
    strip("ARGB_V2_4", 8, STRIP_4),
    single("LED 1", 0),
    single("LED 2", 1),
    single("LED 3", 2),
    single("LED 4", 3),
    single("LED 5", 4),
    single("LED 9", 8),
    single("LED 10", 9),
    single("LED 11", 10),
];
const ZONES_A100: &[HwZone] = &[strip("D_LED", 0, STRIP_1)];

fn hardware_zones(product_id: u16, device_num: u8) -> Vec<HwZone> {
    match (product_id, device_num) {
        (0x8950, _) => ZONES_8950.to_vec(),
        (0xA100, _) => ZONES_A100.to_vec(),
        (0x5711, 0) => ZONES_5711.to_vec(),
        (0x5711, _) => ZONES_5711
            .iter()
            .filter(|z| z.strip.is_none())
            .copied()
            .collect(),
        (_, 0) => ZONES_8297.to_vec(),
        _ => ZONES_8297_SECOND.to_vec(),
    }
}

/// Position of red, green, and blue in the data of one strip LED.
type ColorOrder = [usize; 3];

/// Decodes a calibration value. Byte 0, 1, and 2 hold the position of blue,
/// green, and red. Uses GRB when the value is not valid.
fn color_order(raw: &[u8]) -> ColorOrder {
    let order = [raw[2] as usize, raw[1] as usize, raw[0] as usize];
    let mut sorted = order;
    sorted.sort_unstable();
    if sorted == [0, 1, 2] && raw[3] == 0 {
        order
    } else {
        [1, 0, 2]
    }
}

/// Code for the number of LEDs on a header.
fn count_code(count: usize) -> u8 {
    match count {
        0..=32 => 0,
        33..=64 => 1,
        65..=256 => 2,
        257..=512 => 3,
        _ => 4,
    }
}

fn text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_string()
}

pub struct GigabyteFusionController {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    hw_zones: Vec<HwZone>,
    modes: Vec<Mode>,
    active_mode: usize,
    color_orders: [ColorOrder; 4],
    /// LED count codes that the controller has now, for six headers.
    count_codes: [u8; 6],
    /// Headers with the effect of the controller off. `None` before the first command.
    disabled_effects: Option<u8>,
    has_lamp_array: bool,
    prepared: bool,
}

fn send(handle: &mut dyn HidDeviceHandle, parts: &[u8]) -> Result<()> {
    let mut pkt = [0u8; REPORT_LEN];
    pkt[0] = REPORT_ID;
    pkt[1..1 + parts.len()].copy_from_slice(parts);
    handle.send_feature_report(&pkt)
}

/// Requests an information report. Returns `None` for a short report.
fn read_info(handle: &mut dyn HidDeviceHandle, command: u8) -> Result<Option<[u8; REPORT_LEN]>> {
    send(handle, &[command])?;
    let mut buf = [0u8; REPORT_LEN];
    buf[0] = REPORT_ID;
    let len = handle.get_feature_report(&mut buf)?;
    Ok((len >= REPORT_LEN).then_some(buf))
}

impl GigabyteFusionController {
    /// Reads the information report. Fails when the report does not identify an
    /// RGB Fusion 2 controller.
    pub fn new(dev: &HidDeviceInfo, mut handle: Box<dyn HidDeviceHandle>) -> Result<Self> {
        let pid = dev.product_id;
        let report = read_info(handle.as_mut(), CMD_INFO)?
            .filter(|r| {
                // The IT8297 can return 0 in place of the report ID.
                matches!(r[0], REPORT_ID | 0)
                    && if matches!(pid, 0x8297 | 0x5702) {
                        r[1] == 0x01
                    } else {
                        r[1..].iter().any(|b| *b != 0)
                    }
            })
            .ok_or_else(|| {
                not_identified(
                    "Gigabyte RGB Fusion 2",
                    "the information report is not valid",
                )
            })?;

        let mut color_orders = [color_order(&report[44..48]); 4];
        color_orders[1] = color_order(&report[48..52]);
        if pid == 0x5711 {
            let extra = read_info(handle.as_mut(), CMD_INFO_5711)?.unwrap_or([0; REPORT_LEN]);
            color_orders[2] = color_order(&extra[4..8]);
            color_orders[3] = color_order(&extra[8..12]);
        }

        let hw_zones = hardware_zones(pid, report[2]);
        let max_leds = if matches!(pid, 0x8950 | 0x5711) {
            256
        } else {
            1024
        };
        let zones = hw_zones
            .iter()
            .map(|hw| match hw.strip {
                Some(_) => zone(hw.name, 60, 0, max_leds),
                None => zone(hw.name, 1, 1, 1),
            })
            .collect();
        let product = text(&report[12..40]);

        Ok(Self {
            handle,
            info: device_info(
                dev,
                "gigabyte-rgb-fusion2",
                "Gigabyte",
                format!("Gigabyte RGB Fusion 2.0 ({pid:04X})"),
                &if product.is_empty() {
                    "Gigabyte USB Mainboard RGB Controller".to_string()
                } else {
                    format!("Gigabyte USB Mainboard RGB Controller ({product})")
                },
                DeviceType::Motherboard,
                format!("{}.{}.{}.{}", report[4], report[5], report[6], report[7]),
            ),
            zones,
            hw_zones,
            modes: vec![
                Mode::direct(0xFFFF),
                Mode::hardware_effect("Off", 0x00, false),
                dimmable_effect("Static", u16::from(EFFECT_STATIC), true),
                dimmable_effect("Pulse", u16::from(EFFECT_PULSE), true),
                dimmable_effect("Flash", u16::from(EFFECT_FLASH), true),
                dimmable_effect("Color Cycle", u16::from(EFFECT_CYCLE), false),
            ],
            active_mode: 0,
            color_orders,
            count_codes: [
                report[8] & 0x0F,
                report[8] >> 4,
                report[9] & 0x0F,
                report[9] >> 4,
                report[10] & 0x0F,
                report[10] >> 4,
            ],
            disabled_effects: None,
            has_lamp_array: report[11] & 0x02 != 0,
            prepared: false,
        })
    }

    fn send(&mut self, parts: &[u8]) -> Result<()> {
        send(self.handle.as_mut(), parts)
    }

    /// Gives control to this driver. Runs one time, before the first lighting
    /// command. Detection alone does not change the lighting.
    fn prepare(&mut self) -> Result<()> {
        if !self.prepared {
            self.take_control()?;
            for register in 0x20..=0x27 {
                self.send(&[register])?;
            }
            let mut apply_high = 0x00;
            if self.info.product_id == 0x5711 {
                for register in 0x90..=0x92 {
                    self.send(&[register])?;
                }
                apply_high = 0x07;
            }
            self.send(&[CMD_APPLY, 0xFF, apply_high])?;
            self.send(&[CMD_BEAT, 0x00])?;
            self.prepared = true;
        }
        self.send_led_counts()
    }

    /// Stop the lighting that Windows or the firmware controls.
    fn take_control(&mut self) -> Result<()> {
        if self.has_lamp_array {
            self.send(&[CMD_LAMP_ARRAY, 0x00])?;
        }
        Ok(())
    }

    fn send_led_counts(&mut self) -> Result<()> {
        let mut codes = self.count_codes;
        for (zone, hw) in self.zones.iter().zip(&self.hw_zones) {
            if let Some(strip) = hw.strip {
                codes[strip.index] = count_code(zone.leds_count);
            }
        }
        if codes != self.count_codes {
            self.send(&[
                CMD_LED_COUNT,
                (codes[1] << 4) | codes[0],
                (codes[3] << 4) | codes[2],
                (codes[5] << 4) | codes[4],
            ])?;
            self.count_codes = codes;
        }
        Ok(())
    }

    /// Starts or stops the effect of the controller on the given headers.
    fn set_strip_effects(&mut self, bits: u8, enable: bool) -> Result<()> {
        let old = self.disabled_effects.unwrap_or(0);
        let new = if enable { old & !bits } else { old | bits };
        if self.disabled_effects != Some(new) {
            self.send(&[CMD_STRIP_EFFECT_DISABLE, new])?;
            self.disabled_effects = Some(new);
            std::thread::sleep(STRIP_SETTLE);
        }
        Ok(())
    }

    /// Writes one effect register. Returns the apply bits of the zone.
    fn send_effect(&mut self, led: u8, effect: u8, color: Rgb, brightness: u8) -> Result<u32> {
        let (register, mask) = match led {
            _ if self.info.product_id == 0xA100 => (0x20, 0xFF),
            0..=7 => (0x20 + led, 1u32 << led),
            _ => (0x90 + led - 8, 1u32 << led),
        };
        let periods: [u16; 3] = match effect {
            EFFECT_PULSE => [800, 800, 200],
            EFFECT_FLASH => [100, 100, 1500],
            EFFECT_CYCLE => [700, 500, 0],
            _ => [0, 0, 0],
        };
        let mut pkt = [0u8; REPORT_LEN - 1];
        pkt[0] = register;
        pkt[1..5].copy_from_slice(&mask.to_le_bytes());
        pkt[10] = effect;
        pkt[11] = brightness;
        pkt[13..16].copy_from_slice(&[color.b, color.g, color.r]);
        for (dst, period) in pkt[21..27].as_chunks_mut::<2>().0.iter_mut().zip(periods) {
            dst.copy_from_slice(&period.to_le_bytes());
        }
        if effect == EFFECT_CYCLE {
            // Number of colors in the cycle.
            pkt[29] = 7;
        }
        self.send(&pkt)?;
        Ok(mask)
    }

    fn apply(&mut self, mask: u32) -> Result<()> {
        let [a, b, c, d] = mask.to_le_bytes();
        self.send(&[CMD_APPLY, a, b, c, d])
    }

    fn send_strip(&mut self, strip: Strip, colors: &[Rgb]) -> Result<()> {
        let [red, green, blue] = self.color_orders[strip.index];
        for (idx, chunk) in colors.chunks(LEDS_PER_PACKET).enumerate() {
            let offset = ((idx * LEDS_PER_PACKET * 3) as u16).to_le_bytes();
            let mut parts = vec![strip.header, offset[0], offset[1], (chunk.len() * 3) as u8];
            for c in chunk {
                let mut led = [0u8; 3];
                led[red] = c.r;
                led[green] = c.g;
                led[blue] = c.b;
                parts.extend(led);
            }
            self.send(&parts)?;
        }
        Ok(())
    }
}

impl RgbController for GigabyteFusionController {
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
        brightness_pct: Option<u8>,
    ) -> Result<()> {
        let mode = mode_at(&self.modes, mode_idx, &self.info.name)?;
        if mode.capabilities.per_led {
            self.active_mode = mode_idx;
            return color.map_or(Ok(()), |c| fill(self, c));
        }
        let (effect, color) = if mode.name == "Off" {
            (EFFECT_STATIC, Rgb::BLACK)
        } else if mode.capabilities.mode_specific_color {
            (mode.value as u8, color.unwrap_or(DEFAULT_EFFECT_COLOR))
        } else {
            (mode.value as u8, Rgb::BLACK)
        };
        // OpenRGB limits the brightness of the Pulse effect to 100.
        let max: u16 = if effect == EFFECT_PULSE { 100 } else { 255 };
        let brightness = (u16::from(brightness_pct.unwrap_or(100).min(100)) * max / 100) as u8;

        self.prepare()?;
        let strips = self
            .hw_zones
            .iter()
            .filter_map(|hw| hw.strip)
            .fold(0, |bits, s| bits | s.disable_bit);
        if strips != 0 {
            self.set_strip_effects(strips, true)?;
        }
        let mut mask = 0;
        for led in self.hw_zones.iter().map(|hw| hw.led).collect::<Vec<_>>() {
            mask |= self.send_effect(led, effect, color, brightness)?;
        }
        self.apply(mask)?;
        self.active_mode = mode_idx;
        Ok(())
    }

    fn reacquire(&mut self) -> Result<()> {
        // The next command does this when it is the first one.
        if !self.prepared {
            return Ok(());
        }
        // Do not clear the effect registers as `prepare` does. The zones that the
        // next command does not change would stay dark.
        self.take_control()?;
        self.send(&[CMD_BEAT, 0x00])?;
        if let Some(mask) = self.disabled_effects {
            self.send(&[CMD_STRIP_EFFECT_DISABLE, mask])?;
            std::thread::sleep(STRIP_SETTLE);
        }
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        check_zone(&self.zones, zone_idx)?;
        let count = self.zones[zone_idx].leds_count.min(colors.len());
        if count == 0 {
            return Ok(());
        }
        self.prepare()?;
        let hw = self.hw_zones[zone_idx];
        if let Some(strip) = hw.strip {
            self.set_strip_effects(strip.disable_bit, false)?;
            self.send_strip(strip, &colors[..count])?;
        } else {
            let mask = self.send_effect(hw.led, EFFECT_STATIC, colors[0], 0xFF)?;
            self.apply(mask)?;
        }
        self.active_mode = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Golden packets: OpenRGB GigabyteRGBFusion2USBController.cpp, SetStripColors,
    // SetLEDEffect, SetStripBuiltinEffectState, and ApplyEffect.
    use super::*;
    use crate::drivers::hid_common::{packet, test_device};
    use crate::transport::MockHidHandle;

    /// The controller has GRB order on header 1 and RGB order on header 2.
    fn report() -> Vec<u8> {
        packet(
            64,
            &[
                (0, &[0xCC, 0x01, 0x00, 0x01, 1, 0, 7, 0, 0x11, 0x11, 0x11]),
                (12, b"IT8297BX-GBX570"),
                (44, &[2, 0, 1, 0]),
                (48, &[2, 1, 0, 0]),
            ],
        )
    }

    fn open(pid: u16) -> (GigabyteFusionController, MockHidHandle) {
        let handle = MockHidHandle::new();
        handle.push_feature_response(report());
        let vid = if pid == 0xA100 { 0x0414 } else { GIGABYTE_VID };
        let dev = test_device(vid, pid, 0, 0xFF89, 0xCC);
        assert!(GigabyteFusionDriver.matches(&dev));
        let ctrl = GigabyteFusionController::new(&dev, Box::new(handle.clone())).unwrap();
        (ctrl, handle)
    }

    fn pkt(parts: &[u8]) -> Vec<u8> {
        packet(64, &[(0, &[0xCC]), (1, parts)])
    }

    #[test]
    fn identify_reads_the_information_report_only() {
        let (ctrl, handle) = open(0x5702);
        assert_eq!(handle.recorded_feature_writes(), [pkt(&[0x60])]);
        assert_eq!(ctrl.info().firmware, "1.0.7.0");
        assert!(ctrl.info().description.contains("IT8297BX-GBX570"));
        assert_eq!(ctrl.zones().len(), 8);

        let dev = test_device(GIGABYTE_VID, 0x5702, 0, 0xFF89, 0xCC);
        for reply in [vec![], vec![0xCC; 32], vec![0u8; 64]] {
            let handle = MockHidHandle::new();
            handle.push_feature_response(reply);
            assert!(GigabyteFusionController::new(&dev, Box::new(handle)).is_err());
        }
    }

    #[test]
    fn first_write_prepares_the_controller_then_sends_strip_data() {
        let (mut ctrl, handle) = open(0x5702);
        let mut colors = vec![Rgb::new(1, 2, 3); 19];
        colors.push(Rgb::new(0xAA, 0xBB, 0xCC));
        ctrl.set_zone_leds(0, &colors).unwrap();
        ctrl.set_zone_leds(1, &[Rgb::new(4, 5, 6)]).unwrap();
        let mut want = vec![pkt(&[0x60])];
        want.extend((0x20..=0x27).map(|r| pkt(&[r])));
        want.extend([
            pkt(&[0x28, 0xFF, 0x00]),
            pkt(&[0x31, 0x00]),
            pkt(&[0x32, 0x01]),
            packet(
                64,
                &[(0, &[0xCC, 0x58, 0, 0, 57]), (5, &[2, 1, 3].repeat(19))],
            ),
            pkt(&[0x58, 57, 0, 3, 0xBB, 0xAA, 0xCC]),
            pkt(&[0x32, 0x03]),
            pkt(&[0x59, 0, 0, 3, 4, 5, 6]),
        ]);
        assert_eq!(handle.recorded_feature_writes(), want);
    }

    #[test]
    fn strip_offset_is_in_bytes_and_uses_two_bytes() {
        let (mut ctrl, handle) = open(0x8297);
        ctrl.resize_zone(0, 300).unwrap();
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3); 300]).unwrap();
        let writes = handle.recorded_feature_writes();
        // Header 1 has 257 to 512 LEDs, header 2 has 60.
        assert!(writes.contains(&pkt(&[0x34, 0x13, 0x11, 0x11])));
        // Packet 6 starts at LED 95, which is byte 285.
        let sixth = writes.iter().filter(|p| p[1] == 0x58).nth(5).unwrap();
        assert_eq!(sixth[2..5], [0x1D, 0x01, 57]);
    }

    #[test]
    fn single_zone_uses_the_static_effect_and_its_apply_bit() {
        let (mut ctrl, handle) = open(0x5702);
        ctrl.set_zone_leds(4, &[Rgb::new(1, 2, 3)]).unwrap();
        let writes = handle.recorded_feature_writes();
        assert_eq!(
            writes[writes.len() - 2..],
            [
                packet(
                    64,
                    &[(0, &[0xCC, 0x22, 0x04]), (11, &[0x01, 0xFF, 0x00, 3, 2, 1]),]
                ),
                pkt(&[0x28, 0x04]),
            ]
        );
    }

    #[test]
    fn effects_scale_brightness_and_start_strip_effects_again() {
        let (mut ctrl, handle) = open(0x5702);
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3)]).unwrap();
        let before = handle.recorded_feature_writes().len();
        let pulse = ctrl.find_mode("Pulse").unwrap();
        ctrl.set_mode(pulse, Some(Rgb::new(1, 2, 3)), Some(50))
            .unwrap();
        let writes = handle.recorded_feature_writes()[before..].to_vec();
        assert_eq!(writes.len(), 10);
        assert_eq!(writes[0], pkt(&[0x32, 0x00]));
        assert_eq!(
            writes[1],
            packet(
                64,
                &[
                    (0, &[0xCC, 0x25, 0x20]),
                    (11, &[0x02, 50, 0, 3, 2, 1]),
                    (22, &[0x20, 0x03, 0x20, 0x03, 200, 0]),
                ]
            )
        );
        assert_eq!(writes[9], pkt(&[0x28, 0xFF]));
        let fixed = ctrl.find_mode("Static").unwrap();
        ctrl.set_mode(fixed, Some(Rgb::WHITE), Some(100)).unwrap();
        assert_eq!(handle.recorded_feature_writes()[before + 10][12], 0xFF);
    }

    #[test]
    fn it5711_has_four_strips_and_high_registers() {
        let (mut ctrl, handle) = open(0x5711);
        assert_eq!(
            handle.recorded_feature_writes(),
            [pkt(&[0x60]), pkt(&[0x61])]
        );
        ctrl.set_zone_leds(3, &[Rgb::new(1, 2, 3)]).unwrap();
        ctrl.set_zone_leds(11, &[Rgb::new(1, 2, 3)]).unwrap();
        let writes = handle.recorded_feature_writes();
        assert!(writes.contains(&pkt(&[0x28, 0xFF, 0x07])));
        assert!(writes.contains(&pkt(&[0x32, 0x10])));
        assert!(writes.contains(&pkt(&[0x63, 0, 0, 3, 2, 1, 3])));
        assert!(writes.contains(&packet(
            64,
            &[(0, &[0xCC, 0x92, 0, 0x04]), (11, &[1, 0xFF, 0, 3, 2, 1])]
        )));
        assert_eq!(writes.last().unwrap(), &pkt(&[0x28, 0, 0x04]));
    }

    #[test]
    fn a100_and_8950_zone_tables() {
        let (mut ctrl, handle) = open(0xA100);
        let fixed = ctrl.find_mode("Static").unwrap();
        ctrl.set_mode(fixed, Some(Rgb::new(1, 2, 3)), None).unwrap();
        let writes = handle.recorded_feature_writes();
        assert_eq!(writes[writes.len() - 2][1..6], [0x20, 0xFF, 0, 0, 0]);
        let (ctrl, _) = open(0x8950);
        let leds: Vec<u8> = ctrl.hw_zones.iter().map(|z| z.led).collect();
        assert_eq!(leds, [2, 3]);
        assert_eq!(ctrl.zones()[0].leds_max, 256);
    }

    #[test]
    fn only_the_lighting_usage_matches() {
        for (page, usage, want) in [
            (0xFF89, 0xCC, true),
            (0xFF89, 0x10, false),
            (0x0001, 0x06, false),
            (0, 0, true),
        ] {
            let dev = test_device(GIGABYTE_VID, 0x5702, 0, page, usage);
            assert_eq!(GigabyteFusionDriver.matches(&dev), want);
        }
    }

    #[test]
    fn reacquire_takes_control_again_and_keeps_the_zones() {
        let handle = MockHidHandle::new();
        let mut info = report();
        info[11] = 0x02; // The controller has a LampArray.
        handle.push_feature_response(info);
        let dev = test_device(GIGABYTE_VID, 0x5702, 0, 0xFF89, 0xCC);
        let mut ctrl = GigabyteFusionController::new(&dev, Box::new(handle.clone())).unwrap();
        ctrl.reacquire().unwrap();
        assert_eq!(handle.recorded_feature_writes().len(), 1, "no lighting yet");

        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3)]).unwrap();
        ctrl.set_zone_leds(1, &[Rgb::new(1, 2, 3)]).unwrap();
        let before = handle.recorded_feature_writes().len();
        ctrl.reacquire().unwrap();
        ctrl.set_zone_leds(1, &[Rgb::new(4, 5, 6)]).unwrap();
        assert_eq!(
            handle.recorded_feature_writes()[before..],
            [
                pkt(&[0x48, 0x00]),
                pkt(&[0x31, 0x00]),
                pkt(&[0x32, 0x03]),
                pkt(&[0x59, 0, 0, 3, 4, 5, 6]),
            ]
        );
    }
}
