//! HyperX USB HID driver for keyboards, mice, and the QuadCast 2 S microphone.
//!
//! Each model family has its own packet format. Most models go back to the
//! stored profile when no packet arrives, so the driver sends the last frame
//! again. Only the Alloy Origins Core and the QuadCast 2 S reply to a command.

use crate::color::Rgb;
use crate::controller::{ControllerError, DeviceType, Mode, Result, RgbController, Zone, ZoneType};
use crate::drivers::peripheral::{
    device_info, dimmable_effect, drain_input, fixed_zone, require_first_match, HidFilter as F,
    PeripheralController, Protocol,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};
use std::time::Duration;

const KINGSTON: u16 = 0x0951;
const HP: u16 = 0x03F0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    /// Alloy Elite 2: 128 LEDs in 65-byte feature reports.
    Elite2,
    /// Alloy Elite RGB: 264-byte feature reports, one for each color channel.
    Elite,
    /// Alloy FPS RGB: the same as the Alloy Elite RGB without the light strip.
    Fps,
    /// Alloy Origins: 107 LEDs in 65-byte feature reports.
    Origins,
    /// Alloy Origins Core: PWM table in 65-byte output reports.
    OriginsCore,
    /// Alloy Origins 60: 71 LEDs.
    Origins60,
    /// Alloy Origins 65: 77 LEDs.
    Origins65,
    Eve1800,
    Origins2,
    Surge,
    FpsPro,
    Dart,
    Raid,
    Haste,
    Quadcast2S,
}

struct Model {
    vid: u16,
    pid: u16,
    name: &'static str,
    /// HID collections that accept the packets. The first one has priority.
    filters: &'static [F],
    family: Family,
}

const fn m(vid: u16, pid: u16, name: &'static str, filters: &'static [F], family: Family) -> Model {
    Model {
        vid,
        pid,
        name,
        filters,
        family,
    }
}

const IF2: &[F] = &[F::i(2)];
const IF3: &[F] = &[F::i(3)];
const IF3_IF0: &[F] = &[F::i(3), F::i(0)];
const IF3_FF90_IF0: &[F] = &[F::ip(3, 0xFF90), F::i(0)];
const KEYBOARD_FF01: &[F] = &[F::ip(2, 0xFF01)];
const MOUSE_FF01: &[F] = &[F::ip(1, 0xFF01)];

#[rustfmt::skip]
const MODELS: &[Model] = &[
    m(KINGSTON, 0x1711, "HyperX Alloy Elite 2", IF3_FF90_IF0, Family::Elite2),
    m(HP, 0x058F, "HyperX Alloy Elite 2 (HP)", IF3_FF90_IF0, Family::Elite2),
    m(KINGSTON, 0x16BE, "HyperX Alloy Elite RGB", KEYBOARD_FF01, Family::Elite),
    m(KINGSTON, 0x16DC, "HyperX Alloy FPS RGB", KEYBOARD_FF01, Family::Fps),
    m(KINGSTON, 0x1734, "HyperX Alloy Origins 60", IF3_IF0, Family::Origins60),
    m(HP, 0x0C8E, "HyperX Alloy Origins 60 (HP)", IF3_IF0, Family::Origins60),
    m(HP, 0x038F, "HyperX Alloy Origins 65 (HP)", IF3_IF0, Family::Origins65),
    m(KINGSTON, 0x16E5, "HyperX Alloy Origins", IF3_IF0, Family::Origins),
    m(HP, 0x0591, "HyperX Alloy Origins (HP)", IF3_FF90_IF0, Family::Origins),
    m(KINGSTON, 0x16E6, "HyperX Alloy Origins Core", IF2, Family::OriginsCore),
    m(HP, 0x098F, "HyperX Alloy Origins Core (HP)", IF2, Family::OriginsCore),
    m(HP, 0x08C2, "HyperX Eve 1800 (HP)", IF2, Family::Eve1800),
    m(HP, 0x0CC2, "HyperX Origins 2 65 (HP)", IF3, Family::Origins2),
    m(KINGSTON, 0x16D3, "HyperX Pulsefire Surge", MOUSE_FF01, Family::Surge),
    m(HP, 0x0490, "HyperX Pulsefire Surge (HP)", MOUSE_FF01, Family::Surge),
    m(KINGSTON, 0x16D7, "HyperX Pulsefire FPS Pro", MOUSE_FF01, Family::FpsPro),
    m(KINGSTON, 0x16DE, "HyperX Pulsefire Core", MOUSE_FF01, Family::FpsPro),
    m(HP, 0x0D8F, "HyperX Pulsefire Core (HP)", MOUSE_FF01, Family::FpsPro),
    m(KINGSTON, 0x16E1, "HyperX Pulsefire Dart (Wireless)", &[F::ip(2, 0xFF00)], Family::Dart),
    m(HP, 0x068E, "HyperX Pulsefire Dart (Wireless)", &[F::ip(2, 0xFF00)], Family::Dart),
    m(KINGSTON, 0x16E2, "HyperX Pulsefire Dart (Wired)", &[F::ip(1, 0xFF13)], Family::Dart),
    m(HP, 0x088E, "HyperX Pulsefire Dart (Wired)", &[F::ip(1, 0xFF13)], Family::Dart),
    m(KINGSTON, 0x16E4, "HyperX Pulsefire Raid", &[F::ipu(1, 0xFF01, 1)], Family::Raid),
    m(HP, 0x0F8F, "HyperX Pulsefire Haste", &[F::ip(3, 0xFF90), F::ipu(0, 1, 1)], Family::Haste),
    m(KINGSTON, 0x1727, "HyperX Pulsefire Haste", &[F::ip(3, 0xFF90), F::pu(1, 2)], Family::Haste),
    m(HP, 0x02B5, "HyperX QuadCast 2 S", &[F::ipu(1, 0xFF13, 0xFF00)], Family::Quadcast2S),
];

