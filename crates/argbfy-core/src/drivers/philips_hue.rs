//! Philips Hue Bridge HTTP REST API driver.

use crate::color::Rgb;
use crate::config::HueEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::HttpTransport;
use std::sync::Arc;

pub struct PhilipsHueDriver;

impl PhilipsHueDriver {
    pub fn descriptor() -> DriverDescriptor {
        DriverDescriptor {
            id: "philips-hue",
            vendor: "Philips Hue",
            protocol: "Philips Hue Bridge HTTP REST",
            devices: Vec::new(),
        }
    }

    pub fn connect(ep: &HueEndpoint, transport: Arc<dyn HttpTransport>) -> Box<dyn RgbController> {
        let name = if ep.name.is_empty() {
            format!("Philips Hue ({} #{})", ep.host, ep.light_id)
        } else {
            ep.name.clone()
        };
        Box::new(PhilipsHueController {
            host: ep.host.trim_end_matches('/').to_string(),
            api_key: ep.api_key.clone(),
            light_id: ep.light_id.clone(),
            transport,
            info: DeviceInfo {
                driver: "philips-hue".into(),
                firmware: String::new(),
                name,
                vendor: "Philips Hue".into(),
                description: format!("Philips Hue light {} at {}", ep.light_id, ep.host),
                serial: format!("hue-{}-{}", ep.host, ep.light_id),
                // Do not add the API key: the CLI, the GUI, and the SDK server show this.
                location: format!("{}/lights/{}", base_url(&ep.host), ep.light_id),
                vendor_id: 0,
                product_id: 0,
                device_type: DeviceType::Network,
            },
            zones: vec![Zone {
                name: "Light".into(),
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

fn base_url(host: &str) -> String {
    let host = host.trim_end_matches('/');
    if host.starts_with("http://") || host.starts_with("https://") {
        host.to_string()
    } else {
        format!("http://{host}")
    }
}

/// Convert sRGB to CIE 1931 xy chromaticity + Hue brightness (1..=254).
pub fn rgb_to_hue_xy_bri(c: Rgb) -> ([f64; 2], u8) {
    let lin = |v: u8| {
        let f = v as f64 / 255.0;
        if f > 0.04045 {
            ((f + 0.055) / 1.055).powf(2.4)
        } else {
            f / 12.92
        }
    };
    let r = lin(c.r);
    let g = lin(c.g);
    let b = lin(c.b);
    let x = r * 0.664511 + g * 0.154324 + b * 0.162028;
    let y = r * 0.283881 + g * 0.668433 + b * 0.047685;
    let z = r * 0.000088 + g * 0.072310 + b * 0.986039;
    let sum = x + y + z;
    let xy = if sum > 0.0 {
        [x / sum, y / sum]
    } else {
        [0.3127, 0.3290]
    };
    let max_ch = c.r.max(c.g).max(c.b);
    let bri = ((max_ch as u16 * 254) / 255).clamp(1, 254) as u8;
    (xy, bri)
}

pub struct PhilipsHueController {
    host: String,
    api_key: String,
    light_id: String,
    transport: Arc<dyn HttpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl PhilipsHueController {
    fn send_color(&self, c: Rgb) -> Result<()> {
        let url = format!(
            "{}/api/{}/lights/{}/state",
            base_url(&self.host),
            self.api_key,
            self.light_id
        );
        let body = if c.r == 0 && c.g == 0 && c.b == 0 {
            r#"{"on":false}"#.to_string()
        } else {
            let ([x, y], bri) = rgb_to_hue_xy_bri(c);
            format!(r#"{{"on":true,"bri":{bri},"xy":[{x:.4},{y:.4}],"transitiontime":0}}"#)
        };
        let val: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        self.transport.put_json(&url, &[], &val)?;
        Ok(())
    }
}

impl RgbController for PhilipsHueController {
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
    use crate::transport::MockHttpTransport;

    #[test]
    fn hue_puts_cie_xy_state() {
        let mock = Arc::new(MockHttpTransport::new());
        mock.push_response(200, "[]");
        let ep = HueEndpoint {
            host: "192.168.1.2".into(),
            api_key: "testkey".into(),
            light_id: "3".into(),
            name: "Desk Lamp".into(),
        };
        let mut ctrl = PhilipsHueDriver::connect(&ep, mock.clone());
        ctrl.set_all_leds(&[Rgb::new(255, 0, 0)]).unwrap();
        let reqs = mock.recorded_requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].method, "PUT");
        assert!(reqs[0].url.ends_with("/api/testkey/lights/3/state"));
        assert!(reqs[0]
            .body
            .as_ref()
            .unwrap()
            .to_string()
            .contains(r#""on":true"#));
        assert!(reqs[0]
            .body
            .as_ref()
            .unwrap()
            .to_string()
            .contains(r#""bri":254"#));
    }

    #[test]
    fn hue_secret_is_not_in_snapshot_or_error_text() {
        // Port 1 on the loopback address refuses the connection.
        let ep = HueEndpoint {
            host: "127.0.0.1:1".into(),
            api_key: "SECRETKEY".into(),
            light_id: "3".into(),
            name: String::new(),
        };
        let http = Arc::new(crate::transport::UreqHttpTransport::new());
        let mut ctrl = PhilipsHueDriver::connect(&ep, http);
        assert_eq!(ctrl.info().location, "http://127.0.0.1:1/lights/3");
        assert_eq!(ctrl.info().config_key(), "0000:0000:hue-127.0.0.1:1-3");
        let json = serde_json::to_string(&ctrl.snapshot(0)).unwrap();
        assert!(!json.contains("SECRETKEY"), "{json}");
        let sdk = crate::openrgb_sdk::encode_controller_data(ctrl.as_ref());
        assert!(!String::from_utf8_lossy(&sdk).contains("SECRETKEY"));
        let err = ctrl
            .set_zone_leds(0, &[Rgb::new(1, 2, 3)])
            .unwrap_err()
            .to_string();
        assert!(!err.contains("SECRETKEY"), "{err}");
        assert!(err.contains("PUT http://127.0.0.1:1:"), "{err}");
    }
}
