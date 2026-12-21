//! NZXT Kraken X42/X52/X62/X72 and Kraken M22 (third generation) USB HID driver.
//!
//! References:
//! - liquidctl `liquidctl/driver/kraken2.py` (https://github.com/liquidctl/liquidctl)
//! - OpenRGB `Controllers/NZXTKrakenController/NZXTKrakenController.cpp`
//!   (https://gitlab.com/CalcProgrammer1/OpenRGB)
//!
//! Lighting frame (65 bytes, report ID 0x02):
//! `[0x02, 0x4C, channel | direction, mode, speed | (step << 5), logo G R B,
//!   ring 8 x (R G B), 0 padding]`.
//! Channel 0 (sync) sets the logo and the ring in one frame. The logo color
//! is in GRB order. The ring colors are in RGB order.

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, ModeCapabilities, Result, RgbController, Zone,
    ZoneType,
};
use crate::drivers::{DriverDescriptor, HidDriverPlugin, SupportedDevice};
use crate::transport::{HidDeviceHandle, HidDeviceInfo, HidTransport};

pub const NZXT_VID: u16 = 0x1E71;
const PACKET_LEN: usize = 65;
const REPORT_ID: u8 = 0x02;
const CMD_LIGHTING: u8 = 0x4C;
const CHANNEL_SYNC: u8 = 0x00;
const RING_LEDS: usize = 8;
const SPEED_NORMAL: u8 = 0x02;

const MODE_FIXED: u16 = 0x00;
const MODE_FADING: u16 = 0x01;
const MODE_SPECTRUM_WAVE: u16 = 0x02;
const MODE_BREATHING: u16 = 0x06;
const MODE_PULSE: u16 = 0x07;
/// Internal value for the direct mode. It sends `MODE_FIXED` on the wire.
const MODE_DIRECT: u16 = 0x100;

const SUPPORTED: &[SupportedDevice] = &[
    SupportedDevice {
        vendor: "NZXT",
        model: "Kraken X42/X52/X62/X72",
        vendor_id: NZXT_VID,
        product_id: 0x170E,
    },
    SupportedDevice {
        vendor: "NZXT",
        model: "Kraken M22",
        vendor_id: NZXT_VID,
        product_id: 0x1715,
    },
];

pub struct NzxtKraken2Driver;

impl HidDriverPlugin for NzxtKraken2Driver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            id: "nzxt-kraken2",
            vendor: "NZXT",
            protocol: "NZXT Kraken X/M gen 3 HID reports (0x02 0x4C)",
            devices: SUPPORTED.to_vec(),
        }
    }

    fn matches(&self, dev: &HidDeviceInfo) -> bool {
        dev.vendor_id == NZXT_VID && SUPPORTED.iter().any(|d| d.product_id == dev.product_id)
    }

    fn open(
        &self,
        dev: &HidDeviceInfo,
        transport: &dyn HidTransport,
    ) -> Result<Box<dyn RgbController>> {
        let handle = transport.open_path(&dev.path)?;
        Ok(Box::new(NzxtKraken2Controller::new(dev, handle)))
    }
}

pub struct NzxtKraken2Controller {
    handle: Box<dyn HidDeviceHandle>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    /// Index 0 is the logo. Indexes 1..=8 are the ring.
    leds: [Rgb; 1 + RING_LEDS],
}

impl NzxtKraken2Controller {
    pub fn new(dev: &HidDeviceInfo, handle: Box<dyn HidDeviceHandle>) -> Self {
        let model = SUPPORTED
            .iter()
            .find(|d| d.product_id == dev.product_id)
            .map(|d| d.model)
            .unwrap_or("Kraken");
        let mut static_mode = Mode::hardware_effect("Static", MODE_FIXED, true);
        static_mode.capabilities = ModeCapabilities {
            mode_specific_color: true,
            ..Default::default()
        };
        Self {
            handle,
            info: DeviceInfo {
                driver: "nzxt-kraken2".to_string(),
                vendor: "NZXT".to_string(),
                name: format!("NZXT {model}"),
                description: "NZXT Kraken AIO liquid cooler with RGB logo and ring".to_string(),
                device_type: DeviceType::Cooler,
                vendor_id: dev.vendor_id,
                product_id: dev.product_id,
                firmware: String::new(),
                serial: dev.serial_number.clone(),
                location: dev.path.clone(),
            },
            zones: vec![
                Zone {
                    name: "Logo".to_string(),
                    zone_type: ZoneType::Single,
                    leds_count: 1,
                    leds_min: 1,
                    leds_max: 1,
                },
                Zone {
                    name: "Ring".to_string(),
                    zone_type: ZoneType::Linear,
                    leds_count: RING_LEDS,
                    leds_min: RING_LEDS,
                    leds_max: RING_LEDS,
                },
            ],
            modes: vec![
                Mode::direct(MODE_DIRECT),
                static_mode,
                Mode::hardware_effect("Breathing", MODE_BREATHING, true),
                Mode::hardware_effect("Pulse", MODE_PULSE, true),
                Mode::hardware_effect("Fading", MODE_FADING, true),
                Mode::hardware_effect("Spectrum Wave", MODE_SPECTRUM_WAVE, false),
            ],
            active_mode: 0,
            leds: [Rgb::BLACK; 1 + RING_LEDS],
        }
    }

