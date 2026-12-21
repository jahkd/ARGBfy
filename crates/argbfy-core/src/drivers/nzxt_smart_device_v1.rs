//! NZXT Smart Device V1 (1E71:1714) USB HID driver. NZXT H500i, H700i, and
//! other "i" cases from 2018 include this device.
//!
//! References:
//! - liquidctl `liquidctl/driver/smart_device.py`, class `SmartDevice`
//!   (https://github.com/liquidctl/liquidctl)
//! - OpenRGB `Controllers/NZXTHue1Controller/NZXTHue1Controller.cpp`
//!   (https://gitlab.com/CalcProgrammer1/OpenRGB)
//!
//! Initialization: write `[0x01, 0x5C]` (detect accessories), then
//! `[0x01, 0x5D]` (start status reports). A 21-byte status report holds the
//! accessory count at byte 0x11. Byte 0x10 >> 3 holds the accessory type.
//! Type 0 is a HUE+ strip with 10 LEDs. Type 1 is an Aer RGB fan with 8 LEDs.
//!
//! A lighting update is two 65-byte reports. The device has 40 LED slots in
//! GRB order (120 bytes):
//! - `[0x02, 0x4B, mode, direction, speed | (step << 5), bytes 0..57]`
//! - `[0x03, bytes 57..120]`

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, ModeCapabilities, Result, RgbController, Zone,
    ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const NZXT_VID: u16 = 0x1E71;
pub const SMART_DEVICE_V1_PID: u16 = 0x1714;
const PACKET_LEN: usize = 65;
const STATUS_LEN: usize = 21;
const MAX_LEDS: usize = 40;
const FIRST_PACKET_BYTES: usize = 57;
const SPEED_NORMAL: u8 = 0x02;
const STATUS_READ_ATTEMPTS: usize = 3;
const STATUS_TIMEOUT_MS: i32 = 200;

const MODE_FIXED: u16 = 0x00;
const MODE_FADING: u16 = 0x01;
const MODE_SPECTRUM_WAVE: u16 = 0x02;
const MODE_PULSE: u16 = 0x06;
const MODE_BREATHING: u16 = 0x07;
const MODE_CANDLE: u16 = 0x09;
/// Internal value for the direct mode. It sends `MODE_FIXED` on the wire.
const MODE_DIRECT: u16 = 0x100;

const SUPPORTED: &[SupportedDevice] = &[SupportedDevice {
    vendor: "NZXT",
    model: "Smart Device V1",
    vendor_id: NZXT_VID,
    product_id: SMART_DEVICE_V1_PID,
}];

pub struct NzxtSmartDeviceV1Driver;

impl HidDriverPlugin for NzxtSmartDeviceV1Driver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "nzxt-smart-device-v1",
            vendor: "NZXT",
            protocol: "NZXT Smart Device V1 HID reports (0x02 0x4B / 0x03)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        dev.vendor_id == NZXT_VID && dev.product_id == SMART_DEVICE_V1_PID
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(NzxtSmartDeviceV1Controller::new(dev, handle)?))
    }
}

