//! LIFX LAN UDP binary protocol driver (port 56700).

use crate::color::Rgb;
use crate::config::LifxEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::nanoleaf::rgb_to_hsv_deg_pct;
use crate::drivers::DriverDescriptor;
use crate::transport::UdpTransport;
use std::sync::Arc;

const LIFX_MSG_SET_COLOR: u16 = 102;
const LIFX_MSG_SET_POWER: u16 = 117;

pub struct LifxDriver;

impl LifxDriver {
    pub fn descriptor() -> DriverDescriptor {
        DriverDescriptor {
            id: "lifx",
            vendor: "LIFX",
            protocol: "LIFX LAN UDP (port 56700)",
            devices: Vec::new(),
        }
    }

    pub fn connect(ep: &LifxEndpoint, transport: Arc<dyn UdpTransport>) -> Box<dyn RgbController> {
        let addr = format!("{}:{}", ep.host, ep.port);
        let name = if ep.name.is_empty() {
            format!("LIFX ({})", ep.host)
        } else {
            ep.name.clone()
        };
        Box::new(LifxController {
            addr: addr.clone(),
            transport,
            info: DeviceInfo {
                driver: "lifx".into(),
                firmware: String::new(),
                name,
                vendor: "LIFX".into(),
                description: format!("LIFX LAN UDP bulb at {addr}"),
                serial: format!("lifx-{addr}"),
                location: format!("udp://{addr}"),
                vendor_id: 0,
                product_id: 0,
                device_type: DeviceType::Network,
            },
            zones: vec![Zone {
                name: "Bulb".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            }],
            modes: vec![Mode::direct(0)],
            active_mode: 0,
            leds: vec![Rgb::BLACK],
        })
    }
}

pub fn build_lifx_packet(msg_type: u16, payload: &[u8]) -> Vec<u8> {
    let total = (36 + payload.len()) as u16;
    let mut pkt = vec![0u8; total as usize];
    pkt[0..2].copy_from_slice(&total.to_le_bytes());
    // origin=0, tagged=1, addressable=1, protocol=1024 -> 0x3400
    pkt[2..4].copy_from_slice(&0x3400u16.to_le_bytes());
    // source id
    pkt[4..8].copy_from_slice(&0x4152_4742u32.to_le_bytes());
    // msg type at offset 32
    pkt[32..34].copy_from_slice(&msg_type.to_le_bytes());
    pkt[36..].copy_from_slice(payload);
    pkt
}

pub struct LifxController {
    addr: String,
    transport: Arc<dyn UdpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl LifxController {
    fn send_color(&self, c: Rgb) -> Result<()> {
        if c.r == 0 && c.g == 0 && c.b == 0 {
            let pkt = build_lifx_packet(LIFX_MSG_SET_POWER, &[0, 0, 0, 0, 0, 0]);
            self.transport.send_to(&self.addr, &pkt)?;
            return Ok(());
        }
        let (h_deg, s_pct, v_pct) = rgb_to_hsv_deg_pct(c);
        let hue = ((h_deg as u32 * 65535) / 360) as u16;
        let sat = ((s_pct as u32 * 65535) / 100) as u16;
        let bri = ((v_pct as u32 * 65535) / 100) as u16;
        let kelvin: u16 = 3500;
        let mut payload = [0u8; 13];
        payload[1..3].copy_from_slice(&hue.to_le_bytes());
        payload[3..5].copy_from_slice(&sat.to_le_bytes());
        payload[5..7].copy_from_slice(&bri.to_le_bytes());
        payload[7..9].copy_from_slice(&kelvin.to_le_bytes());
        let pkt = build_lifx_packet(LIFX_MSG_SET_COLOR, &payload);
        self.transport.send_to(&self.addr, &pkt)?;
        // SetColor does not change the power state. Send the power level after the
        // color, so a bulb that is off comes on with the new color.
        let pkt = build_lifx_packet(LIFX_MSG_SET_POWER, &[0xFF, 0xFF, 0, 0, 0, 0]);
        self.transport.send_to(&self.addr, &pkt)?;
        Ok(())
    }
}

impl RgbController for LifxController {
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

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        let c = colors.first().copied().unwrap_or(Rgb::BLACK);
        self.leds[0] = c;
        self.send_color(c)
    }

    fn resize_zone(&mut self, zone_idx: usize, new_size: usize) -> Result<()> {
        Err(ControllerError::InvalidZoneSize {
            zone: self
                .zones
                .get(zone_idx)
                .map(|z| z.name.clone())
                .unwrap_or_default(),
            size: new_size,
            min: 1,
            max: 1,
        })
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        _brightness_pct: Option<u8>,
    ) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        if let Some(c) = color {
            return self.set_zone_leds(0, &[c]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockUdpTransport;

    #[test]
    fn lifx_sends_hsbk_set_color_packet() {
        let mock = Arc::new(MockUdpTransport::new());
        let ep = LifxEndpoint {
            host: "192.168.1.30".into(),
            port: 56700,
            name: "Desk Bulb".into(),
        };
        let mut ctrl = LifxDriver::connect(&ep, mock.clone());
        ctrl.set_all_leds(&[Rgb::new(0, 0, 255)]).unwrap();
        let sent = mock.state.lock().unwrap().sent.clone();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].0, "192.168.1.30:56700");
        assert_eq!(sent[0].1.len(), 49);
        assert_eq!(
            u16::from_le_bytes([sent[0].1[32], sent[0].1[33]]),
            LIFX_MSG_SET_COLOR
        );
    }

    #[test]
    fn lifx_turns_on_again_after_black() {
        let mock = Arc::new(MockUdpTransport::new());
        let ep = LifxEndpoint {
            host: "192.168.1.30".into(),
            port: 56700,
            name: String::new(),
        };
        let mut ctrl = LifxDriver::connect(&ep, mock.clone());
        ctrl.set_zone_leds(0, &[Rgb::BLACK]).unwrap();
        ctrl.set_zone_leds(0, &[Rgb::new(0, 0, 255)]).unwrap();
        let sent = mock.recorded_packets();
        assert_eq!(sent.len(), 3);
        let power = |level: [u8; 2]| {
            let mut p = vec![42, 0, 0x00, 0x34, 0x42, 0x47, 0x52, 0x41];
            p.resize(32, 0);
            p.extend_from_slice(&[117, 0, 0, 0, level[0], level[1], 0, 0, 0, 0]);
            p
        };
        assert_eq!(sent[0].1, power([0, 0]));
        // Hue 240 degrees, full saturation and brightness, 3500 K, no transition.
        assert_eq!(&sent[1].1[32..36], &[102, 0, 0, 0]);
        assert_eq!(
            &sent[1].1[36..],
            &[0, 0xAA, 0xAA, 0xFF, 0xFF, 0xFF, 0xFF, 0xAC, 0x0D, 0, 0, 0, 0]
        );
        assert_eq!(sent[2].1, power([0xFF, 0xFF]));
    }
}