/// Alloy Elite 2: positions in the LED table without an LED.
const ELITE2_GAPS: &[usize] = &[
    23, 29, 41, 47, 70, 71, 76, 77, 87, 88, 93, 99, 100, 102, 108, 113,
];
/// Alloy Origins: positions in the LED table without an LED.
const ORIGINS_GAPS: &[usize] = &[
    23, 29, 41, 47, 59, 70, 71, 87, 88, 93, 99, 100, 102, 108, 113, 114, 120, 123, 124,
];

/// Alloy Elite RGB and Alloy FPS RGB: bytes 0x08 to 0x95 without a key.
const CHANNEL_GAPS: &[u8] = &[
    0x1F, 0x25, 0x35, 0x36, 0x3D, 0x40, 0x42, 0x43, 0x46, 0x47, 0x50, 0x52, 0x53, 0x56, 0x57, 0x5D,
    0x60, 0x62, 0x63, 0x66, 0x67, 0x6D, 0x70, 0x71, 0x72, 0x73, 0x76, 0x77, 0x80, 0x82, 0x83, 0x86,
    0x87, 0x90, 0x92, 0x93,
];
const CHANNEL_KEYS: usize = 106;

/// Alloy Elite RGB: red, green, and blue byte of each strip and media key LED.
const ELITE_EXTENDED: [[u8; 3]; 22] = [
    [0x08, 0x29, 0x39],
    [0x48, 0x28, 0x38],
    [0x88, 0x78, 0x68],
    [0x09, 0x19, 0x3A],
    [0x89, 0x79, 0x69],
    [0x0A, 0x1A, 0x2A],
    [0x8A, 0x7A, 0x6A],
    [0x0B, 0x1B, 0x2B],
    [0x8B, 0x7B, 0x6B],
    [0x0C, 0x1C, 0x2C],
    [0x8C, 0x7C, 0x6C],
    [0x0D, 0x1D, 0x2D],
    [0x8D, 0x7D, 0x6D],
    [0x0E, 0x1E, 0x2E],
    [0x8F, 0x6E, 0x5E],
    [0x8E, 0x7E, 0x5D],
    [0x0F, 0x1F, 0x2F],
    [0x4F, 0x6F, 0x5F],
    [0x92, 0x82, 0x72],
    [0x13, 0x23, 0x33],
    [0x93, 0x83, 0x73],
    [0x12, 0x22, 0x32],
];

