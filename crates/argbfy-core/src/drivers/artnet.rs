//! Art-Net 4 (ArtDMX) UDP lighting controller driver (port 6454).
//!
//! Encodes RGB frames into ArtDMX packets (opcode 0x5000, ProtVer 14),
//! splitting across sequential universes at 170 RGB LEDs per universe.

use crate::color::Rgb;
use crate::config::ArtNetEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{StdUdpTransport, UdpTransport};
use std::sync::Arc;

const ARTNET_LEDS_PER_UNIVERSE: usize = 170;
const ARTNET_OPCODE_DMX: u16 = 0x5000;
const ARTNET_PROT_VER: u16 = 14;

pub fn descriptor() -> DriverDescriptor {
    DriverDescriptor {
        id: "artnet-dmx",
        vendor: "Art-Net",
        protocol: "UDP Art-Net 4 ArtDMX (port 6454)",
        devices: Vec::new(),
    }
}

pub struct ArtNetController {
    endpoint: ArtNetEndpoint,
    transport: Arc<dyn UdpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    sequence: u8,
}

impl ArtNetController {
    pub fn new(endpoint: ArtNetEndpoint) -> Self {
        Self::with_transport(endpoint, Arc::new(StdUdpTransport::new()))
    }

    pub fn with_transport(endpoint: ArtNetEndpoint, transport: Arc<dyn UdpTransport>) -> Self {
        let led_count = endpoint.led_count.max(1);
        let addr = format!("{}:{}", endpoint.host, endpoint.port);
        let name = if endpoint.name.is_empty() {
            format!("Art-Net {} (U{})", endpoint.host, endpoint.universe)
        } else {
            endpoint.name.clone()
        };

        // Two universes on one host need different keys for their saved sizes.
        let location = format!("{addr}/universe-{}", endpoint.universe);
        Self {
            endpoint,
            transport,
            info: DeviceInfo {
                driver: "artnet-dmx".to_string(),
                vendor: "Art-Net".to_string(),
                name,
                description: format!("Art-Net 4 controller at {addr}"),
                device_type: DeviceType::Network,
                vendor_id: 0,
                product_id: 0,
                firmware: String::new(),
                serial: String::new(),
                location,
            },
            zones: vec![Zone {
                name: "ArtDMX Strip".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: led_count,
                leds_min: 1,
                leds_max: 4096,
            }],
            modes: vec![Mode::direct(0), Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
            sequence: 1,
        }
    }

    fn build_artdmx_packet(universe: u16, sequence: u8, dmx: &[u8]) -> Vec<u8> {
        // Art-Net spec requires even DMX length >= 2
        let mut payload = dmx.to_vec();
        if payload.len() < 2 {
            payload.resize(2, 0);
        }
        if !payload.len().is_multiple_of(2) {
            payload.push(0);
        }
        let mut pkt = Vec::with_capacity(18 + payload.len());
        pkt.extend_from_slice(b"Art-Net\0");
        pkt.extend_from_slice(&ARTNET_OPCODE_DMX.to_le_bytes());
        pkt.extend_from_slice(&ARTNET_PROT_VER.to_be_bytes());
        pkt.push(sequence);
        pkt.push(0x00); // Physical port
        pkt.extend_from_slice(&universe.to_le_bytes());
        pkt.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        pkt.extend_from_slice(&payload);
        pkt
    }
}

impl RgbController for ArtNetController {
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
        for (u_idx, chunk) in colors.chunks(ARTNET_LEDS_PER_UNIVERSE).enumerate() {
            let mut dmx = Vec::with_capacity(chunk.len() * 3);
            for c in chunk {
                dmx.push(c.r);
                dmx.push(c.g);
                dmx.push(c.b);
            }
            let universe = self.endpoint.universe.saturating_add(u_idx as u16);
            let pkt = Self::build_artdmx_packet(universe, self.sequence, &dmx);
            self.transport.send_to(&addr, &pkt)?;
        }
        self.sequence = if self.sequence == 255 {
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
    fn artnet_encodes_artdmx_header_and_multi_universe() {
        let udp = Arc::new(MockUdpTransport::new());
        let ep = ArtNetEndpoint {
            host: "192.168.1.80".into(),
            port: 6454,
            universe: 2,
            led_count: 175,
            name: "Studio Truss".into(),
        };
        let mut ctrl = ArtNetController::with_transport(ep, udp.clone());
        ctrl.set_zone_leds(0, &[Rgb::new(0x01, 0x02, 0x03); 175])
            .unwrap();

        let pkts = udp.recorded_packets();
        assert_eq!(pkts.len(), 2);
        assert_eq!(&pkts[0].1[0..8], b"Art-Net\0");
        assert_eq!(u16::from_le_bytes([pkts[0].1[8], pkts[0].1[9]]), 0x5000);
        assert_eq!(u16::from_be_bytes([pkts[0].1[10], pkts[0].1[11]]), 14);
        assert_eq!(u16::from_le_bytes([pkts[0].1[14], pkts[0].1[15]]), 2);
        assert_eq!(u16::from_le_bytes([pkts[1].1[14], pkts[1].1[15]]), 3);
        assert_eq!(&pkts[0].1[18..21], &[0x01, 0x02, 0x03]);
    }
}
