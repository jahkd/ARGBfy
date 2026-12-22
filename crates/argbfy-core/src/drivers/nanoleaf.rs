//! Nanoleaf OpenAPI HTTP controller driver.

use crate::color::Rgb;
use crate::config::NanoleafEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::HttpTransport;
use std::sync::Arc;

pub struct NanoleafDriver;

impl NanoleafDriver {
    pub fn descriptor() -> DriverDescriptor {
        DriverDescriptor {
            id: "nanoleaf",
            vendor: "Nanoleaf",
            protocol: "Nanoleaf OpenAPI HTTP",
            devices: Vec::new(),
        }
    }

    pub fn connect(
        ep: &NanoleafEndpoint,
        transport: Arc<dyn HttpTransport>,
    ) -> Box<dyn RgbController> {
        let name = if ep.name.is_empty() {
            format!("Nanoleaf ({})", ep.host)
        } else {
            ep.name.clone()
        };
        Box::new(NanoleafController {
            host: ep.host.clone(),
            port: ep.port,
            auth_token: ep.auth_token.clone(),
            transport,
            info: DeviceInfo {
                driver: "nanoleaf".into(),
                firmware: String::new(),
                name,
                vendor: "Nanoleaf".into(),
                description: format!("Nanoleaf OpenAPI at {}:{}", ep.host, ep.port),
                serial: format!("nanoleaf-{}:{}", ep.host, ep.port),
                // Do not add the token: the CLI, the GUI, and the SDK server show this.
                location: format!("http://{}:{}", ep.host, ep.port),
                vendor_id: 0,
                product_id: 0,
                device_type: DeviceType::Network,
            },
            // The /state request sets one color for all panels, so the driver has one
            // LED. It ignores ep.led_count, which old config files can contain.
            zones: vec![Zone {
                name: "Panels".into(),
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

pub fn rgb_to_hsv_deg_pct(c: Rgb) -> (u16, u8, u8) {
    let r = c.r as f64 / 255.0;
    let g = c.g as f64 / 255.0;
    let b = c.b as f64 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if (max - r).abs() < f64::EPSILON {
        60.0 * (((g - b) / d) % 6.0)
    } else if (max - g).abs() < f64::EPSILON {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    let h = if h < 0.0 { h + 360.0 } else { h };
    let s = if max == 0.0 { 0.0 } else { (d / max) * 100.0 };
    let v = max * 100.0;
    (h.round() as u16 % 360, s.round() as u8, v.round() as u8)
}

pub struct NanoleafController {
    host: String,
    port: u16,
    auth_token: String,
    transport: Arc<dyn HttpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

impl NanoleafController {
    fn send_color(&self, c: Rgb) -> Result<()> {
        let url = format!(
            "http://{}:{}/api/v1/{}/state",
            self.host, self.port, self.auth_token
        );
        let body = if c.r == 0 && c.g == 0 && c.b == 0 {
            r#"{"on":{"value":false}}"#.to_string()
        } else {
            let (h, s, v) = rgb_to_hsv_deg_pct(c);
            format!(
                r#"{{"on":{{"value":true}},"hue":{{"value":{h}}},"sat":{{"value":{s}}},"brightness":{{"value":{v}}}}}"#
            )
        };
        let val: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        self.transport.put_json(&url, &[], &val)?;
        Ok(())
    }
}

impl RgbController for NanoleafController {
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
    fn nanoleaf_puts_hsv_state() {
        let mock = Arc::new(MockHttpTransport::new());
        mock.push_response(204, "");
        let ep = NanoleafEndpoint {
            host: "192.168.1.20".into(),
            port: 16021,
            auth_token: "tok123".into(),
            led_count: 9,
            name: "Wall Shapes".into(),
        };
        let mut ctrl = NanoleafDriver::connect(&ep, mock.clone());
        // One color goes to all panels, so the driver ignores led_count.
        assert_eq!(ctrl.total_leds(), 1);
        assert_eq!(ctrl.zones()[0].zone_type, ZoneType::Single);
        assert!(!ctrl.zones()[0].is_resizable());
        ctrl.set_all_leds(&[Rgb::new(0, 255, 0)]).unwrap();
        let reqs = mock.recorded_requests();
        assert_eq!(reqs.len(), 1);
        assert!(reqs[0].url.ends_with("/api/v1/tok123/state"));
        assert!(reqs[0]
            .body
            .as_ref()
            .unwrap()
            .to_string()
            .contains(r#""hue":{"value":120}"#));
        assert!(reqs[0]
            .body
            .as_ref()
            .unwrap()
            .to_string()
            .contains(r#""sat":{"value":100}"#));
    }

    #[test]
    fn nanoleaf_secret_is_not_in_snapshot_or_error_text() {
        // Port 1 on the loopback address refuses the connection.
        let ep = NanoleafEndpoint {
            host: "127.0.0.1".into(),
            port: 1,
            auth_token: "SECRETKEY".into(),
            led_count: 9,
            name: String::new(),
        };
        let http = Arc::new(crate::transport::UreqHttpTransport::new());
        let mut ctrl = NanoleafDriver::connect(&ep, http);
        assert_eq!(ctrl.info().location, "http://127.0.0.1:1");
        assert_eq!(ctrl.info().config_key(), "0000:0000:nanoleaf-127.0.0.1:1");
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