/// Alloy Origins Core: PWM channel of each key, row by row.
#[rustfmt::skip]
const CORE_KEYS: &[u8] = &[
    0, 1, 2, 3, 4, 5, 6, 7, 48, 49, 50, 51, 52, 53, 54, 55,
    8, 9, 10, 11, 12, 13, 14, 15, 16, 56, 57, 58, 59, 60, 61, 62, 63,
    17, 18, 19, 20, 21, 22, 23, 24, 64, 65, 66, 67, 68, 69, 70, 71, 72,
    25, 26, 27, 28, 29, 30, 31, 32, 73, 74, 75, 76, 77, 78,
    33, 34, 35, 36, 37, 38, 39, 40, 79, 80, 81, 82, 84, 85,
    41, 42, 43, 45, 86, 87, 88, 89, 90, 91, 92,
];
/// The ABNT2 layout has one more key.
const CORE_ABNT2_KEY: u8 = 83;
const CORE_ABNT2: u8 = 0x10;
const CORE_TABLE_LEN: usize = 380;

fn find_model(dev: &HidDeviceInfo) -> Option<&'static Model> {
    MODELS.iter().find(|m| {
        m.vid == dev.vendor_id
            && m.pid == dev.product_id
            && m.filters.iter().any(|f| f.matches(dev))
    })
}

pub struct HyperXDriver;

impl HidDriverPlugin for HyperXDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "hyperx",
            vendor: "HyperX",
            protocol: "HyperX HID RGB (one packet format for each model family)",
            devices: MODELS
                .iter()
                .map(|m| SupportedDevice {
                    vendor: "HyperX",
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
            ControllerError::Protocol("this interface is not a HyperX lighting interface".into())
        })?;
        require_first_match(dev, transport, model.filters)?;
        let mut handle = transport.open_path(&dev.path)?;
        let core_keys = if model.family == Family::OriginsCore {
            read_core_keys(handle.as_mut())?
        } else {
            Vec::new()
        };
        let zones = zones(model.family, core_keys.len());
        let mut modes = vec![Mode::direct(0)];
        if model.family == Family::Dart {
            modes.push(dimmable_effect("Breathing", 0x20, true));
            modes.push(dimmable_effect("Spectrum Cycle", 0x12, false));
        }
        let info = device_info(
            "hyperx",
            "HyperX",
            model.name,
            "HyperX HID RGB device",
            DeviceType::Peripheral,
            dev,
        );
        let protocol = HyperxProtocol {
            handle,
            family: model.family,
            core_keys,
            started: false,
            last_frame: Vec::new(),
        };
        let ctrl = PeripheralController::new(info, zones, modes, Box::new(protocol));
        Ok(Box::new(match model.family {
            Family::Dart => ctrl,
            Family::Elite2 | Family::Raid | Family::Quadcast2S => {
                ctrl.with_keepalive(Duration::from_secs(1))
            }
            _ => ctrl.with_keepalive(Duration::from_millis(50)),
        }))
    }
}

/// Read the layout of an Alloy Origins Core and return its PWM channels.
fn read_core_keys(handle: &mut dyn HidDeviceHandle) -> Result<Vec<u8>> {
    drain_input(handle);
    let mut request = [0u8; 65];
    request[1] = 0x10;
    handle.write(&request)?;
    let mut reply = [0u8; 65];
    if handle.read_timeout(&mut reply, 500)? <= 56 {
        return Err(ControllerError::Protocol(
            "the keyboard gives no valid reply to the layout query".into(),
        ));
    }
    let mut keys = CORE_KEYS.to_vec();
    if reply[56] == CORE_ABNT2 {
        keys.push(CORE_ABNT2_KEY);
    }
    Ok(keys)
}

fn zones(family: Family, core_keys: usize) -> Vec<Zone> {
    let keyboard = |leds| fixed_zone("Keyboard", ZoneType::Matrix, leds);
    let single = |name| fixed_zone(name, ZoneType::Single, 1);
    match family {
        Family::Elite2 => vec![keyboard(128)],
        Family::Elite => vec![
            keyboard(CHANNEL_KEYS),
            fixed_zone("RGB Strip", ZoneType::Linear, 18),
            fixed_zone("Media Keys", ZoneType::Linear, 4),
        ],
        Family::Fps => vec![keyboard(CHANNEL_KEYS)],
        Family::Origins => vec![keyboard(107)],
        Family::OriginsCore => vec![keyboard(core_keys)],
        Family::Origins60 => vec![keyboard(71)],
        Family::Origins65 => vec![keyboard(77)],
        Family::Eve1800 => vec![fixed_zone("Keyboard", ZoneType::Linear, 10)],
        Family::Origins2 => vec![keyboard(74)],
        Family::Surge => vec![
            fixed_zone("LED Strip", ZoneType::Linear, 32),
            single("Logo"),
        ],
        Family::FpsPro | Family::Haste => vec![single("Logo")],
        Family::Dart | Family::Raid => vec![single("Scroll Wheel"), single("Logo")],
        Family::Quadcast2S => vec![fixed_zone("Microphone", ZoneType::Matrix, 108)],
    }
}