    fn write_frame(&mut self, mode: u8, leds: &[Rgb; 1 + RING_LEDS]) -> Result<()> {
        let mut pkt = [0u8; PACKET_LEN];
        pkt[0] = REPORT_ID;
        pkt[1] = CMD_LIGHTING;
        pkt[2] = CHANNEL_SYNC;
        pkt[3] = mode;
        pkt[4] = SPEED_NORMAL; // step 0
        let logo = leds[0];
        pkt[5] = logo.g;
        pkt[6] = logo.r;
        pkt[7] = logo.b;
        for (i, c) in leds[1..].iter().enumerate() {
            let off = 8 + i * 3;
            pkt[off] = c.r;
            pkt[off + 1] = c.g;
            pkt[off + 2] = c.b;
        }
        self.handle.write(&pkt)?;
        Ok(())
    }
}

impl RgbController for NzxtKraken2Controller {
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
            .get(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, len))?;
        if new_size != zone.leds_count {
            return Err(ControllerError::InvalidZoneSize {
                zone: zone.name.clone(),
                size: new_size,
                min: zone.leds_min,
                max: zone.leds_max,
            });
        }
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
                let leds = self.leds;
                self.write_frame(MODE_FIXED as u8, &leds)?;
            }
            return Ok(());
        }
        let c = if mode.capabilities.mode_specific_color {
            color.unwrap_or(Rgb::new(0xFF, 0xFF, 0xFF))
        } else {
            Rgb::BLACK
        };
        self.write_frame(mode.value as u8, &[c; 1 + RING_LEDS])
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        let range = match zone_idx {
            0 => 0..1,
            1 => 1..1 + RING_LEDS,
            _ => return Err(ControllerError::InvalidZone(zone_idx, self.zones.len())),
        };
        for (dst, &src) in self.leds[range].iter_mut().zip(colors) {
            *dst = src;
        }
        self.active_mode = 0;
        let leds = self.leds;
        self.write_frame(MODE_FIXED as u8, &leds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockHidHandle, MockHidTransport};

    fn dev() -> HidDeviceInfo {
        HidDeviceInfo {
            path: "/dev/hidraw21".into(),
            vendor_id: NZXT_VID,
            product_id: 0x170E,
            serial_number: String::new(),
            manufacturer: "NZXT".into(),
            product: "Kraken X62".into(),
            interface_number: 0,
            usage_page: 0xFF00,
            usage: 0x0001,
        }
    }

    #[test]
    fn kraken2_direct_frame_matches_liquidctl_super_fixed() {
        let mut tr = MockHidTransport::new();
        let handle = MockHidHandle::new();
        tr.add_device(dev(), handle.clone());
        let devs = tr.enumerate().unwrap();
        assert!(NzxtKraken2Driver.matches(&devs[0]));
        let mut ctrl = NzxtKraken2Driver.open(&devs[0], &tr).unwrap();
        let mut colors = vec![Rgb::new(0x11, 0x22, 0x33)];
        colors.extend((0..8u8).map(|i| Rgb::new(0x40 + i, 0x50 + i, 0x60 + i)));
        ctrl.set_all_leds(&colors).unwrap();
        let w = handle.recorded_writes();
        // set_all_leds writes the logo zone, then the ring zone.
        assert_eq!(w.len(), 2);
        let pkt = &w[1];
        assert_eq!(pkt.len(), PACKET_LEN);
        assert_eq!(&pkt[0..5], &[0x02, 0x4C, 0x00, 0x00, 0x02]);
        assert_eq!(&pkt[5..8], &[0x22, 0x11, 0x33]); // logo GRB
        assert_eq!(&pkt[8..11], &[0x40, 0x50, 0x60]); // ring LED 0 RGB
        assert_eq!(&pkt[29..32], &[0x47, 0x57, 0x67]); // ring LED 7
        assert!(pkt[32..].iter().all(|&b| b == 0));
    }

    #[test]
    fn kraken2_hardware_modes_use_reference_mode_bytes() {
        let handle = MockHidHandle::new();
        let mut ctrl = NzxtKraken2Controller::new(&dev(), Box::new(handle.clone()));
        let breathing = ctrl.find_mode("Breathing").unwrap();
        ctrl.set_mode(breathing, Some(Rgb::new(0xFF, 0x00, 0x00)), None)
            .unwrap();
        let wave = ctrl.find_mode("Spectrum Wave").unwrap();
        ctrl.set_mode(wave, None, None).unwrap();
        let w = handle.recorded_writes();
        assert_eq!(&w[0][0..5], &[0x02, 0x4C, 0x00, 0x06, 0x02]);
        assert_eq!(&w[0][5..8], &[0x00, 0xFF, 0x00]); // logo GRB
        assert_eq!(&w[0][8..11], &[0xFF, 0x00, 0x00]); // ring RGB
        assert_eq!(w[1][3], 0x02);
    }

    #[test]
    fn kraken2_direct_black_turns_all_leds_off() {
        let handle = MockHidHandle::new();
        let mut ctrl = NzxtKraken2Controller::new(&dev(), Box::new(handle.clone()));
        ctrl.set_mode(0, Some(Rgb::BLACK), None).unwrap();
        let w = handle.recorded_writes();
        assert_eq!(w.len(), 1);
        assert_eq!(w[0][3], 0x00);
        assert!(w[0][5..].iter().all(|&b| b == 0));
    }
}
