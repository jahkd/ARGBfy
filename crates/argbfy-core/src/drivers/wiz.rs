//! Philips WiZ LAN UDP controller driver (port 38899 setPilot JSON).

use crate::color::Rgb;
use crate::config::WizEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, ModeCapabilities, Result, RgbController, Zone,
    ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{StdUdpTransport, UdpTransport};
use serde_json::json;
use std::sync::Arc;

pub fn descriptor() -> DriverDescriptor {
    DriverDescriptor {
        id: "wiz-udp",
        vendor: "Philips WiZ",
        protocol: "UDP WiZ LAN JSON (port 38899)",
        devices: Vec::new(),
    }
}

pub struct WizController {
    endpoint: WizEndpoint,
    transport: Arc<dyn UdpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl WizController {
    pub fn new(endpoint: WizEndpoint) -> Self {
        Self::with_transport(endpoint, Arc::new(StdUdpTransport::new()))
    }

    pub fn with_transport(endpoint: WizEndpoint, transport: Arc<dyn UdpTransport>) -> Self {
        let addr = format!("{}:{}", endpoint.host, endpoint.port);
        let name = if endpoint.name.is_empty() {
            format!("WiZ ({})", endpoint.host)
        } else {
            endpoint.name.clone()
        };

        let mut direct = Mode::direct(0);
        direct.capabilities = ModeCapabilities {
            per_led: true,
            hardware_brightness: true,
            ..Default::default()
        };
        direct.brightness_min = 10;
        direct.brightness_max = 100;
        direct.brightness = 100;

        Self {
            endpoint,
            transport,
            info: DeviceInfo {
                driver: "wiz-udp".to_string(),
                vendor: "Philips WiZ".to_string(),
                name,
                description: format!("Philips WiZ bulb/strip at {addr}"),
                device_type: DeviceType::Network,
                vendor_id: 0,
                product_id: 0,
                firmware: String::new(),
                serial: String::new(),
                location: addr,
            },
            zones: vec![Zone {
                name: "Bulb".to_string(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            }],
            modes: vec![direct, Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
        }
    }

    fn send_pilot(&self, params: serde_json::Value) -> Result<()> {
        let addr = format!("{}:{}", self.endpoint.host, self.endpoint.port);
        let payload = json!({ "method": "setPilot", "params": params })
            .to_string()
            .into_bytes();
        self.transport.send_to(&addr, &payload)?;
        Ok(())
    }
}

impl RgbController for WizController {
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
            .get(zone_idx)
            .ok_or(ControllerError::InvalidZone(zone_idx, len))?;
        Err(ControllerError::InvalidZoneSize {
            zone: z.name.clone(),
            size: new_size,
            min: z.leds_min,
            max: z.leds_max,
        })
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
        if self.modes[mode_idx].name == "Off" || brightness_pct == Some(0) {
            return self.send_pilot(json!({ "state": false }));
        }
        let c = color.unwrap_or(Rgb::WHITE);
        let dim = brightness_pct.unwrap_or(100).clamp(10, 100);
        self.send_pilot(json!({
            "state": true,
            "r": c.r,
            "g": c.g,
            "b": c.b,
            "dimming": dim
        }))
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        let Some(&c) = colors.first() else {
            return Ok(());
        };
        if c == Rgb::BLACK {
            return self.send_pilot(json!({ "state": false }));
        }
        self.send_pilot(json!({
            "state": true,
            "r": c.r,
            "g": c.g,
            "b": c.b,
            "dimming": 100
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockUdpTransport;

    #[test]
    fn wiz_sends_setpilot_rgb_and_off_datagrams() {
        let udp = Arc::new(MockUdpTransport::new());
        let ep = WizEndpoint {
            host: "192.168.1.95".into(),
            port: 38899,
            name: "Ceiling Lamp".into(),
        };
        let mut ctrl = WizController::with_transport(ep, udp.clone());
        ctrl.set_zone_leds(0, &[Rgb::new(255, 140, 20)]).unwrap();
        ctrl.set_zone_leds(0, &[Rgb::BLACK]).unwrap();

        let pkts = udp.recorded_packets();
        assert_eq!(pkts.len(), 2);
        let on: serde_json::Value = serde_json::from_slice(&pkts[0].1).unwrap();
        assert_eq!(on["method"], "setPilot");
        assert_eq!(on["params"]["r"], 255);
        assert_eq!(on["params"]["g"], 140);
        let off: serde_json::Value = serde_json::from_slice(&pkts[1].1).unwrap();
        assert_eq!(off["params"]["state"], false);
    }
}
