//! DDP (Distributed Display Protocol) UDP lighting controller driver.
//!
//! Encodes RGB frames into 10-byte DDP headers + up to 1440-byte RGB payloads
//! over UDP port 4048, setting the push flag (0x01) on the final fragment.

use crate::color::Rgb;
use crate::config::DdpEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{StdUdpTransport, UdpTransport};
use std::sync::Arc;

const DDP_HEADER_LEN: usize = 10;
const DDP_MAX_PAYLOAD_BYTES: usize = 1440; // 480 RGB LEDs per datagram
const DDP_FLAG_VER1: u8 = 0x40;
const DDP_FLAG_PUSH: u8 = 0x01;
const DDP_DATA_TYPE_RGB24: u8 = 0x01;

pub fn descriptor() -> DriverDescriptor {
    DriverDescriptor {
        id: "ddp-udp",
        vendor: "DDP",
        protocol: "UDP Distributed Display Protocol (port 4048)",
        devices: Vec::new(),
    }
}

pub struct DdpController {
    endpoint: DdpEndpoint,
    transport: Arc<dyn UdpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    sequence: u8,
}

impl DdpController {
    pub fn new(endpoint: DdpEndpoint) -> Self {
        Self::with_transport(endpoint, Arc::new(StdUdpTransport::new()))
    }

    pub fn with_transport(endpoint: DdpEndpoint, transport: Arc<dyn UdpTransport>) -> Self {
        let led_count = endpoint.led_count.max(1);
        let addr = format!("{}:{}", endpoint.host, endpoint.port);
        let name = if endpoint.name.is_empty() {
            format!("DDP ({})", endpoint.host)
        } else {
            endpoint.name.clone()
        };

        Self {
            endpoint,
            transport,
            info: DeviceInfo {
                driver: "ddp-udp".to_string(),
                vendor: "DDP".to_string(),
                name,
                description: format!("DDP network controller at {addr}"),
                device_type: DeviceType::Network,
                vendor_id: 0,
                product_id: 0,
                firmware: String::new(),
                serial: String::new(),
                location: addr,
            },
            zones: vec![Zone {
                name: "DDP Strip".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: led_count,
                leds_min: 1,
                leds_max: 8192,
            }],
            modes: vec![Mode::direct(0), Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
            sequence: 1,
        }
    }
}

impl RgbController for DdpController {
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
        let addr = format!("{}:{}", self.endpoint.host, self.endpoint.port);
        let mut rgb_bytes = Vec::with_capacity(colors.len() * 3);
        for c in colors {
            rgb_bytes.push(c.r);
            rgb_bytes.push(c.g);
            rgb_bytes.push(c.b);
        }

        let chunks: Vec<&[u8]> = rgb_bytes.chunks(DDP_MAX_PAYLOAD_BYTES).collect();
        let total_chunks = chunks.len();
        let mut byte_offset: u32 = 0;

        for (idx, chunk) in chunks.into_iter().enumerate() {
            let is_last = idx + 1 == total_chunks;
            let mut pkt = Vec::with_capacity(DDP_HEADER_LEN + chunk.len());
            pkt.push(DDP_FLAG_VER1 | if is_last { DDP_FLAG_PUSH } else { 0 });
            pkt.push(self.sequence & 0x0F);
            pkt.push(DDP_DATA_TYPE_RGB24);
            pkt.push(0x01); // Default output ID
            pkt.extend_from_slice(&byte_offset.to_be_bytes());
            pkt.extend_from_slice(&(chunk.len() as u16).to_be_bytes());
            pkt.extend_from_slice(chunk);
            self.transport.send_to(&addr, &pkt)?;
            byte_offset += chunk.len() as u32;
        }
        self.sequence = if self.sequence >= 15 {
            1
        } else {
            self.sequence + 1
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockUdpTransport;

    #[test]
    fn ddp_chunks_1440_bytes_and_sets_push_on_final_packet() {
        let udp = Arc::new(MockUdpTransport::new());
        let ep = DdpEndpoint {
            host: "192.168.1.75".into(),
            port: 4048,
            led_count: 500,
            name: "DDP Matrix".into(),
        };
        let mut ctrl = DdpController::with_transport(ep, udp.clone());
        ctrl.set_zone_leds(0, &[Rgb::new(0xAA, 0x55, 0x11); 500])
            .unwrap();

        let pkts = udp.recorded_packets();
        // 500 LEDs = 1500 bytes => 1440 + 60 = 2 packets
        assert_eq!(pkts.len(), 2);
        assert_eq!(pkts[0].1[0], 0x40); // no push on first
        assert_eq!(pkts[1].1[0], 0x41); // push on last
        assert_eq!(
            u32::from_be_bytes(pkts[1].1[4..8].try_into().unwrap()),
            1440
        );
        assert_eq!(u16::from_be_bytes([pkts[1].1[8], pkts[1].1[9]]), 60);
        assert_eq!(&pkts[0].1[10..13], &[0xAA, 0x55, 0x11]);
    }
}
