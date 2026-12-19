//! Govee LAN API UDP controller driver (port 4003 JSON).

use crate::color::Rgb;
use crate::config::GoveeEndpoint;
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
        id: "govee-lan",
        vendor: "Govee",
        protocol: "UDP Govee LAN API JSON (port 4003)",
        devices: Vec::new(),
    }
}

pub struct GoveeController {
    endpoint: GoveeEndpoint,
    transport: Arc<dyn UdpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
}

impl GoveeController {
    pub fn new(endpoint: GoveeEndpoint) -> Self {
        Self::with_transport(endpoint, Arc::new(StdUdpTransport::new()))
    }

    pub fn with_transport(endpoint: GoveeEndpoint, transport: Arc<dyn UdpTransport>) -> Self {
        let addr = format!("{}:{}", endpoint.host, endpoint.port);
        let name = if endpoint.name.is_empty() {
            format!("Govee LAN ({})", endpoint.host)
        } else {
            endpoint.name.clone()
        };

        let mut direct = Mode::direct(0);
        direct.capabilities = ModeCapabilities {
            per_led: true,
            hardware_brightness: true,
            ..Default::default()
        };
        direct.brightness_max = 100;
        direct.brightness = 100;

        Self {
            endpoint,
            transport,
            info: DeviceInfo {
                driver: "govee-lan".to_string(),
                vendor: "Govee".to_string(),
                name,
                description: format!("Govee LAN device at {addr}"),
                device_type: DeviceType::Network,
                vendor_id: 0,
                product_id: 0,
                firmware: String::new(),
                serial: String::new(),
                location: addr,
            },
            zones: vec![Zone {
                name: "Light".to_string(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            }],
            modes: vec![direct, Mode::hardware_effect("Off", 1, false)],
            active_mode: 0,
        }
    }

    fn send_json(&self, value: serde_json::Value) -> Result<()> {
        let addr = format!("{}:{}", self.endpoint.host, self.endpoint.port);
        let bytes = value.to_string().into_bytes();
        self.transport.send_to(&addr, &bytes)?;
        Ok(())
    }
}

impl RgbController for GoveeController {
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
            return self.send_json(json!({ "msg": { "cmd": "turn", "data": { "value": 0 } } }));
        }
        self.send_json(json!({ "msg": { "cmd": "turn", "data": { "value": 1 } } }))?;
        if let Some(pct) = brightness_pct {
            self.send_json(json!({
                "msg": { "cmd": "brightness", "data": { "value": pct.clamp(1, 100) } }
            }))?;
        }
        if let Some(c) = color {
            self.send_json(json!({
                "msg": {
                    "cmd": "colorwc",
                    "data": { "color": { "r": c.r, "g": c.g, "b": c.b }, "colorTemInKelvin": 0 }
                }
            }))?;
        }
        Ok(())
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        let Some(&c) = colors.first() else {
            return Ok(());
        };
        if c == Rgb::BLACK {
            return self.send_json(json!({ "msg": { "cmd": "turn", "data": { "value": 0 } } }));
        }
        self.send_json(json!({ "msg": { "cmd": "turn", "data": { "value": 1 } } }))?;
        self.send_json(json!({
            "msg": {
                "cmd": "colorwc",
                "data": { "color": { "r": c.r, "g": c.g, "b": c.b }, "colorTemInKelvin": 0 }
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockUdpTransport;

    #[test]
    fn govee_sends_turn_and_colorwc_json_datagrams() {
        let udp = Arc::new(MockUdpTransport::new());
        let ep = GoveeEndpoint {
            host: "192.168.1.90".into(),
            port: 4003,
            name: "Backlight".into(),
        };
        let mut ctrl = GoveeController::with_transport(ep, udp.clone());
        ctrl.set_zone_leds(0, &[Rgb::new(10, 200, 50)]).unwrap();
        let pkts = udp.recorded_packets();
        assert_eq!(pkts.len(), 2);
        let turn: serde_json::Value = serde_json::from_slice(&pkts[0].1).unwrap();
        assert_eq!(turn["msg"]["cmd"], "turn");
        assert_eq!(turn["msg"]["data"]["value"], 1);
        let color: serde_json::Value = serde_json::from_slice(&pkts[1].1).unwrap();
        assert_eq!(color["msg"]["cmd"], "colorwc");
        assert_eq!(color["msg"]["data"]["color"]["g"], 200);
    }
}