pub struct NzxtSmartDeviceV1Controller {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

/// Returns the LED count from a status report, or `None` if the report is
/// too short or has no accessories.
fn led_count_from_status(status: &[u8]) -> Option<usize> {
    if status.len() < STATUS_LEN {
        return None;
    }
    let count = usize::from(status[0x11]);
    if count == 0 {
        return None;
    }
    let per_accessory = if status[0x10] >> 3 == 0 { 10 } else { 8 };
    Some((count * per_accessory).min(MAX_LEDS))
}

impl NzxtSmartDeviceV1Controller {
    pub fn new(dev: &HidDeviceInfo, mut handle: Box<dyn HidDeviceHandle>) -> Result<Self> {
        let mut pkt = [0u8; PACKET_LEN];
        pkt[0] = 0x01;
        pkt[1] = 0x5C;
        handle.write(&pkt)?;
        pkt[1] = 0x5D;
        handle.write(&pkt)?;

        let mut firmware = String::new();
        let mut led_count = MAX_LEDS;
        let mut status = [0u8; PACKET_LEN];
        for _ in 0..STATUS_READ_ATTEMPTS {
            let n = handle.read_timeout(&mut status, STATUS_TIMEOUT_MS)?;
            if n >= STATUS_LEN {
                firmware = format!("{}.{}", status[0x0B], status[0x0E]);
                if let Some(count) = led_count_from_status(&status[..n]) {
                    led_count = count;
                }
                break;
            }
        }

        let mut static_mode = Mode::hardware_effect("Static", MODE_FIXED, true);
        static_mode.capabilities = ModeCapabilities {
            mode_specific_color: true,
            ..Default::default()
        };
        Ok(Self {
            handle,
            info: DeviceInfo {
                driver: "nzxt-smart-device-v1".to_string(),
                vendor: "NZXT".to_string(),
                name: "NZXT Smart Device V1".to_string(),
                description: "NZXT Smart Device V1 fan and LED controller".to_string(),
                device_type: DeviceType::FanHub,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware,
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones: vec![Zone {
                name: "LED Channel".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: led_count,
                leds_min: 0,
                leds_max: MAX_LEDS,
            }],
            modes: vec![
                Mode::direct(MODE_DIRECT),
                static_mode,
                Mode::hardware_effect("Breathing", MODE_BREATHING, true),
                Mode::hardware_effect("Pulse", MODE_PULSE, true),
                Mode::hardware_effect("Fading", MODE_FADING, true),
                Mode::hardware_effect("Candle", MODE_CANDLE, true),
                Mode::hardware_effect("Spectrum Wave", MODE_SPECTRUM_WAVE, false),
            ],
            active_mode: 0,
            leds: vec![Rgb::BLACK; MAX_LEDS],
        })
    }

    /// Writes all 40 LED slots. Slots past the zone size are black.
    fn write_frame(&mut self, mode: u8, leds: &[Rgb]) -> Result<()> {
        let mut data = [0u8; MAX_LEDS * 3];
        for (i, c) in leds.iter().take(MAX_LEDS).enumerate() {
            data[i * 3] = c.g;
            data[i * 3 + 1] = c.r;
            data[i * 3 + 2] = c.b;
        }
        let mut first = [0u8; PACKET_LEN];
        first[0] = 0x02;
        first[1] = 0x4B;
        first[2] = mode;
        first[3] = 0x00; // forward direction
        first[4] = SPEED_NORMAL; // step 0
        first[5..5 + FIRST_PACKET_BYTES].copy_from_slice(&data[..FIRST_PACKET_BYTES]);
        self.handle.write(&first)?;

        let mut second = [0u8; PACKET_LEN];
        second[0] = 0x03;
        let rest = &data[FIRST_PACKET_BYTES..];
        second[1..1 + rest.len()].copy_from_slice(rest);
        self.handle.write(&second)?;
        Ok(())
    }

    fn flush_direct(&mut self) -> Result<()> {
        let count = self.zones[0].leds_count;
        let mut frame = [Rgb::BLACK; MAX_LEDS];
        frame[..count].copy_from_slice(&self.leds[..count]);
        self.write_frame(MODE_FIXED as u8, &frame)
    }
}

impl RgbController for NzxtSmartDeviceV1Controller {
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
        let len = self.zones.len();
        let zone = self
            .zones
            .get_mut(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, len))?;
        if new_size < zone.leds_min || new_size > zone.leds_max {
            return Err(ControllerError::InvalidZoneSize {
                zone: zone.name.clone(),
                size: new_size,
                min: zone.leds_min,
                max: zone.leds_max,
            });
        }
        zone.leds_count = new_size;
        Ok(())
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        _brightness_pct: Option<u8>,
    ) -> Result<()> {
        let mode = self.modes.get(mode_idx).cloned().ok_or_else(|| {
            ControllerError::UnsupportedMode(mode_idx.to_string(), self.info.name.clone())
        })?;
        self.active_mode = mode_idx;
        if mode.value == MODE_DIRECT {
            if let Some(c) = color {
                self.leds.fill(c);
                self.flush_direct()?;
            }
            return Ok(());
        }
        let c = if mode.capabilities.mode_specific_color {
            color.unwrap_or(Rgb::new(0xFF, 0xFF, 0xFF))
        } else {
            Rgb::BLACK
        };
        self.write_frame(mode.value as u8, &[c; MAX_LEDS])
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, self.zones.len()));
        }
        let count = self.zones[0].leds_count;
        for (dst, &src) in self.leds[..count].iter_mut().zip(colors) {
            *dst = src;
        }
        self.active_mode = 0;
        self.flush_direct()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockHidHandle, MockHidTransport};

    fn dev() -> HidDeviceInfo {
        HidDeviceInfo {
            path: "/dev/hidraw22".into(),
            vendor_id: NZXT_VID,
            product_id: SMART_DEVICE_V1_PID,
            serial_number: String::new(),
            manufacturer: "NZXT".into(),
            product: "Smart Device".into(),
            interface_number: 0,
            usage_page: 0xFF00,
            usage: 0x0001,
        }
    }

    fn status(count: u8, type_bits: u8) -> Vec<u8> {
        let mut s = vec![0u8; STATUS_LEN];
        s[0x0B] = 1;
        s[0x0E] = 6;
        s[0x10] = type_bits << 3;
        s[0x11] = count;
        s
    }

    #[test]
    fn smart_device_v1_init_reads_accessories() {
        let mut tr = MockHidTransport::new();
        let handle = MockHidHandle::new();
        handle.push_read_response(status(2, 1)); // 2 Aer RGB fans
        tr.add_device(dev(), handle.clone());
        let devs = tr.enumerate().unwrap();
        assert!(NzxtSmartDeviceV1Driver.matches(&devs[0]));
        let ctrl = NzxtSmartDeviceV1Driver.open(&devs[0], &tr).unwrap();
        assert_eq!(ctrl.total_leds(), 16);
        assert_eq!(ctrl.info().firmware, "1.6");
        let w = handle.recorded_writes();
        assert_eq!(w.len(), 2);
        assert_eq!(&w[0][0..2], &[0x01, 0x5C]);
        assert_eq!(&w[1][0..2], &[0x01, 0x5D]);
        assert!(w.iter().all(|p| p.len() == PACKET_LEN));
    }

    #[test]
    fn smart_device_v1_strip_count_and_fallback() {
        assert_eq!(led_count_from_status(&status(3, 0)), Some(30));
        assert_eq!(led_count_from_status(&status(5, 0)), Some(40));
        assert_eq!(led_count_from_status(&status(0, 0)), None);
        assert_eq!(led_count_from_status(&[0u8; 4]), None);
        let handle = MockHidHandle::new();
        let ctrl = NzxtSmartDeviceV1Controller::new(&dev(), Box::new(handle)).unwrap();
        assert_eq!(ctrl.total_leds(), MAX_LEDS);
    }

    #[test]
    fn smart_device_v1_direct_frame_splits_grb_at_byte_57() {
        let handle = MockHidHandle::new();
        let mut ctrl = NzxtSmartDeviceV1Controller::new(&dev(), Box::new(handle.clone())).unwrap();
        let colors: Vec<Rgb> = (0..40u8).map(|i| Rgb::new(i, 0x80 | i, 0xC0)).collect();
        ctrl.set_zone_leds(0, &colors).unwrap();
        let w = handle.recorded_writes();
        assert_eq!(w.len(), 4);
        let (a, b) = (&w[2], &w[3]);
        assert_eq!(&a[0..5], &[0x02, 0x4B, 0x00, 0x00, 0x02]);
        assert_eq!(&a[5..8], &[0x80, 0x00, 0xC0]); // LED 0 GRB
        assert_eq!(&a[59..62], &[0x92, 0x12, 0xC0]); // LED 18
        assert!(a[62..].iter().all(|&x| x == 0));
        assert_eq!(b[0], 0x03);
        assert_eq!(&b[1..4], &[0x93, 0x13, 0xC0]); // LED 19
        assert_eq!(&b[61..64], &[0xA7, 0x27, 0xC0]); // LED 39
        assert_eq!(b[64], 0);
    }

    #[test]
    fn smart_device_v1_hardware_mode_and_black_slots() {
        let handle = MockHidHandle::new();
        handle.push_read_response(status(1, 1)); // 8 LEDs
        let mut ctrl = NzxtSmartDeviceV1Controller::new(&dev(), Box::new(handle.clone())).unwrap();
        ctrl.set_mode(0, Some(Rgb::new(0x10, 0x20, 0x30)), None)
            .unwrap();
        let w = handle.recorded_writes();
        assert_eq!(&w[2][5..8], &[0x20, 0x10, 0x30]);
        assert_eq!(&w[2][26..29], &[0x20, 0x10, 0x30]); // LED 7
        assert!(w[2][29..].iter().all(|&x| x == 0)); // LED 8+ black
        let breathing = ctrl.find_mode("Breathing").unwrap();
        ctrl.set_mode(breathing, Some(Rgb::new(0xFF, 0, 0)), None)
            .unwrap();
        let w = handle.recorded_writes();
        assert_eq!(w[4][2], 0x07);
        assert_eq!(&w[4][5..8], &[0x00, 0xFF, 0x00]);
    }
}