struct HyperxProtocol {
    handle: Box<dyn HidDeviceHandle>,
    family: Family,
    /// PWM channel of each key. Only the Alloy Origins Core has them.
    core_keys: Vec<u8>,
    started: bool,
    last_frame: Vec<Rgb>,
}

impl HyperxProtocol {
    fn feature(&mut self, head: &[u8], len: usize) -> Result<()> {
        let mut report = head.to_vec();
        report.resize(len, 0);
        self.handle.send_feature_report(&report).map(|_| ())
    }

    fn output(&mut self, head: &[u8], len: usize) -> Result<()> {
        let mut report = head.to_vec();
        report.resize(len, 0);
        self.handle.write(&report).map(|_| ())
    }

    /// Color table with 16 LEDs in each packet. Each LED has a marker byte.
    fn write_table(&mut self, table: &[Rgb], packets: usize) -> Result<()> {
        let mut start = [0u8; 10];
        start[1] = 0x04;
        start[2] = 0xF2;
        if self.family != Family::Elite2 {
            start[9] = packets as u8;
        }
        self.feature(&start, 65)?;
        let mut chunks = table.chunks(16);
        for _ in 0..packets {
            let mut report = vec![0u8];
            for c in chunks.next().unwrap_or(&[Rgb::BLACK]) {
                report.extend([0x81, c.r, c.g, c.b]);
            }
            self.feature(&report, 65)?;
        }
        Ok(())
    }

    /// One 264-byte report for each color channel.
    fn write_channels(&mut self, colors: &[Rgb], pause: Duration) -> Result<()> {
        let (keys, extended) = colors.split_at(CHANNEL_KEYS.min(colors.len()));
        let positions = || (0x08..=0x95).filter(|p| !CHANNEL_GAPS.contains(p));
        for (channel, value) in [(1, 0), (2, 1), (3, 2)] {
            let mut report = [0u8; 264];
            report[..4].copy_from_slice(&[0x07, 0x16, channel, 0xA0]);
            for (position, c) in positions().zip(keys) {
                report[usize::from(position)] = [c.r, c.g, c.b][value];
            }
            self.feature(&report, 264)?;
            if channel < 3 || !extended.is_empty() {
                std::thread::sleep(pause);
            }
        }
        if !extended.is_empty() {
            let mut report = [0u8; 264];
            report[..4].copy_from_slice(&[0x07, 0x16, 0x04, 0xA0]);
            for (positions, c) in ELITE_EXTENDED.iter().zip(extended) {
                for (&position, value) in positions.iter().zip([c.r, c.g, c.b]) {
                    report[usize::from(position)] = value;
                }
            }
            self.feature(&report, 264)?;
        }
        Ok(())
    }

    fn write_core(&mut self, colors: &[Rgb]) -> Result<()> {
        if !self.started {
            // Full brightness.
            self.output(&[0, 0xA7, 0, 0, 1, 0xFF], 65)?;
        }
        let mut table = [0u8; CORE_TABLE_LEN];
        for (&key, c) in self.core_keys.iter().zip(colors) {
            // Each group of 12 channels has 16 bytes for each color. The second
            // half of the group starts at byte 8.
            let key = usize::from(key);
            let position = key / 12 * 48 + key / 6 % 2 * 8 + key % 6;
            table[position] = c.g;
            table[position + 16] = c.r;
            table[position + 32] = c.b;
        }
        for (i, chunk) in table.chunks(60).enumerate() {
            let mut report = vec![0, 0xA2, i as u8, 0, chunk.len() as u8];
            report.extend(chunk);
            self.handle.write(&report)?;
        }
        Ok(())
    }

