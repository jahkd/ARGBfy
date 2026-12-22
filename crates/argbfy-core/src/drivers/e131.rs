//! E1.31 (sACN / ANSI E1.31-2018) UDP lighting controller driver.
//!
//! Splits LED arrays across sequential DMX universes (170 RGB LEDs / 510 channels per universe)
//! with compliant Root, Framing, and DMP headers over UDP port 5568.

use crate::color::Rgb;
use crate::config::E131Endpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{StdUdpTransport, UdpTransport};
use std::sync::Arc;

const E131_LEDS_PER_UNIVERSE: usize = 170;
const E131_PACKET_LEN: usize = 638;

pub fn descriptor() -> DriverDescriptor {
    DriverDescriptor {
        id: "e131-sacn",
        vendor: "ANSI E1.31",
        protocol: "UDP sACN / E1.31 DMX (port 5568)",
        devices: Vec::new(),
    }
}

pub struct E131Controller {
    endpoint: E131Endpoint,
    transport: Arc<dyn UdpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    sequence: u8,
}

impl E131Controller {
    pub fn new(endpoint: E131Endpoint) -> Self {
        Self::with_transport(endpoint, Arc::new(StdUdpTransport::new()))
    }

    pub fn with_transport(endpoint: E131Endpoint, transport: Arc<dyn UdpTransport>) -> Self {
        let led_count = endpoint.led_count.max(1);
        let addr = format!("{}:{}", endpoint.host, endpoint.port);
        let name = if endpoint.name.is_empty() {
            format!("E1.31 {} (U{})", endpoint.host, endpoint.universe)
        } else {
            endpoint.name.clone()
        };

        // Two universes on one host need different keys for their saved sizes.
        let location = format!("{addr}/universe-{}", endpoint.universe);
        Self {
            endpoint,
            transport,
            info: DeviceInfo {
                driver: "e131-sacn".to_string(),
                vendor: "ANSI E1.31".to_string(),
                name,
                description: format!("E1.31 sACN controller at {addr}"),
                device_type: DeviceType::Network,
                vendor_id: 0,
                product_id: 0,
                firmware: String::new(),
                serial: String::new(),
                location,
            },
            zones: vec![Zone {
                name: "Universe Strip".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: led_count,
                leds_min: 1,
                leds_max: 4096,
            }],
            modes: vec![Mode::direct(0), Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
            sequence: 0,
        }
    }

    fn build_universe_packet(universe: u16, sequence: u8, dmx_data: &[u8]) -> Vec<u8> {
        let mut pkt = vec![0u8; E131_PACKET_LEN];
        // Root Layer
        pkt[0..2].copy_from_slice(&0x0010u16.to_be_bytes()); // Preamble size
        pkt[2..4].copy_from_slice(&0x0000u16.to_be_bytes()); // Post-amble size
        pkt[4..16].copy_from_slice(b"ASC-E1.17\x00\x00\x00");
        let root_len: u16 = 0x7000 | (E131_PACKET_LEN - 16) as u16;
        pkt[16..18].copy_from_slice(&root_len.to_be_bytes());
        pkt[18..22].copy_from_slice(&0x0000_0004u32.to_be_bytes()); // VECTOR_ROOT_E131_DATA
        pkt[22..28].copy_from_slice(b"ARGBFY"); // CID prefix

        // Framing Layer
        let frame_len: u16 = 0x7000 | (E131_PACKET_LEN - 38) as u16;
        pkt[38..40].copy_from_slice(&frame_len.to_be_bytes());
        pkt[40..44].copy_from_slice(&0x0000_0002u32.to_be_bytes()); // VECTOR_E131_DATA_PACKET
        pkt[44..50].copy_from_slice(b"ARGBfy");
        pkt[108] = 100; // Priority
        pkt[111] = sequence;
        pkt[113..115].copy_from_slice(&universe.to_be_bytes());

        // DMP Layer
        let dmp_len: u16 = 0x7000 | (E131_PACKET_LEN - 115) as u16;
        pkt[115..117].copy_from_slice(&dmp_len.to_be_bytes());
        pkt[117] = 0x02; // VECTOR_DMP_SET_PROPERTY
        pkt[118] = 0xA1; // Address & data type
        pkt[121..123].copy_from_slice(&0x0001u16.to_be_bytes()); // Address increment
        pkt[123..125].copy_from_slice(&513u16.to_be_bytes()); // Start code + 512 slots
        pkt[125] = 0x00; // DMX start code

        let copy_len = dmx_data.len().min(512);
        pkt[126..126 + copy_len].copy_from_slice(&dmx_data[..copy_len]);
        pkt
    }
}

impl RgbController for E131Controller {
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
        let start_offset = (self.endpoint.start_channel.saturating_sub(1) as usize).min(509);

