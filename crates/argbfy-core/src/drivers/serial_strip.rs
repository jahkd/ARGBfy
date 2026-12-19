//! USB-Serial LED strip driver supporting Adalight and TPM2 protocols.
//!
//! Covers Arduino, ESP8266/ESP32, RP2040, and custom case/desk ARGB strips:
//! - Adalight: ['A', 'd', 'a', hi, lo, hi ^ lo ^ 0x55, R0, G0, B0, ...]
//! - TPM2:     [0xC9, 0xDA, len_hi, len_lo, R0, G0, B0, ..., 0x36]

use crate::color::Rgb;
use crate::config::{SerialStripConfig, SerialStripProtocol};
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{SerialPortHandle, SerialTransport};

pub fn descriptor_adalight() -> DriverDescriptor {
    DriverDescriptor {
        id: "serial-adalight",
        vendor: "Adalight",
        protocol: "USB-Serial Adalight ('Ada' header + XOR checksum)",
        devices: Vec::new(),
    }
}

pub fn descriptor_tpm2() -> DriverDescriptor {
    DriverDescriptor {
        id: "serial-tpm2",
        vendor: "TPM2",
        protocol: "USB-Serial TPM2 (0xC9 0xDA ... 0x36)",
        devices: Vec::new(),
    }
}

pub struct SerialStripController {
    handle: Box<dyn SerialPortHandle>,
    protocol: SerialStripProtocol,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl SerialStripController {
    pub fn open(cfg: &SerialStripConfig, transport: &dyn SerialTransport) -> Result<Self> {
        let handle = transport.open(&cfg.port, cfg.baud_rate)?;
        let led_count = cfg.led_count.max(1);
        let (driver_id, vendor, proto_label) = match cfg.protocol {
            SerialStripProtocol::Adalight => ("serial-adalight", "Adalight", "Adalight"),
            SerialStripProtocol::Tpm2 => ("serial-tpm2", "TPM2", "TPM2"),
        };
        let name = if cfg.name.is_empty() {
            format!("{proto_label} Strip ({})", cfg.port)
        } else {
            cfg.name.clone()
        };

        Ok(Self {
            handle,
            protocol: cfg.protocol,
            info: DeviceInfo {
                driver: driver_id.to_string(),
                vendor: vendor.to_string(),
                name,
                description: format!("{proto_label} serial LED strip on {}", cfg.port),
                device_type: DeviceType::LedStrip,
                vendor_id: 0,
                product_id: 0,
                firmware: String::new(),
                serial: String::new(),
                location: cfg.port.clone(),
            },
            zones: vec![Zone {
                name: "Serial Strip".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: led_count,
                leds_min: 1,
                leds_max: 2048,
            }],
            modes: vec![Mode::direct(0), Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
        })
    }

    fn encode_frame(&self, colors: &[Rgb]) -> Vec<u8> {
        match self.protocol {
            SerialStripProtocol::Adalight => {
                let count = colors.len().saturating_sub(1);
                let hi = ((count >> 8) & 0xFF) as u8;
                let lo = (count & 0xFF) as u8;
                let chk = hi ^ lo ^ 0x55;
                let mut frame = Vec::with_capacity(6 + colors.len() * 3);
                frame.extend_from_slice(&[b'A', b'd', b'a', hi, lo, chk]);
                for c in colors {
                    frame.push(c.r);
                    frame.push(c.g);
                    frame.push(c.b);
                }
                frame
            }
            SerialStripProtocol::Tpm2 => {
                let data_len = (colors.len() * 3).min(u16::MAX as usize) as u16;
                let mut frame = Vec::with_capacity(5 + data_len as usize);
                frame.push(0xC9);
                frame.push(0xDA);
                frame.extend_from_slice(&data_len.to_be_bytes());
                for c in colors.iter().take((data_len / 3) as usize) {
                    frame.push(c.r);
                    frame.push(c.g);
                    frame.push(c.b);
                }
                frame.push(0x36);
                frame
            }
        }
    }
}

impl RgbController for SerialStripController {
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
        let z = self
            .zones
            .get_mut(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, len))?;
        if new_size < z.leds_min || new_size > z.leds_max {
            return Err(ControllerError::InvalidZoneSize {
                zone: z.name.clone(),
                size: new_size,
                min: z.leds_min,
                max: z.leds_max,
            });
        }
        z.leds_count = new_size;
        Ok(())
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        brightness_pct: Option<u8>,
    ) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        let fill = if self.modes[mode_idx].name == "Off" {
            Rgb::BLACK
        } else {
            let base = color.unwrap_or(Rgb::WHITE);
            match brightness_pct {
                Some(pct) => base.scale_luminosity(pct, crate::color::LuminosityCurve::Perceptual),
                None => base,
            }
        };
        let count = self.zones[0].leds_count;
        self.set_zone_leds(0, &vec![fill; count])
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        if colors.is_empty() {
            return Ok(());
        }
        let frame = self.encode_frame(colors);
        self.handle.write_all(&frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockSerialHandle, MockSerialTransport};

    #[test]
    fn adalight_encodes_magic_count_xor_checksum_and_rgb() {
        let mut transport = MockSerialTransport::new();
        let handle = MockSerialHandle::new();
        transport.add_port("/dev/ttyUSB0", handle.clone());

        let cfg = SerialStripConfig {
            port: "/dev/ttyUSB0".into(),
            protocol: SerialStripProtocol::Adalight,
            baud_rate: 115_200,
            led_count: 2,
            name: "Case Strip".into(),
        };
        let mut ctrl = SerialStripController::open(&cfg, &transport).unwrap();
        ctrl.set_zone_leds(0, &[Rgb::new(1, 2, 3), Rgb::new(4, 5, 6)])
            .unwrap();

        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 1);
        // count - 1 = 1 => hi=0, lo=1, chk = 0 ^ 1 ^ 0x55 = 0x54
        assert_eq!(
            writes[0],
            vec![b'A', b'd', b'a', 0x00, 0x01, 0x54, 1, 2, 3, 4, 5, 6]
        );
    }

    #[test]
    fn tpm2_encodes_frame_header_length_rgb_and_end_byte() {
        let mut transport = MockSerialTransport::new();
        let handle = MockSerialHandle::new();
        transport.add_port("/dev/ttyACM0", handle.clone());

        let cfg = SerialStripConfig {
            port: "/dev/ttyACM0".into(),
            protocol: SerialStripProtocol::Tpm2,
            baud_rate: 115_200,
            led_count: 2,
            name: "Desk TPM2".into(),
        };
        let mut ctrl = SerialStripController::open(&cfg, &transport).unwrap();
        ctrl.set_zone_leds(0, &[Rgb::new(10, 20, 30), Rgb::new(40, 50, 60)])
            .unwrap();

        let writes = handle.recorded_writes();
        assert_eq!(writes.len(), 1);
        assert_eq!(
            writes[0],
            vec![0xC9, 0xDA, 0x00, 0x06, 10, 20, 30, 40, 50, 60, 0x36]
        );
    }
}