    /// Start packet and color packets with 20 LEDs each.
    fn write_numbered(&mut self, colors: &[Rgb]) -> Result<()> {
        self.output(&[0x44, 0x01, 0x04, 0x00], 65)?;
        for (i, chunk) in colors.chunks(20).enumerate() {
            let mut report = vec![0x44, 0x02, i as u8, 0];
            report.extend(chunk.iter().flat_map(|c| [c.r, c.g, c.b]));
            self.output(&report, 65)?;
        }
        Ok(())
    }

    /// Send a packet to the microphone and wait for the confirmation.
    fn confirmed(&mut self, report: &[u8]) -> Result<()> {
        drain_input(self.handle.as_mut());
        self.output(report, 64)?;
        for _ in 0..4 {
            let mut reply = [0u8; 64];
            let n = self.handle.read_timeout(&mut reply, 250)?;
            if n == 0 {
                break;
            }
            if n > 15 && reply[14..16] == report[..2] {
                return Ok(());
            }
        }
        Err(ControllerError::Protocol(
            "the microphone does not confirm the lighting packet".into(),
        ))
    }

    fn write_quadcast(&mut self, colors: &[Rgb]) -> Result<()> {
        self.confirmed(&[0x44, 0x01, 0x06])?;
        for (i, chunk) in colors.chunks(20).enumerate() {
            let mut report = vec![0x44, 0x02, i as u8, 0];
            report.extend(chunk.iter().flat_map(|c| [c.r, c.g, c.b]));
            self.confirmed(&report)?;
        }
        Ok(())
    }

    fn write_dart(&mut self, led: u8, mode: u8, c: Rgb, brightness: u8, speed: u8) -> Result<()> {
        let report = [
            0, 0xD2, led, mode, 8, c.r, c.g, c.b, c.r, c.g, c.b, brightness, speed,
        ];
        self.output(&report, 65)?;
        std::thread::sleep(Duration::from_millis(2));
        Ok(())
    }

    fn write_surge(&mut self, colors: &[Rgb]) -> Result<()> {
        let mut report = [0u8; 264];
        report[..4].copy_from_slice(&[0x07, 0x14, 0x00, 0xA0]);
        for (i, c) in colors.iter().take(32).enumerate() {
            report[0x08 + i] = c.r;
            report[0x28 + i] = c.g;
            report[0x48 + i] = c.b;
        }
        if let Some(c) = colors.get(32) {
            report[0x6C..0x6F].copy_from_slice(&[c.r, c.g, c.b]);
        }
        self.feature(&report, 264)
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<()> {
        let first = colors.first().copied().unwrap_or(Rgb::BLACK);
        let second = colors.get(1).copied().unwrap_or(Rgb::BLACK);
        match self.family {
            Family::Elite2 => self.write_table(&with_gaps(colors, ELITE2_GAPS), 9),
            Family::Origins => self.write_table(&with_gaps(colors, ORIGINS_GAPS), 9),
            Family::Origins60 | Family::Origins65 => self.write_table(colors, 5),
            Family::Elite => self.write_channels(colors, Duration::from_millis(5)),
            Family::Fps => self.write_channels(colors, Duration::from_millis(10)),
            Family::OriginsCore => self.write_core(colors),
            Family::Eve1800 => {
                if !self.started {
                    // Full brightness.
                    self.output(&[0x40, 0x01, 0, 0, 0xFF], 65)?;
                }
                self.write_numbered(colors)
            }
            Family::Origins2 => self.write_numbered(colors),
            Family::Surge => self.write_surge(colors),
            Family::FpsPro | Family::Raid => {
                let (c, d) = (first, second);
                self.feature(&[0x07, 0x0A, c.r, c.g, c.b, d.r, d.g, d.b, 0xA0], 264)
            }
            Family::Haste => {
                self.feature(&[0, 0x04, 0xF2, 0, 0, 0, 0, 0, 2], 65)?;
                self.feature(&[0, 0x81, first.r, first.g, first.b, 0, 0, 0, 2], 65)
            }
            Family::Dart => {
                self.write_dart(0x10, 0, first, 100, 0)?;
                self.write_dart(0x00, 0, second, 100, 0)
            }
            Family::Quadcast2S => self.write_quadcast(colors),
        }
    }
}

/// Insert a black entry at each position without an LED.
fn with_gaps(colors: &[Rgb], gaps: &[usize]) -> Vec<Rgb> {
    let mut colors = colors.iter().copied();
    (0..colors.len() + gaps.len())
        .map(|i| {
            if gaps.contains(&i) {
                Rgb::BLACK
            } else {
                colors.next().unwrap_or(Rgb::BLACK)
            }
        })
        .collect()
}

impl Protocol for HyperxProtocol {
    fn reacquire(&mut self) -> Result<()> {
        self.started = false;
        Ok(())
    }