        // The first universe starts at start_channel, so it can hold fewer LEDs.
        let first_len = ((512 - start_offset) / 3).min(E131_LEDS_PER_UNIVERSE);
        let (first, rest) = colors.split_at(first_len.min(colors.len()));
        let chunks = std::iter::once(first).chain(rest.chunks(E131_LEDS_PER_UNIVERSE));

        for (u_idx, chunk) in chunks.enumerate() {
            let mut dmx = vec![0u8; 512];
            let base = if u_idx == 0 { start_offset } else { 0 };
            for (slot, c) in dmx[base..].as_chunks_mut::<3>().0.iter_mut().zip(chunk) {
                slot.copy_from_slice(&[c.r, c.g, c.b]);
            }
            let universe = self.endpoint.universe.saturating_add(u_idx as u16);
            let pkt = Self::build_universe_packet(universe, self.sequence, &dmx);
            self.transport.send_to(&addr, &pkt)?;
        }
        self.sequence = self.sequence.wrapping_add(1);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockUdpTransport;

    #[test]
    fn e131_builds_compliant_sacn_packets_across_universes() {
        let udp = Arc::new(MockUdpTransport::new());
        let ep = E131Endpoint {
            host: "192.168.1.70".into(),
            port: 5568,
            universe: 1,
            start_channel: 1,
            led_count: 200,
            name: "Stage Bar".into(),
        };
        let mut ctrl = E131Controller::with_transport(ep, udp.clone());
        ctrl.set_zone_leds(0, &[Rgb::new(0x12, 0x34, 0x56); 200])
            .unwrap();

        let pkts = udp.recorded_packets();
        assert_eq!(pkts.len(), 2);
        assert_eq!(pkts[0].0, "192.168.1.70:5568");
        assert_eq!(pkts[0].1.len(), 638);
        assert_eq!(&pkts[0].1[4..13], b"ASC-E1.17");
        assert_eq!(u16::from_be_bytes([pkts[0].1[113], pkts[0].1[114]]), 1);
        assert_eq!(u16::from_be_bytes([pkts[1].1[113], pkts[1].1[114]]), 2);
        assert_eq!(&pkts[0].1[126..129], &[0x12, 0x34, 0x56]);
    }

    #[test]
    fn e131_start_channel_moves_leds_to_the_next_universe() {
        let udp = Arc::new(MockUdpTransport::new());
        let ep = E131Endpoint {
            host: "192.168.1.70".into(),
            port: 5568,
            universe: 1,
            start_channel: 10,
            led_count: 200,
            name: String::new(),
        };
        let mut ctrl = E131Controller::with_transport(ep, udp.clone());
        let colors: Vec<Rgb> = (1..=200).map(|i| Rgb::new(i, 0, 255 - i)).collect();
        ctrl.set_zone_leds(0, &colors).unwrap();

        let pkts = udp.recorded_packets();
        assert_eq!(pkts.len(), 2);
        let bytes =
            |leds: &[Rgb]| -> Vec<u8> { leds.iter().flat_map(|c| [c.r, c.g, c.b]).collect() };
        // Offset 9 leaves 503 channels, which hold 167 LEDs.
        let mut first = vec![0u8; 9];
        first.extend(bytes(&colors[..167]));
        first.resize(512, 0);
        assert_eq!(&pkts[0].1[126..], &first[..]);
        let mut second = bytes(&colors[167..]);
        second.resize(512, 0);
        assert_eq!(&pkts[1].1[126..], &second[..]);
    }
}
