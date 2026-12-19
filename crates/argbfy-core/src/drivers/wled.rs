//! WLED network LED strip controller driver (HTTP JSON API).

use crate::color::Rgb;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, ModeCapabilities, Result, RgbController, Zone,
    ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{HttpTransport, UreqHttpTransport};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

pub fn descriptor() -> DriverDescriptor {
    DriverDescriptor {
        id: "wled-http",
        vendor: "WLED",
        protocol: "HTTP JSON API (/json/info, /json/state)",
        devices: Vec::new(),
    }
}

#[derive(Debug, Deserialize)]
struct WledInfoResponse {
    #[serde(default)]
    name: String,
    #[serde(default)]
    ver: String,
    #[serde(default)]
    mac: String,
    #[serde(default)]
    leds: WledLedsInfo,
}

#[derive(Debug, Default, Deserialize)]
struct WledLedsInfo {
    #[serde(default)]
    count: usize,
}

pub struct WledController {
    base_url: String,
    transport: Arc<dyn HttpTransport>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    brightness: u8,
}

impl WledController {
    pub fn connect(host_or_url: &str) -> Result<Self> {
        Self::connect_with_transport(host_or_url, Arc::new(UreqHttpTransport::new()))
    }

    pub fn connect_with_transport(
        host_or_url: &str,
        transport: Arc<dyn HttpTransport>,
    ) -> Result<Self> {
        let base_url = normalize_base_url(host_or_url);
        let info_url = format!("{base_url}/json/info");
        let resp = transport.get(&info_url, &[])?;
        let parsed: WledInfoResponse = serde_json::from_str(&resp.body)
            .map_err(|e| ControllerError::Network(format!("invalid WLED JSON: {e}")))?;

        let led_count = parsed.leds.count.max(1);
        let mut direct = Mode::direct(0);
        direct.capabilities = ModeCapabilities {
            per_led: true,
            hardware_brightness: true,
            ..Default::default()
        };
        direct.brightness_max = 255;
        direct.brightness = 255;

        Ok(Self {
            base_url: base_url.clone(),
            transport,
            info: DeviceInfo {
                driver: "wled-http".to_string(),
                vendor: "WLED".to_string(),
                name: if parsed.name.is_empty() {
                    format!("WLED ({base_url})")
                } else {
                    parsed.name
                },
                description: format!("WLED network controller at {base_url}"),
                device_type: DeviceType::Network,
                vendor_id: 0,
                product_id: 0,
                firmware: parsed.ver,
                serial: parsed.mac,
                location: base_url,
            },
            zones: vec![Zone {
                name: "Strip".to_string(),
                zone_type: ZoneType::Linear,
                leds_count: led_count,
                leds_min: 1,
                leds_max: led_count.max(1500),
            }],
            modes: vec![
                direct,
                Mode::hardware_effect("Static", 1, true),
                Mode::hardware_effect("Off", 2, false),
            ],
            active_mode: 0,
            brightness: 255,
        })
    }

    fn post_state(&self, payload: serde_json::Value) -> Result<()> {
        let url = format!("{}/json/state", self.base_url);
        self.transport.post_json(&url, &[], &payload)?;
        Ok(())
    }
}

pub fn normalize_base_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    }
}

impl RgbController for WledController {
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
        if let Some(pct) = brightness_pct {
            self.brightness = ((pct.min(100) as u16 * 255) / 100) as u8;
        }
        let name = self.modes[mode_idx].name.as_str();
        if name == "Off" || self.brightness == 0 {
            return self.post_state(json!({ "on": false }));
        }
        let c = color.unwrap_or(Rgb::WHITE);
        self.post_state(json!({
            "on": true,
            "bri": self.brightness,
            "seg": [{ "id": 0, "fx": 0, "col": [[c.r, c.g, c.b]] }]
        }))
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        if colors.is_empty() {
            return Ok(());
        }
        let all_same = colors.iter().all(|c| *c == colors[0]);
        if all_same {
            let c = colors[0];
            if c == Rgb::BLACK {
                return self.post_state(json!({ "on": false }));
            }
            return self.post_state(json!({
                "on": true,
                "bri": 255,
                "seg": [{ "id": 0, "fx": 0, "col": [[c.r, c.g, c.b]] }]
            }));
        }

        let hex_list: Vec<String> = colors
            .iter()
            .take(256)
            .map(|c| format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b))
            .collect();
        self.post_state(json!({
            "on": true,
            "bri": 255,
            "seg": [{ "id": 0, "i": hex_list }]
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockHttpTransport;

    #[test]
    fn normalizes_wled_urls() {
        assert_eq!(normalize_base_url("192.168.1.42"), "http://192.168.1.42");
        assert_eq!(
            normalize_base_url("http://wled.local/"),
            "http://wled.local"
        );
        assert_eq!(normalize_base_url("https://led.lan/"), "https://led.lan");
    }

    #[test]
    fn wled_queries_info_and_posts_per_led_and_solid_json() {
        let http = Arc::new(MockHttpTransport::new());
        http.push_response(
            200,
            r#"{"name":"Desk WLED","ver":"0.14.4","mac":"aabbccddeeff","leds":{"count":60}}"#,
        );
        let mut ctrl =
            WledController::connect_with_transport("192.168.1.42", http.clone()).unwrap();
        assert_eq!(ctrl.info().name, "Desk WLED");
        assert_eq!(ctrl.info().firmware, "0.14.4");
        assert_eq!(ctrl.zones()[0].leds_count, 60);

        ctrl.set_zone_leds(0, &[Rgb::new(255, 0, 128), Rgb::new(0, 255, 64)])
            .unwrap();
        ctrl.set_zone_leds(0, &[Rgb::BLACK; 4]).unwrap();

        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 3);
        assert_eq!(reqs[0].url, "http://192.168.1.42/json/info");
        assert_eq!(reqs[1].url, "http://192.168.1.42/json/state");
        assert_eq!(reqs[1].body.as_ref().unwrap()["seg"][0]["i"][0], "FF0080");
        assert_eq!(reqs[1].body.as_ref().unwrap()["seg"][0]["i"][1], "00FF40");
        assert_eq!(reqs[2].body.as_ref().unwrap()["on"], false);
    }
}