    fn write_frame(&mut self, colors: &[Rgb]) -> Result<()> {
        self.write(colors)?;
        self.started = true;
        self.last_frame = colors.to_vec();
        Ok(())
    }

    fn set_effect(&mut self, mode: &Mode, color: Rgb, brightness: u8) -> Result<()> {
        // LED number 0x20 is all LEDs of the Pulsefire Dart.
        self.write_dart(0x20, mode.value as u8, color, brightness, 0x32)
    }

    fn keepalive(&mut self) -> Result<()> {
        let frame = std::mem::take(&mut self.last_frame);
        let result = self.write(&frame);
        self.last_frame = frame;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::peripheral::test_util::{
        assert_reacquire_sends_the_mode_again, hid_info, padded,
    };
    use crate::transport::{MockHidHandle, MockHidTransport};

    const C: Rgb = Rgb::new(1, 2, 3);

    fn controller(pid: u16) -> (Box<dyn RgbController>, MockHidHandle) {
        let model = MODELS.iter().find(|m| m.pid == pid).unwrap();
        let f = model.filters[0];
        let dev = hid_info(
            "/dev/hidraw1",
            (model.vid, pid),
            f.interface.unwrap_or(0),
            f.usage_page.unwrap_or(0),
            f.usage.unwrap_or(0),
        );
        let handle = MockHidHandle::new();
        let mut reply = [0u8; 64];
        reply[56] = 0x09;
        if model.family == Family::OriginsCore {
            handle.push_read_response(reply.to_vec());
        }
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle.clone());
        assert!(HyperXDriver.matches(&dev));
        (HyperXDriver.open(&dev, &tr).unwrap(), handle)
    }

    /// Write one frame. Return the feature reports and the output reports.
    fn frame(pid: u16, colors: &[Rgb]) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let (mut ctrl, handle) = controller(pid);
        ctrl.set_all_leds(colors).unwrap();
        let result = (handle.recorded_feature_writes(), handle.recorded_writes());
        drop(ctrl);
        result
    }

    #[test]
    fn elite_2_has_gaps_in_the_led_table() {
        let mut colors = vec![Rgb::BLACK; 128];
        colors[22] = C;
        colors[23] = C;
        let (w, _) = frame(0x1711, &colors);
        assert_eq!(w.len(), 10);
        assert_eq!(w[0], padded(&[0, 0x04, 0xF2], 65));
        let mut second = [0x81, 0, 0, 0].repeat(16);
        second.insert(0, 0);
        // Entry 22 is a key, entry 23 is a gap, and entry 24 is a key.
        second[1 + 6 * 4..1 + 9 * 4]
            .copy_from_slice(&[0x81, 1, 2, 3, 0x81, 0, 0, 0, 0x81, 1, 2, 3]);
        assert_eq!(w[2], second);
    }

    #[test]
    fn origins_sends_nine_packets() {
        let (w, _) = frame(0x16E5, &[C; 107]);
        assert_eq!(w.len(), 10);
        assert_eq!(w[0], padded(&[0, 0x04, 0xF2, 0, 0, 0, 0, 0, 0, 9], 65));
        let mut first = [0x81, 1, 2, 3].repeat(16);
        first.insert(0, 0);
        assert_eq!(w[1], first);
        // 126 entries: 14 in packet 8. Packet 9 has one black entry.
        assert_eq!(w[8][1 + 13 * 4..], [0x81, 1, 2, 3, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(w[9], padded(&[0, 0x81], 65));
    }

    #[test]
    fn origins_60_and_65_send_five_packets() {
        for (pid, leds) in [(0x1734, 71), (0x038F, 77)] {
            let (w, _) = frame(pid, &vec![C; leds]);
            assert_eq!(w.len(), 6);
            assert_eq!(w[0], padded(&[0, 0x04, 0xF2, 0, 0, 0, 0, 0, 0, 5], 65));
            let mut last = [0x81, 1, 2, 3].repeat(leds - 64);
            last.insert(0, 0);
            assert_eq!(w[5], padded(&last, 65));
        }
    }

    #[test]
    fn origins_core_writes_a_pwm_table() {
        let mut colors = vec![Rgb::BLACK; CORE_KEYS.len()];
        colors[0] = C;
        // Channel 92 is the last key: 336 + 8 + 2.
        *colors.last_mut().unwrap() = Rgb::new(4, 5, 6);
        let (features, w) = frame(0x16E6, &colors);
        assert!(features.is_empty());
        assert_eq!(w.len(), 9);
        assert_eq!(w[0], padded(&[0, 0x10], 65));
        assert_eq!(w[1], padded(&[0, 0xA7, 0, 0, 1, 0xFF], 65));
        let mut first = padded(&[0, 0xA2, 0, 0, 60], 65);
        first[5] = 2;
        first[5 + 16] = 1;
        first[5 + 32] = 3;
        assert_eq!(w[2], first);
        let mut sixth = padded(&[0, 0xA2, 5, 0, 60], 65);
        sixth[5 + 346 - 300] = 5;
        assert_eq!(w[7], sixth);
        let mut last = padded(&[0, 0xA2, 6, 0, 20], 25);
        last[5 + 362 - 360] = 4;
        last[5 + 378 - 360] = 6;
        assert_eq!(w[8], last);
    }

    #[test]
    fn origins_core_without_a_reply_is_refused() {
        let dev = hid_info("a", (KINGSTON, 0x16E6), 2, 0xFF00, 1);
        let handle = MockHidHandle::new();
        let mut tr = MockHidTransport::new();
        tr.add_device(dev.clone(), handle.clone());
        assert!(HyperXDriver.open(&dev, &tr).is_err());
        assert_eq!(handle.recorded_writes(), [padded(&[0, 0x10], 65)]);
    }

    #[test]
    fn elite_sends_channels_and_the_strip() {
        let mut colors = vec![Rgb::BLACK; 128];
        colors[0] = C;
        colors[105] = C;
        colors[106] = C;
        colors[127] = C;
        let (w, _) = frame(0x16BE, &colors);
        let channel = |id: u8, value: u8| {
            let mut r = padded(&[0x07, 0x16, id, 0xA0], 264);
            r[0x08] = value;
            r[0x95] = value;
            r
        };
        let mut strip = padded(&[0x07, 0x16, 4, 0xA0], 264);
        for (position, value) in [(0x08, 1), (0x29, 2), (0x39, 3), (0x12, 1), (0x22, 2)] {
            strip[position] = value;
        }
        strip[0x32] = 3;
        assert_eq!(w[..4], [channel(1, 1), channel(2, 2), channel(3, 3), strip]);
    }

    #[test]
    fn fps_sends_three_channels() {
        let (w, _) = frame(0x16DC, &[C; 106]);
        assert_eq!(w[0][..5], [0x07, 0x16, 1, 0xA0, 0]);
        assert_eq!(w[1][0x1E..0x21], [2, 0, 2]);
        assert_eq!(w[2][2], 3);
        assert_eq!((0x08..=0x95).count() - CHANNEL_GAPS.len(), CHANNEL_KEYS);
    }

    #[test]
    fn mice_send_direct_reports() {
        let two = [C, Rgb::new(4, 5, 6)];
        let (w, _) = frame(0x16D7, &[C]);
        assert_eq!(w[0], padded(&[7, 0x0A, 1, 2, 3, 0, 0, 0, 0xA0], 264));
        let (w, _) = frame(0x16E4, &two);
        assert_eq!(w, [padded(&[7, 0x0A, 1, 2, 3, 4, 5, 6, 0xA0], 264)]);
        let (w, _) = frame(0x1727, &[C]);
        assert_eq!(w[0], padded(&[0, 0x04, 0xF2, 0, 0, 0, 0, 0, 2], 65));
        assert_eq!(w[1], padded(&[0, 0x81, 1, 2, 3, 0, 0, 0, 2], 65));
        let mut colors = vec![C; 32];
        colors.push(Rgb::new(4, 5, 6));
        let (w, _) = frame(0x16D3, &colors);
        let mut expected = vec![7, 0x14, 0, 0xA0, 0, 0, 0, 0];
        for value in [1, 2, 3] {
            expected.extend([value; 32]);
        }
        expected.extend([0, 0, 0, 0, 4, 5, 6]);
        assert_eq!(w[0], padded(&expected, 264));
    }

    #[test]
    fn dart_sends_leds_and_effects() {
        let (mut ctrl, handle) = controller(0x16E1);
        ctrl.set_all_leds(&[C, Rgb::new(4, 5, 6)]).unwrap();
        ctrl.set_mode(2, None, Some(40)).unwrap();
        ctrl.set_mode(1, Some(C), None).unwrap();
        let w = handle.recorded_writes();
        let expected = [
            padded(&[0, 0xD2, 0x10, 0, 8, 1, 2, 3, 1, 2, 3, 100, 0], 65),
            padded(&[0, 0xD2, 0x00, 0, 8, 4, 5, 6, 4, 5, 6, 100, 0], 65),
        ];
        assert_eq!(w[..2], expected);
        assert_eq!(w[2][..5], [0, 0xD2, 0x20, 0x12, 8]);
        assert_eq!(w[2][11..13], [40, 0x32]);
        assert_eq!(
            w[3],
            padded(&[0, 0xD2, 0x20, 0x20, 8, 1, 2, 3, 1, 2, 3, 100, 0x32], 65)
        );
    }

    #[test]
    fn eve_and_origins_2_send_numbered_packets() {
        let (_, w) = frame(0x08C2, &[C; 10]);
        let mut colors = vec![0x44, 2, 0, 0];
        colors.extend([1, 2, 3].repeat(10));
        assert_eq!(
            w[..3],
            [
                padded(&[0x40, 1, 0, 0, 0xFF], 65),
                padded(&[0x44, 1, 4], 65),
                padded(&colors, 65)
            ]
        );
        let (_, w) = frame(0x0CC2, &[C; 74]);
        assert_eq!(w[0], padded(&[0x44, 1, 4], 65));
        let mut last = vec![0x44, 2, 3, 0];
        last.extend([1, 2, 3].repeat(14));
        assert_eq!(w[4], padded(&last, 65));
    }

    #[test]
    fn quadcast_waits_for_each_confirmation() {
        let (mut ctrl, handle) = controller(0x02B5);
        assert!(ctrl.set_all_leds(&[C; 108]).is_err());
        assert_eq!(handle.recorded_writes(), [padded(&[0x44, 1, 6], 64)]);
        let confirm = |command| {
            let mut reply = vec![0u8; 64];
            reply[14] = 0x44;
            reply[15] = command;
            handle.push_read_response(reply);
        };
        confirm(1);
        for _ in 0..6 {
            confirm(2);
        }
        ctrl.set_all_leds(&[C; 108]).unwrap();
        let w = handle.recorded_writes();
        assert_eq!(w.len(), 8);
        let mut last = vec![0x44, 2, 5, 0];
        last.extend([1, 2, 3].repeat(8));
        assert_eq!(w[7], padded(&last, 64));
    }

    #[test]
    fn keepalive_sends_the_last_frame_again() {
        let (mut ctrl, handle) = controller(0x16D7);
        ctrl.set_all_leds(&[C]).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let w = handle.recorded_feature_writes();
        assert!(w.len() > 1);
        assert!(w.iter().all(|r| *r == w[0]));
    }

    #[test]
    fn keyboard_interface_is_only_a_fallback() {
        let main = hid_info("a", (KINGSTON, 0x16E5), 0, 1, 6);
        let mut tr = MockHidTransport::new();
        tr.add_device(main.clone(), MockHidHandle::new());
        assert!(HyperXDriver.open(&main, &tr).is_ok());
        let vendor = hid_info("b", (KINGSTON, 0x16E5), 3, 0xFF90, 1);
        tr.add_device(vendor.clone(), MockHidHandle::new());
        assert!(HyperXDriver.open(&main, &tr).is_err());
        assert!(HyperXDriver.open(&vendor, &tr).is_ok());
        assert!(!HyperXDriver.matches(&hid_info("c", (KINGSTON, 0x16D7), 0, 1, 2)));
    }

    #[test]
    fn reacquire_sends_the_brightness_again() {
        let pids = MODELS
            .iter()
            .filter(|m| matches!(m.family, Family::OriginsCore | Family::Eve1800));
        for m in pids {
            let (mut ctrl, handle) = controller(m.pid);
            assert_reacquire_sends_the_mode_again(ctrl.as_mut(), &|| handle.recorded_writes());
        }
    }
}
